use crate::Result;
use duckdb::Connection;

#[cfg(feature = "geo")]
pub(crate) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE SCHEMA IF NOT EXISTS bq_geo; SET search_path='bq_geo,bq_internal,main'",
    )?;
    crate::geo_info::install(db)?;
    db.execute_batch(include_str!("geo.sql"))?;
    Ok(())
}

#[cfg(feature = "geo")]
pub(crate) fn configure(db: &Connection) -> Result<()> {
    db.execute_batch("SET search_path='bq_geo,bq_internal,main'")?;
    Ok(())
}

#[cfg(feature = "geo")]
pub(crate) fn contains_geography(field: &serde_json::Value) -> bool {
    field["type"] == "GEOGRAPHY"
        || field["fields"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(contains_geography))
}

#[cfg(feature = "geo")]
pub(crate) fn normalize_batch(
    db: &Connection,
    fields: &[serde_json::Value],
    rows: &mut [serde_json::Value],
) -> Result<()> {
    use crate::Error;
    use duckdb::types::Value as DbValue;
    use serde_json::Value;

    fn collect<'a>(
        value: &'a mut Value,
        field: &Value,
        out: &mut Vec<&'a mut Value>,
        repeated: bool,
    ) -> Result<()> {
        if value.is_null() {
            return Ok(());
        }
        if repeated {
            for item in value
                .as_array_mut()
                .ok_or_else(|| Error::Invalid("repeated field must be an array".into()))?
            {
                collect(item, field, out, false)?;
            }
        } else if field["type"] == "GEOGRAPHY" {
            if !value.is_string() {
                return Err(Error::Invalid("geography must be WKT text".into()));
            }
            out.push(value);
        } else if field["type"] == "RECORD" || field["type"] == "STRUCT" {
            let object = value
                .as_object_mut()
                .ok_or_else(|| Error::Invalid("record must be an object".into()))?;
            for (name, value) in object.iter_mut() {
                if let Some(child) = field["fields"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|child| child["name"] == *name)
                {
                    collect(value, child, out, child["mode"] == "REPEATED")?;
                }
            }
        }
        Ok(())
    }
    let mut values = Vec::new();
    for row in rows {
        let object = row
            .as_object_mut()
            .ok_or_else(|| Error::Invalid("row must be an object".into()))?;
        for (name, value) in object.iter_mut() {
            if let Some(field) = fields.iter().find(|field| field["name"] == *name) {
                collect(value, field, &mut values, field["mode"] == "REPEATED")?;
            }
        }
    }
    if values.is_empty() {
        return Ok(());
    }
    let mut stmt = db.prepare("SELECT ST_ASTEXT(CASE WHEN starts_with(ltrim(value), '{') THEN ST_GEOGFROMGEOJSON(value) WHEN regexp_full_match(value, '[0-9A-Fa-f]+') AND length(value) % 2 = 0 THEN ST_GEOGFROMTEXT(ST_AsText(ST_GeomFromWKB(from_hex(value)))) ELSE ST_GEOGFROMTEXT(value) END) FROM UNNEST(?) AS t(value)")?;
    for chunk in values.chunks_mut(1024) {
        let input = DbValue::List(
            chunk
                .iter()
                .map(|value| DbValue::Text(value.as_str().unwrap().to_owned()))
                .collect(),
        );
        let normalized = stmt
            .query_map(duckdb::params![input], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for (value, text) in chunk.iter_mut().zip(normalized) {
            **value = Value::String(text);
        }
    }
    Ok(())
}

