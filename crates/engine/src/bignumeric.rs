use std::{error::Error, sync::Arc};

use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, BooleanArray, Float64Array, Int64Array, ListArray, RecordBatch, StringArray,
            StructArray,
        },
        datatypes::{DataType, Field, Fields},
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use num_bigint::{BigInt, Sign};

struct Arithmetic;
struct NumericSquare;
struct Angle;
impl VArrowScalar for Angle {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Boolean, DataType::Boolean],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let degrees = input
            .column(1)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let numeric = input
            .column(2)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        // Keep guard digits before rounding to the output scale.
        let pi = BigInt::parse_bytes(b"3141592653589793238462643383279502884197169399375105820974944592307816406286208998628034825342117067982148086513282306647093844609550582231725359408128481117450284102701938521105559", 10).unwrap();
        let scale = BigInt::from(10u8).pow(180);
        let mut out = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || degrees.is_null(i) || numeric.is_null(i) {
                out.push(None);
                continue;
            }
            let n = parse_scaled(values.value(i), false).ok_or("invalid numeric value")?;
            let (numerator, denominator) = if degrees.value(i) {
                (n * 180 * &scale, pi.clone())
            } else {
                (n * &pi, BigInt::from(180) * &scale)
            };
            let unit = if numeric.value(i) {
                BigInt::from(10u8).pow(29)
            } else {
                BigInt::from(1)
            };
            let result = rounded(numerator, &(denominator * &unit)) * unit;
            out.push(Some(result.to_string()));
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}
impl VArrowScalar for NumericSquare {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) {
                output.push(None);
                continue;
            }
            let value = parse_scaled(values.value(i), false).ok_or("Invalid numeric input")?;
            output.push(Some((&value * &value).to_string()));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
struct NumericProduct;
impl VArrowScalar for NumericProduct {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8; 2],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let b = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if a.is_null(i) || b.is_null(i) {
                output.push(None);
            } else {
                let a: BigInt = a.value(i).parse()?;
                let b: BigInt = b.value(i).parse()?;
                output.push(Some((a * b).to_string()));
            }
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

struct NumericBinaryStats;
impl VArrowScalar for NumericBinaryStats {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Int64,
                DataType::Utf8,
            ],
            DataType::Float64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values: Vec<_> = (0..5)
            .map(|i| {
                input
                    .column(i)
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .unwrap()
            })
            .collect();
        let counts = input
            .column(5)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let modes = input
            .column(6)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if counts.is_null(i) || modes.is_null(i) || values.iter().any(|v| v.is_null(i)) {
                output.push(None);
                continue;
            }
            let count = counts.value(i);
            let mode = modes.value(i);
            if count == 0 || (count < 2 && mode != "pop") {
                output.push(None);
                continue;
            }
            let parsed: Vec<BigInt> = values
                .iter()
                .map(|v| v.value(i).parse())
                .collect::<Result<_, _>>()?;
            let [sx, sy, sxx, syy, sxy] = &parsed[..] else {
                unreachable!()
            };
            let n = BigInt::from(count);
            let cross = &n * sxy - sx * sy;
            let cross = cross.to_string().parse::<f64>()?;
            let result = if mode == "corr" {
                let dx = (&n * sxx - sx * sx).to_string().parse::<f64>()?;
                let dy = (&n * syy - sy * sy).to_string().parse::<f64>()?;
                if dx == 0.0 || dy == 0.0 {
                    f64::NAN
                } else {
                    cross / dx.sqrt() / dy.sqrt()
                }
            } else {
                let denominator = if mode == "samp" { count - 1 } else { count };
                cross / count as f64 / denominator as f64 / 1e76
            };
            output.push(Some(result));
        }
        Ok(Arc::new(Float64Array::from(output)))
    }
}

