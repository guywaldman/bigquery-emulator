use arrow_array::RecordBatch;
use bq_engine::{Error, Result};
use serde_json::{Value, json};

pub(crate) fn avro_type(data_type: &arrow_schema::DataType, counter: &mut usize) -> Result<Value> {
    use arrow_schema::DataType;
    Ok(match data_type {
        DataType::Boolean => json!("boolean"),
        DataType::Date32 => json!({"type":"int", "logicalType":"date"}),
        DataType::Binary | DataType::LargeBinary | DataType::BinaryView => json!("bytes"),
        DataType::Timestamp(_, Some(_)) => json!({"type":"long", "logicalType":"timestamp-micros"}),
        DataType::Timestamp(_, None) => json!("string"),
        DataType::Time32(_) | DataType::Time64(_) => {
            json!({"type":"long", "logicalType":"time-micros"})
        }
        DataType::Int8 | DataType::Int16 | DataType::Int32 | DataType::Int64 => json!("long"),
        DataType::Float32 | DataType::Float64 => json!("double"),
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => json!("string"),
        DataType::Struct(fields) if super::bignumeric_type(fields) => {
            json!({"type":"bytes", "logicalType":"decimal", "precision":77, "scale":38})
        }
        DataType::Decimal256(precision, scale) | DataType::Decimal128(precision, scale) => {
            json!({"type":"bytes", "logicalType":"decimal", "precision":precision, "scale":scale})
        }
        DataType::Struct(fields) => {
            let name = format!("nested_{}", *counter);
            *counter += 1;
            let mut result = Vec::new();
            for field in fields {
                result.push(json!({"name":field.name(),"type":["null",avro_type(field.data_type(),counter)?],"default":null}));
            }
            json!({"type":"record","name":name,"fields":result})
        }
        DataType::List(field) | DataType::LargeList(field) | DataType::FixedSizeList(field, _) => {
            json!({"type":"array","items":["null",avro_type(field.data_type(),counter)?]})
        }
        _ => {
            return Err(Error::Invalid(
                "Field type not supported for Avro export".into(),
            ));
        }
    })
}
pub(crate) fn avro_value(
    value: &Value,
    data_type: &arrow_schema::DataType,
) -> Result<apache_avro::types::Value> {
    use apache_avro::types::Value as Avro;
    use arrow_schema::DataType;
    if value.is_null() {
        return Ok(Avro::Union(0, Box::new(Avro::Null)));
    }
    let invalid = || Error::Invalid("Invalid Avro field value".into());
    let inner = match data_type {
        DataType::Boolean => Avro::Boolean(value.as_bool().ok_or_else(invalid)?),
        DataType::Binary | DataType::LargeBinary | DataType::BinaryView => {
            let text = value.as_str().ok_or_else(invalid)?;
            if text.len() % 2 != 0 || !text.is_ascii() {
                return Err(invalid());
            }
            let bytes = text
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let digit = |b: u8| (b as char).to_digit(16).ok_or_else(invalid);
                    Ok((digit(pair[0])? * 16 + digit(pair[1])?) as u8)
                })
                .collect::<Result<Vec<_>>>()?;
            Avro::Bytes(bytes)
        }
        DataType::Timestamp(_, Some(_)) => {
            let text = value.as_str().ok_or_else(invalid)?;
            let dt = chrono::DateTime::parse_from_rfc3339(text).map_err(|_| invalid())?;
            Avro::TimestampMicros(dt.timestamp_micros())
        }
        DataType::Timestamp(_, None) => {
            Avro::String(value.as_str().ok_or_else(invalid)?.to_owned())
        }
        DataType::Time32(_) | DataType::Time64(_) => {
            use chrono::Timelike;
            let time = chrono::NaiveTime::parse_from_str(
                value.as_str().ok_or_else(invalid)?,
                "%H:%M:%S%.f",
            )
            .map_err(|_| invalid())?;
            Avro::TimeMicros(
                i64::from(time.num_seconds_from_midnight()) * 1_000_000
                    + i64::from(time.nanosecond()) / 1000,
            )
        }
        DataType::Date32 => {
            let date =
                chrono::NaiveDate::parse_from_str(value.as_str().ok_or_else(invalid)?, "%Y-%m-%d")
                    .map_err(|_| invalid())?;
            let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
            Avro::Date(i32::try_from((date - epoch).num_days()).map_err(|_| invalid())?)
        }
        DataType::Int8 | DataType::Int16 | DataType::Int32 | DataType::Int64 => {
            Avro::Long(value.as_i64().ok_or_else(invalid)?)
        }
        DataType::Float32 | DataType::Float64 => Avro::Double(value.as_f64().ok_or_else(invalid)?),
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => {
            Avro::String(value.as_str().ok_or_else(invalid)?.to_owned())
        }
        DataType::Struct(fields) if super::bignumeric_type(fields) => {
            let text = value["__bq_bignumeric"].as_str().ok_or_else(invalid)?;
            decimal_value(text, 38)?
        }
        DataType::Decimal128(_, scale) | DataType::Decimal256(_, scale) => {
            let text = value.as_str().ok_or_else(invalid)?;
            decimal_value(text, *scale)?
        }
        DataType::Struct(fields) => Avro::Record(
            fields
                .iter()
                .map(|field| {
                    Ok((
                        field.name().clone(),
                        avro_value(&value[field.name()], field.data_type())?,
                    ))
                })
                .collect::<Result<_>>()?,
        ),
        DataType::List(field) | DataType::LargeList(field) | DataType::FixedSizeList(field, _) => {
            Avro::Array(
                value
                    .as_array()
                    .ok_or_else(invalid)?
                    .iter()
                    .map(|v| avro_value(v, field.data_type()))
                    .collect::<Result<_>>()?,
            )
        }
        _ => return Err(invalid()),
    };
    Ok(Avro::Union(1, Box::new(inner)))
}

