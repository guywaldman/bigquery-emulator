use duckdb::{
    Connection,
    arrow::{
        array::{Array, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use num_bigint::{BigInt, Sign};
use std::{error::Error, sync::Arc};

struct Round;
impl VArrowScalar for Round {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Int64, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let places = input
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let modes = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut result = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || places.is_null(i) || modes.is_null(i) {
                result.push(None);
                continue;
            }
            let mode = modes.value(i);
            if !matches!(
                mode,
                "ROUND_HALF_AWAY_FROM_ZERO" | "ROUND_HALF_EVEN" | "TRUNC" | "FLOOR" | "CEIL"
            ) {
                return Err("invalid rounding mode".into());
            }
            let value = values.value(i).parse::<BigInt>()?;
            let places = places.value(i);
            if places >= 38 {
                result.push(Some(value.to_string()));
                continue;
            }
            let power = 38i64.saturating_sub(places);
            if power > 78 {
                result.push(Some("0".into()));
                continue;
            }
            let unit = BigInt::from(10u8).pow(power as u32);
            let mut q = &value / &unit;
            let rem = &value % &unit;
            let abs_rem = if rem.sign() == Sign::Minus {
                -rem.clone()
            } else {
                rem.clone()
            };
            let sign = if value.sign() == Sign::Minus { -1 } else { 1 };
            let away = match mode {
                "FLOOR" => rem.sign() == Sign::Minus,
                "CEIL" => rem.sign() == Sign::Plus,
                "TRUNC" => false,
                "ROUND_HALF_EVEN" => {
                    &abs_rem * 2 > unit || (&abs_rem * 2 == unit && &q % 2 != BigInt::from(0))
                }
                _ => &abs_rem * 2 >= unit,
            };
            if away {
                q += sign;
            }
            result.push(Some((q * unit).to_string()));
        }
        Ok(Arc::new(StringArray::from(result)))
    }
}
pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Round>("bq_big_round")?;
    db.register_scalar_function::<Average>("bq_big_average")
}

struct Average;
impl VArrowScalar for Average {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Int64],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let sums = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let counts = input
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let mut result = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if sums.is_null(i) || counts.is_null(i) || counts.value(i) == 0 {
                result.push(None);
                continue;
            }
            let sum = sums.value(i).parse::<BigInt>()?;
            let count = BigInt::from(counts.value(i));
            let mut q = &sum / &count;
            let rem = &sum % &count;
            let abs_rem = if rem.sign() == Sign::Minus { -rem } else { rem };
            if abs_rem * 2 >= count {
                q += if sum.sign() == Sign::Minus { -1 } else { 1 };
            }
            result.push(Some(q.to_string()));
        }
        Ok(Arc::new(StringArray::from(result)))
    }
}
