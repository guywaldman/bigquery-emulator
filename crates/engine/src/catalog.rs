use crate::{Engine, Error, Result, transaction};
use duckdb::{OptionalExt, params};
use googlesql::{ident, ns, tbl};
use serde_json::{Value, json};

pub(super) fn is_view(resource: &Value) -> bool {
    matches!(
        resource["type"].as_str(),
        Some("VIEW" | "MATERIALIZED_VIEW")
    )
}

fn new_etag() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "\"{}-{}\"",
        now_ms(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

fn check_etag(current: &Value, expected: Option<&str>) -> Result<()> {
    if let Some(expected) = expected
        && expected != "*"
        && current["etag"].as_str() != Some(expected)
    {
        return Err(Error::Precondition("ETag does not match".into()));
    }
    Ok(())
}

fn validate_dataset_id(d: &str) -> Result<()> {
    if d.is_empty() || d.len() > 1024 || !d.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Err(Error::Invalid("Invalid dataset ID".into()));
    }
    Ok(())
}

fn validate_catalog_namespace(name: &str) -> Result<()> {
    let Some((catalog, namespace)) = name.split_once('.') else {
        return Err(Error::Invalid("Invalid catalog namespace".into()));
    };
    if catalog.is_empty()
        || catalog.len() > 1024
        || !catalog
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err(Error::Invalid("Invalid catalog name".into()));
    }
    validate_dataset_id(namespace)
}

pub fn validate_external_config(external: &Value) -> Result<()> {
    if !external["sourceUris"].as_array().is_some_and(|uris| {
        !uris.is_empty()
            && uris.iter().all(|uri| {
                uri.as_str().is_some_and(|value| {
                    let Some((bucket, object)) = value
                        .strip_prefix("gs://")
                        .and_then(|value| value.split_once('/'))
                    else {
                        return false;
                    };
                    !bucket.is_empty()
                        && !object.is_empty()
                        && !value.contains('\\')
                        && !object
                            .split('/')
                            .any(|part| part.is_empty() || part == "." || part == "..")
                })
            })
    }) {
        return Err(Error::Invalid("external source required".into()));
    }
    if external["sourceFormat"].as_str().is_none_or(str::is_empty) {
        return Err(Error::Invalid("external source format required".into()));
    }
    Ok(())
}

