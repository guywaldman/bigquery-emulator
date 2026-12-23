use bq_engine::Engine;
use serde_json::json;
#[test]
fn window_arithmetic() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT x-ROW_NUMBER() OVER(ORDER BY x) v FROM UNNEST([2,3,4]) x ORDER BY x",
        "SELECT x-ROW_NUMBER() OVER(ORDER BY x) AS v FROM UNNEST([2,3,4]) x ORDER BY x",
        "SELECT (x-ROW_NUMBER() OVER(ORDER BY x)) v FROM UNNEST([2,3,4]) x ORDER BY x",
        "SELECT ABS(-(x-ROW_NUMBER() OVER(ORDER BY x))) AS v FROM UNNEST([2,3,4]) x ORDER BY x",
    ] {
        assert_eq!(
            e.query("p", sql, &json!({}))
                .unwrap_or_else(|err| panic!("{sql} {err:?}"))
                .rows,
            vec![json!({"v":1}), json!({"v":1}), json!({"v":1})]
        );
    }
}
