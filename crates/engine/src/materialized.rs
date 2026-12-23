use crate::{Engine, Error, Result, external, history, lex};
use serde_json::Value;
use std::sync::atomic::Ordering;

type Key = (String, String, String);

pub(crate) fn validate_options(value: &mut Value, creating: bool) -> Result<()> {
    let config = value
        .as_object_mut()
        .ok_or_else(|| Error::Invalid("invalid materialized view definition".into()))?;
    if creating {
        config.remove("lastRefreshTime");
    }
    if config.get("enableRefresh").is_none_or(Value::is_null) {
        config.insert("enableRefresh".into(), Value::Bool(true));
    }
    if !config["enableRefresh"].is_boolean() {
        return Err(Error::Invalid(
            "invalid materialized view refresh setting".into(),
        ));
    }
    let interval = match config.get("refreshIntervalMs") {
        None | Some(Value::Null) => 1_800_000,
        Some(value) => value
            .as_u64()
            .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
            .ok_or_else(|| Error::Invalid("invalid materialized view refresh interval".into()))?,
    };
    if !(60_000..=604_800_000).contains(&interval) {
        return Err(Error::Invalid(
            "invalid materialized view refresh interval".into(),
        ));
    }
    config.insert(
        "refreshIntervalMs".into(),
        Value::String(interval.to_string()),
    );
    Ok(())
}

pub(crate) fn eligible(engine: &Engine, p: &str, d: &str, resource: &Value) -> bool {
    let Some(sql) = resource["materializedView"]["query"].as_str() else {
        return false;
    };
    let tokens = lex::tokens(sql, true);
    if !tokens.first().is_some_and(|t| t.keyword("SELECT"))
        || tokens.iter().any(|t| {
            t.keyword("WITH")
                || t.keyword("CURRENT_TIMESTAMP")
                || t.keyword("CURRENT_DATE")
                || t.keyword("CURRENT_TIME")
                || t.keyword("CURRENT_DATETIME")
                || t.keyword("CURRENT_USER")
                || t.keyword("SESSION_USER")
                || t.text == "@"
                || t.text == "?"
        })
    {
        return false;
    }
    for pair in tokens.windows(2) {
        if pair[1].keyword("(")
            && !pair[0].quoted
            && pair[0]
                .text
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && ![
                "SELECT",
                "FROM",
                "WHERE",
                "IN",
                "NOT",
                "AND",
                "OR",
                "AS",
                "OVER",
                "BY",
                "CAST",
                "SAFE_CAST",
                "SUM",
                "COUNT",
                "COUNTIF",
                "AVG",
                "MIN",
                "MAX",
                "COALESCE",
                "IF",
                "DATE_TRUNC",
                "DATETIME_TRUNC",
                "TIMESTAMP_TRUNC",
            ]
            .iter()
            .any(|word| pair[0].keyword(word))
        {
            return false;
        }
    }
    for i in external::relation_indices(&tokens) {
        let Some(((sp, sd, st), _)) = lex::table_reference(&tokens, i, p, Some(d)) else {
            return false;
        };
        match engine.get_table(sp, sd, st) {
            Ok(t) if t["type"] == "TABLE" => {}
            _ => return false,
        }
    }
    true
}

pub(crate) fn refresh(
    engine: &Engine,
    db: &duckdb::Connection,
    p: &str,
    d: &str,
    t: &str,
) -> Result<()> {
    let resource = engine.get_table(p, d, t)?;
    if resource["type"] != "MATERIALIZED_VIEW" {
        return Err(Error::Invalid("not a materialized view".into()));
    }
    if resource["schema"]["fields"]
        .as_array()
        .is_none_or(|fields| {
            fields.iter().any(|field| {
                field["mode"] == "REPEATED"
                    || !matches!(
                        field["type"].as_str(),
                        Some(
                            "INTEGER"
                                | "INT64"
                                | "STRING"
                                | "BOOLEAN"
                                | "BOOL"
                                | "NUMERIC"
                                | "DECIMAL"
                                | "FLOAT"
                                | "FLOAT64"
                                | "DATE"
                                | "TIMESTAMP"
                        )
                    )
            })
        })
    {
        return Err(Error::Invalid(
            "materialized view result types are unsupported for refresh".into(),
        ));
    }
    let t = resource["tableReference"]["tableId"].as_str().unwrap_or(t);
    if !eligible(engine, p, d, &resource) {
        return Err(Error::Invalid(
            "materialized view refresh is unsupported for this definition".into(),
        ));
    }
    let generation = engine
        .history
        .lock()
        .map_err(|_| Error::Internal("history unavailable".into()))?
        .materialized_generation()
        .ok_or_else(|| Error::Invalid("cannot refresh during a mutation".into()))?;
    let key = (p.to_owned(), d.to_owned(), t.to_owned());
    let snapshot = history::capture(db, &key, &resource["schema"]).ok_or_else(|| {
        Error::Invalid("materialized view refresh exceeds limits or cannot be evaluated".into())
    })?;
    let mut history = engine
        .history
        .lock()
        .map_err(|_| Error::Internal("history unavailable".into()))?;
    if history.materialized_generation() != Some(generation) {
        return Err(Error::Invalid(
            "materialized view changed during refresh".into(),
        ));
    }
    let mut updated = crate::catalog::table_resource(db, p, d, t, true)?
        .ok_or_else(|| Error::Invalid("materialized view metadata unavailable".into()))?;
    if updated["type"] != "MATERIALIZED_VIEW"
        || updated["materializedView"]["query"] != resource["materializedView"]["query"]
    {
        return Err(Error::Invalid(
            "materialized view changed during refresh".into(),
        ));
    }
    updated["materializedView"]["lastRefreshTime"] = serde_json::json!(crate::catalog::now_ms());
    crate::catalog::set_resource(db, p, d, t, true, &updated)?;
    if !history.materialized_store(key, generation, snapshot) {
        return Err(Error::Invalid(
            "materialized view changed during refresh".into(),
        ));
    }
    Ok(())
}

