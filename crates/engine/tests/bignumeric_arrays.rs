use bq_engine::Engine;
use serde_json::json;

#[test]
fn typed_bignumeric_arrays_preserve_precision_and_types() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ARRAY<BIGNUMERIC>[0,1.00000000000000000000000000000000000001,-1.00000000000000000000000000000000000001] AS v, CAST(NULL AS ARRAY<BIGNUMERIC>) IS NULL AS n, (CAST(STRUCT(42 AS a) AS STRUCT<b BIGNUMERIC>)).b AS b";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"v":[{"__bq_bignumeric":"0"},{"__bq_bignumeric":"1.00000000000000000000000000000000000001"},{"__bq_bignumeric":"-1.00000000000000000000000000000000000001"}],"n":true,"b":{"__bq_bignumeric":"42"}})
        ]
    );
    assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(r.schema["fields"][0]["mode"], "REPEATED");
    assert_eq!(r.schema["fields"][2]["type"], "BIGNUMERIC");
    let q =
        "SELECT ARRAY<BIGNUMERIC>[CAST(1.00000000000000000000000000000000000001 AS FLOAT64)] AS v";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":[{"__bq_bignumeric":"1"}]})]);
    let q = "SELECT ARRAY<BIGNUMERIC>[] AS e, ARRAY<BIGNUMERIC>[NULL, 1] AS a, (CAST(STRUCT(CAST(NULL AS INT64) AS a) AS STRUCT<b BIGNUMERIC>)).b IS NULL AS n";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"e":[],"a":[null,{"__bq_bignumeric":"1"}],"n":true})]
    );
    let r = e
        .query(
            "p",
            "SELECT ARRAY<BIGNUMERIC>[-1e-38, 2.5e2] AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"v":[{"__bq_bignumeric":"-0.00000000000000000000000000000000000001"},{"__bq_bignumeric":"250"}]})
        ]
    );
    let config = json!({"parameterMode":"NAMED","queryParameters":[{"name":"p","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"2.00000000000000000000000000000000000001"}}]});
    let r = e.query("p", "SELECT ARRAY<BIGNUMERIC>[/* lead */ 1.00000000000000000000000000000000000001 /* tail */, @p] AS v", &config).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"v":[{"__bq_bignumeric":"1.00000000000000000000000000000000000001"},{"__bq_bignumeric":"2.00000000000000000000000000000000000001"}]})
        ]
    );
}
