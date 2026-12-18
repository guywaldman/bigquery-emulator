use duckdb::{
    Connection,
    arrow::{
        array::{Array, BinaryArray, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};
use unicode_normalization::UnicodeNormalization;

struct Normalize;
impl VArrowScalar for Normalize {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let modes = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || modes.is_null(i) {
                output.push(None);
                continue;
            }
            let value = values.value(i);
            output.push(Some(match modes.value(i) {
                "NFC" => value.nfc().collect::<String>(),
                "NFD" => value.nfd().collect(),
                "NFKC" => value.nfkc().collect(),
                "NFKD" => value.nfkd().collect(),
                _ => return Err("Invalid normalization mode".into()),
            }));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
struct SafeUtf8;
impl VArrowScalar for SafeUtf8 {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        Ok(Arc::new(StringArray::from(
            (0..values.len())
                .map(|i| {
                    (!values.is_null(i))
                        .then(|| String::from_utf8_lossy(values.value(i)).into_owned())
                })
                .collect::<Vec<_>>(),
        )))
    }
}
struct RegexpInstr;
impl VArrowScalar for RegexpInstr {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|t| {
                ArrowFunctionSignature::exact(
                    vec![
                        t.clone(),
                        t,
                        DataType::Int64,
                        DataType::Int64,
                        DataType::Int64,
                    ],
                    DataType::Int64,
                )
            })
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let source = input.column(0);
        let pattern = input.column(1);
        let positions = input
            .column(2)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let occurrences = input
            .column(3)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let ends = input
            .column(4)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let strings = source.as_any().downcast_ref::<StringArray>();
        let string_patterns = pattern.as_any().downcast_ref::<StringArray>();
        let bytes = source.as_any().downcast_ref::<BinaryArray>();
        let byte_patterns = pattern.as_any().downcast_ref::<BinaryArray>();
        let mut output = Vec::with_capacity(input.num_rows());
        let mut string_regex: Option<(String, regex::Regex)> = None;
        let mut byte_regex: Option<(String, regex::bytes::Regex)> = None;
        for i in 0..input.num_rows() {
            if input.columns().iter().any(|col| col.is_null(i)) {
                output.push(None);
                continue;
            }
            let (position, occurrence, end) =
                (positions.value(i), occurrences.value(i), ends.value(i));
            if position <= 0 || occurrence <= 0 || !(0..=1).contains(&end) {
                return Err("Invalid REGEXP_INSTR argument".into());
            }
            let index = usize::try_from(position - 1).unwrap_or(usize::MAX);
            let nth = usize::try_from(occurrence - 1).unwrap_or(usize::MAX);
            let answer = if let Some(values) = strings {
                let text = values.value(i);
                let pat = string_patterns.unwrap().value(i);
                if string_regex
                    .as_ref()
                    .is_none_or(|(previous, _)| previous != pat)
                {
                    string_regex = Some((
                        pat.to_owned(),
                        regex::Regex::new(pat).map_err(|_| "Invalid regular expression")?,
                    ));
                }
                let regex = &string_regex.as_ref().unwrap().1;
                if let Some((offset, _)) = text.char_indices().nth(index) {
                    regex
                        .find_iter(&text[offset..])
                        .nth(nth)
                        .map(|m| {
                            1 + index
                                + text[offset..offset + if end == 0 { m.start() } else { m.end() }]
                                    .chars()
                                    .count()
                        })
                        .unwrap_or(0)
                } else {
                    0
                }
            } else {
                let text = bytes.unwrap().value(i);
                let pat = std::str::from_utf8(byte_patterns.unwrap().value(i))
                    .map_err(|_| "Invalid regular expression")?;
                if byte_regex
                    .as_ref()
                    .is_none_or(|(previous, _)| previous != pat)
                {
                    byte_regex = Some((
                        pat.to_owned(),
                        regex::bytes::Regex::new(pat).map_err(|_| "Invalid regular expression")?,
                    ));
                }
                let regex = &byte_regex.as_ref().unwrap().1;
                if index < text.len() {
                    regex
                        .find_iter(&text[index..])
                        .nth(nth)
                        .map(|m| 1 + index + if end == 0 { m.start() } else { m.end() })
                        .unwrap_or(0)
                } else {
                    0
                }
            };
            output.push(Some(answer as i64));
        }
        Ok(Arc::new(Int64Array::from(output)))
    }
}
struct Substr;
impl VArrowScalar for Substr {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|t| {
                ArrowFunctionSignature::exact(vec![t.clone(), DataType::Int64, DataType::Int64], t)
            })
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input.column(0);
        let positions = input
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let lengths = input
            .column(2)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let bounds = |size: usize, pos: i64, len: i64| {
            let start = if pos > 0 {
                (pos as u64).saturating_sub(1).min(size as u64) as usize
            } else if pos == 0 {
                0
            } else {
                size.saturating_sub(pos.unsigned_abs().min(size as u64) as usize)
            };
            let end = start.saturating_add(len.max(0) as usize).min(size);
            (start, end)
        };
        if let Some(values) = values.as_any().downcast_ref::<StringArray>() {
            let mut out = Vec::with_capacity(input.num_rows());
            for i in 0..input.num_rows() {
                if values.is_null(i) || positions.is_null(i) || lengths.is_null(i) {
                    out.push(None);
                    continue;
                }
                let value = values.value(i);
                let (start, end) =
                    bounds(value.chars().count(), positions.value(i), lengths.value(i));
                let from = value
                    .char_indices()
                    .nth(start)
                    .map_or(value.len(), |(i, _)| i);
                let to = value
                    .char_indices()
                    .nth(end)
                    .map_or(value.len(), |(i, _)| i);
                out.push(Some(value[from..to].to_string()));
            }
            Ok(Arc::new(StringArray::from(out)))
        } else {
            let values = values.as_any().downcast_ref::<BinaryArray>().unwrap();
            let mut out = Vec::with_capacity(input.num_rows());
            for i in 0..input.num_rows() {
                if values.is_null(i) || positions.is_null(i) || lengths.is_null(i) {
                    out.push(None);
                    continue;
                }
                let value = values.value(i);
                let (start, end) = bounds(value.len(), positions.value(i), lengths.value(i));
                out.push(Some(&value[start..end]));
            }
            Ok(Arc::new(BinaryArray::from_iter(out)))
        }
    }
}
pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Normalize>("bq_normalize")?;
    db.register_scalar_function::<SafeUtf8>("bq_safe_utf8")?;
    db.register_scalar_function::<RegexpInstr>("bq_regexp_instr")?;
    db.register_scalar_function::<Substr>("bq_substr")
}
