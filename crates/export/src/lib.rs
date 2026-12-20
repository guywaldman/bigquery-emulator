#[cfg(feature = "avro")]
pub mod avro;
#[cfg(any(feature = "csv", feature = "avro"))]
use bq_engine::is_bignumeric_type as bignumeric_type;
use bq_engine::{Engine, Error, Result};
use serde_json::Value;
#[cfg(any(feature = "csv", feature = "json"))]
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
struct Options<'a> {
    uri: &'a str,
    format: &'a str,
    compression: &'a str,
    header: bool,
    delimiter: &'a str,
    overwrite: bool,
    native: bool,
}

#[cfg(any(feature = "csv", feature = "json"))]
enum Output<'a> {
    Plain(&'a mut std::fs::File),
    #[cfg(feature = "gzip")]
    Gzip(Box<flate2::write::GzEncoder<&'a mut std::fs::File>>),
}
#[cfg(any(feature = "csv", feature = "json"))]
impl Write for Output<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(w) => w.write(b),
            #[cfg(feature = "gzip")]
            Self::Gzip(w) => w.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(w) => w.flush(),
            #[cfg(feature = "gzip")]
            Self::Gzip(w) => w.flush(),
        }
    }
}
#[cfg(any(feature = "csv", feature = "json"))]
impl Output<'_> {
    fn finish(self) -> std::io::Result<()> {
        match self {
            Self::Plain(w) => w.flush(),
            #[cfg(feature = "gzip")]
            Self::Gzip(w) => {
                (*w).finish()?;
                Ok(())
            }
        }
    }
}

