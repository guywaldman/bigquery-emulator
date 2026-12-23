use crate::Engine;
use bigquerysql::catalog::{CatalogError, Table};
use bigquerysql::{Catalog, Column, SimpleTable, Type};
use std::sync::Arc;

type TableCache = std::collections::HashMap<(String, String, String), Arc<dyn Table>>;

pub(super) struct EngineCatalog<'a> {
    pub engine: &'a Engine,
    pub db: Option<&'a duckdb::Connection>,
    pub project: &'a str,
    pub dataset: Option<&'a str>,
    pub session: bool,
    pub tables: std::cell::RefCell<TableCache>,
}

impl Catalog for EngineCatalog<'_> {
    fn find_table(&self, path: &[&str]) -> Result<Arc<dyn Table>, CatalogError> {
        if self.session {
            return Err(CatalogError::NotFound);
        }
        let parts: Vec<&str> = path.iter().flat_map(|part| part.split('.')).collect();
        let (project, dataset, name) = match parts.as_slice() {
            [name] => (
                self.project,
                self.dataset.ok_or(CatalogError::NotFound)?,
                *name,
            ),
            [dataset, name] => (self.project, *dataset, *name),
            [project, dataset, name] => (*project, *dataset, *name),
            _ => return Err(CatalogError::NotFound),
        };
        let key = (project.to_owned(), dataset.to_owned(), name.to_owned());
        if let Some(table) = self.tables.borrow().get(&key) {
            return Ok(table.clone());
        }
        let guard = if self.db.is_none() {
            Some(self.engine.lock().map_err(|_| CatalogError::NotFound)?)
        } else {
            None
        };
        let db = self
            .db
            .or_else(|| guard.as_deref().map(|db| &**db))
            .ok_or(CatalogError::NotFound)?;
        let mut statement = db.prepare_cached(
            "SELECT CASE WHEN c.column_index=1 THEN t.comment END, c.column_name, c.data_type FROM duckdb_tables() t JOIN duckdb_columns() c ON t.database_oid=c.database_oid AND t.table_oid=c.table_oid WHERE t.database_name=current_database() AND t.schema_name=? AND t.table_name=? AND NOT t.temporary ORDER BY c.column_index"
        ).map_err(|_| CatalogError::NotFound)?;
        let rows = statement
            .query_map(
                duckdb::params![googlesql::ns(project, dataset), name],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .map_err(|_| CatalogError::NotFound)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| CatalogError::NotFound)?;
        if rows.is_empty() {
            let resource: Option<String> = db
                .query_row(
                    "SELECT resource FROM bq_empty_tables WHERE project=? AND dataset=? AND name=?",
                    duckdb::params![project, dataset, name],
                    |row| row.get(0),
                )
                .ok();
            if let Some(resource) =
                resource.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                && resource["type"] == "EXTERNAL"
                && let Some(fields) = resource["schema"]["fields"].as_array()
            {
                let columns = fields
                    .iter()
                    .map(|field| Some(Column::new(field["name"].as_str()?, field_type(field, 0)?)))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(CatalogError::NotFound)?;
                let table: Arc<dyn Table> = Arc::new(SimpleTable::new(
                    googlesql::tbl(project, dataset, name),
                    columns,
                ));
                self.tables.borrow_mut().insert(key, table.clone());
                return Ok(table);
            }
            return Err(CatalogError::NotFound);
        }
        let resource = rows[0]
            .0
            .as_deref()
            .and_then(|s| s.strip_prefix("bq-emulator:"))
            .map(serde_json::from_str::<serde_json::Value>)
            .transpose()
            .map_err(|_| CatalogError::NotFound)?;
        if let Some(resource) = &resource
            && (resource["type"] != "TABLE" || !resource["externalDataConfiguration"].is_null())
        {
            return Err(CatalogError::NotFound);
        }
        let fields = resource
            .as_ref()
            .and_then(|r| r.pointer("/schema/fields"))
            .and_then(|v| v.as_array());
        if fields.is_some_and(|fields| fields.len() != rows.len()) {
            return Err(CatalogError::NotFound);
        }
        let mut columns = Vec::with_capacity(rows.len());
        for (i, (_, name, physical)) in rows.iter().enumerate() {
            let ty = if let Some(fields) = fields {
                let field = &fields[i];
                if field["name"].as_str() != Some(name) {
                    return Err(CatalogError::NotFound);
                }
                let expected = crate::types::sql_type(field).map_err(|_| CatalogError::NotFound)?;
                if crate::catalog::normalize_type(&expected)
                    != crate::catalog::normalize_type(physical)
                {
                    return Err(CatalogError::NotFound);
                }
                field_type(field, 0).ok_or(CatalogError::NotFound)?
            } else {
                match physical.to_ascii_uppercase().as_str() {
                    "BIGINT" => Type::Int64,
                    "UBIGINT" => Type::Uint64,
                    "DOUBLE" => Type::Float64,
                    "BOOLEAN" => Type::Bool,
                    "VARCHAR" => Type::String,
                    "BLOB" => Type::Bytes,
                    "DATE" => Type::Date,
                    "TIME" => Type::Time,
                    "TIMESTAMP" => Type::Datetime,
                    "TIMESTAMP WITH TIME ZONE" => Type::Timestamp,
                    "DECIMAL(38,9)" => Type::Numeric,
                    "JSON" => Type::Json,
                    _ => return Err(CatalogError::NotFound),
                }
            };
            columns.push(Column::new(name.as_str(), ty));
        }
        let table: Arc<dyn Table> = Arc::new(SimpleTable::new(
            googlesql::tbl(project, dataset, name),
            columns,
        ));
        self.tables.borrow_mut().insert(key, table.clone());
        Ok(table)
    }
}

