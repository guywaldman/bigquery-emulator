use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, BinaryArray, Float32Array, Float64Array, Int32Array, Int64Array, RecordBatch,
            UInt32Array, UInt64Array, builder::BinaryBuilder,
        },
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};

struct ToBytes;
impl VArrowScalar for ToBytes {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [
            DataType::Int32,
            DataType::UInt32,
            DataType::Int64,
            DataType::UInt64,
            DataType::Float32,
            DataType::Float64,
        ]
        .into_iter()
        .map(|t| ArrowFunctionSignature::exact(vec![t], DataType::Binary))
        .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input.column(0);
        let mut out = BinaryBuilder::new();
        macro_rules! encode {
            ($ty:ty) => {{
                let values = values
                    .as_any()
                    .downcast_ref::<$ty>()
                    .ok_or("invalid bit cast input")?;
                for i in 0..values.len() {
                    if values.is_null(i) {
                        out.append_null();
                    } else {
                        out.append_value(values.value(i).to_le_bytes());
                    }
                }
            }};
        }
        match values.data_type() {
            DataType::Int32 => encode!(Int32Array),
            DataType::UInt32 => encode!(UInt32Array),
            DataType::Int64 => encode!(Int64Array),
            DataType::UInt64 => encode!(UInt64Array),
            DataType::Float32 => encode!(Float32Array),
            DataType::Float64 => encode!(Float64Array),
            _ => return Err("invalid bit cast input".into()),
        }
        Ok(Arc::new(out.finish()))
    }
}

macro_rules! decoder {
    ($name:ident, $array:ty, $primitive:ty, $datatype:expr, $width:expr) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Binary],
                    $datatype,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                let values = input
                    .column(0)
                    .as_any()
                    .downcast_ref::<BinaryArray>()
                    .ok_or("invalid bit cast input")?;
                let mut result = Vec::with_capacity(values.len());
                for i in 0..values.len() {
                    if values.is_null(i) {
                        result.push(None);
                        continue;
                    }
                    let bytes: [u8; $width] = values
                        .value(i)
                        .try_into()
                        .map_err(|_| "invalid bit cast byte length")?;
                    result.push(Some(<$primitive>::from_le_bytes(bytes)));
                }
                Ok(Arc::new(<$array>::from(result)))
            }
        }
    };
}
macro_rules! integer_decoder {
    ($name:ident, $array:ty, $primitive:ty, $datatype:expr, $other_array:ty, $other_type:expr, $width:expr) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                [DataType::Binary, $datatype, $other_type]
                    .into_iter()
                    .map(|t| ArrowFunctionSignature::exact(vec![t], $datatype))
                    .collect()
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                let values = input.column(0);
                let mut result = Vec::with_capacity(values.len());
                for i in 0..values.len() {
                    if values.is_null(i) {
                        result.push(None);
                        continue;
                    }
                    let bytes: [u8; $width] =
                        if let Some(a) = values.as_any().downcast_ref::<BinaryArray>() {
                            a.value(i)
                                .try_into()
                                .map_err(|_| "invalid bit cast byte length")?
                        } else if let Some(a) = values.as_any().downcast_ref::<$array>() {
                            a.value(i).to_le_bytes()
                        } else if let Some(a) = values.as_any().downcast_ref::<$other_array>() {
                            a.value(i).to_le_bytes()
                        } else {
                            return Err("invalid bit cast input".into());
                        };
                    result.push(Some(<$primitive>::from_le_bytes(bytes)));
                }
                Ok(Arc::new(<$array>::from(result)))
            }
        }
    };
}
integer_decoder!(
    ToInt32,
    Int32Array,
    i32,
    DataType::Int32,
    UInt32Array,
    DataType::UInt32,
    4
);
integer_decoder!(
    ToUInt32,
    UInt32Array,
    u32,
    DataType::UInt32,
    Int32Array,
    DataType::Int32,
    4
);
integer_decoder!(
    ToInt64,
    Int64Array,
    i64,
    DataType::Int64,
    UInt64Array,
    DataType::UInt64,
    8
);
integer_decoder!(
    ToUInt64,
    UInt64Array,
    u64,
    DataType::UInt64,
    Int64Array,
    DataType::Int64,
    8
);
decoder!(ToFloat, Float32Array, f32, DataType::Float32, 4);
decoder!(ToDouble, Float64Array, f64, DataType::Float64, 8);

pub(super) fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<ToBytes>("bq_bit_cast_to_bytes")?;
    db.register_scalar_function::<ToInt32>("bq_bit_cast_to_int32")?;
    db.register_scalar_function::<ToUInt32>("bq_bit_cast_to_uint32")?;
    db.register_scalar_function::<ToInt64>("bq_bit_cast_to_int64")?;
    db.register_scalar_function::<ToUInt64>("bq_bit_cast_to_uint64")?;
    db.register_scalar_function::<ToFloat>("bq_bit_cast_to_float")?;
    db.register_scalar_function::<ToDouble>("bq_bit_cast_to_double")
}
