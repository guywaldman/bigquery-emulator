use crate::{Error, Result};
use serde_json::Value;

pub(crate) fn has_repeated(field: &Value) -> bool {
    repeated(field)
        || field["fields"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(has_repeated))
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
