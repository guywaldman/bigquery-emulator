use bq_engine::Engine;
use serde_json::json;

#[test]
fn count_extrema_handles_ties_nulls_nan_and_zero() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT COUNT(* HAVING MIN t.k) AS lo, COUNT(t.v HAVING MAX t.k) AS hi FROM UNNEST([STRUCT(1 AS k, 9 AS v), STRUCT(1, NULL), STRUCT(2, 3), STRUCT(2, 4), STRUCT(NULL, 7)]) t";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"lo":2,"hi":2})]
    );
    let q = "SELECT COUNT(* HAVING MIN k) AS n FROM UNNEST([CAST('NaN' AS FLOAT64), 1.0]) k";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":0})]
    );
    let q = "SELECT COUNT(* HAVING MIN k) AS n FROM UNNEST([CAST('-0.0' AS FLOAT64), 0.0]) k";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":2})]
    );
    let q = "SELECT COUNT(* HAVING MAX k) AS n FROM UNNEST(ARRAY<INT64>[]) k";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":0})]
    );
    let q = "SELECT COUNT(* HAVING MAX k) AS n FROM UNNEST([CAST(NULL AS INT64), NULL]) k";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":0})]
    );
    assert!(
        e.query(
            "p",
            "SELECT COUNT(* HAVING MAX k) OVER () FROM UNNEST([1]) k",
            &json!({})
        )
        .is_err()
    );
}
