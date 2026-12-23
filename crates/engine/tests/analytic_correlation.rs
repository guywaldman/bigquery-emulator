use bq_engine::Engine;
use serde_json::json;
#[test]
fn window_correlation_requires_two_complete_pairs() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT i, CORR(x,y) OVER w AS a, CORR(x,y) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS b FROM (SELECT 1 AS i, 1 AS x, 1 AS y UNION ALL SELECT 2, NULL, 2 UNION ALL SELECT 3, 3, 3) WINDOW w AS (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) ORDER BY i";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"i":1,"a":null,"b":null}),
            json!({"i":2,"a":null,"b":null}),
            json!({"i":3,"a":null,"b":null})
        ]
    );
    let r = e
        .query(
            "p",
            "SELECT CORR(x,y) OVER () AS c FROM (SELECT 1 AS x,1 AS y UNION ALL SELECT 2,2)",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows.iter().all(|row| row["c"] == json!(1.0)));
    let r = e.query("p", "SELECT CORR(x,y) OVER () AS c FROM (SELECT 1 AS x, 3 AS y UNION ALL SELECT 2, 1 UNION ALL SELECT 3, 2)", &json!({})).unwrap();
    assert!(
        r.rows
            .iter()
            .all(|row| (row["c"].as_f64().unwrap() + 0.5).abs() < 1e-14)
    );
    let r = e
        .query(
            "p",
            "SELECT CORR(x,y) OVER () AS c FROM (SELECT 1 AS x, 2 AS y UNION ALL SELECT 2, 1)",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows.iter().all(|row| row["c"] == json!(-1.0)));
}

#[test]
fn window_correlation_keeps_parameters_and_volatile_order_single() {
    let e = Engine::open(None).unwrap();
    for (placeholder, config) in [
        (
            "?",
            json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]}),
        ),
        (
            "@n",
            json!({"queryParameters":[{"name":"n","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]}),
        ),
    ] {
        let sql = format!(
            "SELECT CORR(x,y) OVER (ORDER BY x ROWS BETWEEN {placeholder} PRECEDING AND CURRENT ROW) AS c FROM (SELECT 1 AS x,1 AS y UNION ALL SELECT 2,2) ORDER BY x"
        );
        let r = e.query("p", &sql, &config).unwrap();
        assert_eq!(r.rows.len(), 2);
        let (_, params) = googlesql::translate("p", None, &sql).unwrap();
        assert_eq!(params.len(), 1);
    }
    for sql in [
        "SELECT CORR(x,y) OVER (ORDER BY RAND()) FROM (SELECT 1 x, 1 y)",
        "SELECT CORR(x,y) OVER w FROM (SELECT 1 x, 1 y) WINDOW w AS (ORDER BY RAND())",
    ] {
        let translated = googlesql::translate("p", None, sql)
            .unwrap()
            .0
            .to_ascii_lowercase();
        assert_eq!(translated.matches("rand").count(), 1, "{translated}");
        assert!(!translated.contains("case when count"), "{translated}");
    }
}