impl Engine {
    pub(crate) fn is_empty_table(&self, p: &str, d: &str, t: &str) -> Result<bool> {
        let insensitive = self.get_dataset(p, d)?["isCaseInsensitive"]
            .as_bool()
            .unwrap_or(false);
        let db = self.lock()?;
        let count: i64 = db.query_row("SELECT count(*) FROM bq_empty_tables WHERE project=? AND dataset=? AND (name=? OR (? AND lower(name)=lower(?)))", params![p,d,t,insensitive,t], |row| row.get(0))?;
        Ok(count != 0)
    }
    pub fn create_dataset(&self, p: &str, mut v: Value) -> Result<Value> {
        let d = v
            .pointer("/datasetReference/datasetId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Invalid("missing datasetId".into()))?
            .to_owned();
        if v["externalCatalogDatasetOptions"].is_object() && d.contains('.') {
            validate_catalog_namespace(&d)?;
            v["catalogSource"] = json!("BIGLAKE");
        } else {
            validate_dataset_id(&d)?;
            v.as_object_mut().unwrap().remove("catalogSource");
        }
        v["datasetReference"] = json!({"projectId":p,"datasetId":d});
        v["id"] = json!(format!("{p}:{d}"));
        v["kind"] = json!("bigquery#dataset");
        v["selfLink"] = json!(format!(
            "https://www.googleapis.com/bigquery/v2/projects/{p}/datasets/{d}"
        ));
        if v["location"].is_null() {
            v["location"] = json!("US");
        }
        v["creationTime"] = json!(now_ms());
        v["lastModifiedTime"] = v["creationTime"].clone();
        v["etag"] = json!(new_etag());
        let db = self.lock()?;
        transaction(&db, || {
            let exists: i64 = db.query_row(
                "SELECT count(*) FROM bq_datasets WHERE project=? AND name=?",
                params![p, d],
                |r| r.get(0),
            )?;
            if exists != 0 {
                return Err(Error::Conflict(format!("Already Exists: Dataset {p}:{d}")));
            }
            db.execute(
                "INSERT INTO bq_datasets VALUES (?, ?, ?)",
                params![p, d, v.to_string()],
            )?;
            db.execute_batch(&format!("CREATE SCHEMA {}", ident(&ns(p, &d))))?;
            Ok(())
        })?;
        Ok(v)
    }
    pub fn get_dataset(&self, p: &str, d: &str) -> Result<Value> {
        let db = self.lock()?;
        let mut stmt = db.prepare("SELECT resource FROM bq_datasets WHERE project=? AND name=?")?;
        let mut rows = stmt.query(params![p, d])?;
        let row = rows
            .next()?
            .ok_or_else(|| Error::NotFound(format!("Not found: Dataset {p}:{d}")))?;
        let resource: String = row.get(0)?;
        serde_json::from_str(&resource).map_err(|e| Error::Internal(e.to_string()))
    }
    pub fn update_dataset(&self, p: &str, d: &str, patch: Value, replace: bool) -> Result<Value> {
        self.update_dataset_conditional(p, d, patch, replace, None)
    }
    pub fn update_dataset_conditional(
        &self,
        p: &str,
        d: &str,
        patch: Value,
        replace: bool,
        expected: Option<&str>,
    ) -> Result<Value> {
        let current = self.get_dataset(p, d)?;
        check_etag(&current, expected)?;
        let mut updated = if replace { json!({}) } else { current.clone() };
        merge(&mut updated, patch)?;
        if current["type"] == "MATERIALIZED_VIEW" {
            super::materialized::validate_options(&mut updated["materializedView"], false)?;
            if let Some(last) = current["materializedView"].get("lastRefreshTime") {
                updated["materializedView"]["lastRefreshTime"] = last.clone();
            } else if let Some(object) = updated["materializedView"].as_object_mut() {
                object.remove("lastRefreshTime");
            }
        }
        updated["datasetReference"] = current["datasetReference"].clone();
        updated["id"] = current["id"].clone();
        updated["kind"] = current["kind"].clone();
        updated["selfLink"] = current["selfLink"].clone();
        updated["location"] = current["location"].clone();
        updated["creationTime"] = current["creationTime"].clone();
        if let Some(source) = current.get("catalogSource") {
            updated["catalogSource"] = source.clone();
        } else {
            updated.as_object_mut().unwrap().remove("catalogSource");
        }
        updated["lastModifiedTime"] = json!(now_ms());
        updated["etag"] = json!(new_etag());
        let db = self.lock()?;
        if expected.is_some() {
            let raw: String = db.query_row(
                "SELECT resource FROM bq_datasets WHERE project=? AND name=?",
                params![p, d],
                |r| r.get(0),
            )?;
            let actual: Value =
                serde_json::from_str(&raw).map_err(|e| Error::Internal(e.to_string()))?;
            check_etag(&actual, current["etag"].as_str())?;
        }
        db.execute(
            "UPDATE bq_datasets SET resource=? WHERE project=? AND name=?",
            params![updated.to_string(), p, d],
        )?;
        Ok(updated)
    }
    pub fn list_projects(&self) -> Result<Vec<Value>> {
        let db = self.lock()?;
        let mut stmt = db.prepare("SELECT DISTINCT project FROM bq_datasets ORDER BY project")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|r| { let p=r?; Ok(json!({"kind":"bigquery#project","id":p,"projectReference":{"projectId":p},"friendlyName":p})) }).collect()
    }
    pub fn list_datasets(&self, p: &str) -> Result<Vec<Value>> {
        let db = self.lock()?;
        let mut stmt =
            db.prepare("SELECT resource FROM bq_datasets WHERE project=? ORDER BY name")?;
        let rows = stmt.query_map(params![p], |r| r.get::<_, String>(0))?;
        rows.map(|r| serde_json::from_str(&r?).map_err(|e| Error::Internal(e.to_string())))
            .collect()
    }
    pub fn delete_dataset(&self, p: &str, d: &str, cascade: bool) -> Result<()> {
        let _history_mutation =
            self.history_scope(super::history::Scope::Dataset(p.into(), d.into()))?;
        if d.contains('.') {
            validate_catalog_namespace(d)?;
        } else {
            validate_dataset_id(d)?;
        }
        self.get_dataset(p, d)?;
        let db = self.lock()?;
        transaction(&db, || {
            let empty_tables: i64 = db.query_row(
                "SELECT count(*) FROM bq_empty_tables WHERE project=? AND dataset=?",
                params![p, d],
                |row| row.get(0),
            )?;
            if empty_tables > 0 && !cascade {
                return Err(Error::Conflict("Dataset is not empty".into()));
            }
            let graphs: i64 = db.query_row(
                "SELECT count(*) FROM bq_property_graphs WHERE project=? AND dataset=?",
                params![p, d],
                |row| row.get(0),
            )?;
            if graphs > 0 && !cascade {
                return Err(Error::Conflict("Dataset is not empty".into()));
            }
            db.execute_batch(&format!(
                "DROP SCHEMA {} {}",
                ident(&ns(p, d)),
                if cascade { "CASCADE" } else { "RESTRICT" }
            ))?;
            super::partition::remove_dataset(&db, p, d)?;
            db.execute(
                "DELETE FROM bq_search_index_options WHERE project=? AND dataset=?",
                params![p, d],
            )?;
            db.execute(
                "DELETE FROM bq_property_graphs WHERE project=? AND dataset=?",
                params![p, d],
            )?;
            db.execute(
                "DELETE FROM bq_empty_tables WHERE project=? AND dataset=?",
                params![p, d],
            )?;
            db.execute(
                "DELETE FROM bq_routines WHERE project=? AND dataset=?",
                params![p, d],
            )?;
            db.execute(
                "DELETE FROM bq_datasets WHERE project=? AND name=?",
                params![p, d],
            )?;
            Ok(())
        })?;
        drop(db);
        self.history
            .lock()
            .map_err(|_| Error::Internal("history unavailable".into()))?
            .materialized_forget_dataset(p, d);
        Ok(())
    }
    pub fn create_routine(&self, p: &str, d: &str, v: Value) -> Result<Value> {
        if v["importedLibraries"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
        {
            return Err(Error::Invalid(
                "JavaScript libraries must be resolved before creation".into(),
            ));
        }
        self.create_routine_with_libraries(p, d, v, "")
    }
    pub fn create_routine_with_libraries(
        &self,
        p: &str,
        d: &str,
        mut v: Value,
        libraries: &str,
    ) -> Result<Value> {
        self.get_dataset(p, d)?;
        let name = v
            .pointer("/routineReference/routineId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Invalid("missing routineId".into()))?
            .to_owned();
        v.as_object_mut().unwrap().remove("__iam");
        v["routineReference"] = json!({"projectId":p,"datasetId":d,"routineId":name});
        v["creationTime"] = json!(now_ms());
        v["lastModifiedTime"] = v["creationTime"].clone();
        let sql = routine_sql(p, d, &name, &v, libraries, false)?;
        let db = self.lock()?;
        let count: i64 = db.query_row(
            "SELECT count(*) FROM bq_routines WHERE project=? AND dataset=? AND name=?",
            params![p, d, name],
            |r| r.get(0),
        )?;
        if count != 0 {
            return Err(Error::Conflict(format!(
                "Already Exists: Routine {p}:{d}.{name}"
            )));
        }
        transaction(&db, || {
            if !sql.is_empty() {
                db.execute_batch(&sql)?;
            }
            db.execute(
                "INSERT INTO bq_routines VALUES (?,?,?,?)",
                params![p, d, name, v.to_string()],
            )?;
            Ok(())
        })?;
        Ok(v)
    }
    pub fn get_routine(&self, p: &str, d: &str, name: &str) -> Result<Value> {
        let db = self.lock()?;
        let mut stmt = db
            .prepare("SELECT resource FROM bq_routines WHERE project=? AND dataset=? AND name=?")?;
        let mut rows = stmt.query(params![p, d, name])?;
        let row = rows
            .next()?
            .ok_or_else(|| Error::NotFound(format!("Not found: Routine {p}:{d}.{name}")))?;
        let mut value: Value = serde_json::from_str(&row.get::<_, String>(0)?)
            .map_err(|e| Error::Internal(e.to_string()))?;
        value.as_object_mut().unwrap().remove("__iam");
        Ok(value)
    }
    pub fn list_routines(&self, p: &str, d: &str) -> Result<Vec<Value>> {
        self.get_dataset(p, d)?;
        let db = self.lock()?;
        let mut stmt = db.prepare(
            "SELECT resource FROM bq_routines WHERE project=? AND dataset=? ORDER BY name",
        )?;
        let rows = stmt.query_map(params![p, d], |r| r.get::<_, String>(0))?;
        rows.map(|r| {
            let mut value: Value =
                serde_json::from_str(&r?).map_err(|e| Error::Internal(e.to_string()))?;
            value.as_object_mut().unwrap().remove("__iam");
            Ok(value)
        })
        .collect()
    }
    pub fn update_routine(&self, p: &str, d: &str, name: &str, value: Value) -> Result<Value> {
        if value["importedLibraries"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
        {
            return Err(Error::Invalid(
                "JavaScript libraries must be resolved before update".into(),
            ));
        }
        self.update_routine_with_libraries(p, d, name, value, "")
    }
    pub fn update_routine_with_libraries(
        &self,
        p: &str,
        d: &str,
        name: &str,
        mut value: Value,
        libraries: &str,
    ) -> Result<Value> {
        let current = self.get_routine(p, d, name)?;
        if (current["routineType"] == "PROCEDURE") != (value["routineType"] == "PROCEDURE") {
            return Err(Error::Invalid("cannot change routine type".into()));
        }
        if !value.is_object() {
            return Err(Error::Invalid("resource must be an object".into()));
        }
        value.as_object_mut().unwrap().remove("__iam");
        value["routineReference"] = current["routineReference"].clone();
        value["creationTime"] = current["creationTime"].clone();
        value["lastModifiedTime"] = json!(now_ms());
        let sql = routine_sql(p, d, name, &value, libraries, true)?;
        let db = self.lock()?;
        transaction(&db, || {
            if !sql.is_empty() {
                db.execute_batch(&sql)?;
            }
            let raw: String = db.query_row(
                "SELECT resource FROM bq_routines WHERE project=? AND dataset=? AND name=?",
                params![p, d, name],
                |r| r.get(0),
            )?;
            let raw: Value =
                serde_json::from_str(&raw).map_err(|e| Error::Internal(e.to_string()))?;
            if let Some(policy) = raw.get("__iam") {
                value["__iam"] = policy.clone();
            }
            db.execute(
                "UPDATE bq_routines SET resource=? WHERE project=? AND dataset=? AND name=?",
                params![value.to_string(), p, d, name],
            )?;
            Ok(())
        })?;
        value.as_object_mut().unwrap().remove("__iam");
        Ok(value)
    }
    pub fn delete_routine(&self, p: &str, d: &str, name: &str) -> Result<()> {
        let routine = self.get_routine(p, d, name)?;
        let db = self.lock()?;
        transaction(&db, || {
            if routine["routineType"] != "PROCEDURE" {
                db.execute_batch(&format!("DROP MACRO {}", tbl(p, d, name)))?;
            }
            db.execute(
                "DELETE FROM bq_routines WHERE project=? AND dataset=? AND name=?",
                params![p, d, name],
            )?;
            Ok(())
        })
    }
    pub fn create_table(&self, p: &str, d: &str, mut v: Value) -> Result<Value> {
        let dataset = self.get_dataset(p, d)?;
        let t = v
            .pointer("/tableReference/tableId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Invalid("missing tableId".into()))?
            .to_owned();
        if t.ends_with("$__PARTITIONS_SUMMARY__") {
            return Err(Error::Invalid("Partition summaries are read-only".into()));
        }
        let _creation_guard = self.table_creation_lock(p, d, &t)?;
        let materialized = !v["materializedView"].is_null();
        if materialized {
            super::materialized::validate_options(&mut v["materializedView"], true)?;
        }
        let logical_view = !v["view"].is_null();
        if materialized && logical_view {
            return Err(Error::Invalid("multiple view definitions".into()));
        }
        let view = logical_view || materialized;
        let external = !v["externalDataConfiguration"].is_null();
        if external {
            validate_external_config(&v["externalDataConfiguration"])?;
        }
        if view && external {
            return Err(Error::Invalid(
                "view cannot have external data configuration".into(),
            ));
        }
        let empty = !view
            && !external
            && (v["schema"].is_null()
                || v["schema"]["fields"].as_array().is_some_and(Vec::is_empty));
        if empty {
            v["schema"] = json!({"fields":[]});
        }
        let sql = if view {
            let query = v[if materialized {
                "materializedView"
            } else {
                "view"
            }]["query"]
                .as_str()
                .ok_or_else(|| Error::Invalid("missing view query".into()))?;
            let (query, _) = crate::frontend::Binder {
                engine: self,
                db: None,
                project: p,
                dataset: Some(d),
                config: &json!({}),
            }
            .bind(query)?;
            format!("CREATE VIEW {} AS {}", tbl(p, d, &t), query)
        } else if empty || external {
            if external {
                let fields = v["schema"]["fields"]
                    .as_array()
                    .filter(|fields| !fields.is_empty())
                    .ok_or_else(|| Error::Invalid("external table schema required".into()))?;
                for field in fields {
                    column_definition(field)?;
                }
            }
            String::new()
        } else {
            let fields = v
                .pointer("/schema/fields")
                .and_then(Value::as_array)
                .ok_or_else(|| Error::Invalid("missing schema fields".into()))?;
            let cols: Vec<String> = fields
                .iter()
                .map(column_definition)
                .collect::<Result<_>>()?;
            format!("CREATE TABLE {} ({})", tbl(p, d, &t), cols.join(","))
        };
        v.as_object_mut().unwrap().remove("__iam");
        v.as_object_mut().unwrap().remove("__row_policies");
        v["tableReference"] = json!({"projectId":p,"datasetId":d,"tableId":t});
        v["id"] = json!(format!("{p}:{d}.{t}"));
        v["kind"] = json!("bigquery#table");
        v["selfLink"] = json!(format!(
            "https://www.googleapis.com/bigquery/v2/projects/{p}/datasets/{d}/tables/{t}"
        ));
        v["type"] = json!(if materialized {
            "MATERIALIZED_VIEW"
        } else if view {
            "VIEW"
        } else if external {
            "EXTERNAL"
        } else {
            "TABLE"
        });
        if v["location"].is_null() {
            v["location"] = self.get_dataset(p, d)?["location"].clone();
        }
        v["creationTime"] = json!(now_ms());
        v["lastModifiedTime"] = v["creationTime"].clone();
        v["etag"] = json!(new_etag());
        let db = self.lock()?;
        let insensitive = dataset["isCaseInsensitive"].as_bool().unwrap_or(false);
        let exists: i64 = db.query_row(
            "SELECT (SELECT count(*) FROM information_schema.tables WHERE table_schema=? AND (table_name=? OR (? AND lower(table_name)=lower(?)))) + (SELECT count(*) FROM bq_empty_tables WHERE project=? AND dataset=? AND (name=? OR (? AND lower(name)=lower(?))))",
            params![ns(p, d), t, insensitive, t, p, d, t, insensitive, t],
            |r| r.get(0),
        )?;
        if exists != 0 {
            return Err(Error::Conflict(format!(
                "Already Exists: Table {p}:{d}.{t}"
            )));
        }
        if external {
            self.external_present
                .store(true, std::sync::atomic::Ordering::Release);
        }
        transaction(&db, || {
            if empty || external {
                db.execute(
                    "INSERT INTO bq_empty_tables VALUES (?,?,?,?)",
                    params![p, d, t, v.to_string()],
                )?;
                return Ok(());
            }
            db.execute_batch(&sql).map_err(|e| {
                crate::diagnostics::query(
                    e,
                    v.pointer(if materialized {
                        "/materializedView/query"
                    } else {
                        "/view/query"
                    })
                    .and_then(Value::as_str),
                    p,
                    Some(d),
                    "US",
                )
            })?;
            super::partition::remove(&db, p, d, &t)?;
            set_resource(&db, p, d, &t, view, &v)?;
            Ok(())
        })?;
        if materialized {
            drop(db);
            self.history
                .lock()
                .map_err(|_| Error::Internal("history unavailable".into()))?
                .materialized_register((p.to_owned(), d.to_owned(), t.clone()));
            self.materialized_present
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(v)
    }
    pub fn get_table(&self, p: &str, d: &str, t: &str) -> Result<Value> {
        if let Some(base) = t.strip_suffix("$__PARTITIONS_SUMMARY__") {
            if base.is_empty() || base.contains('$') {
                return Err(Error::Invalid("Invalid partition summary table".into()));
            }
            let (resource, _) = self.partition_summary(p, d, base)?;
            return Ok(resource);
        }
        let insensitive = self.get_dataset(p, d)?["isCaseInsensitive"]
            .as_bool()
            .unwrap_or(false);
        let db = self.lock()?;
        match db.query_row("SELECT resource FROM bq_empty_tables WHERE project=? AND dataset=? AND (name=? OR (? AND lower(name)=lower(?)))", params![p,d,t,insensitive,t], |row| row.get::<_, String>(0)) {
            Ok(resource) => return serde_json::from_str(&resource).map_err(|e| Error::Internal(e.to_string())),
            Err(duckdb::Error::QueryReturnedNoRows) => {},
            Err(error) => return Err(error.into()),
        }
        let (actual, kind): (String, String) = db.query_row("SELECT table_name, table_type FROM information_schema.tables WHERE table_schema=? AND (table_name=? OR (? AND lower(table_name)=lower(?)))", params![ns(p,d),t,insensitive,t], |r| Ok((r.get(0)?,r.get(1)?))).map_err(|_| Error::NotFound(format!("Not found: Table {p}:{d}.{t}")))?;
        let t = actual.as_str();
        let columns: Vec<(String, String, String)> = {
            let mut stmt = db.prepare("SELECT column_name, data_type, is_nullable FROM information_schema.columns WHERE table_schema=? AND table_name=? ORDER BY ordinal_position")?;
            let rows = stmt.query_map(params![ns(p, d), t], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        if columns.is_empty() {
            return Err(Error::NotFound(format!("Not found: Table {p}:{d}.{t}")));
        }
        let mut resource = table_resource(&db, p, d, t, kind == "VIEW")?.unwrap_or_else(|| {
            json!({"kind":"bigquery#table","id":format!("{p}:{d}.{t}"),"selfLink":format!("https://www.googleapis.com/bigquery/v2/projects/{p}/datasets/{d}/tables/{t}"),"type":if kind == "VIEW" {"VIEW"} else {"TABLE"},"tableReference":{"projectId":p,"datasetId":d,"tableId":t}})
        });
        resource.as_object_mut().unwrap().remove("__iam");
        resource.as_object_mut().unwrap().remove("__row_policies");
        let mut existing = std::collections::HashMap::<&str, Vec<&Value>>::new();
        for field in resource
            .pointer("/schema/fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(name) = field["name"].as_str() {
                existing.entry(name).or_default().push(field);
            }
        }
        let matched: Vec<_> = columns
            .iter()
            .map(|(name, typ, nullable)| {
                existing.get(name.as_str()).and_then(|fields| {
                    fields.iter().copied().find(|field| {
                        crate::types::sql_type(field).is_ok_and(|physical| {
                            (normalize_type(&physical) == normalize_type(typ)
                                || (field["type"] == "GEOGRAPHY"
                                    && typ.eq_ignore_ascii_case("VARCHAR")))
                                && ((field["mode"] == "REQUIRED") == (nullable == "NO"))
                        })
                    })
                })
            })
            .collect();
        let missing = matched.iter().any(Option::is_none);
        let inferred = if missing {
            let mut stmt = db.prepare(&format!("SELECT * FROM {} LIMIT 0", tbl(p, d, t)))?;
            let types: Vec<_> = (0..stmt.column_count())
                .map(|index| stmt.column_logical_type(index))
                .collect();
            let stream = stmt.stream_arrow([])?;
            Some((stream.get_schema(), types))
        } else {
            None
        };
        let fields: Vec<Value> = columns
            .iter()
            .enumerate()
            .map(|(index, (_name, typ, nullable))| {
                if let Some(field) = matched[index] {
                    return field.clone();
                }
                let (schema, types) = inferred.as_ref().unwrap();
                let logical = crate::json_schema::annotate(schema.field(index), &types[index]);
                let mut field = crate::types::arrow_field(&logical);
                if typ == "JSON" {
                    field["type"] = json!("JSON");
                }
                if nullable == "NO" && field["mode"] != "REPEATED" {
                    field["mode"] = json!("REQUIRED");
                }
                field
            })
            .collect();
        resource["schema"] = json!({"fields":fields});
        Ok(resource)
    }
    pub(crate) fn partition_summary(
        &self,
        p: &str,
        d: &str,
        table: &str,
    ) -> Result<(Value, String)> {
        if table.is_empty() || table.contains('$') {
            return Err(Error::Invalid("Invalid partition summary table".into()));
        }
        let base = self.get_table(p, d, table)?;
        let partition = &base["timePartitioning"];
        let field = partition["field"].as_str().ok_or_else(|| {
            Error::Invalid("Partition summary requires a time-partitioned field".into())
        })?;
        let format = match partition["type"].as_str().unwrap_or("DAY") {
            "DAY" => "%Y%m%d",
            "HOUR" => "%Y%m%d%H",
            "MONTH" => "%Y%m",
            "YEAR" => "%Y",
            _ => return Err(Error::Invalid("Unsupported partition granularity".into())),
        };
        let fields = base["schema"]["fields"]
            .as_array()
            .ok_or_else(|| Error::Invalid("Table has no schema".into()))?;
        let partition_field = fields
            .iter()
            .find(|candidate| {
                candidate["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(field))
            })
            .ok_or_else(|| Error::Invalid("Partition field not found".into()))?;
        if partition_field["mode"] == "REPEATED"
            || !matches!(
                partition_field["type"].as_str(),
                Some("DATE" | "TIMESTAMP" | "DATETIME")
            )
        {
            return Err(Error::Invalid("Invalid partition field".into()));
        }
        let field = ident(partition_field["name"].as_str().unwrap_or_default());
        let actual = base["tableReference"]["tableId"]
            .as_str()
            .ok_or_else(|| Error::Internal("Missing table reference".into()))?;
        let name = format!("{actual}$__PARTITIONS_SUMMARY__");
        let resource = json!({"kind":"bigquery#table", "id":format!("{p}:{d}.{name}"), "type":"TABLE", "tableReference":{"projectId":p,"datasetId":d,"tableId":name}, "schema":{"fields":[{"name":"partition_id","type":"STRING","mode":"NULLABLE"}]}});
        let sql = format!(
            "SELECT DISTINCT COALESCE(strftime(CAST({field} AS TIMESTAMP), '{format}'), '__NULL__') AS partition_id FROM {}",
            tbl(p, d, actual)
        );
        Ok((resource, sql))
    }

    pub(crate) fn read_partition_summary(
        &self,
        p: &str,
        d: &str,
        table: &str,
        offset: u64,
        limit: usize,
    ) -> Result<crate::QueryResult> {
        let (resource, sql) = self.partition_summary(p, d, table)?;
        let mut result = self.query_mode(
            p,
            &format!("SELECT partition_id, count(*) OVER () AS __bq_total FROM ({sql}) ORDER BY partition_id LIMIT {limit} OFFSET {offset}"),
            &json!({}),
            crate::QueryMode::Native,
        )?;
        let total = if let Some(row) = result.rows.first() {
            row["__bq_total"]
                .as_u64()
                .ok_or_else(|| Error::Internal("Invalid partition count".into()))?
        } else if offset == 0 && limit != 0 {
            0
        } else {
            let count = self.query_mode(
                p,
                &format!("SELECT count(*) AS n FROM ({sql})"),
                &json!({}),
                crate::QueryMode::Native,
            )?;
            count.rows[0]["n"]
                .as_u64()
                .ok_or_else(|| Error::Internal("Invalid partition count".into()))?
        };
        for row in &mut result.rows {
            if let Some(object) = row.as_object_mut() {
                object.remove("__bq_total");
            }
        }
        result.total_rows = total;
        result.schema = resource["schema"].clone();
        Ok(result)
    }

    pub fn table_row_count(&self, p: &str, d: &str, t: &str) -> Result<u64> {
        if let Some(base) = t.strip_suffix("$__PARTITIONS_SUMMARY__") {
            return Ok(self.read_partition_summary(p, d, base, 0, 0)?.total_rows);
        }
        let db = self.lock()?;
        let metadata: Option<String> = db.query_row("SELECT json_extract_string(e.resource,'$.type') FROM bq_empty_tables e JOIN bq_datasets d ON e.project=d.project AND e.dataset=d.name WHERE e.project=? AND e.dataset=? AND (e.name=? OR (coalesce(json_extract_string(d.resource,'$.isCaseInsensitive')='true',false) AND lower(e.name)=lower(?)))", params![p,d,t,t], |row| row.get(0)).optional()?;
        if metadata.as_deref() == Some("EXTERNAL") {
            return Err(Error::Invalid(
                "External table reads are not supported".into(),
            ));
        }
        if metadata.is_some() {
            return Ok(0);
        }
        let count: i64 = db.query_row(
            &format!("SELECT count(*) FROM {}", tbl(p, d, t)),
            [],
            |row| row.get(0),
        )?;
        Ok(count as u64)
    }
    pub fn update_table(
        &self,
        p: &str,
        d: &str,
        t: &str,
        patch: Value,
        replace: bool,
    ) -> Result<Value> {
        self.update_table_conditional(p, d, t, patch, replace, None)
    }
    pub fn update_table_conditional(
        &self,
        p: &str,
        d: &str,
        t: &str,
        patch: Value,
        replace: bool,
        expected: Option<&str>,
    ) -> Result<Value> {
        if t.ends_with("$__PARTITIONS_SUMMARY__") {
            return Err(Error::Invalid("Partition summaries are read-only".into()));
        }
        let current = self.get_table(p, d, t)?;
        check_etag(&current, expected)?;
        let _history_mutation = self.history_table_mutation(p, d, t)?;
        let t = current["tableReference"]["tableId"]
            .as_str()
            .ok_or_else(|| Error::Internal("missing table reference".into()))?
            .to_owned();
        let t = t.as_str();
        let mut updated = if replace { json!({}) } else { current.clone() };
        merge(&mut updated, patch)?;
        if current["type"] == "EXTERNAL" {
            validate_external_config(&updated["externalDataConfiguration"])?;
        } else if !updated["externalDataConfiguration"].is_null() {
            return Err(Error::Invalid(
                "cannot convert a managed table to an external table".into(),
            ));
        }
        fn remove_empty_policy_tags(fields: &mut [Value]) {
            for field in fields {
                if field["policyTags"]["names"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
                    && let Some(object) = field.as_object_mut()
                {
                    object.remove("policyTags");
                }
                if let Some(children) = field.get_mut("fields").and_then(Value::as_array_mut) {
                    remove_empty_policy_tags(children);
                }
            }
        }
        if let Some(fields) = updated["schema"]["fields"].as_array_mut() {
            remove_empty_policy_tags(fields);
        }
        updated.as_object_mut().unwrap().remove("__iam");
        updated.as_object_mut().unwrap().remove("__row_policies");
        for key in [
            "id",
            "kind",
            "type",
            "tableReference",
            "location",
            "creationTime",
            "selfLink",
        ] {
            updated[key] = current[key].clone();
        }
        updated["lastModifiedTime"] = json!(now_ms());
        updated["etag"] = json!(new_etag());
        let db = self.lock()?;
        transaction(&db, || {
            if expected.is_some() {
                let raw: Option<String> = db.query_row("SELECT resource FROM bq_empty_tables WHERE project=? AND dataset=? AND name=?", params![p,d,t], |r| r.get(0)).optional()?;
                let actual = if let Some(raw) = raw {
                    Some(
                        serde_json::from_str::<Value>(&raw)
                            .map_err(|e| Error::Internal(e.to_string()))?,
                    )
                } else {
                    table_resource(&db, p, d, t, is_view(&current))?
                }
                .ok_or_else(|| Error::NotFound("Table not found".into()))?;
                check_etag(&actual, current["etag"].as_str())?;
            }
            let empty: i64 = db.query_row(
                "SELECT count(*) FROM bq_empty_tables WHERE project=? AND dataset=? AND name=?",
                params![p, d, t],
                |row| row.get(0),
            )?;
            if empty != 0 {
                let fields = updated["schema"]["fields"]
                    .as_array()
                    .ok_or_else(|| Error::Invalid("missing schema".into()))?;
                if fields.is_empty() || current["type"] == "EXTERNAL" {
                    if current["type"] == "EXTERNAL" {
                        for field in fields {
                            column_definition(field)?;
                        }
                    }
                    db.execute("UPDATE bq_empty_tables SET resource=? WHERE project=? AND dataset=? AND name=?", params![updated.to_string(),p,d,t])?;
                } else {
                    let columns = fields
                        .iter()
                        .map(column_definition)
                        .collect::<Result<Vec<_>>>()?;
                    db.execute_batch(&format!(
                        "CREATE TABLE {} ({})",
                        tbl(p, d, t),
                        columns.join(",")
                    ))?;
                    set_resource(&db, p, d, t, false, &updated)?;
                    db.execute(
                        "DELETE FROM bq_empty_tables WHERE project=? AND dataset=? AND name=?",
                        params![p, d, t],
                    )?;
                }
                return Ok(());
            }
            let view = is_view(&current);
            if let Some(raw) = table_resource(&db, p, d, t, view)? {
                for key in ["__iam", "__row_policies"] {
                    if let Some(value) = raw.get(key) {
                        updated[key] = value.clone();
                    }
                }
            }
            if current["type"] == "MATERIALIZED_VIEW"
                && updated["materializedView"]["query"] != current["materializedView"]["query"]
            {
                return Err(Error::Invalid(
                    "materialized view query cannot be updated".into(),
                ));
            }
            if current["type"] == "VIEW" {
                if updated["view"]["query"] != current["view"]["query"] {
                    let query = updated["view"]["query"]
                        .as_str()
                        .ok_or_else(|| Error::Invalid("missing view query".into()))?;
                    let original_query = query;
                    let (query, _) = crate::frontend::Binder {
                        engine: self,
                        db: Some(&db),
                        project: p,
                        dataset: Some(d),
                        config: &json!({}),
                    }
                    .bind(query)?;
                    db.execute_batch(&format!(
                        "CREATE OR REPLACE VIEW {} AS {}",
                        tbl(p, d, t),
                        query
                    ))
                    .map_err(|e| {
                        crate::diagnostics::query(e, Some(original_query), p, Some(d), "US")
                    })?;
                }
            } else if !view && updated["schema"] != current["schema"] {
                let old = current["schema"]["fields"]
                    .as_array()
                    .ok_or_else(|| Error::Invalid("missing schema".into()))?;
                let new = updated["schema"]["fields"]
                    .as_array()
                    .ok_or_else(|| Error::Invalid("missing schema".into()))?;
                validate_fields(old, new, false)?;
                for (before, after) in old.iter().zip(new) {
                    let old_children = before["fields"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    let new_children = after["fields"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    if layout_changed(old_children, new_children) {
                        let name = before["name"]
                            .as_str()
                            .ok_or_else(|| Error::Invalid("missing field name".into()))?;
                        db.execute_batch(&format!(
                            "ALTER TABLE {} ALTER COLUMN {} TYPE {}",
                            tbl(p, d, t),
                            ident(name),
                            crate::types::sql_type(after)?
                        ))?;
                    }
                }
                for field in &new[old.len()..] {
                    let default = if field_mode(field) == "REPEATED" {
                        " DEFAULT []"
                    } else {
                        ""
                    };
                    db.execute_batch(&format!(
                        "ALTER TABLE {} ADD COLUMN {}{}",
                        tbl(p, d, t),
                        column_definition(field)?,
                        default
                    ))?;
                }
            }
            set_resource(&db, p, d, t, view, &updated)?;
            Ok(())
        })?;
        drop(db);
        self.get_table(p, d, t)
    }
    pub fn list_tables(&self, p: &str, d: &str) -> Result<Vec<Value>> {
        self.get_dataset(p, d)?;
        let db = self.lock()?;
        let mut stmt = db.prepare("SELECT table_name, table_type FROM information_schema.tables WHERE table_schema=? ORDER BY table_name")?;
        let rows = stmt.query_map(params![ns(p, d)], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut tables = rows.map(|row| { let (t,kind)=row?; let view = kind == "VIEW"; let kind = table_resource(&db, p, d, &t, view)?.and_then(|v| v["type"].as_str().map(str::to_owned)).unwrap_or_else(|| if view {"VIEW"} else {"TABLE"}.into()); Ok(json!({"kind":"bigquery#table","id":format!("{p}:{d}.{t}"),"type":kind,"tableReference":{"projectId":p,"datasetId":d,"tableId":t}})) }).collect::<Result<Vec<_>>>()?;
        let mut empty =
            db.prepare("SELECT name, resource FROM bq_empty_tables WHERE project=? AND dataset=?")?;
        for row in empty.query_map(params![p, d], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (name, resource) = row?;
            let resource: Value =
                serde_json::from_str(&resource).map_err(|e| Error::Internal(e.to_string()))?;
            tables.push(json!({"kind":"bigquery#table","id":format!("{p}:{d}.{name}"),"type":resource["type"],"tableReference":{"projectId":p,"datasetId":d,"tableId":name}}));
        }
        tables.sort_by(|a, b| {
            a["tableReference"]["tableId"]
                .as_str()
                .cmp(&b["tableReference"]["tableId"].as_str())
        });
        Ok(tables)
    }
    pub fn delete_table(&self, p: &str, d: &str, t: &str) -> Result<()> {
        if t.ends_with("$__PARTITIONS_SUMMARY__") {
            return Err(Error::Invalid("Partition summaries are read-only".into()));
        }
        let _history_mutation = self.history_table_mutation(p, d, t)?;
        let table = self.get_table(p, d, t)?;
        let db = self.lock()?;
        transaction(&db, || {
            super::partition::remove(&db, p, d, t)?;
            let actual = table["tableReference"]["tableId"].as_str().unwrap_or(t);
            db.execute("DELETE FROM bq_search_index_options WHERE project=? AND dataset=? AND table_name=?", params![p, d, actual])?;
            if db.execute(
                "DELETE FROM bq_empty_tables WHERE project=? AND dataset=? AND name=?",
                params![p, d, actual],
            )? != 0
            {
                return Ok(());
            }
            db.execute_batch(&format!(
                "DROP {} {}",
                if is_view(&table) { "VIEW" } else { "TABLE" },
                tbl(p, d, t)
            ))?;
            Ok(())
        })?;
        drop(db);
        if table["type"] == "MATERIALIZED_VIEW" {
            let actual = table["tableReference"]["tableId"].as_str().unwrap_or(t);
            self.history
                .lock()
                .map_err(|_| Error::Internal("history unavailable".into()))?
                .materialized_forget(&(p.to_owned(), d.to_owned(), actual.to_owned()));
        }
        Ok(())
    }
}

pub(super) fn now_ms() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
}
fn merge(target: &mut Value, patch: Value) -> Result<()> {
    let patch = patch
        .as_object()
        .ok_or_else(|| Error::Invalid("resource must be an object".into()))?;
    let target = target
        .as_object_mut()
        .ok_or_else(|| Error::Invalid("resource must be an object".into()))?;
    for (key, value) in patch {
        if value.is_null() {
            target.remove(key);
        } else if value.is_object() && target.get(key).is_some_and(Value::is_object) {
            merge(target.get_mut(key).unwrap(), value.clone())?;
        } else {
            target.insert(key.clone(), value.clone());
        }
    }
    Ok(())
}
pub(super) fn length_constraint(field: &Value) -> Result<Option<String>> {
    let name = field["name"]
        .as_str()
        .ok_or_else(|| Error::Invalid("missing field name".into()))?;
    let typ = crate::types::sql_type(field)?;
    Ok(
        if let Some(length) = field["maxLength"]
            .as_str()
            .and_then(|v| v.parse::<u64>().ok())
            .or_else(|| field["maxLength"].as_u64())
        {
            let function = if field["type"]
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case("BYTES"))
            {
                "octet_length"
            } else {
                "length"
            };
            Some(format!(
                "CHECK ({function}(CAST({} AS {typ})) <= {length})",
                ident(name)
            ))
        } else {
            None
        },
    )
}
pub(super) fn column_definition(field: &Value) -> Result<String> {
    let name = field["name"]
        .as_str()
        .ok_or_else(|| Error::Invalid("missing field name".into()))?;
    let typ = crate::types::sql_type(field)?;
    let length_check =
        length_constraint(field)?.map_or_else(String::new, |check| format!(" {check}"));
    let big_check =
        bignumeric_constraint(field)?.map_or_else(String::new, |check| format!(" {check}"));
    let default = if let Some(expr) = field["defaultValueExpression"].as_str() {
        let text = expr.trim();
        let valid_string = text.starts_with('\'') && text.ends_with('\'') && text.len() >= 2 && {
            let inner = &text[1..text.len() - 1];
            let mut chars = inner.chars();
            let mut valid = true;
            while let Some(c) = chars.next() {
                if c == '\'' && chars.next() != Some('\'') {
                    valid = false;
                    break;
                }
            }
            valid
        };
        if !valid_string
            && !text.eq_ignore_ascii_case("CURRENT_TIMESTAMP")
            && !text.eq_ignore_ascii_case("CURRENT_TIMESTAMP()")
        {
            return Err(Error::Invalid(
                "Unsupported default value expression".into(),
            ));
        }
        format!(
            " DEFAULT {}",
            if text.eq_ignore_ascii_case("CURRENT_TIMESTAMP()") {
                "CURRENT_TIMESTAMP"
            } else {
                text
            }
        )
    } else {
        String::new()
    };
    Ok(format!(
        "{} {}{}{}{}{}",
        ident(name),
        typ,
        default,
        length_check,
        big_check,
        if field["mode"] == "REQUIRED" {
            " NOT NULL"
        } else {
            ""
        }
    ))
}

pub(super) fn bignumeric_constraint(field: &Value) -> Result<Option<String>> {
    if !crate::rows::is_bignumeric(field) || field["precision"].is_null() {
        return Ok(None);
    }
    let (_, precision, scale) = crate::types::decimal_parameters(field)?
        .ok_or_else(|| Error::Invalid("missing decimal precision".into()))?;
    let column = ident(
        field["name"]
            .as_str()
            .ok_or_else(|| Error::Invalid("missing field name".into()))?,
    );
    let scaled = format!("bq_big_scaled(({column}).__bq_bignumeric)");
    Ok(Some(format!(
        "CHECK ({column} IS NULL OR ({scaled} IS NOT NULL AND {scaled} = bq_big_round({scaled}, {scale}, 'ROUND_HALF_AWAY_FROM_ZERO') AND length(ltrim(ltrim({scaled}, '-'), '0')) <= {}))",
        precision + 38 - scale
    )))
}

fn routine_sql(
    p: &str,
    d: &str,
    name: &str,
    value: &Value,
    libraries: &str,
    replace: bool,
) -> Result<String> {
    if value["routineType"] == "PROCEDURE" {
        crate::procedure::validate(value)?;
        return Ok(String::new());
    }
    #[cfg(feature = "js")]
    if value["language"].as_str() == Some("JAVASCRIPT") {
        return crate::javascript::routine(p, d, name, value, libraries, replace);
    }
    #[cfg(not(feature = "js"))]
    let _ = libraries;
    let table = match value["routineType"].as_str().unwrap_or("SCALAR_FUNCTION") {
        "SCALAR_FUNCTION" => false,
        "TABLE_VALUED_FUNCTION" => true,
        _ => return Err(Error::Invalid("unsupported routine type".into())),
    };
    if value["language"].as_str().unwrap_or("SQL") != "SQL" {
        return Err(Error::Invalid("only SQL routines are supported".into()));
    }
    let body = value["definitionBody"]
        .as_str()
        .ok_or_else(|| Error::Invalid("missing definitionBody".into()))?;
    let args = value["arguments"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|arg| {
            arg["name"]
                .as_str()
                .map(ident)
                .ok_or_else(|| Error::Invalid("missing argument name".into()))
        })
        .collect::<Result<Vec<_>>>()?;
    let (mut body, params) =
        googlesql::translate(p, Some(d), body).map_err(|e| Error::Invalid(e.into()))?;
    if !params.is_empty() {
        return Err(Error::Invalid(
            "routine body cannot contain query parameters".into(),
        ));
    }
    if !table {
        for arg in value["arguments"].as_array().into_iter().flatten().rev() {
            if let Some(name) = arg["name"].as_str() {
                let name = ident(name);
                body = format!("list_extract(list_transform([{name}], lambda {name}: {body}), 1)");
            }
        }
    }
    Ok(format!(
        "CREATE {}MACRO {}({}) AS {}({})",
        if replace { "OR REPLACE " } else { "" },
        tbl(p, d, name),
        args.join(","),
        if table { "TABLE " } else { "" },
        body
    ))
}

pub(super) fn set_resource(
    db: &duckdb::Connection,
    p: &str,
    d: &str,
    t: &str,
    view: bool,
    resource: &Value,
) -> Result<()> {
    let value = format!("bq-emulator:{}", resource).replace('\'', "''");
    db.execute_batch(&format!(
        "COMMENT ON {} {} IS '{}'",
        if view { "VIEW" } else { "TABLE" },
        tbl(p, d, t),
        value
    ))?;
    Ok(())
}
pub(super) fn normalize_type(typ: &str) -> String {
    typ.chars()
        .filter(|c| !c.is_whitespace() && *c != '"')
        .flat_map(char::to_uppercase)
        .collect::<String>()
        .replace("TIMESTAMPWITHTIMEZONE", "TIMESTAMPTZ")
}

pub(super) fn may_have_parameterized_big(
    db: &duckdb::Connection,
    p: &str,
    d: &str,
    t: &str,
) -> Result<bool> {
    use duckdb::OptionalExt;
    let comment: Option<Option<String>> = db.query_row("SELECT comment FROM duckdb_tables() WHERE lower(schema_name)=lower(?) AND lower(table_name)=lower(?) LIMIT 1", params![ns(p,d),t], |row| row.get(0)).optional()?;
    Ok(comment.flatten().is_some_and(|comment| {
        comment.contains("\"precision\"") && {
            let text = comment.to_ascii_uppercase();
            text.contains("BIGNUMERIC") || text.contains("BIGDECIMAL")
        }
    }))
}

pub(super) fn table_resource(
    db: &duckdb::Connection,
    p: &str,
    d: &str,
    t: &str,
    view: bool,
) -> Result<Option<Value>> {
    let sql = if view {
        "SELECT comment FROM duckdb_views() WHERE schema_name=? AND view_name=?"
    } else {
        "SELECT comment FROM duckdb_tables() WHERE schema_name=? AND table_name=?"
    };
    let comment: Option<String> = db.query_row(sql, params![ns(p, d), t], |r| r.get(0))?;
    comment
        .as_deref()
        .and_then(|s| s.strip_prefix("bq-emulator:"))
        .map(|s| serde_json::from_str(s).map_err(|e| Error::Internal(e.to_string())))
        .transpose()
}

pub(super) fn geography_fields(
    db: &duckdb::Connection,
    p: &str,
    d: &str,
    t: &str,
) -> Result<Vec<String>> {
    use duckdb::OptionalExt;
    let comment: Option<Option<String>> = db
        .query_row(
            "SELECT comment FROM duckdb_tables() WHERE schema_name=? AND table_name=?",
            params![ns(p, d), t],
            |row| row.get(0),
        )
        .optional()?;
    let Some(text) = comment
        .flatten()
        .and_then(|s| s.strip_prefix("bq-emulator:").map(str::to_owned))
    else {
        return Ok(Vec::new());
    };
    let resource: Value =
        serde_json::from_str(&text).map_err(|e| Error::Internal(e.to_string()))?;
    Ok(resource["schema"]["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|field| field["type"] == "GEOGRAPHY")
        .filter_map(|field| field["name"].as_str().map(str::to_owned))
        .collect())
}

impl Engine {
    pub fn iam_policy(
        &self,
        p: &str,
        d: &str,
        name: &str,
        routine: bool,
        policy: Option<Value>,
    ) -> Result<Value> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let resource = if routine {
            self.get_routine(p, d, name)?
        } else {
            self.get_table(p, d, name)?
        };
        let db = self.lock()?;
        let mut raw = if routine {
            let s: String = db.query_row(
                "SELECT resource FROM bq_routines WHERE project=? AND dataset=? AND name=?",
                params![p, d, name],
                |r| r.get(0),
            )?;
            serde_json::from_str::<Value>(&s).map_err(|e| Error::Internal(e.to_string()))?
        } else {
            table_resource(&db, p, d, name, is_view(&resource))?.unwrap_or(resource.clone())
        };
        let current = raw
            .get("__iam")
            .cloned()
            .unwrap_or_else(|| json!({"version":1,"bindings":[],"etag":"AA=="}));
        let Some(mut policy) = policy else {
            return Ok(current);
        };
        if !policy.is_object() || (!policy["bindings"].is_null() && !policy["bindings"].is_array())
        {
            return Err(Error::Invalid("invalid IAM policy".into()));
        }
        if let Some(etag) = policy["etag"].as_str()
            && etag != current["etag"].as_str().unwrap_or("")
        {
            return Err(Error::Conflict("IAM policy etag mismatch".into()));
        }
        if policy["version"].is_null() {
            policy["version"] = json!(1);
        }
        if policy["bindings"].is_null() {
            policy["bindings"] = json!([]);
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = format!(
            "{}:{}:{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        policy["etag"] = json!(STANDARD.encode(stamp));
        raw["__iam"] = policy.clone();
        if routine {
            db.execute(
                "UPDATE bq_routines SET resource=? WHERE project=? AND dataset=? AND name=?",
                params![raw.to_string(), p, d, name],
            )?;
        } else {
            set_resource(&db, p, d, name, is_view(&resource), &raw)?;
        }
        Ok(policy)
    }
}

fn field_mode(field: &Value) -> String {
    field["mode"]
        .as_str()
        .unwrap_or("NULLABLE")
        .to_ascii_uppercase()
}
fn field_type(field: &Value) -> String {
    match field["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase()
        .as_str()
    {
        "INT64" => "INTEGER".into(),
        "FLOAT64" => "FLOAT".into(),
        "BOOL" => "BOOLEAN".into(),
        "STRUCT" => "RECORD".into(),
        "DECIMAL" => "NUMERIC".into(),
        other => other.into(),
    }
}
fn validate_fields(old: &[Value], new: &[Value], nested: bool) -> Result<()> {
    if new.len() < old.len() {
        return Err(Error::Invalid("cannot remove fields".into()));
    }
    for (before, after) in old.iter().zip(new) {
        if before["name"] != after["name"]
            || field_type(before) != field_type(after)
            || field_mode(before) != field_mode(after)
        {
            return Err(Error::Invalid("cannot change existing fields".into()));
        }
        if before["maxLength"] != after["maxLength"] {
            return Err(Error::Invalid(
                "changing maximum length is unsupported".into(),
            ));
        }
        if before["precision"] != after["precision"] || before["scale"] != after["scale"] {
            return Err(Error::Invalid(
                "changing decimal precision or scale is unsupported".into(),
            ));
        }
        let before = before["fields"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let after = after["fields"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        validate_fields(before, after, true)?;
    }
    for field in &new[old.len()..] {
        if field_mode(field) == "REQUIRED" {
            return Err(Error::Invalid(
                "new fields must be nullable or repeated".into(),
            ));
        }
        if nested && field_mode(field) == "REPEATED" {
            return Err(Error::Invalid(
                "adding repeated fields inside records is unsupported".into(),
            ));
        }
        column_definition(field)?;
    }
    Ok(())
}
fn layout_changed(old: &[Value], new: &[Value]) -> bool {
    old.len() != new.len()
        || old.iter().zip(new).any(|(a, b)| {
            layout_changed(
                a["fields"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                b["fields"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            )
        })
}

impl Engine {
    fn row_policy_operation<T>(
        &self,
        p: &str,
        d: &str,
        t: &str,
        f: impl FnOnce(&mut serde_json::Map<String, Value>) -> Result<(T, bool)>,
    ) -> Result<T> {
        let resource = self.get_table(p, d, t)?;
        let view = is_view(&resource);
        let db = self.lock()?;
        let mut raw = table_resource(&db, p, d, t, view)?.unwrap_or(resource);
        if !raw["__row_policies"].is_object() {
            raw["__row_policies"] = json!({});
        }
        let (result, changed) = f(raw["__row_policies"].as_object_mut().unwrap())?;
        if changed {
            set_resource(&db, p, d, t, view, &raw)?;
        }
        Ok(result)
    }

    pub fn list_row_policies(&self, p: &str, d: &str, t: &str) -> Result<Vec<Value>> {
        self.row_policy_operation(p, d, t, |policies| {
            Ok((policies.values().map(public_row_policy).collect(), false))
        })
    }
    pub fn get_row_policy(&self, p: &str, d: &str, t: &str, id: &str) -> Result<Value> {
        self.row_policy_operation(p, d, t, |policies| {
            Ok((
                public_row_policy(policies.get(id).ok_or_else(|| {
                    Error::NotFound(format!("Not found: Row access policy {p}:{d}.{t}.{id}"))
                })?),
                false,
            ))
        })
    }
    pub fn put_row_policy(
        &self,
        p: &str,
        d: &str,
        t: &str,
        id: &str,
        mut value: Value,
        update: bool,
    ) -> Result<Value> {
        if id.is_empty()
            || id.len() > 256
            || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(Error::Invalid("Invalid row access policy ID".into()));
        }
        if !value.is_object()
            || value["filterPredicate"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(Error::Invalid("filterPredicate is required".into()));
        }
        let reference = json!({"projectId":p,"datasetId":d,"tableId":t,"policyId":id});
        if let Some(input) = value
            .get("rowAccessPolicyReference")
            .and_then(Value::as_object)
        {
            for (key, field) in input {
                if reference.get(key).is_some_and(|v| v != field) {
                    return Err(Error::Invalid(
                        "Row access policy reference does not match resource".into(),
                    ));
                }
            }
        }
        let grantees = value
            .as_object_mut()
            .unwrap()
            .remove("grantees")
            .unwrap_or_else(|| json!([]));
        if grantees
            .as_array()
            .is_none_or(|v| v.iter().any(|m| m.as_str().is_none_or(str::is_empty)))
        {
            return Err(Error::Invalid("Invalid grantees".into()));
        }
        self.row_policy_operation(p, d, t, |policies| {
            let current = policies.get(id);
            if update && current.is_none() { return Err(Error::NotFound(format!("Not found: Row access policy {p}:{d}.{t}.{id}"))); }
            if !update && current.is_some() { return Err(Error::Conflict(format!("Already Exists: Row access policy {p}:{d}.{t}.{id}"))); }
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            value["rowAccessPolicyReference"] = reference;
            value["creationTime"] = current.map_or_else(|| json!(now), |v| v["creationTime"].clone());
            value["lastModifiedTime"] = json!(now);
            value["etag"] = json!(now_ms());
            value["__iam"] = current.map_or_else(|| json!({"version":1,"bindings":[{"role":"roles/bigquery.filteredDataViewer","members":grantees}],"etag":"AA=="}), |v| v["__iam"].clone());
            let result = public_row_policy(&value);
            policies.insert(id.to_owned(), value);
            Ok((result, true))
        })
    }
    pub fn delete_row_policies(
        &self,
        p: &str,
        d: &str,
        t: &str,
        ids: &[String],
        force: bool,
    ) -> Result<()> {
        self.row_policy_operation(p, d, t, |policies| {
            if ids.is_empty() {
                return Err(Error::Invalid("policyIds is required".into()));
            }
            for id in ids {
                if !policies.contains_key(id) {
                    return Err(Error::NotFound(format!(
                        "Not found: Row access policy {p}:{d}.{t}.{id}"
                    )));
                }
            }
            if !force && policies.keys().all(|key| ids.contains(key)) {
                return Err(Error::Invalid(
                    "Deleting the last row access policy requires force".into(),
                ));
            }
            for id in ids {
                policies.remove(id);
            }
            Ok(((), true))
        })
    }
    pub fn row_policy_iam(&self, p: &str, d: &str, t: &str, id: &str) -> Result<Value> {
        self.row_policy_operation(p, d, t, |policies| {
            Ok((
                policies.get(id).ok_or_else(|| {
                    Error::NotFound(format!("Not found: Row access policy {p}:{d}.{t}.{id}"))
                })?["__iam"]
                    .clone(),
                false,
            ))
        })
    }
}
fn public_row_policy(value: &Value) -> Value {
    let mut value = value.clone();
    value.as_object_mut().unwrap().remove("__iam");
    value
}
