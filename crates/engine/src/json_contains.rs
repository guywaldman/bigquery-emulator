use duckdb::{
    arrow::{
        array::{Array, BooleanArray, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use serde_json::{Number, Value};
use std::{error::Error, sync::Arc};

struct JsonContains;

fn integer(n: &Number) -> Option<i128> {
    n.as_i64()
        .map(i128::from)
        .or_else(|| n.as_u64().map(i128::from))
}

fn numbers_equal(a: &Number, b: &Number) -> bool {
    fn equal_integer_float(i: i128, f: Option<f64>) -> bool {
        f.is_some_and(|v| {
            v.is_finite()
                && v.fract() == 0.0
                && v >= i128::MIN as f64
                && v < -(i128::MIN as f64)
                && v as i128 == i
        })
    }
    match (integer(a), integer(b)) {
        (Some(a), Some(b)) => a == b,
        (Some(i), None) => equal_integer_float(i, b.as_f64()),
        (None, Some(i)) => equal_integer_float(i, a.as_f64()),
        (None, None) => a.as_f64() == b.as_f64(),
    }
}

fn contains(a: &Value, b: &Value, top: bool, budget: &mut usize) -> Result<bool, &'static str> {
    *budget = budget
        .checked_sub(1)
        .ok_or("JSON_CONTAINS work limit exceeded")?;
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for (key, value) in b {
                let Some(source) = a.get(key) else {
                    return Ok(false);
                };
                if !contains(source, value, false, budget)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        (Value::Array(a), Value::Array(b)) => {
            for target in b {
                let mut found = false;
                for source in a {
                    if contains(source, target, false, budget)? {
                        found = true;
                        break;
                    }
                }
                if !found {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        (Value::Array(a), b) if top && !b.is_object() => {
            for source in a {
                if contains(source, b, false, budget)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        (Value::Number(a), Value::Number(b)) => Ok(numbers_equal(a, b)),
        (Value::Array(_) | Value::Object(_), _) | (_, Value::Array(_) | Value::Object(_)) => {
            Ok(false)
        }
        _ => Ok(a == b),
    }
}

impl VArrowScalar for JsonContains {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Boolean,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("Invalid JSON")?;
        let b = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("Invalid JSON")?;
        let mut result = Vec::with_capacity(input.num_rows());
        let mut budget = 10_000_000;
        for i in 0..input.num_rows() {
            if a.is_null(i) || b.is_null(i) {
                result.push(None);
                continue;
            }
            if a.value(i).len().saturating_add(b.value(i).len()) > 64 * 1024 * 1024 {
                return Err("JSON input exceeds size limit".into());
            }
            let a: Value = serde_json::from_str(a.value(i))?;
            let b: Value = serde_json::from_str(b.value(i))?;
            result.push(Some(contains(&a, &b, true, &mut budget)?));
        }
        Ok(Arc::new(BooleanArray::from(result)))
    }
}

pub(crate) fn install(db: &duckdb::Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<JsonContains>("bq_json_contains")
}