struct NumericVariance;
impl VArrowScalar for NumericVariance {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Int64],
            DataType::Float64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let sum = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let squares = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let counts = input
            .column(2)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let mut output = Vec::with_capacity(sum.len());
        for i in 0..sum.len() {
            if sum.is_null(i) || squares.is_null(i) || counts.is_null(i) || counts.value(i) == 0 {
                output.push(None);
                continue;
            }
            let sum: BigInt = sum.value(i).parse()?;
            let squares: BigInt = squares.value(i).parse()?;
            let n = BigInt::from(counts.value(i));
            let numerator = &n * squares - &sum * &sum;
            let denominator = &n * &n * BigInt::from(10u8).pow(76);
            output.push(Some(
                numerator.to_string().parse::<f64>()? / denominator.to_string().parse::<f64>()?,
            ));
        }
        Ok(Arc::new(Float64Array::from(output)))
    }
}
struct BigPercentileIndex;
impl VArrowScalar for BigPercentileIndex {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Int64],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let quantiles = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let lengths = input
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let scale = BigInt::from(10u8).pow(38);
        let mut result = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if quantiles.is_null(i) {
                result.push(None);
                continue;
            }
            let q = parse_scaled(quantiles.value(i), false).ok_or("invalid percentile")?;
            if q < BigInt::from(0) || q > scale {
                return Err("invalid percentile".into());
            }
            if lengths.is_null(i) || lengths.value(i) == 0 {
                result.push(None);
                continue;
            }
            let rank = q * lengths.value(i);
            let rounded = (&rank + &scale - 1u8) / &scale;
            let index: i64 = rounded.to_string().parse()?;
            result.push(Some(index.max(1)));
        }
        Ok(Arc::new(Int64Array::from(result)))
    }
}
struct BigPercentile;
impl VArrowScalar for BigPercentile {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::List(Arc::new(Field::new("item", DataType::Utf8, true))),
                DataType::Utf8,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let lists = input
            .column(0)
            .as_any()
            .downcast_ref::<ListArray>()
            .unwrap();
        let quantiles = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let scale = BigInt::from(10u8).pow(38);
        let max = (BigInt::from(1u8) << 255usize) - 1;
        let min = -(BigInt::from(1u8) << 255usize);
        let mut output = Vec::with_capacity(lists.len());
        for row in 0..lists.len() {
            if lists.is_null(row) || quantiles.is_null(row) {
                output.push(None);
                continue;
            }
            let q = parse_scaled(quantiles.value(row), false).ok_or("invalid percentile")?;
            if q < BigInt::from(0) || q > scale {
                return Err("invalid percentile".into());
            }
            let array = lists.value(row);
            let values = array
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or("invalid percentile input")?;
            if values.is_empty() {
                output.push(None);
                continue;
            }
            let rank = q * BigInt::from(values.len() - 1);
            let index: usize = (&rank / &scale).to_string().parse()?;
            let fraction = &rank % &scale;
            let next = if fraction == BigInt::from(0) {
                index
            } else {
                index + 1
            };
            let parse = |i| -> Result<Option<BigInt>, Box<dyn Error>> {
                if values.is_null(i) {
                    Ok(None)
                } else {
                    Ok(Some(
                        parse_scaled(values.value(i), false).ok_or("invalid BIGNUMERIC")?,
                    ))
                }
            };
            let value = match (parse(index)?, parse(next)?) {
                (None, None) => None,
                (Some(value), None) | (None, Some(value)) => Some(value),
                (Some(a), Some(b)) => {
                    Some(rounded(a * (&scale - &fraction) + b * &fraction, &scale))
                }
            };
            output.push(value.map(|v| format_scaled(&v, &min, &max)).transpose()?);
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

struct NumericArithmetic;
struct NumericInterpolate;
impl VArrowScalar for NumericInterpolate {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8; 3],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let columns: Vec<_> = input
            .columns()
            .iter()
            .map(|c| c.as_any().downcast_ref::<StringArray>().unwrap())
            .collect();
        let scale = BigInt::from(10u8).pow(9);
        let parse_scale = BigInt::from(10u8).pow(29);
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if columns.iter().any(|c| c.is_null(i)) {
                output.push(None);
                continue;
            }
            let parse = |column: &StringArray| -> Result<BigInt, Box<dyn Error>> {
                Ok(parse_scaled(column.value(i), true).ok_or("invalid NUMERIC")? / &parse_scale)
            };
            let a = parse(columns[0])?;
            let b = parse(columns[1])?;
            let fraction = parse(columns[2])?;
            let result = rounded(a * (&scale - &fraction) + b * fraction, &scale);
            let sign = if result.sign() == Sign::Minus {
                "-"
            } else {
                ""
            };
            let digits = result.to_string();
            let padded = format!("{:0>10}", digits.trim_start_matches('-'));
            let split = padded.len() - 9;
            output.push(Some(format!(
                "{sign}{}.{}",
                &padded[..split],
                &padded[split..]
            )));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
impl VArrowScalar for NumericArithmetic {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8; 3],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let b = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let op = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let scale = BigInt::from(10u8).pow(9);
        let parse_scale = BigInt::from(10u8).pow(29);
        let limit = BigInt::from(10u8).pow(38);
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if a.is_null(i) || b.is_null(i) || op.is_null(i) {
                out.push(None);
                continue;
            }
            let a = parse_scaled(a.value(i), true).ok_or("invalid NUMERIC")? / &parse_scale;
            let b = parse_scaled(b.value(i), true).ok_or("invalid NUMERIC")? / &parse_scale;
            let (safe, operation) = op
                .value(i)
                .strip_prefix("safe_")
                .map_or((false, op.value(i)), |op| (true, op));
            if operation == "divide" && b == BigInt::from(0) {
                if safe {
                    out.push(None);
                    continue;
                }
                return Err("division by zero".into());
            }
            let value = match operation {
                "multiply" => rounded(a * b, &scale),
                "divide" => rounded(a * &scale, &b),
                _ => return Err("invalid NUMERIC operation".into()),
            };
            if value <= -&limit || value >= limit {
                if safe {
                    out.push(None);
                    continue;
                }
                return Err("NUMERIC overflow".into());
            }
            let sign = if value.sign() == Sign::Minus { "-" } else { "" };
            let digits = value.to_string();
            let digits = digits.trim_start_matches('-');
            let padded = format!("{digits:0>10}");
            let split = padded.len() - 9;
            out.push(Some(format!(
                "{sign}{}.{}",
                &padded[..split],
                &padded[split..]
            )));
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}

impl VArrowScalar for Arithmetic {
    type State = ();

    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8; 3],
            DataType::Struct(result_fields()),
        )]
    }

    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let b = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let op = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let scale = BigInt::from(10u8).pow(38);
        let max = (BigInt::from(1u8) << 255usize) - 1;
        let min = -(BigInt::from(1u8) << 255usize);
        let mut result = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if a.is_null(i) || b.is_null(i) || op.is_null(i) {
                result.push(None);
                continue;
            }
            let a = parse_scaled(a.value(i), false).ok_or("invalid BIGNUMERIC")?;
            let b = parse_scaled(b.value(i), false).ok_or("invalid BIGNUMERIC")?;
            let operation = op.value(i);
            let (safe, operation) = operation
                .strip_prefix("safe_")
                .map_or((false, operation), |op| (true, op));
            if matches!(operation, "divide" | "div" | "mod") && b == BigInt::from(0) {
                if safe {
                    result.push(None);
                    continue;
                }
                return Err("division by zero".into());
            }
            let value = match operation {
                "add" => a + b,
                "subtract" => a - b,
                "multiply" => rounded(a * b, &scale),
                "divide" => rounded(a * &scale, &b),
                "mod" => a % b,
                "div" => (a / b) * &scale,
                _ => return Err("invalid arithmetic operation".into()),
            };
            if safe && (value > max || value < min) {
                result.push(None);
            } else {
                result.push(Some(format_scaled(&value, &min, &max)?));
            }
        }
        Ok(struct_array(result))
    }
}

