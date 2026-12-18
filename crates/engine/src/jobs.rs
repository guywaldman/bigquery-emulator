use super::{Engine, Error, Result};
use bq_sql::{ns, tbl};
use serde_json::{Value, json};

impl Engine {
    pub fn write_job_rows(
        &self,
        p: &str,
        d: &str,
        t: &str,
        schema: &Value,
        rows: &[Value],
        config: &Value,
    ) -> Result<()> {
        let existing = match self.get_table(p, d, t) {
            Ok(table) => Some(table),
            Err(Error::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        if existing.is_none() && config["createDisposition"] == "CREATE_NEVER" {
            return Err(Error::NotFound("destination table not found".into()));
        }
        let schema = if schema.is_object() {
            schema
        } else {
            existing
                .as_ref()
                .map(|v| &v["schema"])
                .ok_or_else(|| Error::Invalid("schema required".into()))?
        };
        let dataset = self.get_dataset(p, d)?;
        let fields = schema["fields"]
            .as_array()
            .ok_or_else(|| Error::Invalid("schema fields required".into()))?;
        if let Some(dest) = &existing
            && !same_fields(&schema["fields"], &dest["schema"]["fields"])
        {
            return Err(Error::Invalid(
                "source and destination schemas differ".into(),
            ));
        }
        let columns = fields
            .iter()
            .map(super::catalog::column_definition)
            .collect::<Result<Vec<_>>>()?;
        let disposition = write_disposition(config)?;
        let db = self.lock()?;
        transaction(&db, || {
            if existing.is_some() {
                prepare_existing(&db, &tbl(p, d, t), disposition)?;
            } else {
                db.execute_batch(&format!(
                    "CREATE TABLE {} ({})",
                    tbl(p, d, t),
                    columns.join(",")
                ))?;
                let time = super::catalog::now_ms();
                let resource = json!({"kind":"bigquery#table", "id":format!("{p}:{d}.{t}"), "selfLink":format!("https://www.googleapis.com/bigquery/v2/projects/{p}/datasets/{d}/tables/{t}"), "tableReference":{"projectId":p,"datasetId":d,"tableId":t}, "type":"TABLE", "location":dataset["location"], "creationTime":time, "lastModifiedTime":time, "schema":schema});
                super::catalog::set_resource(&db, p, d, t, false, &resource)?;
            }
            Self::append_rows(&db, &ns(p, d), t, fields, rows.iter())
        })
    }
    pub fn copy_job_table(
        &self,
        source: (&str, &str, &str),
        destination: (&str, &str, &str),
        config: &Value,
    ) -> Result<()> {
        self.copy_job_tables(&[source], destination, config)
    }
    pub fn copy_job_tables(
        &self,
        sources: &[(&str, &str, &str)],
        destination: (&str, &str, &str),
        config: &Value,
    ) -> Result<()> {
        if sources.is_empty() || sources.len() > 128 {
            return Err(Error::Invalid("one to 128 source tables required".into()));
        }
        let (p, d, t) = destination;
        self.get_dataset(p, d)?;
        let existing = match self.get_table(p, d, t) {
            Ok(table) => Some(table),
            Err(Error::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        if existing.is_none() && config["createDisposition"] == "CREATE_NEVER" {
            return Err(Error::NotFound("destination table not found".into()));
        }
        let mut first_schema = None;
        for &(sp, sd, st) in sources {
            if (sp, sd, st) == destination {
                return Err(Error::Invalid(
                    "source and destination tables must differ".into(),
                ));
            }
            let source = self.get_table(sp, sd, st)?;
            let fields = source["schema"]["fields"].clone();
            if let Some(first) = &first_schema
                && !same_fields(first, &fields)
            {
                return Err(Error::Invalid("source schemas differ".into()));
            }
            if let Some(dest) = &existing
                && !same_fields(&fields, &dest["schema"]["fields"])
            {
                return Err(Error::Invalid(
                    "source and destination schemas differ".into(),
                ));
            }
            first_schema = Some(fields);
        }
        let select = sources
            .iter()
            .map(|(sp, sd, st)| format!("SELECT * FROM {}", tbl(sp, sd, st)))
            .collect::<Vec<_>>()
            .join(" UNION ALL ");
        let disposition = write_disposition(config)?;
        let db = self.lock()?;
        transaction(&db, || {
            if existing.is_some() {
                prepare_existing(&db, &tbl(p, d, t), disposition)?;
                db.execute_batch(&format!("INSERT INTO {} {}", tbl(p, d, t), select))?;
            } else {
                db.execute_batch(&format!("CREATE TABLE {} AS {}", tbl(p, d, t), select))?;
            }
            Ok(())
        })
    }
}

fn write_disposition(config: &Value) -> Result<&str> {
    let disposition = config["writeDisposition"].as_str().unwrap_or("WRITE_EMPTY");
    if matches!(
        disposition,
        "WRITE_EMPTY" | "WRITE_TRUNCATE" | "WRITE_APPEND"
    ) {
        Ok(disposition)
    } else {
        Err(Error::Invalid("invalid writeDisposition".into()))
    }
}
fn prepare_existing(db: &duckdb::Connection, table: &str, disposition: &str) -> Result<()> {
    if disposition == "WRITE_EMPTY" {
        let count: i64 =
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
        if count > 0 {
            return Err(Error::Conflict("destination table is not empty".into()));
        }
    } else if disposition == "WRITE_TRUNCATE" {
        db.execute_batch(&format!("DELETE FROM {table}"))?;
    }
    Ok(())
}
fn transaction(db: &duckdb::Connection, operation: impl FnOnce() -> Result<()>) -> Result<()> {
    db.execute_batch("BEGIN")?;
    let result = operation();
    if result.is_ok() {
        db.execute_batch("COMMIT")?;
    } else {
        db.execute_batch("ROLLBACK")?;
    }
    result
}

fn same_fields(a: &Value, b: &Value) -> bool {
    match (a.as_array(), b.as_array()) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    a["name"] == b["name"]
                        && a["type"] == b["type"]
                        && a["mode"]
                            .as_str()
                            .unwrap_or("NULLABLE")
                            .eq_ignore_ascii_case(b["mode"].as_str().unwrap_or("NULLABLE"))
                        && same_fields(&a["fields"], &b["fields"])
                })
        }
        _ => false,
    }
}

pub fn schema_from_arrow(schema: &arrow_schema::Schema) -> Value {
    json!({"fields":schema.fields().iter().map(|field|crate::types::arrow_field(field)).collect::<Vec<_>>()})
}
