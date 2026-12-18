use arrow_array::{Array, FixedSizeListArray, LargeListArray, ListArray, RecordBatch, StructArray};
use arrow_schema::DataType;

fn contains_array(data_type: &DataType) -> bool {
    match data_type {
        DataType::List(_) | DataType::LargeList(_) | DataType::FixedSizeList(_, _) => true,
        DataType::Struct(fields) => fields.iter().any(|f| contains_array(f.data_type())),
        _ => false,
    }
}

fn valid_elements(values: &dyn Array, start: usize, end: usize) -> bool {
    if values.null_count() == 0 && !contains_array(values.data_type()) {
        return true;
    }
    (start..end).all(|i| !values.is_null(i) && valid_value(values, i))
}

fn valid_value(array: &dyn Array, row: usize) -> bool {
    if array.is_null(row) {
        return true;
    }
    match array.data_type() {
        DataType::List(_) => {
            let array = array.as_any().downcast_ref::<ListArray>().unwrap();
            let offsets = array.value_offsets();
            valid_elements(
                array.values().as_ref(),
                offsets[row] as usize,
                offsets[row + 1] as usize,
            )
        }
        DataType::LargeList(_) => {
            let array = array.as_any().downcast_ref::<LargeListArray>().unwrap();
            let offsets = array.value_offsets();
            valid_elements(
                array.values().as_ref(),
                offsets[row] as usize,
                offsets[row + 1] as usize,
            )
        }
        DataType::FixedSizeList(_, size) => {
            let array = array.as_any().downcast_ref::<FixedSizeListArray>().unwrap();
            let start = array.value_offset_at(row);
            valid_elements(array.values().as_ref(), start, start + *size as usize)
        }
        DataType::Struct(fields) => {
            let array = array.as_any().downcast_ref::<StructArray>().unwrap();
            fields.iter().enumerate().all(|(i, field)| {
                !contains_array(field.data_type()) || valid_value(array.column(i).as_ref(), row)
            })
        }
        _ => true,
    }
}

pub fn validate(batch: &RecordBatch) -> bq_engine::Result<()> {
    for column in batch.columns() {
        if contains_array(column.data_type())
            && (0..column.len()).any(|row| !valid_value(column.as_ref(), row))
        {
            return Err(bq_engine::Error::InvalidQuery(
                "Array cannot have a null element".into(),
            ));
        }
    }
    Ok(())
}

pub fn validate_rows(
    schema: &serde_json::Value,
    rows: &[serde_json::Value],
) -> bq_engine::Result<()> {
    fn valid(field: &serde_json::Value, value: &serde_json::Value) -> bool {
        if field["mode"] == "REPEATED" {
            return value.as_array().is_none_or(|values| {
                values
                    .iter()
                    .all(|value| !value.is_null() && valid_struct(field, value))
            });
        }
        valid_struct(field, value)
    }
    fn valid_struct(field: &serde_json::Value, value: &serde_json::Value) -> bool {
        value.is_null()
            || field["fields"].as_array().is_none_or(|fields| {
                fields.iter().all(|child| {
                    let name = child["name"].as_str().unwrap_or("");
                    valid(child, &value[name])
                })
            })
    }
    if schema["fields"].as_array().is_some_and(|fields| {
        rows.iter().any(|row| {
            fields.iter().any(|field| {
                let name = field["name"].as_str().unwrap_or("");
                !valid(field, &row[name])
            })
        })
    }) {
        return Err(bq_engine::Error::InvalidQuery(
            "Array cannot have a null element".into(),
        ));
    }
    Ok(())
}
