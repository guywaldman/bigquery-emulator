use bq_engine::Engine;
use serde_json::json;

#[test]
fn pivot_aliases_and_duplicate_values_keep_schema_order() {
    let e = Engine::open(None).unwrap();
    e.query("p", "CREATE TABLE t AS SELECT 1 AS x, 100 AS y, 8 AS z UNION ALL SELECT 2, CAST(NULL AS INT64), 9", &json!({})).unwrap();
    let result=e.query("p", "SELECT * FROM (SELECT x,y,z FROM t) PIVOT(COUNT(z) AS n, ANY_VALUE(x) AS a FOR y IN (100, NULL AS missing, NULL AS also_missing))", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"n_100":1,"a_100":1,"n_missing":1,"a_missing":2,"n_also_missing":1,"a_also_missing":2})
        ]
    );
    assert_eq!(
        result.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "n_100",
            "a_100",
            "n_missing",
            "a_missing",
            "n_also_missing",
            "a_also_missing"
        ]
    );
    let grouped = e
        .query(
            "p",
            "SELECT * FROM (SELECT x,y,z FROM t) PIVOT(COUNT(z) FOR y IN (100, NULL AS missing)) ORDER BY x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        grouped.rows,
        vec![
            json!({"x":1,"_100":1,"missing":0}),
            json!({"x":2,"_100":0,"missing":1})
        ]
    );
    let qualified = e.query("p", "SELECT p.n_100 AS v FROM (SELECT x,y,z FROM t) PIVOT(COUNT(z) AS n, ANY_VALUE(x) AS a FOR y IN (100)) AS p", &json!({})).unwrap();
    assert_eq!(qualified.rows, vec![json!({"v":1})]);
}

#[test]
fn string_aggregates_preserve_names_values_and_order() {
    let e = Engine::open(None).unwrap();
    e.query("p", "CREATE TABLE p AS SELECT 1 g, 'a' k, 2 n, 'b' v UNION ALL SELECT 1, 'a', 1, 'a' UNION ALL SELECT 1, 'b', 1, 'x'", &json!({})).unwrap();
    let r = e.query("p", "SELECT * FROM (SELECT g,k,n,v FROM p) PIVOT(STRING_AGG(v, '-' ORDER BY n) AS joined FOR k IN ('a', 'b', 'c')) ORDER BY g", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"g":1,"joined_a":"a-b","joined_b":"x","joined_c":null})]
    );
    let fields = r.schema["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["g", "joined_a", "joined_b", "joined_c"]
    );
    assert_eq!(fields[1]["type"], "STRING");
}

#[test]
fn bytes_string_aggregate_in_pivot() {
    let e = Engine::open(None).unwrap();
    e.query(
        "p",
        "CREATE TABLE pb AS SELECT 1 g, 'a' k, 2 n, b'bb' v UNION ALL SELECT 1, 'a', 1, b'aa'",
        &json!({}),
    )
    .unwrap();
    let r = e.query("p", "SELECT * FROM (SELECT g,k,n,v FROM pb) PIVOT(STRING_AGG(v, b'-' ORDER BY n) AS joined FOR k IN ('a', 'b'))", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"g":1,"joined_a":"YWEtYmI=","joined_b":null})]
    );
    assert_eq!(r.schema["fields"][1]["type"], "BYTES");
}

#[test]
fn integer_sum_pivot_unpivot_preserves_type_and_json() {
    let e = Engine::open(None).unwrap();
    e.query(
        "p",
        "CREATE TABLE p2 AS SELECT 'a' k, 5050000 v UNION ALL SELECT 'b', 7",
        &json!({}),
    )
    .unwrap();
    let pivot = "(SELECT k,v FROM p2) PIVOT(SUM(v) AS total FOR k IN ('a','b','c'))";
    let r = e
        .query("p", &format!("SELECT * FROM {pivot}"), &json!({}))
        .unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"total_a":5050000,"total_b":7,"total_c":null})]
    );
    assert!(
        r.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "INTEGER")
    );
    let q = format!(
        "SELECT k, v, TYPEOF(v) AS typ, TO_JSON_STRING(STRUCT(v AS v)) AS j FROM (SELECT * FROM {pivot}) UNPIVOT(v FOR k IN (total_a,total_b,total_c)) ORDER BY k"
    );
    let r = e.query("p", &q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"k":"total_a","v":5050000,"typ":"INT64","j":"{\"v\":5050000}"}),
            json!({"k":"total_b","v":7,"typ":"INT64","j":"{\"v\":7}"})
        ]
    );
    assert_eq!(r.schema["fields"][1]["type"], "INTEGER");
    let r=e.query("p","SELECT * FROM (SELECT k,v FROM p2) PIVOT(SUM(v) AS total, COUNT(*) AS n FOR k IN ('a','b'))",&json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"total_a":5050000,"n_a":1,"total_b":7,"n_b":1})]
    );
}

