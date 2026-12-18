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
    let mut stmt = db.prepare("SELECT CASE WHEN starts_with(ltrim(value), '{') THEN ST_GEOGFROMGEOJSON(value) WHEN regexp_full_match(value, '[0-9A-Fa-f]+') AND length(value) % 2 = 0 THEN ST_GEOGFROMTEXT(ST_AsText(ST_GeomFromWKB(from_hex(value)))) ELSE ST_GEOGFROMTEXT(value) END FROM UNNEST(?) AS t(value)")?;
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
