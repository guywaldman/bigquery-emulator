use duckdb::{
    Connection,
    arrow::{
        array::{Array, BinaryArray, Int64Array, RecordBatch},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};
use zetasketch::HyperLogLogPlusPlus;

struct Extract<const SAFE: bool>;

impl<const SAFE: bool> VArrowScalar for Extract<SAFE> {
    type State = ();

    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary],
            DataType::Int64,
        )]
    }

    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let sketches = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let mut counts = Vec::with_capacity(sketches.len());
        let mut input_bytes = 0usize;
        for i in 0..sketches.len() {
            if sketches.is_null(i) {
                counts.push(None);
                continue;
            }
            let bytes = sketches.value(i);
            input_bytes = input_bytes
                .checked_add(bytes.len())
                .ok_or("HLL input exceeds work limit")?;
            if input_bytes > 256 * 1024 * 1024 {
                return Err("HLL input exceeds work limit".into());
            }
            if bytes.len() > 32 * 1024 * 1024 {
                return Err("HLL sketch exceeds size limit".into());
            }
            match HyperLogLogPlusPlus::from_bytes(bytes) {
                Ok(mut sketch) => counts.push(Some(sketch.estimate())),
                Err(_) if SAFE => counts.push(None),
                Err(_) => return Err("invalid HLL sketch".into()),
            }
        }
        Ok(Arc::new(Int64Array::from(counts)))
    }
}

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Extract<false>>("bq_hll_extract")?;
    db.register_scalar_function::<Extract<true>>("bq_hll_safe_extract")
}

#[derive(Default)]
struct Init<const KIND: u8> {
    sketch: Option<HyperLogLogPlusPlus>,
    precision: Option<i32>,
}
impl<const KIND: u8> crate::aggregate::Aggregate for Init<KIND> {
    fn update(
        &mut self,
        args: &[crate::aggregate::Value<'_>],
    ) -> std::result::Result<(), &'static str> {
        use crate::aggregate::Value;
        let [value, Value::Int(precision)] = args else {
            return Err("invalid HLL precision");
        };
        let precision = i32::try_from(*precision).map_err(|_| "invalid HLL precision")?;
        if !(10..=24).contains(&precision) || self.precision.is_some_and(|p| p != precision) {
            return Err("invalid HLL precision");
        }
        self.precision = Some(precision);
        if matches!(value, Value::Null) {
            return Ok(());
        }
        if self.sketch.is_none() {
            self.sketch = Some(
                if KIND == 0 {
                    HyperLogLogPlusPlus::for_longs(precision)
                } else {
                    HyperLogLogPlusPlus::for_strings(precision)
                }
                .map_err(|_| "invalid HLL precision")?,
            );
        }
        let sketch = self.sketch.as_mut().ok_or("invalid HLL state")?;
        match (KIND, value) {
            (0, Value::Int(v)) => sketch.add_long(*v),
            (1, Value::String(v)) => sketch.add_str(v),
            (2, Value::Bytes(v)) => sketch.add_bytes(v),
            _ => return Err("invalid HLL input"),
        }
        .map_err(|_| "invalid HLL input")
    }
    fn combine(&mut self, other: &Self) -> std::result::Result<(), &'static str> {
        if self
            .precision
            .zip(other.precision)
            .is_some_and(|(a, b)| a != b)
        {
            return Err("invalid HLL precision");
        }
        self.precision = self.precision.or(other.precision);
        if let Some(src) = &other.sketch {
            if let Some(dst) = &mut self.sketch {
                dst.merge_ref(src)
                    .map_err(|_| "incompatible HLL sketches")?;
            } else {
                self.sketch = Some(src.clone());
            }
        }
        Ok(())
    }
    fn finalize(&mut self) -> std::result::Result<Option<crate::aggregate::Output>, &'static str> {
        Ok(self
            .sketch
            .as_mut()
            .map(|s| crate::aggregate::Output::Bytes(s.serialize())))
    }
}
#[derive(Default)]
struct Merge<const COUNT: bool> {
    sketch: Option<HyperLogLogPlusPlus>,
}
impl<const COUNT: bool> crate::aggregate::Aggregate for Merge<COUNT> {
    fn input_budget() -> Option<usize> {
        Some(256 * 1024 * 1024)
    }
    fn update(
        &mut self,
        args: &[crate::aggregate::Value<'_>],
    ) -> std::result::Result<(), &'static str> {
        use crate::aggregate::Value;
        match args {
            [Value::Null] => Ok(()),
            [Value::Bytes(bytes)] => {
                if bytes.len() > 32 * 1024 * 1024 {
                    return Err("HLL sketch exceeds size limit");
                }
                let other =
                    HyperLogLogPlusPlus::from_bytes(bytes).map_err(|_| "invalid HLL sketch")?;
                if let Some(sketch) = &mut self.sketch {
                    sketch
                        .merge(other)
                        .map_err(|_| "incompatible HLL sketches")?;
                } else {
                    self.sketch = Some(other);
                }
                Ok(())
            }
            _ => Err("invalid HLL input"),
        }
    }
    fn combine(&mut self, other: &Self) -> std::result::Result<(), &'static str> {
        if let Some(src) = &other.sketch {
            if let Some(dst) = &mut self.sketch {
                dst.merge_ref(src)
                    .map_err(|_| "incompatible HLL sketches")?;
            } else {
                self.sketch = Some(src.clone());
            }
        }
        Ok(())
    }
    fn finalize(&mut self) -> std::result::Result<Option<crate::aggregate::Output>, &'static str> {
        use crate::aggregate::Output;
        if COUNT {
            Ok(Some(Output::Int(
                self.sketch.as_mut().map_or(0, |s| s.estimate()),
            )))
        } else {
            Ok(self.sketch.as_mut().map(|s| Output::Bytes(s.serialize())))
        }
    }
}
pub(crate) unsafe fn install_aggregates(
    connection: duckdb::ffi::duckdb_connection,
) -> crate::Result<()> {
    use crate::aggregate::{Registration, Type};
    let mut init = Registration::new("bq_hll_init")?;
    init.add::<Init<0>>(&[Type::Int, Type::Int], Type::Bytes)?;
    init.add::<Init<1>>(&[Type::String, Type::Int], Type::Bytes)?;
    init.add::<Init<2>>(&[Type::Bytes, Type::Int], Type::Bytes)?;
    unsafe {
        init.install(connection)?;
    }
    let mut merge = Registration::new("bq_hll_merge")?;
    merge.add::<Merge<true>>(&[Type::Bytes], Type::Int)?;
    unsafe {
        merge.install(connection)?;
    }
    let mut partial = Registration::new("bq_hll_merge_partial")?;
    partial.add::<Merge<false>>(&[Type::Bytes], Type::Bytes)?;
    unsafe {
        partial.install(connection)?;
    }
    Ok(())
}
