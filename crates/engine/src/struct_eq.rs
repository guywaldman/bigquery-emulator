use std::{error::Error, sync::Arc};

use duckdb::{
    Connection,
    arrow::{
        array::{Array, BooleanArray, Decimal128Array, NullArray, StructArray},
        datatypes::{DataType, Field},
        util::display::array_value_to_string,
    },
    core::{DataChunkHandle, FlatVector, LogicalTypeId, StructVector},
    vscalar::{ScalarFunctionSignature, VScalar},
    vtab::arrow::{WritableVector, flat_vector_to_arrow_array, write_arrow_array_to_vector},
};
use num_bigint::BigInt;

struct StructEq;
struct GenericEq;

fn bignumeric(t: &DataType) -> bool {
    matches!(t, DataType::Struct(fields) if fields.len() == 1 && fields[0].name() == "__bq_bignumeric" && fields[0].data_type() == &DataType::Utf8)
}

fn contains_collatable_string(t: &DataType) -> bool {
    if bignumeric(t) {
        return false;
    }
    match t {
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => true,
        DataType::Struct(fields) => fields
            .iter()
            .any(|field| contains_collatable_string(field.data_type())),
        _ => false,
    }
}

fn validate(a: &DataType, b: &DataType) -> Result<(), Box<dyn Error>> {
    if (bignumeric(a) && (bignumeric(b) || b.is_numeric())) || (bignumeric(b) && a.is_numeric()) {
        return Ok(());
    }
    match (a, b) {
        (DataType::Struct(a), DataType::Struct(b)) if a.len() == b.len() => {
            for (a, b) in a.iter().zip(b) {
                validate(a.data_type(), b.data_type())?;
            }
            Ok(())
        }
        (DataType::Null, _) | (_, DataType::Null) => Ok(()),
        (a, b) if a.is_numeric() && b.is_numeric() => Ok(()),
        (DataType::List(_), _)
        | (_, DataType::List(_))
        | (DataType::LargeList(_), _)
        | (_, DataType::LargeList(_))
        | (DataType::FixedSizeList(_, _), _)
        | (_, DataType::FixedSizeList(_, _)) => Err("array fields cannot be compared".into()),
        (a, b) if a == b && !matches!(a, DataType::Struct(_) | DataType::Map(_, _)) => Ok(()),
        _ => Err("incompatible struct types".into()),
    }
}

fn exact_number(s: &str) -> Result<(BigInt, usize), Box<dyn Error>> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    Ok((format!("{whole}{frac}").parse()?, frac.len()))
}

fn compare(a: &dyn Array, b: &dyn Array, i: usize) -> Result<Option<bool>, Box<dyn Error>> {
    if a.data_type() == &DataType::Null
        || b.data_type() == &DataType::Null
        || a.is_null(i)
        || b.is_null(i)
    {
        return Ok(None);
    }
    let big = bignumeric(a.data_type()) || bignumeric(b.data_type());
    if !big
        && let (Some(a), Some(b)) = (
            a.as_any().downcast_ref::<StructArray>(),
            b.as_any().downcast_ref::<StructArray>(),
        )
    {
        let mut unknown = false;
        for (a, b) in a.columns().iter().zip(b.columns()) {
            match compare(a.as_ref(), b.as_ref(), i)? {
                Some(false) => return Ok(Some(false)),
                None => unknown = true,
                _ => {}
            }
        }
        return Ok(if unknown { None } else { Some(true) });
    }
    macro_rules! same_type {
        ($($ty:ty),* $(,)?) => { $(
            if let (Some(a), Some(b)) = (a.as_any().downcast_ref::<$ty>(), b.as_any().downcast_ref::<$ty>()) {
                return Ok(Some(a.value(i) == b.value(i)));
            }
        )* };
    }
    same_type!(
        BooleanArray,
        duckdb::arrow::array::StringArray,
        duckdb::arrow::array::BinaryArray,
        duckdb::arrow::array::Date32Array,
        duckdb::arrow::array::Int8Array,
        duckdb::arrow::array::Int16Array,
        duckdb::arrow::array::Int32Array,
        duckdb::arrow::array::Int64Array,
        duckdb::arrow::array::UInt8Array,
        duckdb::arrow::array::UInt16Array,
        duckdb::arrow::array::UInt32Array,
        duckdb::arrow::array::UInt64Array,
        duckdb::arrow::array::Float32Array,
        duckdb::arrow::array::Float64Array
    );
    fn untag(a: &dyn Array) -> &dyn Array {
        match a.as_any().downcast_ref::<StructArray>() {
            Some(s) => s.column(0).as_ref(),
            None => a,
        }
    }
    let (a, b) = (untag(a), untag(b));
    if big && (a.is_null(i) || b.is_null(i)) {
        return Ok(None);
    }
    let x = array_value_to_string(a, i)?;
    let y = array_value_to_string(b, i)?;
    if big || a.data_type().is_numeric() && b.data_type().is_numeric() {
        if matches!(a.data_type(), DataType::Float32 | DataType::Float64)
            || matches!(b.data_type(), DataType::Float32 | DataType::Float64)
        {
            return Ok(Some(x.parse::<f64>()? == y.parse::<f64>()?));
        }
        let (x, xs) = exact_number(&x)?;
        let (y, ys) = exact_number(&y)?;
        return Ok(Some(
            x * BigInt::from(10).pow(ys as u32) == y * BigInt::from(10).pow(xs as u32),
        ));
    }
    Ok(Some(x == y))
}

