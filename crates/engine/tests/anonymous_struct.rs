use bq_engine::Engine;
use serde_json::json;

#[test]
fn unnamed_tuple_fields_have_bigquery_names() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query("p", "SELECT (1, 2) AS value", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows[0]["value"],
        json!({"_field_1": 1, "_field_2": 2})
    );
    let result = engine
        .query(
            "p",
            "SELECT STRUCT(1 AS element1, 2 AS element2) AS value",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows[0]["value"],
        json!({"element1": 1, "element2": 2})
    );
}

#[test]
fn nested_and_unnested_tuples() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query("p", "SELECT ((1, 2), (3, 4), 5) AS value", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows[0]["value"],
        json!({"_field_1":{"_field_1":1,"_field_2":2},"_field_2":{"_field_1":3,"_field_2":4},"_field_3":5})
    );
    let result = engine
        .query("p", "SELECT * FROM UNNEST([(1, 2), (3, 4)])", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"_field_1":1,"_field_2":2}),
            json!({"_field_1":3,"_field_2":4})
        ]
    );
}

#[test]
fn sized_nested_struct_fields() {
    let engine = Engine::open(None).unwrap();
    engine.query("p", "CREATE SCHEMA d", &json!({})).unwrap();
    engine.query("p", "CREATE TABLE d.t (person STRUCT<name STRING(22), children ARRAY<STRUCT<name STRING(22), bdate DATE>>>)", &json!({})).unwrap();
}

#[test]
fn tuple_membership_still_works() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            r#"SELECT (1,("this",3)) IN UNNEST([(1,("that",3)), (1,("this",3))]) AS value"#,
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["value"], true);
}

#[test]
fn anonymous_struct_in_array() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT ARRAY(SELECT STRUCT([1, 2])) AS value",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["value"], json!([{ "_field_1": [1, 2] }]));
}

#[test]
fn date_range_literal() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT RANGE<DATE> '[UNBOUNDED, 2016-12-05)' AS value",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows[0]["value"],
        json!({"start": null, "end":"2016-12-05"})
    );
}

#[test]
fn mixed_named_and_positional_struct_arrays() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT CORR(y,x) AS c, COVAR_SAMP(y,x) AS s, COVAR_POP(y,x) AS p FROM UNNEST([STRUCT(1.0 AS y, 5.0 AS x), (3.0,9.0), (4.0,7.0), (5.0,1.0), (7.0,13.0)])";
    let result = engine.query("p", sql, &json!({})).unwrap();
    for (key, expected) in [("c", 0.4), ("s", 4.0), ("p", 3.2)] {
        assert!(
            (result.rows[0][key].as_f64().unwrap() - expected).abs() < 1e-12,
            "{key}"
        );
    }
    let sql = "SELECT s.str, s.int FROM UNNEST(ARRAY<STRUCT<str STRING, int INT64>>[(\"aB\",6),(\"AB\",11),(\"AC\",2)]) AS s ORDER BY 1 COLLATE \"en_US\" ASC, 2 ASC";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"str":"aB","int":6}),
            json!({"str":"AB","int":11}),
            json!({"str":"AC","int":2})
        ]
    );
}

#[test]
fn select_star_replace_and_group_by_all() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT * REPLACE (0 AS a) FROM (SELECT 1 AS a, 2 AS b) GROUP BY ALL",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"a":0,"b":2})]);
}
