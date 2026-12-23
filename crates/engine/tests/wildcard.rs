use serde_json::json;

#[test]
fn wildcard_tables() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for (name, n) in [("events_2023", 1), ("events_2024", 2)] {
        e.create_table("p", "d", json!({"tableReference":{"tableId":name},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        e.insert("p", "d", name, &[json!({"n":n})]).unwrap();
    }
    let config = json!({"defaultDataset":{"datasetId":"d"}});
    for (sql, expected) in [
        (
            "SELECT _TABLE_SUFFIX year, n FROM `d.events_*` WHERE _TABLE_SUFFIX = '2024'",
            vec![json!({"year":"2024","n":2})],
        ),
        (
            "SELECT _TABLE_SUFFIX quarter FROM `d.events_*` WHERE _TABLE_SUFFIX = '2023'",
            vec![json!({"quarter":"2023"})],
        ),
        (
            "SELECT * FROM `p.d.events_*` ORDER BY n",
            vec![json!({"n":1}), json!({"n":2})],
        ),
        (
            "SELECT _TABLE_SUFFIX AS s, n FROM `d.events_*` WHERE _TABLE_SUFFIX = '2024'",
            vec![json!({"s":"2024","n":2})],
        ),
        (
            "SELECT *, _TABLE_SUFFIX AS s FROM `p.d.events_*` WHERE _TABLE_SUFFIX = '2023'",
            vec![json!({"n":1,"s":"2023"})],
        ),
        (
            "SELECT x.*, x._TABLE_SUFFIX AS s FROM `p.d.events_*` x WHERE x._TABLE_SUFFIX = '2024'",
            vec![json!({"n":2,"s":"2024"})],
        ),
    ] {
        let result = e
            .query("p", sql, &config)
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(result.rows, expected, "{sql}");
    }
    assert!(
        e.query("p", "SELECT * FROM `p.d.absent_*`", &config)
            .is_err()
    );
}

#[test]
fn wildcard_schemas_and_join() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for (name, fields, row) in [
        (
            "t_a",
            json!([{"name":"n","type":"INTEGER"}]),
            json!({"n":1}),
        ),
        (
            "t_b",
            json!([{"name":"n","type":"INTEGER"},{"name":"s","type":"STRING"}]),
            json!({"n":2,"s":"x"}),
        ),
    ] {
        e.create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":name},"schema":{"fields":fields}}),
        )
        .unwrap();
        e.insert("p", "d", name, &[row]).unwrap();
    }
    let cfg = json!({});
    let result = e.query("p", "SELECT w.n, w.s, w._TABLE_SUFFIX AS suffix FROM `p.d.t_*` w JOIN `p.d.t_b` b ON w.n = b.n", &cfg).unwrap();
    assert_eq!(result.rows, vec![json!({"n":2,"s":"x","suffix":"b"})]);
    let result = e
        .query("p", "SELECT * FROM `p.d.t_*` ORDER BY n", &cfg)
        .unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"n":1,"s":null}), json!({"n":2,"s":"x"})]
    );
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t_c"},"schema":{"fields":[{"name":"n","type":"STRING"}]}})).unwrap();
    assert!(e.query("p", "SELECT * FROM `p.d.t_*`", &cfg).is_err());
}

#[test]
fn unrelated_stars_and_views() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.shard_a` AS SELECT 1 AS n",
        &json!({}),
    )
    .unwrap();
    let result = e.query("p", "WITH other AS (SELECT * FROM (SELECT 1 AS k)) SELECT o.*, w.*, w._TABLE_SUFFIX AS s FROM other o JOIN `p.d.shard_*` w ON o.k = w.n", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"k":1,"n":1,"s":"a"})]);
    e.query(
        "p",
        "CREATE VIEW `p.d.shard_v` AS SELECT 2 AS n",
        &json!({}),
    )
    .unwrap();
    assert!(
        e.query("p", "SELECT * FROM `p.d.shard_*`", &json!({}))
            .is_err()
    );
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(12))]
    #[test]
    fn shard_suffixes(count in 1usize..24, selected in 0usize..24) {
        let e = bq_engine::Engine::open(None).unwrap();
        e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}})).unwrap();
        for n in 0..count {
            e.query("p", &format!("CREATE TABLE `p.d.t_{n:02}` AS SELECT {n} AS n"), &json!({})).unwrap();
        }
        let selected = selected % count;
        let query = format!("SELECT n, _TABLE_SUFFIX AS s FROM `p.d.t_*` WHERE _TABLE_SUFFIX = '{selected:02}'");
        let result = e.query("p", &query, &json!({})).unwrap();
        proptest::prop_assert_eq!(result.rows, vec![json!({"n":selected,"s":format!("{selected:02}")})]);
    }
}

#[test]
fn empty_prefix_and_wildcard_text_in_literal() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE d.a AS SELECT 1 AS n", &json!({}))
        .unwrap();
    let rows = e
        .query(
            "p",
            "SELECT n, 'bq_d.\"*\"' AS text FROM `p.d.*`",
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(rows, vec![json!({"n":1,"text":"bq_d.\"*\""})]);
}

#[test]
fn temporal_aliases_in_legacy_queries() {
    let e = bq_engine::Engine::open(None).unwrap();
    for (query, expected) in [
        ("SELECT x year FROM UNNEST([1]) x", json!({"year":1})),
        ("SELECT x AS year FROM UNNEST([1]) x", json!({"year":1})),
        (
            "SELECT x year -- alias\n FROM UNNEST([1]) x",
            json!({"year":1}),
        ),
        (
            "SELECT DISTINCT year FROM (SELECT 1 AS year)",
            json!({"year":1}),
        ),
        ("SELECT ALL day FROM (SELECT 1 AS day)", json!({"day":1})),
        (
            "SELECT 1 + year AS total FROM (SELECT 1 AS year)",
            json!({"total":2}),
        ),
        (
            "SELECT DATE_DIFF(DATE '2024-03-29', DATE '2024-01-31', DAY) days",
            json!({"days":58}),
        ),
    ] {
        let sql = format!("{query} /*{}*/", "x".repeat(17_000));
        let result = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{query}: {e}"));
        assert_eq!(result.rows, vec![expected], "{query}");
    }
}
