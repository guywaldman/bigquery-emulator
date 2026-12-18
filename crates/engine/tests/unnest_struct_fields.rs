use serde_json::json;
#[test]
fn unaliased_struct_unnest() {
    let e = bq_engine::Engine::open(None).unwrap();
    for sql in [
        "SELECT x,w FROM UNNEST([STRUCT('a' AS x,10 AS w),STRUCT('b' AS x,1 AS w)]) ORDER BY x",
        "SELECT * FROM UNNEST([STRUCT('a' AS x,10 AS w),STRUCT('b' AS x,1 AS w)]) ORDER BY x",
        "SELECT x,w FROM UNNEST(ARRAY<STRUCT<x STRING,w INT64>>[STRUCT('a' AS x,10 AS w),STRUCT('b' AS x,1 AS w)]) ORDER BY x",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
        assert_eq!(
            r.rows,
            vec![json!({"x":"a","w":10}), json!({"x":"b","w":1})]
        );
    }
    let r=e.query("p","SELECT x, pos FROM UNNEST([STRUCT('a' AS x), STRUCT('b' AS x)]) WITH OFFSET AS pos ORDER BY pos",&json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"x":"a","pos":0}), json!({"x":"b","pos":1})]
    );
    let r = e
        .query(
            "p",
            "SELECT s.x AS x FROM UNNEST([STRUCT('a' AS x)]) s",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["x"], "a");
    let r = e
        .query("p", "SELECT x FROM UNNEST([1,2]) x ORDER BY x", &json!({}))
        .unwrap();
    assert_eq!(r.rows[0]["x"], 1);
    let sql = "SELECT APPROX_TOP_SUM(x,w,1)[OFFSET(0)].value FROM UNNEST([STRUCT('a' AS x,10 AS w),STRUCT('b' AS x,1 AS w)])";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
    assert_eq!(r.rows[0].as_object().unwrap().values().next().unwrap(), "a");
}
