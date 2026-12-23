use bq_engine::Engine;
use serde_json::json;

#[test]
fn trailing_comments_preserve_ordering() {
    let e = Engine::open(None).unwrap();
    let base = "SELECT id + 0 AS id FROM UNNEST([STRUCT(1 AS id, 1.0 AS x), STRUCT(2 AS id, CAST('NaN' AS FLOAT64) AS x), STRUCT(3 AS id, CAST('-inf' AS FLOAT64) AS x)]) ORDER BY x";
    let expected = e.query("p", base, &json!({})).unwrap().rows;
    for suffix in ["-- trailing", "# trailing"] {
        let sql = format!("{base} {suffix}");
        assert_eq!(e.query("p", &sql, &json!({})).unwrap().rows, expected);
        let sql = format!("SELECT 1 AS x ORDER BY 1 {suffix}");
        assert_eq!(
            e.query("p", &sql, &json!({})).unwrap().rows,
            vec![json!({"x":1})]
        );
        let sql = format!(
            "SELECT x FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), CAST('-inf' AS FLOAT64)]) x ORDER BY x {suffix}"
        );
        assert_eq!(
            e.query("p", &sql, &json!({})).unwrap().rows,
            vec![
                json!({"x":"NaN"}),
                json!({"x":"-Infinity"}),
                json!({"x":1.0})
            ]
        );
    }
}

#[test]
fn nan_sorts_before_finite_values_in_window_and_aggregate() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT id, ROW_NUMBER() OVER (ORDER BY x) AS rn FROM UNNEST([STRUCT(1 AS id, 1.0 AS x),STRUCT(2 AS id, CAST('NaN' AS FLOAT64) AS x),STRUCT(3 AS id, CAST('-inf' AS FLOAT64) AS x)]) ORDER BY id";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"rn":3}),
            json!({"id":2,"rn":1}),
            json!({"id":3,"rn":2})
        ]
    );
    let sql = "SELECT ARRAY_AGG(id ORDER BY x) AS a FROM UNNEST([STRUCT(1 AS id, 1.0 AS x),STRUCT(2 AS id, CAST('NaN' AS FLOAT64) AS x),STRUCT(3 AS id, CAST('-inf' AS FLOAT64) AS x)])";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":[2,3,1]})]
    );
}

#[test]
fn unbounded_range_frame_orders_nan_first() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT id, COUNT(*) OVER (ORDER BY x RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS n FROM UNNEST([STRUCT(1 AS id, 1.0 AS x),STRUCT(2 AS id, CAST('NaN' AS FLOAT64) AS x),STRUCT(3 AS id, CAST('-inf' AS FLOAT64) AS x)]) ORDER BY id";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"n":3}),
            json!({"id":2,"n":1}),
            json!({"id":3,"n":2})
        ]
    );
}

#[test]
fn large_integer_and_numeric_sort_keys_remain_exact() {
    let e = Engine::open(None).unwrap();
    let sql =
        "SELECT ARRAY_AGG(x ORDER BY x) AS a FROM UNNEST([9007199254740993,9007199254740992]) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":[9007199254740992i64,9007199254740993i64]})]
    );
    let sql = "SELECT id, ROW_NUMBER() OVER (ORDER BY x) AS n FROM UNNEST([STRUCT(1 AS id, NUMERIC '9007199254740993' AS x),STRUCT(2 AS id, NUMERIC '9007199254740992' AS x)]) ORDER BY id";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"id":1,"n":2}), json!({"id":2,"n":1})]
    );
    let sql = "SELECT id, ROW_NUMBER() OVER (ORDER BY x) AS n FROM UNNEST([STRUCT(1 AS id, BIGNUMERIC '10' AS x),STRUCT(2 AS id, BIGNUMERIC '2' AS x)]) ORDER BY id";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"id":1,"n":2}), json!({"id":2,"n":1})]
    );

    let sql = "SELECT ARRAY_AGG(x ORDER BY NULL) AS a FROM UNNEST([1]) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":[1]})]
    );
}

#[test]
fn collate_word_in_literal_does_not_disable_nan_ordering() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_AGG(id ORDER BY IF(label='COLLATE', x, x)) AS a FROM UNNEST([STRUCT(1 AS id, 'COLLATE' AS label, 1.0 AS x), STRUCT(2 AS id, 'x' AS label, CAST('NaN' AS FLOAT64) AS x)])";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":[2,1]})]
    );
}
