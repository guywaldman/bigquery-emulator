use bq_engine::Engine;
use serde_json::json;

#[test]
fn nan_membership_nullif_and_case() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT CAST('NaN' AS FLOAT64) n) SELECT n IN (n) AS i, n NOT IN (n) AS ni, IS_NAN(NULLIF(n,n)) AS nul, CASE n WHEN n THEN 1 ELSE 2 END AS c, n IN (1, NULL) AS mixed, n NOT IN (1,NULL) AS nmixed, n IS NOT DISTINCT FROM n AS d FROM t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"i":false,"ni":true,"nul":true,"c":2,"mixed":null,"nmixed":null,"d":true})
    );
    let r = e.query("p", "WITH t AS (SELECT CAST('NaN' AS FLOAT64) n) SELECT n IN UNNEST([n]) AS a, n NOT IN UNNEST([n]) AS b, n IN (SELECT n) AS c, n IN UNNEST([1.0,NULL]) AS d, n IN UNNEST(CAST([] AS ARRAY<FLOAT64>)) AS empty FROM t", &json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"a":false,"b":true,"c":false,"d":null,"empty":false})
    );
    let r=e.query("p", "SELECT 1 IN (1, ERROR('not evaluated')) AS i, CASE 1 WHEN 1 THEN 7 ELSE ERROR('not evaluated') END AS c", &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"i":true,"c":7}));
    let r=e.query("p", "SELECT COUNT(*) AS n FROM (SELECT DISTINCT x FROM UNNEST([CAST('NaN' AS FLOAT64),CAST('NaN' AS FLOAT64)]) x)", &json!({})).unwrap();
    assert_eq!(r.rows[0]["n"], 1);
}

#[test]
fn min_propagates_nan_in_aggregates_and_window_frames() {
    let e = Engine::open(None).unwrap();
    let r=e.query("p", "SELECT IS_NAN(MIN(x)) AS lo, IS_NAN(MAX(x)) AS hi, IS_NAN(AVG(x)) AS av, IS_NAN(SUM(x)) AS sm FROM UNNEST([1.0,CAST('NaN' AS FLOAT64),3.0]) x", &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"lo":true,"hi":true,"av":true,"sm":true}));
    let r=e.query("p", "SELECT ord, IS_NAN(MIN(x) OVER (ORDER BY ord ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)) AS nan FROM UNNEST([STRUCT(1 AS ord,1.0 AS x),STRUCT(2 AS ord,CAST('NaN' AS FLOAT64) AS x),STRUCT(3 AS ord,3.0 AS x),STRUCT(4 AS ord,4.0 AS x)]) ORDER BY ord", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"ord":1,"nan":false}),
            json!({"ord":2,"nan":true}),
            json!({"ord":3,"nan":true}),
            json!({"ord":4,"nan":false})
        ]
    );
    let r = e
        .query(
            "p",
            "SELECT MIN(x) AS v FROM UNNEST([CAST(NULL AS FLOAT64)]) x",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows[0]["v"].is_null());
    let r = e
        .query(
            "p",
            "SELECT MIN(x) AS v FROM UNNEST(CAST([] AS ARRAY<FLOAT64>)) x",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows[0]["v"].is_null());
    let r = e
        .query("p", "SELECT MIN(x) AS v FROM UNNEST([2,1]) x", &json!({}))
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    assert_eq!(r.rows[0]["v"], 1);
}
