use bq_engine::Engine;
use serde_json::json;

#[test]
fn explicitly_typed_uuid_arrays_keep_values_and_type() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT TYPEOF(ARRAY<UUID>['00000000-0000-0000-0000-000000000001']) AS typ, ARRAY<UUID>['00000000-0000-0000-0000-000000000001', NULL] AS values";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"typ":"ARRAY<UUID>","values":["00000000-0000-0000-0000-000000000001",null]})]
    );
    assert!(
        engine
            .query("p", "SELECT ARRAY<UUID>['invalid']", &json!({}))
            .is_err()
    );
}

#[test]
fn approx_top_count_has_signed_count() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT TYPEOF(APPROX_TOP_COUNT(x, 1)) AS typ, APPROX_TOP_COUNT(x, 1)[OFFSET(0)].count AS n FROM UNNEST(ARRAY<UUID>['00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000001']) x";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"typ":"ARRAY<STRUCT<`value` UUID, count INT64>>", "n":2})]
    );
}

#[test]
fn new_uuid_returns_fresh_typed_values() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT TYPEOF(NEW_UUID()) AS typ, REGEXP_CONTAINS(CAST(NEW_UUID() AS STRING), r'^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$') AS valid, (SELECT COUNT(DISTINCT NEW_UUID()) FROM UNNEST([1,2,3])) AS n", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"typ":"UUID", "valid":true, "n":3})]
    );
    let first = engine
        .query("p", "SELECT CAST(NEW_UUID() AS STRING) AS v", &json!({}))
        .unwrap();
    let second = engine
        .query("p", "SELECT CAST(NEW_UUID() AS STRING) AS v", &json!({}))
        .unwrap();
    assert_ne!(first.rows[0]["v"], second.rows[0]["v"]);
}
