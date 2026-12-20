use bq_engine::Engine;
use serde_json::json;

#[test]
fn unbounded_range_bounds_compare_as_values() {
    let e = Engine::open(None).unwrap();
    for typ in ["DATE", "DATETIME", "TIMESTAMP"] {
        let sql = format!(
            "SELECT r IN (RANGE<{typ}> '[UNBOUNDED, UNBOUNDED)', RANGE<{typ}> '[2020-01-01, 2021-01-01)') AS found, r NOT IN (RANGE<{typ}> '[UNBOUNDED, UNBOUNDED)') AS absent FROM UNNEST([RANGE<{typ}> '[UNBOUNDED, UNBOUNDED)', RANGE<{typ}> '[2020-01-01, 2021-01-01)', CAST(NULL AS RANGE<{typ}>)]) r"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        assert_eq!(
            result.rows,
            vec![
                json!({"found":true,"absent":false}),
                json!({"found":true,"absent":true}),
                json!({"found":null,"absent":null})
            ],
            "{typ}"
        );
    }
}

#[test]
fn range_equality_in_unnest_and_subqueries() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT RANGE<DATE> '[UNBOUNDED, UNBOUNDED)' IN UNNEST([RANGE<DATE> '[UNBOUNDED, UNBOUNDED)']) AS a, RANGE<DATE> '[UNBOUNDED, UNBOUNDED)' IN (SELECT r FROM UNNEST([RANGE<DATE> '[UNBOUNDED, UNBOUNDED)']) r) AS b, RANGE<DATE> '[UNBOUNDED, 2021-01-01)' = RANGE<DATE> '[UNBOUNDED, 2021-01-01)' AS c";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":true,"c":true})]
    );
}
