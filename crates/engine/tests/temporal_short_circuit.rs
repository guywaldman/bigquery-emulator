use bq_engine::Engine;
use serde_json::json;

#[test]
fn unix_seconds_respects_conditional_evaluation_and_flooring() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT IF(TRUE,42,UNIX_SECONDS(PARSE_TIMESTAMP('%F','invalid'))) AS a, IF(FALSE,UNIX_SECONDS(PARSE_TIMESTAMP('%F','invalid')),42) AS b, UNIX_SECONDS(TIMESTAMP '1969-12-31 23:59:59.999999+00') AS c, UNIX_SECONDS(TIMESTAMP '1969-12-31 23:59:59+00') AS d, UNIX_SECONDS(TIMESTAMP '1970-01-01 00:00:00.999999+00') AS e, UNIX_SECONDS(CAST(NULL AS TIMESTAMP)) AS f";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":42,"b":42,"c":-1,"d":-1,"e":0,"f":null})]
    );
    for q in [
        "SELECT IF(FALSE,42,UNIX_SECONDS(PARSE_TIMESTAMP('%F','invalid')))",
        "SELECT IF(TRUE,UNIX_SECONDS(PARSE_TIMESTAMP('%F','invalid')),42)",
    ] {
        assert!(e.query("p", q, &json!({})).is_err());
    }
}
