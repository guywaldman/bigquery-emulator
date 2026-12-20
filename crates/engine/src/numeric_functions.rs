use duckdb::{
    Connection,
    arrow::{
        array::{Array, Float64Array, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use num_bigint::{BigInt, Sign};
use std::{error::Error, sync::Arc};

struct ArithmeticError;
impl VArrowScalar for ArithmeticError {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Float64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let message = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        if message.is_empty() {
            return Ok(Arc::new(Float64Array::from(Vec::<f64>::new())));
        }
        Err(message.value(0).to_owned().into())
    }
}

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
struct RoundFloat;
impl VArrowScalar for RoundFloat {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Float64, DataType::Int64],
            DataType::Float64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        let places = input
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let mut output = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || places.is_null(i) {
                output.push(None);
                continue;
            }
            let value = values.value(i);
            let digits = places.value(i);
            if !value.is_finite() || value == 0.0 || digits > 323 {
                output.push(Some(value));
                continue;
            }
            if digits < -308 {
                output.push(Some(0.0_f64.copysign(value)));
                continue;
            }
            if digits < 0 {
                let factor = 10.0_f64.powf((-digits) as f64);
                let scaled = value / factor;
                let error = (-scaled).mul_add(factor, value);
                let rounded = if scaled.fract().abs() == 0.5 && error * scaled.signum() < 0.0 {
                    scaled.trunc()
                } else {
                    scaled.round()
                };
                let result = rounded * factor;
                if !result.is_finite() {
                    return Err("ROUND result out of range".into());
                }
                output.push(Some(result));
                continue;
            }
            let factor = 10.0_f64.powf(digits.min(308) as f64);
            let extra = 10.0_f64.powi((digits - digits.min(308)) as i32);
            let intermediate = value * factor;
            let scaled = intermediate * extra;
            if !scaled.is_finite() {
                output.push(Some(value));
                continue;
            }
            let error =
                intermediate.mul_add(extra, -scaled) + value.mul_add(factor, -intermediate) * extra;
            let rounded = if scaled.fract().abs() == 0.5 && error * scaled.signum() < 0.0 {
                scaled.trunc()
            } else {
                scaled.round()
            };
            let result = (rounded / extra) / factor;
            if !result.is_finite() {
                return Err("ROUND result out of range".into());
            }
            output.push(Some(result));
        }
        Ok(Arc::new(Float64Array::from(output)))
    }
}

struct ScalarSec;
struct ScalarCsc;
struct ScalarSech;
struct ScalarCsch;
struct ScalarCoth;
struct ScalarCot;
fn reciprocal_trig(
    input: RecordBatch,
    function: fn(f64) -> f64,
    name: &str,
) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let values = input
        .column(0)
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap();
    let mut out = Vec::with_capacity(values.len());
    for i in 0..values.len() {
        if values.is_null(i) {
            out.push(None);
            continue;
        }
        let value = values.value(i);
        let divisor = function(value);
        if divisor == 0.0 {
            return Err(format!("{name} domain error").into());
        }
        out.push(Some(1.0 / divisor));
    }
    Ok(Arc::new(Float64Array::from(out)))
}
macro_rules! reciprocal_trig_impl {
    ($name:ident, $method:ident, $label:literal) => {
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Float64],
                    DataType::Float64,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                reciprocal_trig(input, f64::$method, $label)
            }
        }
    };
}
reciprocal_trig_impl!(ScalarSec, cos, "SEC");
reciprocal_trig_impl!(ScalarCsc, sin, "CSC");
reciprocal_trig_impl!(ScalarSech, cosh, "SECH");
reciprocal_trig_impl!(ScalarCsch, sinh, "CSCH");
reciprocal_trig_impl!(ScalarCoth, tanh, "COTH");
reciprocal_trig_impl!(ScalarCot, tan, "COT");

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<ArithmeticError>("bq_arithmetic_error")?;
    db.register_scalar_function::<RoundFloat>("bq_round_float")?;
    db.register_scalar_function::<ScalarSec>("bq_scalar_sec")?;
    db.register_scalar_function::<ScalarCsc>("bq_scalar_csc")?;
    db.register_scalar_function::<ScalarSech>("bq_scalar_sech")?;
    db.register_scalar_function::<ScalarCsch>("bq_scalar_csch")?;
    db.register_scalar_function::<ScalarCoth>("bq_scalar_coth")?;
    db.register_scalar_function::<ScalarCot>("bq_scalar_cot")?;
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
