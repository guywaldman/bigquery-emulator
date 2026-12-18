use super::{Engine, Error, Result};
use bq_sql::tbl;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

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
        let stage = format!("_bq_stage_{}", NEXT_STAGE.fetch_add(1, Ordering::Relaxed));
        self.create_table(
            p,
            d,
            json!({"tableReference":{"tableId":stage},"schema":schema}),
        )?;
        let result = (|| {
            self.insert(p, d, &stage, rows)?;
            self.copy_job_table((p, d, &stage), (p, d, t), config)
        })();
        let _ = self.delete_table(p, d, &stage);
        result
    }
    pub fn copy_job_table(
        &self,
        source: (&str, &str, &str),
        destination: (&str, &str, &str),
        config: &Value,
    ) -> Result<()> {
        let (sp, sd, st) = source;
        let (p, d, t) = destination;
        let source_table = self.get_table(sp, sd, st)?;
        self.get_dataset(p, d)?;
        let existing = match self.get_table(p, d, t) {
            Ok(table) => Some(table),
            Err(Error::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        if existing.is_none() && config["createDisposition"] == "CREATE_NEVER" {
            return Err(Error::NotFound("destination table not found".into()));
        }
        if let Some(dest) = &existing
            && !same_fields(&source_table["schema"]["fields"], &dest["schema"]["fields"])
        {
            return Err(Error::Invalid(
                "source and destination schemas differ".into(),
            ));
        }
        if sp == p && sd == d && st == t {
            return Err(Error::Invalid(
                "source and destination tables must differ".into(),
            ));
        }
        let disposition = config["writeDisposition"].as_str().unwrap_or("WRITE_EMPTY");
        if !matches!(
            disposition,
            "WRITE_EMPTY" | "WRITE_TRUNCATE" | "WRITE_APPEND"
        ) {
            return Err(Error::Invalid("invalid writeDisposition".into()));
        }
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            if existing.is_some() {
                if disposition == "WRITE_EMPTY" {
                    let count: i64 =
                        db.query_row(&format!("SELECT count(*) FROM {}", tbl(p, d, t)), [], |r| {
                            r.get(0)
                        })?;
                    if count > 0 {
                        return Err(Error::Conflict("destination table is not empty".into()));
                    }
                }
                if disposition == "WRITE_TRUNCATE" {
                    db.execute_batch(&format!("DELETE FROM {}", tbl(p, d, t)))?;
                }
                db.execute_batch(&format!(
                    "INSERT INTO {} SELECT * FROM {}",
                    tbl(p, d, t),
                    tbl(sp, sd, st)
                ))?;
            } else {
                db.execute_batch(&format!(
                    "CREATE TABLE {} AS SELECT * FROM {}",
                    tbl(p, d, t),
                    tbl(sp, sd, st)
                ))?;
            }
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?;
        } else {
            db.execute_batch("ROLLBACK")?;
        }
        result
    }
}

fn same_fields(a: &Value, b: &Value) -> bool {
    match (a.as_array(), b.as_array()) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    a["name"] == b["name"]
                        && a["type"] == b["type"]
                        && a["mode"] == b["mode"]
                        && same_fields(&a["fields"], &b["fields"])
                })
        }
        _ => false,
    }
}

pub fn schema_from_arrow(schema: &arrow_schema::Schema) -> Value {
    json!({"fields":schema.fields().iter().map(|field|crate::types::arrow_field(field)).collect::<Vec<_>>()})
}
