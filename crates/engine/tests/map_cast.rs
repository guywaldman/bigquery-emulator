use bq_engine::Engine;
use serde_json::json;

#[test]
fn map_casts_preserve_values_and_reject_colliding_keys() {
    let engine = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT CAST(MAP_FROM_ARRAY([('1', 2), ('3', NULL)]) AS MAP<FLOAT64, STRING>) AS m) SELECT MAP_GET(m, 1.0) AS a, MAP_GET(m, 3.0) AS b, MAP_CARDINALITY(m) AS n FROM t";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":"2", "b":null, "n":2})]);
    let sql = "SELECT MAP_EMPTY(CAST(NULL AS MAP<STRING, MAP<STRING, INT64>>)) AS empty";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"empty":null})]
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT CAST(MAP_FROM_ARRAY([('1', 1), ('1.0', 2)]) AS MAP<FLOAT64, INT64>)",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT CAST(MAP_FROM_ARRAY([('bad', 1)]) AS MAP<FLOAT64, INT64>)",
                &json!({})
            )
            .is_err()
    );
    let sql = "SELECT MAP_GET(CAST(MAP_FROM_ARRAY([(STRUCT('4' AS a), 1)]) AS MAP<STRUCT<b INT64>, INT64>), STRUCT(4 AS b)) AS v";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":1})]
    );
    let sql =
        "SELECT CAST(MAP_FROM_ARRAY([(STRUCT('1.5' AS a), 1)]) AS MAP<STRUCT<b INT64>, INT64>)";
    assert!(engine.query("p", sql, &json!({})).is_err());
}
