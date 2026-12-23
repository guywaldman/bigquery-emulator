use bq_engine::Engine;
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn load_history_is_isolated_and_invalidated_by_untracked_writes() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    for table in ["a", "b"] {
        engine
            .create_table(
                "p",
                "d",
                json!({"tableReference":{"tableId":table},"schema":schema}),
            )
            .unwrap();
    }
    engine
        .write_job_rows(
            "p",
            "d",
            "a",
            &schema,
            &[json!({"n":1})],
            &json!({"writeDisposition":"WRITE_APPEND"}),
        )
        .unwrap();
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    engine
        .write_job_rows(
            "p",
            "d",
            "a",
            &schema,
            &[json!({"n":2})],
            &json!({"writeDisposition":"WRITE_APPEND"}),
        )
        .unwrap();
    engine.insert("p", "d", "b", &[json!({"n":9})]).unwrap();
    assert_eq!(
        engine
            .historical_snapshot("p", "d", "a", at)
            .unwrap()
            .unwrap()
            .total_rows,
        1
    );
    engine.insert("p", "d", "a", &[json!({"n":3})]).unwrap();
    assert!(
        engine
            .historical_snapshot("p", "d", "a", at)
            .unwrap()
            .is_none()
    );
}

#[test]
fn history_evicts_oldest_and_keeps_new_versions() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"t"},"schema":schema}),
        )
        .unwrap();
    engine
        .write_job_rows(
            "p",
            "d",
            "t",
            &schema,
            &[json!({"n":0})],
            &json!({"writeDisposition":"WRITE_APPEND"}),
        )
        .unwrap();
    let first = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    for n in 1..=64 {
        engine
            .write_job_rows(
                "p",
                "d",
                "t",
                &schema,
                &[json!({"n":n})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap();
    }
    let latest = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    assert!(
        engine
            .historical_snapshot("p", "d", "t", first)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        engine
            .historical_snapshot("p", "d", "t", latest)
            .unwrap()
            .unwrap()
            .total_rows,
        65
    );
}

#[test]
fn sql_time_travel_reads_recorded_values() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"t"},"schema":schema}),
        )
        .unwrap();
    let append = |n| {
        engine
            .write_job_rows(
                "p",
                "d",
                "t",
                &schema,
                &[json!({"n":n})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap()
    };
    append(1);
    std::thread::sleep(std::time::Duration::from_millis(2));
    let at = chrono::Utc::now().timestamp_micros();
    std::thread::sleep(std::time::Duration::from_millis(2));
    append(2);
    let sql =
        format!("SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({at}) ORDER BY n");
    assert_eq!(
        engine.query("p", &sql, &json!({})).unwrap().rows,
        vec![json!({"n":1})]
    );
    assert_eq!(
        engine
            .query("p", "SELECT n FROM `p.d.t` ORDER BY n", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":1}), json!({"n":2})]
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT * FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP '2100-01-01 00:00:00+00'",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn sql_time_travel_tracks_dml_without_changing_storage_history() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    e.create_table(
        "p",
        "d",
        json!({"tableReference":{"tableId":"t"},"schema":schema}),
    )
    .unwrap();
    let q = |sql: &str| e.query("p", sql, &json!({})).unwrap();
    let tick = || {
        std::thread::sleep(std::time::Duration::from_millis(2));
        chrono::Utc::now().timestamp_micros()
    };
    q("INSERT INTO `p.d.t` VALUES (1)");
    let a = tick();
    q("UPDATE `p.d.t` SET n=2 WHERE n=1");
    let b = tick();
    q("INSERT INTO `p.d.t` VALUES (3)");
    let c = tick();
    q("DELETE FROM `p.d.t` WHERE n=2");
    let d = tick();
    for (at, expected) in [(a, vec![1]), (b, vec![2]), (c, vec![2, 3]), (d, vec![3])] {
        let sql = format!(
            "SELECT x.n FROM `p.d.t` AS x FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({at}) ORDER BY x.n"
        );
        assert_eq!(
            q(&sql).rows,
            expected
                .into_iter()
                .map(|n| json!({"n":n}))
                .collect::<Vec<_>>()
        );
    }
    let config = json!({"parameterMode":"NAMED","queryParameters":[{"name":"ts","parameterType":{"type":"TIMESTAMP"},"parameterValue":{"value":chrono::DateTime::from_timestamp_micros(b).unwrap().to_rfc3339()}}]});
    assert_eq!(
        e.query(
            "p",
            "SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF @ts",
            &config
        )
        .unwrap()
        .rows,
        vec![json!({"n":2})]
    );
    let timestamp = chrono::DateTime::from_timestamp_micros(b)
        .unwrap()
        .to_rfc3339();
    let query = "SELECT ? AS first, a.n AS a, b.n AS b, ? AS last FROM `p.d.t` AS a FOR SYSTEM_TIME AS OF ? JOIN `p.d.t` AS b FOR SYSTEM_TIME AS OF ? ON a.n=b.n WHERE ? = 33";
    let positional_config = json!({"queryParameters":[
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"11"}},
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"22"}},
        {"parameterType":{"type":"TIMESTAMP"},"parameterValue":{"value":timestamp}},
        {"parameterType":{"type":"TIMESTAMP"},"parameterValue":{"value":timestamp}},
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"33"}}
    ]});
    assert_eq!(
        e.query("p", query, &positional_config).unwrap().rows,
        vec![json!({"first":11,"a":2,"b":2,"last":22})]
    );
    let string_sql = format!("SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF '{timestamp}'");
    assert_eq!(
        e.query("p", &string_sql, &json!({})).unwrap().rows,
        vec![json!({"n":2})]
    );
    let mixed = format!(
        "SELECT a.n FROM `p.d.t` a FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({a}) JOIN `p.d.t` b FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({b}) ON a.n=b.n"
    );
    assert!(e.query("p", &mixed, &json!({})).is_err());
    let mixed = format!(
        "SELECT a.n FROM `p.d.t` a FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({b}) JOIN `p.d.t` b ON a.n=b.n"
    );
    assert!(e.query("p", &mixed, &json!({})).is_err());
    assert_eq!(
        e.query(
            "p",
            "SELECT t.n FROM `p.d.t` FOR SYSTEM_TIME AS OF @ts",
            &config
        )
        .unwrap()
        .rows,
        vec![json!({"n":2})]
    );
    assert!(
        e.query(
            "p",
            "SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF '2024-01-01'",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.historical_snapshot("p", "d", "t", a * 1000)
            .unwrap()
            .is_none()
    );
    assert!(
        e.query(
            "p",
            "SELECT * FROM `p.d.t` FOR SYSTEM_TIME AS OF (SELECT CURRENT_TIMESTAMP())",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        q("SELECT 'FOR SYSTEM_TIME AS OF' AS s").rows,
        vec![json!({"s":"FOR SYSTEM_TIME AS OF"})]
    );
}

#[test]
fn sql_time_travel_after_ctas() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT 42 AS n", &json!({}))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let at = chrono::Utc::now().timestamp_micros();
    e.query("p", "UPDATE `p.d.t` SET n=99", &json!({})).unwrap();
    let sql = format!("SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({at})");
    assert_eq!(
        e.query("p", &sql, &json!({})).unwrap().rows,
        vec![json!({"n":42})]
    );
}

