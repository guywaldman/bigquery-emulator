use bq_engine::Engine;
use serde_json::json;

#[test]
fn simple_case_with_arrays_of_structs() {
    let engine = Engine::open(None).unwrap();
    let query = r#"SELECT CASE x
         WHEN 1 THEN [s1, s2]
         WHEN 2 THEN [s2]
         WHEN 3 THEN [s3]
       END AS s
FROM (SELECT x,
        (1, false) AS s1,
        (NULL, true) AS s2,
        CAST(NULL AS STRUCT<INT64, BOOL>) AS s3
      FROM UNNEST([2, 1, 3]) AS x)"#;
    let result = engine.query("p", query, &json!({})).unwrap();

    assert_eq!(result.rows.len(), 3);
    assert_eq!(result.rows[0]["s"][0]["_field_2"], true);
    assert_eq!(result.rows[1]["s"][0]["_field_1"], 1);
    assert!(result.rows[2]["s"][0].is_null());
}

#[test]
fn anonymous_and_named_branch_fields_keep_their_values() {
    let engine = Engine::open(None).unwrap();
    let query = "SELECT CASE WHEN flag THEN [a] ELSE [b] END AS s FROM (SELECT flag, (11,22) AS a, STRUCT(33 AS x,44 AS y) AS b FROM UNNEST([TRUE,FALSE]) flag)";
    let result = engine.query("p", query, &json!({})).unwrap();

    assert_eq!(result.rows[0]["s"][0]["x"], 11);
    assert_eq!(result.rows[0]["s"][0]["y"], 22);
    assert_eq!(result.rows[1]["s"][0]["x"], 33);
    assert_eq!(result.rows[1]["s"][0]["y"], 44);
}