pub fn schema(schema: &arrow_schema::Schema) -> Result<apache_avro::Schema> {
    let mut counter = 0;
    let fields=schema.fields().iter().map(|field| Ok(json!({"name":field.name(),"type":["null",avro_type(field.data_type(),&mut counter)?],"default":null}))).collect::<Result<Vec<_>>>()?;
    apache_avro::Schema::parse_str(
        &json!({"type":"record","name":"row","fields":fields}).to_string(),
    )
    .map_err(|_| Error::Invalid("Invalid Avro schema".into()))
}
pub(crate) fn for_each_row(
    batch: &RecordBatch,
    mut consume: impl FnMut(apache_avro::types::Value) -> Result<()>,
) -> Result<()> {
    let mut json = bq_engine::json_rows_writer();
    json.write(batch)
        .map_err(|e| Error::Internal(e.to_string()))?;
    json.finish().map_err(|e| Error::Internal(e.to_string()))?;
    let rows: Vec<Value> =
        serde_json::from_slice(&json.into_inner()).map_err(|e| Error::Internal(e.to_string()))?;
    let schema = batch.schema();
    for row in rows {
        let fields = schema
            .fields()
            .iter()
            .map(|field| {
                Ok((
                    field.name().clone(),
                    avro_value(&row[field.name()], field.data_type()).map_err(|e| {
                        Error::Invalid(format!("{} ({:?}): {e}", field.name(), field.data_type()))
                    })?,
                ))
            })
            .collect::<Result<_>>()?;
        consume(apache_avro::types::Value::Record(fields))?;
    }
    Ok(())
}
pub fn encode(batch: &RecordBatch, schema: &str) -> Result<Vec<u8>> {
    let schema = apache_avro::Schema::parse_str(schema)
        .map_err(|_| Error::Invalid("Invalid Avro schema".into()))?;
    let mut out = Vec::new();
    for_each_row(batch, |row| {
        out.extend(
            apache_avro::to_avro_datum(&schema, row).map_err(|e| Error::Internal(e.to_string()))?,
        );
        Ok(())
    })?;
    Ok(out)
}

fn decimal_value(value: &str, scale: i8) -> Result<apache_avro::types::Value> {
    let (negative, value) = value
        .strip_prefix('-')
        .map_or((false, value), |v| (true, v));
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let scale =
        usize::try_from(scale).map_err(|_| Error::Invalid("negative decimal scale".into()))?;
    if fraction.len() > scale {
        return Err(Error::Invalid("invalid decimal scale".into()));
    }
    let digits = format!("{whole}{fraction}{}", "0".repeat(scale - fraction.len()));
    let n = digits
        .parse::<num_bigint::BigInt>()
        .map_err(|_| Error::Invalid("Invalid decimal value".into()))?;
    let n = if negative { -n } else { n };
    Ok(apache_avro::types::Value::Decimal(
        n.to_signed_bytes_be().into(),
    ))
}