#[test]
fn sql_time_travel_after_replace_with_new_schema() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT 42 AS n", &json!({}))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let at = chrono::Utc::now().timestamp_micros();
    e.query(
        "p",
        "CREATE OR REPLACE TABLE `p.d.t` AS SELECT 'new' AS label",
        &json!({}),
    )
    .unwrap();
    let sql = format!("SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({at})");
    let old = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(old.rows, vec![json!({"n":42})]);
    assert_eq!(old.schema["fields"][0]["type"], "INTEGER");
    assert_eq!(
        e.query("p", "SELECT label FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"label":"new"})]
    );
    std::thread::sleep(std::time::Duration::from_millis(2));
    let second = chrono::Utc::now().timestamp_micros();
    e.query(
        "p",
        "CREATE OR REPLACE TABLE `p.d.t` AS SELECT 99 AS label",
        &json!({}),
    )
    .unwrap();
    let sql = format!("SELECT label FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({second})");
    let old = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(old.rows, vec![json!({"label":"new"})]);
    assert_eq!(old.schema["fields"][0]["type"], "STRING");
}

#[test]
fn sql_time_travel_tracks_streaming_inserts() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    e.insert("p", "d", "t", &[json!({"n":1})]).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let at = chrono::Utc::now().timestamp_micros();
    e.insert("p", "d", "t", &[json!({"n":2})]).unwrap();
    let sql = format!("SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({at})");
    assert_eq!(
        e.query("p", &sql, &json!({})).unwrap().rows,
        vec![json!({"n":1})]
    );
    assert!(
        e.historical_snapshot("p", "d", "t", at * 1000)
            .unwrap()
            .is_none()
    );
}

#[test]
fn sql_time_travel_preserves_nested_and_numeric_values() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT NUMERIC '9007199254740993.123456789' AS n, [STRUCT(7 AS a)] AS s", &json!({})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let at = chrono::Utc::now().timestamp_micros();
    e.query("p", "DELETE FROM `p.d.t` WHERE TRUE", &json!({}))
        .unwrap();
    let sql = format!("SELECT n, s FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({at})");
    let historical = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(historical.rows.len(), 1);
    assert_eq!(historical.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(
        historical.rows[0]["n"].to_string().trim_matches('"'),
        "9007199254740993.123456789"
    );
    assert_eq!(historical.rows[0]["s"][0]["a"], 7);
}
