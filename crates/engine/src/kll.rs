use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, BinaryArray, Float64Array, Int64Array, RecordBatch, StringArray, UInt64Array,
            builder::{Float64Builder, Int64Builder, ListBuilder, UInt64Builder},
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
    if crate::kll_local::is_local(bytes) {
        let sketch = crate::kll_local::LocalSketch::decode(bytes)?;
        if sketch.floating() != floating || sketch.unsigned() {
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

fn native_values(
    bytes: &[u8],
    floating: bool,
    mut visit: impl FnMut(i64, u64) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let mut outer = 0;
    let mut level = 0;
    while outer < bytes.len() {
        let (tag, payload) = protobuf_field(bytes, &mut outer).ok_or("invalid KLL sketch")?;
        if tag != (113 << 3 | 2) {
            continue;
        }
        let state = payload.ok_or("invalid KLL sketch")?;
        let mut pos = 0;
        while pos < state.len() {
            let (tag, payload) = protobuf_field(state, &mut pos).ok_or("invalid KLL sketch")?;
            if tag != (5 << 3 | 2) {
                continue;
            }
            let weight = 1_u64 << level;
            level += 1;
            let mut fields = 0;
            let payload = payload.ok_or("invalid KLL sketch")?;
            let mut packed = None;
            while fields < payload.len() {
                let (tag, values) =
                    protobuf_field(payload, &mut fields).ok_or("invalid KLL sketch")?;
                if (!floating && tag == 18) || (floating && tag == 10) {
                    packed = values;
                }
            }
            if let Some(values) = packed {
                let mut cursor = 0;
                let mut accumulated = 0_i64;
                while cursor < values.len() {
                    let value = if floating {
                        let end = cursor.checked_add(8).ok_or("invalid KLL sketch")?;
                        let value = f64::from_le_bytes(
                            values
                                .get(cursor..end)
                                .ok_or("invalid KLL sketch")?
                                .try_into()
                                .map_err(|_| "invalid KLL sketch")?,
                        );
                        cursor = end;
                        crate::kll_local::float_key(value)
                    } else {
                        accumulated = accumulated.wrapping_add(
                            protobuf_varint(values, &mut cursor).ok_or("invalid KLL sketch")?
                                as i64,
                        );
                        accumulated
                    };
                    visit(value, weight)?;
                }
            }
        }
    }
    Ok(())
}

fn native_rank(bytes: &[u8], floating: bool, key: i64) -> Result<(f64, f64), Box<dyn Error>> {
    let mut total = 0_u128;
    let mut less = 0_u128;
    let mut equal = 0_u128;
    native_values(bytes, floating, |value, weight| {
        total += u128::from(weight);
        if value < key {
            less += u128::from(weight);
        } else if value == key {
            equal += u128::from(weight);
        }
        Ok(())
    })?;
    if total == 0 {
        return Err("empty KLL sketch".into());
    }
    Ok((
        less as f64 / total as f64,
        (less + equal) as f64 / total as f64,
    ))
}

pub(crate) fn native_to_local(bytes: &[u8]) -> Result<crate::kll_local::LocalSketch, &'static str> {
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("KLL sketch exceeds size limit");
    }
    bounded_native_levels(bytes)?;
    let native = KllSketch::from_bytes(bytes).map_err(|_| "invalid KLL sketch")?;
    let key = |v| match v {
        KllValue::Int64(v) => Ok((v, false)),
        KllValue::Float64(v) => Ok((crate::kll_local::float_key(v), true)),
        _ => Err("invalid KLL sketch"),
    };
    let (min, floating) = key(native.min())?;
    let (max, max_floating) = key(native.max())?;
    if floating != max_floating {
        return Err("invalid KLL sketch");
    }
    let mut result = crate::kll_local::LocalSketch::new(floating, native.k())?;
    native_values(bytes, floating, |value, weight| {
        result.add_weighted(value, weight)
    })?;
    result.set_bounds(min, max)?;
    Ok(result)
}

macro_rules! relative_rank {
    ($name:ident, $array:ty, $datatype:expr, $floating:expr, $key:expr) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Binary, $datatype, DataType::Utf8],
                    DataType::Float64,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                let sketches = input
                    .column(0)
                    .as_any()
                    .downcast_ref::<BinaryArray>()
                    .unwrap();
                let values = input.column(1).as_any().downcast_ref::<$array>().unwrap();
                let kinds = input
                    .column(2)
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .unwrap();
                let mut out = Vec::with_capacity(input.num_rows());
                let mut bytes = 0_usize;
                for i in 0..input.num_rows() {
                    if sketches.is_null(i) || values.is_null(i) || kinds.is_null(i) {
                        out.push(None);
                        continue;
                    }
                    let kind = kinds.value(i);
                    if !matches!(
                        kind,
                        "FRACTION_LESS_THAN" | "FRACTION_LESS_THAN_OR_EQUAL" | "MIDPOINT"
                    ) {
                        return Err("invalid KLL rank type".into());
                    }
                    bytes = bytes.saturating_add(sketches.value(i).len());
                    if bytes > 256 * 1024 * 1024 {
                        return Err("KLL extraction exceeds work limit".into());
                    }
                    let key = ($key)(values.value(i));
                    let (lower, upper) = match decode(sketches.value(i), $floating)? {
                        Sketch::Local(sketch) => (
                            sketch.rank(key, false).ok_or("empty KLL sketch")?,
                            sketch.rank(key, true).ok_or("empty KLL sketch")?,
                        ),
                        Sketch::Native(_) => native_rank(sketches.value(i), $floating, key)?,
                    };
                    out.push(Some(match kind {
                        "FRACTION_LESS_THAN" => lower,
                        "FRACTION_LESS_THAN_OR_EQUAL" => upper,
                        _ => (lower + upper) / 2.0,
                    }));
                }
                Ok(Arc::new(Float64Array::from(out)))
            }
        }
    };
}
relative_rank!(RankInt, Int64Array, DataType::Int64, false, |v| v);
relative_rank!(
    RankFloat,
    Float64Array,
    DataType::Float64,
    true,
    crate::kll_local::float_key
);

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

