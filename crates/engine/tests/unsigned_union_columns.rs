use arrow_schema::DataType;
use bq_engine::Engine;
use serde_json::json;

#[test]
fn unsigned_union_preserves_type_with_string_column() {
    let engine = Engine::open(None).unwrap();
    engine
        .stream(
            "p",
            "SELECT CAST(NULL AS UINT64) AS n, CAST(NULL AS STRING) AS s UNION ALL SELECT 2, 'a'",
            &json!({}),
            |batch| {
                assert_eq!(batch.schema().field(0).data_type(), &DataType::UInt64);
                Ok(())
            },
        )
        .unwrap();
}
