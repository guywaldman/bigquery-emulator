use bq_engine::Engine;
use serde_json::json;

#[test]
fn grouped_base_values_drive_selected_expressions() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT a, a+1 AS next, UPPER(b) AS upper_b, COUNT(*) AS n FROM (SELECT 10 AS a, 'a' AS b UNION ALL SELECT 10, 'b') t GROUP BY GROUPING SETS ((a,b),(a+1),(UPPER(b))) ORDER BY a, next, upper_b, n";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":null,"next":null,"upper_b":null,"n":1}),
            json!({"a":null,"next":null,"upper_b":null,"n":1}),
            json!({"a":null,"next":null,"upper_b":null,"n":2}),
            json!({"a":10,"next":11,"upper_b":"A","n":1}),
            json!({"a":10,"next":11,"upper_b":"B","n":1})
        ]
    );
}

#[test]
fn directly_grouped_expression_still_returns_its_value() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT x+1 AS n FROM UNNEST([1,2]) x GROUP BY GROUPING SETS(x+1) ORDER BY n",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"n":2}), json!({"n":3})]);
}

#[test]
fn grouping_projection_keeps_having_order_limit_and_leading_space() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "  SELECT a, a+1 AS next, COUNT(*) AS n FROM (SELECT 10 AS a UNION ALL SELECT 20) t GROUP BY ROLLUP(a,a+1) HAVING COUNT(*) > 0 ORDER BY a, next LIMIT 2", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":null,"next":null,"n":2}),
            json!({"a":10,"next":11,"n":1})
        ]
    );
}

#[test]
fn grouping_controls_keep_case_raw_strings_and_comments() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT a, CASE WHEN a IS NULL THEN r'missing--x' ELSE r'ok' END AS label FROM (SELECT 1 AS a) t GROUP BY ROLLUP(a) ORDER BY a -- trailing comment", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":null,"label":"missing--x"}),
            json!({"a":1,"label":"ok"})
        ]
    );
}
