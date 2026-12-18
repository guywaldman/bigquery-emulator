use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, Float64Array, Int64Array, ListArray, RecordBatch, StringArray,
            builder::{Float64Builder, ListBuilder, StringBuilder},
        },
        buffer::{NullBuffer, OffsetBuffer},
        datatypes::{DataType, Field},
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use num_bigint::BigInt;
use std::{error::Error, str::FromStr, sync::Arc};

const MAX_ITEMS: usize = 1_048_576;
const MAX_BATCH_ITEMS: usize = 2_097_152;
const MAX_BATCH_BYTES: usize = 128 * 1024 * 1024;
struct IntegerArray;
struct FloatArray;
struct DecimalArray;

impl VArrowScalar for IntegerArray {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Int64; 3],
            DataType::List(Arc::new(Field::new("item", DataType::Int64, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let arrays: Vec<_> = input
            .columns()
            .iter()
            .map(|a| a.as_any().downcast_ref::<Int64Array>().unwrap())
            .collect();
        let mut total = 0usize;
        let mut ranges = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if arrays.iter().any(|a| a.is_null(i)) {
                ranges.push(None);
                continue;
            }
            let (start, end, step) = (
                i128::from(arrays[0].value(i)),
                i128::from(arrays[1].value(i)),
                i128::from(arrays[2].value(i)),
            );
            if step == 0 {
                return Err("Sequence step cannot be 0".into());
            }
            let count = if (start < end && step < 0) || (start > end && step > 0) {
                0
            } else {
                ((end - start).abs() / step.abs()) + 1
            };
            if count > MAX_ITEMS as i128 {
                return Err("Generated array exceeds size limit".into());
            }
            total = total.saturating_add(count as usize);
            if total > MAX_BATCH_ITEMS {
                return Err("Generated arrays exceed batch size limit".into());
            }
            ranges.push(Some((start, step, count as usize)));
        }
        let mut values = Vec::with_capacity(total);
        let mut offsets = Vec::with_capacity(ranges.len() + 1);
        let mut valid = Vec::with_capacity(ranges.len());
        offsets.push(0i32);
        for range in ranges {
            if let Some((start, step, count)) = range {
                let mut value = start as i64;
                for _ in 0..count {
                    values.push(value);
                    value = value.wrapping_add(step as i64);
                }
                valid.push(true);
            } else {
                valid.push(false);
            }
            offsets.push(values.len() as i32);
        }
        Ok(Arc::new(ListArray::new(
            Arc::new(Field::new("item", DataType::Int64, true)),
            OffsetBuffer::new(offsets.into()),
            Arc::new(Int64Array::from(values)),
            Some(NullBuffer::from(valid)),
        )))
    }
}

