use arrow_array::{Array, ArrayRef, LargeListArray, ListArray, StructArray};
use arrow_schema::{DataType, Field};
use duckdb::core::{LogicalTypeHandle, LogicalTypeId};
use std::sync::Arc;

pub(super) fn contains(typ: &LogicalTypeHandle) -> bool {
    if typ
        .get_alias()
        .is_some_and(|name| name.eq_ignore_ascii_case("JSON"))
    {
        return true;
    }
    match typ.id() {
        LogicalTypeId::List => contains(&typ.child(0)),
        LogicalTypeId::Struct => (0..typ.num_children()).any(|i| contains(&typ.child(i))),
        _ => false,
    }
}

pub(super) fn annotate(field: &Field, typ: &LogicalTypeHandle) -> Field {
    if !contains(typ) {
        return field.clone();
    }
    if typ
        .get_alias()
        .is_some_and(|name| name.eq_ignore_ascii_case("JSON"))
    {
        let mut metadata = field.metadata().clone();
        metadata.insert("bq.logical_type", "JSON");
        return field.clone().with_metadata(metadata);
    }
    match (field.data_type(), typ.id()) {
        (DataType::List(child), LogicalTypeId::List) => field
            .clone()
            .with_data_type(DataType::List(Arc::new(annotate(child, &typ.child(0))))),
        (DataType::LargeList(child), LogicalTypeId::List) => {
            field
                .clone()
                .with_data_type(DataType::LargeList(Arc::new(annotate(
                    child,
                    &typ.child(0),
                ))))
        }
        (DataType::Struct(fields), LogicalTypeId::Struct) if fields.len() == typ.num_children() => {
            let fields = fields
                .iter()
                .enumerate()
                .map(|(i, field)| Arc::new(annotate(field, &typ.child(i))))
                .collect::<Vec<_>>();
            field
                .clone()
                .with_data_type(DataType::Struct(fields.into()))
        }
        _ => field.clone(),
    }
}

fn has_metadata(field: &Field) -> bool {
    field
        .metadata()
        .get("bq.logical_type")
        .is_some_and(|v| v == "JSON")
        || match field.data_type() {
            DataType::List(child) | DataType::LargeList(child) => has_metadata(child),
            DataType::Struct(fields) => fields.iter().any(|field| has_metadata(field)),
            _ => false,
        }
}

pub(super) fn extension(field: &Arc<Field>) -> Arc<Field> {
    if !has_metadata(field) {
        return field.clone();
    }
    let mut result = field.as_ref().clone();
    if result
        .metadata()
        .get("bq.logical_type")
        .is_some_and(|v| v == "JSON")
    {
        let mut metadata = result.metadata().clone();
        metadata.remove("bq.logical_type");
        metadata.insert("ARROW:extension:name", "google:sqlType:json");
        result = result.with_metadata(metadata);
    }
    let typ = match result.data_type() {
        DataType::List(child) => Some(DataType::List(extension(child))),
        DataType::LargeList(child) => Some(DataType::LargeList(extension(child))),
        DataType::Struct(fields) => Some(DataType::Struct(
            fields.iter().map(extension).collect::<Vec<_>>().into(),
        )),
        _ => None,
    };
    Arc::new(if let Some(typ) = typ {
        result.with_data_type(typ)
    } else {
        result
    })
}

pub(super) fn retype(array: &ArrayRef, typ: &DataType) -> crate::Result<ArrayRef> {
    if array.data_type() == typ {
        return Ok(array.clone());
    }
    let invalid = || crate::Error::Internal("Invalid JSON array".into());
    match typ {
        DataType::List(field) => {
            let list = array
                .as_any()
                .downcast_ref::<ListArray>()
                .ok_or_else(invalid)?;
            let values = retype(list.values(), field.data_type())?;
            Ok(Arc::new(ListArray::new(
                field.clone(),
                list.offsets().clone(),
                values,
                list.nulls().cloned(),
            )))
        }
        DataType::LargeList(field) => {
            let list = array
                .as_any()
                .downcast_ref::<LargeListArray>()
                .ok_or_else(invalid)?;
            let values = retype(list.values(), field.data_type())?;
            Ok(Arc::new(LargeListArray::new(
                field.clone(),
                list.offsets().clone(),
                values,
                list.nulls().cloned(),
            )))
        }
        DataType::Struct(fields) => {
            let values = array
                .as_any()
                .downcast_ref::<StructArray>()
                .ok_or_else(invalid)?;
            if fields.len() != values.num_columns() {
                return Err(invalid());
            }
            let columns = values
                .columns()
                .iter()
                .zip(fields)
                .map(|(array, field)| retype(array, field.data_type()))
                .collect::<crate::Result<Vec<_>>>()?;
            Ok(Arc::new(StructArray::new(
                fields.clone(),
                columns,
                values.nulls().cloned(),
            )))
        }
        _ => Err(invalid()),
    }
}
