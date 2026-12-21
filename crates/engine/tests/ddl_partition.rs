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

#[test]
fn partitioned_table_names_reject_string_literals() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let config = json!({"defaultDataset":{"datasetId":"d"}});
    for sql in [
        "CREATE TABLE 't' PARTITION BY x AS SELECT 1 AS x",
        "CREATE TABLE \"t\" PARTITION BY x AS SELECT 1 AS x",
    ] {
        assert!(engine.query("p", sql, &config).is_err(), "{sql}");
    }
}

#[test]
fn invalid_ctas_does_not_create_table() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"keep"},"schema":{"fields":[{"name":"x","type":"INTEGER"}]}})).unwrap();
    for sql in [
        "CREATE TABLE d.t PARTITION BY x CLUSTER BY AS SELECT 1 AS x",
        "CREATE TABLE d.t PARTITION BY x AS SELECT FROM",
        "CREATE TABLE d.t PARTITION BY x AS SELECT @missing AS x",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
        assert!(engine.get_table("p", "d", "t").is_err(), "{sql}");
        assert!(engine.get_table("p", "d", "keep").is_ok(), "{sql}");
    }
}

#[test]
fn alter_preserves_partition_and_cluster_columns() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let q = |sql: &str| engine.query("p", sql, &json!({}));
    q("CREATE TABLE d.protected (dt DATE, id INT64, value STRING NOT NULL) PARTITION BY dt CLUSTER BY id").unwrap();
    q("INSERT INTO d.protected VALUES (DATE '2024-01-01', 42, 'kept')").unwrap();
    for action in [
        "RENAME COLUMN dt TO other",
        "RENAME COLUMN id TO other",
        "DROP COLUMN dt",
        "DROP COLUMN id",
        "DROP COLUMN IF EXISTS id",
        "RENAME COLUMN IF EXISTS `ID` TO other",
        "RENAME COLUMN value TO v, RENAME COLUMN `dt` TO other",
    ] {
        assert!(
            q(&format!("ALTER TABLE d.protected {action}")).is_err(),
            "{action}"
        );
        assert_eq!(
            q("SELECT id, value FROM d.protected").unwrap().rows[0],
            json!({"id":42,"value":"kept"})
        );
        let table = engine.get_table("p", "d", "protected").unwrap();
        assert_eq!(table["timePartitioning"]["field"], "dt");
        assert_eq!(table["clustering"]["fields"], json!(["id"]));
    }
    for sql in [
        "ALTER TABLE `p.d.protected` DROP COLUMN `id`",
        "ALTER TABLE `p`.`d`.`protected` RENAME COLUMN `dt` TO other",
    ] {
        assert!(q(sql).is_err(), "{sql}");
    }
    for action in [
        "ADD COLUMN note STRING",
        "ADD COLUMN IF NOT EXISTS note STRING",
        "RENAME COLUMN `note` TO `memo`",
        "DROP COLUMN memo",
        "DROP COLUMN IF EXISTS memo",
        "ALTER COLUMN value DROP NOT NULL",
    ] {
        q(&format!("ALTER TABLE d.protected {action}")).unwrap();
    }
    let table = engine.get_table("p", "d", "protected").unwrap();
    assert_eq!(table["schema"]["fields"].as_array().unwrap().len(), 3);
    assert_eq!(table["schema"]["fields"][2]["mode"], "NULLABLE");
    q("ALTER TABLE IF EXISTS d.absent DROP COLUMN id").unwrap();
    q("CREATE TABLE d.r (id INT64, v STRING) PARTITION BY RANGE_BUCKET(id, GENERATE_ARRAY(0, 100, 10))").unwrap();
    assert!(q("ALTER TABLE d.r DROP COLUMN id").is_err());
}