#[test]
fn pivot_sum_preserves_numeric_and_float_types_and_overflow() {
    let e = Engine::open(None).unwrap();
    e.query("p", "CREATE TABLE p3 AS SELECT 'a' k, NUMERIC '1.25' n, CAST(1.5 AS FLOAT64) f UNION ALL SELECT 'a', NUMERIC '2.5', CAST(2.5 AS FLOAT64)", &json!({})).unwrap();
    let r=e.query("p", "SELECT * FROM (SELECT k,n,f FROM p3) PIVOT(SUM(n) AS sn, SUM(f) AS sf FOR k IN ('a','b'))", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"sn_a":"3.750000000","sf_a":4.0,"sn_b":null,"sf_b":null})]
    );
    let fields = r.schema["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["NUMERIC", "FLOAT", "NUMERIC", "FLOAT"]
    );
    e.query(
        "p",
        "CREATE TABLE p4 AS SELECT 'a' k, 9223372036854775807 v UNION ALL SELECT 'a', 1",
        &json!({}),
    )
    .unwrap();
    assert!(
        e.query(
            "p",
            "SELECT * FROM (SELECT k,v FROM p4) PIVOT(SUM(v) AS total FOR k IN ('a'))",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn pivot_multiple_aggregates_on_literal_subquery() {
    let e = Engine::open(None).unwrap();
    for query in [
        "SELECT total_a+n_a AS v FROM (SELECT \"a\" k,42 v) PIVOT(SUM(v) AS total,COUNT(*) AS n FOR k IN (\"a\"))",
        "SELECT total_a+n_a AS v FROM (SELECT 'a' AS k,42 AS v) PIVOT(SUM(v) AS total,COUNT(*) AS n FOR k IN ('a'))",
    ] {
        let r = e.query("p", query, &json!({})).unwrap();
        assert_eq!(r.rows, vec![json!({"v":43})]);
        assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    }
    let r = e.query("p", "SELECT TYPEOF(total_a) typ, total_a+n_a v FROM (SELECT 'a' k,42 v) PIVOT(SUM(v) AS total,COUNT(*) AS n FOR k IN ('a'))", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"typ":"INT64","v":43})]);
}

#[test]
fn pivot_null_value_preserves_name_and_integer_sum_type() {
    let e = Engine::open(None).unwrap();
    e.query("p", "CREATE TABLE tp AS SELECT 1 AS x, CAST(NULL AS INT64) AS y, 4 AS z UNION ALL SELECT 2,100,8", &json!({})).unwrap();
    let q = "SELECT * FROM (SELECT x,y,z FROM tp) PIVOT(SUM(z) FOR y IN (100,NULL)) ORDER BY x";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"x":1,"_100":null,"NULL":4}),
            json!({"x":2,"_100":8,"NULL":null})
        ]
    );
    assert_eq!(r.schema["fields"][2]["name"], "NULL");
    assert_eq!(r.schema["fields"][2]["type"], "INTEGER");
    let r = e
        .query(
            "p",
            "SELECT NULL FROM (SELECT x,y,z FROM tp) PIVOT(SUM(z) FOR y IN (100,NULL))",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.schema["fields"][0]["name"], "f0_");
}

#[test]
fn pivot_does_not_name_anonymous_source_null() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT * FROM (SELECT NULL, 'a' AS k, 2 AS v) PIVOT(SUM(v) FOR k IN ('a'))";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["name"], "f0_");
}

#[test]
fn pivot_null_name_does_not_rename_anonymous_source() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT * FROM (SELECT NULL, 'a' AS k, 2 AS v) PIVOT(SUM(v) FOR k IN ('a',NULL))";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["name"], "f0_");
}

#[test]
fn pivot_single_unaliased_null_counts_matching_rows() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT * FROM (SELECT x,y FROM UNNEST([STRUCT(1 AS x, CAST(NULL AS INT64) AS y),STRUCT(2, NULL),STRUCT(3,1)])) PIVOT(COUNT(x) FOR y IN (NULL))";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"NULL":2})]);
    assert_eq!(r.schema["fields"][0]["name"], "NULL");
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
}

#[test]
fn pivot_sum_union_input_and_explicit_expression_values_keep_types() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT * FROM (SELECT CAST('NaN' AS FLOAT64) AS x, 1 AS y UNION ALL SELECT CAST('NaN' AS FLOAT64), 2 UNION ALL SELECT 1.0, 11) PIVOT(SUM(y) FOR x IN (CAST('NaN' AS FLOAT64) AS nan, 1.0 AS one))";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"nan":3,"one":11})]);
    assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
    assert_eq!(result.schema["fields"][1]["type"], "INTEGER");
    let sql = "SELECT * FROM (SELECT 'a' AS k, 9223372036854775807 AS v UNION ALL SELECT 'a', 1) PIVOT(SUM(v) FOR k IN ('a'))";
    assert!(e.query("p", sql, &json!({})).is_err());
}

#[test]
fn pivot_cte_preserves_aggregate_types() {
    let e = Engine::open(None).unwrap();
    for (value, expected, typ) in [
        ("42", json!(42), "INTEGER"),
        ("NUMERIC '1.25'", json!("1.250000000"), "NUMERIC"),
        ("CAST(1.5 AS FLOAT64)", json!(1.5), "FLOAT"),
    ] {
        let sql = format!(
            "WITH sales AS (SELECT 'a' k, {value} v), p AS (SELECT * FROM sales PIVOT(SUM(v) FOR k IN ('a','b'))) SELECT * FROM p"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows, vec![json!({"a":expected,"b":null})], "{sql}");
        assert_eq!(result.schema["fields"][0]["type"], typ, "{sql}");
        assert_eq!(result.schema["fields"][1]["type"], typ, "{sql}");
    }
}

#[test]
fn pivot_cte_temporal_alias_and_scope() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH sales AS (SELECT 'q1' quarter, 10 amount UNION ALL SELECT 'q2',15), p AS (SELECT * FROM sales PIVOT(SUM(amount) FOR quarter IN ('q1','q2'))) SELECT q1, q2 FROM p";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"q1":10,"q2":15})]);
    assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
    assert_eq!(result.schema["fields"][1]["type"], "INTEGER");
    let shadowed = "WITH sales AS (SELECT 'a' k, 7 v) SELECT * FROM (WITH sales AS (SELECT 'a' k, NUMERIC '1.25' v) SELECT * FROM sales PIVOT(SUM(v) FOR k IN ('a')))";
    let result = e.query("p", shadowed, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":"1.250000000"})]);
    assert_eq!(result.schema["fields"][0]["type"], "NUMERIC");
}
