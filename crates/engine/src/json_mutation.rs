use duckdb::{
    Connection,
    arrow::{
        array::{Array, BooleanArray, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use serde_json::Value;
use std::{error::Error, sync::Arc};

struct JsonArrayMutation;
struct JsonSet;
impl VArrowScalar for JsonSet {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Boolean,
                DataType::Boolean,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let root = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let paths = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let values = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let create = input
            .column(3)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let skip = input
            .column(4)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if root.is_null(i) {
                output.push(None);
                continue;
            }
            let mut root: Value = serde_json::from_str(root.value(i))?;
            if skip.value(i) {
                output.push(Some(root.to_string()));
                continue;
            }
            if !paths.is_null(i) {
                let path: Option<String> = serde_json::from_str(paths.value(i))?;
                if let Some(path) = path {
                    let parts = parse_path(&path).ok_or("Invalid JSONPath")?;
                    if parts.len() > 128
                        || parts
                            .iter()
                            .try_fold(0usize, |total, part| match part {
                                Path::Index(index) => total.checked_add(*index),
                                _ => Some(total),
                            })
                            .is_none_or(|total| total > 1_000_000)
                    {
                        return Err("JSON path exceeds limit".into());
                    }
                    let value = if values.is_null(i) {
                        Value::Null
                    } else {
                        serde_json::from_str(values.value(i))?
                    };
                    set_path(&mut root, &parts, value, create.value(i));
                }
            }
            output.push(Some(root.to_string()));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

fn set_path(target: &mut Value, path: &[Path], value: Value, create: bool) {
    let Some((head, tail)) = path.split_first() else {
        *target = value;
        return;
    };
    if target.is_null() && create {
        *target = match head {
            Path::Key(_) => Value::Object(Default::default()),
            Path::Index(_) => Value::Array(Vec::new()),
        };
    }
    match (head, target) {
        (Path::Key(key), Value::Object(object)) => {
            if create || object.contains_key(key) {
                set_path(
                    object.entry(key.clone()).or_insert(Value::Null),
                    tail,
                    value,
                    create,
                );
            }
        }
        (Path::Index(index), Value::Array(array)) => {
            if *index >= array.len() && create {
                array.resize(index + 1, Value::Null);
            }
            if let Some(child) = array.get_mut(*index) {
                set_path(child, tail, value, create);
            }
        }
        _ => {}
    }
}
impl VArrowScalar for JsonArrayMutation {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Boolean,
                DataType::Boolean,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let strings: Vec<_> = (0..3)
            .map(|i| {
                input
                    .column(i)
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .unwrap()
            })
            .collect();
        let each = input
            .column(3)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let insert = input
            .column(4)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if strings[0].is_null(i) || strings[1].is_null(i) || each.is_null(i) {
                output.push(None);
                continue;
            }
            let mut root: Value = serde_json::from_str(strings[0].value(i))?;
            let value: Value = if strings[2].is_null(i) {
                Value::Null
            } else {
                serde_json::from_str(strings[2].value(i))?
            };
            let path: Option<String> = serde_json::from_str(strings[1].value(i))?;
            let Some(path) = path else {
                output.push(Some(root.to_string()));
                continue;
            };
            let mut path = parse_path(&path).ok_or("Invalid JSONPath")?;
            let index = if insert.value(i) {
                match path.pop() {
                    Some(Path::Index(n)) => Some(n),
                    _ => return Err("JSON_ARRAY_INSERT path must end in an array index".into()),
                }
            } else {
                None
            };
            let mut target = Some(&mut root);
            for part in path {
                target = target.and_then(|v| match part {
                    Path::Key(k) => v.get_mut(&k),
                    Path::Index(n) => v.get_mut(n),
                });
            }
            if let Some(target) = target {
                if target.is_null() {
                    *target = Value::Array(Vec::new());
                }
                if let Value::Array(array) = target {
                    let values = match value {
                        Value::Array(items) if each.value(i) => items,
                        other => vec![other],
                    };
                    if let Some(index) = index {
                        if index > 1_000_000 {
                            return Err("JSON array index is too large".into());
                        }
                        if index > array.len() {
                            array.resize(index, Value::Null);
                        }
                        array.splice(index..index, values);
                    } else {
                        array.extend(values);
                    }
                }
            }
            output.push(Some(root.to_string()));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
enum Path {
    Key(String),
    Index(usize),
}
fn parse_path(path: &str) -> Option<Vec<Path>> {
    let chars: Vec<char> = path.chars().collect();
    if chars.first() != Some(&'$') {
        return None;
    }
    let mut i = 1;
    let mut parts = Vec::new();
    while i < chars.len() {
        match chars[i] {
            '.' => {
                i += 1;
                let start = i;
                if chars.get(i) == Some(&'"') {
                    i += 1;
                    let start = i;
                    while chars.get(i).is_some_and(|c| *c != '"') {
                        i += 1;
                    }
                    if chars.get(i) != Some(&'"') {
                        return None;
                    }
                    parts.push(Path::Key(chars[start..i].iter().collect()));
                    i += 1;
                } else {
                    while chars.get(i).is_some_and(|c| *c != '.' && *c != '[') {
                        i += 1;
                    }
                    if i == start {
                        return None;
                    }
                    parts.push(Path::Key(chars[start..i].iter().collect()));
                }
            }
            '[' => {
                i += 1;
                let start = i;
                while chars.get(i).is_some_and(|c| c.is_ascii_digit()) {
                    i += 1;
                }
                if i == start || chars.get(i) != Some(&']') {
                    return None;
                }
                parts.push(Path::Index(
                    chars[start..i].iter().collect::<String>().parse().ok()?,
                ));
                i += 1;
            }
            _ => return None,
        }
    }
    Some(parts)
}
pub(crate) fn install(db: &Connection) -> Result<(), duckdb::Error> {
    db.register_scalar_function::<JsonArrayMutation>("bq_json_array_mutation")?;
    db.register_scalar_function::<JsonSet>("bq_json_set")
}
