use bq_engine::Engine;
use serde_json::json;

#[test]
fn array_agg_filter_keeps_nulls_orders_and_limits() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_AGG(x WHERE x > 1 ORDER BY x DESC LIMIT 2) AS a, ARRAY_AGG(x RESPECT NULLS WHERE k > 1 ORDER BY k) AS b, ARRAY_AGG(x IGNORE NULLS WHERE k > 1 ORDER BY k) AS c, ARRAY_AGG(DISTINCT x WHERE k > 1) AS d FROM UNNEST([STRUCT(1 AS k, 1 AS x), STRUCT(2 AS k, NULL AS x), STRUCT(3 AS k, 3 AS x), STRUCT(4 AS k, 2 AS x)])";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["a"], json!([3, 2]));
    assert_eq!(result.rows[0]["b"], json!([null, 3, 2]));
    assert_eq!(result.rows[0]["c"], json!([3, 2]));
    let d = result.rows[0]["d"].as_array().unwrap();
    assert_eq!(d.len(), 3);
    assert!(d.contains(&json!(null)) && d.contains(&json!(2)) && d.contains(&json!(3)));
}

#[test]
fn array_agg_filter_guards_value_and_returns_null_for_no_matches() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_AGG(CAST(x AS INT64) WHERE x != 'bad') AS a, ARRAY_AGG(x WHERE FALSE) AS b, ARRAY_AGG(x WHERE TRUE LIMIT 0) AS c FROM UNNEST(['bad', '2']) x";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["a"], json!([2]));
    assert!(result.rows[0]["b"].is_null());
    assert!(result.rows[0]["c"].is_null());
}

#[test]
fn multi_level_array_agg_groups_single_key_and_rejects_other_shapes() {
    let engine = Engine::open(None).unwrap();
    for modifier in ["IGNORE NULLS", "RESPECT NULLS", ""] {
        let q = format!(
            "SELECT ARRAY_AGG(x {modifier} GROUP BY x ORDER BY x LIMIT 2) AS a FROM UNNEST([200,200,2000]) x"
        );
        assert_eq!(
            engine.query("p", &q, &json!({})).unwrap().rows[0]["a"],
            json!([200, 2000])
        );
    }
    let q = "SELECT ARRAY_AGG(DISTINCT x IGNORE NULLS GROUP BY x ORDER BY x DESC LIMIT 2) a FROM UNNEST([200,200,2000]) x";
    assert_eq!(
        engine.query("p", q, &json!({})).unwrap().rows[0]["a"],
        json!([2000, 200])
    );
    let q = "SELECT ARRAY_AGG(x RESPECT NULLS GROUP BY x ORDER BY x) a, ARRAY_AGG(x IGNORE NULLS GROUP BY x ORDER BY x) b FROM UNNEST(['a','a',NULL]) x";
    let r = engine.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows[0]["a"], json!([null, "a"]));
    assert_eq!(r.rows[0]["b"], json!(["a"]));
    for q in [
        "SELECT ARRAY_AGG(x GROUP BY x ORDER BY x) FROM UNNEST([CAST('NaN' AS FLOAT64), 1.0]) x",
        "SELECT ARRAY_AGG(x GROUP BY y) FROM UNNEST([STRUCT(1 x, 2 y)])",
        "SELECT ARRAY_AGG(x GROUP BY x ORDER BY x + 1) FROM UNNEST([1,2]) x",
    ] {
        assert!(engine.query("p", q, &json!({})).is_err());
    }
    let r = engine
        .query(
            "p",
            "SELECT ARRAY_AGG(x IGNORE NULLS ORDER BY x LIMIT 2) a FROM UNNEST([200,NULL,2000]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["a"], json!([200, 2000]));
}
