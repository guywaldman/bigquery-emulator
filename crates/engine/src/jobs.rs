use super::{Engine, Error, Result, transaction};
use googlesql::{ns, tbl};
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
        if t.ends_with("$__PARTITIONS_SUMMARY__") {
            return Err(Error::Invalid("Partition summaries are read-only".into()));
        }
        let (t, decorator) = t
            .split_once('$')
            .map_or((t, None), |(base, day)| (base, Some(day)));
        let _creation_guard = self.table_creation_lock(p, d, t)?;
        let existing = match self.get_table(p, d, t) {
            Ok(table) => Some(table),
            Err(Error::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        if existing.as_ref().is_some_and(super::catalog::is_view) {
            return Err(Error::Invalid("Views are read-only".into()));
        }
        let t = existing
            .as_ref()
            .and_then(|table| table["tableReference"]["tableId"].as_str())
            .unwrap_or(t);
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
        let empty_existing = existing.as_ref().is_some_and(|table| {
            table["schema"]["fields"]
                .as_array()
                .is_some_and(Vec::is_empty)
        });
        if let Some(dest) = &existing
            && !empty_existing
            && !same_fields(&schema["fields"], &dest["schema"]["fields"])
        {
            return Err(Error::Invalid(
                "source and destination schemas differ".into(),
            ));
        }
        let fields = existing
            .as_ref()
            .filter(|_| !empty_existing)
            .and_then(|table| table["schema"]["fields"].as_array())
            .unwrap_or(fields);
        let columns = fields
            .iter()
            .map(super::catalog::column_definition)
            .collect::<Result<Vec<_>>>()?;
        let disposition = write_disposition(config)?;
        let ingestion = existing.as_ref().is_some_and(|table| {
            table["timePartitioning"].is_object() && table["timePartitioning"]["field"].is_null()
        });
        let field_partition = match (decorator, &existing) {
            (Some(id), Some(table)) if !ingestion => super::partition::field_predicate(table, id)?,
            _ => None,
        };
        if decorator.is_some() && !ingestion && field_partition.is_none() {
            return Err(Error::Invalid(
                "partition decorator requires an ingestion-time partitioned table".into(),
            ));
        }
        if decorator.is_some()
            && ingestion
            && existing.as_ref().is_some_and(|table| {
                table["timePartitioning"]["type"].as_str().unwrap_or("DAY") != "DAY"
            })
        {
            return Err(Error::Invalid(
                "unsupported ingestion partition granularity".into(),
            ));
        }
        if ingestion
            && fields.iter().any(|field| {
                field["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case("rowid"))
            })
        {
            return Err(Error::Invalid(
                "ingestion partition tracking does not support a rowid column".into(),
            ));
        }
        let partition_day = if ingestion {
            let date = if let Some(day) = decorator {
                if day.len() != 8 || !day.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(Error::Invalid("invalid partition decorator".into()));
                }
                chrono::NaiveDate::parse_from_str(day, "%Y%m%d")
                    .map_err(|_| Error::Invalid("invalid partition decorator".into()))?
            } else {
                chrono::Utc::now().date_naive()
            };
            Some(date.format("%Y-%m-%d").to_string())
        } else {
            None
        };
        if partition_day.is_some() {
            self.partitions_present
                .store(true, std::sync::atomic::Ordering::Release);
        }
        let _history_mutation =
            self.history_scope(super::history::Scope::Track((p.into(), d.into(), t.into())))?;
        let db = self.lock()?;
        let started = super::history::now();
        let prior_count =
            if fields.len() > super::history::MAX_FIELDS || rows.len() > super::history::MAX_ROWS {
                None
            } else if existing.is_some() && !empty_existing {
                db.query_row(
                    &format!("SELECT count(*) FROM {}", tbl(p, d, t)),
                    [],
                    |row| row.get::<_, u64>(0),
                )
                .ok()
            } else {
                Some(0)
            };
        let mut partition_start = None;
        transaction(&db, || {
            let stage = if let Some(predicate) = &field_partition {
                let id: String = db.query_row(
                    "SELECT replace(CAST(uuid() AS VARCHAR), '-', '')",
                    [],
                    |row| row.get(0),
                )?;
                let name = format!("__bq_partition_{id}");
                db.execute_batch(&format!(
                    "CREATE TEMP TABLE {} ({})",
                    googlesql::ident(&name),
                    columns.join(",")
                ))?;
                Self::append_rows(&db, "", &name, fields, rows.iter())?;
                let invalid: i64 = db.query_row(
                    &format!(
                        "SELECT count(*) FROM temp.main.{} WHERE NOT coalesce(({predicate}),false)",
                        googlesql::ident(&name)
                    ),
                    [],
                    |row| row.get(0),
                )?;
                if invalid != 0 {
                    return Err(Error::Invalid(
                        "rows do not match destination partition".into(),
                    ));
                }
                Some(name)
            } else {
                None
            };
            if existing.is_some() && !empty_existing {
                if let (Some(_), Some(day)) = (decorator, &partition_day) {
                    super::partition::prepare_partition(&db, p, d, t, day, disposition)?;
                } else if let Some(predicate) = &field_partition {
                    prepare_field_partition(&db, &tbl(p, d, t), predicate, disposition)?;
                } else {
                    prepare_existing(&db, &tbl(p, d, t), disposition)?;
                }
            } else {
                db.execute_batch(&format!(
                    "CREATE TABLE {} ({})",
                    tbl(p, d, t),
                    columns.join(",")
                ))?;
                let time = super::catalog::now_ms();
                let mut resource = existing.clone().unwrap_or_else(|| json!({"kind":"bigquery#table", "id":format!("{p}:{d}.{t}"), "selfLink":format!("https://www.googleapis.com/bigquery/v2/projects/{p}/datasets/{d}/tables/{t}"), "tableReference":{"projectId":p,"datasetId":d,"tableId":t}, "type":"TABLE", "location":dataset["location"], "creationTime":time, "lastModifiedTime":time}));
                resource["schema"] = schema.clone();
                super::catalog::set_resource(&db, p, d, t, false, &resource)?;
                if empty_existing {
                    db.execute(
                        "DELETE FROM bq_empty_tables WHERE project=? AND dataset=? AND name=?",
                        duckdb::params![p, d, t],
                    )?;
                }
            }
            if partition_day.is_some() {
                partition_start = Some(super::partition::append_start(
                    &db,
                    p,
                    d,
                    t,
                    disposition == "WRITE_TRUNCATE" && decorator.is_none(),
                )?);
            }
            if let Some(stage) = stage {
                db.execute_batch(&format!(
                    "INSERT INTO {} SELECT * FROM temp.main.{}; DROP TABLE temp.main.{}",
                    tbl(p, d, t),
                    googlesql::ident(&stage),
                    googlesql::ident(&stage)
                ))?;
            } else {
                Self::append_rows(&db, &ns(p, d), t, fields, rows.iter())?;
            }
            Ok(())
        })?;
        if let (Some(start), Some(day)) = (partition_start, &partition_day)
            && transaction(&db, || {
                super::partition::append_finish(&db, p, d, t, start, rows.len(), day)
            })
            .is_err()
        {
            tracing::warn!(
                operation = "partition_metadata",
                "Partition metadata unavailable after committed load"
            );
        }
        if disposition != "WRITE_APPEND"
            || !prior_count.is_some_and(|count| {
                count.saturating_add(rows.len() as u64) <= super::history::MAX_ROWS as u64
            })
        {
            if let Ok(mut history) = self.history.lock() {
                history.invalidate(p, d, t);
            }
            return Ok(());
        }
        let key = (p.into(), d.into(), t.into());
        let capture = super::history::capture(&db, &key, schema);
        let ended = super::history::now();
        if let Ok(mut history) = self.history.lock() {
            if let Some(snapshot) = capture {
                history.record(key, started, ended, snapshot, true);
            } else {
                history.invalidate(p, d, t);
            }
        }
        Ok(())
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
        let (p, d, target) = destination;
        let (t, decorator) = target
            .split_once('$')
            .map_or((target, None), |(t, id)| (t, Some(id)));
        let _creation_guard = self.table_creation_lock(p, d, t)?;
        self.get_dataset(p, d)?;
        let existing = match self.get_table(p, d, t) {
            Ok(table) => Some(table),
            Err(Error::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        if existing.is_none() && config["createDisposition"] == "CREATE_NEVER" {
            return Err(Error::NotFound("destination table not found".into()));
        }
        if decorator.is_some() && existing.is_none() {
            return Err(Error::NotFound("destination table not found".into()));
        }
        let ingestion = existing.as_ref().is_some_and(|table| {
            table["timePartitioning"].is_object() && table["timePartitioning"]["field"].is_null()
        });
        let destination_day = if ingestion {
            decorator
                .map(|day| parse_day(day).map(|date| date.format("%Y-%m-%d").to_string()))
                .transpose()?
        } else {
            None
        };
        let field_partition = match (decorator, &existing) {
            (Some(id), Some(table)) if !ingestion => super::partition::field_predicate(table, id)?,
            _ => None,
        };
        if decorator.is_some() && destination_day.is_none() && field_partition.is_none() {
            return Err(Error::Invalid("destination is not partitioned".into()));
        }
        let mut first_schema = None;
        let mut selects = Vec::new();
        for &(sp, sd, st) in sources {
            let (st, source_id) = st
                .split_once('$')
                .map_or((st, None), |(t, id)| (t, Some(id)));
            if (sp, sd, st) == (p, d, t) {
                return Err(Error::Invalid(
                    "source and destination tables must differ".into(),
                ));
            }
            let source = self.get_table(sp, sd, st)?;
            let source_sql = if let Some(id) = source_id {
                if let Some(predicate) = super::partition::field_predicate(&source, id)? {
                    if field_partition.is_some()
                        && (Some(id) != decorator
                            || existing.as_ref().is_some_and(|dest| {
                                dest["timePartitioning"] != source["timePartitioning"]
                                    || dest["rangePartitioning"] != source["rangePartitioning"]
                            }))
                    {
                        return Err(Error::Invalid(
                            "source and destination partitions differ".into(),
                        ));
                    }
                    format!("SELECT * FROM {} WHERE {predicate}", tbl(sp, sd, st))
                } else if source["timePartitioning"].is_object()
                    && source["timePartitioning"]["field"].is_null()
                {
                    let day = parse_day(id)?.format("%Y-%m-%d");
                    format!(
                        "{} WHERE _PARTITIONDATE=DATE '{day}'",
                        self.ingestion_partition_source(sp, sd, st)?
                    )
                } else {
                    return Err(Error::Invalid("source is not partitioned".into()));
                }
            } else {
                if field_partition.is_some() {
                    return Err(Error::Invalid("source partition required".into()));
                }
                format!("SELECT * FROM {}", tbl(sp, sd, st))
            };
            selects.push(source_sql);
            let fields = &source["schema"]["fields"];
            if let Some(first) = &first_schema
                && !same_fields(first, fields)
            {
                return Err(Error::Invalid("source schemas differ".into()));
            }
            if let Some(dest) = &existing
                && !same_fields(fields, &dest["schema"]["fields"])
            {
                return Err(Error::Invalid(
                    "source and destination schemas differ".into(),
                ));
            }
            if first_schema.is_none() {
                first_schema = Some(fields.clone());
            }
        }
        let select = selects.join(" UNION ALL ");
        let disposition = write_disposition(config)?;
        let _history_mutation = if destination_day.is_some() {
            self.history_scope(super::history::Scope::Track((p.into(), d.into(), t.into())))?
        } else {
            self.history_table_mutation(p, d, t)?
        };
        let db = self.lock()?;
        let mut partition_start = None;
        let mut copied = 0usize;
        transaction(&db, || {
            if existing.is_some() {
                if let Some(predicate) = &field_partition {
                    let invalid: i64 = db.query_row(&format!("SELECT count(*) FROM ({select}) AS source WHERE NOT coalesce(({predicate}),false)"), [], |row| row.get(0))?;
                    if invalid != 0 {
                        return Err(Error::Invalid(
                            "rows do not match destination partition".into(),
                        ));
                    }
                    prepare_field_partition(&db, &tbl(p, d, t), predicate, disposition)?;
                } else if let Some(day) = &destination_day {
                    super::partition::prepare_partition(&db, p, d, t, day, disposition)?;
                    copied =
                        db.query_row(&format!("SELECT count(*) FROM ({select})"), [], |row| {
                            row.get(0)
                        })?;
                    partition_start = Some(super::partition::append_start(&db, p, d, t, false)?);
                } else {
                    prepare_existing(&db, &tbl(p, d, t), disposition)?;
                }
                db.execute_batch(&format!("INSERT INTO {} {}", tbl(p, d, t), select))?;
            } else {
                db.execute_batch(&format!("CREATE TABLE {} AS {}", tbl(p, d, t), select))?;
            }
            Ok(())
        })?;
        if let (Some(start), Some(day)) = (partition_start, destination_day)
            && transaction(&db, || {
                super::partition::append_finish(&db, p, d, t, start, copied, &day)
            })
            .is_err()
        {
            tracing::warn!(
                operation = "partition_metadata",
                "Partition metadata unavailable after committed copy"
            );
        }
        Ok(())
    }
}

fn parse_day(day: &str) -> Result<chrono::NaiveDate> {
    if day.len() != 8 || !day.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::Invalid("invalid partition decorator".into()));
    }
    chrono::NaiveDate::parse_from_str(day, "%Y%m%d")
        .map_err(|_| Error::Invalid("invalid partition decorator".into()))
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

fn prepare_field_partition(
    db: &duckdb::Connection,
    table: &str,
    predicate: &str,
    disposition: &str,
) -> Result<()> {
    if disposition == "WRITE_EMPTY" {
        let exists: bool = db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE {predicate})"),
            [],
            |row| row.get(0),
        )?;
        if exists {
            return Err(Error::Conflict("destination partition is not empty".into()));
        }
    } else if disposition == "WRITE_TRUNCATE" {
        db.execute_batch(&format!("DELETE FROM {table} WHERE {predicate}"))?;
    }
    Ok(())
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
