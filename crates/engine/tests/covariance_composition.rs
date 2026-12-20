use bq_engine::Engine;
use serde_json::json;

#[test]
fn covariance_comparison_and_arithmetic_preserve_float() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT COVAR_POP(x,x) AS v, COVAR_POP(x,x)>1 AS gt, 1<COVAR_POP(x,x) AS rev, IF(COVAR_POP(x,x)>1,1,0) AS chosen, COVAR_POP(x,x)+1 AS added FROM UNNEST([1,2,3,4]) x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"v":1.25,"gt":true,"rev":true,"chosen":1,"added":2.25})]
    );
    let sql = "SELECT IS_NAN(COVAR_POP(x,x)) AS nan, COVAR_POP(x,x)>1 AS gt FROM UNNEST([1.0,CAST('inf' AS FLOAT64)]) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"nan":true,"gt":false})]
    );
    let sql =
        "SELECT COVAR_SAMP(x,x)>1.5 AS gt, 1.5<COVAR_SAMP(x,x) AS rev FROM UNNEST([1,2,3,4]) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"gt":true,"rev":true})]
    );
}

#[test]
fn sign_of_correlation_preserves_float_and_nan() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT SIGN(CORR(x,x)) AS s, IS_NAN(SIGN(CORR(x,x))) AS n FROM UNNEST([1.0,CAST('inf' AS FLOAT64)]) x", &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "FLOAT");
    assert_eq!(result.rows[0]["n"], true);
    let result = e
        .query(
            "p",
            "SELECT SIGN(CORR(x,x)) AS s FROM UNNEST([1.0]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["s"], serde_json::Value::Null);
}
