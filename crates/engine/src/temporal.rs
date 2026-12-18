use chrono::{
    DateTime, Datelike, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc,
};
use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, BooleanArray, Date32Array, Decimal128Array, Int64Array, RecordBatch, StringArray,
        },
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};

fn date_cast_format(format: &str) -> Result<String, Box<dyn Error>> {
    let mut result = String::new();
    let mut cursor = 0;
    while cursor < format.len() {
        let rest = &format[cursor..];
        let matched = [("YYYY", "%Y"), ("YY", "%y"), ("MM", "%m"), ("DD", "%d")]
            .into_iter()
            .find(|(token, _)| {
                rest.get(..token.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(token))
            });
        if let Some((token, replacement)) = matched {
            result.push_str(replacement);
            cursor += token.len();
        } else {
            let c = rest.chars().next().unwrap();
            if c.is_alphanumeric() || c == '%' || c == '"' {
                return Err("Unsupported date format element".into());
            }
            result.push(c);
            cursor += c.len_utf8();
        }
    }
    Ok(result)
}
struct ParseFormattedDate;
impl VArrowScalar for ParseFormattedDate {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Date32,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let formats = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
        let mut out = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || formats.is_null(i) {
                out.push(None);
                continue;
            }
            let date =
                NaiveDate::parse_from_str(values.value(i), &date_cast_format(formats.value(i))?)?;
            if !(1..=9999).contains(&date.year()) {
                return Err("DATE out of range".into());
            }
            out.push(Some(i32::try_from((date - epoch).num_days())?));
        }
        Ok(Arc::new(Date32Array::from(out)))
    }
}
struct FormatCastDate;
impl VArrowScalar for FormatCastDate {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Date32, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<Date32Array>()
            .unwrap();
        let formats = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
        let mut out = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || formats.is_null(i) {
                out.push(None);
                continue;
            }
            let date = epoch
                .checked_add_signed(chrono::Duration::days(i64::from(values.value(i))))
                .ok_or("DATE out of range")?;
            out.push(Some(
                date.format(&date_cast_format(formats.value(i))?)
                    .to_string(),
            ));
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}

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
    parse_timestamp_in_zone(value, "UTC")
}

pub(crate) fn valid_time_zone(zone: &str) -> bool {
    Zone::parse(zone).is_ok()
}

fn parse_timestamp_in_zone<'a>(value: &'a str, default_zone: &'a str) -> Option<i64> {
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
        (value, default_zone)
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

