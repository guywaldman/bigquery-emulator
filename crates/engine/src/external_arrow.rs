use std::sync::Arc;

use arrow_array::{
    Array, ArrayRef, Decimal128Array, Decimal256Array, LargeListArray, ListArray, RecordBatch,
    RecordBatchOptions, StringArray, StructArray, TimestampMicrosecondArray,
};
use arrow_schema::{DataType, Schema};
use duckdb::arrow::datatypes::i256;

use crate::{Error, Result, bignumeric::parse_scaled};

fn json_list_extensions_batch(batch: RecordBatch) -> Result<RecordBatch> {
    let fields = batch
        .schema()
        .fields()
        .iter()
        .map(|field| {
            let (child, large) = match field.data_type() {
                DataType::List(child) => (child, false),
                DataType::LargeList(child) => (child, true),
                _ => return field.clone(),
            };
            if !child
                .metadata()
                .get("bq.logical_type")
                .is_some_and(|v| v == "JSON")
            {
                return field.clone();
            }
            let mut metadata = child.metadata().clone();
            metadata.remove("bq.logical_type");
            metadata.insert("ARROW:extension:name", "google:sqlType:json");
            let child = Arc::new(child.as_ref().clone().with_metadata(metadata));
            Arc::new(field.as_ref().clone().with_data_type(if large {
                DataType::LargeList(child)
            } else {
                DataType::List(child)
            }))
        })
        .collect::<Vec<_>>();
    if fields
        .iter()
        .zip(batch.schema().fields())
        .all(|(a, b)| a == b)
    {
        return Ok(batch);
    }
    let columns = batch
        .columns()
        .iter()
        .zip(&fields)
        .map(|(column, field)| {
            if column.data_type() == field.data_type() {
                return Ok(column.clone());
            }
            let data = column
                .to_data()
                .into_builder()
                .data_type(field.data_type().clone())
                .build()
                .map_err(|_| Error::Internal("Failed to convert JSON array".into()))?;
            Ok(arrow_array::make_array(data))
        })
        .collect::<Result<Vec<_>>>()?;
    let schema = Arc::new(Schema::new_with_metadata(
        fields,
        batch.schema().metadata().clone(),
    ));
    RecordBatch::try_new_with_options(
        schema,
        columns,
        &RecordBatchOptions::new().with_row_count(Some(batch.num_rows())),
    )
    .map_err(|_| Error::Internal("Failed to convert JSON array".into()))
}

pub fn external_arrow_batch(batch: &RecordBatch) -> Result<RecordBatch> {
    external_arrow_batch_with_precision(batch, false)
}

