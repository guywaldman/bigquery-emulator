use bq_engine::Engine;
use serde_json::json;

#[test]
fn materialized_view_lifecycle() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    e.insert("p", "d", "t", &[json!({"n":1})]).unwrap();
    e.query(
        "p",
        "CREATE MATERIALIZED VIEW `p.d.v` AS SELECT n FROM `p.d.t`",
        &json!({}),
    )
    .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"typed"},"materializedView":{"query":"SELECT NUMERIC '1.25' AS n, [STRUCT(42 AS a)] AS s"}})).unwrap();
    let typed = e.get_table("p", "d", "typed").unwrap();
    assert_eq!(typed["schema"]["fields"][0]["type"], "NUMERIC");
    assert_eq!(typed["schema"]["fields"][1]["type"], "RECORD");
    assert_eq!(typed["schema"]["fields"][1]["mode"], "REPEATED");
    let view = e.get_table("p", "d", "v").unwrap();
    assert_eq!(view["type"], "MATERIALIZED_VIEW");
    assert_eq!(view["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(
        e.list_tables("p", "d").unwrap()[1]["type"],
        "MATERIALIZED_VIEW"
    );
    e.insert("p", "d", "t", &[json!({"n":2})]).unwrap();
    assert_eq!(
        e.query("p", "SELECT n FROM `p.d.v` ORDER BY n", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":1}), json!({"n":2})]
    );
    assert!(
        e.query("p", "INSERT INTO `p.d.v` VALUES (3)", &json!({}))
            .is_err()
    );
    assert!(e.insert("p", "d", "v", &[json!({"n":3})]).is_err());
    for mode in ["WRITE_APPEND", "WRITE_TRUNCATE"] {
        assert!(
            e.write_job_rows(
                "p",
                "d",
                "v",
                &view["schema"],
                &[json!({"n":3})],
                &json!({"writeDisposition":mode})
            )
            .is_err()
        );
    }
    assert_eq!(
        e.query("p", "SELECT n FROM `p.d.v` ORDER BY n", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":1}), json!({"n":2})]
    );
    e.query("p", "DROP MATERIALIZED VIEW `p.d.v`", &json!({}))
        .unwrap();
    assert!(e.get_table("p", "d", "v").is_err());
}

#[test]
fn refresh_options_and_live_fallback() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    e.insert("p", "d", "t", &[json!({"n":1})]).unwrap();
    e.query("p","CREATE MATERIALIZED VIEW `p.d.v` OPTIONS(enable_refresh=false,refresh_interval_minutes=5) AS SELECT n FROM `p.d.t`",&json!({})).unwrap();
    let metadata = e.get_table("p", "d", "v").unwrap();
    assert_eq!(metadata["materializedView"]["enableRefresh"], false);
    assert_eq!(metadata["materializedView"]["refreshIntervalMs"], "300000");
    assert!(metadata["materializedView"]["lastRefreshTime"].is_null());
    e.query(
        "p",
        "CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.v')",
        &json!({}),
    )
    .unwrap();
    let script_refresh=e.query("p","DECLARE name STRING DEFAULT 'p.d.v'; CALL BQ.REFRESH_MATERIALIZED_VIEW(name); SELECT 42 AS n",&json!({})).unwrap();
    assert_eq!(script_refresh.rows, vec![json!({"n":42})]);
    assert!(e.get_table("p", "d", "v").unwrap()["materializedView"]["lastRefreshTime"].is_string());
    assert_eq!(
        e.query("p", "SELECT n FROM `p.d.v`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":1})]
    );
    e.insert("p", "d", "t", &[json!({"n":2})]).unwrap();
    assert_eq!(
        e.query("p", "SELECT n FROM `p.d.v` ORDER BY n", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":1}), json!({"n":2})]
    );
    let script = e
        .query(
            "p",
            "INSERT INTO `p.d.t` VALUES (3); SELECT n FROM `p.d.v` ORDER BY n",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        script.rows,
        vec![json!({"n":1}), json!({"n":2}), json!({"n":3})]
    );
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    e.write_job_rows(
        "p",
        "d",
        "t",
        &schema,
        &[json!({"n":4})],
        &json!({"writeDisposition":"WRITE_APPEND"}),
    )
    .unwrap();
    assert_eq!(
        e.query("p", "SELECT n FROM `p.d.v` ORDER BY n", &json!({}))
            .unwrap()
            .rows,
        vec![
            json!({"n":1}),
            json!({"n":2}),
            json!({"n":3}),
            json!({"n":4})
        ]
    );
    e.query(
        "p",
        "CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.v')",
        &json!({}),
    )
    .unwrap();
    e.query("p","ALTER MATERIALIZED VIEW `p.d.v` SET OPTIONS(enable_refresh=true,refresh_interval_minutes=1)",&json!({})).unwrap();
    assert_eq!(
        e.get_table("p", "d", "v").unwrap()["materializedView"]["refreshIntervalMs"],
        "60000"
    );
    assert!(
        e.query(
            "p",
            "CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.t')",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "CREATE MATERIALIZED VIEW `p.d.bad` OPTIONS(refresh_interval_minutes=0) AS SELECT 1",
            &json!({})
        )
        .is_err()
    );
    e.query("p", "DROP MATERIALIZED VIEW `p.d.v`", &json!({}))
        .unwrap();
    assert!(
        e.query(
            "p",
            "CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.v')",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn materialized_view_survives_reopen_without_stale_rows() {
    let path = std::env::temp_dir().join(format!("bq-mv-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let e = Engine::open(Some(&path)).unwrap();
        e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        e.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        e.insert("p", "d", "t", &[json!({"n":1})]).unwrap();
        e.query("p","CREATE MATERIALIZED VIEW `p.d.v` OPTIONS(enable_refresh=false) AS SELECT n FROM `p.d.t`",&json!({})).unwrap();
        e.query(
            "p",
            "CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.v')",
            &json!({}),
        )
        .unwrap();
    }
    {
        let e = Engine::open(Some(&path)).unwrap();
        assert!(
            e.get_table("p", "d", "v").unwrap()["materializedView"]["lastRefreshTime"].is_string()
        );
        e.insert("p", "d", "t", &[json!({"n":2})]).unwrap();
        assert_eq!(
            e.query("p", "SELECT n FROM `p.d.v` ORDER BY n", &json!({}))
                .unwrap()
                .rows,
            vec![json!({"n":1}), json!({"n":2})]
        );
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn oversized_and_unsupported_refreshes_keep_live_results() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    let rows: Vec<_> = (0..1025).map(|n| json!({"n":n})).collect();
    e.insert("p", "d", "t", &rows).unwrap();
    e.query(
        "p",
        "CREATE MATERIALIZED VIEW `p.d.v` OPTIONS(enable_refresh=false) AS SELECT n FROM `p.d.t`",
        &json!({}),
    )
    .unwrap();
    assert!(
        e.query(
            "p",
            "CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.v')",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT COUNT(*) AS n FROM `p.d.v`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":1025})]
    );
    e.query(
        "p",
        "CREATE MATERIALIZED VIEW `p.d.floats` OPTIONS(enable_refresh=false) AS SELECT [1,2] AS n",
        &json!({}),
    )
    .unwrap();
    assert!(
        e.query(
            "p",
            "CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.floats')",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT n FROM `p.d.floats`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":[1,2]})]
    );
}
