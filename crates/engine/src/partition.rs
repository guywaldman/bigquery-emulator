use crate::{Error, Result};
use duckdb::{Connection, OptionalExt, params};
use googlesql::tbl;

const MAX_SPANS: i64 = 10_000;

pub(crate) fn field_predicate(
    table: &serde_json::Value,
    decorator: &str,
) -> Result<Option<String>> {
    let time = &table["timePartitioning"];
    let range = &table["rangePartitioning"];
    if let Some(field) = time["field"].as_str() {
        let (len, parse, format) = match time["type"].as_str().unwrap_or("DAY") {
            "HOUR" => (10, "%Y%m%d%H", "%Y%m%d%H"),
            "DAY" => (8, "%Y%m%d", "%Y%m%d"),
            "MONTH" => (6, "%Y%m", "%Y%m"),
            "YEAR" => (4, "%Y", "%Y"),
            _ => return Err(Error::Invalid("invalid partition granularity".into())),
        };
        if decorator.len() != len || !decorator.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Invalid("invalid partition decorator".into()));
        }
        let valid = match len {
            10 => chrono::NaiveDateTime::parse_from_str(
                &format!("{decorator}0000"),
                &format!("{parse}%M%S"),
            )
            .is_ok(),
            8 => chrono::NaiveDate::parse_from_str(decorator, parse).is_ok(),
            6 => chrono::NaiveDate::parse_from_str(&format!("{decorator}01"), "%Y%m%d").is_ok(),
            _ => chrono::NaiveDate::parse_from_str(&format!("{decorator}0101"), "%Y%m%d").is_ok(),
        };
        if !valid {
            return Err(Error::Invalid("invalid partition decorator".into()));
        }
        return Ok(Some(format!(
            "strftime(CAST({} AS TIMESTAMP), '{format}') = '{decorator}'",
            googlesql::ident(field)
        )));
    }
    if let Some(field) = range["field"].as_str() {
        let number = |value: &serde_json::Value| {
            value
                .as_i64()
                .or_else(|| value.as_str().and_then(|v| v.parse().ok()))
        };
        let start = number(&range["range"]["start"])
            .ok_or_else(|| Error::Invalid("invalid partition range".into()))?;
        let end = number(&range["range"]["end"])
            .ok_or_else(|| Error::Invalid("invalid partition range".into()))?;
        let interval = number(&range["range"]["interval"])
            .filter(|n| *n > 0)
            .ok_or_else(|| Error::Invalid("invalid partition range".into()))?;
        let value = decorator
            .parse::<i64>()
            .map_err(|_| Error::Invalid("invalid partition decorator".into()))?;
        if value < start
            || value >= end
            || (i128::from(value) - i128::from(start)) % i128::from(interval) != 0
        {
            return Err(Error::Invalid("invalid partition decorator".into()));
        }
        let upper = (i128::from(value) + i128::from(interval)).min(i128::from(end));
        let field = googlesql::ident(field);
        return Ok(Some(format!("{field} >= {value} AND {field} < {upper}")));
    }
    Ok(None)
}

pub(crate) fn initialize(db: &Connection) -> Result<bool> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS bq_partition_state (project VARCHAR, dataset VARCHAR, table_name VARCHAR, valid BOOLEAN, generation BIGINT, epoch UUID, PRIMARY KEY(project,dataset,table_name)); CREATE TABLE IF NOT EXISTS bq_partition_spans (project VARCHAR, dataset VARCHAR, table_name VARCHAR, first_row BIGINT, last_row BIGINT, day DATE)")?;
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bq_partition_state)",
        [],
        |row| row.get(0),
    )?)
}

pub(crate) fn invalidate(db: &Connection, target: Option<(&str, &str, &str)>) -> Result<()> {
    if let Some((p, d, t)) = target {
        db.execute("UPDATE bq_partition_state SET valid=false WHERE project=? AND dataset=? AND table_name=?", params![p,d,t])?;
    } else {
        db.execute_batch("UPDATE bq_partition_state SET valid=false")?;
    }
    Ok(())
}

pub(crate) fn invalidate_dataset(db: &Connection, p: &str, d: &str) -> Result<()> {
    db.execute(
        "UPDATE bq_partition_state SET valid=false WHERE project=? AND dataset=?",
        params![p, d],
    )?;
    Ok(())
}
pub(crate) fn remove_dataset(db: &Connection, p: &str, d: &str) -> Result<()> {
    db.execute(
        "DELETE FROM bq_partition_state WHERE project=? AND dataset=?",
        params![p, d],
    )?;
    db.execute(
        "DELETE FROM bq_partition_spans WHERE project=? AND dataset=?",
        params![p, d],
    )?;
    Ok(())
}

pub(crate) fn remove(db: &Connection, p: &str, d: &str, t: &str) -> Result<()> {
    db.execute(
        "DELETE FROM bq_partition_state WHERE project=? AND dataset=? AND table_name=?",
        params![p, d, t],
    )?;
    db.execute(
        "DELETE FROM bq_partition_spans WHERE project=? AND dataset=? AND table_name=?",
        params![p, d, t],
    )?;
    Ok(())
}