#[test]
fn failed_replacement_preserves_cross_dataset_table_and_view() {
    let engine = Engine::open(None).unwrap();
    for dataset in ["a", "b"] {
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":dataset}}))
            .unwrap();
    }
    let q = |sql: &str| engine.query("p", sql, &json!({}));
    q("CREATE TABLE a.source AS SELECT 42 AS id, DATE '2024-01-01' AS dt, STRUCT('Ada' AS name, [1, 2] AS scores) AS customer").unwrap();
    q("CREATE TABLE b.target PARTITION BY dt CLUSTER BY id AS SELECT * FROM a.source").unwrap();
    q("CREATE VIEW b.v AS SELECT id, customer.name AS name FROM b.target").unwrap();
    assert!(
        q("CREATE OR REPLACE TABLE b.target PARTITION BY dt AS SELECT 1 AS id, 2 AS dt").is_err()
    );
    assert!(q("CREATE OR REPLACE VIEW b.v AS SELECT missing FROM b.target").is_err());
    q("CREATE TABLE IF NOT EXISTS b.target PARTITION BY missing AS SELECT 1 AS id").unwrap();
    assert_eq!(
        q("SELECT id, customer.name AS name, customer.scores AS scores FROM b.target")
            .unwrap()
            .rows[0],
        json!({"id":42,"name":"Ada","scores":[1,2]})
    );
    assert_eq!(
        q("SELECT * FROM b.v").unwrap().rows[0],
        json!({"id":42,"name":"Ada"})
    );
    let table = engine.get_table("p", "b", "target").unwrap();
    assert_eq!(table["timePartitioning"]["field"], "dt");
    assert_eq!(table["clustering"]["fields"], json!(["id"]));
    assert_eq!(table["schema"]["fields"][2]["type"], "RECORD");
}

#[test]
fn typed_ctas_coerces_structs_by_position() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let q = |sql: &str| engine.query("p", sql, &json!({}));
    q("CREATE TABLE d.t (s STRUCT<a INT64,b INT64>) AS SELECT STRUCT(10 AS b,20 AS a)").unwrap();
    assert_eq!(
        q("SELECT s.a AS a,s.b AS b FROM d.t").unwrap().rows[0],
        json!({"a":10,"b":20})
    );
    assert!(q("CREATE OR REPLACE TABLE d.t (s STRUCT<a INT64,b INT64>) AS SELECT STRUCT(1 AS x,2 AS y,3 AS z)").is_err());
    assert_eq!(
        q("SELECT s.a AS a,s.b AS b FROM d.t").unwrap().rows[0],
        json!({"a":10,"b":20})
    );
    q("CREATE TABLE d.layout (dt DATE, id INT64, s STRUCT<a INT64,b INT64>) PARTITION BY dt CLUSTER BY id AS SELECT DATE '2024-01-01', 1, STRUCT(10 AS b,20 AS a)").unwrap();
    assert_eq!(
        q("SELECT id,s.a AS a,s.b AS b FROM d.layout").unwrap().rows[0],
        json!({"id":1,"a":10,"b":20})
    );
    let layout = engine.get_table("p", "d", "layout").unwrap();
    assert_eq!(layout["timePartitioning"]["field"], "dt");
    assert_eq!(layout["clustering"]["fields"], json!(["id"]));
    q("CREATE TABLE d.nested (s STRUCT<detail STRUCT<a INT64,b INT64>, items ARRAY<STRUCT<a INT64,b INT64>>>) AS SELECT STRUCT(STRUCT(1 AS b,2 AS a), [STRUCT(3 AS b,4 AS a)])").unwrap();
    assert_eq!(q("SELECT s.detail.a AS a, s.detail.b AS b, s.items[OFFSET(0)].a AS c, s.items[OFFSET(0)].b AS d FROM d.nested").unwrap().rows[0], json!({"a":1,"b":2,"c":3,"d":4}));
    q("CREATE TABLE d.mixed (s STRUCT<a INT64,b INT64>) AS SELECT STRUCT(10 AS a,20 AS b) UNION ALL SELECT STRUCT(30 AS b,40 AS a)").unwrap();
    assert_eq!(
        q("SELECT s.a AS a,s.b AS b FROM d.mixed ORDER BY s.a")
            .unwrap()
            .rows,
        vec![json!({"a":10,"b":20}), json!({"a":30,"b":40})]
    );
}

