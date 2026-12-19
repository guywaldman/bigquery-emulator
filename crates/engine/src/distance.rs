use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, Float64Array, Int64Array, ListArray, RecordBatch, StringArray, StructArray,
        },
        datatypes::{DataType, Field, Fields},
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{collections::HashMap, error::Error, sync::Arc};

struct Euclidean;
struct Cosine;
struct SafeEuclidean;
struct SafeCosine;
struct DotProduct;
struct Manhattan;
struct SafeDotProduct;
struct SafeManhattan;

#[derive(Clone, Copy)]
enum Operation {
    Euclidean,
    Cosine,
    DotProduct,
    Manhattan,
}

fn list_type(element: DataType) -> DataType {
    DataType::List(Arc::new(Field::new("item", element, true)))
}
fn signatures() -> Vec<ArrowFunctionSignature> {
    [DataType::Float64, DataType::Int64, DataType::Utf8]
        .into_iter()
        .map(|dimension| {
            let element = if dimension == DataType::Float64 {
                DataType::Float64
            } else {
                DataType::Struct(Fields::from(vec![
                    Field::new("dimension", dimension, true),
                    Field::new("magnitude", DataType::Float64, true),
                ]))
            };
            let list = list_type(element);
            ArrowFunctionSignature::exact(vec![list.clone(), list], DataType::Float64)
        })
        .collect()
}

#[derive(Hash, Eq, PartialEq)]
enum Dimension {
    Integer(i64),
    Text(String),
}

fn sparse(values: &StructArray) -> Result<HashMap<Dimension, f64>, Box<dyn Error>> {
    let mut result = HashMap::with_capacity(values.len());
    let dimensions = values.column(0);
    let magnitudes = values
        .column(1)
        .as_any()
        .downcast_ref::<Float64Array>()
        .ok_or("Invalid vector magnitude")?;
    for i in 0..values.len() {
        if values.is_null(i) || dimensions.is_null(i) || magnitudes.is_null(i) {
            return Err("NULL sparse vector element".into());
        }
        let key = if let Some(ints) = dimensions.as_any().downcast_ref::<Int64Array>() {
            Dimension::Integer(ints.value(i))
        } else if let Some(strings) = dimensions.as_any().downcast_ref::<StringArray>() {
            Dimension::Text(strings.value(i).to_owned())
        } else {
            return Err("Invalid sparse vector dimension".into());
        };
        if result.insert(key, magnitudes.value(i)).is_some() {
            return Err("Duplicate sparse vector dimension".into());
        }
    }
    Ok(result)
}

fn calculate(
    pairs: impl Iterator<Item = (f64, f64)> + Clone,
    operation: Operation,
) -> Result<f64, Box<dyn Error>> {
    if matches!(operation, Operation::DotProduct | Operation::Manhattan) {
        let mut total = 0.0_f64;
        for (a, b) in pairs {
            let value = if matches!(operation, Operation::DotProduct) {
                a * b
            } else {
                (a - b).abs()
            };
            if a.is_finite() && b.is_finite() && !value.is_finite() {
                return Err("vector operation overflow".into());
            }
            let next = total + value;
            if total.is_finite() && value.is_finite() && !next.is_finite() {
                return Err("vector operation overflow".into());
            }
            total = next;
        }
        Ok(total)
    } else if matches!(operation, Operation::Cosine) {
        let norm_a = pairs.clone().fold(0.0_f64, |n, (a, _)| n.hypot(a));
        let norm_b = pairs.clone().fold(0.0_f64, |n, (_, b)| n.hypot(b));
        if norm_a == 0.0 || norm_b == 0.0 {
            return Err("Cosine distance requires nonzero vectors".into());
        }
        if (norm_a.is_infinite() || norm_b.is_infinite())
            && pairs.clone().all(|(a, b)| a.is_finite() && b.is_finite())
        {
            let scale_a = pairs.clone().map(|(a, _)| a.abs()).fold(0.0_f64, f64::max);
            let scale_b = pairs.clone().map(|(_, b)| b.abs()).fold(0.0_f64, f64::max);
            let scaled_a = pairs
                .clone()
                .fold(0.0_f64, |n, (a, _)| n.hypot(a / scale_a));
            let scaled_b = pairs
                .clone()
                .fold(0.0_f64, |n, (_, b)| n.hypot(b / scale_b));
            return Ok(1.0
                - pairs
                    .map(|(a, b)| (a / scale_a / scaled_a) * (b / scale_b / scaled_b))
                    .sum::<f64>());
        }
        Ok(1.0 - pairs.map(|(a, b)| (a / norm_a) * (b / norm_b)).sum::<f64>())
    } else {
        let (result, all_finite) = pairs.fold((0.0_f64, true), |(n, finite), (a, b)| {
            (n.hypot(a - b), finite && a.is_finite() && b.is_finite())
        });
        if all_finite && !result.is_finite() {
            return Err("Euclidean distance overflow".into());
        }
        Ok(result)
    }
}

