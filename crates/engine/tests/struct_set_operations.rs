use bq_engine::Engine;
use serde_json::json;
#[test]
fn set_operations_compare_struct_fields_by_position() {
    let e = Engine::open(None).unwrap();
    e.query(
        "p",
        "CREATE TABLE structs AS SELECT STRUCT(11 AS a,111 AS b) l, STRUCT(11.0 AS c,111 AS d) r",
        &json!({}),
    )
    .unwrap();
    for (op, expected) in [
        ("INTERSECT DISTINCT", vec![json!({"v":{"a":11.0,"b":111}})]),
        ("EXCEPT DISTINCT", vec![]),
        ("UNION DISTINCT", vec![json!({"v":{"a":11.0,"b":111}})]),
        (
            "UNION ALL",
            vec![
                json!({"v":{"a":11.0,"b":111}}),
                json!({"v":{"a":11.0,"b":111}}),
            ],
        ),
    ] {
        let q = format!("SELECT l AS v FROM structs {op} SELECT r AS v FROM structs");
        let r = e.query("p", &q, &json!({})).unwrap();
        assert_eq!(r.rows, expected);
        let fields = r.schema["fields"][0]["fields"].as_array().unwrap();
        assert_eq!(
            fields
                .iter()
                .map(|f| f["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(fields[0]["type"], "FLOAT");
    }
}

#[test]
fn set_operations_preserve_nested_nulls_and_precedence() {
    let e = Engine::open(None).unwrap();
    e.query("p", "CREATE TABLE nested_structs AS SELECT STRUCT(11 AS a, CAST(NULL AS STRUCT<x INT64>) AS b) l, STRUCT(11 AS c, CAST(NULL AS STRUCT<y INT64>) AS d) r", &json!({})).unwrap();
    let r = e
        .query(
            "p",
            "SELECT l AS v FROM nested_structs UNION DISTINCT SELECT r FROM nested_structs",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":{"a":11,"b":null}})]);
    let r = e
        .query(
            "p",
            "SELECT 1 AS a, 2 AS b EXCEPT DISTINCT SELECT 1, 2 INTERSECT DISTINCT SELECT 3, 4",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"a":1,"b":2})]);
    let r = e
        .query(
            "p",
            "SELECT * EXCEPT(b) FROM (SELECT 1 AS a, 2 AS b)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"a":1})]);
}

#[test]
fn untyped_null_before_mixed_struct_branches_keeps_positional_fields() {
    let e = Engine::open(None).unwrap();
    e.query(
        "p",
        "CREATE TABLE t AS SELECT STRUCT(11 AS a,111 AS b) l,STRUCT(22 AS c,222 AS d) r",
        &json!({}),
    )
    .unwrap();
    for q in [
        "SELECT NULL v UNION ALL SELECT l FROM t UNION ALL SELECT r FROM t",
        "SELECT NULL v UNION ALL SELECT STRUCT(11 AS a,111 AS b) UNION ALL SELECT r FROM t",
    ] {
        let r = e.query("p", q, &json!({})).unwrap();
        assert_eq!(
            r.rows,
            vec![
                json!({"v":null}),
                json!({"v":{"a":11,"b":111}}),
                json!({"v":{"a":22,"b":222}})
            ]
        );
        assert_eq!(r.schema["fields"][0]["fields"].as_array().unwrap().len(), 2);
    }
    for (op, expected) in [
        ("INTERSECT DISTINCT", vec![json!({"v":{"a":11,"b":111}})]),
        ("EXCEPT DISTINCT", vec![]),
    ] {
        let q = format!("SELECT l v FROM t {op} SELECT STRUCT(11 AS c,111 AS d)");
        assert_eq!(e.query("p", &q, &json!({})).unwrap().rows, expected);
    }
}

#[test]
fn nested_untyped_null_before_structs_keeps_positional_fields() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT STRUCT(NULL AS nested) v UNION ALL SELECT STRUCT(STRUCT(11 AS a,111 AS b) AS nested) UNION ALL SELECT STRUCT(STRUCT(22 AS c,222 AS d) AS nested)";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"v":{"nested":null}}),
            json!({"v":{"nested":{"a":11,"b":111}}}),
            json!({"v":{"nested":{"a":22,"b":222}}})
        ]
    );
    assert_eq!(
        r.schema["fields"][0]["fields"][0]["fields"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