pub fn parse_pico_timestamp(value: &str) -> Option<i128> {
    let value = value.trim();
    if !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'))
        && (value.contains(['e', 'E']) || !value[1..].contains(['-', '+']))
    {
        let (mantissa, exponent) = value
            .split_once(['e', 'E'])
            .map_or(Some((value, 0i32)), |(m, e)| Some((m, e.parse().ok()?)))?;
        let negative = mantissa.starts_with('-');
        let mantissa = mantissa.strip_prefix(['-', '+']).unwrap_or(mantissa);
        let (whole, fractional) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if whole.is_empty()
            || !whole
                .bytes()
                .chain(fractional.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let digits = format!("{whole}{fractional}").parse::<i128>().ok()?;
        let scale = 12i32
            .checked_add(exponent)?
            .checked_sub(i32::try_from(fractional.len()).ok()?)?;
        let picos = if scale >= 0 {
            digits.checked_mul(10_i128.checked_pow(scale as u32)?)?
        } else {
            let divisor = 10_i128.checked_pow(scale.unsigned_abs())?;
            if digits % divisor != 0 {
                return None;
            }
            digits / divisor
        };
        let picos = if negative {
            picos.checked_neg()?
        } else {
            picos
        };
        format_pico_timestamp(picos)?;
        return Some(picos);
    }
    let fraction = value
        .char_indices()
        .skip(10)
        .find_map(|(i, c)| (c == '.').then_some(i));
    let (micros_text, extra) = if let Some(start) = fraction {
        let end = value[start + 1..]
            .find(|c: char| !c.is_ascii_digit())
            .map_or(value.len(), |i| start + 1 + i);
        let digits = &value[start + 1..end];
        if digits.is_empty() || digits.len() > 12 {
            return None;
        }
        let micro = &digits[..digits.len().min(6)];
        let sub = digits.get(6..).unwrap_or("");
        let extra = if sub.is_empty() {
            0
        } else {
            sub.parse::<i128>().ok()? * 10_i128.pow((6 - sub.len()) as u32)
        };
        (
            format!("{}.{micro}{}", &value[..start], &value[end..]),
            extra,
        )
    } else {
        (value.to_owned(), 0)
    };
    i128::from(parse_timestamp(&micros_text)?)
        .checked_mul(1_000_000)?
        .checked_add(extra)
}

pub fn format_pico_timestamp(value: i128) -> Option<String> {
    let seconds = i64::try_from(value.div_euclid(1_000_000_000_000)).ok()?;
    let fraction = value.rem_euclid(1_000_000_000_000);
    let time = chrono::DateTime::from_timestamp(seconds, 0)?;
    if !(1..=9999).contains(&time.year()) {
        return None;
    }
    Some(format!(
        "{}.{fraction:012}Z",
        time.format("%Y-%m-%dT%H:%M:%S")
    ))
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

struct ParseZone;
struct SafeParseZone;
fn parse_zone_values(input: RecordBatch, safe: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let values = input
        .column(0)
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let zones = input
        .column(1)
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let mut result = Vec::with_capacity(input.num_rows());
    for i in 0..input.num_rows() {
        let value = if values.is_null(i) || zones.is_null(i) {
            None
        } else {
            let parsed = parse_timestamp_in_zone(values.value(i), zones.value(i));
            if !safe && parsed.is_none() {
                return Err("Invalid TIMESTAMP value".into());
            }
            parsed
        };
        result.push(value);
    }
    Ok(Arc::new(Int64Array::from(result)))
}
impl VArrowScalar for ParseZone {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        parse_zone_values(input, false)
    }
}
impl VArrowScalar for SafeParseZone {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        ParseZone::signatures()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        parse_zone_values(input, true)
    }
}

struct FormatZone;
impl VArrowScalar for FormatZone {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Int64, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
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
            if values.is_null(i) || zones.is_null(i) {
                result.push(None);
                continue;
            }
            let utc = DateTime::from_timestamp_micros(values.value(i))
                .ok_or("Invalid TIMESTAMP value")?;
            let zone = Zone::parse(zones.value(i))?;
            let local = zone.local(utc);
            let offset = match zone {
                Zone::Fixed(z) => z.local_minus_utc(),
                Zone::Named(z) => utc.with_timezone(&z).offset().fix().local_minus_utc(),
            };
            let fraction = values.value(i).rem_euclid(1_000_000);
            let fraction = if fraction == 0 {
                String::new()
            } else if fraction % 1000 == 0 {
                format!(".{:03}", fraction / 1000)
            } else {
                format!(".{fraction:06}")
            };
            let sign = if offset < 0 { '-' } else { '+' };
            let offset = offset.unsigned_abs();
            let suffix = if offset % 3600 == 0 {
                format!("{sign}{:02}", offset / 3600)
            } else if offset % 60 == 0 {
                format!("{sign}{:02}:{:02}", offset / 3600, offset / 60 % 60)
            } else {
                format!(
                    "{sign}{:02}:{:02}:{:02}",
                    offset / 3600,
                    offset / 60 % 60,
                    offset % 60
                )
            };
            result.push(Some(format!(
                "{}{fraction}{suffix}",
                local.format("%Y-%m-%d %H:%M:%S")
            )));
        }
        Ok(Arc::new(StringArray::from(result)))
    }
}

