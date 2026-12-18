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