#[derive(Clone)]
pub struct Destinations {
    root: PathBuf,
    endpoint: Option<String>,
}
impl Destinations {
    pub fn new(root: PathBuf, endpoint: Option<String>) -> Self {
        Self { root, endpoint }
    }
    pub fn extract(&self, engine: &Engine, project: &str, config: &Value) -> Result<u64> {
        let table = &config["sourceTable"];
        let p = table["projectId"].as_str().unwrap_or(project);
        let d = table["datasetId"]
            .as_str()
            .ok_or_else(|| Error::Invalid("missing source dataset".into()))?;
        let t = table["tableId"]
            .as_str()
            .ok_or_else(|| Error::Invalid("missing source table".into()))?;
        let uris = config["destinationUris"]
            .as_array()
            .ok_or_else(|| Error::Invalid("missing destination URI".into()))?;
        if uris.len() != 1 {
            return Err(Error::Invalid(
                "exactly one destination URI is supported".into(),
            ));
        }
        let uri = uris[0]
            .as_str()
            .ok_or_else(|| Error::Invalid("invalid destination URI".into()))?;
        self.write(
            engine,
            project,
            &bq_engine::table_sql(p, d, t)?,
            Options {
                uri,
                format: config["destinationFormat"].as_str().unwrap_or("CSV"),
                compression: config["compression"].as_str().unwrap_or("NONE"),
                header: config["printHeader"].as_bool().unwrap_or(true),
                delimiter: config["fieldDelimiter"].as_str().unwrap_or(","),
                overwrite: true,
                native: true,
            },
            config,
        )
    }
    /// Executes an EXPORT DATA statement against the configured destination.
    pub fn export_query(
        &self,
        engine: &Engine,
        project: &str,
        sql: &str,
        config: &Value,
    ) -> Result<u64> {
        let upper = sql.to_ascii_uppercase();
        let start = upper
            .find("OPTIONS")
            .ok_or_else(|| Error::Invalid("missing EXPORT DATA OPTIONS".into()))?
            + 7;
        let rest = sql[start..].trim_start();
        let rest = rest
            .strip_prefix('(')
            .ok_or_else(|| Error::Invalid("invalid EXPORT DATA options".into()))?;
        let mut quote = None;
        let mut end = None;
        let mut start = 0;
        let mut options = std::collections::HashMap::new();
        for (index, c) in rest.char_indices() {
            if let Some(delimiter) = quote {
                if c == delimiter {
                    quote = None;
                }
                continue;
            }
            if matches!(c, '\'' | '"') {
                quote = Some(c);
            } else if c == ',' || c == ')' {
                let (key, value) = rest[start..index]
                    .split_once('=')
                    .ok_or_else(|| Error::Invalid("invalid EXPORT DATA option".into()))?;
                let value = value.trim();
                let value = match value.chars().next() {
                    Some(q @ ('\'' | '"')) => value[1..]
                        .strip_suffix(q)
                        .ok_or_else(|| Error::Invalid("invalid quoted option".into()))?,
                    _ => value,
                };
                options.insert(key.trim().to_ascii_lowercase(), value.to_owned());
                start = index + 1;
                if c == ')' {
                    end = Some(index);
                    break;
                }
            }
        }
        let end = end.ok_or_else(|| Error::Invalid("invalid EXPORT DATA options".into()))?;
        let query = rest[end + 1..].trim_start();
        if !query.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("AS"))
            || !query[2..].starts_with(char::is_whitespace)
        {
            return Err(Error::Invalid("missing EXPORT DATA query".into()));
        }
        let uri = options
            .get("uri")
            .ok_or_else(|| Error::Invalid("missing destination URI".into()))?;
        if uri.matches('*').count() != 1 {
            return Err(Error::Invalid(
                "EXPORT DATA URI requires one wildcard".into(),
            ));
        }
        self.write(
            engine,
            project,
            query[2..].trim(),
            Options {
                uri,
                format: options.get("format").map(String::as_str).unwrap_or("CSV"),
                compression: options
                    .get("compression")
                    .map(String::as_str)
                    .unwrap_or("NONE"),
                header: options
                    .get("header")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true")),
                delimiter: options
                    .get("field_delimiter")
                    .map(String::as_str)
                    .unwrap_or(","),
                overwrite: options
                    .get("overwrite")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true")),
                native: false,
            },
            config,
        )
    }
    fn write(
        &self,
        engine: &Engine,
        project: &str,
        sql: &str,
        options: Options<'_>,
        config: &Value,
    ) -> Result<u64> {
        let Options { uri, overwrite, .. } = options;
        let name = uri
            .strip_prefix("gs://")
            .ok_or_else(|| Error::Invalid("destination must be a gs:// URI".into()))?
            .replace('*', "000000000000");
        let mut parts = name.split('/');
        let bucket = parts.next().unwrap_or("");
        if bucket.is_empty()
            || bucket == "."
            || bucket == ".."
            || name.contains('\\')
            || bucket.contains(':')
            || parts.clone().any(|p| p.is_empty() || p == "." || p == "..")
            || !name.contains('/')
        {
            return Err(Error::Invalid("invalid destination URI".into()));
        }
        let mut dest = PathBuf::new();
        let mut temp = if self.endpoint.is_some() {
            tempfile::NamedTempFile::new().map_err(io_error)?
        } else {
            std::fs::create_dir_all(&self.root).map_err(io_error)?;
            let root = self.root.canonicalize().map_err(io_error)?;
            dest = root.join(&name);
            let parent = dest.parent().unwrap_or(Path::new(""));
            let mut current = root.clone();
            for part in Path::new(&name).parent().unwrap().components() {
                current.push(part);
                match std::fs::symlink_metadata(&current) {
                    Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                        return Err(Error::Invalid("invalid destination directory".into()));
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        std::fs::create_dir(&current).map_err(io_error)?
                    }
                    Err(e) => return Err(io_error(e)),
                }
            }
            if !parent.canonicalize().map_err(io_error)?.starts_with(&root) {
                return Err(Error::Invalid("destination escapes root".into()));
            }
            tempfile::NamedTempFile::new_in(parent).map_err(io_error)?
        };
        write_data(engine, project, sql, options, config, &mut temp)?;
        if let Some(endpoint) = &self.endpoint {
            #[cfg(feature = "gcs")]
            {
                let (bucket, object) = name.split_once('/').unwrap();
                let url = format!(
                    "{}/upload/storage/v1/b/{}/o",
                    endpoint.trim_end_matches('/'),
                    bucket
                );
                let file = temp.reopen().map_err(io_error)?;
                let mut request = reqwest::blocking::Client::new()
                    .post(url)
                    .query(&[("uploadType", "media"), ("name", object)]);
                if !overwrite {
                    request = request.query(&[("ifGenerationMatch", "0")]);
                }
                let response = request
                    .body(file)
                    .send()
                    .map_err(|e| Error::Internal(e.to_string()))?;
                if !response.status().is_success() {
                    return Err(Error::Internal(format!(
                        "GCS upload failed: {}",
                        response.status()
                    )));
                }
            }
            #[cfg(not(feature = "gcs"))]
            {
                let _ = endpoint;
                return Err(Error::Invalid("GCS support is disabled".into()));
            }
        } else {
            if overwrite {
                temp.persist(dest).map_err(|e| io_error(e.error))?;
            } else {
                temp.persist_noclobber(dest)
                    .map_err(|e| io_error(e.error))?;
            }
        }
        Ok(1)
    }
}
#[cfg(any(
    feature = "csv",
    feature = "json",
    feature = "avro",
    feature = "parquet"
))]
fn write_data(
    engine: &Engine,
    project: &str,
    sql: &str,
    options: Options<'_>,
    config: &Value,
    temp: &mut tempfile::NamedTempFile,
) -> Result<()> {
    let Options {
        format,
        compression,
        header,
        delimiter,
        native,
        ..
    } = options;
    #[cfg(not(feature = "csv"))]
    let _ = (header, delimiter);
    if format.eq_ignore_ascii_case("AVRO") {
        #[cfg(feature = "avro")]
        write_avro(engine, project, sql, compression, config, temp, native)?;
        #[cfg(not(feature = "avro"))]
        return Err(Error::Invalid("Avro support is disabled".into()));
    } else if format.eq_ignore_ascii_case("PARQUET") {
        #[cfg(feature = "parquet")]
        write_parquet(engine, project, sql, compression, config, temp, native)?;
        #[cfg(not(feature = "parquet"))]
        return Err(Error::Invalid("parquet support is disabled".into()));
    } else {
        #[cfg(any(feature = "csv", feature = "json"))]
        {
            let mut out = match compression.to_ascii_uppercase().as_str() {
                "NONE" => Output::Plain(temp.as_file_mut()),
                #[cfg(feature = "gzip")]
                "GZIP" => Output::Gzip(Box::new(flate2::write::GzEncoder::new(
                    temp.as_file_mut(),
                    flate2::Compression::default(),
                ))),
                _ => return Err(Error::Invalid("unsupported compression".into())),
            };
            match format.to_ascii_uppercase().as_str() {
                #[cfg(feature = "csv")]
                "CSV" => {
                    if delimiter.len() != 1 || !delimiter.is_ascii() {
                        return Err(Error::Invalid("invalid CSV delimiter".into()));
                    }
                    let mut writer = arrow_csv::WriterBuilder::new()
                        .with_delimiter(delimiter.as_bytes()[0])
                        .with_header(header)
                        .build(&mut out);
                    stream(engine, project, sql, config, native, |batch| {
                        let batch = csv_bignumerics(&batch)?;
                        writer
                            .write(&batch)
                            .map_err(|e| Error::Internal(e.to_string()))
                    })?;
                }
                #[cfg(feature = "json")]
                "NEWLINE_DELIMITED_JSON" | "JSON" => {
                    let mut buffered = std::io::BufWriter::new(&mut out);
                    stream(engine, project, sql, config, native, |batch| {
                        bq_engine::write_json_export_batch(&mut buffered, &batch)
                    })?;
                    buffered.flush().map_err(io_error)?;
                }
                _ => return Err(Error::Invalid("unsupported export format".into())),
            }
            out.finish().map_err(io_error)?;
        }
        #[cfg(not(any(feature = "csv", feature = "json")))]
        return Err(Error::Invalid("unsupported export format".into()));
    }
    Ok(())
}
#[cfg(any(
    feature = "csv",
    feature = "json",
    feature = "avro",
    feature = "parquet"
))]
fn stream(
    engine: &Engine,
    project: &str,
    sql: &str,
    config: &Value,
    native: bool,
    consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
) -> Result<()> {
    if native {
        engine.stream_native(project, sql, config, consume)
    } else {
        engine.stream(project, sql, config, consume)
    }
}

