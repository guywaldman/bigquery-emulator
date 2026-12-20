use bq_engine::Engine;
use serde_json::json;

#[test]
fn unix_millis_floors_negative_submillisecond_and_sign_preserves_nan() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT UNIX_MILLIS(TIMESTAMP '1969-12-31 23:59:59.999999+00') AS ms, UNIX_SECONDS(TIMESTAMP '1969-12-31 23:59:59.999999+00') AS s, UNIX_MICROS(TIMESTAMP '1969-12-31 23:59:59.999999+00') AS us, IS_NAN(SIGN(IEEE_DIVIDE(0,0))) AS nan, TYPEOF(SIGN(IEEE_DIVIDE(0,0))) AS t", &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"ms":-1,"s":-1,"us":-1,"nan":true,"t":"FLOAT64"})
    );
}

#[test]
fn normalization_and_full_unicode_casefold() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT NORMALIZE_AND_CASEFOLD('Straße') = NORMALIZE_AND_CASEFOLD('STRASSE') AS a, NORMALIZE_AND_CASEFOLD('É', NFD) = NORMALIZE_AND_CASEFOLD('é', NFD) AS b, NORMALIZE_AND_CASEFOLD('Ⅸ', NFKC) = 'ix' AS c, NORMALIZE_AND_CASEFOLD(CAST(NULL AS STRING)) AS n", &json!({})).unwrap();
    assert_eq!(result.rows[0], json!({"a":true,"b":true,"c":true,"n":null}));
}

#[test]
fn code_point_conversions_and_invalid_inputs() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT TO_CODE_POINTS('A🐝') AS text, TO_CODE_POINTS(b'\\xffA') AS bytes, CODE_POINTS_TO_STRING([65,128029]) AS s, CODE_POINTS_TO_BYTES([0,255]) AS b, CODE_POINTS_TO_STRING([]) AS empty, CODE_POINTS_TO_BYTES([1,NULL]) AS nil", &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"text":[65,128029],"bytes":[255,65],"s":"A🐝","b":"AP8=","empty":"","nil":null})
    );
    for sql in [
        "SELECT CODE_POINTS_TO_STRING([55296])",
        "SELECT CODE_POINTS_TO_STRING([1114112])",
        "SELECT CODE_POINTS_TO_BYTES([256])",
        "SELECT CODE_POINTS_TO_BYTES([-1])",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn correlation_requires_two_complete_pairs() {
    let engine = Engine::open(None).unwrap();
    let one = engine
        .query("p", "SELECT CORR(x,x) AS c FROM UNNEST([1]) x", &json!({}))
        .unwrap();
    assert!(one.rows[0]["c"].is_null());
    let incomplete = engine.query("p", "SELECT CORR(x,y) AS c FROM UNNEST([STRUCT(1 AS x, 1 AS y), STRUCT(2 AS x, NULL AS y)])", &json!({})).unwrap();
    assert!(incomplete.rows[0]["c"].is_null());
    let two = engine
        .query(
            "p",
            "SELECT CORR(x,x) AS c FROM UNNEST([1,2]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(two.rows[0]["c"], 1.0);
    let pivot = engine.query("p", "SELECT * FROM (SELECT x, x <= 2 AS k FROM UNNEST([1,2,3,4]) x) PIVOT(CORR(x,x) AS c FOR k IN (TRUE,FALSE))", &json!({})).unwrap();
    assert_eq!(
        pivot.rows[0]
            .as_object()
            .unwrap()
            .values()
            .filter(|v| **v == json!(1.0))
            .count(),
        2
    );
}

#[test]
fn date_cast_formats_and_safe_errors() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT CAST('29/02/2024' AS DATE FORMAT 'DD/MM/YYYY') AS d, CAST(DATE '2024-02-29' AS STRING FORMAT 'YYYYMMDD') AS s, SAFE_CAST('31/02/2024' AS DATE FORMAT 'DD/MM/YYYY') AS bad, CAST(b'abc' AS STRING FORMAT 'base64') AS binary", &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"d":"2024-02-29", "s":"20240229", "bad":null, "binary":"YWJj"})
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT CAST('31/02/2024' AS DATE FORMAT 'DD/MM/YYYY')",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn exact_decimal_population_variance() {
    let engine = Engine::open(None).unwrap();
    for typ in ["NUMERIC", "BIGNUMERIC"] {
        let sql = format!(
            "SELECT VAR_POP(x) AS v, IF(ABS(VAR_POP(x)-1)<0.000001,1,0) AS ok FROM UNNEST([{typ} '9007199254740992',{typ} '9007199254740994']) x"
        );
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows[0], json!({"v":1.0,"ok":1}), "{typ}");
        let sql = format!(
            "SELECT VAR_POP(x) AS v FROM UNNEST([{typ} '9007199254740992',{typ} '9007199254740993']) x"
        );
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows[0]["v"], 0.25, "{typ}");
    }
    let result = engine
        .query(
            "p",
            "SELECT VAR_POP(x) AS v FROM UNNEST([CAST(NULL AS NUMERIC)]) x",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["v"].is_null());
}

#[test]
fn having_comparison_on_null_avg() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT AVG(double_val) double_avg, AVG(uint64_val) uint64_avg, AVG(int64_val) int64_avg FROM (SELECT CAST(NULL AS FLOAT64) double_val, CAST(NULL AS INT64) uint64_val, CAST(NULL AS INT64) int64_val) HAVING double_avg > 0.5";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert!(result.rows.is_empty());
}

#[test]
fn temporal_cast_named_format_elements() {
    let engine = Engine::open(None).unwrap();
    let q = "SELECT CAST(DATE '2026-04-28' AS STRING FORMAT 'DAY|Day|day|DY|Dy|dy') AS d, CAST(DATE '2026-04-28' AS STRING FORMAT 'MONTH|Month|month|MON|Mon|mon') AS m, SAFE_CAST(TIME '12:00:00' AS STRING FORMAT 'DAY') AS bad";
    assert_eq!(
        engine.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"d":"TUESDAY  |Tuesday  |tuesday  |TUE|Tue|tue", "m":"APRIL|April|april|APR|Apr|apr", "bad":null})
        ]
    );
}
