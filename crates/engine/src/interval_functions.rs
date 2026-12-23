use duckdb::{
    Connection,
    core::{DataChunkHandle, Inserter, LogicalTypeId},
    ffi::duckdb_interval,
    vscalar::{ScalarFunctionSignature, VScalar},
    vtab::arrow::WritableVector,
};
use std::error::Error;

struct Divide;
struct Format;
impl VScalar for Format {
    type State = ();
    fn signatures() -> Vec<ScalarFunctionSignature> {
        vec![ScalarFunctionSignature::exact(
            vec![LogicalTypeId::Interval.into()],
            LogicalTypeId::Varchar.into(),
        )]
    }
    fn invoke(
        _: &(),
        input: &mut DataChunkHandle,
        output: &mut dyn WritableVector,
    ) -> Result<(), Box<dyn Error>> {
        let intervals = input.flat_vector(0);
        let mut out = output.flat_vector();
        // The registered signature fixes the vector type; null rows are not read.
        let values = unsafe { intervals.as_mut_ptr::<duckdb_interval>() };
        for i in 0..input.len() {
            if intervals.row_is_null(i as u64) {
                out.set_null(i);
                continue;
            }
            let value = unsafe { *values.add(i) };
            let text =
                super::interval_text(value.months, value.days, i128::from(value.micros) * 1000);
            out.insert(i, text.as_str());
        }
        Ok(())
    }
}
impl VScalar for Divide {
    type State = ();
    fn signatures() -> Vec<ScalarFunctionSignature> {
        vec![ScalarFunctionSignature::exact(
            vec![LogicalTypeId::Interval.into(), LogicalTypeId::Bigint.into()],
            LogicalTypeId::Interval.into(),
        )]
    }
    fn invoke(
        _: &(),
        input: &mut DataChunkHandle,
        output: &mut dyn WritableVector,
    ) -> Result<(), Box<dyn Error>> {
        let intervals = input.flat_vector(0);
        let divisors = input.flat_vector(1);
        let mut out = output.flat_vector();
        // The registered signature fixes each vector's physical type; only live rows are read.
        let values = unsafe { intervals.as_mut_ptr::<duckdb_interval>() };
        let denominators = unsafe { divisors.as_mut_ptr::<i64>() };
        let result = unsafe { out.as_mut_ptr::<duckdb_interval>() };
        for i in 0..input.len() {
            if intervals.row_is_null(i as u64) || divisors.row_is_null(i as u64) {
                out.set_null(i);
                continue;
            }
            let value = unsafe { *values.add(i) };
            let b = i128::from(unsafe { *denominators.add(i) });
            if b == 0 {
                return Err("division by zero".into());
            }
            let months = i128::from(value.months);
            let days = months % b * 30 + i128::from(value.days);
            let micros = days % b * 86_400_000_000 + i128::from(value.micros);
            let value = duckdb_interval {
                months: i32::try_from(months / b).map_err(|_| "interval overflow")?,
                days: i32::try_from(days / b).map_err(|_| "interval overflow")?,
                micros: i64::try_from(micros / b).map_err(|_| "interval overflow")?,
            };
            unsafe { result.add(i).write(value) };
        }
        Ok(())
    }
}
pub(super) fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Format>("bq_format_interval")?;
    db.register_scalar_function::<Divide>("bq_divide_interval")
}
