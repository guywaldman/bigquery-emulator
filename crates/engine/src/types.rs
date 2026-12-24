use crate::{Error, Result};
use serde_json::Value;

pub(crate) fn decimal_parameters(field: &Value) -> Result<Option<(bool, u32, u32)>> {
    if field["precision"].is_null() && field["scale"].is_null() {
        return Ok(None);
    }
    let name = field["type"].as_str().unwrap_or("").to_ascii_uppercase();
    let big = matches!(name.as_str(), "BIGNUMERIC" | "BIGDECIMAL");
    if !big && !matches!(name.as_str(), "NUMERIC" | "DECIMAL") {
        return Err(Error::Invalid(
            "parameterized decimal type is unsupported".into(),
        ));
    }
    let parse = |value: &Value| {
        value
            .as_u64()
            .or_else(|| value.as_str().and_then(|v| v.parse().ok()))
            .and_then(|v| u32::try_from(v).ok())
    };
    let precision = parse(&field["precision"])
        .ok_or_else(|| Error::Invalid("invalid decimal precision".into()))?;
    let scale = if field["scale"].is_null() {
        0
    } else {
        parse(&field["scale"]).ok_or_else(|| Error::Invalid("invalid decimal scale".into()))?
    };
    if scale > if big { 38 } else { 9 }
        || precision < scale.max(1)
        || precision > scale + if big { 38 } else { 29 }
    {
        return Err(Error::Invalid("invalid decimal precision or scale".into()));
    }
    Ok(Some((big, precision, scale)))
}

pub(crate) fn sql_type(field: &Value) -> Result<String> {
    sql_type_inner(field, 0, false, false)
}
pub(crate) fn positional_sql_type(field: &Value) -> Result<String> {
    sql_type_inner(field, 0, true, false)
}
pub(crate) fn positional_compatible_sql_type(field: &Value) -> Result<String> {
    sql_type_inner(field, 0, true, true)
}
fn sql_type_inner(
    field: &Value,
    depth: usize,
    positional: bool,
    numeric_as_float: bool,
) -> Result<String> {
    if depth > 32 {
        return Err(Error::Invalid("schema nesting limit exceeded".into()));
    }
    let name = field["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase();
    let decimal = if let Some((big, precision, scale)) = decimal_parameters(field)? {
        if big {
            if depth > 0
                || field["mode"]
                    .as_str()
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("REPEATED"))
            {
                return Err(Error::Invalid(
                    "nested parameterized BIGNUMERIC is unsupported".into(),
                ));
            }
            Some("STRUCT(__bq_bignumeric VARCHAR)".into())
        } else {
            Some(format!("DECIMAL({precision},{scale})"))
        }
    } else {
        None
    };
    if !field["maxLength"].is_null() {
        if depth > 0
            || field["mode"]
                .as_str()
                .is_some_and(|mode| mode.eq_ignore_ascii_case("REPEATED"))
        {
            return Err(Error::Invalid(
                "maximum length on nested or repeated fields is unsupported".into(),
            ));
        }
        let length = field["maxLength"]
            .as_str()
            .and_then(|value| value.parse::<u64>().ok())
            .or_else(|| field["maxLength"].as_u64());
        if !matches!(name.as_str(), "STRING" | "BYTES")
            || !length.is_some_and(|value| (1..=10_485_760).contains(&value))
        {
            return Err(Error::Invalid("invalid maximum length".into()));
        }
    }
    if !field["timestampPrecision"].is_null() {
        let precision = field["timestampPrecision"]
            .as_str()
            .and_then(|v| v.parse::<u8>().ok())
            .or_else(|| {
                field["timestampPrecision"]
                    .as_u64()
                    .and_then(|v| u8::try_from(v).ok())
            });
        if name != "TIMESTAMP" || !matches!(precision, Some(6 | 12)) {
            return Err(Error::Invalid("invalid timestamp precision".into()));
        }
    }
    let typ = if numeric_as_float && matches!(name.as_str(), "NUMERIC" | "DECIMAL") {
        "DOUBLE".into()
    } else if let Some(decimal) = decimal {
        decimal
    } else {
        match name.as_str() {
            "TIMESTAMP"
                if field["timestampPrecision"].as_str() == Some("12")
                    || field["timestampPrecision"] == 12 =>
            {
                "STRUCT(__bq_timestamp_picos HUGEINT)".into()
            }
            "RANGE" => parameter_sql_type(field, depth).map_err(|e| Error::Invalid(e.into()))?,
            "RECORD" | "STRUCT" => {
                let fields = field["fields"]
                    .as_array()
                    .filter(|f| !f.is_empty())
                    .ok_or_else(|| Error::Invalid("record requires fields".into()))?;
                let mut children = Vec::with_capacity(fields.len());
                for child in fields {
                    let name = child["name"]
                        .as_str()
                        .ok_or_else(|| Error::Invalid("missing field name".into()))?;
                    let typ = sql_type_inner(child, depth + 1, positional, numeric_as_float)?;
                    children.push(if positional {
                        typ
                    } else {
                        format!("{} {}", googlesql::ident(name), typ)
                    });
                }
                format!(
                    "{}({})",
                    if positional { "TUPLE" } else { "STRUCT" },
                    children.join(", ")
                )
            }
            _ => scalar_sql_type(&name)
                .ok_or_else(|| Error::Invalid(format!("unsupported field type {name}")))?
                .into(),
        }
    };
    match field["mode"]
        .as_str()
        .unwrap_or("NULLABLE")
        .to_ascii_uppercase()
        .as_str()
    {
        "REPEATED" => Ok(format!("{typ}[]")),
        "NULLABLE" | "REQUIRED" => Ok(typ),
        mode => Err(Error::Invalid(format!("unsupported field mode {mode}"))),
    }
}