#[test]
fn typed_ctas_replace_reads_old_rows() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let q = |sql: &str| engine.query("p", sql, &json!({}));
    q("CREATE TABLE d.t (id INT64, dt DATE) AS SELECT 42, DATE '2024-01-01'").unwrap();
    let config = json!({"queryParameters":[{"name":"delta","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    engine.query("p", "CREATE OR REPLACE TABLE d.t (id INT64, dt DATE) AS WITH old AS (SELECT * FROM d.t) SELECT id + @delta, dt FROM old;", &config).unwrap();
    assert_eq!(q("SELECT id FROM d.t").unwrap().rows[0]["id"], 43);
    q("CREATE OR REPLACE TABLE d.t (id INT64, dt DATE) PARTITION BY dt CLUSTER BY id AS SELECT id + 1, dt FROM d.t").unwrap();
    assert_eq!(q("SELECT id FROM d.t").unwrap().rows[0]["id"], 44);
    assert!(matches!(
        q(
            "CREATE OR REPLACE TABLE d.t (id INT64, dt DATE) AS SELECT CAST(CONCAT('bad', CAST(id AS STRING)) AS INT64), dt FROM d.t"
        ),
        Err(bq_engine::Error::InvalidQuery(_))
    ));
    assert_eq!(q("SELECT id FROM d.t").unwrap().rows[0]["id"], 44);
    let resource = engine.get_table("p", "d", "t").unwrap();
    assert_eq!(resource["timePartitioning"]["field"], "dt");
    assert_eq!(resource["clustering"]["fields"], json!(["id"]));
}

#[test]
fn table_description_options() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let q = |sql| engine.query("p", sql, &json!({}));
    q("CREATE TABLE d.described (id INT64, day DATE) PARTITION BY day CLUSTER BY id OPTIONS(description='before')").unwrap();
    assert_eq!(
        engine.get_table("p", "d", "described").unwrap()["description"],
        "before"
    );
    q("INSERT INTO d.described VALUES (1, DATE '2024-01-01')").unwrap();
    q("ALTER TABLE d.described SET OPTIONS(description='after')").unwrap();
    assert_eq!(
        engine.get_table("p", "d", "described").unwrap()["description"],
        "after"
    );
    let metadata = engine.get_table("p", "d", "described").unwrap();
    assert_eq!(metadata["timePartitioning"]["field"], "day");
    assert_eq!(metadata["clustering"]["fields"], json!(["id"]));
    assert!(q("ALTER TABLE d.described SET OPTIONS(description=123)").is_err());
    assert!(q("ALTER TABLE d.described SET OPTIONS(description='changed', unknown='x')").is_err());
    assert_eq!(
        engine.get_table("p", "d", "described").unwrap()["description"],
        "after"
    );
    q("CREATE TABLE d.described_ctas OPTIONS(description='ctas') AS SELECT 42 AS n").unwrap();
    assert_eq!(
        engine.get_table("p", "d", "described_ctas").unwrap()["description"],
        "ctas"
    );
    q("CREATE TABLE IF NOT EXISTS d.described_ctas OPTIONS(description='ignored') AS SELECT 99 AS n").unwrap();
    assert_eq!(
        q("SELECT n FROM d.described_ctas").unwrap().rows[0]["n"],
        42
    );
    assert_eq!(
        engine.get_table("p", "d", "described_ctas").unwrap()["description"],
        "ctas"
    );
    q("CREATE OR REPLACE TABLE `p.d.described_ctas` /* header */ OPTIONS(description='replacement') AS -- source
 SELECT 43 AS n").unwrap();
    assert_eq!(
        q("SELECT n FROM d.described_ctas").unwrap().rows[0]["n"],
        43
    );
    assert_eq!(
        engine.get_table("p", "d", "described_ctas").unwrap()["description"],
        "replacement"
    );
    q("ALTER TABLE IF EXISTS d.absent SET OPTIONS(description='x')").unwrap();
    assert!(q("ALTER TABLE d.absent SET OPTIONS(description='x')").is_err());
}
