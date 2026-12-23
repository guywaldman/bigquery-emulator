use bq_engine::Engine;
use serde_json::json;

#[test]
fn maps_preserve_null_keys_and_values() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "WITH t AS (SELECT MAP_FROM_ARRAY([('b', 2), (NULL, 3), ('a', NULL)]) AS m) SELECT MAP_GET(m, NULL) AS null_key, MAP_GET(m, 'a', 9) AS null_value, MAP_GET(m, 'x', 9) AS absent, MAP_CONTAINS_KEY(m, NULL) AS present, MAP_CARDINALITY(m) AS n, MAP_KEYS_SORTED(m) AS keys, MAP_VALUES_SORTED_BY_KEY(m) AS vals FROM t", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"null_key":3,"null_value":null,"absent":9,"present":true,"n":3,"keys":[null,"a","b"],"vals":[3,null,2]})
        ]
    );
    let nulls = engine.query("p", "SELECT MAP_GET(MAP_FROM_ARRAY(CAST(NULL AS ARRAY<STRUCT<STRING, INT64>>)), 'x', 7) AS v, MAP_EMPTY(MAP_FROM_ARRAY(CAST(NULL AS ARRAY<STRUCT<STRING, INT64>>))) AS e", &json!({})).unwrap();
    assert_eq!(nulls.rows, vec![json!({"v":null,"e":null})]);
    let modified = engine.query("p", "WITH t AS (SELECT MAP_FROM_ARRAY([('a', 1), ('b', 2)]) AS m) SELECT MAP_GET(MAP_INSERT(m, 'c', 3), 'c') AS inserted, MAP_GET(MAP_REPLACE(m, 'a', 4), 'a') AS replaced, MAP_GET(MAP_INSERT_OR_REPLACE(m, 'a', 5, 'c', 3), 'a') AS upserted, MAP_CONTAINS_KEY(MAP_DELETE(m, 'a', 'a'), 'a') AS remains FROM t", &json!({})).unwrap();
    assert_eq!(
        modified.rows,
        vec![json!({"inserted":3,"replaced":4,"upserted":5,"remains":false})]
    );
    let filtered = engine.query("p", "WITH t AS (SELECT MAP_FROM_ARRAY([('a', 1), ('b', 2), (NULL, 3)]) m) SELECT MAP_KEYS_SORTED(MAP_FILTER(m, (k,v) -> v > 1)) AS keys, MAP_CARDINALITY(MAP_FILTER(m, (k,v) -> NULL)) AS n, MAP_CARDINALITY(SAFE.MAP_FILTER(m, (k,v) -> v > 1)) AS safe_n FROM t", &json!({})).unwrap();
    assert_eq!(
        filtered.rows,
        vec![json!({"keys":[null,"b"],"n":0,"safe_n":2})]
    );
    let lambdas = engine.query("p", "WITH t AS (SELECT MAP_FROM_ARRAY([('a', 1), ('b', 2), (NULL, 3)]) m) SELECT MAP_GET(MAP_REPLACE(m, 'a', NULL, v -> v * 10), 'a') AS a, MAP_GET(MAP_REPLACE(m, 'a', NULL, v -> v * 10), NULL) AS n FROM t", &json!({})).unwrap();
    assert_eq!(lambdas.rows, vec![json!({"a":10,"n":30})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT MAP_REPLACE(MAP_FROM_ARRAY([('a',1)]), 'a', 'a', v -> v + 1)",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT SAFE.MAP_FILTER(MAP_FROM_ARRAY([('a', 1), ('a', 2)]), (k,v) -> TRUE)",
                &json!({})
            )
            .is_err()
    );
    let safe = engine.query("p", "SELECT MAP_CARDINALITY(SAFE.MAP_FROM_ARRAY([('a', 1), ('a', 2)])) AS dup, MAP_CARDINALITY(SAFE.MAP_INSERT(MAP_FROM_ARRAY([('a', 1)]), 'a', 3)) AS exists", &json!({})).unwrap();
    assert_eq!(safe.rows, vec![json!({"dup":null,"exists":null})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT SAFE.MAP_INSERT(MAP_FROM_ARRAY([('a', 1), ('a', 2)]), 'b', 3)",
                &json!({})
            )
            .is_err()
    );
    for sql in [
        "SELECT MAP_INSERT(MAP_FROM_ARRAY([('a', 1)]), 'a', 2)",
        "SELECT MAP_REPLACE(MAP_FROM_ARRAY([('a', 1)]), 'b', 2)",
        "SELECT MAP_INSERT_OR_REPLACE(MAP_FROM_ARRAY([('a', 1)]), 'b', 2, 'b', 3)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err());
    }
    assert!(
        engine
            .query(
                "p",
                "SELECT MAP_FROM_ARRAY([(NULL, 1), (NULL, 2)])",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT MAP_FROM_ARRAY([('a', 1), ('a', 2)])",
                &json!({})
            )
            .is_err()
    );
    let r = engine.query("p", "SELECT MAP_FROM_ARRAY([('a', 1)])['a'] AS a, MAP_FROM_ARRAY([(NULL, 2)])[NULL] AS n, MAP_FROM_ARRAY([('a', 1)])['x'] AS absent, MAP_FROM_ARRAY([('a', 1)])[SAFE_KEY('x')] AS missing, MAP_FROM_ARRAY([('a', CAST(NULL AS INT64))])[KEY('a')] AS value_null", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":1,"n":2,"absent":null,"missing":null,"value_null":null})]
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT MAP_FROM_ARRAY([('a', 1)])[KEY('x')]",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query("p", "SELECT MAP_FROM_ARRAY([STRUCT(1, 2, 3)])", &json!({}))
            .is_err()
    );
}