fn rounded(n: BigInt, d: &BigInt) -> BigInt {
    let q = &n / d;
    let r = &n % d;
    let abs = |v: BigInt| if v.sign() == Sign::Minus { -v } else { v };
    if abs(r) * 2 >= abs(d.clone()) {
        if n.sign() == d.sign() { q + 1 } else { q - 1 }
    } else {
        q
    }
}

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Angle>("bq_numeric_angle")?;
    db.register_scalar_function::<NumericSquare>("bq_numeric_square")?;
    db.register_scalar_function::<NumericProduct>("bq_numeric_product")?;
    db.register_scalar_function::<NumericBinaryStats>("bq_numeric_binary_stats")?;
    db.register_scalar_function::<NumericVariance>("bq_numeric_variance")?;
    db.register_scalar_function::<NumericArithmetic>("bq_numeric_arithmetic")?;
    db.register_scalar_function::<NumericInterpolate>("bq_numeric_interpolate")?;
    db.register_scalar_function::<BigPercentile>("bq_big_percentile")?;
    db.register_scalar_function::<BigPercentileIndex>("bq_big_percentile_index")?;
    db.register_scalar_function::<Arithmetic>("bq_big_arithmetic")?;
    db.register_scalar_function::<Cast>("bq_big_cast")?;
    db.register_scalar_function::<Scaled>("bq_big_scaled")?;
    db.register_scalar_function::<Format>("bq_big_result")
}