pub(crate) fn arrow_field(field: &arrow_schema::Field) -> Value {
    arrow_field_inner(field, false)
}

fn arrow_field_inner(field: &arrow_schema::Field, nested: bool) -> Value {
    use arrow_schema::DataType;
    let name_out = if nested {
        crate::external_arrow::anonymous_name(field.name())
    } else {
        None
    }
    .unwrap_or_else(|| field.name().clone());
    let (typ, mode) = match field.data_type() {
        DataType::List(child) | DataType::LargeList(child) | DataType::FixedSizeList(child, _) => {
            (child.data_type(), "REPEATED")
        }
        other => (other, "NULLABLE"),
    };
    if let DataType::Struct(fields) = typ
        && crate::is_pico_timestamp_type(fields)
    {
        return serde_json::json!({"name":field.name(),"type":"TIMESTAMP","mode":mode,"timestampPrecision":"12"});
    }
    if let DataType::Struct(fields) = typ
        && crate::is_bignumeric_type(fields)
    {
        return serde_json::json!({"name":name_out,"type":"BIGNUMERIC","mode":mode});
    }
    if let DataType::Struct(fields) = typ
        && fields.len() == 2
        && fields[0].name() == "__bq_range_start"
        && fields[1].name() == "__bq_range_end"
    {
        let element = arrow_field(&fields[0]);
        return serde_json::json!({"name":name_out,"type":"RANGE","mode":mode,"rangeElementType":{"type":element["type"]}});
    }
    let logical_field = match field.data_type() {
        DataType::List(child) | DataType::LargeList(child) | DataType::FixedSizeList(child, _) => {
            child.as_ref()
        }
        _ => field,
    };
    let name = if let Some(name) = logical_field
        .metadata()
        .get("bq.logical_type")
        .filter(|name| matches!(name.as_str(), "JSON" | "GEOGRAPHY"))
    {
        name.as_str()
    } else {
        match typ {
            DataType::Boolean => "BOOLEAN",
            DataType::Null
            | DataType::Int8
            | DataType::Int16
            | DataType::Int32
            | DataType::Int64
            | DataType::UInt8
            | DataType::UInt16
            | DataType::UInt32
            | DataType::UInt64 => "INTEGER",
            DataType::Float16 | DataType::Float32 | DataType::Float64 => "FLOAT",
            DataType::Date32 | DataType::Date64 => "DATE",
            DataType::Time32(_) | DataType::Time64(_) => "TIME",
            DataType::Timestamp(_, Some(_)) => "TIMESTAMP",
            DataType::Timestamp(_, None) => "DATETIME",
            DataType::Decimal128(precision, scale) | DataType::Decimal256(precision, scale)
                if *scale <= 9 && i16::from(*precision) - i16::from(*scale) <= 29 =>
            {
                "NUMERIC"
            }
            DataType::Decimal128(_, _) | DataType::Decimal256(_, _) => "BIGNUMERIC",
            DataType::Interval(arrow_schema::IntervalUnit::MonthDayNano) => "INTERVAL",
            DataType::Binary | DataType::LargeBinary => "BYTES",
            DataType::Struct(_) => "RECORD",
            _ => "STRING",
        }
    };
    let mut result = serde_json::json!({"name":name_out,"type":name,"mode":mode});
    if let DataType::Struct(fields) = typ {
        result["fields"] = fields.iter().map(|f| arrow_field_inner(f, true)).collect();
    }
    result
}