fn unsigned_sketch(bytes: &[u8]) -> Result<crate::kll_local::LocalSketch, Box<dyn Error>> {
    let sketch = crate::kll_local::LocalSketch::decode(bytes)?;
    if !sketch.unsigned() {
        return Err("KLL sketch type does not match function".into());
    }
    Ok(sketch)
}
fn unsigned_value(key: i64) -> u64 {
    (key as u64) ^ (1_u64 << 63)
}

struct QuantilesUInt;
impl VArrowScalar for QuantilesUInt {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary, DataType::Int64],
            DataType::List(Arc::new(Field::new("item", DataType::UInt64, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let sketches = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let counts = input
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let mut out = ListBuilder::new(UInt64Builder::new());
        let mut total = 0usize;
        let mut work = 0usize;
        for i in 0..input.num_rows() {
            if sketches.is_null(i) || counts.is_null(i) {
                out.append(false);
                continue;
            }
            let count = counts.value(i);
            if !(1..=100_000).contains(&count) {
                return Err("invalid KLL quantile count".into());
            }
            let count = count as usize;
            total = total.saturating_add(count + 1);
            work = work.saturating_add(count.saturating_mul(sketches.value(i).len()));
            if total > 1_000_000 || work > 16_000_000 {
                return Err("KLL extraction exceeds work limit".into());
            }
            for key in unsigned_sketch(sketches.value(i))?.quantiles(count)? {
                out.values().append_value(unsigned_value(key));
            }
            out.append(true);
        }
        Ok(Arc::new(out.finish()))
    }
}
struct PointUInt;
impl VArrowScalar for PointUInt {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary, DataType::Float64],
            DataType::UInt64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let sketches = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let ranks = input
            .column(1)
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        let mut out = Vec::with_capacity(input.num_rows());
        let mut work = 0usize;
        for i in 0..input.num_rows() {
            if sketches.is_null(i) || ranks.is_null(i) {
                out.push(None);
                continue;
            }
            let rank = ranks.value(i);
            if !rank.is_finite() || !(0.0..=1.0).contains(&rank) {
                return Err("invalid KLL quantile".into());
            }
            work = work.saturating_add(sketches.value(i).len());
            if work > 256 * 1024 * 1024 {
                return Err("KLL extraction exceeds work limit".into());
            }
            out.push(Some(unsigned_value(
                unsigned_sketch(sketches.value(i))?.point(rank)?,
            )));
        }
        Ok(Arc::new(UInt64Array::from(out)))
    }
}
struct RankUInt;
impl VArrowScalar for RankUInt {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary, DataType::UInt64, DataType::Utf8],
            DataType::Float64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let sketches = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let values = input
            .column(1)
            .as_any()
            .downcast_ref::<UInt64Array>()
            .unwrap();
        let kinds = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut out = Vec::with_capacity(input.num_rows());
        let mut work = 0usize;
        for i in 0..input.num_rows() {
            if sketches.is_null(i) || values.is_null(i) || kinds.is_null(i) {
                out.push(None);
                continue;
            }
            let kind = kinds.value(i);
            if !matches!(
                kind,
                "FRACTION_LESS_THAN" | "FRACTION_LESS_THAN_OR_EQUAL" | "MIDPOINT"
            ) {
                return Err("invalid KLL rank type".into());
            }
            work = work.saturating_add(sketches.value(i).len());
            if work > 256 * 1024 * 1024 {
                return Err("KLL extraction exceeds work limit".into());
            }
            let sketch = unsigned_sketch(sketches.value(i))?;
            let key = (values.value(i) ^ (1_u64 << 63)) as i64;
            let lower = sketch.rank(key, false).ok_or("empty KLL sketch")?;
            let upper = sketch.rank(key, true).ok_or("empty KLL sketch")?;
            out.push(Some(match kind {
                "FRACTION_LESS_THAN" => lower,
                "FRACTION_LESS_THAN_OR_EQUAL" => upper,
                _ => (lower + upper) / 2.0,
            }));
        }
        Ok(Arc::new(Float64Array::from(out)))
    }
}

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<RankUInt>("bq_kll_extract_relative_rank_uint64")?;
    db.register_scalar_function::<PointUInt>("bq_kll_extract_point_uint64")?;
    db.register_scalar_function::<QuantilesUInt>("bq_kll_extract_uint64")?;
    db.register_scalar_function::<RankInt>("bq_kll_extract_relative_rank_int64")?;
    db.register_scalar_function::<RankFloat>("bq_kll_extract_relative_rank_float64")?;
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
