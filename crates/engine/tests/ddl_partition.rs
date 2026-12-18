use bq_engine::Engine;
use serde_json::json;

#[test]
fn partition_and_cluster_metadata_and_rollback() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE d.t (dt DATE, k INT64) PARTITION BY dt CLUSTER BY k",
            &json!({}),
        )
        .unwrap();
    let table = engine.get_table("p", "d", "t").unwrap();
    assert_eq!(
        table["timePartitioning"],
        json!({"type":"DAY","field":"dt"})
    );
    assert_eq!(table["clustering"]["fields"], json!(["k"]));
    assert!(
        engine
            .query(
                "p",
                "CREATE OR REPLACE TABLE d.t (dt INT64) PARTITION BY dt",
                &json!({})
            )
            .is_err()
    );
    assert_eq!(
        engine.get_table("p", "d", "t").unwrap()["clustering"]["fields"],
        json!(["k"])
    );
    engine
        .query(
            "p",
            "CREATE TABLE d.u PARTITION BY dt AS SELECT DATE '2024-01-01' AS dt",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        engine.get_table("p", "d", "u").unwrap()["timePartitioning"]["field"],
        "dt"
    );
}

#[test]
fn partition_expressions_and_default_dataset() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let config = json!({"defaultDataset":{"datasetId":"d"}});
    for (name, schema, expression, expected) in [
        (
            "a",
            "ts TIMESTAMP",
            "DATE(ts)",
            json!({"type":"DAY","field":"ts"}),
        ),
        (
            "b",
            "dt DATE",
            "DATE_TRUNC(dt, MONTH)",
            json!({"type":"MONTH","field":"dt"}),
        ),
        (
            "c",
            "id INT64",
            "RANGE_BUCKET(id, GENERATE_ARRAY(0, 100, 10))",
            json!({"field":"id","range":{"start":"0","end":"100","interval":"10"}}),
        ),
    ] {
        engine
            .query(
                "p",
                &format!("CREATE TABLE {name} ({schema}) PARTITION BY {expression}"),
                &config,
            )
            .unwrap();
        let table = engine.get_table("p", "d", name).unwrap();
        let key = if name == "c" {
            "rangePartitioning"
        } else {
            "timePartitioning"
        };
        assert_eq!(table[key], expected);
    }
    assert!(engine.query("p", "CREATE TABLE bad (id INT64) PARTITION BY RANGE_BUCKET(id, GENERATE_ARRAY(0, 100, 0))", &config).is_err());
    assert!(engine.get_table("p", "d", "bad").is_err());
}

#[test]
fn comments_whitespace_and_if_not_exists() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query(
            "p",
            "-- setup\n CREATE\n TABLE d.t (dt DATE, k INT64)\n PARTITION\n BY /* expression */ dt\n CLUSTER   BY /* field */ k",
            &json!({}),
        )
        .unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE IF NOT EXISTS d.t (dt INT64) PARTITION BY dt",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        engine.get_table("p", "d", "t").unwrap()["clustering"]["fields"],
        json!(["k"])
    );
    assert!(
        engine
            .query(
                "p",
                "CREATE OR REPLACE TABLE d.t (dt DATE, k DOUBLE) PARTITION BY dt CLUSTER BY k",
                &json!({})
            )
            .is_err()
    );
    assert_eq!(
        engine.get_table("p", "d", "t").unwrap()["clustering"]["fields"],
        json!(["k"])
    );
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(24))]
    #[test]
    fn valid_range_metadata(start in -1000i64..1000, width in 1i64..1000, step in 1i64..100) {
        let engine = Engine::open(None).unwrap();
        engine.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}})).unwrap();
        let end = start + width;
        let sql = format!("CREATE TABLE d.t (id INT64) PARTITION BY RANGE_BUCKET(id, GENERATE_ARRAY({start}, {end}, {step}))");
        engine.query("p", &sql, &json!({})).unwrap();
        let range = &engine.get_table("p", "d", "t").unwrap()["rangePartitioning"]["range"];
        proptest::prop_assert_eq!(range, &json!({"start":start.to_string(), "end":end.to_string(), "interval":step.to_string()}));
    }
}