pub(crate) fn prepare_partition(
    db: &Connection,
    p: &str,
    d: &str,
    t: &str,
    day: &str,
    disposition: &str,
) -> Result<()> {
    let count: i64 = db.query_row(
        &format!("SELECT count(*) FROM {}", tbl(p, d, t)),
        [],
        |row| row.get(0),
    )?;
    if count != 0 {
        spans(db, p, d, t)?;
    }
    let predicate = "project=? AND dataset=? AND table_name=? AND day=CAST(? AS DATE)";
    if disposition == "WRITE_EMPTY" {
        let exists: bool = db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM bq_partition_spans WHERE {predicate})"),
            params![p, d, t, day],
            |row| row.get(0),
        )?;
        if exists {
            return Err(Error::Conflict("destination partition is not empty".into()));
        }
    } else if disposition == "WRITE_TRUNCATE" {
        db.execute(&format!("DELETE FROM {} WHERE rowid IN (SELECT b.rowid FROM {} b JOIN bq_partition_spans s ON b.rowid BETWEEN s.first_row AND s.last_row WHERE s.project=? AND s.dataset=? AND s.table_name=? AND s.day=CAST(? AS DATE))", tbl(p,d,t), tbl(p,d,t)), params![p,d,t,day])?;
        db.execute(
            &format!("DELETE FROM bq_partition_spans WHERE {predicate}"),
            params![p, d, t, day],
        )?;
    }
    Ok(())
}

pub(crate) fn append_start(
    db: &Connection,
    p: &str,
    d: &str,
    t: &str,
    truncate: bool,
) -> Result<i64> {
    if truncate {
        db.execute(
            "DELETE FROM bq_partition_spans WHERE project=? AND dataset=? AND table_name=?",
            params![p, d, t],
        )?;
        db.execute(
            "DELETE FROM bq_partition_state WHERE project=? AND dataset=? AND table_name=?",
            params![p, d, t],
        )?;
    }
    let name = tbl(p, d, t);
    let (count, maximum): (i64, Option<i64>) = db.query_row(
        &format!("SELECT count(*), max(rowid) FROM {name}"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let valid: Option<bool> = db
        .query_row(
            "SELECT valid FROM bq_partition_state WHERE project=? AND dataset=? AND table_name=?",
            params![p, d, t],
            |row| row.get(0),
        )
        .optional()?;
    match valid {
        Some(true) => {}
        None if count == 0 => {
            db.execute(
                "INSERT INTO bq_partition_state VALUES (?,?,?,true,0,uuid())",
                params![p, d, t],
            )?;
        }
        _ => {
            return Err(Error::Invalid(
                "ingestion partition metadata unavailable".into(),
            ));
        }
    }
    let spans: i64 = db.query_row(
        "SELECT count(*) FROM bq_partition_spans WHERE project=? AND dataset=? AND table_name=?",
        params![p, d, t],
        |row| row.get(0),
    )?;
    if spans >= MAX_SPANS {
        return Err(Error::Invalid(
            "ingestion partition span limit exceeded".into(),
        ));
    }
    db.execute(
        "UPDATE bq_partition_state SET valid=false WHERE project=? AND dataset=? AND table_name=?",
        params![p, d, t],
    )?;
    Ok(maximum.unwrap_or(-1))
}

pub(crate) fn append_finish(
    db: &Connection,
    p: &str,
    d: &str,
    t: &str,
    previous: i64,
    count: usize,
    day: &str,
) -> Result<()> {
    if count == 0 {
        db.execute("UPDATE bq_partition_state SET valid=true, generation=generation+1 WHERE project=? AND dataset=? AND table_name=?", params![p,d,t])?;
        return Ok(());
    }
    let name = tbl(p, d, t);
    let (actual, first, last): (u64, Option<i64>, Option<i64>) = db.query_row(
        &format!("SELECT count(*), min(rowid), max(rowid) FROM {name} WHERE rowid > ?"),
        [previous],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let (first, last) = first
        .zip(last)
        .ok_or_else(|| Error::Invalid("ingestion partition coverage unavailable".into()))?;
    if actual != count as u64 || last - first + 1 != count as i64 {
        return Err(Error::Invalid(
            "ingestion partition coverage unavailable".into(),
        ));
    }
    db.execute("UPDATE bq_partition_state SET valid=true, generation=generation+1 WHERE project=? AND dataset=? AND table_name=?", params![p,d,t])?;
    db.execute(
        "INSERT INTO bq_partition_spans VALUES (?,?,?,?,?,CAST(? AS DATE))",
        params![p, d, t, first, last, day],
    )?;
    Ok(())
}

pub(crate) fn spans(db: &Connection, p: &str, d: &str, t: &str) -> Result<(i64, String)> {
    let state: Option<(bool,i64,String)> = db
        .query_row(
            "SELECT valid,generation,CAST(epoch AS VARCHAR) FROM bq_partition_state WHERE project=? AND dataset=? AND table_name=?",
            params![p, d, t],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        )
        .optional()?;
    let Some((true, generation, epoch)) = state else {
        return Err(Error::Invalid(
            "ingestion partition metadata unavailable".into(),
        ));
    };
    let name = tbl(p, d, t);
    let sql = format!(
        "SELECT count(*) FROM {name} AS b WHERE (SELECT count(*) FROM bq_partition_spans AS s WHERE s.project=? AND s.dataset=? AND s.table_name=? AND b.rowid BETWEEN s.first_row AND s.last_row) != 1"
    );
    let bad: i64 = db.query_row(&sql, params![p, d, t], |row| row.get(0))?;
    if bad != 0 {
        return Err(Error::Invalid(
            "ingestion partition coverage unavailable".into(),
        ));
    }
    Ok((generation, epoch))
}
