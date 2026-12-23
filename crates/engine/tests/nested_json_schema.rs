use bq_engine::Engine;
use serde_json::json;

#[test]
fn typed_struct_array_preserves_nested_json_schema() {
    let e = Engine::open(None).unwrap();
    let r=e.query("p", "SELECT ARRAY<STRUCT<key INT64, value JSON>>[STRUCT(1 AS key, JSON '{\"a\":1}' AS value)] AS a", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":[{"key":1,"value":"{\"a\":1}"}]})]);
    assert_eq!(r.schema["fields"][0]["fields"][1]["type"], "JSON");
}

#[test]
fn nested_json_storage_metadata_and_null() {
    use arrow_array::{Array, ListArray, StringArray, StructArray};
    use arrow_schema::DataType;

    let e = Engine::open(None).unwrap();
    e.stream(
        "p",
        r#"SELECT ARRAY<STRUCT<key INT64, value JSON>>[STRUCT(1 AS key, JSON '{"a":1}' AS value), STRUCT(2 AS key, CAST(NULL AS JSON) AS value)] AS a"#,
        &json!({}),
        |batch| {
            let converted = bq_engine::external_arrow_batch(&batch)?;
            let schema = converted.schema();
            let DataType::List(element) = schema.field(0).data_type() else { panic!("expected list") };
            let DataType::Struct(fields) = element.data_type() else { panic!("expected struct") };
            assert_eq!(fields[1].metadata().get("ARROW:extension:name").map(String::as_str), Some("google:sqlType:json"));
            let list = converted.column(0).as_any().downcast_ref::<ListArray>().unwrap();
            let structs = list.value(0);
            let structs = structs.as_any().downcast_ref::<StructArray>().unwrap();
            assert_eq!(structs.data_type(), element.data_type());
            let values = structs.column(1).as_any().downcast_ref::<StringArray>().unwrap();
            assert_eq!(values.value(0), "{\"a\":1}");
            assert!(values.is_null(1));
            Ok(())
        },
    ).unwrap();
}
