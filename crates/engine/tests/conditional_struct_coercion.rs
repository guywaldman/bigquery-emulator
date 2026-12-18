use bq_engine::Engine;
use serde_json::json;

#[test]
fn conditional_struct_constructors_coerce_by_position() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT IF(TRUE,STRUCT(11 AS a),STRUCT(22 AS b)) AS v",
            json!({"a":11}),
        ),
        (
            "SELECT IF(FALSE,STRUCT(11 AS a),STRUCT(22 AS b)) AS v",
            json!({"a":22}),
        ),
        (
            "SELECT COALESCE(NULL,STRUCT(11 AS a),STRUCT(22 AS b)) AS v",
            json!({"a":11}),
        ),
        (
            "SELECT IFNULL(STRUCT(11 AS a),STRUCT(22 AS b)) AS v",
            json!({"a":11}),
        ),
        (
            "SELECT IF(FALSE,STRUCT(STRUCT(11 AS a) AS x),STRUCT(STRUCT(22 AS b) AS y)) AS v",
            json!({"x":{"a":22}}),
        ),
        (
            "SELECT IF(FALSE,STRUCT([STRUCT(11 AS a)] AS x),STRUCT([STRUCT(22 AS b)] AS y)) AS v",
            json!({"x":[{"a":22}]}),
        ),
        (
            "SELECT IF(FALSE,STRUCT(11 AS a),STRUCT(22.5 AS b)) AS v",
            json!({"a":22.5}),
        ),
        ("SELECT IF(FALSE,STRUCT(11 AS a),NULL) AS v", json!(null)),
        (
            "SELECT IF(FALSE,STRUCT(11 AS a),STRUCT(NULL AS b)) AS v",
            json!({"a":null}),
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
        assert_eq!(r.schema["fields"][0]["type"], "RECORD");
    }
}

#[test]
fn union_struct_constructors_coerce_before_deduplication() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT STRUCT(11 AS a) AS v UNION ALL SELECT STRUCT(22 AS b)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":{"a":11}}), json!({"v":{"a":22}})]);
    assert_eq!(r.schema["fields"][0]["fields"][0]["name"], "a");
    let r = e
        .query(
            "p",
            "SELECT STRUCT(11 AS a) AS v UNION DISTINCT SELECT STRUCT(11 AS b)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":{"a":11}})]);
}

#[test]
fn conditional_struct_scalar_subquery_is_not_a_tuple() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT IF(FALSE,(SELECT AS STRUCT 17 x,17.5 y),NULL) AS v",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows[0]["v"].is_null());
    assert_eq!(r.schema["fields"][0]["type"], "RECORD");
}

#[test]
fn typed_struct_array_from_expressions() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY<STRUCT<int64, int64>>[IF ((11, 12) IS NULL, (21, 22), (31, 32)), a] AS v FROM (SELECT (41, 42) AS a)";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"v":[{"_field_1":31,"_field_2":32},{"_field_1":41,"_field_2":42}]})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "RECORD");
}
