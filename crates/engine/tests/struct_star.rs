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
}
