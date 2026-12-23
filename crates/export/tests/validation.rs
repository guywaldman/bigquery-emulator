use bq_engine::Engine;
use bq_export::Destinations;
use serde_json::json;

#[cfg(feature = "csv")]
#[test]
fn quoted_options_and_no_clobber() {
    let root = tempfile::tempdir().unwrap();
    let dest = Destinations::new(root.path().to_owned(), None);
    let engine = Engine::open(None).unwrap();
    for quote in ['\'', '"'] {
        let sql = format!(
            "EXPORT DATA OPTIONS(uri={quote}gs://bucket/name,*.csv{quote}, format={quote}CSV{quote}, field_delimiter={quote},{quote}, header=true) AS SELECT 1 AS a, 2 AS b"
        );
        let path = root.path().join("bucket/name,000000000000.csv");
        dest.export_query(&engine, "p", &sql, &json!({})).unwrap();
        let original = std::fs::read(&path).unwrap();
        assert_eq!(String::from_utf8_lossy(&original).trim(), "a,b\n1,2");
        assert!(dest.export_query(&engine, "p", &sql, &json!({})).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn invalid_options_and_paths_preserve_existing_file() {
    let root = tempfile::tempdir().unwrap();
    let dest = Destinations::new(root.path().to_owned(), None);
    let engine = Engine::open(None).unwrap();
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    let path = root.path().join("bucket/out-000000000000.csv");
    std::fs::write(&path, b"original").unwrap();
    for options in [
        "uri='gs://bucket/out-*.csv', overwrite=true, format='BAD'",
        "uri='gs://bucket/out-*.csv', overwrite=true, compression='BAD'",
        "uri='gs://bucket/out-*.csv', overwrite=true, field_delimiter='xx'",
        "uri='gs://bucket/out-*.csv', overwrite=true, field_delimiter='é'",
        "uri='gs://bucket/out-*.csv', overwrite=true, format='AVRO', compression='BAD'",
    ] {
        let sql = format!("EXPORT DATA OPTIONS({options}) AS SELECT 1 AS x");
        assert!(
            dest.export_query(&engine, "p", &sql, &json!({})).is_err(),
            "{options}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
    }
    for uri in [
        "file://bucket/out-*",
        "gs://../out-*",
        "gs://bucket/../out-*",
        "gs://bucket//out-*",
        "gs://bucket/out",
        "gs://bucket/*-*",
    ] {
        let sql = format!("EXPORT DATA OPTIONS(uri='{uri}') AS SELECT 1");
        assert!(
            dest.export_query(&engine, "p", &sql, &json!({})).is_err(),
            "{uri}"
        );
    }
    for sql in [
        "EXPORT DATA AS SELECT 1",
        "EXPORT DATA OPTIONS uri='x' AS SELECT 1",
        "EXPORT DATA OPTIONS(foo) AS SELECT 1",
        "EXPORT DATA OPTIONS(format='CSV') AS SELECT 1",
        "EXPORT DATA OPTIONS(uri='gs://b/*') SELECT 1",
    ] {
        assert!(
            dest.export_query(&engine, "p", sql, &json!({})).is_err(),
            "{sql}"
        );
    }
}

#[test]
fn extract_config_validation_and_avro() {
    let root = tempfile::tempdir().unwrap();
    let dest = Destinations::new(root.path().to_owned(), None);
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"},{"name":"b","type":"BOOLEAN"},{"name":"f","type":"FLOAT"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"n":1,"b":true,"f":1.5})])
        .unwrap();
    for config in [
        json!({}),
        json!({"sourceTable":{"datasetId":"d"}}),
        json!({"sourceTable":{"datasetId":"d","tableId":"t"}}),
        json!({"sourceTable":{"datasetId":"d","tableId":"t"},"destinationUris":[]}),
        json!({"sourceTable":{"datasetId":"d","tableId":"t"},"destinationUris":[1]}),
    ] {
        assert!(dest.extract(&engine, "p", &config).is_err());
    }
    #[cfg(feature = "avro")]
    {
        let config = json!({"sourceTable":{"datasetId":"d","tableId":"t"},"destinationUris":["gs://bucket/out.avro"],"destinationFormat":"AVRO"});
        dest.extract(&engine, "p", &config).unwrap();
        let data = std::fs::read(root.path().join("bucket/out.avro")).unwrap();
        let rows: Vec<_> = apache_avro::Reader::new(&data[..]).unwrap().collect();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].is_ok());
    }
}

#[cfg(feature = "avro")]
#[test]
fn avro_schema_rejects_unsupported_arrow_types() {
    use arrow_schema::{DataType, Field, Schema};
    let supported = Schema::new(vec![
        Field::new("flag", DataType::Boolean, true),
        Field::new("value", DataType::Float64, true),
        Field::new("text", DataType::Utf8, true),
    ]);
    assert!(bq_export::avro::schema(&supported).is_ok());
    let date = Schema::new(vec![Field::new("date", DataType::Date32, true)]);
    assert!(format!("{:?}", bq_export::avro::schema(&date).unwrap()).contains("Date"));
    let unsupported = Schema::new(vec![Field::new(
        "duration",
        DataType::Duration(arrow_schema::TimeUnit::Second),
        true,
    )]);
    assert!(bq_export::avro::schema(&unsupported).is_err());
    let invalid_name = Schema::new(vec![Field::new("bad name", DataType::Utf8, true)]);
    assert!(bq_export::avro::schema(&invalid_name).is_err());
}

#[test]
fn invalid_query_preserves_overwritten_destination() {
    let root = tempfile::tempdir().unwrap();
    let dest = Destinations::new(root.path().to_owned(), None);
    let engine = Engine::open(None).unwrap();
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    let path = root.path().join("bucket/out-000000000000.csv");
    std::fs::write(&path, b"original").unwrap();
    let sql = "EXPORT DATA OPTIONS(uri='gs://bucket/out-*.csv', overwrite=true) AS SELECT CAST('bad' AS INTEGER)";
    assert!(dest.export_query(&engine, "p", sql, &json!({})).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"original");
}

#[test]
fn export_bignumeric_formats() {
    #[cfg(feature = "parquet")]
    use arrow_array::{Array, Decimal256Array};
    #[cfg(feature = "parquet")]
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    let root = tempfile::tempdir().unwrap();
    let dest = Destinations::new(root.path().to_owned(), None);
    let engine = Engine::open(None).unwrap();
    let n = "12345678901234567890123456789012345678.12345678901234567890123456789012345678";
    for format in [
        #[cfg(feature = "csv")]
        "CSV",
        #[cfg(feature = "json")]
        "JSON",
        #[cfg(feature = "avro")]
        "AVRO",
        #[cfg(feature = "parquet")]
        "PARQUET",
    ] {
        let sql = format!(
            "EXPORT DATA OPTIONS(uri='gs://bucket/{format}-*', format='{format}') AS SELECT BIGNUMERIC '{n}' AS n"
        );
        dest.export_query(&engine, "p", &sql, &json!({})).unwrap();
        let path = root.path().join(format!("bucket/{format}-000000000000"));
        match format {
            "CSV" => assert_eq!(std::fs::read_to_string(path).unwrap().trim(), n),
            "JSON" => {
                let r: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                assert_eq!(r["n"], n);
            }
            #[cfg(feature = "avro")]
            "AVRO" => {
                let data = std::fs::read(path).unwrap();
                let mut reader = apache_avro::Reader::new(&data[..]).unwrap();
                assert!(
                    serde_json::to_string(reader.writer_schema())
                        .unwrap()
                        .contains("decimal"),
                    "{}",
                    reader.writer_schema()
                );
                assert!(reader.next().unwrap().is_ok());
            }
            #[cfg(feature = "parquet")]
            "PARQUET" => {
                let reader =
                    ParquetRecordBatchReaderBuilder::try_new(std::fs::File::open(path).unwrap())
                        .unwrap()
                        .build()
                        .unwrap();
                let batch = reader.into_iter().next().unwrap().unwrap();
                let a = batch
                    .column(0)
                    .as_any()
                    .downcast_ref::<Decimal256Array>()
                    .unwrap();
                assert!(!a.is_null(0));
                assert_eq!(a.value_as_string(0), n);
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn export_max_bignumeric_text_and_avro() {
    let root = tempfile::tempdir().unwrap();
    let dest = Destinations::new(root.path().to_owned(), None);
    let engine = Engine::open(None).unwrap();
    let n = "578960446186580977117854925043439539266.34992332820282019728792003956564819967";
    for format in [
        #[cfg(feature = "csv")]
        "CSV",
        #[cfg(feature = "json")]
        "JSON",
        #[cfg(feature = "avro")]
        "AVRO",
    ] {
        let sql = format!(
            "EXPORT DATA OPTIONS(uri='gs://bucket/{format}-*', format='{format}') AS SELECT BIGNUMERIC '{n}' AS n"
        );
        dest.export_query(&engine, "p", &sql, &json!({})).unwrap();
        let data =
            std::fs::read(root.path().join(format!("bucket/{format}-000000000000"))).unwrap();
        match format {
            "CSV" => assert_eq!(std::str::from_utf8(&data).unwrap().trim(), n),
            "JSON" => assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&data).unwrap()["n"],
                n
            ),
            #[cfg(feature = "avro")]
            "AVRO" => {
                let row = apache_avro::Reader::new(&data[..])
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap();
                assert!(format!("{row:?}").contains("Decimal"));
            }
            _ => unreachable!(),
        }
    }
}

#[cfg(feature = "avro")]
#[test]
fn storage_avro_bignumeric_wire_value() {
    use apache_avro::types::Value;
    let engine = Engine::open(None).unwrap();
    let n = "-578960446186580977117854925043439539266.34992332820282019728792003956564819968";
    engine
        .stream(
            "p",
            &format!("SELECT BIGNUMERIC '{n}' AS n"),
            &json!({}),
            |batch| {
                let schema = bq_export::avro::schema(&batch.schema())?;
                let encoded =
                    bq_export::avro::encode(&batch, &serde_json::to_string(&schema).unwrap())?;
                let row =
                    apache_avro::from_avro_datum(&schema, &mut encoded.as_slice(), None).unwrap();
                let Value::Record(fields) = row else {
                    panic!("expected record")
                };
                let Value::Union(_, value) = &fields[0].1 else {
                    panic!("expected union")
                };
                let Value::Decimal(decimal) = value.as_ref() else {
                    panic!("expected decimal")
                };
                let bytes = Vec::<u8>::try_from(decimal).unwrap();
                let scaled = num_bigint::BigInt::from_signed_bytes_be(&bytes).to_string();
                assert_eq!(
                    scaled,
                    format!("-{}", n.trim_start_matches('-').replace('.', ""))
                );
                Ok(())
            },
        )
        .unwrap();
}