pub fn external_arrow_batch_with_precision(
    batch: &RecordBatch,
    picoseconds: bool,
) -> Result<RecordBatch> {
    let renamed = json_list_extensions_batch(anonymous_names_batch(batch)?)?;
    let renamed = if renamed.schema().fields().iter().any(|field| {
        matches!(field.data_type(), DataType::Timestamp(_, None))
            || field
                .metadata()
                .get("bq.logical_type")
                .is_some_and(|value| value == "JSON" || value == "GEOGRAPHY")
    }) {
        let fields = renamed
            .schema()
            .fields()
            .iter()
            .map(|field| {
                let mut metadata = field.metadata().clone();
                if metadata
                    .get("bq.logical_type")
                    .is_some_and(|value| value == "JSON")
                {
                    metadata.remove("bq.logical_type");
                    metadata.insert("ARROW:extension:name", "google:sqlType:json");
                }
                if metadata
                    .get("bq.logical_type")
                    .is_some_and(|value| value == "GEOGRAPHY")
                {
                    metadata.remove("bq.logical_type");
                    metadata.insert("ARROW:extension:name", "google:sqlType:geography");
                    metadata.insert("ARROW:extension:metadata", r#"{"encoding": "WKT"}"#);
                }
                if matches!(field.data_type(), DataType::Timestamp(_, None)) {
                    metadata.insert("ARROW:extension:name", "google:sqlType:datetime");
                }
                Arc::new(field.as_ref().clone().with_metadata(metadata))
            })
            .collect::<Vec<_>>();
        let schema = Arc::new(Schema::new_with_metadata(
            fields,
            renamed.schema().metadata().clone(),
        ));
        RecordBatch::try_new_with_options(
            schema,
            renamed.columns().to_vec(),
            &RecordBatchOptions::new().with_row_count(Some(renamed.num_rows())),
        )
        .map_err(|_| Error::Internal("Failed to convert result values".into()))?
    } else {
        renamed
    };
    let batch = &renamed;
    if !batch
        .schema()
        .fields()
        .iter()
        .any(|f| contains_conversion(f.data_type()))
    {
        return Ok(batch.clone());
    }
    let columns = batch
        .columns()
        .iter()
        .map(|column| convert(column, picoseconds))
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

fn contains_conversion(data_type: &DataType) -> bool {
    match data_type {
        DataType::Struct(fields) => {
            (fields.len() == 1 && fields[0].name() == "__bq_timestamp_picos")
                || fields.len() == 1
                    && fields[0].name() == "__bq_bignumeric"
                    && fields[0].data_type() == &DataType::Utf8
                || (fields.len() == 2
                    && fields[0].name() == "__bq_range_start"
                    && fields[1].name() == "__bq_range_end")
                || fields.iter().any(|f| contains_conversion(f.data_type()))
        }
        DataType::List(field) | DataType::LargeList(field) => {
            contains_conversion(field.data_type())
        }
        _ => false,
    }
}

fn convert(array: &ArrayRef, picoseconds: bool) -> Result<ArrayRef> {
    if !contains_conversion(array.data_type()) {
        return Ok(array.clone());
    }
    match array.data_type() {
        DataType::Struct(fields)
            if fields.len() == 1 && fields[0].name() == "__bq_timestamp_picos" =>
        {
            let input = array.as_any().downcast_ref::<StructArray>().unwrap();
            let values = input
                .column(0)
                .as_any()
                .downcast_ref::<Decimal128Array>()
                .ok_or_else(|| Error::Internal("Invalid timestamp storage".into()))?;
            if picoseconds {
                let strings = (0..input.len())
                    .map(|i| {
                        if input.is_null(i) || values.is_null(i) {
                            Ok(None)
                        } else {
                            crate::temporal::format_pico_timestamp(values.value(i))
                                .map(Some)
                                .ok_or_else(|| Error::Invalid("Invalid timestamp value".into()))
                        }
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(Arc::new(StringArray::from(strings)))
            } else {
                let micros = (0..input.len())
                    .map(|i| {
                        if input.is_null(i) || values.is_null(i) {
                            Ok(None)
                        } else {
                            i64::try_from(values.value(i).div_euclid(1_000_000))
                                .map(Some)
                                .map_err(|_| Error::Invalid("Invalid timestamp value".into()))
                        }
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(Arc::new(
                    TimestampMicrosecondArray::from(micros).with_timezone("UTC"),
                ))
            }
        }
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
                .map(|column| convert(column, picoseconds))
                .collect::<Result<Vec<_>>>()?;
            let is_range = fields.len() == 2
                && fields[0].name() == "__bq_range_start"
                && fields[1].name() == "__bq_range_end";
            let fields = fields
                .iter()
                .zip(&cols)
                .enumerate()
                .map(|(index, (f, a))| {
                    let field = f.as_ref().clone().with_data_type(a.data_type().clone());
                    Arc::new(if is_range {
                        field.with_name(if index == 0 { "start" } else { "end" })
                    } else {
                        field
                    })
                })
                .collect::<Vec<_>>();
            Ok(Arc::new(StructArray::new(
                fields.into(),
                cols,
                s.nulls().cloned(),
            )))
        }
        DataType::List(field) => {
            let list = array.as_any().downcast_ref::<ListArray>().unwrap();
            let values = convert(list.values(), picoseconds)?;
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
            let values = convert(list.values(), picoseconds)?;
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

pub(crate) fn anonymous_names_batch(batch: &RecordBatch) -> Result<RecordBatch> {
    fn needs(data_type: &DataType) -> bool {
        match data_type {
            DataType::Struct(fields) => {
                (fields.len() == 2
                    && fields[0].name() == "__bq_range_start"
                    && fields[1].name() == "__bq_range_end")
                    || fields
                        .iter()
                        .any(|f| anonymous_name(f.name()).is_some() || needs(f.data_type()))
            }
            DataType::List(f) | DataType::LargeList(f) => needs(f.data_type()),
            _ => false,
        }
    }
    fn rename(array: &ArrayRef) -> Result<ArrayRef> {
        if !needs(array.data_type()) {
            return Ok(array.clone());
        }
        match array.data_type() {
            DataType::Struct(fields) => {
                let s = array.as_any().downcast_ref::<StructArray>().unwrap();
                let cols = s.columns().iter().map(rename).collect::<Result<Vec<_>>>()?;
                let is_range = fields.len() == 2
                    && fields[0].name() == "__bq_range_start"
                    && fields[1].name() == "__bq_range_end";
                let fields = fields
                    .iter()
                    .zip(&cols)
                    .enumerate()
                    .map(|(index, (f, a))| {
                        let f = f.as_ref().clone().with_data_type(a.data_type().clone());
                        Arc::new(if is_range {
                            f.with_name(if index == 0 { "start" } else { "end" })
                        } else if let Some(name) = anonymous_name(f.name()) {
                            f.with_name(name)
                        } else {
                            f
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(Arc::new(StructArray::new(
                    fields.into(),
                    cols,
                    s.nulls().cloned(),
                )))
            }
            DataType::List(field) => {
                let a = array.as_any().downcast_ref::<ListArray>().unwrap();
                let values = rename(a.values())?;
                let field = Arc::new(
                    field
                        .as_ref()
                        .clone()
                        .with_data_type(values.data_type().clone()),
                );
                Ok(Arc::new(ListArray::new(
                    field,
                    a.offsets().clone(),
                    values,
                    a.nulls().cloned(),
                )))
            }
            DataType::LargeList(field) => {
                let a = array.as_any().downcast_ref::<LargeListArray>().unwrap();
                let values = rename(a.values())?;
                let field = Arc::new(
                    field
                        .as_ref()
                        .clone()
                        .with_data_type(values.data_type().clone()),
                );
                Ok(Arc::new(LargeListArray::new(
                    field,
                    a.offsets().clone(),
                    values,
                    a.nulls().cloned(),
                )))
            }
            _ => Ok(array.clone()),
        }
    }
    if !batch.schema().fields().iter().any(|f| needs(f.data_type())) {
        return Ok(batch.clone());
    }
    let columns = batch
        .columns()
        .iter()
        .map(rename)
        .collect::<Result<Vec<_>>>()?;
    let fields = batch
        .schema()
        .fields()
        .iter()
        .zip(&columns)
        .map(|(f, a)| Arc::new(f.as_ref().clone().with_data_type(a.data_type().clone())))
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
    .map_err(|_| Error::Internal("Failed to rename result fields".into()))
}

pub(crate) fn anonymous_name(name: &str) -> Option<String> {
    let index = name.strip_prefix("__bq_anon_")?.parse::<usize>().ok()?;
    Some(format!("_field_{}", index.checked_add(1)?))
}
