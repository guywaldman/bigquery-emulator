use arrow_array::{
    Array, ArrayRef, IntervalMonthDayNanoArray, LargeListArray, ListArray, StringArray, StructArray,
};
use arrow_schema::{DataType, IntervalUnit};
use std::sync::Arc;

fn contains_interval(data_type: &DataType) -> bool {
    match data_type {
        DataType::Interval(IntervalUnit::MonthDayNano) => true,
        DataType::List(field) | DataType::LargeList(field) => contains_interval(field.data_type()),
        DataType::Struct(fields) => fields
            .iter()
            .any(|field| contains_interval(field.data_type())),
        _ => false,
    }
}

pub(super) fn convert(array: &ArrayRef) -> Option<ArrayRef> {
    match array.data_type() {
        DataType::Interval(IntervalUnit::MonthDayNano) => {
            let values = array.as_any().downcast_ref::<IntervalMonthDayNanoArray>()?;
            Some(Arc::new(StringArray::from_iter((0..values.len()).map(
                |i| {
                    (!values.is_null(i)).then(|| {
                        let v = values.value(i);
                        super::interval_text(v.months, v.days, i128::from(v.nanoseconds))
                    })
                },
            ))))
        }
        DataType::List(field) => {
            let list = array.as_any().downcast_ref::<ListArray>()?;
            let values = convert(list.values())?;
            let field = Arc::new(
                field
                    .as_ref()
                    .clone()
                    .with_data_type(values.data_type().clone()),
            );
            Some(Arc::new(ListArray::new(
                field,
                list.offsets().clone(),
                values,
                list.nulls().cloned(),
            )))
        }
        DataType::LargeList(field) => {
            let list = array.as_any().downcast_ref::<LargeListArray>()?;
            let values = convert(list.values())?;
            let field = Arc::new(
                field
                    .as_ref()
                    .clone()
                    .with_data_type(values.data_type().clone()),
            );
            Some(Arc::new(LargeListArray::new(
                field,
                list.offsets().clone(),
                values,
                list.nulls().cloned(),
            )))
        }
        DataType::Struct(fields) => {
            if !fields
                .iter()
                .any(|field| contains_interval(field.data_type()))
            {
                return None;
            }
            let values = array.as_any().downcast_ref::<StructArray>()?;
            let mut changed = false;
            let columns: Vec<_> = values
                .columns()
                .iter()
                .map(|a| match convert(a) {
                    Some(v) => {
                        changed = true;
                        v
                    }
                    None => a.clone(),
                })
                .collect();
            if !changed {
                return None;
            }
            let fields = fields
                .iter()
                .zip(&columns)
                .map(|(f, a)| Arc::new(f.as_ref().clone().with_data_type(a.data_type().clone())))
                .collect::<Vec<_>>();
            Some(Arc::new(StructArray::new(
                fields.into(),
                columns,
                values.nulls().cloned(),
            )))
        }
        _ => None,
    }
}
