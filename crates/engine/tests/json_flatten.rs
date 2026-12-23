use bq_engine::Engine;
use serde_json::json;

#[test]
fn json_flatten_preserves_json_values_and_order() {
    let e = Engine::open(None).unwrap();
    let q = r#"SELECT JSON_FLATTEN(JSON '[[[1,2],3],{"a":[[1]]},true,null,18446744073709551615]') AS v, JSON_FLATTEN(JSON '[]') AS empty, JSON_FLATTEN(JSON '1') AS scalar, JSON_FLATTEN(CAST(NULL AS JSON)) IS NULL AS n"#;
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"v":["1","2","3","{\"a\":[[1]]}","true","null","18446744073709551615"],"empty":[],"scalar":["1"],"n":true})
        ]
    );
    let fields = result.schema["fields"].as_array().unwrap();
    assert_eq!(fields[0]["type"], "JSON");
    assert_eq!(fields[0]["mode"], "REPEATED");
    assert!(
        e.query("p", "SELECT JSON_FLATTEN('[1,2]')", &json!({}))
            .is_err()
    );
}

#[test]
fn flatten_storage_arrow_json_element_metadata() {
    let e = Engine::open(None).unwrap();
    e.stream(
        "p",
        "SELECT JSON_FLATTEN(JSON '[1,null]') AS v",
        &json!({}),
        |batch| {
            let converted = bq_engine::external_arrow_batch(&batch)?;
            let arrow_schema::DataType::List(child) =
                converted.schema().field(0).data_type().clone()
            else {
                panic!("expected list")
            };
            assert_eq!(
                child
                    .metadata()
                    .get("ARROW:extension:name")
                    .map(String::as_str),
                Some("google:sqlType:json")
            );
            Ok(())
        },
    )
    .unwrap();
}
