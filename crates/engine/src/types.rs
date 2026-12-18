use crate::{Error, Result};
use serde_json::Value;

pub(crate) fn sql_type(field: &Value) -> Result<String> {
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
                children.push(format!("{} {}", bq_sql::ident(name), sql_type(child)?));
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
    let name = match typ {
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
        DataType::Binary | DataType::LargeBinary => "BYTES",
        DataType::Struct(_) => "RECORD",
        _ => "STRING",
    };
    let mut result = serde_json::json!({"name":field.name(),"type":name,"mode":mode});
    if let DataType::Struct(fields) = typ {
        result["fields"] = fields.iter().map(|f| arrow_field(f)).collect();
    }
    result
}

pub(crate) fn parameter(typ: &Value, value: &Value) -> Result<duckdb::types::Value> {
    use duckdb::types::Value as V;
    let name = typ["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase();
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
            result.push((name.to_owned(), parameter(&field["type"], input)?));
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
                .map(|v| parameter(&typ["arrayType"], v))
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
        _ => Ok(value.to_owned().into()),
    }
}