#[cfg(feature = "avro")]
fn write_avro(
    engine: &Engine,
    project: &str,
    sql: &str,
    compression: &str,
    config: &Value,
    temp: &mut tempfile::NamedTempFile,
    native: bool,
) -> Result<()> {
    let schema_cell = std::sync::OnceLock::new();
    let mut writer = None;
    let codec = match compression.to_ascii_uppercase().as_str() {
        "NONE" | "UNCOMPRESSED" => apache_avro::Codec::Null,
        "DEFLATE" => apache_avro::Codec::Deflate(Default::default()),
        "SNAPPY" => apache_avro::Codec::Snappy,
        _ => return Err(Error::Invalid("unsupported Avro compression".into())),
    };
    stream(engine, project, sql, config, native, |batch| {
        let fields = batch.schema();
        if writer.is_none() {
            let schema = avro::schema(&fields)?;
            let _ = schema_cell.set(schema);
            writer = Some(apache_avro::Writer::with_codec(
                schema_cell.get().unwrap(),
                temp.as_file_mut().try_clone().map_err(io_error)?,
                codec,
            ));
        }
        avro::for_each_row(&batch, |row| {
            writer
                .as_mut()
                .unwrap()
                .append(row)
                .map_err(|e| Error::Internal(e.to_string()))?;
            Ok(())
        })?;
        Ok(())
    })?;
    if let Some(writer) = writer {
        writer
            .into_inner()
            .map_err(|e| Error::Internal(e.to_string()))?;
    }
    Ok(())
}
#[cfg(feature = "parquet")]
fn write_parquet(
    engine: &Engine,
    project: &str,
    sql: &str,
    compression: &str,
    config: &Value,
    temp: &mut tempfile::NamedTempFile,
    native: bool,
) -> Result<()> {
    use parquet::{arrow::ArrowWriter, basic::Compression, file::properties::WriterProperties};
    let codec = match compression.to_ascii_uppercase().as_str() {
        "NONE" | "UNCOMPRESSED" => Compression::UNCOMPRESSED,
        "SNAPPY" => Compression::SNAPPY,
        "GZIP" => Compression::GZIP(Default::default()),
        "ZSTD" => Compression::ZSTD(Default::default()),
        _ => return Err(Error::Invalid("unsupported parquet compression".into())),
    };
    let props = WriterProperties::builder().set_compression(codec).build();
    let mut writer = None;
    stream(engine, project, sql, config, native, |batch| {
        let batch = bq_engine::external_arrow_batch(&batch)?;
        if writer.is_none() {
            writer = Some(
                ArrowWriter::try_new(
                    temp.as_file_mut().try_clone().map_err(io_error)?,
                    batch.schema(),
                    Some(props.clone()),
                )
                .map_err(|e| Error::Internal(e.to_string()))?,
            );
        }
        writer
            .as_mut()
            .unwrap()
            .write(&batch)
            .map_err(|e| Error::Internal(e.to_string()))
    })?;
    if let Some(writer) = writer {
        writer.close().map_err(|e| Error::Internal(e.to_string()))?;
    }
    Ok(())
}
#[cfg(not(any(
    feature = "csv",
    feature = "json",
    feature = "avro",
    feature = "parquet"
)))]
fn write_data(
    _: &Engine,
    _: &str,
    _: &str,
    options: Options<'_>,
    _: &Value,
    _: &mut tempfile::NamedTempFile,
) -> Result<()> {
    let _ = (
        options.format,
        options.compression,
        options.header,
        options.delimiter,
        options.native,
    );
    Err(Error::Invalid("export formats are disabled".into()))
}
fn io_error(e: std::io::Error) -> Error {
    Error::Internal(e.to_string())
}

