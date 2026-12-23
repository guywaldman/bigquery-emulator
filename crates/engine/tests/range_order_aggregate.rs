use bq_engine::Engine;
use serde_json::json;

#[test]
fn aggregates_order_range_bounds() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_AGG(id ORDER BY r) AS a, ARRAY_AGG(id ORDER BY r DESC) AS d, ARRAY_CONCAT_AGG([id] ORDER BY r LIMIT 2) AS c FROM UNNEST([STRUCT(1 AS id, RANGE<DATE> '[2020-01-01, 2020-01-02)' AS r), STRUCT(2 AS id, RANGE<DATE> '[UNBOUNDED, 2020-01-02)' AS r), STRUCT(3 AS id, RANGE<DATE> '[UNBOUNDED, UNBOUNDED)' AS r), STRUCT(4 AS id, CAST(NULL AS RANGE<DATE>) AS r)])";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":[4,2,3,1],"d":[1,3,2,4],"c":[4,2]})]
    );
}

#[test]
fn computed_range_key_orders_unbounded_and_null() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.query("p", "CREATE TABLE d.t AS SELECT 1 AS id, RANGE<DATE> '[2020-01-01, 2020-01-02)' AS r UNION ALL SELECT 2, RANGE<DATE> '[UNBOUNDED, 2020-01-02)' UNION ALL SELECT 3, RANGE<DATE> '[UNBOUNDED, UNBOUNDED)' UNION ALL SELECT 4, CAST(NULL AS RANGE<DATE>)", &json!({})).unwrap();
    let result = engine.query("p", "SELECT r, id FROM d.t ORDER BY IF(r IS NULL, NULL, RANGE(RANGE_START(r), RANGE_END(r))) DESC", &json!({})).unwrap();
    assert_eq!(
        result
            .rows
            .iter()
            .map(|r| r["id"].clone())
            .collect::<Vec<_>>(),
        vec![json!(1), json!(3), json!(2), json!(4)]
    );
}

#[test]
fn window_range_min_max_use_range_order() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT id, MIN(r) OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS lo, MAX(r) OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS hi FROM UNNEST([STRUCT(1 AS id, RANGE<DATE> '[2020-01-01, 2020-01-02)' AS r), STRUCT(2 AS id, RANGE<DATE> '[UNBOUNDED, 2020-01-02)' AS r), STRUCT(3 AS id, RANGE<DATE> '[UNBOUNDED, UNBOUNDED)' AS r)]) ORDER BY id";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[1]["lo"],
        json!({"start":null,"end":"2020-01-02"})
    );
    assert_eq!(
        result.rows[2]["lo"],
        json!({"start":null,"end":"2020-01-02"})
    );
    assert_eq!(
        result.rows[2]["hi"],
        json!({"start":"2020-01-01","end":"2020-01-02"})
    );
}

#[test]
fn lag_orders_range_bounds_and_nulls() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT id, LAG(id) OVER (ORDER BY r NULLS LAST) AS prior FROM UNNEST([STRUCT(1 AS id, RANGE<DATE> '[2020-01-01, 2020-01-02)' AS r), STRUCT(2 AS id, RANGE<DATE> '[UNBOUNDED, 2020-01-02)' AS r), STRUCT(3 AS id, RANGE<DATE> '[UNBOUNDED, UNBOUNDED)' AS r), STRUCT(4 AS id, CAST(NULL AS RANGE<DATE>) AS r)]) ORDER BY id";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"id":1,"prior":3}),
            json!({"id":2,"prior":null}),
            json!({"id":3,"prior":2}),
            json!({"id":4,"prior":1})
        ]
    );
}

#[test]
fn distinct_range_aggregate_and_scalar_controls() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_AGG(DISTINCT r ORDER BY r LIMIT 2) AS a FROM UNNEST([RANGE<DATE> '[2020-01-01, 2020-01-02)', RANGE<DATE> '[UNBOUNDED, 2020-01-02)', RANGE<DATE> '[UNBOUNDED, 2020-01-02)', CAST(NULL AS RANGE<DATE>)]) r";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0]["a"],
        json!([null,{"start":null,"end":"2020-01-02"}])
    );
    let result = engine
        .query(
            "p",
            "SELECT ARRAY_AGG(DISTINCT x ORDER BY x DESC LIMIT 2) AS a FROM UNNEST([1,3,2,3]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["a"], json!([3, 2]));
}

#[test]
fn range_order_function_name_can_match_projected_alias() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE d.r AS SELECT 1 AS id, RANGE<DATE> '[2020-01-01, 2021-01-01)' AS r UNION ALL SELECT 2, RANGE<DATE> '[UNBOUNDED, 2021-01-01)'", &json!({})).unwrap();
    let sql = "SELECT r AS `IF`, r, id FROM d.r ORDER BY IF(r IS NULL, NULL, r) NULLS LAST";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows.iter().map(|v| v["id"].clone()).collect::<Vec<_>>(),
        vec![json!(2), json!(1)]
    );
}
