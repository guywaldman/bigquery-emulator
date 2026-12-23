use serde_json::json;
#[test]
fn pipe_assert_checks_rows_before_later_filters() {
    let e = bq_engine::Engine::open(None).unwrap();
    let q = "SELECT x FROM UNNEST([1,2,3]) x |> ASSERT x>0, ERROR('must be lazy') |> WHERE x>1 ORDER BY x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"x":2}), json!({"x":3})]
    );
    for q in [
        "SELECT x FROM UNNEST([1,2,3]) x |> ASSERT x>1 |> WHERE x>1",
        "SELECT x FROM UNNEST([1]) x |> ASSERT NULL",
        "SELECT x FROM UNNEST([1]) x |> ASSERT FALSE, 'payload'",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
    assert!(
        e.query("p", "SELECT 1 AS x |> ASSERT 1", &json!({}))
            .is_err()
    );
    let q = "SELECT (FROM UNNEST([1,2,3]) x |> WHERE x>k |> ASSERT x>1 |> AGGREGATE COUNT(*)) AS n FROM UNNEST([1,2]) k ORDER BY k";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":2}), json!({"n":1})]
    );
    let q = "SELECT (FROM UNNEST([3,4]) x |> ASSERT x>k |> AGGREGATE COUNT(*)) AS n FROM UNNEST([1,2]) k ORDER BY k";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":2}), json!({"n":2})]
    );
}
