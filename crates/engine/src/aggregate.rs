use crate::{Error, Result};
use duckdb::ffi as f;
use std::{
    ffi::CString,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Type {
    Int,
    UInt,
    Float,
    String,
    Bytes,
}
pub(crate) enum Value<'a> {
    Null,
    Int(i64),
    UInt(u64),
    Float(f64),
    String(&'a str),
    Bytes(&'a [u8]),
}
pub(crate) enum Output {
    Int(i64),
    Float(f64),
    Bytes(Vec<u8>),
}
pub(crate) trait Aggregate: Default + Send + 'static {
    fn input_budget() -> Option<usize> {
        None
    }
    fn additional_work(_: &[Value<'_>]) -> std::result::Result<usize, &'static str> {
        Ok(0)
    }
    fn update(&mut self, args: &[Value<'_>]) -> std::result::Result<(), &'static str>;
    fn combine(&mut self, other: &Self) -> std::result::Result<(), &'static str>;
    fn finalize(&mut self) -> std::result::Result<Option<Output>, &'static str>;
}
struct Spec {
    inputs: Vec<Type>,
    output: Type,
}
unsafe extern "C" fn free_spec(p: *mut std::ffi::c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        drop(Box::from_raw(p.cast::<Spec>()))
    }));
}
unsafe extern "C" fn size<A: Aggregate>(_: f::duckdb_function_info) -> f::idx_t {
    std::mem::size_of::<*mut A>() as f::idx_t
}
unsafe extern "C" fn init<A: Aggregate>(
    _: f::duckdb_function_info,
    state: f::duckdb_aggregate_state,
) {
    unsafe { state.cast::<*mut A>().write_unaligned(ptr::null_mut()) }
}
unsafe fn fail(info: f::duckdb_function_info, message: &'static str) {
    let text = CString::new(message).unwrap_or_default();
    unsafe { f::duckdb_aggregate_function_set_error(info, text.as_ptr()) }
}
fn guard(
    info: f::duckdb_function_info,
    run: impl FnOnce() -> std::result::Result<(), &'static str>,
) {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => unsafe { fail(info, e) },
        Err(_) => unsafe { fail(info, "aggregate failed") },
    }
}
unsafe extern "C" fn destroy<A: Aggregate>(
    states: *mut f::duckdb_aggregate_state,
    count: f::idx_t,
) {
    for i in 0..count as usize {
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            let slot = (*states.add(i)).cast::<*mut A>();
            let value = slot.read_unaligned();
            slot.write_unaligned(ptr::null_mut());
            if !value.is_null() {
                drop(Box::from_raw(value));
            }
        }));
    }
}
unsafe extern "C" fn update<A: Aggregate>(
    info: f::duckdb_function_info,
    chunk: f::duckdb_data_chunk,
    states: *mut f::duckdb_aggregate_state,
) {
    guard(info, || unsafe {
        let spec = &*f::duckdb_aggregate_function_get_extra_info(info).cast::<Spec>();
        let n = f::duckdb_data_chunk_get_size(chunk) as usize;
        if f::duckdb_data_chunk_get_column_count(chunk) as usize != spec.inputs.len() {
            return Err("invalid aggregate input count");
        }
        let vectors: Vec<_> = (0..spec.inputs.len())
            .map(|i| {
                let vector = f::duckdb_data_chunk_get_vector(chunk, i as u64);
                (
                    f::duckdb_vector_get_data(vector),
                    f::duckdb_vector_get_validity(vector),
                )
            })
            .collect();
        let mut args = Vec::with_capacity(vectors.len());
        let mut input_bytes = 0usize;
        for row in 0..n {
            args.clear();
            for (&kind, &(data, validity)) in spec.inputs.iter().zip(&vectors) {
                if !validity.is_null() && !f::duckdb_validity_row_is_valid(validity, row as u64) {
                    args.push(Value::Null);
                    continue;
                }
                args.push(match kind {
                    Type::Int => Value::Int(*data.cast::<i64>().add(row)),
                    Type::UInt => Value::UInt(*data.cast::<u64>().add(row)),
                    Type::Float => Value::Float(*data.cast::<f64>().add(row)),
                    Type::String | Type::Bytes => {
                        let string = data.cast::<f::duckdb_string_t>().add(row);
                        let len = f::duckdb_string_t_length(*string) as usize;
                        if let Some(budget) = A::input_budget() {
                            input_bytes = input_bytes
                                .checked_add(len)
                                .ok_or("aggregate input exceeds work limit")?;
                            if input_bytes > budget {
                                return Err("aggregate input exceeds work limit");
                            }
                        }
                        let bytes = if len == 0 {
                            &[]
                        } else {
                            slice::from_raw_parts(f::duckdb_string_t_data(string).cast::<u8>(), len)
                        };
                        if matches!(kind, Type::String) {
                            Value::String(std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8")?)
                        } else {
                            Value::Bytes(bytes)
                        }
                    }
                });
            }
            if let Some(budget) = A::input_budget() {
                input_bytes = input_bytes
                    .checked_add(A::additional_work(&args)?)
                    .ok_or("aggregate input exceeds work limit")?;
                if input_bytes > budget {
                    return Err("aggregate input exceeds work limit");
                }
            }
            let slot = (*states.add(row)).cast::<*mut A>();
            let mut state = slot.read_unaligned();
            if state.is_null() {
                state = Box::into_raw(Box::new(A::default()));
                slot.write_unaligned(state);
            }
            (&mut *state).update(&args)?;
        }
        Ok(())
    });
}
unsafe extern "C" fn combine<A: Aggregate>(
    info: f::duckdb_function_info,
    source: *mut f::duckdb_aggregate_state,
    target: *mut f::duckdb_aggregate_state,
    count: f::idx_t,
) {
    guard(info, || unsafe {
        for i in 0..count as usize {
            let src = (*source.add(i)).cast::<*mut A>().read_unaligned();
            if !src.is_null() {
                let slot = (*target.add(i)).cast::<*mut A>();
                let mut dst = slot.read_unaligned();
                if dst == src {
                    return Err("aliased aggregate states");
                }
                if dst.is_null() {
                    dst = Box::into_raw(Box::new(A::default()));
                    slot.write_unaligned(dst);
                }
                (&mut *dst).combine(&*src)?;
            }
        }
        Ok(())
    });
}
unsafe extern "C" fn finalize<A: Aggregate>(
    info: f::duckdb_function_info,
    source: *mut f::duckdb_aggregate_state,
    result: f::duckdb_vector,
    count: f::idx_t,
    offset: f::idx_t,
) {
    guard(info, || unsafe {
        let spec = &*f::duckdb_aggregate_function_get_extra_info(info).cast::<Spec>();
        f::duckdb_vector_ensure_validity_writable(result);
        let validity = f::duckdb_vector_get_validity(result);
        for i in 0..count as usize {
            let slot = (*source.add(i)).cast::<*mut A>();
            let mut state = slot.read_unaligned();
            if state.is_null() {
                state = Box::into_raw(Box::new(A::default()));
                slot.write_unaligned(state);
            }
            let value = (&mut *state).finalize()?;
            let row = offset as usize + i;
            if value.as_ref().is_some_and(|v| {
                !matches!(
                    (spec.output, v),
                    (Type::Int, Output::Int(_))
                        | (Type::Float, Output::Float(_))
                        | (Type::Bytes, Output::Bytes(_))
                )
            }) {
                return Err("invalid aggregate output type");
            }
            match value {
                None => f::duckdb_validity_set_row_invalid(validity, row as u64),
                Some(Output::Int(v)) => {
                    *f::duckdb_vector_get_data(result).cast::<i64>().add(row) = v
                }
                Some(Output::Float(v)) => {
                    *f::duckdb_vector_get_data(result).cast::<f64>().add(row) = v
                }
                Some(Output::Bytes(v)) => f::duckdb_vector_assign_string_element_len(
                    result,
                    row as u64,
                    v.as_ptr().cast(),
                    v.len() as u64,
                ),
            }
        }
        Ok(())
    });
}
fn logical(t: Type) -> f::duckdb_logical_type {
    unsafe {
        f::duckdb_create_logical_type(match t {
            Type::Int => f::DUCKDB_TYPE_DUCKDB_TYPE_BIGINT,
            Type::UInt => f::DUCKDB_TYPE_DUCKDB_TYPE_UBIGINT,
            Type::Float => f::DUCKDB_TYPE_DUCKDB_TYPE_DOUBLE,
            Type::String => f::DUCKDB_TYPE_DUCKDB_TYPE_VARCHAR,
            Type::Bytes => f::DUCKDB_TYPE_DUCKDB_TYPE_BLOB,
        })
    }
}
pub(crate) struct Registration(f::duckdb_aggregate_function_set, CString);
impl Registration {
    pub(crate) fn new(name: &str) -> Result<Self> {
        let name =
            CString::new(name).map_err(|_| Error::Initialization("invalid aggregate name"))?;
        let set = unsafe { f::duckdb_create_aggregate_function_set(name.as_ptr()) };
        if set.is_null() {
            Err(Error::Initialization("aggregate initialization failed"))
        } else {
            Ok(Self(set, name))
        }
    }
    pub(crate) fn add<A: Aggregate>(&mut self, inputs: &[Type], output: Type) -> Result<()> {
        unsafe {
            let mut function = f::duckdb_create_aggregate_function();
            if function.is_null() {
                return Err(Error::Initialization("aggregate initialization failed"));
            }
            f::duckdb_aggregate_function_set_name(function, self.1.as_ptr());
            for &input in inputs {
                let mut t = logical(input);
                f::duckdb_aggregate_function_add_parameter(function, t);
                f::duckdb_destroy_logical_type(&mut t);
            }
            let mut t = logical(output);
            f::duckdb_aggregate_function_set_return_type(function, t);
            f::duckdb_destroy_logical_type(&mut t);
            f::duckdb_aggregate_function_set_special_handling(function);
            f::duckdb_aggregate_function_set_extra_info(
                function,
                Box::into_raw(Box::new(Spec {
                    inputs: inputs.to_vec(),
                    output,
                }))
                .cast(),
                Some(free_spec),
            );
            f::duckdb_aggregate_function_set_functions(
                function,
                Some(size::<A>),
                Some(init::<A>),
                Some(update::<A>),
                Some(combine::<A>),
                Some(finalize::<A>),
            );
            f::duckdb_aggregate_function_set_destructor(function, Some(destroy::<A>));
            let result = f::duckdb_add_aggregate_function_to_set(self.0, function);
            f::duckdb_destroy_aggregate_function(&mut function);
            if result != f::DuckDBSuccess {
                Err(Error::Initialization("aggregate initialization failed"))
            } else {
                Ok(())
            }
        }
    }
    pub(crate) unsafe fn install(&self, connection: f::duckdb_connection) -> Result<()> {
        if unsafe { f::duckdb_register_aggregate_function_set(connection, self.0) }
            == f::DuckDBSuccess
        {
            Ok(())
        } else {
            Err(Error::Initialization("aggregate registration failed"))
        }
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe { f::duckdb_destroy_aggregate_function_set(&mut self.0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct InvalidOutput;
    impl Aggregate for InvalidOutput {
        fn update(&mut self, _: &[Value<'_>]) -> std::result::Result<(), &'static str> {
            Ok(())
        }
        fn combine(&mut self, _: &Self) -> std::result::Result<(), &'static str> {
            Ok(())
        }
        fn finalize(&mut self) -> std::result::Result<Option<Output>, &'static str> {
            Ok(Some(Output::Bytes(vec![1])))
        }
    }
    #[derive(Default)]
    struct Panic;
    impl Aggregate for Panic {
        fn update(&mut self, _: &[Value<'_>]) -> std::result::Result<(), &'static str> {
            panic!("test panic")
        }
        fn combine(&mut self, _: &Self) -> std::result::Result<(), &'static str> {
            Ok(())
        }
        fn finalize(&mut self) -> std::result::Result<Option<Output>, &'static str> {
            Ok(None)
        }
    }
    #[test]
    fn errors_and_panics_do_not_escape_callback_or_corrupt_output() {
        let db = crate::connection::EngineConnection::open(None).unwrap();
        db.register_aggregates(|raw| unsafe {
            let mut bad = Registration::new("test_bad_output")?;
            bad.add::<InvalidOutput>(&[Type::Int], Type::Int)?;
            bad.install(raw)?;
            let mut panic = Registration::new("test_panic")?;
            panic.add::<Panic>(&[Type::Int], Type::Int)?;
            panic.install(raw)
        })
        .unwrap();
        assert!(
            db.query_row("SELECT test_bad_output(x) FROM range(2) t(x)", [], |r| r
                .get::<_, i64>(0))
                .is_err()
        );
        assert!(
            db.query_row("SELECT test_panic(x) FROM range(2) t(x)", [], |r| r
                .get::<_, i64>(0))
                .is_err()
        );
        assert_eq!(
            db.query_row("SELECT 42", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            42
        );
    }
}