#[test]
fn partition_metadata_survives_reopen() {
    let path = std::env::temp_dir().join(format!(
        "bq-ddl-{}-{}.duckdb",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine
            .query(
                "p",
                "CREATE TABLE d.t (dt DATE) PARTITION BY dt",
                &json!({}),
            )
            .unwrap();
    }
    let engine = Engine::open(Some(&path)).unwrap();
    assert_eq!(
        engine.get_table("p", "d", "t").unwrap()["timePartitioning"]["field"],
        "dt"
    );
    drop(engine);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn parameterized_ctas_and_temporal_validation() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let config = json!({"queryParameters":[{"name":"x","parameterType":{"type":"INT64"},"parameterValue":{"value":"42"}}]});
    engine
        .query(
            "p",
            "CREATE TABLE d.t CLUSTER BY id AS SELECT @x AS id",
            &config,
        )
        .unwrap();
    assert_eq!(
        engine
            .query("p", "SELECT id FROM d.t", &json!({}))
            .unwrap()
            .rows[0]["id"],
        42
    );
    engine
        .query(
            "p",
            "CREATE TABLE d.valid (dt DATETIME) PARTITION BY DATETIME_TRUNC(dt, DAY)",
            &json!({}),
        )
        .unwrap();
    for expression in [
        "_PARTITIONDATE",
        "DATE(_PARTITIONTIME)",
        "TIMESTAMP_TRUNC(_PARTITIONTIME, HOUR)",
    ] {
        assert!(
            engine
                .query(
                    "p",
                    &format!("CREATE TABLE d.bad PARTITION BY {expression} AS SELECT 1 AS id"),
                    &json!({})
                )
                .is_err()
        );
    }
    assert!(
        engine
            .query(
                "p",
                "CREATE TABLE d.bad (ts TIMESTAMP) PARTITION BY DATETIME_TRUNC(ts, DAY)",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "CREATE TABLE d.bad (dt DATETIME) PARTITION BY TIMESTAMP_TRUNC(dt, DAY)",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn partitioned_ctas_from_wildcard() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for name in ["shard_a", "shard_b"] {
        engine
            .query(
                "p",
                &format!("CREATE TABLE d.{name} AS SELECT DATE '2024-01-01' AS dt"),
                &json!({}),
            )
            .unwrap();
    }
    engine
        .query(
            "p",
            "CREATE TABLE d.result PARTITION BY dt AS SELECT * FROM `p.d.shard_*`",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        engine.get_table("p", "d", "result").unwrap()["timePartitioning"]["field"],
        "dt"
    );
    assert_eq!(
        engine
            .query("p", "SELECT * FROM d.result", &json!({}))
            .unwrap()
            .rows
            .len(),
        2
    );
}

#[test]
fn rejects_duplicate_and_out_of_order_clauses() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for clauses in [
        "PARTITION BY dt PARTITION BY dt",
        "CLUSTER BY k CLUSTER BY k",
        "CLUSTER BY k PARTITION BY dt",
    ] {
        let sql = format!("CREATE TABLE d.t (dt DATE, k INT64) {clauses}");
        assert!(engine.query("p", &sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn cluster_and_range_types() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for sql in [
        "CREATE TABLE d.n (n NUMERIC) CLUSTER BY n",
        "CREATE TABLE d.r PARTITION BY RANGE_BUCKET(id, GENERATE_ARRAY(0, 10)) AS SELECT 1 AS id",
    ] {
        engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
    }
    assert!(
        engine
            .query("p", "CREATE TABLE d.b (b BYTES) CLUSTER BY b", &json!({}))
            .is_err()
    );
}

#[test]
fn ctas_orders_each_partition_after_the_source_limit() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for (expression, expected) in [
        (
            "RANGE_BUCKET(k, GENERATE_ARRAY(-10, 30, 10))",
            vec![8, 9, 5, 6, 7],
        ),
        ("DATE_TRUNC(dt, MONTH)", vec![6, 7, 8, 9, 5]),
    ] {
        let sql = format!(
            "CREATE OR REPLACE TABLE d.layout PARTITION BY {expression} CLUSTER BY id
             AS SELECT i AS id, 17 - i AS k,
                CASE WHEN i=5 THEN DATE '2023-02-01' ELSE DATE '2023-01-01' END AS dt
             FROM range(10) t(i) ORDER BY id DESC LIMIT 5; -- trailing comment"
        );
        engine.query("p", &sql, &json!({})).unwrap();
        let rows = engine
            .query("p", "SELECT id FROM d.layout ORDER BY rowid", &json!({}))
            .unwrap()
            .rows;
        assert_eq!(
            rows,
            expected
                .into_iter()
                .map(|id| json!({"id":id}))
                .collect::<Vec<_>>()
        );
    }
}
