use crate::{Error, Result};
use serde_json::Value;

pub(crate) fn normalize_bignumeric(value: &mut Value, field: &Value) -> Result<()> {
    normalize_bignumeric_value(value, field, repeated(field))
}

fn normalize_bignumeric_value(value: &mut Value, field: &Value, is_repeated: bool) -> Result<()> {
    if value.is_null() {
        return Ok(());
    }
    if is_repeated {
        let items = value
            .as_array_mut()
            .ok_or_else(|| Error::Invalid("expected array".into()))?;
        for item in items {
            normalize_bignumeric_value(item, field, false)?;
        }
    } else if is_bignumeric(field) {
        let text = match value {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Object(o) if o.len() == 1 => o
                .get("__bq_bignumeric")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Invalid("invalid BIGNUMERIC value".into()))?
                .to_owned(),
            _ => return Err(Error::Invalid("invalid BIGNUMERIC value".into())),
        };
        let normalized =
            if let Some((_, precision, scale)) = crate::types::decimal_parameters(field)? {
                crate::bignumeric::parameterized(&text, precision, scale)?
            } else {
                crate::types::bignumeric(&text)?
            };
        *value = serde_json::json!({"__bq_bignumeric": normalized});
    } else if let Some(fields) = field["fields"].as_array() {
        let object = value
            .as_object_mut()
            .ok_or_else(|| Error::Invalid("expected record".into()))?;
        for child in fields {
            if let Some(value) = child["name"].as_str().and_then(|name| object.get_mut(name)) {
                normalize_bignumeric(value, child)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn is_bignumeric(field: &Value) -> bool {
    field["type"].as_str().is_some_and(|t| {
        t.eq_ignore_ascii_case("BIGNUMERIC") || t.eq_ignore_ascii_case("BIGDECIMAL")
    })
}

pub(crate) fn has_bignumeric(field: &Value) -> bool {
    is_bignumeric(field)
        || field["fields"]
            .as_array()
            .is_some_and(|f| f.iter().any(has_bignumeric))
}

pub(crate) fn has_repeated(field: &Value) -> bool {
    repeated(field)
        || field["fields"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(has_repeated))
}

pub(crate) fn is_pico_timestamp(field: &Value) -> bool {
    field["type"] == "TIMESTAMP"
        && (field["timestampPrecision"].as_str() == Some("12") || field["timestampPrecision"] == 12)
}

pub(crate) fn has_pico_timestamp(field: &Value) -> bool {
    is_pico_timestamp(field)
        || field["fields"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(has_pico_timestamp))
}

pub(crate) fn has_nested_timestamp(field: &Value) -> bool {
    (repeated(field) && field["type"] == "TIMESTAMP" && !is_pico_timestamp(field))
        || field["fields"].as_array().is_some_and(|fields| {
            fields.iter().any(|child| {
                (child["type"] == "TIMESTAMP" && !is_pico_timestamp(child))
                    || has_nested_timestamp(child)
            })
        })
}

pub(crate) fn timestamp_micros(value: &Value) -> Result<i64> {
    let seconds = match value {
        Value::String(text) => {
            if let Some(micros) = crate::temporal::parse_timestamp(text) {
                return Ok(micros);
            }
            text.parse::<f64>().ok()
        }
        Value::Number(number) => number.as_f64(),
        _ => return Err(Error::Invalid("Invalid timestamp value".into())),
    };
    let micros = seconds.unwrap_or(f64::NAN) * 1_000_000.0;
    if !micros.is_finite() || micros < i64::MIN as f64 || micros >= i64::MAX as f64 {
        return Err(Error::Invalid("Invalid timestamp value".into()));
    }
    Ok(micros.round() as i64)
}

pub(crate) fn normalize_nested_timestamp(
    value: &mut Value,
    field: &Value,
    repeated: bool,
) -> Result<()> {
    if value.is_null() {
        return Ok(());
    }
    if repeated {
        for item in value
            .as_array_mut()
            .ok_or_else(|| Error::Invalid("expected array".into()))?
        {
            normalize_nested_timestamp(item, field, false)?;
        }
    } else if field["type"] == "TIMESTAMP" && !is_pico_timestamp(field) {
        let micros = timestamp_micros(value)?;
        let timestamp = chrono::DateTime::from_timestamp_micros(micros)
            .ok_or_else(|| Error::Invalid("Invalid timestamp value".into()))?;
        *value = Value::String(timestamp.format("%Y-%m-%d %H:%M:%S%.6f").to_string());
    } else if let Some(fields) = field["fields"].as_array() {
        let object = value
            .as_object_mut()
            .ok_or_else(|| Error::Invalid("expected record".into()))?;
        for child in fields {
            if let Some(value) = child["name"].as_str().and_then(|name| object.get_mut(name)) {
                normalize_nested_timestamp(value, child, self::repeated(child))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn normalize_pico_timestamp(
    value: &mut Value,
    field: &Value,
    is_repeated: bool,
) -> Result<()> {
    if value.is_null() {
        return Ok(());
    }
    if is_repeated {
        for item in value
            .as_array_mut()
            .ok_or_else(|| Error::Invalid("expected array".into()))?
        {
            normalize_pico_timestamp(item, field, false)?;
        }
    } else if is_pico_timestamp(field) {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            _ => return Err(Error::Invalid("Invalid timestamp value".into())),
        };
        let timestamp = crate::temporal::parse_pico_timestamp(&text)
            .ok_or_else(|| Error::Invalid("Invalid timestamp value".into()))?;
        *value = serde_json::json!({"__bq_timestamp_picos":timestamp.to_string()});
    } else if let Some(fields) = field["fields"].as_array() {
        let object = value
            .as_object_mut()
            .ok_or_else(|| Error::Invalid("expected record".into()))?;
        for child in fields {
            if let Some(value) = child["name"].as_str().and_then(|name| object.get_mut(name)) {
                normalize_pico_timestamp(value, child, repeated(child))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn has_nested_bytes(field: &Value) -> bool {
    (repeated(field) && field["type"] == "BYTES")
        || field["fields"].as_array().is_some_and(|fields| {
            fields
                .iter()
                .any(|field| field["type"] == "BYTES" || has_nested_bytes(field))
        })
}

pub(crate) fn normalize_nested_bytes(
    value: &mut Value,
    field: &Value,
    is_repeated: bool,
) -> Result<()> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    if value.is_null() {
        return Ok(());
    }
    if is_repeated {
        for value in value
            .as_array_mut()
            .ok_or_else(|| Error::Invalid("expected array".into()))?
        {
            normalize_nested_bytes(value, field, false)?;
        }
    } else if field["type"] == "BYTES" {
        let encoded = value
            .as_str()
            .ok_or_else(|| Error::Invalid("invalid bytes".into()))?;
        let encoded: String = encoded
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| Error::Invalid("invalid bytes".into()))?;
        *value = Value::String(bytes.iter().map(|b| format!("\\x{b:02X}")).collect());
    } else if let (Some(fields), Some(object)) = (field["fields"].as_array(), value.as_object_mut())
    {
        for child in fields {
            if let Some(value) = child["name"].as_str().and_then(|name| object.get_mut(name)) {
                normalize_nested_bytes(value, child, repeated(child))?;
            }
        }
    }
    Ok(())
}
pub(crate) fn normalize_repeated(rows: &mut [Value], fields: &[Value]) -> Result<()> {
    for row in rows {
        normalize_record(row, fields)?;
    }
    Ok(())
}

fn normalize_record(row: &mut Value, fields: &[Value]) -> Result<()> {
    let object = row
        .as_object_mut()
        .ok_or_else(|| Error::Invalid("row must be an object".into()))?;
    for field in fields {
        let Some(name) = field["name"].as_str() else {
            continue;
        };
        if repeated(field) && object.get(name).is_none_or(Value::is_null) {
            object.insert(name.to_owned(), Value::Array(Vec::new()));
        }
        if let Some(children) = field["fields"].as_array()
            && let Some(value) = object.get_mut(name)
        {
            if repeated(field) {
                if let Some(items) = value.as_array_mut() {
                    for item in items {
                        if !item.is_null() {
                            normalize_record(item, children)?;
                        }
                    }
                }
            } else if !value.is_null() {
                normalize_record(value, children)?;
            }
        }
    }
    Ok(())
}

fn repeated(field: &Value) -> bool {
    field["mode"]
        .as_str()
        .is_some_and(|mode| mode.eq_ignore_ascii_case("REPEATED"))
}

pub(crate) fn validate_record(row: &Value, fields: &[Value], prefix: &str) -> Result<()> {
    let object = row
        .as_object()
        .ok_or_else(|| Error::Invalid("expected record".into()))?;
    for name in object.keys() {
        if !fields.iter().any(|field| field["name"] == *name) {
            return Err(Error::Invalid(format!("unknown field {prefix}{name}")));
        }
    }
    for field in fields {
        let Some(name) = field["name"].as_str() else {
            continue;
        };
        let value = &row[name];
        if field["mode"] == "REQUIRED"
            && value.is_null()
            && !(object.get(name).is_none() && field["defaultValueExpression"].is_string())
        {
            return Err(Error::Invalid(format!(
                "Required field {prefix}{name} cannot be null"
            )));
        }
        if repeated(field) && !value.is_null() {
            let items = value.as_array().ok_or_else(|| {
                Error::Invalid(format!("Expected array for field {prefix}{name}"))
            })?;
            if items.iter().any(Value::is_null) {
                return Err(Error::Invalid(format!(
                    "Array field {prefix}{name} cannot contain null elements"
                )));
            }
        }
        if let Some(children) = field["fields"].as_array()
            && !value.is_null()
        {
            let child_prefix = format!("{prefix}{name}.");
            if repeated(field) {
                let values = value.as_array().ok_or_else(|| {
                    Error::Invalid(format!("Expected array for field {prefix}{name}"))
                })?;
                for item in values {
                    validate_record(item, children, &child_prefix)?;
                }
            } else {
                validate_record(value, children, &child_prefix)?;
            }
        }
    }
    Ok(())
}
