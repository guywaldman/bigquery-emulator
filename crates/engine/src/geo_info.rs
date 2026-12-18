use duckdb::{
    Connection,
    arrow::{
        array::{Array, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use serde_json::Value;
use std::{error::Error, sync::Arc};

fn geometry(value: &Value, depth: usize) -> Result<(i64, i64, i64), Box<dyn Error>> {
    if depth > 64 {
        return Err("geography nesting limit exceeded".into());
    }
    let kind = value["type"].as_str().ok_or("invalid geography")?;
    let coords = &value["coordinates"];
    let len = |v: &Value| -> Result<i64, Box<dyn Error>> {
        Ok(i64::try_from(
            v.as_array().ok_or("invalid geography")?.len(),
        )?)
    };
    let sum = |v: &Value| -> Result<i64, Box<dyn Error>> {
        v.as_array()
            .ok_or("invalid geography")?
            .iter()
            .try_fold(0_i64, |total, item| {
                total
                    .checked_add(len(item)?)
                    .ok_or_else(|| "geography too large".into())
            })
    };
    let result = match kind {
        "Point" => {
            if len(coords)? == 0 {
                (-1, 0, 0)
            } else {
                (0, 1, 1)
            }
        }
        "LineString" => {
            let n = len(coords)?;
            (if n == 0 { -1 } else { 1 }, n, i64::from(n > 0))
        }
        "Polygon" => {
            let n = sum(coords)?;
            (if n == 0 { -1 } else { 2 }, n, i64::from(n > 0))
        }
        "MultiPoint" => {
            let n = len(coords)?;
            (if n == 0 { -1 } else { 0 }, n, n)
        }
        "MultiLineString" => {
            let n = sum(coords)?;
            (if n == 0 { -1 } else { 1 }, n, len(coords)?)
        }
        "MultiPolygon" => {
            let shapes = coords.as_array().ok_or("invalid geography")?;
            let n = shapes.iter().try_fold(0_i64, |total, v| {
                total
                    .checked_add(sum(v)?)
                    .ok_or_else(|| -> Box<dyn Error> { "geography too large".into() })
            })?;
            (if n == 0 { -1 } else { 2 }, n, i64::try_from(shapes.len())?)
        }
        "GeometryCollection" => {
            let mut result = (-1, 0_i64, 0_i64);
            for child in value["geometries"].as_array().ok_or("invalid geography")? {
                let (dim, points, parts) = geometry(child, depth + 1)?;
                result.0 = result.0.max(dim);
                result.1 = result.1.checked_add(points).ok_or("geography too large")?;
                result.2 = result.2.checked_add(parts).ok_or("geography too large")?;
            }
            result
        }
        _ => return Err("invalid geography".into()),
    };
    Ok(result)
}
struct Info;
impl VArrowScalar for Info {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Int64],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("invalid geography")?;
        let modes = input
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .ok_or("invalid geography mode")?;
        let mut out = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || modes.is_null(i) {
                out.push(None);
                continue;
            }
            let (dimension, points, parts) =
                geometry(&serde_json::from_str::<Value>(values.value(i))?, 0)?;
            out.push(Some(match modes.value(i) {
                0 => dimension,
                1 => points,
                2 => parts,
                _ => return Err("invalid geography mode".into()),
            }));
        }
        Ok(Arc::new(Int64Array::from(out)))
    }
}
pub(crate) fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Info>("bq_geo_info")?;
    db.register_scalar_function::<Measure>("bq_geo_measure")
}

