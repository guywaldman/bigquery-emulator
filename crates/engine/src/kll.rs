use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, BinaryArray, Float64Array, Int64Array, RecordBatch,
            builder::{Float64Builder, Int64Builder, ListBuilder},
        },
        datatypes::{DataType, Field},
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};
use zetasketch::kll::{KllSketch, KllValue};

enum Sketch {
    Native(KllSketch),
    Local(crate::kll_local::LocalSketch),
}

impl Sketch {
    fn point(&self, phi: f64) -> Result<KllValue, Box<dyn Error>> {
        match self {
            Self::Native(s) => s.point(phi).map_err(|_| "invalid KLL quantile".into()),
            Self::Local(s) => {
                let value = s.point(phi)?;
                Ok(if s.floating() {
                    KllValue::Float64(crate::kll_local::key_float(value))
                } else {
                    KllValue::Int64(value)
                })
            }
        }
    }
    fn quantiles(&self, count: usize) -> Result<Vec<KllValue>, Box<dyn Error>> {
        match self {
            Self::Native(s) => s
                .quantiles(count)
                .map_err(|_| "invalid KLL quantile count".into()),
            Self::Local(s) => Ok(s
                .quantiles(count)?
                .into_iter()
                .map(|value| {
                    if s.floating() {
                        KllValue::Float64(crate::kll_local::key_float(value))
                    } else {
                        KllValue::Int64(value)
                    }
                })
                .collect()),
        }
    }
}

fn protobuf_varint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..70).step_by(7) {
        let byte = *bytes.get(*pos)?;
        *pos += 1;
        if shift == 63 && byte > 1 {
            return None;
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn protobuf_field<'a>(bytes: &'a [u8], pos: &mut usize) -> Option<(u64, Option<&'a [u8]>)> {
    let tag = protobuf_varint(bytes, pos)?;
    let payload = match tag & 7 {
        0 => {
            protobuf_varint(bytes, pos)?;
            None
        }
        1 => {
            *pos = pos.checked_add(8)?;
            None
        }
        2 => {
            let length = usize::try_from(protobuf_varint(bytes, pos)?).ok()?;
            let end = pos.checked_add(length)?;
            let value = bytes.get(*pos..end)?;
            *pos = end;
            Some(value)
        }
        5 => {
            *pos = pos.checked_add(4)?;
            None
        }
        _ => return None,
    };
    if *pos > bytes.len() || tag >> 3 == 0 {
        return None;
    }
    Some((tag, payload))
}

fn bounded_native_levels(bytes: &[u8]) -> Result<(), &'static str> {
    let mut outer = 0;
    let mut levels = 0usize;
    while outer < bytes.len() {
        let (tag, payload) = protobuf_field(bytes, &mut outer).ok_or("invalid KLL sketch")?;
        if tag == (113 << 3 | 2) {
            let state = payload.ok_or("invalid KLL sketch")?;
            let mut pos = 0;
            while pos < state.len() {
                let (tag, _) = protobuf_field(state, &mut pos).ok_or("invalid KLL sketch")?;
                if tag == (5 << 3 | 2) {
                    levels += 1;
                    if levels > 63 {
                        return Err("KLL sketch has too many levels");
                    }
                }
            }
        }
    }
    Ok(())
}

fn decode(bytes: &[u8], floating: bool) -> Result<Sketch, Box<dyn Error>> {
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("KLL sketch exceeds size limit".into());
    }
    if bytes.starts_with(crate::kll_local::TAG) {
        let sketch = crate::kll_local::LocalSketch::decode(bytes)?;
        if sketch.floating() != floating {
            return Err("KLL sketch type does not match function".into());
        }
        return Ok(Sketch::Local(sketch));
    }
    bounded_native_levels(bytes)?;
    let sketch = KllSketch::from_bytes(bytes).map_err(|_| "invalid KLL sketch")?;
    if matches!(sketch.min(), KllValue::Float64(_)) != floating {
        return Err("KLL sketch type does not match function".into());
    }
    Ok(Sketch::Native(sketch))
}

