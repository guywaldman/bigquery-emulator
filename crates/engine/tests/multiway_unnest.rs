use bq_engine::Engine;
use serde_json::json;
#[test]
fn multiway_unnest_modes_and_correlation() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT * FROM UNNEST([1,2] AS a, ['x'] AS b) WITH OFFSET ORDER BY 3",
            vec![
                json!({"a":1,"b":"x","offset":0}),
                json!({"a":2,"b":null,"offset":1}),
            ],
        ),
        (
            "SELECT * FROM UNNEST([1,2] AS a, ['x'] AS b, mode => 'TRUNCATE')",
            vec![json!({"a":1,"b":"x"})],
        ),
        (
            "SELECT * FROM UNNEST([1,2] AS a, CAST(NULL AS ARRAY<STRING>) AS b) ORDER BY a",
            vec![json!({"a":1,"b":null}), json!({"a":2,"b":null})],
        ),
        (
            "SELECT k, a, b FROM (SELECT 1 AS k, [3,4] AS x, [5] AS y) t, UNNEST(x AS a, y AS b) ORDER BY a",
            vec![json!({"k":1,"a":3,"b":5}), json!({"k":1,"a":4,"b":null})],
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows, expected, "{sql}");
    }
    assert!(
        e.query(
            "p",
            "SELECT * FROM UNNEST([1,2] AS a, [3] AS b, mode => 'STRICT')",
            &json!({})
        )
        .is_err()
    );
}
