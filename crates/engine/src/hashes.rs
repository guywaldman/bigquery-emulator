use duckdb::{
    Connection,
    arrow::{
        array::{Array, BinaryArray, BinaryBuilder, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use md5::Digest as _;
use sha2::Digest as _;
use std::{error::Error, sync::Arc};

fn values(input: &dyn Array) -> impl Iterator<Item = Option<&[u8]>> {
    let strings = input.as_any().downcast_ref::<StringArray>();
    let bytes = input.as_any().downcast_ref::<BinaryArray>();
    (0..input.len()).map(move |i| {
        if input.is_null(i) {
            None
        } else if let Some(strings) = strings {
            Some(strings.value(i).as_bytes())
        } else {
            Some(bytes.unwrap().value(i))
        }
    })
}

macro_rules! hash {
    ($name:ident, $digest:ty) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                [DataType::Utf8, DataType::Binary]
                    .into_iter()
                    .map(|input| ArrowFunctionSignature::exact(vec![input], DataType::Binary))
                    .collect()
            }
            fn invoke(_: &(), batch: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                let mut result = BinaryBuilder::new();
                for value in values(batch.column(0).as_ref()) {
                    match value {
                        Some(value) => result.append_value(<$digest>::digest(value)),
                        None => result.append_null(),
                    }
                }
                Ok(Arc::new(result.finish()))
            }
        }
    };
}
hash!(Md5, md5::Md5);
hash!(Sha1, sha1::Sha1);
hash!(Sha256, sha2::Sha256);
hash!(Sha512, sha2::Sha512);

struct Fingerprint;
impl VArrowScalar for Fingerprint {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|input| ArrowFunctionSignature::exact(vec![input], DataType::Int64))
            .collect()
    }
    fn invoke(_: &(), batch: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        Ok(Arc::new(Int64Array::from_iter(
            values(batch.column(0).as_ref())
                .map(|value| value.map(|v| farmhash::fingerprint64(v) as i64)),
        )))
    }
}

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Fingerprint>("bq_fingerprint")?;
    db.register_scalar_function::<Md5>("bq_hash_md5")?;
    db.register_scalar_function::<Sha1>("bq_hash_sha1")?;
    db.register_scalar_function::<Sha256>("bq_hash_sha256")?;
    db.register_scalar_function::<Sha512>("bq_hash_sha512")?;
    db.execute_batch(
        "CREATE SCHEMA IF NOT EXISTS bq_internal;
        CREATE OR REPLACE MACRO bq_internal.farm_fingerprint(x) AS bq_fingerprint(x);
        CREATE OR REPLACE MACRO bq_internal.md5(x) AS bq_hash_md5(x);
        CREATE OR REPLACE MACRO bq_internal.sha1(x) AS bq_hash_sha1(x);
        CREATE OR REPLACE MACRO bq_internal.sha256(x) AS bq_hash_sha256(x);
        CREATE OR REPLACE MACRO bq_internal.sha512(x) AS bq_hash_sha512(x)",
    )
}
