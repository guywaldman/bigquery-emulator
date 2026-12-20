use super::*;
use chrono::{
    Timelike,
    format::{Parsed, StrftimeItems, parse},
};

struct Model {
    format: String,
    fraction: Option<u32>,
}

fn model(format: &str, kind: &str, output: bool) -> Result<Model, Box<dyn Error>> {
    let mut result = String::new();
    let mut rest = format;
    let mut seen = std::collections::HashSet::new();
    let mut fraction = None;
    while !rest.is_empty() {
        let tokens = [
            ("HH24", "%H", "hour"),
            ("YYYY", "%Y", "year"),
            ("HH12", "%I", "hour"),
            ("HH", "%I", "hour"),
            ("YY", "%y", "year"),
            ("MM", "%m", "month"),
            ("DD", "%d", "day"),
            ("MI", "%M", "minute"),
            ("SS", "%S", "second"),
            ("AM", "%p", "meridian"),
            ("PM", "%p", "meridian"),
        ];
        let text_element = ["MONTH", "MON", "DAY", "DY"].into_iter().find(|token| {
            rest.get(..token.len())
                .is_some_and(|part| part.eq_ignore_ascii_case(token))
        });
        if output && let Some(token) = text_element {
            if kind == "TIME" {
                return Err("Invalid temporal format model".into());
            }
            let original = &rest[..token.len()];
            let case = if original.as_bytes()[0].is_ascii_lowercase() {
                "lower"
            } else if original.as_bytes()[1].is_ascii_lowercase() {
                "title"
            } else {
                "upper"
            };
            result.push_str(&format!("{{{token}_{case}}}"));
            rest = &rest[token.len()..];
        } else if rest.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("FF"))
            && rest.len() >= 3
            && matches!(rest.as_bytes()[2], b'1'..=b'6')
        {
            if kind == "DATE" || (!output && !seen.insert("fraction")) {
                return Err("Invalid temporal format model".into());
            }
            let digits = u32::from(rest.as_bytes()[2] - b'0');
            fraction = Some(digits);
            if output {
                result.push_str("{fraction}");
            } else if result.ends_with('.') {
                result.pop();
                result.push_str("%.f");
            } else {
                return Err("Fraction format requires a decimal point".into());
            }
            rest = &rest[3..];
        } else if rest.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("TZH")) {
            if kind != "TIMESTAMP" || (!output && !seen.insert("timezone")) {
                return Err("Invalid temporal format model".into());
            }
            rest = &rest[3..];
            if output {
                result.push_str("{tzh}");
            } else if rest
                .get(..4)
                .is_some_and(|s| s.eq_ignore_ascii_case(":TZM"))
            {
                result.push_str("%:z");
                rest = &rest[4..];
            } else {
                result.push_str("%#z");
            }
        } else if output && rest.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("TZM")) {
            if kind != "TIMESTAMP" {
                return Err("Invalid temporal format model".into());
            }
            result.push_str("{tzm}");
            rest = &rest[3..];
        } else if let Some((token, replacement, part)) = tokens.into_iter().find(|(t, _, _)| {
            rest.get(..t.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(t))
        }) {
            let date = matches!(part, "year" | "month" | "day");
            if (kind == "DATE" && !date)
                || (kind == "TIME" && date)
                || (!output && !seen.insert(part))
            {
                return Err("Invalid temporal format model".into());
            }
            result.push_str(replacement);
            rest = &rest[token.len()..];
        } else {
            let c = rest.chars().next().unwrap();
            if c.is_alphanumeric() || c == '%' || c == '"' || c == '{' || c == '}' {
                return Err("Unsupported temporal format element".into());
            }
            result.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    Ok(Model {
        format: result,
        fraction,
    })
}

fn round_fraction(
    value: NaiveDateTime,
    digits: Option<u32>,
) -> Result<NaiveDateTime, Box<dyn Error>> {
    let Some(digits) = digits else {
        return Ok(value);
    };
    let unit = 10_u32.pow(9 - digits);
    let nanos = value.nanosecond();
    let rounded = ((nanos + unit / 2) / unit) * unit;
    value
        .checked_add_signed(chrono::Duration::nanoseconds(
            i64::from(rounded) - i64::from(nanos),
        ))
        .ok_or_else(|| "Temporal value out of range".into())
}

fn parse_value(
    value: &str,
    model: &Model,
    kind: &str,
    zone: &Zone,
) -> Result<String, Box<dyn Error>> {
    let mut parsed = Parsed::new();
    parse(&mut parsed, value, StrftimeItems::new(&model.format))?;
    let now = zone.local(Utc::now());
    if parsed.year.is_none() && parsed.year_mod_100.is_none() {
        parsed.set_year(i64::from(now.year()))?;
    }
    if parsed.month.is_none() {
        parsed.set_month(i64::from(now.month()))?;
    }
    if parsed.day.is_none() {
        parsed.set_day(1)?;
    }
    if parsed.hour_div_12.is_none() && parsed.hour_mod_12.is_none() {
        parsed.set_hour(0)?;
    }
    if parsed.minute.is_none() {
        parsed.set_minute(0)?;
    }
    if parsed.second.is_none() {
        parsed.set_second(0)?;
    }
    let datetime = round_fraction(
        parsed.to_naive_date()?.and_time(parsed.to_naive_time()?),
        model.fraction,
    )?;
    if !(1..=9999).contains(&datetime.year()) {
        return Err("Temporal value out of range".into());
    }
    Ok(match kind {
        "DATE" => datetime.date().to_string(),
        "TIME" => datetime.time().to_string(),
        "DATETIME" => datetime.to_string(),
        "TIMESTAMP" => {
            let micros = if let Some(offset) = parsed.offset {
                Zone::Fixed(FixedOffset::east_opt(offset).ok_or("Invalid time zone")?)
                    .utc(datetime)?
            } else {
                zone.utc(datetime)?
            };
            DateTime::from_timestamp_micros(micros)
                .ok_or("Timestamp out of range")?
                .to_rfc3339()
        }
        _ => return Err("Invalid temporal type".into()),
    })
}

