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

struct Extract;

impl VArrowScalar for Extract {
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
        for i in 0..sketches.len() {
            if sketches.is_null(i) {
                counts.push(None);
                continue;
            }
            let bytes = sketches.value(i);
            if bytes.len() > 32 * 1024 * 1024 {
                return Err("HLL sketch exceeds size limit".into());
            }
            let mut sketch =
                HyperLogLogPlusPlus::from_bytes(bytes).map_err(|_| "invalid HLL sketch")?;
            counts.push(Some(sketch.estimate()));
        }
        Ok(Arc::new(Int64Array::from(counts)))
    }
}

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Extract>("bq_hll_extract")
}
