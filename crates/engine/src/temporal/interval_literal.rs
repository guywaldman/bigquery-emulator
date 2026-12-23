use duckdb::{
    arrow::{
        array::{Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};

pub(super) struct ParseLiteral;

fn parse(value: &str, first: &str, last: &str) -> Result<String, Box<dyn Error>> {
    let fields = ["YEAR", "MONTH", "DAY", "HOUR", "MINUTE", "SECOND"];
    let start = fields
        .iter()
        .position(|s| s.eq_ignore_ascii_case(first))
        .ok_or("invalid interval")?;
    let end = fields
        .iter()
        .position(|s| s.eq_ignore_ascii_case(last))
        .ok_or("invalid interval")?;
    if start >= end {
        return Err("invalid interval".into());
    }
    let mut words = value.split_whitespace();
    let year_month = if start == 0 {
        words.next().ok_or("invalid interval")?.to_owned()
    } else if start == 1 {
        let months: i64 = words.next().ok_or("invalid interval")?.parse()?;
        if !(-120_000..=120_000).contains(&months) {
            return Err("invalid interval".into());
        }
        format!(
            "{}{}-{}",
            if months < 0 { "-" } else { "" },
            months.abs() / 12,
            months.abs() % 12
        )
    } else {
        "0-0".into()
    };
    let days = if start <= 2 && end >= 2 {
        words.next().ok_or("invalid interval")?
    } else {
        "0"
    };
    let time = if end >= 3 {
        let raw = words.next().ok_or("invalid interval")?;
        let negative = raw.starts_with('-');
        let raw = raw.strip_prefix(['-', '+']).unwrap_or(raw);
        let parts: Vec<_> = raw.split(':').collect();
        let time_start = start.max(3);
        if parts.len() != end - time_start + 1
            || parts
                .iter()
                .any(|p| p.is_empty() || p.starts_with(['-', '+']))
        {
            return Err("invalid interval".into());
        }
        let mut h = "0".to_owned();
        let mut m = "0".to_owned();
        let mut s = "0".to_owned();
        for (field, value) in (time_start..=end).zip(parts) {
            match field {
                3 => h = value.to_owned(),
                4 if time_start == 4 => {
                    let minutes: u64 = value.parse()?;
                    h = (minutes / 60).to_string();
                    m = (minutes % 60).to_string();
                }
                4 => m = value.to_owned(),
                5 => s = value.to_owned(),
                _ => unreachable!(),
            }
        }
        format!("{}{h}:{m}:{s}", if negative { "-" } else { "" })
    } else {
        "0:0:0".into()
    };
    if words.next().is_some() {
        return Err("invalid interval".into());
    }
    let interval = crate::types::interval_parameter(&format!("{year_month} {days} {time}"))?;
    match interval {
        duckdb::types::Value::Interval {
            months,
            days,
            nanos,
        } => Ok(format!(
            "{months} months {days} days {} microseconds",
            nanos / 1000
        )),
        duckdb::types::Value::Text(text) => Ok(text),
        _ => Err("invalid interval".into()),
    }
}

impl VArrowScalar for ParseLiteral {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let starts = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let ends = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || starts.is_null(i) || ends.is_null(i) {
                output.push(None);
            } else {
                output.push(Some(parse(
                    values.value(i),
                    starts.value(i),
                    ends.value(i),
                )?));
            }
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