macro_rules! point {
    ($name:ident, $array:ty, $variant:ident, $ty:expr, $floating:expr) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Binary, DataType::Float64],
                    $ty,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                let sketches = input
                    .column(0)
                    .as_any()
                    .downcast_ref::<BinaryArray>()
                    .unwrap();
                let phis = input
                    .column(1)
                    .as_any()
                    .downcast_ref::<Float64Array>()
                    .unwrap();
                let mut values = Vec::with_capacity(input.num_rows());
                let mut bytes = 0usize;
                for i in 0..input.num_rows() {
                    if sketches.is_null(i) || phis.is_null(i) {
                        values.push(None);
                        continue;
                    }
                    bytes = bytes.saturating_add(sketches.value(i).len());
                    if bytes > 256 * 1024 * 1024 {
                        return Err("KLL extraction exceeds work limit".into());
                    }
                    let sketch = decode(sketches.value(i), $floating)?;
                    let KllValue::$variant(value) = sketch
                        .point(phis.value(i))
                        .map_err(|_| "invalid KLL quantile")?
                    else {
                        return Err("KLL sketch type does not match function".into());
                    };
                    values.push(Some(value));
                }
                Ok(Arc::new(<$array>::from(values)))
            }
        }
    };
}

macro_rules! quantiles {
    ($name:ident, $builder:ty, $variant:ident, $ty:expr, $floating:expr) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Binary, DataType::Int64],
                    DataType::List(Arc::new(Field::new("item", $ty, true))),
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                let sketches = input
                    .column(0)
                    .as_any()
                    .downcast_ref::<BinaryArray>()
                    .unwrap();
                let numbers = input
                    .column(1)
                    .as_any()
                    .downcast_ref::<Int64Array>()
                    .unwrap();
                let mut output = ListBuilder::new(<$builder>::new());
                let mut total = 0usize;
                let mut work = 0usize;
                for i in 0..input.num_rows() {
                    if sketches.is_null(i) || numbers.is_null(i) {
                        output.append(false);
                        continue;
                    }
                    let q = numbers.value(i);
                    if !(1..=100_000).contains(&q) {
                        return Err("invalid KLL quantile count".into());
                    }
                    let q = q as usize;
                    total = total.saturating_add(q + 1);
                    work = work.saturating_add(q.saturating_mul(sketches.value(i).len()));
                    if total > 1_000_000 || work > 16_000_000 {
                        return Err("KLL extraction exceeds work limit".into());
                    }
                    let sketch = decode(sketches.value(i), $floating)?;
                    for item in sketch
                        .quantiles(q)
                        .map_err(|_| "invalid KLL quantile count")?
                    {
                        let KllValue::$variant(value) = item else {
                            return Err("KLL sketch type does not match function".into());
                        };
                        output.values().append_value(value);
                    }
                    output.append(true);
                }
                Ok(Arc::new(output.finish()))
            }
        }
    };
}

point!(PointInt, Int64Array, Int64, DataType::Int64, false);
point!(PointFloat, Float64Array, Float64, DataType::Float64, true);
quantiles!(QuantilesInt, Int64Builder, Int64, DataType::Int64, false);
quantiles!(
    QuantilesFloat,
    Float64Builder,
    Float64,
    DataType::Float64,
    true
);

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<PointInt>("bq_kll_extract_point_int64")?;
    db.register_scalar_function::<PointFloat>("bq_kll_extract_point_float64")?;
    db.register_scalar_function::<QuantilesInt>("bq_kll_extract_int64")?;
    db.register_scalar_function::<QuantilesFloat>("bq_kll_extract_float64")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_level_precheck_rejects_excess_and_malformed_protobuf() {
        let state = [0x2a, 0].repeat(64);
        let mut bytes = vec![0x8a, 0x07, 0x80, 0x01];
        bytes.extend(state);
        assert!(bounded_native_levels(&bytes).is_err());
        assert!(bounded_native_levels(&[0x8a, 0x07, 0xff]).is_err());
        assert!(bounded_native_levels(&[0x8a, 0x07, 0x02, 0x2a, 0]).is_ok());
    }
}
