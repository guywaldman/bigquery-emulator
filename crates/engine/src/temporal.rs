use chrono::{
    DateTime, Datelike, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc,
};
use duckdb::{
    Connection,
    arrow::{
        array::{Array, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};

enum Zone {
    Fixed(FixedOffset),
    Named(chrono_tz::Tz),
}
impl Zone {
    fn parse(value: &str) -> Result<Self, Box<dyn Error>> {
        if value.eq_ignore_ascii_case("z") {
            return Ok(Self::Fixed(FixedOffset::east_opt(0).unwrap()));
        }
        if let Some(sign) = value.chars().next().filter(|c| *c == '+' || *c == '-') {
            let offset = &value[1..];
            let parts: Vec<_> = if offset.len() == 4 && offset.is_ascii() && !offset.contains(':') {
                vec![&offset[..2], &offset[2..]]
            } else {
                offset.split(':').collect()
            };
            if parts.is_empty()
                || parts.len() > 2
                || parts[0].len() != 2
                || (parts.len() == 2 && parts[1].len() != 2)
            {
                return Err("Invalid time zone".into());
            }
            let hours: i32 = parts[0].parse()?;
            let minutes: i32 = if parts.len() == 2 {
                parts[1].parse()?
            } else {
                0
            };
            if hours > 23 || minutes > 59 {
                return Err("Invalid time zone".into());
            }
            let seconds = (hours * 60 + minutes) * 60 * if sign == '-' { -1 } else { 1 };
            return Ok(Self::Fixed(
                FixedOffset::east_opt(seconds).ok_or("Invalid time zone")?,
            ));
        }
        Ok(Self::Named(value.parse().map_err(|_| "Invalid time zone")?))
    }
    fn local(&self, utc: DateTime<Utc>) -> NaiveDateTime {
        match self {
            Self::Fixed(z) => utc.with_timezone(z).naive_local(),
            Self::Named(z) => utc.with_timezone(z).naive_local(),
        }
    }
    fn utc(&self, local: NaiveDateTime) -> Result<i64, Box<dyn Error>> {
        fn pick<T: TimeZone>(r: LocalResult<DateTime<T>>) -> Option<i64> {
            match r {
                LocalResult::Single(t) => Some(t.timestamp_micros()),
                LocalResult::Ambiguous(a, b) => {
                    Some(a.timestamp_micros().min(b.timestamp_micros()))
                }
                LocalResult::None => None,
            }
        }
        match self {
            Self::Fixed(z) => {
                pick(z.from_local_datetime(&local)).ok_or_else(|| "Invalid datetime".into())
            }
            Self::Named(z) => {
                if let Some(value) = pick(z.from_local_datetime(&local)) {
                    return Ok(value);
                }
                let (_, offset) = chrono_tz::GapInfo::new(&local, z)
                    .and_then(|gap| gap.begin)
                    .ok_or("Invalid datetime")?;
                local
                    .and_utc()
                    .timestamp_micros()
                    .checked_sub(i64::from(offset.fix().local_minus_utc()) * 1_000_000)
                    .ok_or_else(|| "Invalid datetime".into())
            }
        }
    }
}

pub(crate) fn microsecond_precision(value: &str) -> bool {
    value
        .split_once('.')
        .is_none_or(|(_, fraction)| fraction.bytes().take_while(u8::is_ascii_digit).count() <= 6)
}

pub(crate) fn parse_timestamp(value: &str) -> Option<i64> {
    if !microsecond_precision(value) {
        return None;
    }
    let value = value.trim();
    let (datetime, zone) = if let Some((date, zone)) = value
        .rsplit_once(' ')
        .filter(|(_, zone)| Zone::parse(zone).is_ok())
    {
        (date.trim(), zone)
    } else if value.ends_with('Z') || value.ends_with('z') {
        (&value[..value.len() - 1], "Z")
    } else if let Some(index) = value
        .char_indices()
        .skip(10)
        .find_map(|(i, c)| matches!(c, '+' | '-').then_some(i))
    {
        (value[..index].trim_end(), &value[index..])
    } else {
        (value, "UTC")
    };
    let local = NaiveDateTime::parse_from_str(datetime, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(datetime, "%Y-%m-%dT%H:%M:%S%.f"))
        .or_else(|_| {
            NaiveDate::parse_from_str(datetime, "%Y-%m-%d")
                .map(|date| date.and_hms_opt(0, 0, 0).unwrap())
        })
        .ok()?;
    if !(1..=9999).contains(&local.year()) {
        return None;
    }
    let micros = Zone::parse(zone).ok()?.utc(local).ok()?;
    (1..=9999)
        .contains(&DateTime::from_timestamp_micros(micros)?.year())
        .then_some(micros)
}

struct Parse;
impl VArrowScalar for Parse {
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
            result.push(if values.is_null(i) {
                None
            } else {
                Some(parse_timestamp(values.value(i)).ok_or("Invalid TIMESTAMP value")?)
            });
        }
        Ok(Arc::new(Int64Array::from(result)))
    }
}

struct Format;
impl VArrowScalar for Format {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let result: Vec<Option<String>> = (0..input.num_rows())
            .map(|i| {
                if values.is_null(i) {
                    return None;
                }
                let mut out = String::new();
                let mut chars = values.value(i).chars();
                while let Some(c) = chars.next() {
                    if c != '%' {
                        out.push(c);
                        continue;
                    }
                    match chars.next() {
                        Some('F') => out.push_str("%Y-%m-%d"),
                        Some('T') => out.push_str("%H:%M:%S"),
                        Some(c) => {
                            out.push('%');
                            out.push(c);
                        }
                        None => out.push('%'),
                    }
                }
                Some(out)
            })
            .collect();
        Ok(Arc::new(StringArray::from(result)))
    }
}

struct Local;
struct Absolute;
struct SafeAbsolute;
fn convert(input: RecordBatch, local: bool, safe: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let times = input
        .column(0)
        .as_any()
        .downcast_ref::<Int64Array>()
        .unwrap();
    let zones = input
        .column(1)
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let mut result = Vec::with_capacity(input.num_rows());
    for i in 0..input.num_rows() {
        if times.is_null(i) || zones.is_null(i) {
            result.push(None);
            continue;
        }
        let value = (|| -> Result<i64, Box<dyn Error>> {
            let zone = Zone::parse(zones.value(i))?;
            let utc = DateTime::from_timestamp_micros(times.value(i)).ok_or("Invalid datetime")?;
            Ok(if local {
                zone.local(utc).and_utc().timestamp_micros()
            } else {
                zone.utc(utc.naive_utc())?
            })
        })();
        result.push(match value {
            Ok(value) => Some(value),
            Err(_) if safe => None,
            Err(error) => return Err(error),
        });
    }
    Ok(Arc::new(Int64Array::from(result)))
}
macro_rules! scalar {
    ($name:ty, $local:expr, $safe:expr) => {
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Int64, DataType::Utf8],
                    DataType::Int64,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                convert(input, $local, $safe)
            }
        }
    };
}
scalar!(Local, true, false);
scalar!(Absolute, false, false);
scalar!(SafeAbsolute, false, true);
pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Parse>("bq_parse_timestamp")?;
    db.register_scalar_function::<Format>("bq_temporal_format")?;
    db.register_scalar_function::<Local>("bq_timezone_local")?;
    db.register_scalar_function::<Absolute>("bq_timezone_utc")?;
    db.register_scalar_function::<SafeAbsolute>("bq_timezone_utc_safe")
}