fn point(value: &Value) -> Result<[f64; 3], Box<dyn Error>> {
    let coords = value.as_array().ok_or("invalid geography point")?;
    let lon = coords
        .first()
        .and_then(Value::as_f64)
        .ok_or("invalid longitude")?
        .to_radians();
    let lat = coords
        .get(1)
        .and_then(Value::as_f64)
        .ok_or("invalid latitude")?
        .to_radians();
    if !lon.is_finite() || !lat.is_finite() {
        return Err("invalid geography point".into());
    }
    Ok([lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()])
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn line_length(value: &Value) -> Result<f64, Box<dyn Error>> {
    let mut points = value
        .as_array()
        .ok_or("invalid geography line")?
        .iter()
        .map(point);
    let Some(first) = points.next() else {
        return Ok(0.0);
    };
    let mut previous = first?;
    let mut length = 0.0;
    for value in points {
        let current = value?;
        let c = cross(previous, current);
        length += (dot(c, c).sqrt()).atan2(dot(previous, current));
        previous = current;
    }
    Ok(length * 6_371_008.8)
}
fn ring_area(value: &Value) -> Result<f64, Box<dyn Error>> {
    let mut points = value
        .as_array()
        .ok_or("invalid geography ring")?
        .iter()
        .map(point);
    let Some(first) = points.next() else {
        return Ok(0.0);
    };
    let first = first?;
    let Some(second) = points.next() else {
        return Ok(0.0);
    };
    let mut previous = second?;
    let mut area = 0.0;
    for value in points {
        let current = value?;
        let determinant = dot(first, cross(previous, current));
        let denominator = 1.0 + dot(first, previous) + dot(previous, current) + dot(current, first);
        if determinant.abs() < 1e-15 && denominator.abs() < 1e-15 {
            return Err("ambiguous geography ring".into());
        }
        area += 2.0 * determinant.atan2(denominator);
        previous = current;
    }
    let sphere = 4.0 * core::f64::consts::PI;
    let steradians = area.abs().rem_euclid(sphere);
    Ok(steradians.min(sphere - steradians) * 6_371_008.8_f64.powi(2))
}
fn polygon_area(coordinates: &Value) -> Result<f64, Box<dyn Error>> {
    let mut rings = coordinates
        .as_array()
        .ok_or("invalid geography polygon")?
        .iter();
    let Some(exterior) = rings.next() else {
        return Ok(0.0);
    };
    let outer = ring_area(exterior)?;
    let holes = rings.try_fold(0.0, |sum, ring| -> Result<f64, Box<dyn Error>> {
        Ok(sum + ring_area(ring)?)
    })?;
    Ok((outer - holes).max(0.0))
}
fn measure(value: &Value, area: bool, depth: usize) -> Result<f64, Box<dyn Error>> {
    if depth > 64 {
        return Err("geography nesting limit exceeded".into());
    }
    let kind = value["type"].as_str().ok_or("invalid geography")?;
    let coordinates = &value["coordinates"];
    fn items(v: &Value) -> Result<&Vec<Value>, Box<dyn Error>> {
        v.as_array().ok_or_else(|| "invalid geography".into())
    }
    match (kind, area) {
        ("LineString", false) => line_length(coordinates),
        ("MultiLineString", false) => items(coordinates)?
            .iter()
            .try_fold(0.0, |sum, v| Ok(sum + line_length(v)?)),
        ("Polygon", true) => polygon_area(coordinates),
        ("MultiPolygon", true) => items(coordinates)?
            .iter()
            .try_fold(0.0, |sum, polygon| Ok(sum + polygon_area(polygon)?)),
        ("GeometryCollection", _) => items(&value["geometries"])?
            .iter()
            .try_fold(0.0, |sum, v| Ok(sum + measure(v, area, depth + 1)?)),
        _ => Ok(0.0),
    }
}
struct Measure;
impl VArrowScalar for Measure {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Boolean],
            DataType::Float64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        use duckdb::arrow::array::{BooleanArray, Float64Array};
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("invalid geography")?;
        let modes = input
            .column(1)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .ok_or("invalid geography mode")?;
        let mut out = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || modes.is_null(i) {
                out.push(None);
                continue;
            }
            out.push(Some(measure(
                &serde_json::from_str::<Value>(values.value(i))?,
                modes.value(i),
                0,
            )?));
        }
        Ok(Arc::new(Float64Array::from(out)))
    }
}