fn distance(
    input: RecordBatch,
    operation: Operation,
    safe: bool,
) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let a = input
        .column(0)
        .as_any()
        .downcast_ref::<ListArray>()
        .unwrap();
    let b = input
        .column(1)
        .as_any()
        .downcast_ref::<ListArray>()
        .unwrap();
    let mut output = Vec::with_capacity(input.num_rows());
    for row in 0..input.num_rows() {
        if a.is_null(row) || b.is_null(row) {
            output.push(None);
            continue;
        }
        let av = a.value(row);
        let bv = b.value(row);
        let result = (|| -> Result<f64, Box<dyn Error>> {
            Ok(
                if let (Some(a), Some(b)) = (
                    av.as_any().downcast_ref::<Float64Array>(),
                    bv.as_any().downcast_ref::<Float64Array>(),
                ) {
                    if a.len() != b.len() {
                        return Err("Vector dimensions differ".into());
                    }
                    if a.null_count() != 0 || b.null_count() != 0 {
                        return Err("NULL vector magnitude".into());
                    }
                    calculate((0..a.len()).map(|i| (a.value(i), b.value(i))), operation)?
                } else if let (Some(a), Some(b)) = (
                    av.as_any().downcast_ref::<StructArray>(),
                    bv.as_any().downcast_ref::<StructArray>(),
                ) {
                    let right = sparse(b)?;
                    let left = sparse(a)?;
                    let pairs = left
                        .iter()
                        .map(|(key, value)| (*value, right.get(key).copied().unwrap_or(0.0)))
                        .chain(
                            right
                                .iter()
                                .filter(|(key, _)| !left.contains_key(*key))
                                .map(|(_, value)| (0.0, *value)),
                        );
                    calculate(pairs, operation)?
                } else {
                    return Err("Incompatible vector types".into());
                },
            )
        })();
        output.push(match result {
            Ok(value) => Some(value),
            Err(_) if safe => None,
            Err(error) => return Err(error),
        });
    }
    Ok(Arc::new(Float64Array::from(output)))
}
macro_rules! implementation {
    ($name:ident, $operation:expr, $safe:expr) => {
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                signatures()
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                distance(input, $operation, $safe)
            }
        }
    };
}
implementation!(Euclidean, Operation::Euclidean, false);
implementation!(Cosine, Operation::Cosine, false);
implementation!(SafeEuclidean, Operation::Euclidean, true);
implementation!(SafeCosine, Operation::Cosine, true);
implementation!(DotProduct, Operation::DotProduct, false);
implementation!(Manhattan, Operation::Manhattan, false);
implementation!(SafeDotProduct, Operation::DotProduct, true);
implementation!(SafeManhattan, Operation::Manhattan, true);
pub(crate) fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Euclidean>("bq_euclidean_distance")?;
    db.register_scalar_function::<Cosine>("bq_cosine_distance")?;
    db.register_scalar_function::<SafeEuclidean>("bq_safe_euclidean_distance")?;
    db.register_scalar_function::<SafeCosine>("bq_safe_cosine_distance")?;
    db.register_scalar_function::<DotProduct>("bq_dot_product")?;
    db.register_scalar_function::<Manhattan>("bq_manhattan_distance")?;
    db.register_scalar_function::<SafeDotProduct>("bq_safe_dot_product")?;
    db.register_scalar_function::<SafeManhattan>("bq_safe_manhattan_distance")
}
