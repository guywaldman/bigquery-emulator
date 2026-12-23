use bq_engine::Engine;
use serde_json::json;

#[test]
fn aggregates_over_frames() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT i, SUM(x) OVER w AS s, AVG(x) OVER w AS a, MIN(x) OVER w AS lo, MAX(x) OVER w AS hi FROM (SELECT 1 i, BIGNUMERIC '1.00000000000000000000000000000000000001' x UNION ALL SELECT 2, BIGNUMERIC '2.00000000000000000000000000000000000001' UNION ALL SELECT 3, CAST(NULL AS BIGNUMERIC)) WINDOW w AS (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) ORDER BY i";
    let r = engine.query("p", sql, &json!({})).unwrap();
    for (i, values) in [
        [
            "1.00000000000000000000000000000000000001",
            "1.00000000000000000000000000000000000001",
            "1.00000000000000000000000000000000000001",
            "1.00000000000000000000000000000000000001",
        ],
        [
            "3.00000000000000000000000000000000000002",
            "1.50000000000000000000000000000000000001",
            "1.00000000000000000000000000000000000001",
            "2.00000000000000000000000000000000000001",
        ],
        [
            "2.00000000000000000000000000000000000001",
            "2.00000000000000000000000000000000000001",
            "2.00000000000000000000000000000000000001",
            "2.00000000000000000000000000000000000001",
        ],
    ]
    .iter()
    .enumerate()
    {
        for (k, v) in ["s", "a", "lo", "hi"].iter().zip(values) {
            assert_eq!(r.rows[i][k]["__bq_bignumeric"], *v);
        }
    }
    let r = engine.query("p", "SELECT SUM(x) OVER (ORDER BY x) AS s, AVG(x) OVER () AS a FROM (SELECT 1 x UNION ALL SELECT 2)", &json!({})).unwrap();
    assert_eq!(r.rows[1]["s"], 3);
    assert_eq!(r.rows[0]["a"], 1.5);
}

#[test]
fn null_frame_and_partition() {
    let engine = Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT SUM(x) OVER (PARTITION BY p) AS s, AVG(x) OVER (PARTITION BY p) AS a, MIN(x) OVER (PARTITION BY p) AS lo, MAX(x) OVER (PARTITION BY p) AS hi FROM (SELECT 1 p, CAST(NULL AS BIGNUMERIC) x)", &json!({})).unwrap();
    for k in ["s", "a", "lo", "hi"] {
        assert!(r.rows[0][k].is_null(), "{k}");
    }
}

#[test]
fn native_string_window() {
    let engine = Engine::open(None).unwrap();
    let r = engine
        .query(
            "p",
            "SELECT MIN(x) OVER () AS lo FROM (SELECT 'b' x UNION ALL SELECT 'a')",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["lo"], "a");
}

#[test]
fn qualify_queries() {
    let engine = Engine::open(None).unwrap();
    for (sql, count) in [
        ("SELECT 99 AS x, ROW_NUMBER() OVER() AS n QUALIFY n=1", 1),
        ("SELECT 99 AS x, ROW_NUMBER() OVER() n QUALIFY n=1", 1),
        (
            "SELECT SUM(x) OVER () n FROM (SELECT 1 x UNION ALL SELECT 2 x) QUALIFY n = 3",
            2,
        ),
        (
            "SELECT SUM(x) OVER () n FROM (SELECT BIGNUMERIC '1.00000000000000000000000000000000000001' x) QUALIFY n > 1",
            1,
        ),
        (
            "SELECT x, ROW_NUMBER() OVER(ORDER BY x) AS n FROM (SELECT 1 x UNION ALL SELECT 2 x) QUALIFY n=1",
            1,
        ),
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.rows.len(), count, "{sql}");
    }
}

#[test]
fn positional_window_parameters() {
    let engine = Engine::open(None).unwrap();
    let params = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"3"}}]});
    for sql in ["SELECT SUM(?) OVER () AS n", "SELECT AVG(?) OVER () AS n"] {
        let r = engine.query("p", sql, &params).unwrap();
        assert_eq!(r.rows.len(), 1);
    }
}

#[test]
fn positional_window_bignumeric_and_named_parameters() {
    let engine = Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"1.00000000000000000000000000000000000001"}}]});
    for sql in ["SELECT SUM(?) OVER () AS n", "SELECT AVG(?) OVER () AS n"] {
        let r = engine.query("p", sql, &config).unwrap();
        assert_eq!(
            r.rows[0]["n"]["__bq_bignumeric"],
            "1.00000000000000000000000000000000000001"
        );
    }
    let config = json!({"queryParameters":[{"name":"__bq_positional_0","parameterType":{"type":"INT64"},"parameterValue":{"value":"7"}}]});
    let r = engine
        .query(
            "p",
            "SELECT @__bq_positional_0 AS n, '?' AS s -- ?\n",
            &config,
        )
        .unwrap();
    assert_eq!(r.rows[0]["n"], 7);
    assert!(engine.query("p", "SELECT ?, @x", &config).is_err());
}

#[test]
fn positional_rewrite_preserves_indices() {
    let params = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"7"}}, {"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]});
    let engine = Engine::open(None).unwrap();
    let r = engine
        .query("p", "SELECT AVG(?) OVER (PARTITION BY ?) AS n", &params)
        .unwrap();
    assert_eq!(r.rows[0]["n"], 7.0);
}

#[test]
fn positional_reordered_arguments() {
    let config = json!({"queryParameters":[{"parameterType":{"type":"DATE"},"parameterValue":{"value":"2024-01-05"}},{"parameterType":{"type":"DATE"},"parameterValue":{"value":"2024-01-01"}}]});
    let engine = Engine::open(None).unwrap();
    let r = engine
        .query("p", "SELECT DATE_DIFF(?, ?, DAY) AS n", &config)
        .unwrap();
    assert_eq!(r.rows[0]["n"], 4);
    let (_, params) = googlesql::translate("p", None, "SELECT DATE_DIFF(?, ?, DAY)").unwrap();
    assert_eq!(
        params,
        vec![
            googlesql::Parameter::Positional(0),
            googlesql::Parameter::Positional(1)
        ]
    );

    let times = json!({"queryParameters":[{"parameterType":{"type":"TIME"},"parameterValue":{"value":"05:00:00"}},{"parameterType":{"type":"TIME"},"parameterValue":{"value":"01:00:00"}}]});
    let r = engine
        .query("p", "SELECT TIME_DIFF(?, ?, HOUR) AS n", &times)
        .unwrap();
    assert_eq!(r.rows[0]["n"], 4);
    let (_, params) = googlesql::translate("p", None, "SELECT TIME_DIFF(?, ?, HOUR)").unwrap();
    assert_eq!(
        params,
        vec![
            googlesql::Parameter::Positional(1),
            googlesql::Parameter::Positional(0)
        ]
    );
}
