use crate::{Error, Result};
use serde_json::Value;

pub(crate) fn sql_type(field: &Value) -> Result<String> {
    sql_type_inner(field, 0)
}
fn sql_type_inner(field: &Value, depth: usize) -> Result<String> {
    if depth > 32 {
        return Err(Error::Invalid("schema nesting limit exceeded".into()));
    }
    let name = field["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase();
    let typ = match name.as_str() {
        "STRING" => "VARCHAR".into(),
        "INTEGER" | "INT64" => "BIGINT".into(),
        "FLOAT" | "FLOAT64" => "DOUBLE".into(),
        "BOOLEAN" | "BOOL" => "BOOLEAN".into(),
        "BYTES" => "BLOB".into(),
        "DATE" => "DATE".into(),
        "TIME" => "TIME".into(),
        "TIMESTAMP" => "TIMESTAMPTZ".into(),
        "DATETIME" => "TIMESTAMP".into(),
        "NUMERIC" | "DECIMAL" => "DECIMAL(38,9)".into(),
        "JSON" => "JSON".into(),
        #[cfg(feature = "geo")]
        "GEOGRAPHY" => "VARCHAR".into(),
        "RECORD" | "STRUCT" => {
            let fields = field["fields"]
                .as_array()
                .filter(|f| !f.is_empty())
                .ok_or_else(|| Error::Invalid("record requires fields".into()))?;
            let mut children = Vec::with_capacity(fields.len());
            for child in fields {
                let name = child["name"]
                    .as_str()
                    .ok_or_else(|| Error::Invalid("missing field name".into()))?;
                children.push(format!(
                    "{} {}",
                    bq_sql::ident(name),
                    sql_type_inner(child, depth + 1)?
                ));
            }
            format!("STRUCT({})", children.join(", "))
        }
        _ => return Err(Error::Invalid(format!("unsupported field type {name}"))),
    };
    match field["mode"]
        .as_str()
        .unwrap_or("NULLABLE")
        .to_ascii_uppercase()
        .as_str()
    {
        "REPEATED" => Ok(format!("{typ}[]")),
        "NULLABLE" | "REQUIRED" => Ok(typ),
        mode => Err(Error::Invalid(format!("unsupported field mode {mode}"))),
    }
}

pub(crate) fn arrow_field(field: &arrow_schema::Field) -> Value {
    use arrow_schema::DataType;
    let (typ, mode) = match field.data_type() {
        DataType::List(child) | DataType::LargeList(child) => (child.data_type(), "REPEATED"),
        other => (other, "NULLABLE"),
    };
    let name = if field
        .metadata()
        .get("bq.logical_type")
        .is_some_and(|name| name == "JSON")
    {
        "JSON"
    } else {
        match typ {
            DataType::Boolean => "BOOLEAN",
            DataType::Int8
            | DataType::Int16
            | DataType::Int32
            | DataType::Int64
            | DataType::UInt8
            | DataType::UInt16
            | DataType::UInt32
            | DataType::UInt64 => "INTEGER",
            DataType::Float16 | DataType::Float32 | DataType::Float64 => "FLOAT",
            DataType::Date32 | DataType::Date64 => "DATE",
            DataType::Time32(_) | DataType::Time64(_) => "TIME",
            DataType::Timestamp(_, Some(_)) => "TIMESTAMP",
            DataType::Timestamp(_, None) => "DATETIME",
            DataType::Decimal128(_, _) | DataType::Decimal256(_, _) => "NUMERIC",
            DataType::Interval(arrow_schema::IntervalUnit::MonthDayNano) => "INTERVAL",
            DataType::Binary | DataType::LargeBinary => "BYTES",
            DataType::Struct(_) => "RECORD",
            _ => "STRING",
        }
    };
    let mut result = serde_json::json!({"name":field.name(),"type":name,"mode":mode});
    if let DataType::Struct(fields) = typ {
        result["fields"] = fields.iter().map(|f| arrow_field(f)).collect();
    }
    result
}

pub(crate) fn parameter(typ: &Value, value: &Value) -> Result<duckdb::types::Value> {
    parameter_inner(typ, value, 0)
}
fn parameter_inner(typ: &Value, value: &Value, depth: usize) -> Result<duckdb::types::Value> {
    use duckdb::types::Value as V;
    if depth > 32 {
        return Err(Error::Invalid("parameter nesting limit exceeded".into()));
    }
    let name = typ["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase();
    if (name == "STRUCT" || name == "ARRAY") && value.get("value").is_some_and(Value::is_null) {
        return Ok(V::Null);
    }
    if name == "STRUCT" {
        let fields = typ["structTypes"]
            .as_array()
            .ok_or_else(|| Error::Invalid("missing struct parameter types".into()))?;
        let values = value["structValues"]
            .as_object()
            .ok_or_else(|| Error::Invalid("missing struct parameter values".into()))?;
        let mut result = Vec::with_capacity(fields.len());
        for field in fields {
            let name = field["name"]
                .as_str()
                .ok_or_else(|| Error::Invalid("missing struct parameter field name".into()))?;
            let input = values
                .get(name)
                .ok_or_else(|| Error::Invalid(format!("missing struct parameter field {name}")))?;
            result.push((
                name.to_owned(),
                parameter_inner(&field["type"], input, depth + 1)?,
            ));
        }
        return Ok(V::Struct(result.into()));
    }
    if name == "ARRAY" {
        let items = value["arrayValues"]
            .as_array()
            .ok_or_else(|| Error::Invalid("missing array parameter values".into()))?;
        return Ok(V::List(
            items
                .iter()
                .map(|v| parameter_inner(&typ["arrayType"], v, depth + 1))
                .collect::<Result<_>>()?,
        ));
    }
    let raw = &value["value"];
    if raw.is_null() {
        return Ok(V::Null);
    }
    let value = raw
        .as_str()
        .ok_or_else(|| Error::Invalid("invalid parameter value".into()))?;
    match name.as_str() {
        "INT64" | "INTEGER" => value
            .parse::<i64>()
            .map(Into::into)
            .map_err(|e| Error::Invalid(e.to_string())),
        "FLOAT64" | "FLOAT" => value
            .parse::<f64>()
            .map(Into::into)
            .map_err(|e| Error::Invalid(e.to_string())),
        "BOOL" | "BOOLEAN" => value
            .parse::<bool>()
            .map(Into::into)
            .map_err(|e| Error::Invalid(e.to_string())),
        "BYTES" => {
            use base64::Engine as _;
            Ok(V::Blob(
                base64::engine::general_purpose::STANDARD
                    .decode(value)
                    .map_err(|e| Error::Invalid(format!("invalid base64: {e}")))?,
            ))
        }
        "DATE" => {
            let date = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
                .map_err(|e| Error::Invalid(e.to_string()))?;
            let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
            Ok(V::Date32((date - epoch).num_days() as i32))
        }
        "TIME" => {
            use chrono::Timelike;
            let time = chrono::NaiveTime::parse_from_str(value, "%H:%M:%S%.f")
                .map_err(|e| Error::Invalid(e.to_string()))?;
            Ok(V::Time64(
                duckdb::types::TimeUnit::Microsecond,
                i64::from(time.num_seconds_from_midnight()) * 1_000_000
                    + i64::from(time.nanosecond() / 1000),
            ))
        }
        "DATETIME" | "TIMESTAMP" => {
            let micros = if name == "TIMESTAMP" {
                chrono::DateTime::parse_from_rfc3339(value)
                    .map_err(|e| Error::Invalid(e.to_string()))?
                    .timestamp_micros()
            } else {
                chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f")
                    .or_else(|_| {
                        chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
                    })
                    .map_err(|e| Error::Invalid(e.to_string()))?
                    .and_utc()
                    .timestamp_micros()
            };
            Ok(V::Timestamp(duckdb::types::TimeUnit::Microsecond, micros))
        }
        "NUMERIC" | "DECIMAL" => Ok(value.to_owned().into()),
        _ => Ok(value.to_owned().into()),
    }
}

pub(crate) fn parameter_sql_type(
    typ: &Value,
    depth: usize,
) -> std::result::Result<String, &'static str> {
    if depth > 32 {
        return Err("parameter nesting limit exceeded");
    }
    let name = typ["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase();
    if name == "ARRAY" {
        return Ok(format!(
            "{}[]",
            parameter_sql_type(&typ["arrayType"], depth + 1)?
        ));
    }
    if name == "STRUCT" {
        let fields = typ["structTypes"]
            .as_array()
            .ok_or("missing struct parameter types")?;
        if fields.is_empty() {
            return Err("empty struct parameters are unsupported");
        }
        let fields = fields
            .iter()
            .map(|field| {
                let name = field["name"]
                    .as_str()
                    .ok_or("missing struct parameter field name")?;
                Ok(format!(
                    "{} {}",
                    bq_sql::ident(name),
                    parameter_sql_type(&field["type"], depth + 1)?
                ))
            })
            .collect::<std::result::Result<Vec<_>, &'static str>>()?;
        return Ok(format!("STRUCT({})", fields.join(", ")));
    }
    Ok(match name.as_str() {
        "STRING" => "VARCHAR",
        #[cfg(feature = "geo")]
        "GEOGRAPHY" => "VARCHAR",
        "BYTES" => "BLOB",
        "INTEGER" | "INT64" => "BIGINT",
        "FLOAT" | "FLOAT64" => "DOUBLE",
        "BOOLEAN" | "BOOL" => "BOOLEAN",
        "DATE" => "DATE",
        "TIME" => "TIME",
        "DATETIME" => "TIMESTAMP",
        "TIMESTAMP" => "TIMESTAMPTZ",
        "NUMERIC" | "DECIMAL" => "DECIMAL(38,9)",
        "JSON" => "JSON",
        "BIGNUMERIC" | "BIGDECIMAL" => return Err("BIGNUMERIC parameters are unsupported"),
        _ => return Err("unsupported parameter type"),
    }
    .into())
}
