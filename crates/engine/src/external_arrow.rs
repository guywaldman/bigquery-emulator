use std::sync::Arc;

use arrow_array::{
    Array, ArrayRef, Decimal256Array, LargeListArray, ListArray, RecordBatch, RecordBatchOptions,
    StringArray, StructArray,
};
use arrow_schema::{DataType, Schema};
use duckdb::arrow::datatypes::i256;

use crate::{Error, Result, bignumeric::parse_scaled};

pub fn external_arrow_batch(batch: &RecordBatch) -> Result<RecordBatch> {
    if !batch
        .schema()
        .fields()
        .iter()
        .any(|f| contains_bignumeric(f.data_type()))
    {
        return Ok(batch.clone());
    }
    let columns = batch
        .columns()
        .iter()
        .map(convert)
        .collect::<Result<Vec<_>>>()?;
    let fields = batch
        .schema()
        .fields()
        .iter()
        .zip(&columns)
        .map(|(field, array)| {
            Arc::new(
                field
                    .as_ref()
                    .clone()
                    .with_data_type(array.data_type().clone()),
            )
        })
        .collect::<Vec<_>>();
    let schema = Arc::new(Schema::new_with_metadata(
        fields,
        batch.schema().metadata().clone(),
    ));
    RecordBatch::try_new_with_options(
        schema,
        columns,
        &RecordBatchOptions::new().with_row_count(Some(batch.num_rows())),
    )
    .map_err(|_| Error::Internal("Failed to convert result values".into()))
}

fn contains_bignumeric(data_type: &DataType) -> bool {
    match data_type {
        DataType::Struct(fields) => {
            fields.len() == 1
                && fields[0].name() == "__bq_bignumeric"
                && fields[0].data_type() == &DataType::Utf8
                || fields.iter().any(|f| contains_bignumeric(f.data_type()))
        }
        DataType::List(field) | DataType::LargeList(field) => {
            contains_bignumeric(field.data_type())
        }
        _ => false,
    }
}

fn convert(array: &ArrayRef) -> Result<ArrayRef> {
    if !contains_bignumeric(array.data_type()) {
        return Ok(array.clone());
    }
    match array.data_type() {
        DataType::Struct(fields)
            if fields.len() == 1
                && fields[0].name() == "__bq_bignumeric"
                && fields[0].data_type() == &DataType::Utf8 =>
        {
            let s = array.as_any().downcast_ref::<StructArray>().unwrap();
            let values = s.column(0).as_any().downcast_ref::<StringArray>().unwrap();
            let mut result = Vec::with_capacity(s.len());
            for i in 0..s.len() {
                if s.is_null(i) || values.is_null(i) {
                    result.push(None);
                    continue;
                }
                let n = parse_scaled(values.value(i), false)
                    .ok_or_else(|| Error::Invalid("invalid BIGNUMERIC".into()))?
                    .to_string();
                if n.trim_start_matches('-').len() > 76 {
                    return Err(Error::Invalid(
                        "BIGNUMERIC exceeds Arrow Decimal256 precision 76".into(),
                    ));
                }
                result
                    .push(Some(n.parse::<i256>().map_err(|_| {
                        Error::Invalid("invalid BIGNUMERIC value".into())
                    })?));
            }
            let out = Decimal256Array::from(result)
                .with_precision_and_scale(76, 38)
                .map_err(|_| Error::Internal("Failed to convert decimal values".into()))?;
            Ok(Arc::new(out))
        }
        DataType::Struct(fields) => {
            let s = array.as_any().downcast_ref::<StructArray>().unwrap();
            let cols = s
                .columns()
                .iter()
                .map(convert)
                .collect::<Result<Vec<_>>>()?;
            let fields = fields
                .iter()
                .zip(&cols)
                .map(|(f, a)| Arc::new(f.as_ref().clone().with_data_type(a.data_type().clone())))
                .collect::<Vec<_>>();
            Ok(Arc::new(StructArray::new(
                fields.into(),
                cols,
                s.nulls().cloned(),
            )))
        }
        DataType::List(field) => {
            let list = array.as_any().downcast_ref::<ListArray>().unwrap();
            let values = convert(list.values())?;
            let field = Arc::new(
                field
                    .as_ref()
                    .clone()
                    .with_data_type(values.data_type().clone()),
            );
            Ok(Arc::new(ListArray::new(
                field,
                list.offsets().clone(),
                values,
                list.nulls().cloned(),
            )))
        }
        DataType::LargeList(field) => {
            let list = array.as_any().downcast_ref::<LargeListArray>().unwrap();
            let values = convert(list.values())?;
            let field = Arc::new(
                field
                    .as_ref()
                    .clone()
                    .with_data_type(values.data_type().clone()),
            );
            Ok(Arc::new(LargeListArray::new(
                field,
                list.offsets().clone(),
                values,
                list.nulls().cloned(),
            )))
        }
        _ => Ok(array.clone()),
    }
}