pub(super) fn scalar_type(name: &str) -> Option<Type> {
    Some(match name.to_ascii_uppercase().as_str() {
        "INTEGER" | "INT64" => Type::Int64,
        "BOOLEAN" | "BOOL" => Type::Bool,
        "STRING" => Type::String,
        "FLOAT" | "FLOAT64" => Type::Float64,
        "BYTES" => Type::Bytes,
        "DATE" => Type::Date,
        "TIME" => Type::Time,
        "DATETIME" => Type::Datetime,
        "TIMESTAMP" => Type::Timestamp,
        "NUMERIC" | "DECIMAL" => Type::Numeric,
        "BIGNUMERIC" | "BIGDECIMAL" => Type::BigNumeric,
        "JSON" => Type::Json,
        "GEOGRAPHY" => Type::Geography,
        "INTERVAL" => Type::Interval,
        _ => return None,
    })
}

fn field_type(field: &serde_json::Value, depth: usize) -> Option<Type> {
    if depth > 32 || field.get("precision").is_some() || field.get("scale").is_some() {
        return None;
    }
    let ty = match field["type"].as_str()?.to_ascii_uppercase().as_str() {
        "RECORD" | "STRUCT" => {
            let fields = field["fields"]
                .as_array()?
                .iter()
                .map(|f| {
                    Some(bigquerysql::types::StructField::named(
                        f["name"].as_str()?,
                        field_type(f, depth + 1)?,
                    ))
                })
                .collect::<Option<Vec<_>>>()?;
            Type::Struct(Arc::new(fields))
        }
        ty => scalar_type(ty)?,
    };
    Some(if field["mode"] == "REPEATED" {
        Type::Array(Arc::new(ty))
    } else {
        ty
    })
}

pub(super) fn parameter_type(value: &serde_json::Value, depth: usize) -> Option<Type> {
    if depth > 32 {
        return None;
    }
    match value["type"].as_str()?.to_ascii_uppercase().as_str() {
        "ARRAY" => Some(Type::Array(Arc::new(parameter_type(
            &value["arrayType"],
            depth + 1,
        )?))),
        "STRUCT" => {
            let fields = value["structTypes"]
                .as_array()?
                .iter()
                .map(|field| {
                    let ty = parameter_type(&field["type"], depth + 1)?;
                    Some(
                        match field["name"].as_str().filter(|name| !name.is_empty()) {
                            Some(name) => bigquerysql::types::StructField::named(name, ty),
                            None => bigquerysql::types::StructField::unnamed(ty),
                        },
                    )
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Type::Struct(Arc::new(fields)))
        }
        ty => scalar_type(ty),
    }
}

#[cfg(test)]
mod tests {
    use super::super::resolved_query;
    use crate::Engine;
    use serde_json::json;

    #[test]
    fn metadata_observes_table_replacement() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let config = json!({"defaultDataset":{"datasetId":"d"}});
        for (ty, value) in [("INTEGER", json!(7)), ("STRING", json!("seven"))] {
            engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"v","type":ty}]}})).unwrap();
            engine.insert("p", "d", "t", &[json!({"v":value})]).unwrap();
            let result = resolved_query(&engine, Some("d"), "SELECT v FROM t", &config);
            assert_eq!(result.schema["fields"][0]["type"], ty);
            assert_eq!(result.rows[0]["v"], value);
            engine.delete_table("p", "d", "t").unwrap();
        }
    }
    #[test]
    fn borrowed_connection_sees_uncommitted_catalog() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let db = engine.lock().unwrap().try_clone().unwrap();
        db.execute_batch(&format!(
            "BEGIN; CREATE TABLE {} (v BIGINT); INSERT INTO {} VALUES (7)",
            googlesql::tbl("p", "d", "t"),
            googlesql::tbl("p", "d", "t")
        ))
        .unwrap();
        let config = json!({});
        let prepared = super::super::Binder {
            engine: &engine,
            db: Some(&db),
            project: "p",
            dataset: Some("d"),
            config: &config,
        }
        .prepare("SELECT v FROM t", true)
        .unwrap();
        assert!(prepared.route == super::super::Route::Resolved);
        let value: i64 = db.query_row(&prepared.sql, [], |row| row.get(0)).unwrap();
        assert_eq!(value, 7);
        db.execute_batch("ROLLBACK").unwrap();
    }
    #[test]
    fn view_create_and_update_prepare_catalog_queries() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"v","type":"INTEGER"}]}})).unwrap();
        engine.insert("p", "d", "t", &[json!({"v":7})]).unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"v"},"view":{"query":"SELECT v + 1 AS n FROM t"}})).unwrap();
        let result = engine.query("p", "SELECT n FROM d.v", &json!({})).unwrap();
        assert_eq!(result.rows, vec![json!({"n":8})]);
        assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
        engine
            .update_table(
                "p",
                "d",
                "v",
                json!({"view":{"query":"SELECT CAST(v AS STRING) AS n FROM t"}}),
                false,
            )
            .unwrap();
        let result = engine.query("p", "SELECT n FROM d.v", &json!({})).unwrap();
        assert_eq!(result.rows, vec![json!({"n":"7"})]);
        assert_eq!(result.schema["fields"][0]["type"], "STRING");
    }
}
