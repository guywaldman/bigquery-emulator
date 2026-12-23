use chrono::{Datelike, NaiveDate};
use duckdb::{
    Connection,
    arrow::{
        array::{Array, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};

fn number(s: &str, max_digits: usize) -> Option<u32> {
    if s.is_empty() || s.len() > max_digits || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn time_micros(value: &str) -> Option<i64> {
    let (clock, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 6
        || !fraction.bytes().all(|c| c.is_ascii_digit())
        || (value.contains('.') && fraction.is_empty())
    {
        return None;
    }
    let mut parts = clock.split(':');
    let hour = number(parts.next()?, 2)?;
    let minute = number(parts.next()?, 2)?;
    let second = number(parts.next()?, 2)?;
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let fraction = if second == 60 || fraction.is_empty() {
        0
    } else {
        fraction.parse::<i64>().ok()? * 10_i64.pow(6 - fraction.len() as u32)
    };
    Some(i64::from(hour * 3600 + minute * 60 + second) * 1_000_000 + fraction)
}

fn datetime_micros(value: &str) -> Option<i64> {
    let (date, time) = value
        .split_once([' ', 'T', 't'])
        .map_or((value, None), |(d, t)| (d, Some(t)));
    let mut parts = date.split('-');
    let year = parts.next()?;
    if year.len() != 4 {
        return None;
    }
    let year = i32::try_from(number(year, 4)?).ok()?;
    let month = number(parts.next()?, 2)?;
    let day = number(parts.next()?, 2)?;
    if parts.next().is_some() || !(1..=9999).contains(&year) {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(year, month, day)?;
    let micros = match time {
        Some(t) => time_micros(t)?,
        None => 0,
    };
    let value = date
        .and_hms_opt(0, 0, 0)?
        .checked_add_signed(chrono::Duration::microseconds(micros))?;
    if !(1..=9999).contains(&value.year()) {
        return None;
    }
    Some(value.and_utc().timestamp_micros())
}

struct ParseCivil<const DATETIME: bool, const SAFE: bool>;
impl<const DATETIME: bool, const SAFE: bool> VArrowScalar for ParseCivil<DATETIME, SAFE> {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut result = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) {
                result.push(None);
                continue;
            }
            let value = values.value(i).trim();
            let parsed = if DATETIME {
                datetime_micros(value)
            } else {
                time_micros(value).map(|v| v % 86_400_000_000)
            };
            if parsed.is_none() && !SAFE {
                return Err("invalid civil time".into());
            }
            result.push(parsed);
        }
        Ok(Arc::new(Int64Array::from(result)))
    }
}

pub(super) fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<ParseCivil<false, false>>("bq_parse_civil_time")?;
    db.register_scalar_function::<ParseCivil<false, true>>("bq_parse_civil_time_safe")?;
    db.register_scalar_function::<ParseCivil<true, false>>("bq_parse_civil_datetime")?;
    db.register_scalar_function::<ParseCivil<true, true>>("bq_parse_civil_datetime_safe")
}
