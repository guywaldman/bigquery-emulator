use crate::json_mutation::{Path, parse_strict_path};
use duckdb::{
    arrow::{
        array::{Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use serde_json::Value;
use std::{error::Error, sync::Arc};

struct JsonQueryLax;

impl VArrowScalar for JsonQueryLax {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let doc = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("Invalid JSON")?;
        let paths = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("Invalid JSONPath")?;
        let mut output = Vec::with_capacity(input.num_rows());
        let mut output_bytes = 0usize;
        for i in 0..input.num_rows() {
            if doc.is_null(i) || paths.is_null(i) {
                output.push(None);
                continue;
            }
            let path = paths.value(i);
            if path.len() > 65_536 || doc.value(i).len() > 64 * 1024 * 1024 {
                return Err("JSON input exceeds size limit".into());
            }
            let (prefix, rest) = path.split_once('$').ok_or("Invalid JSONPath")?;
            if prefix.starts_with(char::is_whitespace) || !prefix.ends_with(char::is_whitespace) {
                return Err("Invalid JSONPath modifiers".into());
            }
            let mut lax = false;
            let mut recursive = false;
            for modifier in prefix.split_whitespace() {
                if modifier.eq_ignore_ascii_case("lax") && !lax {
                    lax = true;
                } else if modifier.eq_ignore_ascii_case("recursive") && !recursive {
                    recursive = true;
                } else {
                    return Err("Invalid JSONPath modifiers".into());
                }
            }
            if !lax {
                return Err("Invalid JSONPath modifiers".into());
            }
            let parts = parse_strict_path(&format!("${rest}")).ok_or("Invalid JSONPath")?;
            if parts.len() > 256 {
                return Err("JSONPath exceeds depth limit".into());
            }
            let Ok(root) = serde_json::from_str::<Value>(doc.value(i)) else {
                output.push(None);
                continue;
            };
            let mut current = vec![&root];
            for part in parts {
                let mut next = Vec::new();
                for value in current {
                    match &part {
                        Path::Key(key) => {
                            let mut stack = vec![value];
                            while let Some(node) = stack.pop() {
                                match node {
                                    Value::Object(object) => {
                                        if let Some(value) = object.get(key) {
                                            next.push(value);
                                        }
                                    }
                                    Value::Array(values) => {
                                        for value in values.iter().rev() {
                                            if recursive || !value.is_array() {
                                                stack.push(value);
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                                if stack.len().saturating_add(next.len()) > 1_000_000 {
                                    return Err("JSONPath result exceeds size limit".into());
                                }
                            }
                        }
                        Path::Index(index) => match value {
                            Value::Array(values) => {
                                if let Some(value) = values.get(*index) {
                                    next.push(value);
                                }
                            }
                            _ if *index == 0 => next.push(value),
                            _ => {}
                        },
                    }
                }
                current = next;
            }
            let result = serde_json::to_string(&current)?;
            output_bytes = output_bytes.saturating_add(result.len());
            if output_bytes > 64 * 1024 * 1024 {
                return Err("JSONPath result exceeds size limit".into());
            }
            output.push(Some(result));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

pub(crate) fn install(db: &duckdb::Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<JsonQueryLax>("bq_json_query_lax")
}
