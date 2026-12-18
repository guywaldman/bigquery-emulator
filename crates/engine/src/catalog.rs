use crate::{Engine, Error, Result};
use bq_sql::{ident, ns, tbl};
use duckdb::params;
use serde_json::{Value, json};

impl Engine {
    pub fn create_dataset(&self, p: &str, mut v: Value) -> Result<Value> {
        let d = v
            .pointer("/datasetReference/datasetId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Invalid("missing datasetId".into()))?
            .to_owned();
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
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            let exists: i64 = db.query_row(
                "SELECT count(*) FROM bq_datasets WHERE project=? AND name=?",
                params![p, d],
                |r| r.get(0),
            )?;
            if exists != 0 {
                return Err(Error::Conflict("dataset already exists".into()));
            }
            db.execute(
                "INSERT INTO bq_datasets VALUES (?, ?, ?)",
                params![p, d, v.to_string()],
            )?;
            db.execute_batch(&format!("CREATE SCHEMA {}", ident(&ns(p, &d))))?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result?;
        Ok(v)
    }
    pub fn get_dataset(&self, p: &str, d: &str) -> Result<Value> {
        let db = self.lock()?;
        let mut stmt = db.prepare("SELECT resource FROM bq_datasets WHERE project=? AND name=?")?;
        let mut rows = stmt.query(params![p, d])?;
        let row = rows
            .next()?
            .ok_or_else(|| Error::NotFound("dataset not found".into()))?;
        let resource: String = row.get(0)?;
        serde_json::from_str(&resource).map_err(|e| Error::Internal(e.to_string()))
    }
    pub fn update_dataset(&self, p: &str, d: &str, patch: Value, replace: bool) -> Result<Value> {
        let current = self.get_dataset(p, d)?;
        let mut updated = if replace { json!({}) } else { current.clone() };
        merge(&mut updated, patch)?;
        updated["datasetReference"] = current["datasetReference"].clone();
        updated["id"] = current["id"].clone();
        updated["kind"] = current["kind"].clone();
        updated["selfLink"] = current["selfLink"].clone();
        updated["location"] = current["location"].clone();
        updated["creationTime"] = current["creationTime"].clone();
        updated["lastModifiedTime"] = json!(now_ms());
        let db = self.lock()?;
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
        self.get_dataset(p, d)?;
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            db.execute_batch(&format!(
                "DROP SCHEMA {} {}",
                ident(&ns(p, d)),
                if cascade { "CASCADE" } else { "RESTRICT" }
            ))?;
            db.execute(
                "DELETE FROM bq_routines WHERE project=? AND dataset=?",
                params![p, d],
            )?;
            db.execute(
                "DELETE FROM bq_datasets WHERE project=? AND name=?",
                params![p, d],
            )?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result
    }
    pub fn create_routine(&self, p: &str, d: &str, mut v: Value) -> Result<Value> {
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
        let sql = routine_sql(p, d, &name, &v, false)?;
        let db = self.lock()?;
        let count: i64 = db.query_row(
            "SELECT count(*) FROM bq_routines WHERE project=? AND dataset=? AND name=?",
            params![p, d, name],
            |r| r.get(0),
        )?;
        if count != 0 {
            return Err(Error::Conflict("routine already exists".into()));
        }
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            db.execute_batch(&sql)?;
            db.execute(
                "INSERT INTO bq_routines VALUES (?,?,?,?)",
                params![p, d, name, v.to_string()],
            )?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result?;
        Ok(v)
    }
    pub fn get_routine(&self, p: &str, d: &str, name: &str) -> Result<Value> {
        let db = self.lock()?;
        let mut stmt = db
            .prepare("SELECT resource FROM bq_routines WHERE project=? AND dataset=? AND name=?")?;
        let mut rows = stmt.query(params![p, d, name])?;
        let row = rows
            .next()?
            .ok_or_else(|| Error::NotFound("routine not found".into()))?;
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
    pub fn update_routine(&self, p: &str, d: &str, name: &str, mut value: Value) -> Result<Value> {
        let current = self.get_routine(p, d, name)?;
        if !value.is_object() {
            return Err(Error::Invalid("resource must be an object".into()));
        }
        value.as_object_mut().unwrap().remove("__iam");
        value["routineReference"] = current["routineReference"].clone();
        value["creationTime"] = current["creationTime"].clone();
        value["lastModifiedTime"] = json!(now_ms());
        let sql = routine_sql(p, d, name, &value, true)?;
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            db.execute_batch(&sql)?;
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
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result?;
        value.as_object_mut().unwrap().remove("__iam");
        Ok(value)
    }
    pub fn delete_routine(&self, p: &str, d: &str, name: &str) -> Result<()> {
        self.get_routine(p, d, name)?;
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            db.execute_batch(&format!("DROP MACRO {}", tbl(p, d, name)))?;
            db.execute(
                "DELETE FROM bq_routines WHERE project=? AND dataset=? AND name=?",
                params![p, d, name],
            )?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result
    }
    pub fn create_table(&self, p: &str, d: &str, mut v: Value) -> Result<Value> {
        self.get_dataset(p, d)?;
        let t = v
            .pointer("/tableReference/tableId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Invalid("missing tableId".into()))?
            .to_owned();
        let view = v.get("view").filter(|v| !v.is_null()).is_some();
        let sql = if view {
            let query = v["view"]["query"]
                .as_str()
                .ok_or_else(|| Error::Invalid("missing view query".into()))?;
            let (query, _) =
                bq_sql::translate(p, Some(d), query).map_err(|e| Error::Invalid(e.into()))?;
            format!("CREATE VIEW {} AS {}", tbl(p, d, &t), query)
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
        v["tableReference"] = json!({"projectId":p,"datasetId":d,"tableId":t});
        v["id"] = json!(format!("{p}:{d}.{t}"));
        v["kind"] = json!("bigquery#table");
        v["selfLink"] = json!(format!(
            "https://www.googleapis.com/bigquery/v2/projects/{p}/datasets/{d}/tables/{t}"
        ));
        v["type"] = json!(if view { "VIEW" } else { "TABLE" });
        if v["location"].is_null() {
            v["location"] = self.get_dataset(p, d)?["location"].clone();
        }
        v["creationTime"] = json!(now_ms());
        v["lastModifiedTime"] = v["creationTime"].clone();
        let db = self.lock()?;
        let exists: i64 = db.query_row(
            "SELECT count(*) FROM information_schema.tables WHERE table_schema=? AND table_name=?",
            params![ns(p, d), t],
            |r| r.get(0),
        )?;
        if exists != 0 {
            return Err(Error::Conflict("table already exists".into()));
        }
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            db.execute_batch(&sql)?;
            set_resource(&db, p, d, &t, view, &v)?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result?;
        Ok(v)
    }
    pub fn get_table(&self, p: &str, d: &str, t: &str) -> Result<Value> {
        let db = self.lock()?;
        let kind: String = db.query_row("SELECT table_type FROM information_schema.tables WHERE table_schema=? AND table_name=?", params![ns(p,d),t], |r| r.get(0)).map_err(|_| Error::NotFound("table not found".into()))?;
        let columns: Vec<(String, String, String)> = {
            let mut stmt = db.prepare("SELECT column_name, data_type, is_nullable FROM information_schema.columns WHERE table_schema=? AND table_name=? ORDER BY ordinal_position")?;
            let rows = stmt.query_map(params![ns(p, d), t], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        if columns.is_empty() {
            return Err(Error::NotFound("table not found".into()));
        }
        let comment: Option<String> = if kind == "VIEW" {
            db.query_row(
                "SELECT comment FROM duckdb_views() WHERE schema_name=? AND view_name=?",
                params![ns(p, d), t],
                |r| r.get(0),
            )?
        } else {
            db.query_row(
                "SELECT comment FROM duckdb_tables() WHERE schema_name=? AND table_name=?",
                params![ns(p, d), t],
                |r| r.get(0),
            )?
        };
        let mut resource = match comment
            .as_deref()
            .and_then(|s| s.strip_prefix("bq-emulator:"))
        {
            Some(resource) => serde_json::from_str::<Value>(resource)
                .map_err(|e| Error::Internal(e.to_string()))?,
            None => {
                json!({"kind":"bigquery#table","id":format!("{p}:{d}.{t}"),"selfLink":format!("https://www.googleapis.com/bigquery/v2/projects/{p}/datasets/{d}/tables/{t}"),"type":if kind == "VIEW" {"VIEW"} else {"TABLE"},"tableReference":{"projectId":p,"datasetId":d,"tableId":t}})
            }
        };
        resource.as_object_mut().unwrap().remove("__iam");
        let existing = resource
            .pointer("/schema/fields")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let matches = |field: &&Value, name: &str, typ: &str, nullable: &str| {
            field["name"] == name
                && crate::types::sql_type(field).is_ok_and(|physical| {
                    normalize_type(&physical) == normalize_type(typ)
                        && ((field["mode"] == "REQUIRED") == (nullable == "NO"))
                })
        };
        let missing = columns.iter().any(|(name, typ, nullable)| {
            !existing
                .iter()
                .any(|field| matches(&field, name, typ, nullable))
        });
        let inferred = if missing {
            let mut stmt = db.prepare(&format!("SELECT * FROM {} LIMIT 0", tbl(p, d, t)))?;
            let stream = stmt.stream_arrow([])?;
            Some(stream.get_schema())
        } else {
            None
        };
        let fields: Vec<Value> = columns
            .iter()
            .enumerate()
            .map(|(index, (name, typ, nullable))| {
                if let Some(field) = existing
                    .iter()
                    .find(|field| matches(field, name, typ, nullable))
                {
                    return field.clone();
                }
                let mut field = crate::types::arrow_field(inferred.as_ref().unwrap().field(index));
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
    pub fn table_row_count(&self, p: &str, d: &str, t: &str) -> Result<u64> {
        let db = self.lock()?;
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
        let current = self.get_table(p, d, t)?;
        let mut updated = if replace { json!({}) } else { current.clone() };
        merge(&mut updated, patch)?;
        updated.as_object_mut().unwrap().remove("__iam");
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
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            if let Some(raw) = table_resource(&db, p, d, t, current["type"] == "VIEW")?
                && let Some(policy) = raw.get("__iam")
            {
                updated["__iam"] = policy.clone();
            }
            if current["type"] == "VIEW" {
                if updated["view"]["query"] != current["view"]["query"] {
                    let query = updated["view"]["query"]
                        .as_str()
                        .ok_or_else(|| Error::Invalid("missing view query".into()))?;
                    let (query, _) = bq_sql::translate(p, Some(d), query)
                        .map_err(|e| Error::Invalid(e.into()))?;
                    db.execute_batch(&format!(
                        "CREATE OR REPLACE VIEW {} AS {}",
                        tbl(p, d, t),
                        query
                    ))?;
                }
            } else if updated["schema"] != current["schema"] {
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
            set_resource(&db, p, d, t, current["type"] == "VIEW", &updated)?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result?;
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
        rows.map(|row| { let (t,kind)=row?; Ok(json!({"kind":"bigquery#table","id":format!("{p}:{d}.{t}"),"type":if kind == "VIEW" {"VIEW"} else {"TABLE"},"tableReference":{"projectId":p,"datasetId":d,"tableId":t}})) }).collect()
    }
    pub fn delete_table(&self, p: &str, d: &str, t: &str) -> Result<()> {
        let table = self.get_table(p, d, t)?;
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            db.execute_batch(&format!(
                "DROP {} {}",
                if table["type"] == "VIEW" {
                    "VIEW"
                } else {
                    "TABLE"
                },
                tbl(p, d, t)
            ))?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result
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
pub(super) fn column_definition(field: &Value) -> Result<String> {
    let name = field["name"]
        .as_str()
        .ok_or_else(|| Error::Invalid("missing field name".into()))?;
    let typ = crate::types::sql_type(field)?;
    Ok(format!(
        "{} {}{}",
        ident(name),
        typ,
        if field["mode"] == "REQUIRED" {
            " NOT NULL"
        } else {
            ""
        }
    ))
}

fn routine_sql(p: &str, d: &str, name: &str, value: &Value, replace: bool) -> Result<String> {
    if value["routineType"].as_str().unwrap_or("SCALAR_FUNCTION") != "SCALAR_FUNCTION"
        || value["language"].as_str().unwrap_or("SQL") != "SQL"
    {
        return Err(Error::Invalid(
            "only SQL scalar functions are supported".into(),
        ));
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
    let (body, params) =
        bq_sql::translate(p, Some(d), body).map_err(|e| Error::Invalid(e.into()))?;
    if !params.is_empty() {
        return Err(Error::Invalid(
            "routine body cannot contain query parameters".into(),
        ));
    }
    Ok(format!(
        "CREATE {}MACRO {}({}) AS ({})",
        if replace { "OR REPLACE " } else { "" },
        tbl(p, d, name),
        args.join(","),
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
fn normalize_type(typ: &str) -> String {
    typ.chars()
        .filter(|c| !c.is_whitespace() && *c != '"')
        .flat_map(char::to_uppercase)
        .collect()
}

fn table_resource(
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
            table_resource(&db, p, d, name, resource["type"] == "VIEW")?.unwrap_or(resource.clone())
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
            set_resource(&db, p, d, name, resource["type"] == "VIEW", &raw)?;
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
