use bq_engine::Engine;
use serde_json::json;

#[test]
fn expression_star_expands_struct_fields() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT t.s.* FROM (SELECT STRUCT(11 AS a,22 AS b) AS s) t",
        "SELECT DISTINCT t.s.* FROM (SELECT STRUCT(11 AS a,22 AS b) AS s) t",
        "SELECT t.s.n.* FROM (SELECT STRUCT(STRUCT(11 AS a,22 AS b) AS n) AS s) t",
        "SELECT (STRUCT(11 AS a,22 AS b)).* FROM (SELECT 1)",
        "SELECT (STRUCT(11 AS a,22 AS b)).*",
        "SELECT t.a[OFFSET(0)].* FROM (SELECT [STRUCT(11 AS a,22 AS b)] AS a) t",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows, vec![json!({"a":11,"b":22})], "{sql}");
        assert_eq!(r.schema["fields"][0]["name"], "a");
        assert_eq!(r.schema["fields"][1]["name"], "b");
    }
    let r = e
        .query(
            "p",
            "SELECT t.* FROM (SELECT 11 AS a,22 AS b) t",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"a":11,"b":22})]);
    let q = "SELECT t.s.* EXCEPT(b) REPLACE(t.s.a*10 AS a) FROM (SELECT STRUCT(1 AS a,2 AS b,3 AS c) AS s) t";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":10,"c":3})]);
    assert_eq!(r.schema["fields"][0]["name"], "a");
    assert_eq!(r.schema["fields"][1]["name"], "c");
    let scoped =
        "SELECT t.s.* REPLACE(t.a*10 AS a) FROM (SELECT 5 AS a,STRUCT(1 AS a,2 AS b) AS s) t";
    let r = e.query("p", scoped, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":50,"b":2})]);
    let r = e
        .query(
            "p",
            "SELECT t.s.* EXCEPT(b) FROM (SELECT STRUCT(1 AS a,2 AS b,3 AS c) AS s) t",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"a":1,"c":3})]);
}
