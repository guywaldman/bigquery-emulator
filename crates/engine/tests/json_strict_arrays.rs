use bq_engine::Engine;
use serde_json::json;

#[test]
fn strict_json_arrays_convert_and_reject_invalid_elements() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT INT64_ARRAY(JSON '[0,10,-10,1.1e2]') AS i, BOOL_ARRAY(JSON '[true,false]') AS b, STRING_ARRAY(JSON '[\"a\",\"b\"]') AS s, DOUBLE_ARRAY(JSON '[1,1.5]') AS f, SAFE.INT64_ARRAY(JSON '[1,null]') IS NULL AS n";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"i":[0,10,-10,110],"b":[true,false],"s":["a","b"],"f":[1.0,1.5],"n":true})]
    );
    let fields = r.schema["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["INTEGER", "BOOLEAN", "STRING", "FLOAT", "BOOLEAN"]
    );
    for q in [
        "SELECT INT64_ARRAY(JSON '[1,null]')",
        "SELECT INT64_ARRAY(JSON '[1,1.1]')",
        "SELECT BOOL_ARRAY(JSON '[true,1]')",
        "SELECT STRING_ARRAY(JSON '[\"a\",1]')",
        "SELECT DOUBLE_ARRAY(JSON '[1,\"1\"]')",
        "SELECT INT64_ARRAY(JSON 'null')",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}

#[test]
fn unsigned_json_negative_zero_is_zero() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT UINT32(JSON '-0.0') AS a, UINT64(JSON '-0.0') AS b, UINT32_ARRAY(JSON '[0.0,-0.0]') AS c", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":0,"b":0,"c":[0,0]})]);
}