impl VArrowScalar for FloatArray {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Float64; 3],
            DataType::List(Arc::new(Field::new("item", DataType::Float64, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let arrays: Vec<_> = input
            .columns()
            .iter()
            .map(|a| a.as_any().downcast_ref::<Float64Array>().unwrap())
            .collect();
        let mut out = ListBuilder::new(Float64Builder::new());
        let mut total = 0usize;
        for i in 0..input.num_rows() {
            if arrays.iter().any(|a| a.is_null(i)) {
                out.append(false);
                continue;
            }
            let (start, end, step) = (arrays[0].value(i), arrays[1].value(i), arrays[2].value(i));
            if step == 0.0 {
                return Err("Sequence step cannot be 0".into());
            }
            if start.is_nan() || end.is_nan() || step.is_nan() {
                return Err("Sequence arguments cannot be NaN".into());
            }
            if step.is_infinite() {
                return Err("Sequence step cannot be infinite".into());
            }
            if (start < end && step < 0.0) || (start > end && step > 0.0) {
                out.append(true);
                continue;
            }
            if start == end {
                total += 1;
                if total > MAX_BATCH_ITEMS {
                    return Err("Generated arrays exceed batch size limit".into());
                }
                out.values().append_value(start);
                out.append(true);
                continue;
            }
            let mut value = start;
            let mut count = 0usize;
            while if start < end {
                value <= end
            } else {
                value >= end
            } {
                if count >= MAX_ITEMS {
                    return Err("Generated array exceeds size limit".into());
                }
                total += 1;
                if total > MAX_BATCH_ITEMS {
                    return Err("Generated arrays exceed batch size limit".into());
                }
                out.values().append_value(value);
                count += 1;
                let product = count as f64 * step;
                if !product.is_finite() {
                    break;
                }
                let next = start + product;
                if !next.is_finite() && start.is_finite() {
                    break;
                }
                value = next;
            }
            out.append(true);
        }
        Ok(Arc::new(out.finish()))
    }
}

impl VArrowScalar for DecimalArray {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8; 3],
            DataType::List(Arc::new(Field::new("item", DataType::Utf8, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let arrays: Vec<_> = input
            .columns()
            .iter()
            .map(|a| a.as_any().downcast_ref::<StringArray>().unwrap())
            .collect();
        let mut out = ListBuilder::new(StringBuilder::new());
        let mut total = 0usize;
        let mut bytes = 0usize;
        for i in 0..input.num_rows() {
            if arrays.iter().any(|a| a.is_null(i)) {
                out.append(false);
                continue;
            }
            let mut value =
                BigInt::from_str(arrays[0].value(i)).map_err(|_| "Invalid numeric sequence")?;
            let end =
                BigInt::from_str(arrays[1].value(i)).map_err(|_| "Invalid numeric sequence")?;
            let step =
                BigInt::from_str(arrays[2].value(i)).map_err(|_| "Invalid numeric sequence")?;
            let zero = BigInt::from(0);
            if step == zero {
                return Err("Sequence step cannot be 0".into());
            }
            let positive = step > zero;
            let mut count = 0usize;
            while if positive { value <= end } else { value >= end } {
                if count >= MAX_ITEMS {
                    return Err("Generated array exceeds size limit".into());
                }
                let text = value.to_string();
                total += 1;
                bytes = bytes.saturating_add(text.len());
                if total > MAX_BATCH_ITEMS || bytes > MAX_BATCH_BYTES {
                    return Err("Generated arrays exceed batch size limit".into());
                }
                out.values().append_value(text);
                count += 1;
                value += &step;
            }
            out.append(true);
        }
        Ok(Arc::new(out.finish()))
    }
}

pub(crate) fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<IntegerArray>("bq_generate_integer_array")?;
    db.register_scalar_function::<FloatArray>("bq_generate_float_array")?;
    db.register_scalar_function::<DecimalArray>("bq_generate_decimal_array")?;
    db.execute_batch(include_str!("generate_array.sql"))?;
    let types = [
        "BIGINT",
        "DECIMAL(38,9)",
        "DOUBLE",
        "STRUCT(__bq_bignumeric VARCHAR)",
    ];
    let mut overloads = Vec::new();
    for count in [2, 3] {
        for a in 0..4 {
            for b in 0..4 {
                for c in 0..if count == 3 { 4 } else { 1 } {
                    let kinds = if count == 3 {
                        vec![a, b, c]
                    } else {
                        vec![a, b]
                    };
                    let args = kinds
                        .iter()
                        .enumerate()
                        .map(|(i, k)| format!("{} {}", ["a", "b", "c"][i], types[*k]))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let class = if kinds.contains(&2) {
                        2
                    } else if kinds.contains(&3) {
                        3
                    } else if kinds.contains(&1) {
                        1
                    } else {
                        0
                    };
                    let mut values = kinds
                        .iter()
                        .enumerate()
                        .map(|(i, k)| {
                            let name = ["a", "b", "c"][i];
                            if class == 2 && *k == 3 {
                                format!("CAST({name}.__bq_bignumeric AS DOUBLE)")
                            } else if class == 1 || class == 3 {
                                if *k == 3 {
                                    format!("bq_big_scaled({name}.__bq_bignumeric)")
                                } else {
                                    format!("bq_big_scaled(CAST({name} AS VARCHAR))")
                                }
                            } else {
                                name.to_owned()
                            }
                        })
                        .collect::<Vec<_>>();
                    if count == 2 {
                        values.push(if class == 1 || class == 3 {
                            "bq_big_scaled('1')".into()
                        } else {
                            "1".into()
                        });
                    }
                    let helper = ["integer", "numeric", "float", "big"][class];
                    overloads.push(format!(
                        "({args}) AS bq_internal.generate_array_{helper}({})",
                        values.join(", ")
                    ));
                }
            }
        }
    }
    db.execute_batch(&format!(
        "CREATE OR REPLACE MACRO bq_internal.generate_array {}",
        overloads.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn raw_unnest_binding() {
        let engine = crate::Engine::open(None).unwrap();
        let db = engine.lock().unwrap();
        let mut stmt = db.prepare("SELECT x FROM UNNEST(bq_internal.generate_array(CAST(0 AS BIGINT), CAST(2 AS BIGINT))) x(x)").unwrap();
        let mut rows = stmt.query([]).unwrap();
        while rows.next().unwrap().is_some() {}
    }
}
