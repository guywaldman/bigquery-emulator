use bq_engine::{Engine, Error, Result};
use serde_json::{Value, json};
use std::io::Read;

const MAX_INPUT: u64 = 64 * 1024 * 1024;

pub(super) fn load(
    engine: &Engine,
    sources: &bq_export::Destinations,
    project: &str,
    config: &Value,
    upload: Option<Vec<u8>>,
) -> Result<Value> {
    let has_upload = upload.is_some();
    let mut upload = upload;
    let uris = if has_upload {
        vec![None]
    } else {
        let values = config["sourceUris"]
            .as_array()
            .ok_or_else(|| Error::Invalid("sourceUris required".into()))?;
        if values.is_empty() {
            return Err(Error::Invalid("sourceUris required".into()));
        }
        values
            .iter()
            .map(|v| {
                v.as_str()
                    .map(Some)
                    .ok_or_else(|| Error::Invalid("invalid source URI".into()))
            })
            .collect::<Result<Vec<_>>>()?
    };
    let reference = &config["destinationTable"];
    let p = reference["projectId"].as_str().unwrap_or(project);
    let d = reference["datasetId"]
        .as_str()
        .ok_or_else(|| Error::Invalid("destination dataset required".into()))?;
    let t = reference["tableId"]
        .as_str()
        .ok_or_else(|| Error::Invalid("destination table required".into()))?;
    let mut rows = Vec::new();
    #[cfg(feature = "csv")]
    let mut csv_order: Option<Vec<String>> = None;
    let mut total = 0u64;
    let mut decoded_total = 0u64;
    let mut schema = config["schema"].clone();
    if schema.is_null() {
        match engine.get_table(p, d, t) {
            Ok(table) => schema = table["schema"].clone(),
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let format = config["sourceFormat"].as_str().unwrap_or("CSV");
    for uri in uris {
        let mut input: Box<dyn Read + Send> = if let Some(uri) = uri {
            sources.open_source(uri)?
        } else {
            Box::new(std::io::Cursor::new(upload.take().unwrap()))
        };
        let mut data = Vec::new();
        input
            .by_ref()
            .take(MAX_INPUT + 1)
            .read_to_end(&mut data)
            .map_err(|e| Error::Invalid(e.to_string()))?;
        total = total
            .checked_add(data.len() as u64)
            .ok_or_else(|| Error::Invalid("input too large".into()))?;
        if total > MAX_INPUT {
            return Err(Error::Invalid("load input exceeds 64 MiB".into()));
        }
        if data.starts_with(&[0x1f, 0x8b]) {
            #[cfg(feature = "gzip")]
            {
                let mut decoded = Vec::new();
                flate2::read::GzDecoder::new(data.as_slice())
                    .take(MAX_INPUT + 1)
                    .read_to_end(&mut decoded)
                    .map_err(|e| Error::Invalid(e.to_string()))?;
                if decoded.len() as u64 > MAX_INPUT {
                    return Err(Error::Invalid("decompressed input exceeds 64 MiB".into()));
                }
                data = decoded;
            }
            #[cfg(not(feature = "gzip"))]
            return Err(Error::Invalid("gzip support is disabled".into()));
        }
        decoded_total = decoded_total
            .checked_add(data.len() as u64)
            .ok_or_else(|| Error::Invalid("input too large".into()))?;
        if decoded_total > MAX_INPUT {
            return Err(Error::Invalid("decoded load input exceeds 64 MiB".into()));
        }
        if format.eq_ignore_ascii_case("NEWLINE_DELIMITED_JSON") {
            for line in data
                .split(|b| *b == b'\n')
                .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
            {
                let value: Value =
                    serde_json::from_slice(line).map_err(|e| Error::Invalid(e.to_string()))?;
                if !value.is_object() {
                    return Err(Error::Invalid("JSON rows must be objects".into()));
                }
                if rows.len() >= 100_000 {
                    return Err(Error::Invalid("load exceeds 100000 rows".into()));
                }
                rows.push(value);
            }
        } else if format.eq_ignore_ascii_case("CSV") {
            #[cfg(feature = "csv")]
            {
                let delimiter = config["fieldDelimiter"].as_str().unwrap_or(",");
                if delimiter.len() != 1 || !delimiter.is_ascii() {
                    return Err(Error::Invalid("invalid CSV delimiter".into()));
                }
                let quote = config["quote"].as_str().unwrap_or("\"");
                if !quote.is_ascii() || quote.len() > 1 {
                    return Err(Error::Invalid("invalid CSV quote character".into()));
                }
                if !config["allowQuotedNewlines"].as_bool().unwrap_or(false) && !quote.is_empty() {
                    reject_quoted_newlines(&data, delimiter.as_bytes()[0], quote.as_bytes()[0])?;
                }
                let jagged = config["allowJaggedRows"].as_bool().unwrap_or(false);
                let ignore_extra = config["ignoreUnknownValues"].as_bool().unwrap_or(false);
                let mut builder = csv::ReaderBuilder::new();
                builder
                    .has_headers(false)
                    .delimiter(delimiter.as_bytes()[0])
                    .flexible(jagged || ignore_extra);
                if quote.is_empty() {
                    builder.quoting(false);
                } else {
                    builder.quote(quote.as_bytes()[0]);
                }
                let mut reader = builder.from_reader(data.as_slice());
                let skip = match &config["skipLeadingRows"] {
                    Value::Null => Some(0),
                    Value::Number(n) => n.as_u64(),
                    Value::String(s) => s.parse().ok(),
                    _ => None,
                }
                .ok_or_else(|| Error::Invalid("invalid skipLeadingRows".into()))?
                    as usize;
                if !config["nullMarker"].is_null() && !config["nullMarkers"].is_null() {
                    return Err(Error::Invalid(
                        "nullMarker and nullMarkers are mutually exclusive".into(),
                    ));
                }
                let markers: Vec<&str> = if let Some(markers) = config["nullMarkers"].as_array() {
                    markers
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .ok_or_else(|| Error::Invalid("invalid null marker".into()))
                        })
                        .collect::<Result<_>>()?
                } else {
                    vec![config["nullMarker"].as_str().unwrap_or("")]
                };
                let fields = schema["fields"].as_array().cloned();
                let mut header = Vec::new();
                for (index, record) in reader.records().enumerate() {
                    let record = record.map_err(|e| Error::Invalid(e.to_string()))?;
                    if index < skip {
                        if index + 1 == skip {
                            header = record.iter().map(str::to_owned).collect();
                        }
                        continue;
                    }
                    let names = fields
                        .as_ref()
                        .map(|f| {
                            f.iter()
                                .map(|f| f["name"].as_str().unwrap_or("").to_owned())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_else(|| {
                            if header.len() == record.len() {
                                header.clone()
                            } else {
                                (0..record.len())
                                    .map(|i| format!("field_{}", i + 1))
                                    .collect()
                            }
                        });
                    if csv_order.is_none() {
                        csv_order = Some(names.clone());
                    }
                    if (record.len() < names.len() && !jagged)
                        || (record.len() > names.len() && !ignore_extra)
                    {
                        return Err(Error::Invalid(
                            "CSV column count does not match schema".into(),
                        ));
                    }
                    if rows.len() >= 100_000 {
                        return Err(Error::Invalid("load exceeds 100000 rows".into()));
                    }
                    rows.push(Value::Object(
                        names
                            .into_iter()
                            .zip(
                                record
                                    .iter()
                                    .map(|s| {
                                        if markers.contains(&s) {
                                            Value::Null
                                        } else {
                                            json!(s)
                                        }
                                    })
                                    .chain(std::iter::repeat(Value::Null)),
                            )
                            .collect(),
                    ));
                }
            }
            #[cfg(not(feature = "csv"))]
            return Err(Error::Invalid("CSV support is disabled".into()));
        } else if format.eq_ignore_ascii_case("AVRO") {
            #[cfg(feature = "avro")]
            {
                let reader = apache_avro::Reader::new(data.as_slice())
                    .map_err(|e| Error::Invalid(e.to_string()))?;
                if schema.is_null() {
                    schema = avro_schema(reader.writer_schema())?;
                }
                for value in reader {
                    let value = value.map_err(|e| Error::Invalid(e.to_string()))?;
                    let row: Value = apache_avro::from_value(&value)
                        .map_err(|e| Error::Invalid(e.to_string()))?;
                    if !row.is_object() {
                        return Err(Error::Invalid("Avro rows must be records".into()));
                    }
                    if rows.len() >= 100_000 {
                        return Err(Error::Invalid("load exceeds 100000 rows".into()));
                    }
                    rows.push(row);
                }
            }
            #[cfg(not(feature = "avro"))]
            return Err(Error::Invalid("Avro support is disabled".into()));
        } else if format.eq_ignore_ascii_case("PARQUET") {
            #[cfg(feature = "parquet")]
            {
                let builder =
                    parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(
                        axum::body::Bytes::from(data),
                    )
                    .map_err(|e| Error::Invalid(e.to_string()))?;
                if schema.is_null() {
                    schema = bq_engine::schema_from_arrow(builder.schema());
                }
                let reader = builder.build().map_err(|e| Error::Invalid(e.to_string()))?;
                for batch in reader {
                    let batch = batch.map_err(|e| Error::Invalid(e.to_string()))?;
                    let mut writer = arrow_json::ArrayWriter::new(Vec::new());
                    writer
                        .write(&batch)
                        .map_err(|e| Error::Invalid(e.to_string()))?;
                    writer.finish().map_err(|e| Error::Invalid(e.to_string()))?;
                    let mut batch_rows: Vec<Value> = serde_json::from_slice(&writer.into_inner())
                        .map_err(|e| Error::Invalid(e.to_string()))?;
                    if rows.len().saturating_add(batch_rows.len()) > 100_000 {
                        return Err(Error::Invalid("load exceeds 100000 rows".into()));
                    }
                    rows.append(&mut batch_rows);
                }
            }
            #[cfg(not(feature = "parquet"))]
            return Err(Error::Invalid("Parquet support is disabled".into()));
        } else {
            return Err(Error::Invalid(format!(
                "unsupported source format {format}"
            )));
        }
    }
    if schema.is_null()
        && (config["autodetect"].as_bool().unwrap_or(false)
            || format.eq_ignore_ascii_case("PARQUET")
            || format.eq_ignore_ascii_case("AVRO"))
    {
        schema = infer_schema(&rows, format.eq_ignore_ascii_case("CSV"))?;
        #[cfg(feature = "csv")]
        if let (Some(order), Some(fields)) = (&csv_order, schema["fields"].as_array_mut()) {
            fields.sort_by_key(|field| {
                order
                    .iter()
                    .position(|name| field["name"] == *name)
                    .unwrap_or(usize::MAX)
            });
        }
    }
    let mut write_config = config.clone();
    if write_config.get("writeDisposition").is_none() {
        write_config["writeDisposition"] = json!("WRITE_APPEND");
    }
    engine.write_job_rows(p, d, t, &schema, &rows, &write_config)?;
    Ok(
        json!({"inputFiles": if has_upload{1}else{config["sourceUris"].as_array().map_or(0,Vec::len)}, "inputFileBytes":total.to_string(), "outputRows":rows.len().to_string()}),
    )
}
fn infer_schema(rows: &[Value], csv: bool) -> Result<Value> {
    let mut names = std::collections::BTreeSet::new();
    for row in rows {
        let object = row
            .as_object()
            .ok_or_else(|| Error::Invalid("row must be an object".into()))?;
        names.extend(object.keys().cloned());
    }
    if names.is_empty() {
        return Err(Error::Invalid("cannot autodetect empty input".into()));
    }
    let fields = names
        .into_iter()
        .map(|name| {
            let sample = rows
                .iter()
                .map(|row| &row[&name])
                .find(|value| !value.is_null())
                .unwrap_or(&Value::Null);
            infer_field(&name, sample, csv)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"fields":fields}))
}
fn infer_field(name: &str, sample: &Value, csv: bool) -> Result<Value> {
    let (sample, repeated) = if let Some(values) = sample.as_array() {
        (
            values.iter().find(|v| !v.is_null()).unwrap_or(&Value::Null),
            true,
        )
    } else {
        (sample, false)
    };
    let mut field = json!({"name":name,"mode":if repeated {"REPEATED"} else {"NULLABLE"}});
    let typ = if let Some(object) = sample.as_object() {
        let fields = object
            .iter()
            .map(|(name, value)| infer_field(name, value, csv))
            .collect::<Result<Vec<_>>>()?;
        field["fields"] = json!(fields);
        "RECORD"
    } else if sample.is_boolean() {
        "BOOLEAN"
    } else if sample.is_i64() || sample.is_u64() {
        "INTEGER"
    } else if sample.is_number() {
        "FLOAT"
    } else if csv && sample.as_str().is_some_and(|s| s.parse::<i64>().is_ok()) {
        "INTEGER"
    } else if csv && sample.as_str().is_some_and(|s| s.parse::<f64>().is_ok()) {
        "FLOAT"
    } else if csv
        && sample
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false"))
    {
        "BOOLEAN"
    } else {
        "STRING"
    };
    field["type"] = json!(typ);
    Ok(field)
}

#[cfg(feature = "avro")]
fn avro_schema(schema: &apache_avro::Schema) -> Result<Value> {
    let schema = serde_json::to_value(schema).map_err(|e| Error::Invalid(e.to_string()))?;
    let fields = schema["fields"]
        .as_array()
        .ok_or_else(|| Error::Invalid("Avro root must be a record".into()))?;
    Ok(json!({"fields":fields.iter().map(avro_field).collect::<Result<Vec<_>>>()?}))
}
#[cfg(feature = "avro")]
fn avro_field(field: &Value) -> Result<Value> {
    let name = field["name"]
        .as_str()
        .ok_or_else(|| Error::Invalid("invalid Avro field name".into()))?;
    let mut schema = &field["type"];
    if let Some(union) = schema.as_array() {
        schema = union
            .iter()
            .find(|v| *v != "null")
            .ok_or_else(|| Error::Invalid("invalid Avro union".into()))?;
    }
    let mut repeated = false;
    if schema["type"] == "array" {
        repeated = true;
        schema = &schema["items"];
        if let Some(union) = schema.as_array() {
            schema = union
                .iter()
                .find(|v| *v != "null")
                .ok_or_else(|| Error::Invalid("invalid Avro union".into()))?;
        }
    }
    let name_type = schema
        .as_str()
        .or_else(|| schema["type"].as_str())
        .unwrap_or("");
    let typ = match name_type {
        "boolean" => "BOOLEAN",
        "int" | "long" => "INTEGER",
        "float" | "double" => "FLOAT",
        "string" | "enum" => "STRING",
        "bytes" | "fixed" => "BYTES",
        "record" => "RECORD",
        _ => return Err(Error::Invalid(format!("unsupported Avro type {name_type}"))),
    };
    let mut result =
        json!({"name":name,"type":typ,"mode":if repeated {"REPEATED"} else {"NULLABLE"}});
    if typ == "RECORD" {
        result["fields"] = json!(
            schema["fields"]
                .as_array()
                .ok_or_else(|| Error::Invalid("invalid Avro record".into()))?
                .iter()
                .map(avro_field)
                .collect::<Result<Vec<_>>>()?
        );
    }
    Ok(result)
}

#[cfg(feature = "csv")]
fn reject_quoted_newlines(data: &[u8], delimiter: u8, quote: u8) -> Result<()> {
    let mut quoted = false;
    let mut at_start = true;
    let mut index = 0;
    while index < data.len() {
        let byte = data[index];
        if quoted {
            if byte == quote {
                if data.get(index + 1) == Some(&quote) {
                    index += 1;
                } else {
                    quoted = false;
                }
            } else if byte == b'\n' || byte == b'\r' {
                return Err(Error::Invalid("quoted newlines are not allowed".into()));
            }
        } else if at_start && byte == quote {
            quoted = true;
            at_start = false;
        } else {
            at_start = byte == delimiter || byte == b'\n' || byte == b'\r';
        }
        index += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_load_options() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let sources = bq_export::Destinations::new(dir.path().to_owned(), None);
        let base = json!({"destinationTable":{"datasetId":"d","tableId":"t"},"schema":{"fields":[{"name":"n","type":"STRING"}]}});
        for (patch, input) in [
            (json!({"sourceFormat":"unsupported"}), b"x".as_slice()),
            (
                json!({"sourceFormat":"NEWLINE_DELIMITED_JSON"}),
                b"[1]".as_slice(),
            ),
            (
                json!({"sourceFormat":"CSV","fieldDelimiter":"||"}),
                b"x".as_slice(),
            ),
            (json!({"sourceFormat":"CSV","quote":"xx"}), b"x".as_slice()),
            (
                json!({"sourceFormat":"CSV","skipLeadingRows":"bad"}),
                b"x".as_slice(),
            ),
            (
                json!({"sourceFormat":"CSV","nullMarker":"x","nullMarkers":["y"]}),
                b"x".as_slice(),
            ),
            (
                json!({"sourceFormat":"CSV","nullMarkers":[1]}),
                b"x".as_slice(),
            ),
            (json!({"sourceFormat":"CSV"}), b"x,y".as_slice()),
        ] {
            let mut config = base.clone();
            config
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            assert!(
                load(&engine, &sources, "p", &config, Some(input.to_vec())).is_err(),
                "{config}"
            );
        }
        for config in [
            json!({}),
            json!({"sourceUris":[]}),
            json!({"sourceUris":[1]}),
            json!({"sourceUris":["gs://x/y"]}),
            json!({"sourceUris":["gs://x/y"],"destinationTable":{"datasetId":"d"}}),
        ] {
            assert!(
                load(&engine, &sources, "p", &config, None).is_err(),
                "{config}"
            );
        }
    }
    #[cfg(feature = "csv")]
    #[test]
    fn autodetects_csv_and_nested_json_schema() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let sources = bq_export::Destinations::new(dir.path().to_owned(), None);
        let config = json!({"destinationTable":{"datasetId":"d","tableId":"csv"},"autodetect":true,"skipLeadingRows":"1","nullMarkers":["NA"]});
        let stats = load(
            &engine,
            &sources,
            "p",
            &config,
            Some(b"z,a,b,c\n12,1.5,true,NA\n".to_vec()),
        )
        .unwrap();
        assert_eq!(stats["outputRows"], "1");
        let table = engine.get_table("p", "d", "csv").unwrap();
        let fields = table["schema"]["fields"].as_array().unwrap();
        assert_eq!(
            fields
                .iter()
                .map(|f| f["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["z", "a", "b", "c"]
        );
        assert_eq!(
            fields
                .iter()
                .map(|f| f["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["INTEGER", "FLOAT", "BOOLEAN", "STRING"]
        );
        let schema = infer_schema(
            &[json!({"nested":{"flag":true},"nums":[1,2],"float":1.5})],
            false,
        )
        .unwrap();
        assert_eq!(schema["fields"][0]["type"], "FLOAT");
        assert_eq!(schema["fields"][1]["type"], "RECORD");
        assert_eq!(schema["fields"][2]["mode"], "REPEATED");
        assert!(infer_schema(&[], false).is_err());
    }
    #[cfg(feature = "avro")]
    #[test]
    fn avro_fields_map_nested_arrays_and_reject_invalid_types() {
        for (typ, expected) in [
            ("boolean", "BOOLEAN"),
            ("float", "FLOAT"),
            ("double", "FLOAT"),
            ("bytes", "BYTES"),
            ("fixed", "BYTES"),
        ] {
            assert_eq!(
                avro_field(&json!({"name":"f","type":typ})).unwrap()["type"],
                expected
            );
        }
        let field = avro_field(&json!({"name":"items","type":["null",{"type":"array","items":["null",{"type":"record","name":"Nested","fields":[{"name":"flag","type":"boolean"}]}]}]})).unwrap();
        assert_eq!(field["mode"], "REPEATED");
        assert_eq!(field["type"], "RECORD");
        assert_eq!(field["fields"][0]["type"], "BOOLEAN");
        for value in [
            json!({"type":"string"}),
            json!({"name":"f","type":["null"]}),
            json!({"name":"f","type":{"type":"array","items":["null"]}}),
            json!({"name":"f","type":"unsupported"}),
            json!({"name":"f","type":{"type":"record"}}),
        ] {
            assert!(avro_field(&value).is_err(), "{value}");
        }
    }
    #[cfg(feature = "csv")]
    #[test]
    fn csv_without_quotes_or_matching_header_autodetects_columns() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let sources = bq_export::Destinations::new(dir.path().to_owned(), None);
        let config = json!({"destinationTable":{"datasetId":"d","tableId":"t"},"autodetect":true,"skipLeadingRows":1,"quote":"","allowJaggedRows":true});
        load(
            &engine,
            &sources,
            "p",
            &config,
            Some(b"header\n1,2\n".to_vec()),
        )
        .unwrap();
        let table = engine.get_table("p", "d", "t").unwrap();
        assert_eq!(table["schema"]["fields"][0]["name"], "field_1");
        assert_eq!(table["schema"]["fields"][1]["name"], "field_2");
    }
}
