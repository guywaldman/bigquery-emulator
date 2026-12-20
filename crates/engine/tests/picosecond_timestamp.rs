use arrow_array::{Array, Decimal128Array, StringArray, StructArray, TimestampMicrosecondArray};
use bq_engine::{Engine, external_arrow_batch, external_arrow_batch_with_precision};
use serde_json::json;

#[test]
fn stores_pico_timestamps_losslessly() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"ts","type":"TIMESTAMP","timestampPrecision":"12"}]}})).unwrap();
    e.insert(
        "p",
        "d",
        "t",
        &[
            json!({"ts":"2025-01-01T00:00:00.123456789012Z"}),
            json!({"ts":"1969-12-31T23:59:59.999999000001Z"}),
            json!({"ts":null}),
        ],
    )
    .unwrap();
    e.stream_native(
        "p",
        "SELECT * FROM bq_70_64.t ORDER BY ts NULLS LAST",
        &json!({}),
        |batch| {
            let values = batch
                .column(0)
                .as_any()
                .downcast_ref::<StructArray>()
                .unwrap();
            let picos = values
                .column(0)
                .as_any()
                .downcast_ref::<Decimal128Array>()
                .unwrap();
            assert_eq!(picos.value(0), -999_999);
            assert_eq!(picos.value(1), 1_735_689_600_123_456_789_012);
            assert!(values.is_null(2));
            let exact = external_arrow_batch_with_precision(&batch, true)?;
            let exact = exact
                .column(0)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap();
            assert_eq!(exact.value(0), "1969-12-31T23:59:59.999999000001Z");
            assert_eq!(exact.value(1), "2025-01-01T00:00:00.123456789012Z");
            assert!(exact.is_null(2));
            let truncated = external_arrow_batch(&batch)?;
            let truncated = truncated
                .column(0)
                .as_any()
                .downcast_ref::<TimestampMicrosecondArray>()
                .unwrap();
            assert_eq!(truncated.value(0), -1);
            assert_eq!(truncated.value(1), 1_735_689_600_123_456);
            assert!(truncated.is_null(2));
            Ok(())
        },
    )
    .unwrap();
    assert!(
        e.query("p", "SELECT ts + INTERVAL 1 DAY FROM `p.d.t`", &json!({}))
            .is_err()
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT TYPEOF(ts) AS typ FROM `p.d.t` LIMIT 1",
            &json!({})
        )
        .unwrap()
        .rows[0]["typ"],
        "TIMESTAMP"
    );
}

#[test]
fn casts_pico_timestamps_and_safe_casts_invalid_values() {
    let e = Engine::open(None).unwrap();
    eprintln!(
        "{:?}",
        googlesql::translate(
            "p",
            None,
            "SELECT CAST('1969-12-31T23:59:59.999999000001Z' AS TIMESTAMP(12)) AS ts"
        )
    );
    e.stream("p", "SELECT CAST('1969-12-31T23:59:59.999999000001Z' AS TIMESTAMP(12)) AS ts, SAFE_CAST('bad' AS TIMESTAMP(12)) AS invalid", &json!({}), |batch| {
        let exact = external_arrow_batch_with_precision(&batch, true)?;
        assert_eq!(exact.column(0).as_any().downcast_ref::<StringArray>().unwrap().value(0), "1969-12-31T23:59:59.999999000001Z");
        assert!(exact.column(1).is_null(0));
        Ok(())
    }).unwrap();
}

#[test]
fn stores_nested_and_repeated_pico_timestamps() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"nested"},"schema":{"fields":[{"name":"record","type":"RECORD","fields":[{"name":"ts","type":"TIMESTAMP","timestampPrecision":"12"}]},{"name":"items","type":"TIMESTAMP","timestampPrecision":"12","mode":"REPEATED"}]}})).unwrap();
    e.insert("p", "d", "nested", &[json!({"record":{"ts":"1969-12-31T23:59:59.999999000001Z"},"items":["2025-01-01T00:00:00.123456789012Z"]})]).unwrap();
    e.stream_native("p", "SELECT * FROM bq_70_64.nested", &json!({}), |batch| {
        let exact = external_arrow_batch_with_precision(&batch, true)?;
        let record = exact
            .column(0)
            .as_any()
            .downcast_ref::<StructArray>()
            .unwrap();
        assert_eq!(
            record
                .column(0)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
                .value(0),
            "1969-12-31T23:59:59.999999000001Z"
        );
        let items = exact
            .column(1)
            .as_any()
            .downcast_ref::<arrow_array::ListArray>()
            .unwrap();
        assert_eq!(
            items
                .values()
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
                .value(0),
            "2025-01-01T00:00:00.123456789012Z"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn pico_parsing_handles_offsets_numeric_epochs_and_precision_limits() {
    use bq_engine::{format_pico_timestamp, parse_pico_timestamp};
    let value = parse_pico_timestamp("1970-01-01T01:00:00.000000000001+01:00").unwrap();
    assert_eq!(value, 1);
    assert_eq!(
        format_pico_timestamp(value).unwrap(),
        "1970-01-01T00:00:00.000000000001Z"
    );
    assert_eq!(parse_pico_timestamp("-0.000000000001"), Some(-1));
    assert_eq!(parse_pico_timestamp("1e-12"), Some(1));
    assert!(parse_pico_timestamp("1970-01-01T00:00:00.0000000000001Z").is_none());
    assert!(parse_pico_timestamp("0.0000000000001").is_none());
}

#[test]
fn ddl_timestamp_precision_preserves_values() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.pico` (ts TIMESTAMP(12))",
        &json!({}),
    )
    .unwrap();
    let table = e.get_table("p", "d", "pico").unwrap();
    assert_eq!(table["schema"]["fields"][0]["type"], "TIMESTAMP");
    assert_eq!(table["schema"]["fields"][0]["timestampPrecision"], "12");
    e.query("p", "INSERT INTO `p.d.pico` VALUES (CAST('2025-01-01T00:00:00.123456789012Z' AS TIMESTAMP(12)))", &json!({})).unwrap();
    e.stream("p", "SELECT ts FROM `p.d.pico`", &json!({}), |batch| {
        let result = external_arrow_batch_with_precision(&batch, true)?;
        assert_eq!(
            result
                .column(0)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
                .value(0),
            "2025-01-01T00:00:00.123456789012Z"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn wrong_typed_storage_marker_fields_remain_structs() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT STRUCT(42 AS __bq_bignumeric) AS n, STRUCT(42 AS __bq_timestamp_picos) AS t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "RECORD");
    assert_eq!(result.schema["fields"][1]["type"], "RECORD");
    e.stream("p", sql, &json!({}), |batch| {
        let converted = external_arrow_batch(&batch)?;
        assert!(matches!(
            converted.column(0).data_type(),
            arrow_schema::DataType::Struct(_)
        ));
        assert!(matches!(
            converted.column(1).data_type(),
            arrow_schema::DataType::Struct(_)
        ));
        Ok(())
    })
    .unwrap();
}