pub(crate) fn parameter(typ: &Value, value: &Value) -> Result<duckdb::types::Value> {
    parameter_inner(typ, value, 0)
}
fn parameter_inner(typ: &Value, value: &Value, depth: usize) -> Result<duckdb::types::Value> {
    use duckdb::types::Value as V;
    if depth > 32 {
        return Err(Error::Invalid("parameter nesting limit exceeded".into()));
    }
    let name = typ["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase();
    if matches!(name.as_str(), "STRUCT" | "ARRAY" | "RANGE")
        && value.get("value").is_some_and(Value::is_null)
    {
        return Ok(V::Null);
    }
    if name == "RANGE" {
        let element = &typ["rangeElementType"];
        let range = value["rangeValue"]
            .as_object()
            .ok_or_else(|| Error::Invalid("missing range parameter value".into()))?;
        for endpoint in [range.get("start"), range.get("end")].into_iter().flatten() {
            if !endpoint.is_null() && !endpoint.is_object() {
                return Err(Error::Invalid("invalid range endpoint".into()));
            }
        }
        let null = serde_json::json!({"value": null});
        let start = parameter_inner(element, range.get("start").unwrap_or(&null), depth + 1)?;
        let end = parameter_inner(element, range.get("end").unwrap_or(&null), depth + 1)?;
        let ordered = match (&start, &end) {
            (V::Null, _) | (_, V::Null) => true,
            (V::Date32(a), V::Date32(b)) => a < b,
            (V::Timestamp(_, a), V::Timestamp(_, b)) => a < b,
            _ => return Err(Error::Invalid("invalid range endpoint type".into())),
        };
        if !ordered {
            return Err(Error::Invalid("range start must precede end".into()));
        }
        return Ok(V::Struct(
            vec![
                ("__bq_range_start".into(), start),
                ("__bq_range_end".into(), end),
            ]
            .into(),
        ));
    }
    if name == "STRUCT" {
        let fields = typ["structTypes"]
            .as_array()
            .ok_or_else(|| Error::Invalid("missing struct parameter types".into()))?;
        let values = value["structValues"]
            .as_object()
            .ok_or_else(|| Error::Invalid("missing struct parameter values".into()))?;
        let mut result = Vec::with_capacity(fields.len());
        for field in fields {
            let name = field["name"]
                .as_str()
                .ok_or_else(|| Error::Invalid("missing struct parameter field name".into()))?;
            let input = values
                .get(name)
                .ok_or_else(|| Error::Invalid(format!("missing struct parameter field {name}")))?;
            result.push((
                name.to_owned(),
                parameter_inner(&field["type"], input, depth + 1)?,
            ));
        }
        return Ok(V::Struct(result.into()));
    }
    if name == "ARRAY" {
        if value.as_object().is_some_and(|object| object.is_empty()) {
            return Ok(V::List(Vec::new()));
        }
        let items = value["arrayValues"]
            .as_array()
            .ok_or_else(|| Error::Invalid("missing array parameter values".into()))?;
        return Ok(V::List(
            items
                .iter()
                .map(|v| parameter_inner(&typ["arrayType"], v, depth + 1))
                .collect::<Result<_>>()?,
        ));
    }
    let raw = &value["value"];
    if raw.is_null() {
        return Ok(V::Null);
    }
    let invalid = || Error::Invalid(format!("Invalid {name} parameter value"));
    if name == "FLOAT32" && raw.is_number() {
        return raw
            .as_f64()
            .map(|value| V::Float(value as f32))
            .ok_or_else(invalid);
    }
    if matches!(name.as_str(), "FLOAT64" | "FLOAT") && raw.is_number() {
        return raw.as_f64().map(Into::into).ok_or_else(invalid);
    }
    let value = raw.as_str().ok_or_else(invalid)?;
    match name.as_str() {
        "INT64" | "INTEGER" => value.parse::<i64>().map(Into::into).map_err(|_| invalid()),
        "UINT64" => value.parse::<u64>().map(Into::into).map_err(|_| invalid()),
        "FLOAT32" => value.parse::<f32>().map(V::Float).map_err(|_| invalid()),
        "FLOAT64" | "FLOAT" => value.parse::<f64>().map(Into::into).map_err(|_| invalid()),
        "BOOL" | "BOOLEAN" => {
            if value.eq_ignore_ascii_case("true") {
                Ok(true.into())
            } else if value.eq_ignore_ascii_case("false") {
                Ok(false.into())
            } else {
                Err(invalid())
            }
        }
        "BYTES" => {
            use base64::Engine as _;
            Ok(V::Blob(
                base64::engine::general_purpose::STANDARD
                    .decode(value)
                    .map_err(|_| invalid())?,
            ))
        }
        "DATE" => {
            let date =
                chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| invalid())?;
            if !(1..=9999).contains(&chrono::Datelike::year(&date)) {
                return Err(invalid());
            }
            let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
            Ok(V::Date32((date - epoch).num_days() as i32))
        }
        "TIME" => {
            use chrono::Timelike;
            if !crate::temporal::microsecond_precision(value) {
                return Err(invalid());
            }
            let time =
                chrono::NaiveTime::parse_from_str(value, "%H:%M:%S%.f").map_err(|_| invalid())?;
            Ok(V::Time64(
                duckdb::types::TimeUnit::Microsecond,
                i64::from(time.num_seconds_from_midnight()) * 1_000_000
                    + i64::from(time.nanosecond() / 1000),
            ))
        }
        "TIMESTAMP" => {
            let micros = crate::temporal::parse_timestamp(value).ok_or_else(invalid)?;
            Ok(V::Timestamp(duckdb::types::TimeUnit::Microsecond, micros))
        }
        "DATETIME" => {
            if !crate::temporal::microsecond_precision(value) {
                return Err(invalid());
            }
            let datetime = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f")
                .or_else(|_| chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f"))
                .map_err(|_| invalid())?;
            if !(1..=9999).contains(&chrono::Datelike::year(&datetime)) {
                return Err(invalid());
            }
            Ok(V::Timestamp(
                duckdb::types::TimeUnit::Microsecond,
                datetime.and_utc().timestamp_micros(),
            ))
        }
        "INTERVAL" => interval_parameter(value),
        "BIGNUMERIC" | "BIGDECIMAL" => Ok(V::Struct(
            vec![("__bq_bignumeric".into(), bignumeric(value)?.into())].into(),
        )),
        "NUMERIC" | "DECIMAL" => Ok(value.to_owned().into()),
        _ => Ok(value.to_owned().into()),
    }
}

pub(crate) fn bignumeric(value: &str) -> Result<String> {
    let invalid = || Error::Invalid("invalid BIGNUMERIC parameter".into());
    let (negative, unsigned) = match value.as_bytes().first() {
        Some(b'-') => (true, &value[1..]),
        Some(b'+') => (false, &value[1..]),
        _ => (false, value),
    };
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(i) => (
            &unsigned[..i],
            unsigned[i + 1..].parse::<i32>().map_err(|_| invalid())?,
        ),
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Ok("0".into());
    }
    let scale = i64::try_from(fraction.len()).map_err(|_| invalid())? - i64::from(exponent);
    let significant = digits.trim_end_matches('0');
    let trailing = digits.len() - significant.len();
    let scale = scale - i64::try_from(trailing).map_err(|_| invalid())?;
    if !(-39..=38).contains(&scale) || significant.len() as i64 - scale > 39 {
        return Err(invalid());
    }
    let mut scaled = significant.to_owned();
    scaled.extend(std::iter::repeat_n('0', (38 - scale) as usize));
    let limit = if negative {
        "57896044618658097711785492504343953926634992332820282019728792003956564819968"
    } else {
        "57896044618658097711785492504343953926634992332820282019728792003956564819967"
    };
    if scaled.len() > limit.len() || (scaled.len() == limit.len() && scaled.as_str() > limit) {
        return Err(invalid());
    }
    if !unsigned.contains(['e', 'E']) {
        return Ok(value.to_owned());
    }
    let mut out = if negative {
        "-".to_owned()
    } else {
        String::new()
    };
    if scale <= 0 {
        out.push_str(significant);
        out.extend(std::iter::repeat_n('0', (-scale) as usize));
    } else if scale as usize >= significant.len() {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', scale as usize - significant.len()));
        out.push_str(significant);
    } else {
        let point = significant.len() - scale as usize;
        out.push_str(&significant[..point]);
        out.push('.');
        out.push_str(&significant[point..]);
    }
    Ok(out)
}

