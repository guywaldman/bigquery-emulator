use bq_engine::Engine;
use serde_json::json;

#[test]
fn templated_udf_field_access_preserves_json_and_struct_types() {
    let e = Engine::open(None).unwrap();
    let q = r#"CREATE TEMP FUNCTION f(x ANY TYPE) AS (JSON_VALUE(x.a)); SELECT f(JSON '{"a":"42"}') j, f(STRUCT(JSON '"42"' AS a)) s;"#;
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"j":"42","s":"42"})]);
    let r=e.query("p","CREATE TEMP FUNCTION f(x ANY TYPE) AS (x.a); SELECT f(STRUCT(42 AS a)) AS n, JSON_VALUE(f(JSON '{\"a\": \"ok\"}')) AS j;",&json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"n":42,"j":"ok"})]);
    assert!(
        e.query(
            "p",
            "CREATE TEMP FUNCTION f(x ANY TYPE) AS (x.a); SELECT f(STRUCT(42 AS b));",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn templated_json_udfs_compose_in_relational_queries() {
    let e = Engine::open(None).unwrap();
    let q = r#"CREATE TEMP FUNCTION field(x ANY TYPE) AS (JSON_VALUE(x.a)); CREATE TEMP FUNCTION label(x ANY TYPE) AS (CASE WHEN field(x) = '1' THEN STRUCT('one' AS label, 1 AS weight) ELSE STRUCT('other' AS label, 0 AS weight) END); SELECT label(j).label AS label, SUM(label(j).weight) AS total FROM UNNEST([JSON '{"a":1}',JSON '{"a":2}',JSON '{"a":1}']) j GROUP BY label ORDER BY label;"#;
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"label":"one","total":2}),
            json!({"label":"other","total":0})
        ]
    );
}

#[test]
fn json_value_works_in_grouped_queries() {
    let e = Engine::open(None).unwrap();
    let q = r#"SELECT JSON_VALUE(j, '$.a') AS k, COUNT(*) AS n FROM UNNEST([JSON '{"a":"A"}',JSON '{"a":"A"}',JSON '{"a":null}']) j GROUP BY k ORDER BY k"#;
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"k":null,"n":1}), json!({"k":"A","n":2})]
    );
}