struct ParsePicos;
impl VArrowScalar for ParsePicos {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Boolean],
            DataType::Decimal128(38, 0),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let safe = input
            .column(1)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut result = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) {
                result.push(None);
                continue;
            }
            match parse_pico_timestamp(values.value(i)) {
                Some(value) => result.push(Some(value)),
                None if safe.value(i) => result.push(None),
                None => return Err("Invalid TIMESTAMP value".into()),
            }
        }
        Ok(Arc::new(
            Decimal128Array::from(result).with_precision_and_scale(38, 0)?,
        ))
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
struct ParseInterval;
impl VArrowScalar for ParseInterval {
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
        let mut output = Vec::with_capacity(values.len());
        for index in 0..values.len() {
            if values.is_null(index) {
                output.push(None);
                continue;
            }
            let value = crate::types::interval_parameter(values.value(index))?;
            let text = match value {
                duckdb::types::Value::Interval {
                    months,
                    days,
                    nanos,
                } => format!("{months} months {days} days {} microseconds", nanos / 1000),
                duckdb::types::Value::Text(text) => text,
                _ => return Err("invalid interval".into()),
            };
            output.push(Some(text));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

fn justify(input: RecordBatch, hours: bool, days: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let months = input
        .column(0)
        .as_any()
        .downcast_ref::<Int64Array>()
        .ok_or("invalid interval")?;
    let day_values = input
        .column(1)
        .as_any()
        .downcast_ref::<Int64Array>()
        .ok_or("invalid interval")?;
    let micros = input
        .column(2)
        .as_any()
        .downcast_ref::<Int64Array>()
        .ok_or("invalid interval")?;
    let mut output = Vec::with_capacity(months.len());
    const DAY: i64 = 86_400_000_000;
    for index in 0..months.len() {
        if months.is_null(index) || day_values.is_null(index) || micros.is_null(index) {
            output.push(None);
            continue;
        }
        let mut month = months.value(index);
        let mut day = day_values.value(index);
        let mut time = micros.value(index);
        if hours {
            day = day.checked_add(time / DAY).ok_or("interval overflow")?;
            time %= DAY;
            if day > 0 && time < 0 {
                day -= 1;
                time += DAY;
            }
            if day < 0 && time > 0 {
                day += 1;
                time -= DAY;
            }
        }
        if days {
            month = month.checked_add(day / 30).ok_or("interval overflow")?;
            day %= 30;
            if month > 0 && day < 0 {
                month -= 1;
                day += 30;
            }
            if month < 0 && day > 0 {
                month += 1;
                day -= 30;
            }
            if hours && day > 0 && time < 0 {
                day -= 1;
                time += DAY;
            }
            if hours && day < 0 && time > 0 {
                day += 1;
                time -= DAY;
            }
            if hours && day == 0 && month != 0 && time != 0 && month.signum() != time.signum() {
                let sign = month.signum();
                month -= sign;
                day = 29 * sign;
                time += sign * DAY;
            }
        }
        output.push(Some(format!(
            "{month} months {day} days {time} microseconds"
        )));
    }
    Ok(Arc::new(StringArray::from(output)))
}
macro_rules! justify_scalar {
    ($name:ident, $hours:expr, $days:expr) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Int64, DataType::Int64, DataType::Int64],
                    DataType::Utf8,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                justify(input, $hours, $days)
            }
        }
    };
}
justify_scalar!(JustifyHours, true, false);
justify_scalar!(JustifyDays, false, true);
justify_scalar!(JustifyInterval, true, true);

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<ParseFormattedDate>("bq_parse_formatted_date")?;
    db.register_scalar_function::<FormatCastDate>("bq_format_cast_date")?;
    db.register_scalar_function::<ParseInterval>("bq_parse_interval")?;
    db.register_scalar_function::<JustifyHours>("bq_justify_hours")?;
    db.register_scalar_function::<JustifyDays>("bq_justify_days")?;
    db.register_scalar_function::<JustifyInterval>("bq_justify_interval")?;
    db.register_scalar_function::<Parse>("bq_parse_timestamp")?;
    db.register_scalar_function::<ParseZone>("bq_parse_timestamp_zone")?;
    db.register_scalar_function::<SafeParseZone>("bq_parse_timestamp_zone_safe")?;
    db.register_scalar_function::<FormatZone>("bq_format_timestamp_zone")?;
    db.register_scalar_function::<ParsePicos>("bq_parse_pico_timestamp")?;
    db.register_scalar_function::<Format>("bq_temporal_format")?;
    db.register_scalar_function::<Local>("bq_timezone_local")?;
    db.register_scalar_function::<Absolute>("bq_timezone_utc")?;
    db.register_scalar_function::<SafeAbsolute>("bq_timezone_utc_safe")
}