fn interval_parts(
    months: i32,
    days: i32,
    micros: i64,
    allow_wide: bool,
) -> Result<duckdb::types::Value> {
    use duckdb::types::Value;
    if !(-120_000..=120_000).contains(&months)
        || !(-3_660_000..=3_660_000).contains(&days)
        || !(-316_224_000_000_000_000..=316_224_000_000_000_000).contains(&micros)
    {
        return Err(Error::Invalid("invalid interval parameter".into()));
    }
    Ok(match micros.checked_mul(1000) {
        Some(nanos) => Value::Interval {
            months,
            days,
            nanos,
        },
        None if allow_wide => {
            Value::Text(format!("{months} months {days} days {micros} microseconds"))
        }
        None => return Err(Error::Invalid("invalid interval parameter".into())),
    })
}

pub(crate) fn interval_parameter(value: &str) -> Result<duckdb::types::Value> {
    let invalid = || Error::Invalid("invalid interval parameter".into());
    if value.starts_with('P') {
        static ISO: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = ISO.get_or_init(|| regex::Regex::new(r"^P(?:(-?\d+)Y)?(?:(-?\d+)M)?(?:(-?\d+)D)?(?:T(?:(-?\d+)H)?(?:(-?\d+)M)?(?:(-?\d+)(?:\.(\d{1,6}))?S)?)?$").unwrap());
        let c = re.captures(value).ok_or_else(invalid)?;
        if (1..=7).all(|i| c.get(i).is_none()) || value.ends_with('T') {
            return Err(invalid());
        }
        let part = |i| -> Result<i64> {
            c.get(i)
                .map_or(Ok(0), |v| v.as_str().parse().map_err(|_| invalid()))
        };
        let months = part(1)?
            .checked_mul(12)
            .and_then(|v| v.checked_add(part(2).ok()?))
            .and_then(|v| i32::try_from(v).ok())
            .ok_or_else(invalid)?;
        let seconds = part(4)?
            .checked_mul(3600)
            .and_then(|v| v.checked_add(part(5).ok()?.checked_mul(60)?))
            .and_then(|v| v.checked_add(part(6).ok()?))
            .ok_or_else(invalid)?;
        let days = i32::try_from(part(3)?).map_err(|_| invalid())?;
        let fraction = c.get(7).map_or(Ok(0), |v| {
            v.as_str()
                .parse::<i64>()
                .map(|n| n * 10_i64.pow(9 - v.len() as u32))
                .map_err(|_| invalid())
        })?;
        let fraction = if c.get(6).is_some_and(|v| v.as_str().starts_with('-')) {
            -fraction
        } else {
            fraction
        };
        let micros = seconds
            .checked_mul(1_000_000)
            .and_then(|v| v.checked_add(fraction / 1000))
            .ok_or_else(invalid)?;
        return interval_parts(months, days, micros, true);
    }
    if !value.chars().any(char::is_whitespace) && value.contains('-') {
        return interval_parameter(&format!("{value} 0 0:0:0"));
    }
    let mut parts = value.split_whitespace();
    let year_month = parts.next().ok_or_else(invalid)?;
    let days: i32 = parts
        .next()
        .ok_or_else(invalid)?
        .parse()
        .map_err(|_| invalid())?;
    let time = parts.next().ok_or_else(invalid)?;
    if parts.next().is_some() {
        return Err(invalid());
    }
    let negative = year_month.starts_with('-');
    let (years, months) = year_month
        .strip_prefix(['-', '+'])
        .unwrap_or(year_month)
        .split_once('-')
        .ok_or_else(invalid)?;
    if years.is_empty()
        || months.is_empty()
        || !years
            .bytes()
            .chain(months.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }
    let years: i32 = years.parse().map_err(|_| invalid())?;
    let months: i32 = months.parse().map_err(|_| invalid())?;
    if !(0..=11).contains(&months) || years < 0 {
        return Err(invalid());
    }
    let months = years
        .checked_mul(12)
        .and_then(|v| v.checked_add(months))
        .ok_or_else(invalid)?;
    let months = if negative { -months } else { months };
    let negative = time.starts_with('-');
    let mut time = time.strip_prefix(['-', '+']).unwrap_or(time).split(':');
    let hours = time.next().ok_or_else(invalid)?;
    let minutes = time.next().ok_or_else(invalid)?;
    let seconds = time.next().ok_or_else(invalid)?;
    if time.next().is_some() {
        return Err(invalid());
    }
    let (seconds, fraction) = match seconds.split_once('.') {
        Some((_, "")) => return Err(invalid()),
        Some(parts) => parts,
        None => (seconds, ""),
    };
    if [hours, minutes, seconds]
        .iter()
        .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
        || fraction.len() > 6
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }
    let hours: i64 = hours.parse().map_err(|_| invalid())?;
    let minutes: i64 = minutes.parse().map_err(|_| invalid())?;
    let seconds: i64 = seconds.parse().map_err(|_| invalid())?;
    if !(0..60).contains(&minutes) || !(0..60).contains(&seconds) {
        return Err(invalid());
    }
    let fraction: i64 = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<i64>().map_err(|_| invalid())? * 10_i64.pow(9 - fraction.len() as u32)
    };
    let micros = hours
        .checked_mul(3600)
        .and_then(|v| v.checked_add(minutes.checked_mul(60)?.checked_add(seconds)?))
        .and_then(|v| v.checked_mul(1_000_000))
        .and_then(|v| v.checked_add(fraction / 1000))
        .ok_or_else(invalid)?;
    interval_parts(months, days, if negative { -micros } else { micros }, false)
}

