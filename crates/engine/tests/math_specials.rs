use bq_engine::Engine;
use serde_json::json;

#[test]
fn math_special_values_and_domain_errors() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT IS_NAN(TAN(IEEE_DIVIDE(1,0))) AS a, IS_NAN(SIN(IEEE_DIVIDE(-1,0))) AS b, IS_NAN(COS(IEEE_DIVIDE(1,0))) AS c, IS_NAN(ASIN(IEEE_DIVIDE(1,0))) AS d, IS_NAN(ACOS(IEEE_DIVIDE(-1,0))) AS e, IS_NAN(LOG(IEEE_DIVIDE(-1,0),1)) AS f, IS_NAN(LOG(1,IEEE_DIVIDE(1,0))) AS g, IS_NAN(LOG10(IEEE_DIVIDE(-1,0))) AS h, TAN(0) AS z";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"a":true,"b":true,"c":true,"d":true,"e":true,"f":true,"g":true,"h":true,"z":0.0})
        ]
    );
    for q in [
        "SELECT LOG(-1, 2)",
        "SELECT LOG(2, 1)",
        "SELECT LOG10(-1)",
        "SELECT ASIN(2)",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}

#[test]
fn angle_conversion_preserves_decimal_precision_and_type() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT CAST(RADIANS(NUMERIC '360') AS STRING) AS a, CAST(DEGREES(NUMERIC '360') AS STRING) AS b, CAST(RADIANS(BIGNUMERIC '360') AS STRING) AS c, CAST(DEGREES(BIGNUMERIC '360') AS STRING) AS d, TYPEOF(RADIANS(NUMERIC '360')) AS t, TYPEOF(DEGREES(BIGNUMERIC '360')) AS u";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"a":"6.283185307","b":"20626.48062471","c":"6.28318530717958647692528676655900576839","d":"20626.48062470963551564733573307786131966597","t":"NUMERIC","u":"BIGNUMERIC"})
        ]
    );
}

#[test]
fn angle_decimal_sign_null_and_overflow() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT CAST(RADIANS(NUMERIC '-360') AS STRING) AS a, CAST(DEGREES(BIGNUMERIC '-360') AS STRING) AS b, RADIANS(CAST(NULL AS NUMERIC)) IS NULL AS n, SAFE.DEGREES(BIGNUMERIC '5e38') IS NULL AS o";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"a":"-6.283185307","b":"-20626.48062470963551564733573307786131966597","n":true,"o":true})
        ]
    );
    assert!(
        e.query("p", "SELECT DEGREES(BIGNUMERIC '5e38')", &json!({}))
            .is_err()
    );
}

#[test]
fn angle_integer_float_and_null_keep_float_type() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT TYPEOF(RADIANS(360)) AS a, TYPEOF(DEGREES(360)) AS b, TYPEOF(RADIANS(NULL)) AS c, RADIANS(360) AS r, DEGREES(360.0) AS d";
    let row = &e.query("p", q, &json!({})).unwrap().rows[0];
    assert_eq!(
        (&row["a"], &row["b"], &row["c"]),
        (&json!("FLOAT64"), &json!("FLOAT64"), &json!("FLOAT64"))
    );
    assert!((row["r"].as_f64().unwrap() - std::f64::consts::TAU).abs() < 1e-15);
    assert!((row["d"].as_f64().unwrap() - 20626.480624709635).abs() < 1e-10);
}
