use crate::{Error, Result};
use arrow_array::RecordBatch;
use arrow_ipc::writer::{DictionaryTracker, IpcDataGenerator, IpcWriteOptions, write_message};

pub fn schema(batch: &RecordBatch) -> Result<Vec<u8>> {
    let options = IpcWriteOptions::default();
    let generator = IpcDataGenerator::default();
    let mut tracker = DictionaryTracker::new(false);
    let mut bytes = Vec::new();
    write_message(
        &mut bytes,
        generator.schema_to_bytes_with_dictionary_tracker(&batch.schema(), &mut tracker, &options),
        &options,
    )
    .map_err(|_| Error::Internal("Arrow schema serialization failed".into()))?;
    Ok(bytes)
}

pub fn batch(
    batch: &RecordBatch,
    compression: Option<arrow_ipc::CompressionType>,
) -> Result<Vec<u8>> {
    let error = || Error::Internal("Arrow batch serialization failed".into());
    let options = IpcWriteOptions::default()
        .try_with_compression(compression)
        .map_err(|_| error())?;
    let generator = IpcDataGenerator::default();
    let mut tracker = DictionaryTracker::new(false);
    let mut bytes = Vec::new();
    let (dicts, encoded) = generator
        .encode(batch, &mut tracker, &options, &mut Default::default())
        .map_err(|_| error())?;
    if !dicts.is_empty() {
        return Err(error());
    }
    write_message(&mut bytes, encoded, &options).map_err(|_| error())?;
    Ok(bytes)
}