pub(crate) fn parameter_sql_type(
    typ: &Value,
    depth: usize,
) -> std::result::Result<String, &'static str> {
    if depth > 32 {
        return Err("parameter nesting limit exceeded");
    }
    let name = typ["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase();
    if name == "RANGE" {
        let element = typ["rangeElementType"]["type"]
            .as_str()
            .unwrap_or("")
            .to_ascii_uppercase();
        if !matches!(element.as_str(), "DATE" | "DATETIME" | "TIMESTAMP") {
            return Err("unsupported range element type");
        }
        let element = scalar_sql_type(&element).unwrap();
        return Ok(format!(
            r#"STRUCT(__bq_range_start {element}, __bq_range_end {element})"#
        ));
    }
    if name == "ARRAY" {
        if typ["arrayType"]["type"].as_str().is_none() {
            return Err("missing array parameter element type");
        }
        return Ok(format!(
            "{}[]",
            parameter_sql_type(&typ["arrayType"], depth + 1)?
        ));
    }
    if name == "STRUCT" {
        let fields = typ["structTypes"]
            .as_array()
            .ok_or("missing struct parameter types")?;
        if fields.is_empty() {
            return Err("empty struct parameters are unsupported");
        }
        let fields = fields
            .iter()
            .map(|field| {
                let name = field["name"]
                    .as_str()
                    .ok_or("missing struct parameter field name")?;
                Ok(format!(
                    "{} {}",
                    googlesql::ident(name),
                    parameter_sql_type(&field["type"], depth + 1)?
                ))
            })
            .collect::<std::result::Result<Vec<_>, &'static str>>()?;
        return Ok(format!("STRUCT({})", fields.join(", ")));
    }
    if matches!(name.as_str(), "BIGNUMERIC" | "BIGDECIMAL") {
        return Ok("STRUCT(__bq_bignumeric VARCHAR)".into());
    }
    scalar_sql_type(&name)
        .map(str::to_owned)
        .ok_or("unsupported parameter type")
}

fn scalar_sql_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "STRING" => "VARCHAR",
        #[cfg(feature = "geo")]
        "GEOGRAPHY" => "GEOMETRY",
        "BYTES" => "BLOB",
        "INTEGER" | "INT64" => "BIGINT",
        "UINT64" => "UBIGINT",
        "FLOAT32" => "FLOAT",
        "FLOAT" | "FLOAT64" => "DOUBLE",
        "BOOLEAN" | "BOOL" => "BOOLEAN",
        "DATE" => "DATE",
        "TIME" => "TIME",
        "DATETIME" => "TIMESTAMP",
        "TIMESTAMP" => "TIMESTAMPTZ",
        "NUMERIC" | "DECIMAL" => "DECIMAL(38,9)",
        "BIGNUMERIC" | "BIGDECIMAL" => "STRUCT(__bq_bignumeric VARCHAR)",
        "JSON" => "JSON",
        "INTERVAL" => "INTERVAL",
        _ => return None,
    })
}