pub(crate) fn sources(
    engine: &Engine,
    p: &str,
    d: Option<&str>,
    sql: &str,
) -> Result<Vec<external::Source>> {
    if !engine.materialized_present.load(Ordering::Acquire) {
        return Ok(Vec::new());
    }
    let tokens = lex::tokens(sql, true);
    if !tokens
        .first()
        .is_some_and(|t| t.keyword("SELECT") || t.keyword("WITH"))
    {
        return Ok(Vec::new());
    }
    let registry = engine
        .history
        .lock()
        .map_err(|_| Error::Internal("history unavailable".into()))?;
    let mut keys = Vec::<Key>::new();
    for (p, d, t) in external::relations(&tokens, p, d) {
        let key = (p.to_owned(), d.to_owned(), t.to_owned());
        if registry.materialized_known(&key) && !keys.contains(&key) {
            keys.push(key);
        }
    }
    drop(registry);
    let mut sources = Vec::new();
    for key in keys {
        let mut snapshot = engine
            .history
            .lock()
            .map_err(|_| Error::Internal("history unavailable".into()))?
            .materialized_get(&key);
        if snapshot.is_none() {
            let resource = match engine.get_table(&key.0, &key.1, &key.2) {
                Ok(resource) if resource["type"] == "MATERIALIZED_VIEW" => resource,
                _ => continue,
            };
            let definition = &resource["materializedView"];
            let interval = definition["refreshIntervalMs"]
                .as_str()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(1_800_000);
            let last = definition["lastRefreshTime"]
                .as_str()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let now = crate::catalog::now_ms().parse::<u64>().unwrap_or(0);
            if definition["enableRefresh"].as_bool().unwrap_or(true)
                && now.saturating_sub(last) >= interval
                && eligible(engine, &key.0, &key.1, &resource)
            {
                if let Ok(db) = engine
                    .lock()
                    .and_then(|db| db.try_clone().map_err(Into::into))
                {
                    let _ = refresh(engine, &db, &key.0, &key.1, &key.2);
                }
                snapshot = engine
                    .history
                    .lock()
                    .map_err(|_| Error::Internal("history unavailable".into()))?
                    .materialized_get(&key);
            }
        }
        let Some(snapshot) = snapshot else { continue };
        let Some(fields) = snapshot.schema["fields"].as_array().cloned() else {
            continue;
        };
        let mut rows = Vec::new();
        for batch in &snapshot.batches {
            rows.extend(
                serde_json::from_slice::<Vec<Value>>(&crate::encode_json_rows(batch)?)
                    .map_err(|_| Error::Internal("materialized view data unavailable".into()))?,
            );
        }
        sources.push(external::Source {
            physical: googlesql::tbl(&key.0, &key.1, &key.2),
            name: external::temporary_name("materialized"),
            fields,
            rows,
        });
    }
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn refreshed_snapshot_is_reused_and_invalidated() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        engine.insert("p", "d", "t", &[json!({"n":1})]).unwrap();
        engine.create_table("p","d",json!({"tableReference":{"tableId":"v"},"materializedView":{"query":"SELECT n FROM `p.d.t`","enableRefresh":false}})).unwrap();
        let db = engine.lock().unwrap().try_clone().unwrap();
        refresh(&engine, &db, "p", "d", "v").unwrap();
        let key = ("p".to_owned(), "d".to_owned(), "v".to_owned());
        assert!(
            engine
                .history
                .lock()
                .unwrap()
                .materialized_get(&key)
                .is_some()
        );
        let captured = sources(&engine, "p", None, "SELECT n FROM `p.d.v`").unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].rows, vec![json!({"n":1})]);
        assert_eq!(
            sources(
                &engine,
                "p",
                Some("d"),
                "SELECT n FROM v WHERE n IN (WITH v AS (SELECT 1 AS n) SELECT n FROM v)"
            )
            .unwrap()
            .len(),
            1
        );
        assert!(
            sources(
                &engine,
                "p",
                Some("d"),
                "WITH v AS (SELECT 1 AS n) SELECT n FROM v"
            )
            .unwrap()
            .is_empty()
        );
        engine.insert("p", "d", "t", &[json!({"n":2})]).unwrap();
        assert!(
            engine
                .history
                .lock()
                .unwrap()
                .materialized_get(&key)
                .is_none()
        );
        assert!(
            sources(&engine, "p", None, "SELECT n FROM `p.d.v`")
                .unwrap()
                .is_empty()
        );
        engine.delete_table("p", "d", "v").unwrap();
        assert!(!engine.history.lock().unwrap().materialized_known(&key));
    }

    #[test]
    fn scalar_snapshots_reuse_exact_values() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.query("p", "CREATE TABLE `p.d.t` AS SELECT NUMERIC '9007199254740993.123456789' AS n, CAST('NaN' AS FLOAT64) AS f, DATE '9999-12-31' AS d, TIMESTAMP '9999-12-31 23:59:59.999999+00' AS ts UNION ALL SELECT NUMERIC '0.000000001', -0.0, DATE '0001-01-01', TIMESTAMP '1969-12-31 23:59:59.999999+00' UNION ALL SELECT NULL, CAST('Infinity' AS FLOAT64), NULL, TIMESTAMP '0001-01-01 00:00:00.000001+00' UNION ALL SELECT NULL, CAST('-Infinity' AS FLOAT64), NULL, NULL UNION ALL SELECT NULL, NULL, NULL, NULL", &json!({})).unwrap();
        engine.query("p", "CREATE MATERIALIZED VIEW `p.d.v` OPTIONS(enable_refresh=false) AS SELECT n,f,d,ts FROM `p.d.t`", &json!({})).unwrap();
        engine.query("p", "CREATE MATERIALIZED VIEW `p.d.s` OPTIONS(enable_refresh=false) AS SELECT SUM(n) AS n FROM `p.d.t`", &json!({})).unwrap();
        let view_sql = "SELECT n, f, d, UNIX_MICROS(ts) AS us FROM `p.d.v` ORDER BY us";
        let live = engine.query("p", view_sql, &json!({})).unwrap();
        assert_eq!(
            live.schema["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|field| field["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["NUMERIC", "FLOAT", "DATE", "INTEGER"]
        );
        let micros: Vec<_> = live
            .rows
            .iter()
            .filter_map(|row| row["us"].as_i64())
            .collect();
        assert!(micros.contains(&253402300799999999));
        assert!(micros.contains(&-1));
        assert!(micros.contains(&-62135596799999999));
        for expected in ["NaN", "Infinity", "-Infinity"] {
            assert!(live.rows.iter().any(|row| row["f"] == expected));
        }
        assert!(live.rows.iter().any(|row| row["n"].is_null()
            && row["f"].is_null()
            && row["d"].is_null()
            && row["us"].is_null()));
        let sum = engine
            .query("p", "SELECT n FROM `p.d.s`", &json!({}))
            .unwrap();
        assert_eq!(sum.schema["fields"][0]["type"], "NUMERIC");
        assert_eq!(
            sum.rows[0]["n"].as_str(),
            Some("9007199254740993.123456790")
        );
        let db = engine.lock().unwrap().try_clone().unwrap();
        refresh(&engine, &db, "p", "d", "v").unwrap();
        refresh(&engine, &db, "p", "d", "s").unwrap();
        assert_eq!(sources(&engine, "p", None, view_sql).unwrap().len(), 1);
        let reused = engine.query("p", view_sql, &json!({})).unwrap();
        assert_eq!(reused.schema, live.schema);
        assert_eq!(reused.rows, live.rows);
        assert_eq!(
            engine
                .query("p", "SELECT n FROM `p.d.s`", &json!({}))
                .unwrap()
                .rows,
            sum.rows
        );
        let signs = engine
            .query(
                "p",
                "SELECT IEEE_DIVIDE(1.0,f) AS x FROM `p.d.v` WHERE f=0",
                &json!({}),
            )
            .unwrap();
        assert_eq!(signs.rows[0]["x"], "-Infinity");
        engine
            .query(
                "p",
                "INSERT INTO `p.d.t` (n) VALUES (NUMERIC '1')",
                &json!({}),
            )
            .unwrap();
        assert!(sources(&engine, "p", None, view_sql).unwrap().is_empty());
        assert_eq!(
            engine
                .query("p", "SELECT n FROM `p.d.s`", &json!({}))
                .unwrap()
                .rows[0]["n"]
                .as_str(),
            Some("9007199254740994.123456790")
        );
    }
}