fn decimal_array(vector: &FlatVector<'_>, len: usize) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let ty = vector.logical_type();
    let width = ty.decimal_width();
    let scale = ty.decimal_scale();
    let values = (0..len)
        .map(|i| {
            if vector.row_is_null(i as u64) {
                return None;
            }
            // SAFETY: DuckDB stores decimals by width in signed 16/32/64/128-bit
            // slots. The chunk bounds len, and null slots are never read. The
            // vector remains borrowed for each unaligned read.
            Some(unsafe {
                match width {
                    1..=4 => vector.as_mut_ptr::<i16>().add(i).read_unaligned() as i128,
                    5..=9 => vector.as_mut_ptr::<i32>().add(i).read_unaligned() as i128,
                    10..=18 => vector.as_mut_ptr::<i64>().add(i).read_unaligned() as i128,
                    19..=38 => vector.as_mut_ptr::<i128>().add(i).read_unaligned(),
                    _ => unreachable!(),
                }
            })
        })
        .collect::<Vec<_>>();
    Ok(Arc::new(
        Decimal128Array::from(values).with_precision_and_scale(width, scale as i8)?,
    ))
}

fn struct_array(vector: &StructVector<'_>, len: usize) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let mut fields = Vec::new();
    let mut columns = Vec::new();
    for i in 0..vector.num_children() {
        let child = vector.child(i, len);
        let array: Arc<dyn Array> = match child.logical_type().id() {
            LogicalTypeId::Struct => struct_array(&vector.struct_vector_child(i), len)?,
            LogicalTypeId::SqlNull => Arc::new(NullArray::new(len)),
            LogicalTypeId::Decimal => decimal_array(&child, len)?,
            _ => flat_vector_to_arrow_array(&child, len)?,
        };
        fields.push(Field::new(
            vector.child_name(i).to_str()?.to_owned(),
            array.data_type().clone(),
            true,
        ));
        columns.push(array);
    }
    let validity = (0..len)
        .map(|i| !vector.row_is_null(i as u64))
        .collect::<duckdb::arrow::buffer::NullBuffer>();
    Ok(Arc::new(StructArray::new(
        fields.into(),
        columns,
        Some(validity),
    )))
}

impl VScalar for StructEq {
    type State = ();
    fn signatures() -> Vec<ScalarFunctionSignature> {
        vec![ScalarFunctionSignature::exact(
            vec![LogicalTypeId::Any.into(), LogicalTypeId::Any.into()],
            LogicalTypeId::Boolean.into(),
        )]
    }
    fn invoke(
        _: &(),
        input: &mut DataChunkHandle,
        output: &mut dyn WritableVector,
    ) -> Result<(), Box<dyn Error>> {
        if (0..2).any(|i| input.flat_vector(i).logical_type().id() != LogicalTypeId::Struct) {
            return Err("expected struct arguments".into());
        }
        let len = input.len();
        let (a, b) = (
            struct_array(&input.struct_vector(0), len)?,
            struct_array(&input.struct_vector(1), len)?,
        );
        validate(a.data_type(), b.data_type())?;
        let values = (0..len)
            .map(|i| compare(a.as_ref(), b.as_ref(), i))
            .collect::<Result<Vec<_>, _>>()?;
        write_arrow_array_to_vector(
            &(Arc::new(BooleanArray::from(values)) as Arc<dyn Array>),
            output,
        )
    }
}

impl VScalar for GenericEq {
    type State = ();
    fn signatures() -> Vec<ScalarFunctionSignature> {
        vec![ScalarFunctionSignature::exact(
            vec![LogicalTypeId::Any.into(), LogicalTypeId::Any.into()],
            LogicalTypeId::Boolean.into(),
        )]
    }
    fn invoke(
        _: &(),
        input: &mut DataChunkHandle,
        output: &mut dyn WritableVector,
    ) -> Result<(), Box<dyn Error>> {
        let len = input.len();
        let array = |index| -> Result<Arc<dyn Array>, Box<dyn Error>> {
            let vector = input.flat_vector(index);
            if vector
                .logical_type()
                .get_alias()
                .is_some_and(|alias| alias.eq_ignore_ascii_case("JSON"))
            {
                return Err("JSON values are not comparable".into());
            }
            Ok(match vector.logical_type().id() {
                LogicalTypeId::Struct => struct_array(&input.struct_vector(index), len)?,
                LogicalTypeId::SqlNull => Arc::new(NullArray::new(len)),
                LogicalTypeId::Decimal => decimal_array(&vector, len)?,
                _ => flat_vector_to_arrow_array(&vector, len)?,
            })
        };
        let (a, b) = (array(0)?, array(1)?);
        if contains_collatable_string(a.data_type()) || contains_collatable_string(b.data_type()) {
            return Err("correlated string comparisons are unsupported".into());
        }
        validate(a.data_type(), b.data_type())?;
        let values = (0..len)
            .map(|i| compare(a.as_ref(), b.as_ref(), i))
            .collect::<Result<Vec<_>, _>>()?;
        write_arrow_array_to_vector(
            &(Arc::new(BooleanArray::from(values)) as Arc<dyn Array>),
            output,
        )
    }
}

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<StructEq>("bq_struct_eq")?;
    db.register_scalar_function::<GenericEq>("bq_generic_eq")
}
