use duckdb::{
    arrow::{
        array::{Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use serde_json::Value;
use std::{error::Error, sync::Arc};

struct Object;
impl VArrowScalar for Object {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let keys = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("Invalid JSON keys")?;
        let values = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("Invalid JSON values")?;
        let mut output = Vec::with_capacity(input.num_rows());
        let mut total = 0usize;
        for i in 0..input.num_rows() {
            if keys.is_null(i) || values.is_null(i) {
                return Err("JSON_OBJECT arrays cannot be NULL".into());
            }
            let keys: Value = serde_json::from_str(keys.value(i))?;
            let values: Value = serde_json::from_str(values.value(i))?;
            let keys = keys.as_array().ok_or("JSON_OBJECT keys must be an array")?;
            let values = values
                .as_array()
                .ok_or("JSON_OBJECT values must be an array")?;
            if keys.len() != values.len() {
                return Err("JSON_OBJECT keys and values must have the same length".into());
            }
            let mut map = serde_json::Map::new();
            for (key, value) in keys.iter().zip(values) {
                let key = key
                    .as_str()
                    .ok_or("JSON_OBJECT keys must be non-NULL strings")?;
                map.entry(key.to_owned()).or_insert_with(|| value.clone());
            }
            let object = Value::Object(map).to_string();
            total = total.saturating_add(object.len());
            if total > 64 * 1024 * 1024 {
                return Err("JSON_OBJECT result exceeds size limit".into());
            }
            output.push(Some(object));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
pub(crate) fn install(db: &duckdb::Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Object>("bq_json_object")
}