fn format_value(
    value: &str,
    model: &Model,
    kind: &str,
    zone: &Zone,
) -> Result<String, Box<dyn Error>> {
    let (datetime, offset) = if kind == "TIMESTAMP" {
        let micros = parse_timestamp(value).ok_or("Invalid timestamp")?;
        let utc = DateTime::from_timestamp_micros(micros).ok_or("Invalid timestamp")?;
        let utc = round_fraction(utc.naive_utc(), model.fraction)?.and_utc();
        let local = zone.local(utc);
        (
            local,
            (local.and_utc().timestamp() - utc.timestamp()) as i32,
        )
    } else if kind == "DATE" {
        (
            NaiveDate::parse_from_str(value, "%Y-%m-%d")?
                .and_hms_opt(0, 0, 0)
                .unwrap(),
            0,
        )
    } else if kind == "TIME" {
        (
            NaiveDate::from_ymd_opt(1970, 1, 1)
                .unwrap()
                .and_time(chrono::NaiveTime::parse_from_str(value, "%H:%M:%S%.f")?),
            0,
        )
    } else {
        (
            NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f")?,
            0,
        )
    };
    let datetime = if kind == "TIMESTAMP" {
        datetime
    } else {
        round_fraction(datetime, model.fraction)?
    };
    if model.fraction.is_none() && !model.format.contains('{') {
        return Ok(datetime.format(&model.format).to_string());
    }
    let mut format = model.format.clone();
    for (element, pattern) in [("MONTH", "%B"), ("MON", "%b"), ("DAY", "%A"), ("DY", "%a")] {
        for case in ["lower", "title", "upper"] {
            let marker = format!("{{{element}_{case}}}");
            if format.contains(&marker) {
                let mut name = datetime.format(pattern).to_string();
                if case == "lower" {
                    name.make_ascii_lowercase();
                } else if case == "upper" {
                    name.make_ascii_uppercase();
                }
                if element == "DAY" {
                    name = format!("{name:<9}");
                }
                format = format.replace(&marker, &name);
            }
        }
    }
    if let Some(digits) = model.fraction {
        let fraction = datetime.nanosecond() / 10_u32.pow(9 - digits);
        format = format.replace(
            "{fraction}",
            &format!("{:0width$}", fraction, width = digits as usize),
        );
    }
    if format.contains("{tzh}") {
        format = format.replace(
            "{tzh}",
            &format!(
                "{}{:02}",
                if offset < 0 { '-' } else { '+' },
                offset.abs() / 3600
            ),
        );
    }
    if format.contains("{tzm}") {
        format = format.replace("{tzm}", &format!("{:02}", offset.abs() / 60 % 60));
    }
    Ok(datetime.format(&format).to_string())
}

fn invoke(input: RecordBatch, output: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let cols: Vec<_> = input
        .columns()
        .iter()
        .map(|c| c.as_any().downcast_ref::<StringArray>().unwrap())
        .collect();
    let mut out = Vec::with_capacity(input.num_rows());
    let mut cached_model: Option<(&str, &str, Model)> = None;
    let mut cached_zone: Option<(&str, Zone)> = None;
    for i in 0..input.num_rows() {
        if cols.iter().any(|c| c.is_null(i)) {
            out.push(None);
            continue;
        }
        let (value, format, kind, zone) = (
            cols[0].value(i),
            cols[1].value(i),
            cols[2].value(i),
            cols[3].value(i),
        );
        if cached_model
            .as_ref()
            .is_none_or(|(f, k, _)| *f != format || *k != kind)
        {
            cached_model = Some((format, kind, model(format, kind, output)?));
        }
        if cached_zone.as_ref().is_none_or(|(z, _)| *z != zone) {
            cached_zone = Some((zone, Zone::parse(zone)?));
        }
        let model = &cached_model.as_ref().unwrap().2;
        let zone = &cached_zone.as_ref().unwrap().1;
        out.push(Some(if output {
            format_value(value, model, kind, zone)?
        } else {
            parse_value(value, model, kind, zone)?
        }));
    }
    Ok(Arc::new(StringArray::from(out)))
}

macro_rules! civil_scalar {
    ($name:ident, $output:expr) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Utf8; 4],
                    DataType::Utf8,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                invoke(input, $output)
            }
        }
    };
}
civil_scalar!(ParseCivil, false);
civil_scalar!(FormatCivil, true);

pub(super) fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<ParseCivil>("bq_parse_civil_format")?;
    db.register_scalar_function::<FormatCivil>("bq_format_civil_cast")
}
