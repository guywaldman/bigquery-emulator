use arrow_array::{Array, Decimal256Array, ListArray, StructArray};
use arrow_schema::DataType;
use serde_json::json;

#[test]
fn converts_nested_bignumeric_and_nulls() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"BIGNUMERIC"},{"name":"items","type":"BIGNUMERIC","mode":"REPEATED"},{"name":"record","type":"RECORD","fields":[{"name":"v","type":"BIGNUMERIC"}]}]}})).unwrap();
    engine.insert("p", "d", "t", &[json!({"n":"-1.25","items":["0.00000000000000000000000000000000000001","2"],"record":{"v":"3.5"}}),json!({"n":null,"items":[],"record":null})]).unwrap();
    let sql = bq_engine::table_sql("p", "d", "t").unwrap();
    engine
        .stream_native("p", &sql, &json!({}), |batch| {
            let converted = bq_engine::external_arrow_batch(&batch)?;
            assert_eq!(
                converted.schema().field(0).data_type(),
                &DataType::Decimal256(76, 38)
            );
            let n = converted
                .column(0)
                .as_any()
                .downcast_ref::<Decimal256Array>()
                .unwrap();
            assert_eq!(
                n.value(0).to_string(),
                "-125000000000000000000000000000000000000"
            );
            assert!(n.is_null(1));
            let list = converted
                .column(1)
                .as_any()
                .downcast_ref::<ListArray>()
                .unwrap();
            let values = list
                .values()
                .as_any()
                .downcast_ref::<Decimal256Array>()
                .unwrap();
            assert_eq!(values.value(0).to_string(), "1");
            assert_eq!(list.value_length(1), 0);
            let record = converted
                .column(2)
                .as_any()
                .downcast_ref::<StructArray>()
                .unwrap();
            assert_eq!(record.column(0).data_type(), &DataType::Decimal256(76, 38));
            assert!(record.is_null(1));
            Ok(())
        })
        .unwrap();
    engine
        .stream_native("p", &format!("{sql} WHERE false"), &json!({}), |batch| {
            let converted = bq_engine::external_arrow_batch(&batch)?;
            assert_eq!(converted.num_rows(), 0);
            assert_eq!(
                converted.schema().field(0).data_type(),
                &DataType::Decimal256(76, 38)
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn rejects_values_outside_arrow_precision() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"BIGNUMERIC"}]}})).unwrap();
    engine.insert("p", "d", "t", &[json!({"n":"578960446186580977117854925043439539266.34992332820282019728792003956564819967"})]).unwrap();
    let err = engine
        .stream_native(
            "p",
            &bq_engine::table_sql("p", "d", "t").unwrap(),
            &json!({}),
            |batch| bq_engine::external_arrow_batch(&batch).map(|_| ()),
        )
        .unwrap_err();
    assert!(err.to_string().contains("precision 76"));
}

#[test]
fn exports_range_field_names() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"ranges"},"schema":{"fields":[{"name":"r","type":"RANGE","rangeElementType":{"type":"DATE"}}]}})).unwrap();
    engine
        .insert(
            "p",
            "d",
            "ranges",
            &[json!({"r":"[2020-01-01, 2020-02-01)"})],
        )
        .unwrap();
    engine
        .stream_native(
            "p",
            &bq_engine::table_sql("p", "d", "ranges").unwrap(),
            &json!({}),
            |batch| {
                let batch = bq_engine::external_arrow_batch(&batch)?;
                let DataType::Struct(fields) = batch.schema().field(0).data_type().clone() else {
                    panic!("expected range struct")
                };
                assert_eq!(fields[0].name(), "start");
                assert_eq!(fields[1].name(), "end");
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn exports_json_extension_metadata() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .stream(
            "p",
            "SELECT JSON '{\"a\":1}' AS value",
            &json!({}),
            |batch| {
                let batch = bq_engine::external_arrow_batch(&batch)?;
                assert_eq!(
                    batch
                        .schema()
                        .field(0)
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

#[test]
fn exports_datetime_and_geography_extension_metadata_without_mutating_input() {
    use arrow_array::{RecordBatch, StringArray, TimestampMicrosecondArray};
    use arrow_schema::{Field, Schema, TimeUnit};
    use std::{collections::HashMap, sync::Arc};
    let geography = Field::new("g", DataType::Utf8, true).with_metadata(HashMap::from([(
        "bq.logical_type".into(),
        "GEOGRAPHY".into(),
    )]));
    let datetime = Field::new("d", DataType::Timestamp(TimeUnit::Microsecond, None), true);
    let batch = RecordBatch::try_new(
        Arc::new(Schema::new(vec![geography, datetime])),
        vec![
            Arc::new(StringArray::from(vec![Some("POINT (0 0)")])),
            Arc::new(TimestampMicrosecondArray::from(vec![Some(0)])),
        ],
    )
    .unwrap();
    let converted = bq_engine::external_arrow_batch(&batch).unwrap();
    assert_eq!(
        converted
            .schema()
            .field(0)
            .metadata()
            .get("ARROW:extension:name")
            .map(String::as_str),
        Some("google:sqlType:geography")
    );
    assert_eq!(
        converted
            .schema()
            .field(0)
            .metadata()
            .get("ARROW:extension:metadata")
            .map(String::as_str),
        Some(r#"{"encoding": "WKT"}"#)
    );
    assert_eq!(
        converted
            .schema()
            .field(1)
            .metadata()
            .get("ARROW:extension:name")
            .map(String::as_str),
        Some("google:sqlType:datetime")
    );
    assert!(
        !converted
            .schema()
            .field(0)
            .metadata()
            .contains_key("bq.logical_type")
    );
    assert_eq!(
        batch
            .schema()
            .field(0)
            .metadata()
            .get("bq.logical_type")
            .map(String::as_str),
        Some("GEOGRAPHY")
    );
}