struct Cast;
impl VArrowScalar for Cast {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Boolean,
                DataType::Boolean,
                DataType::Boolean,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        use duckdb::arrow::array::BooleanArray;
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let safe = input
            .column(1)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let parse = input
            .column(2)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let numeric = input
            .column(3)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || safe.is_null(i) {
                out.push(None);
                continue;
            }
            let normalized = if parse.value(i) {
                normalize_parse(values.value(i))
            } else {
                Some(values.value(i).to_owned())
            };
            match normalized
                .as_deref()
                .and_then(|v| parse_scaled(v, numeric.value(i)))
            {
                Some(v) => out.push(Some(v.to_string())),
                None if safe.value(i) => out.push(None),
                None => return Err("invalid or overflowing BIGNUMERIC".into()),
            }
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}

pub(crate) fn parse_scaled(value: &str, numeric: bool) -> Option<BigInt> {
    let value = value.trim();
    let (negative, value) = match value.as_bytes().first() {
        Some(b'-') => (true, &value[1..]),
        Some(b'+') => (false, &value[1..]),
        _ => (false, value),
    };
    let (mantissa, exponent) = match value.find(['e', 'E']) {
        Some(i) => (&value[..i], value[i + 1..].parse::<i64>().ok()?),
        None => (value, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(BigInt::from(0));
    }
    let power = (if numeric { 9i64 } else { 38i64 })
        .checked_add(exponent)?
        .checked_sub(fraction.len().try_into().ok()?)?;
    let kept = (digits.len() as i64).checked_add(power)?;
    if kept > 77 {
        return None;
    }
    let mut value = if power >= 0 {
        digits.parse::<BigInt>().ok()? * BigInt::from(10u8).pow(power as u32)
    } else if kept < 0 {
        BigInt::from(0)
    } else {
        let kept = kept as usize;
        let mut n = if kept == 0 {
            BigInt::from(0)
        } else {
            digits[..kept].parse::<BigInt>().ok()?
        };
        if digits.as_bytes()[kept] >= b'5' {
            n += 1;
        }
        n
    };
    if negative {
        value = -value;
    }
    if numeric {
        let limit = BigInt::from(10u8).pow(38);
        if value <= -&limit || value >= limit {
            return None;
        }
        return Some(value * BigInt::from(10u8).pow(29));
    }
    let max = (BigInt::from(1u8) << 255usize) - 1;
    let min = -(BigInt::from(1u8) << 255usize);
    (value >= min && value <= max).then_some(value)
}

fn normalize_parse(value: &str) -> Option<String> {
    let value = value.trim();
    let (sign, number) = if value.starts_with(['+', '-']) {
        (&value[..1], value[1..].trim_start())
    } else if value.ends_with(['+', '-']) {
        (
            &value[value.len() - 1..],
            value[..value.len() - 1].trim_end(),
        )
    } else {
        ("", value)
    };
    let whole_end = number.find(['.', 'e', 'E']).unwrap_or(number.len());
    let whole = &number[..whole_end];
    if number.starts_with(['+', '-'])
        || whole.contains(',') && !whole.bytes().any(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(format!(
        "{sign}{}{}",
        whole.replace(',', ""),
        &number[whole_end..]
    ))
}

struct Scaled;
impl VArrowScalar for Scaled {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut out = Vec::with_capacity(values.len());
        for value in values.iter() {
            out.push(match value {
                Some(v) => Some(
                    parse_scaled(v, false)
                        .ok_or("invalid BIGNUMERIC")?
                        .to_string(),
                ),
                None => None,
            });
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}

fn result_fields() -> Fields {
    vec![Arc::new(Field::new(
        "__bq_bignumeric",
        DataType::Utf8,
        true,
    ))]
    .into()
}
pub(crate) fn parameterized(value: &str, precision: u32, scale: u32) -> crate::Result<String> {
    let invalid = || crate::Error::Invalid("BIGNUMERIC value is out of range".into());
    if scale > 38 || precision < scale.max(1) || precision > scale + 38 {
        return Err(invalid());
    }
    let value = parse_scaled(value, false).ok_or_else(invalid)?;
    let unit = BigInt::from(10u8).pow(38 - scale);
    let rounded = rounded(value, &unit);
    let limit = BigInt::from(10u8).pow(precision);
    if rounded <= -&limit || rounded >= limit {
        return Err(invalid());
    }
    let scaled = rounded * unit;
    let max = (BigInt::from(1u8) << 255usize) - 1;
    let min = -(BigInt::from(1u8) << 255usize);
    format_scaled(&scaled, &min, &max).map_err(|_| invalid())
}

fn format_scaled(n: &BigInt, min: &BigInt, max: &BigInt) -> Result<String, Box<dyn Error>> {
    if n < min || n > max {
        return Err("BIGNUMERIC overflow".into());
    }
    let negative = n.sign() == Sign::Minus;
    let digits = n.to_string();
    let digits = format!("{:0>39}", digits.trim_start_matches('-'));
    let split = digits.len() - 38;
    let fraction = digits[split..].trim_end_matches('0');
    let sign = if negative { "-" } else { "" };
    Ok(if fraction.is_empty() {
        format!("{sign}{}", &digits[..split])
    } else {
        format!("{sign}{}.{fraction}", &digits[..split])
    })
}

fn struct_array(values: Vec<Option<String>>) -> Arc<dyn Array> {
    let values = StringArray::from(values);
    let nulls = values.nulls().cloned();
    Arc::new(StructArray::new(
        result_fields(),
        vec![Arc::new(values)],
        nulls,
    ))
}

struct Format;
impl VArrowScalar for Format {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Struct(result_fields()),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let min = -(BigInt::from(1u8) << 255usize);
        let max = (BigInt::from(1u8) << 255usize) - 1;
        let out = values
            .iter()
            .map(|value| {
                value
                    .map(|v| format_scaled(&v.parse::<BigInt>()?, &min, &max))
                    .transpose()
            })
            .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
        Ok(struct_array(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parse_long_fraction_and_invalid_syntax() {
        let long = format!("0.{}5{}", "0".repeat(38), "9".repeat(100_000));
        assert_eq!(parse_scaled(&long, false), Some(BigInt::from(1)));
        for invalid in [
            "1 2", "1 e2", ",,,.123", "1.2,3", "1e,2", "1+2", "1e", "--1",
        ] {
            assert!(
                normalize_parse(invalid)
                    .and_then(|s| parse_scaled(&s, false))
                    .is_none(),
                "{invalid}"
            );
        }
    }

    proptest! {
        #[test]
        fn rounding_matches_integer_reference(n in -1_000_000i64..1_000_000, d in 1i64..10_000) {
            let magnitude = (n.unsigned_abs() + d as u64 / 2) / d as u64;
            let expected = if n < 0 { -(magnitude as i64) } else { magnitude as i64 };
            prop_assert_eq!(rounded(BigInt::from(n), &BigInt::from(d)), BigInt::from(expected));
            prop_assert_eq!(rounded(BigInt::from(n), &BigInt::from(-d)), BigInt::from(-expected));
        }
    }
}