#[cfg(all(test, feature = "csv"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(feature = "avro")]
    #[test]
    fn nested_values_encode_as_avro() {
        use arrow_schema::{DataType, Field};
        use std::sync::Arc;
        let nested = DataType::Struct(
            vec![
                Arc::new(Field::new("n", DataType::Int64, true)),
                Arc::new(Field::new(
                    "items",
                    DataType::List(Arc::new(Field::new("item", DataType::Int64, true))),
                    true,
                )),
            ]
            .into(),
        );
        let value = json!({"n":9007199254740993_i64,"items":[1,2]});
        let mut counter = 0;
        let schema_json = json!({"type":"record","name":"row","fields":[{"name":"nested","type":["null",avro::avro_type(&nested,&mut counter).unwrap()]}]});
        let schema = apache_avro::Schema::parse_str(&schema_json.to_string()).unwrap();
        let record = apache_avro::types::Value::Record(vec![(
            "nested".into(),
            avro::avro_value(&value, &nested).unwrap(),
        )]);
        let mut writer = apache_avro::Writer::new(&schema, Vec::new());
        writer.append(record.clone()).unwrap();
        let bytes = writer.into_inner().unwrap();
        assert_eq!(
            apache_avro::Reader::new(bytes.as_slice())
                .unwrap()
                .next()
                .unwrap()
                .unwrap(),
            record
        );
    }
    #[cfg(all(feature = "json", feature = "avro"))]
    #[test]
    fn nested_table_exports() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"nested","type":"RECORD","fields":[{"name":"value","type":"INTEGER"},{"name":"items","type":"INTEGER","mode":"REPEATED"}]}]}})).unwrap();
        engine
            .insert(
                "p",
                "d",
                "t",
                &[json!({"nested":{"value":9007199254740993_i64,"items":[1,2]}})],
            )
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let dest = Destinations::new(root.path().to_owned(), None);
        let mut config = json!({"sourceTable":{"datasetId":"d","tableId":"t"},"destinationUris":["gs://b/out"],"destinationFormat":"NEWLINE_DELIMITED_JSON"});
        dest.extract(&engine, "p", &config).unwrap();
        let line = std::fs::read_to_string(root.path().join("b/out")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap(),
            json!({"nested":{"value":"9007199254740993","items":["1","2"]}})
        );
        config["destinationFormat"] = json!("AVRO");
        dest.extract(&engine, "p", &config).unwrap();
        let file = std::fs::File::open(root.path().join("b/out")).unwrap();
        let row = apache_avro::Reader::new(file)
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let row: Value = apache_avro::from_value(&row).unwrap();
        assert_eq!(
            row,
            json!({"nested":{"value":9007199254740993_i64,"items":[1,2]}})
        );
    }
    #[test]
    fn extracts_csv_and_rejects_invalid_paths() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        engine.insert("p", "d", "t", &[json!({"n":42})]).unwrap();
        let root = tempfile::tempdir().unwrap();
        let destination = Destinations::new(root.path().to_owned(), None);
        let mut config = json!({"sourceTable":{"datasetId":"d","tableId":"t"},"destinationUris":["gs://bucket/out-*.csv"]});
        assert_eq!(destination.extract(&engine, "p", &config).unwrap(), 1);
        assert_eq!(
            std::fs::read_to_string(root.path().join("bucket/out-000000000000.csv")).unwrap(),
            "n\n42\n"
        );
        #[cfg(feature = "avro")]
        for codec in ["NONE", "DEFLATE", "SNAPPY"] {
            config["destinationFormat"] = json!("AVRO");
            config["compression"] = json!(codec);
            destination.extract(&engine, "p", &config).unwrap();
            let file =
                std::fs::File::open(root.path().join("bucket/out-000000000000.csv")).unwrap();
            use apache_avro::types::Value as Avro;
            let rows = apache_avro::Reader::new(file)
                .unwrap()
                .collect::<std::result::Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(
                rows,
                vec![Avro::Record(vec![(
                    "n".into(),
                    Avro::Union(1, Box::new(Avro::Long(42)))
                )])]
            );
        }
        #[cfg(feature = "parquet")]
        for codec in ["NONE", "GZIP", "SNAPPY", "ZSTD"] {
            config["destinationFormat"] = json!("PARQUET");
            config["compression"] = json!(codec);
            destination.extract(&engine, "p", &config).unwrap();
            let file =
                std::fs::File::open(root.path().join("bucket/out-000000000000.csv")).unwrap();
            let mut reader =
                parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
                    .unwrap()
                    .build()
                    .unwrap();
            let batch = reader.next().unwrap().unwrap();
            let values = batch
                .column(0)
                .as_any()
                .downcast_ref::<arrow_array::Int64Array>()
                .unwrap();
            assert_eq!(values.value(0), 42);
        }
        #[cfg(feature = "gzip")]
        {
            use std::io::Read;
            config["destinationFormat"] = json!("CSV");
            config["compression"] = json!("GZIP");
            destination.extract(&engine, "p", &config).unwrap();
            let mut decoded = String::new();
            flate2::read::GzDecoder::new(
                std::fs::File::open(root.path().join("bucket/out-000000000000.csv")).unwrap(),
            )
            .read_to_string(&mut decoded)
            .unwrap();
            assert_eq!(decoded, "n\n42\n");
        }
        #[cfg(feature = "json")]
        {
            config["destinationFormat"] = json!("NEWLINE_DELIMITED_JSON");
            config["compression"] = json!("NONE");
            destination.extract(&engine, "p", &config).unwrap();
            assert_eq!(
                std::fs::read_to_string(root.path().join("bucket/out-000000000000.csv")).unwrap(),
                "{\"n\":\"42\"}\n"
            );
            #[cfg(feature = "gzip")]
            {
                use std::io::Read;
                config["compression"] = json!("GZIP");
                destination.extract(&engine, "p", &config).unwrap();
                let mut decoded = String::new();
                flate2::read::GzDecoder::new(
                    std::fs::File::open(root.path().join("bucket/out-000000000000.csv")).unwrap(),
                )
                .read_to_string(&mut decoded)
                .unwrap();
                assert_eq!(decoded, "{\"n\":\"42\"}\n");
            }
        }
        let sql =
            "EXPORT DATA OPTIONS(uri='gs://bucket/query-*.csv', format='CSV') AS\nSELECT 42 AS n";
        destination
            .export_query(&engine, "p", sql, &json!({}))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(root.path().join("bucket/query-000000000000.csv")).unwrap(),
            "42\n"
        );
        assert!(
            destination
                .export_query(&engine, "p", sql, &json!({}))
                .is_err()
        );
        config["compression"] = json!("BAD");
        assert!(destination.extract(&engine, "p", &config).is_err());
        #[cfg(feature = "avro")]
        {
            engine.create_table("p", "d", json!({"tableReference":{"tableId":"empty"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
            config["sourceTable"]["tableId"] = json!("empty");
            config["destinationFormat"] = json!("AVRO");
            config["compression"] = json!("NONE");
            destination.extract(&engine, "p", &config).unwrap();
            let file =
                std::fs::File::open(root.path().join("bucket/out-000000000000.csv")).unwrap();
            assert_eq!(apache_avro::Reader::new(file).unwrap().count(), 0);
            config["sourceTable"]["tableId"] = json!("t");
        }
        config["destinationUris"] = json!(["gs://bucket/../escape"]);
        assert!(destination.extract(&engine, "p", &config).is_err());
    }
}

mod source;

#[cfg(all(test, feature = "json"))]
mod json_tests {
    use arrow_array::{
        Array, ArrayRef, BinaryArray, Decimal128Array, Float64Array, Int64Array, RecordBatch,
        StringArray, StructArray,
        builder::{Int64Builder, ListBuilder, StringBuilder, StructBuilder},
    };
    use arrow_schema::{DataType, Field};
    use serde_json::{Value, json};
    use std::{
        io::{self, Write},
        sync::Arc,
    };

    #[test]
    fn streaming_json_values_and_errors() {
        let fields = vec![Arc::new(Field::new(
            "__bq_bignumeric",
            DataType::Utf8,
            true,
        ))];
        let big = StructArray::new(
            fields.into(),
            vec![Arc::new(StringArray::from(vec![Some("123.456"), None]))],
            None,
        );
        let fields = match big.data_type() {
            DataType::Struct(fields) => fields.clone(),
            _ => unreachable!(),
        };
        let item_type = big.data_type().clone();
        let mut big_list = ListBuilder::new(StructBuilder::from_fields(fields, 2))
            .with_field(Field::new("", item_type, true));
        big_list
            .values()
            .field_builder::<StringBuilder>(0)
            .unwrap()
            .append_value("42.1");
        big_list.values().append(true);
        big_list.append(true);
        big_list.append(false);
        let nested = StructArray::from(vec![
            (
                Arc::new(Field::new("bytes", DataType::Binary, true)),
                Arc::new(BinaryArray::from(vec![Some(&b"\0\xff"[..]), None])) as ArrayRef,
            ),
            (
                Arc::new(Field::new("big", big.data_type().clone(), true)),
                Arc::new(big.clone()) as ArrayRef,
            ),
        ]);
        let mut list = ListBuilder::new(Int64Builder::new());
        list.values().append_value(9007199254740993);
        list.values().append_null();
        list.append(true);
        list.append(false);
        let batch = RecordBatch::try_from_iter(vec![
            (
                "id",
                Arc::new(Int64Array::from(vec![Some(9007199254740993), None])) as ArrayRef,
            ),
            (
                "bytes",
                Arc::new(BinaryArray::from(vec![Some(&b"\0\xff"[..]), None])),
            ),
            (
                "decimal",
                Arc::new(
                    Decimal128Array::from(vec![Some(12345), None])
                        .with_precision_and_scale(10, 2)
                        .unwrap(),
                ),
            ),
            (
                "float",
                Arc::new(Float64Array::from(vec![
                    Some(f64::NAN),
                    Some(f64::INFINITY),
                ])),
            ),
            ("big", Arc::new(big)),
            ("nested", Arc::new(nested)),
            ("list", Arc::new(list.finish())),
            ("big_list", Arc::new(big_list.finish())),
        ])
        .unwrap();
        let mut bytes = Vec::new();
        bq_engine::write_json_export_batch(&mut bytes, &batch.slice(0, 1)).unwrap();
        bq_engine::write_json_export_batch(&mut bytes, &batch.slice(1, 1)).unwrap();
        let rows: Vec<Value> = bytes
            .split(|&b| b == b'\n')
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::from_slice(s).unwrap())
            .collect();
        assert_eq!(
            rows,
            vec![
                json!({"id":"9007199254740993", "bytes":"AP8=", "decimal":"123.45", "float":"NaN", "big":"123.456", "nested":{"bytes":"AP8=", "big":"123.456"}, "list":["9007199254740993", null], "big_list":["42.1"]}),
                json!({"id":null, "bytes":null, "decimal":null, "float":"Infinity", "big":null, "nested":{"bytes":null, "big":null}, "list":null, "big_list":null}),
            ]
        );
        struct Fails;
        impl Write for Fails {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("failed"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert!(bq_engine::write_json_export_batch(Fails, &batch).is_err());
        let batch = RecordBatch::try_from_iter(vec![(
            "__bq_bignumeric",
            Arc::new(StringArray::from(vec!["ordinary"])) as ArrayRef,
        )])
        .unwrap();
        let mut bytes = Vec::new();
        bq_engine::write_json_export_batch(&mut bytes, &batch).unwrap();
        assert_eq!(bytes, b"{\"__bq_bignumeric\":\"ordinary\"}\n");

        let value = 271.0_f64 / 3.0;
        let batch = RecordBatch::try_from_iter(vec![(
            "score",
            Arc::new(Float64Array::from(vec![value])) as ArrayRef,
        )])
        .unwrap();
        let mut bytes = Vec::new();
        bq_engine::write_json_export_batch(&mut bytes, &batch).unwrap();
        let json = std::str::from_utf8(&bytes).unwrap();
        let score = json
            .strip_prefix("{\"score\":")
            .unwrap()
            .strip_suffix("}\n")
            .unwrap();
        assert_eq!(score.parse::<f64>().unwrap().to_bits(), value.to_bits());
    }
}

#[cfg(feature = "csv")]
fn csv_bignumerics(batch: &arrow_array::RecordBatch) -> Result<arrow_array::RecordBatch> {
    use arrow_array::StructArray;
    use arrow_schema::{DataType, Schema};
    use std::sync::Arc;
    if !batch.schema().fields().iter().any(
        |field| matches!(field.data_type(), DataType::Struct(fields) if bignumeric_type(fields)),
    ) {
        return Ok(batch.clone());
    }
    let mut fields = Vec::new();
    let mut columns = Vec::new();
    for (field, column) in batch.schema().fields().iter().zip(batch.columns()) {
        if matches!(field.data_type(), DataType::Struct(fields) if bignumeric_type(fields)) {
            let values = column.as_any().downcast_ref::<StructArray>().unwrap();
            let (_, children) = values.flatten();
            fields.push(Arc::new(
                field
                    .as_ref()
                    .clone()
                    .with_data_type(children[0].data_type().clone()),
            ));
            columns.extend(children);
        } else {
            fields.push(field.clone());
            columns.push(column.clone());
        }
    }
    arrow_array::RecordBatch::try_new(Arc::new(Schema::new(fields)), columns)
        .map_err(|e| Error::Internal(e.to_string()))
}
