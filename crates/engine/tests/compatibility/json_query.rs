use bq_engine::Engine;
use serde_json::json;

#[test]
fn json_logical_type_survives_query_projection() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"j","type":"JSON"},{"name":"s","type":"STRING"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"j":"{\"n\":1}","s":"text"})])
        .unwrap();
    let result = engine
        .query(
            "p",
            "SELECT j AS renamed, s, JSON '{\"x\":2}' AS literal FROM `p.d.t`",
            &json!({}),
        )
        .unwrap();
    let fields = result.schema["fields"].as_array().unwrap();
    assert_eq!(fields[0]["type"], "JSON");
    assert_eq!(fields[1]["type"], "STRING");
    assert_eq!(fields[2]["type"], "JSON");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(result.rows[0]["renamed"].as_str().unwrap())
            .unwrap(),
        json!({"n":1})
    );
}

#[test]
fn json_default_paths_and_conversions() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT JSON_VALUE(JSON '42') AS x", json!("42")),
        ("SELECT JSON_VALUE('42') AS x", json!("42")),
        (
            "SELECT JSON_VALUE_ARRAY(JSON '[1,2]')[OFFSET(1)] AS x",
            json!("2"),
        ),
        ("SELECT INT64(JSON '42') AS x", json!(42)),
        ("SELECT BOOL(JSON 'true') AS x", json!(true)),
        ("SELECT STRING(JSON '\"hello\"') AS x", json!("hello")),
        ("SELECT LAX_BOOL(JSON '2') AS x", json!(true)),
        ("SELECT LAX_STRING(JSON 'true') AS x", json!("true")),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["x"], expected, "{sql}");
    }
}

#[test]
fn json_value_array_edge_cases() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT JSON_VALUE_ARRAY(JSON '[1,{}]') AS x",
        "SELECT JSON_VALUE_ARRAY(JSON '42') AS x",
        "SELECT JSON_VALUE_ARRAY('invalid') AS x",
    ] {
        assert!(
            e.query("p", sql, &json!({}))
                .unwrap_or_else(|err| panic!("{sql}: {err}"))
                .rows[0]["x"]
                .is_null()
        );
    }
    assert!(
        e.query("p", "SELECT JSON_VALUE_ARRAY(JSON '[1,null]')", &json!({}))
            .is_err()
    );
}

#[test]
fn json_array_mutations() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT JSON_VALUE(JSON_ARRAY_INSERT(JSON '[1,3]', '$[1]', 2), '$[1]') AS x",
            "2",
        ),
        (
            "SELECT JSON_VALUE(JSON_ARRAY_APPEND(JSON '{\"a\":[1]}', '$.a', 2), '$.a[1]') AS x",
            "2",
        ),
        (
            "SELECT JSON_VALUE(JSON_ARRAY_APPEND(JSON '[1]', '$', [2,3], append_each_element => FALSE), '$[1][1]') AS x",
            "3",
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["x"], expected, "{sql}");
    }
}

#[test]
fn strict_json_conversions_validate_the_value_before_casting() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT INT64(JSON '10.0') AS n, INT64(JSON '9223372036854775807') AS max_i, BOOL(JSON 'false') AS flag", &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"n":10,"max_i":i64::MAX,"flag":false})
    );
    for expression in [
        "INT64(JSON '10.1')",
        "INT64(JSON '9223372036854775808')",
        "INT64(JSON '\"42\"')",
        "INT64(JSON 'null')",
        "BOOL(JSON '2')",
        "STRING(JSON 'true')",
        "STRING(JSON '{}')",
    ] {
        assert!(
            e.query("p", &format!("SELECT {expression}"), &json!({}))
                .is_err(),
            "{expression}"
        );
        let row = e
            .query("p", &format!("SELECT SAFE.{expression} AS v"), &json!({}))
            .unwrap_or_else(|e| panic!("{expression}: {e}"));
        assert!(row.rows[0]["v"].is_null(), "{expression}");
    }
}

#[test]
fn json_mutation_nulls_and_options() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT JSON_VALUE(JSON_ARRAY_APPEND(JSON '[1]', NULL, 9), '$[0]') AS x",
            "1",
        ),
        (
            "SELECT JSON_VALUE(JSON_ARRAY_APPEND(JSON '[1]', '$', 9, append_each_element => NULL), '$[0]') AS x",
            "1",
        ),
        (
            "SELECT JSON_VALUE(JSON_ARRAY_APPEND(JSON '[]', '$', NULL), '$[0]') IS NULL AS x",
            "true",
        ),
        (
            "SELECT JSON_VALUE(JSON_ARRAY_APPEND(JSON '[]', '$', 1, '$', 2, '$', 3), '$[2]') AS x",
            "3",
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(
            r.rows[0]["x"].to_string().trim_matches('"'),
            expected,
            "{sql}"
        );
    }
    assert!(
        e.query(
            "p",
            "SELECT JSON_ARRAY_APPEND(JSON '[]', '$', 1, insert_each_element => TRUE)",
            &json!({})
        )
        .is_err()
    );
}
