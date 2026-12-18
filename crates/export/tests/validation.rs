use bq_engine::Engine;
use bq_export::Destinations;
use serde_json::json;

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
    let config = json!({"sourceTable":{"datasetId":"d","tableId":"t"},"destinationUris":["gs://bucket/out.avro"],"destinationFormat":"AVRO"});
    dest.extract(&engine, "p", &config).unwrap();
    let data = std::fs::read(root.path().join("bucket/out.avro")).unwrap();
    let rows: Vec<_> = apache_avro::Reader::new(&data[..]).unwrap().collect();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].is_ok());
}

#[test]
fn avro_schema_rejects_unsupported_arrow_types() {
    use arrow_schema::{DataType, Field, Schema};
    let supported = Schema::new(vec![
        Field::new("flag", DataType::Boolean, true),
        Field::new("value", DataType::Float64, true),
        Field::new("text", DataType::Utf8, true),
    ]);
    assert!(bq_export::avro::schema(&supported).is_ok());
    let unsupported = Schema::new(vec![Field::new("date", DataType::Date32, true)]);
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