#[cfg(feature = "geo")]
pub(crate) fn result_batch(
    source_db: &crate::connection::EngineConnection,
    conversion_db: &mut Option<crate::connection::EngineConnection>,
    cancellation: Option<&crate::QueryCancellation>,
    batch: arrow_array::RecordBatch,
) -> Result<arrow_array::RecordBatch> {
    use arrow_array::{
        Array, ArrayRef, BinaryArray, LargeListArray, ListArray, RecordBatch, StringArray,
        StructArray,
    };
    use arrow_schema::{DataType, FieldRef, Schema};
    use duckdb::types::Value as DbValue;
    use std::sync::Arc;
    fn geometry(field: &arrow_schema::Field) -> bool {
        field
            .metadata()
            .get("ARROW:extension:name")
            .is_some_and(|name| name == "geoarrow.wkb")
    }
    fn contains(field: &arrow_schema::Field) -> bool {
        geometry(field)
            || match field.data_type() {
                DataType::Struct(fields) => fields.iter().any(|f| contains(f)),
                DataType::List(child) | DataType::LargeList(child) => contains(child),
                _ => false,
            }
    }
    fn convert(
        source_db: &crate::connection::EngineConnection,
        conversion_db: &mut Option<crate::connection::EngineConnection>,
        cancellation: Option<&crate::QueryCancellation>,
        field: &FieldRef,
        array: &ArrayRef,
    ) -> Result<(FieldRef, ArrayRef)> {
        if !contains(field) {
            return Ok((field.clone(), array.clone()));
        }
        if geometry(field) {
            let values = array
                .as_any()
                .downcast_ref::<BinaryArray>()
                .ok_or_else(|| crate::Error::Internal("Invalid geography result".into()))?;
            let strings = if values.is_empty() {
                Vec::new()
            } else {
                let input = DbValue::List(
                    (0..values.len())
                        .map(|i| {
                            if values.is_null(i) {
                                DbValue::Null
                            } else {
                                DbValue::Blob(values.value(i).to_vec())
                            }
                        })
                        .collect(),
                );
                if conversion_db.is_none() {
                    *conversion_db = Some(source_db.try_clone()?);
                }
                let db = conversion_db.as_ref().ok_or_else(|| {
                    crate::Error::Internal("Geography conversion unavailable".into())
                })?;
                let _interrupt = cancellation
                    .map(|control| control.register(db))
                    .transpose()?;
                let mut stmt=db.prepare("SELECT bq_geo.ST_ASTEXT(main.ST_GeomFromWKB(value::BLOB)) FROM UNNEST(?) AS t(value)")?;
                let result = stmt
                    .query_map(duckdb::params![input], |row| {
                        row.get::<_, Option<String>>(0)
                    })?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                if let Some(control) = cancellation {
                    control.check()?;
                }
                result
            };
            let mut metadata = field.metadata().clone();
            metadata.remove("ARROW:extension:name");
            metadata.remove("ARROW:extension:metadata");
            metadata.insert("bq.logical_type", "GEOGRAPHY");
            return Ok((
                Arc::new(
                    field
                        .as_ref()
                        .clone()
                        .with_data_type(DataType::Utf8)
                        .with_metadata(metadata),
                ),
                Arc::new(StringArray::from(strings)),
            ));
        }
        let converted: ArrayRef = match field.data_type() {
            DataType::Struct(fields) => {
                let input = array
                    .as_any()
                    .downcast_ref::<StructArray>()
                    .ok_or_else(|| crate::Error::Internal("Invalid geography struct".into()))?;
                let mut children = Vec::with_capacity(fields.len());
                let mut columns = Vec::with_capacity(fields.len());
                for (child, column) in fields.iter().zip(input.columns()) {
                    let (f, a) = convert(source_db, conversion_db, cancellation, child, column)?;
                    children.push(f);
                    columns.push(a);
                }
                Arc::new(StructArray::new(
                    children.into(),
                    columns,
                    input.nulls().cloned(),
                ))
            }
            DataType::List(child) => {
                let input = array
                    .as_any()
                    .downcast_ref::<ListArray>()
                    .ok_or_else(|| crate::Error::Internal("Invalid geography list".into()))?;
                let (child, values) = convert(
                    source_db,
                    conversion_db,
                    cancellation,
                    child,
                    input.values(),
                )?;
                Arc::new(ListArray::new(
                    child,
                    input.offsets().clone(),
                    values,
                    input.nulls().cloned(),
                ))
            }
            DataType::LargeList(child) => {
                let input = array
                    .as_any()
                    .downcast_ref::<LargeListArray>()
                    .ok_or_else(|| crate::Error::Internal("Invalid geography list".into()))?;
                let (child, values) = convert(
                    source_db,
                    conversion_db,
                    cancellation,
                    child,
                    input.values(),
                )?;
                Arc::new(LargeListArray::new(
                    child,
                    input.offsets().clone(),
                    values,
                    input.nulls().cloned(),
                ))
            }
            _ => return Err(crate::Error::Internal("Invalid geography result".into())),
        };
        Ok((
            Arc::new(
                field
                    .as_ref()
                    .clone()
                    .with_data_type(converted.data_type().clone()),
            ),
            converted,
        ))
    }
    if !batch.schema().fields().iter().any(|f| contains(f)) {
        return Ok(batch);
    }
    let mut fields = Vec::with_capacity(batch.num_columns());
    let mut columns = Vec::with_capacity(batch.num_columns());
    for (field, array) in batch.schema().fields().iter().zip(batch.columns()) {
        let (field, array) = convert(source_db, conversion_db, cancellation, field, array)?;
        fields.push(field);
        columns.push(array);
    }
    let schema = Arc::new(Schema::new_with_metadata(
        fields,
        batch.schema().metadata().clone(),
    ));
    RecordBatch::try_new(schema, columns).map_err(|e| crate::Error::Internal(e.to_string()))
}
