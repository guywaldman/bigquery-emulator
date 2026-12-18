use duckdb::{
    Connection,
    arrow::{
        array::{Array, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};

struct CaptureCount;
impl VArrowScalar for CaptureCount {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let patterns = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut counts = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if patterns.is_null(i) {
                counts.push(None);
                continue;
            }
            let mut chars = patterns.value(i).chars().peekable();
            let mut escaped = false;
            let mut class = false;
            let mut quoted = false;
            let mut count = 0;
            while let Some(c) = chars.next() {
                if escaped {
                    if !class && c == 'Q' {
                        quoted = true;
                    }
                    if quoted && c == 'E' {
                        quoted = false;
                    }
                    escaped = false;
                    continue;
                }
                if c == '\\' {
                    escaped = true;
                    continue;
                }
                if quoted {
                    continue;
                }
                if c == '[' && !class {
                    class = true;
                    continue;
                }
                if c == ']' && class {
                    class = false;
                    continue;
                }
                if c == '(' && !class {
                    let capture = if chars.peek() == Some(&'?') {
                        let mut next = chars.clone();
                        next.next();
                        matches!(next.next(), Some('P' | '<'))
                    } else {
                        true
                    };
                    if capture {
                        count += 1;
                    }
                }
            }
            if count > 1 {
                return Err("Regular expression has more than one capturing group".into());
            }
            counts.push(Some(count));
        }
        Ok(Arc::new(Int64Array::from(counts)))
    }
}
pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<CaptureCount>("bq_regex_capture_count")
}
