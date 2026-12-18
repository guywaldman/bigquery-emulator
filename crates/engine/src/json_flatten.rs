use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, RecordBatch, StringArray,
            builder::{ListBuilder, StringBuilder},
        },
        datatypes::{DataType, Field},
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use serde_json::value::RawValue;
use std::{error::Error, sync::Arc};

struct Flatten;
impl VArrowScalar for Flatten {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::List(Arc::new(Field::new("item", DataType::Utf8, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut result = ListBuilder::new(StringBuilder::new());
        let mut total = 0usize;
        let mut output_bytes = 0usize;
        let mut work = 0usize;
        for i in 0..values.len() {
            if values.is_null(i) {
                result.append(false);
                continue;
            }
            let text = values.value(i);
            if text.len() > 2 * 1024 * 1024 {
                return Err("JSON_FLATTEN input exceeds size limit".into());
            }
            let root: &RawValue = serde_json::from_str(text)?;
            let mut stack = vec![(root, 0usize)];
            while let Some((value, depth)) = stack.pop() {
                if depth > 128 {
                    return Err("JSON_FLATTEN nesting exceeds limit".into());
                }
                if value.get().starts_with('[') {
                    work = work.saturating_add(value.get().len());
                    if work > 16 * 1024 * 1024 {
                        return Err("JSON_FLATTEN work exceeds limit".into());
                    }
                    let items: Vec<&RawValue> = serde_json::from_str(value.get())?;
                    stack.extend(items.into_iter().rev().map(|item| (item, depth + 1)));
                } else {
                    total += 1;
                    output_bytes = output_bytes.saturating_add(value.get().len());
                    if total > 1_000_000 || output_bytes > 8 * 1024 * 1024 {
                        return Err("JSON_FLATTEN output exceeds size limit".into());
                    }
                    result.values().append_value(value.get());
                }
            }
            result.append(true);
        }
        Ok(Arc::new(result.finish()))
    }
}

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Flatten>("bq_json_flatten")
}
