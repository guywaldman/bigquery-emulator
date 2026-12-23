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
    let (schema, rows, total, input_files) = read(engine, sources, project, config, upload)?;
    let reference = &config["destinationTable"];
    let p = reference["projectId"].as_str().unwrap_or(project);
    let d = reference["datasetId"]
        .as_str()
        .ok_or_else(|| Error::Invalid("destination dataset required".into()))?;
    let t = reference["tableId"]
        .as_str()
        .ok_or_else(|| Error::Invalid("destination table required".into()))?;
    let mut write_config = config.clone();
    if write_config.get("writeDisposition").is_none() {
        write_config["writeDisposition"] = json!("WRITE_APPEND");
    }
    engine.write_job_rows(p, d, t, &schema, &rows, &write_config)?;
    Ok(
        json!({"inputFiles":input_files,"inputFileBytes":total.to_string(),"outputRows":rows.len().to_string()}),
    )
}

pub(super) fn read(
    engine: &Engine,
    sources: &bq_export::Destinations,
    project: &str,
    config: &Value,
    upload: Option<Vec<u8>>,
) -> Result<(Value, Vec<Value>, u64, usize)> {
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
        match engine.get_table(p, d, t.split_once('$').map_or(t, |(base, _)| base)) {
            Ok(table)
                if table["schema"]["fields"]
                    .as_array()
                    .is_some_and(|fields| !fields.is_empty()) =>
            {
                schema = table["schema"].clone()
            }
            Ok(_) => {}
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let format = config["sourceFormat"].as_str().unwrap_or("CSV");
    if schema.is_null()
        && let Some(uri) = config["referenceFileSchemaUri"].as_str()
    {
        schema = reference_schema(sources, uri, format)?;
    }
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
            .map_err(|_| Error::Invalid("Error while reading source data".into()))?;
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
                    .map_err(|_| {
                        Error::Invalid("Error while reading data: Invalid gzip stream".into())
                    })?;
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
            for (index, line) in data
                .split(|b| *b == b'\n')
                .enumerate()
                .filter(|(_, line)| !line.iter().all(u8::is_ascii_whitespace))
            {
                let value: Value = serde_json::from_slice(line).map_err(|e| {
                    Error::Invalid(format!(
                        "Error while reading JSON data, row {}, column {}: Invalid JSON",
                        index + 1,
                        e.column()
                    ))
                })?;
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
                let csv_data = if let Some(&quote) = quote.as_bytes().first() {
                    prepare_csv_records(
                        &data,
                        delimiter.as_bytes()[0],
                        quote,
                        config["allowQuotedNewlines"].as_bool().unwrap_or(false),
                    )?
                } else {
                    std::borrow::Cow::Borrowed(data.as_slice())
                };
                let jagged = config["allowJaggedRows"].as_bool().unwrap_or(false);
                let ignore_extra = config["ignoreUnknownValues"].as_bool().unwrap_or(false);
                let mut builder = csv::ReaderBuilder::new();
                builder
                    .has_headers(false)
                    .delimiter(delimiter.as_bytes()[0])
                    .flexible(true);
                if quote.is_empty() {
                    builder.quoting(false);
                } else {
                    builder.quote(quote.as_bytes()[0]);
                }
                let mut reader = builder.from_reader(csv_data.as_ref());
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
                let auto = config["autodetect"].as_bool().unwrap_or(false);
                let by_name = match config["sourceColumnMatch"].as_str() {
                    None | Some("SOURCE_COLUMN_MATCH_UNSPECIFIED") => auto,
                    Some("POSITION") => false,
                    Some("NAME") => true,
                    Some(_) => return Err(Error::Invalid("Invalid sourceColumnMatch".into())),
                };
                let mut records = reader.records().map(|row| {
                    row.map_err(|e| {
                        let line = e.position().map_or(1, |pos| pos.line());
                        Error::Invalid(format!(
                            "Error while reading CSV data, row {line}: invalid record"
                        ))
                    })
                });
                let mut header = None;
                for row in records.by_ref().take(skip) {
                    header = Some(row?);
                }
                let detect = auto && config["skipLeadingRows"].is_null();
                let mut sample = records
                    .by_ref()
                    .take(if detect { 501 } else { 1 })
                    .collect::<Result<Vec<_>>>()?
                    .into_iter();
                let width = sample
                    .as_slice()
                    .iter()
                    .map(csv::StringRecord::len)
                    .max()
                    .unwrap_or(0);
                if detect
                    && let Some((first, rest)) = sample.as_slice().split_first()
                    && first.len() == width
                    && first
                        .iter()
                        .all(|v| !v.is_empty() && csv_type(v) == "STRING")
                    && rest.iter().any(|r| {
                        r.iter()
                            .any(|v| !markers.contains(&v) && csv_type(v) != "STRING")
                    })
                {
                    header = sample.next();
                }
                let fields = schema["fields"].as_array();
                let explicit_name = config["sourceColumnMatch"] == "NAME";
                if explicit_name && header.as_ref().is_none_or(|h| h.len() != width) {
                    return Err(Error::Invalid(
                        "CSV header required for sourceColumnMatch NAME".into(),
                    ));
                }
                let mut names: Vec<String> = if let Some(header) =
                    header.filter(|h| h.len() == width && (by_name || fields.is_none()))
                {
                    header
                        .iter()
                        .map(|name| name.trim().replace(' ', "_"))
                        .collect()
                } else if let Some(fields) = fields {
                    fields
                        .iter()
                        .map(|f| f["name"].as_str().unwrap_or("").to_owned())
                        .collect()
                } else {
                    (1..=width).map(|i| format!("field_{i}")).collect()
                };
                if by_name && let Some(fields) = fields {
                    for name in &mut names {
                        if let Some(field) = fields
                            .iter()
                            .filter_map(|f| f["name"].as_str())
                            .find(|f| f.eq_ignore_ascii_case(name))
                        {
                            *name = field.to_owned();
                        } else if ignore_extra {
                            name.clear();
                        } else {
                            return Err(Error::Invalid(format!(
                                "Unknown column in CSV header: {name}"
                            )));
                        }
                    }
                }
                if names
                    .iter()
                    .filter(|name| !name.is_empty())
                    .map(|name| name.to_ascii_lowercase())
                    .collect::<std::collections::HashSet<_>>()
                    .len()
                    != names.iter().filter(|name| !name.is_empty()).count()
                {
                    return Err(Error::Invalid("Duplicate CSV column name".into()));
                }
                if csv_order.is_none() && !names.is_empty() {
                    csv_order = Some(names.clone());
                }
                for record in sample.map(Ok).chain(records) {
                    let record = record?;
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
                            .iter()
                            .cloned()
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
                            .filter(|(name, _)| !name.is_empty())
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
                    .map_err(|_| Error::Invalid("Invalid Avro data".into()))?;
                if schema.is_null() {
                    schema = avro_schema(reader.writer_schema())?;
                }
                let writer_schema = serde_json::to_value(reader.writer_schema())
                    .map_err(|_| Error::Invalid("Invalid Avro schema".into()))?;
                for value in reader {
                    let value = value.map_err(|_| Error::Invalid("Invalid Avro data".into()))?;
                    let row = avro_json(&value, &writer_schema)?;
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
                    .map_err(|_| Error::Invalid("Invalid Parquet data".into()))?;
                let mut inferred = bq_engine::schema_from_arrow(builder.schema());
                if let Some(targets) = config["decimalTargetTypes"]
                    .as_array()
                    .filter(|targets| !targets.is_empty())
                {
                    let targets = targets
                        .iter()
                        .map(|target| {
                            target
                                .as_str()
                                .ok_or_else(|| Error::Invalid("Invalid decimal target type".into()))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    if targets
                        .iter()
                        .any(|target| !matches!(*target, "NUMERIC" | "BIGNUMERIC" | "STRING"))
                    {
                        return Err(Error::Invalid("Invalid decimal target type".into()));
                    }
                    fn map_decimal(
                        data_type: &arrow_schema::DataType,
                        field: &mut Value,
                        targets: &[&str],
                    ) -> Result<()> {
                        use arrow_schema::DataType;
                        match data_type {
                            DataType::Decimal128(precision, scale)
                            | DataType::Decimal256(precision, scale) => {
                                let integer_digits = i16::from(*precision) - i16::from(*scale);
                                let numeric = *scale <= 9
                                    && integer_digits <= 29
                                    && targets.contains(&"NUMERIC");
                                let bignumeric = *scale <= 38
                                    && integer_digits <= 38
                                    && targets.contains(&"BIGNUMERIC");
                                field["type"] = json!(if numeric {
                                    "NUMERIC"
                                } else if bignumeric {
                                    "BIGNUMERIC"
                                } else if targets.contains(&"STRING") {
                                    "STRING"
                                } else {
                                    return Err(Error::Invalid(
                                        "Parquet decimal exceeds allowed NUMERIC target types"
                                            .into(),
                                    ));
                                });
                            }
                            DataType::Struct(fields) => {
                                let children = field["fields"].as_array_mut().ok_or_else(|| {
                                    Error::Invalid("Invalid Parquet schema".into())
                                })?;
                                for (source, destination) in fields.iter().zip(children) {
                                    map_decimal(source.data_type(), destination, targets)?;
                                }
                            }
                            DataType::List(child) | DataType::LargeList(child) => {
                                map_decimal(child.data_type(), field, targets)?
                            }
                            _ => {}
                        }
                        Ok(())
                    }
                    let fields = inferred["fields"]
                        .as_array_mut()
                        .ok_or_else(|| Error::Invalid("Invalid Parquet schema".into()))?;
                    for (source, destination) in builder.schema().fields().iter().zip(fields) {
                        map_decimal(source.data_type(), destination, &targets)?;
                    }
                }
                if schema.is_null() {
                    schema = inferred;
                }
                let reader = builder
                    .build()
                    .map_err(|_| Error::Invalid("Invalid Parquet data".into()))?;
                for batch in reader {
                    let batch = batch.map_err(|_| Error::Invalid("Invalid Parquet data".into()))?;
                    let mut writer = bq_engine::json_load_writer();
                    writer
                        .write(&batch)
                        .map_err(|_| Error::Invalid("Invalid Parquet data".into()))?;
                    writer
                        .finish()
                        .map_err(|_| Error::Invalid("Invalid Parquet data".into()))?;
                    let mut batch_rows: Vec<Value> =
                        serde_json::from_slice(&writer.into_inner())
                            .map_err(|_| Error::Invalid("Invalid Parquet data".into()))?;
                    if let Some(fields) = schema["fields"].as_array() {
                        use base64::Engine as _;
                        for field in fields.iter().filter(|field| field["type"] == "GEOGRAPHY") {
                            let Some(name) = field["name"].as_str() else {
                                continue;
                            };
                            let Some(column) = batch
                                .schema()
                                .fields()
                                .iter()
                                .position(|f| f.name() == name)
                            else {
                                continue;
                            };
                            if !matches!(
                                batch.column(column).data_type(),
                                arrow_schema::DataType::Binary
                                    | arrow_schema::DataType::LargeBinary
                                    | arrow_schema::DataType::BinaryView
                            ) {
                                continue;
                            }
                            for row in &mut batch_rows {
                                if let Some(encoded) = row[name].as_str() {
                                    let bytes = base64::engine::general_purpose::STANDARD
                                        .decode(encoded)
                                        .map_err(|_| {
                                            Error::Invalid("Invalid Parquet geography".into())
                                        })?;
                                    let mut hex = String::with_capacity(bytes.len() * 2);
                                    for byte in bytes {
                                        const DIGITS: &[u8; 16] = b"0123456789abcdef";
                                        hex.push(DIGITS[(byte >> 4) as usize] as char);
                                        hex.push(DIGITS[(byte & 15) as usize] as char);
                                    }
                                    row[name] = json!(hex);
                                }
                            }
                        }
                    }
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
    Ok((
        schema,
        rows,
        total,
        if has_upload {
            1
        } else {
            config["sourceUris"].as_array().map_or(0, Vec::len)
        },
    ))
}
fn csv_type(s: &str) -> &'static str {
    if s.parse::<i64>().is_ok() {
        "INTEGER"
    } else if s.parse::<f64>().is_ok() {
        "FLOAT"
    } else if s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false") {
        "BOOLEAN"
    } else if chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() {
        "DATE"
    } else {
        "STRING"
    }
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
            if csv {
                let mut typ = None;
                for value in rows.iter().take(500).filter_map(|row| row[&name].as_str()) {
                    let next = csv_type(value);
                    typ = Some(match typ {
                        None => next,
                        Some(prev) if prev == next => prev,
                        Some("INTEGER" | "FLOAT") if matches!(next, "INTEGER" | "FLOAT") => "FLOAT",
                        _ => "STRING",
                    });
                }
                return Ok(json!({"name":name,"type":typ.unwrap_or("STRING"),"mode":"NULLABLE"}));
            }
            let sample = rows
                .iter()
                .map(|row| &row[&name])
                .find(|value| !value.is_null())
                .unwrap_or(&Value::Null);
            infer_field(&name, sample)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"fields":fields}))
}
fn infer_field(name: &str, sample: &Value) -> Result<Value> {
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
            .map(|(name, value)| infer_field(name, value))
            .collect::<Result<Vec<_>>>()?;
        field["fields"] = json!(fields);
        "RECORD"
    } else if sample.is_boolean() {
        "BOOLEAN"
    } else if sample.is_i64() || sample.is_u64() {
        "INTEGER"
    } else if sample.is_number() {
        "FLOAT"
    } else {
        "STRING"
    };
    field["type"] = json!(typ);
    Ok(field)
}

pub(super) fn reference_schema(
    sources: &bq_export::Destinations,
    uri: &str,
    format: &str,
) -> Result<Value> {
    let mut reference = Vec::new();
    sources
        .open_source(uri)?
        .take(MAX_INPUT + 1)
        .read_to_end(&mut reference)
        .map_err(|_| Error::Invalid("Error while reading reference schema".into()))?;
    if reference.len() as u64 > MAX_INPUT {
        return Err(Error::Invalid("reference input exceeds 64 MiB".into()));
    }
    if format.eq_ignore_ascii_case("AVRO") {
        #[cfg(feature = "avro")]
        {
            let reader = apache_avro::Reader::new(reference.as_slice())
                .map_err(|_| Error::Invalid("Invalid Avro reference schema".into()))?;
            avro_schema(reader.writer_schema())
        }
        #[cfg(not(feature = "avro"))]
        Err(Error::Invalid("Avro support is disabled".into()))
    } else if format.eq_ignore_ascii_case("PARQUET") {
        #[cfg(feature = "parquet")]
        {
            let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(
                axum::body::Bytes::from(reference),
            )
            .map_err(|_| Error::Invalid("Invalid Parquet reference schema".into()))?;
            Ok(bq_engine::schema_from_arrow(reader.schema()))
        }
        #[cfg(not(feature = "parquet"))]
        Err(Error::Invalid("Parquet support is disabled".into()))
    } else {
        Err(Error::Invalid(
            "Reference schema requires Avro or Parquet".into(),
        ))
    }
}

#[cfg(feature = "avro")]
fn avro_schema(schema: &apache_avro::Schema) -> Result<Value> {
    let schema =
        serde_json::to_value(schema).map_err(|_| Error::Invalid("Invalid Avro schema".into()))?;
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
    let typ = if schema["logicalType"] == "decimal" {
        if schema["scale"].as_u64().unwrap_or(0) <= 9
            && schema["precision"]
                .as_u64()
                .unwrap_or(0)
                .saturating_sub(schema["scale"].as_u64().unwrap_or(0))
                <= 29
        {
            "NUMERIC"
        } else {
            "BIGNUMERIC"
        }
    } else {
        match name_type {
            "boolean" => "BOOLEAN",
            "int" | "long" => "INTEGER",
            "float" | "double" => "FLOAT",
            "string" | "enum" => "STRING",
            "bytes" | "fixed" => "BYTES",
            "record" => "RECORD",
            _ => return Err(Error::Invalid("Unsupported Avro type".into())),
        }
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

#[cfg(feature = "avro")]
fn avro_json(value: &apache_avro::types::Value, schema: &Value) -> Result<Value> {
    use apache_avro::types::Value as A;
    let invalid = || Error::Invalid("Invalid Avro data".into());
    match value {
        A::Union(index, value) => avro_json(
            value,
            schema
                .as_array()
                .and_then(|s| s.get(*index as usize))
                .ok_or_else(invalid)?,
        ),
        A::Record(fields) => {
            let schemas = schema["fields"].as_array().ok_or_else(invalid)?;
            let mut row = serde_json::Map::new();
            for (name, value) in fields {
                let field = schemas
                    .iter()
                    .find(|f| f["name"] == *name)
                    .ok_or_else(invalid)?;
                row.insert(name.clone(), avro_json(value, &field["type"])?);
            }
            Ok(Value::Object(row))
        }
        A::Array(values) => Ok(Value::Array(
            values
                .iter()
                .map(|v| avro_json(v, &schema["items"]))
                .collect::<Result<_>>()?,
        )),
        A::Decimal(decimal) => {
            let scale = schema["scale"].as_u64().unwrap_or(0);
            if scale > 38 {
                return Err(invalid());
            }
            let number: num_bigint::BigInt = decimal.clone().into();
            let text = number.to_string();
            let (sign, digits) = text
                .strip_prefix('-')
                .map_or(("", text.as_str()), |s| ("-", s));
            let scale = scale as usize;
            let padded = format!(
                "{}{}",
                "0".repeat((scale + 1).saturating_sub(digits.len())),
                digits
            );
            let split = padded.len() - scale;
            Ok(Value::String(if scale == 0 {
                format!("{sign}{padded}")
            } else {
                format!("{sign}{}.{}", &padded[..split], &padded[split..])
            }))
        }
        _ => apache_avro::from_value(value).map_err(|_| invalid()),
    }
}

#[cfg(feature = "csv")]
fn prepare_csv_records(
    data: &[u8],
    delimiter: u8,
    quote: u8,
    allow_quoted_newlines: bool,
) -> Result<std::borrow::Cow<'_, [u8]>> {
    let mut output: Option<Vec<u8>> = None;
    let (mut quoted, mut at_field_start, mut at_record_start) = (false, true, true);
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        if quoted && (b == b'\n' || b == b'\r') && !allow_quoted_newlines {
            return Err(Error::Invalid("quoted newlines are not allowed".into()));
        }
        if !quoted && at_record_start && (b == b'\n' || b == b'\r') {
            output
                .get_or_insert_with(|| data[..i].to_vec())
                .extend_from_slice(&[quote, quote]);
        }
        if let Some(output) = &mut output {
            output.push(b);
        }
        if quoted && b == quote {
            if data.get(i + 1) == Some(&quote) {
                i += 1;
                if let Some(output) = &mut output {
                    output.push(quote);
                }
            } else {
                quoted = false;
            }
        } else if !quoted && at_field_start && b == quote {
            quoted = true;
            at_field_start = false;
        } else if !quoted && (b == b'\n' || b == b'\r') {
            if b == b'\r' && data.get(i + 1) == Some(&b'\n') {
                i += 1;
                if let Some(output) = &mut output {
                    output.push(b'\n');
                }
            }
            at_field_start = true;
            at_record_start = true;
            i += 1;
            continue;
        } else if !quoted {
            at_field_start = b == delimiter;
        }
        at_record_start = false;
        i += 1;
    }
    Ok(output.map_or(std::borrow::Cow::Borrowed(data), std::borrow::Cow::Owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_load_materializes_schema_less_table() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine
            .create_table("p", "d", json!({"tableReference":{"tableId":"empty"}}))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let sources = bq_export::Destinations::new(dir.path().to_owned(), None);
        let config = json!({"destinationTable":{"datasetId":"d","tableId":"empty"},"sourceFormat":"NEWLINE_DELIMITED_JSON","autodetect":true});
        load(
            &engine,
            &sources,
            "p",
            &config,
            Some(b"{\"n\":7}\n".to_vec()),
        )
        .unwrap();
        assert_eq!(
            engine.get_table("p", "d", "empty").unwrap()["schema"]["fields"][0]["name"],
            "n"
        );
        assert_eq!(engine.table_row_count("p", "d", "empty").unwrap(), 1);
    }

    #[cfg(feature = "csv")]
    #[test]
    fn preserves_blank_records_outside_quoted_fields() {
        assert!(matches!(
            prepare_csv_records(b"a,b\n", b',', b'"', false).unwrap(),
            std::borrow::Cow::Borrowed(_)
        ));
        assert!(prepare_csv_records(b"\"a\nb\"\n", b',', b'"', false).is_err());
        assert_eq!(
            prepare_csv_records(b"a\n\n\"x\n\ny\"\n\n", b',', b'"', true)
                .unwrap()
                .as_ref(),
            b"a\n\"\"\n\"x\n\ny\"\n\"\"\n"
        );
        assert_eq!(
            prepare_csv_records(b"a\r\n\r\n", b',', b'"', true)
                .unwrap()
                .as_ref(),
            b"a\r\n\"\"\r\n"
        );
    }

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
    #[cfg(all(feature = "avro", feature = "parquet"))]
    #[test]
    fn decimal_export_load_roundtrip_and_invalid_files() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"src"},"schema":{"fields":[{"name":"n","type":"NUMERIC"},{"name":"b","type":"BIGNUMERIC"}]}})).unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"ref_src"},"schema":{"fields":[{"name":"n","type":"NUMERIC"},{"name":"b","type":"BIGNUMERIC"},{"name":"extra","type":"STRING"}]}})).unwrap();
        engine.insert("p", "d", "src", &[json!({"n":"12345678901234567890.123456789","b":"123456789012345678901234567890.12345678901234567890123456789012345678"})]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let sources = bq_export::Destinations::new(dir.path().to_owned(), None);
        for format in ["AVRO", "PARQUET"] {
            let path = format!("gs://bucket/{format}");
            sources.extract(&engine, "p", &json!({"sourceTable":{"datasetId":"d","tableId":"src"},"destinationUris":[path],"destinationFormat":format})).unwrap();
            let table = format.to_ascii_lowercase();
            let config = json!({"destinationTable":{"datasetId":"d","tableId":table},"sourceFormat":format,"sourceUris":[path]});
            load(&engine, &sources, "p", &config, None).unwrap();
            let fields = engine.get_table("p", "d", &table).unwrap()["schema"]["fields"].clone();
            assert_eq!(fields[0]["type"], "NUMERIC");
            assert_eq!(fields[1]["type"], "BIGNUMERIC");
            let query = format!("SELECT n, b FROM d.{table}");
            let source = engine
                .query("p", "SELECT n, b FROM d.src", &json!({}))
                .unwrap();
            let result = engine.query("p", &query, &json!({})).unwrap();
            assert_eq!(result.rows, source.rows);
            let reference = format!("gs://bucket/ref-{format}");
            sources.extract(&engine, "p", &json!({"sourceTable":{"datasetId":"d","tableId":"ref_src"},"destinationUris":[reference],"destinationFormat":format})).unwrap();
            let table_ref = format!("{table}_ref");
            let config_ref = json!({"destinationTable":{"datasetId":"d","tableId":table_ref},"sourceFormat":format,"sourceUris":[path],"referenceFileSchemaUri":reference});
            load(&engine, &sources, "p", &config_ref, None).unwrap();
            let result = engine.get_table("p", "d", &table_ref).unwrap();
            assert_eq!(result["schema"]["fields"][2]["name"], "extra");
            if format == "PARQUET" {
                let forced_numeric = json!({"destinationTable":{"datasetId":"d","tableId":"forced_numeric"},"sourceFormat":format,"sourceUris":[path],"decimalTargetTypes":["NUMERIC"]});
                assert!(load(&engine, &sources, "p", &forced_numeric, None).is_err());
                let strings = json!({"destinationTable":{"datasetId":"d","tableId":"decimal_strings"},"sourceFormat":format,"sourceUris":[path],"decimalTargetTypes":["STRING"]});
                load(&engine, &sources, "p", &strings, None).unwrap();
                let table = engine.get_table("p", "d", "decimal_strings").unwrap();
                assert_eq!(table["schema"]["fields"][0]["type"], "STRING");
                assert_eq!(table["schema"]["fields"][1]["type"], "STRING");
            }
            let error = load(&engine, &sources, "p", &config, Some(b"invalid".to_vec()))
                .unwrap_err()
                .to_string();
            assert_eq!(
                error,
                format!(
                    "Invalid {} data",
                    if format == "AVRO" { "Avro" } else { "Parquet" }
                )
            );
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

    #[cfg(feature = "csv")]
    #[test]
    fn csv_header_detection_and_column_matching() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let sources = bq_export::Destinations::new(dir.path().to_owned(), None);
        let run = |name: &str, options: Value, data: &[u8]| {
            let mut config = json!({"destinationTable":{"datasetId":"d","tableId":name}});
            config
                .as_object_mut()
                .unwrap()
                .extend(options.as_object().unwrap().clone());
            load(&engine, &sources, "p", &config, Some(data.to_vec()))
        };
        let data = b"name,amount\nalice,1\nbob,2.5\n";
        run("detected", json!({"autodetect":true}), data).unwrap();
        let fields = engine.get_table("p", "d", "detected").unwrap()["schema"]["fields"].clone();
        assert_eq!(fields[0]["name"], "name");
        assert_eq!(fields[1]["type"], "FLOAT");
        run("zero", json!({"autodetect":true,"skipLeadingRows":0}), data).unwrap();
        let table = engine.get_table("p", "d", "zero").unwrap();
        assert_eq!(table["schema"]["fields"][0]["name"], "field_1");
        assert_eq!(
            engine
                .read_table("p", "d", "zero", 0, 10)
                .unwrap()
                .total_rows,
            3
        );
        run("strings", json!({"autodetect":true}), b"a,b\nx,y\n").unwrap();
        let table = engine.get_table("p", "d", "strings").unwrap();
        assert_eq!(table["schema"]["fields"][0]["name"], "field_1");
        assert_eq!(
            engine
                .read_table("p", "d", "strings", 0, 10)
                .unwrap()
                .total_rows,
            2
        );

        let schema = json!({"fields":[{"name":"a","type":"STRING"},{"name":"b","type":"STRING"}]});
        for (name, mode, expected) in [("by_name", "NAME", "A"), ("by_position", "POSITION", "B")] {
            run(
                name,
                json!({"schema":schema,"skipLeadingRows":1,"sourceColumnMatch":mode}),
                b"b,a\nB,A\n",
            )
            .unwrap();
            let rows = engine.read_table("p", "d", name, 0, 10).unwrap().rows;
            assert_eq!(rows[0]["a"], expected);
        }
        assert!(
            run(
                "duplicate",
                json!({"schema":schema,"skipLeadingRows":1,"sourceColumnMatch":"NAME"}),
                b"a,A\nx,y\n"
            )
            .is_err()
        );
        assert!(
            run(
                "no_header",
                json!({"schema":schema,"skipLeadingRows":0,"sourceColumnMatch":"NAME"}),
                b"a,b\nx,y\n"
            )
            .is_err()
        );
    }
}
