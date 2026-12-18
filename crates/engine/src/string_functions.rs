use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, BinaryArray, BooleanArray, Float64Array, Int64Array, RecordBatch, StringArray,
        },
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
struct FormatText;
impl VArrowScalar for FormatText {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [
            DataType::Utf8,
            DataType::Binary,
            DataType::Int64,
            DataType::Float64,
            DataType::Boolean,
        ]
        .into_iter()
        .map(|t| ArrowFunctionSignature::exact(vec![t, DataType::Boolean], DataType::Utf8))
        .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input.column(0);
        let literal = input
            .column(1)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if literal.is_null(i) {
                out.push(None);
                continue;
            }
            if values.is_null(i) {
                out.push(Some("NULL".to_owned()));
                continue;
            }
            let quoted = literal.value(i);
            let result = if let Some(v) = values.as_any().downcast_ref::<StringArray>() {
                if quoted {
                    quote_format_value(v.value(i), false)
                } else {
                    v.value(i).to_owned()
                }
            } else if let Some(v) = values.as_any().downcast_ref::<BinaryArray>() {
                format_bytes(v.value(i), quoted)
            } else if let Some(v) = values.as_any().downcast_ref::<Int64Array>() {
                v.value(i).to_string()
            } else if let Some(v) = values.as_any().downcast_ref::<Float64Array>() {
                let mut s = v.value(i).to_string();
                if v.value(i).is_finite() && !s.contains(['.', 'e', 'E']) {
                    s.push_str(".0");
                }
                s
            } else {
                values
                    .as_any()
                    .downcast_ref::<BooleanArray>()
                    .unwrap()
                    .value(i)
                    .to_string()
            };
            out.push(Some(result));
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}
fn format_bytes(value: &[u8], quoted: bool) -> String {
    let quote = if value.contains(&b'"') && !value.contains(&b'\'') {
        '\''
    } else {
        '"'
    };
    let mut result = String::new();
    if quoted {
        result.push('b');
        result.push(quote);
    }
    for &byte in value {
        match byte {
            b'\\' => result.push_str("\\\\"),
            b'\n' => result.push_str("\\n"),
            b'\r' => result.push_str("\\r"),
            b'\t' => result.push_str("\\t"),
            b'\'' | b'"' if !quoted || byte == quote as u8 => {
                result.push('\\');
                result.push(char::from(byte));
            }
            32..=126 => result.push(char::from(byte)),
            _ => result.push_str(&format!("\\x{byte:02x}")),
        }
    }
    if quoted {
        result.push(quote);
    }
    result
}
fn quote_format_value(value: &str, bytes: bool) -> String {
    let quote = if value.contains('"') && !value.contains('\'') {
        '\''
    } else {
        '"'
    };
    let mut result = String::with_capacity(value.len() + 3);
    if bytes {
        result.push('b');
    }
    result.push(quote);
    for c in value.chars() {
        match c {
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            _ if c == quote => {
                result.push('\\');
                result.push(c);
            }
            _ => result.push(c),
        }
    }
    result.push(quote);
    result
}

struct FormatGrouped;
impl VArrowScalar for FormatGrouped {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Int64,
                DataType::Utf8,
                DataType::Utf8,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let widths = input
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let aligns = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let groups = input
            .column(3)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || widths.is_null(i) || aligns.is_null(i) || groups.is_null(i) {
                out.push(None);
                continue;
            }
            let value = values.value(i);
            let sign_len = usize::from(value.starts_with(['-', '+', ' ']));
            let (sign, unsigned) = value.split_at(sign_len);
            let (prefix, unsigned) = if groups.value(i).starts_with("hex")
                && (unsigned.starts_with("0x") || unsigned.starts_with("0X"))
            {
                unsigned.split_at(2)
            } else {
                ("", unsigned)
            };
            let end = unsigned.find(['.', 'e', 'E']).unwrap_or(unsigned.len());
            let (integer, rest) = unsigned.split_at(end);
            let group_size = if groups.value(i) == "decimal" { 3 } else { 4 };
            let separator = if groups.value(i) == "hex" { ':' } else { ',' };
            let grouped = if !matches!(groups.value(i), "none" | "hex_none")
                && integer.bytes().all(|c| c.is_ascii_hexdigit())
            {
                let mut grouped = String::with_capacity(integer.len() + integer.len() / group_size);
                for (j, c) in integer.chars().enumerate() {
                    if j > 0 && (integer.len() - j) % group_size == 0 {
                        grouped.push(separator);
                    }
                    grouped.push(c);
                }
                grouped
            } else {
                integer.to_owned()
            };
            let width = usize::try_from(widths.value(i)).unwrap_or(0);
            let padding =
                width.saturating_sub(sign.len() + prefix.len() + grouped.len() + rest.len());
            let result = match aligns.value(i) {
                "left" => format!("{sign}{prefix}{grouped}{rest}{}", " ".repeat(padding)),
                "zero" => format!("{sign}{prefix}{}{grouped}{rest}", "0".repeat(padding)),
                _ => format!("{}{sign}{prefix}{grouped}{rest}", " ".repeat(padding)),
            };
            out.push(Some(result));
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}

struct Replace;
impl VArrowScalar for Replace {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|t| ArrowFunctionSignature::exact(vec![t.clone(), t.clone(), t.clone()], t))
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        if let Some(a) = input.column(0).as_any().downcast_ref::<StringArray>() {
            let b = input
                .column(1)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap();
            let c = input
                .column(2)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap();
            let mut out = Vec::with_capacity(input.num_rows());
            for i in 0..input.num_rows() {
                if a.is_null(i) || b.is_null(i) || c.is_null(i) {
                    out.push(None);
                    continue;
                }
                out.push(Some(if b.value(i).is_empty() {
                    a.value(i).to_owned()
                } else {
                    a.value(i).replace(b.value(i), c.value(i))
                }));
            }
            Ok(Arc::new(StringArray::from(out)))
        } else {
            let a = input
                .column(0)
                .as_any()
                .downcast_ref::<BinaryArray>()
                .unwrap();
            let b = input
                .column(1)
                .as_any()
                .downcast_ref::<BinaryArray>()
                .unwrap();
            let c = input
                .column(2)
                .as_any()
                .downcast_ref::<BinaryArray>()
                .unwrap();
            let mut out = Vec::with_capacity(input.num_rows());
            for i in 0..input.num_rows() {
                if a.is_null(i) || b.is_null(i) || c.is_null(i) {
                    out.push(None);
                    continue;
                }
                let (value, needle, replacement) = (a.value(i), b.value(i), c.value(i));
                let mut result = Vec::new();
                if needle.is_empty() {
                    result.extend_from_slice(value);
                } else {
                    let mut pos = 0;
                    while pos < value.len() {
                        if value[pos..].starts_with(needle) {
                            result.extend_from_slice(replacement);
                            pos += needle.len();
                        } else {
                            result.push(value[pos]);
                            pos += 1;
                        }
                    }
                }
                out.push(Some(result));
            }
            Ok(Arc::new(BinaryArray::from_iter(
                out.iter().map(|v| v.as_deref()),
            )))
        }
    }
}

struct Trim;
struct Ltrim;
struct Rtrim;
fn trim_signatures() -> Vec<ArrowFunctionSignature> {
    [DataType::Utf8, DataType::Binary]
        .into_iter()
        .map(|t| ArrowFunctionSignature::exact(vec![t.clone(), t.clone()], t))
        .collect()
}
fn trim(input: RecordBatch, left: bool, right: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    if let Some(values) = input.column(0).as_any().downcast_ref::<StringArray>() {
        let chars = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || chars.is_null(i) {
                out.push(None);
                continue;
            }
            let mut v = values.value(i);
            if left {
                v = v.trim_start_matches(|c| chars.value(i).contains(c));
            }
            if right {
                v = v.trim_end_matches(|c| chars.value(i).contains(c));
            }
            out.push(Some(v));
        }
        Ok(Arc::new(StringArray::from(out)))
    } else {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let chars = input
            .column(1)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || chars.is_null(i) {
                out.push(None);
                continue;
            }
            let v = values.value(i);
            let c = chars.value(i);
            let start = if left {
                v.iter().position(|b| !c.contains(b)).unwrap_or(v.len())
            } else {
                0
            };
            let end = if right {
                v.iter()
                    .rposition(|b| !c.contains(b))
                    .map_or(start, |i| (i + 1).max(start))
            } else {
                v.len()
            };
            out.push(Some(&v[start..end]));
        }
        Ok(Arc::new(BinaryArray::from_iter(out)))
    }
}
macro_rules! trim_impl {
    ($name:ident, $left:expr, $right:expr) => {
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                trim_signatures()
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                trim(input, $left, $right)
            }
        }
    };
}
trim_impl!(Trim, true, true);
trim_impl!(Ltrim, true, false);
trim_impl!(Rtrim, false, true);

struct StartsWith;
struct EndsWith;
fn prefix_suffix(input: RecordBatch, prefix: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let a = input.column(0);
    let b = input.column(1);
    let strings = a.as_any().downcast_ref::<StringArray>();
    let string_patterns = b.as_any().downcast_ref::<StringArray>();
    let bytes = a.as_any().downcast_ref::<BinaryArray>();
    let byte_patterns = b.as_any().downcast_ref::<BinaryArray>();
    let mut out = Vec::with_capacity(input.num_rows());
    for i in 0..input.num_rows() {
        if a.is_null(i) || b.is_null(i) {
            out.push(None);
            continue;
        }
        let (value, pattern): (&[u8], &[u8]) = if let Some(strings) = strings {
            (
                strings.value(i).as_bytes(),
                string_patterns.unwrap().value(i).as_bytes(),
            )
        } else {
            (bytes.unwrap().value(i), byte_patterns.unwrap().value(i))
        };
        out.push(Some(if prefix {
            value.starts_with(pattern)
        } else {
            value.ends_with(pattern)
        }));
    }
    Ok(Arc::new(BooleanArray::from(out)))
}
fn prefix_signatures() -> Vec<ArrowFunctionSignature> {
    [DataType::Utf8, DataType::Binary]
        .into_iter()
        .map(|t| ArrowFunctionSignature::exact(vec![t.clone(), t], DataType::Boolean))
        .collect()
}
impl VArrowScalar for StartsWith {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        prefix_signatures()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        prefix_suffix(input, true)
    }
}
impl VArrowScalar for EndsWith {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        prefix_signatures()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        prefix_suffix(input, false)
    }
}

struct EditDistance;
impl VArrowScalar for EditDistance {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let b = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if a.is_null(i) || b.is_null(i) {
                out.push(None);
                continue;
            }
            let (left, right) = (a.value(i), b.value(i));
            let (left, right) = if left.chars().count() < right.chars().count() {
                (left, right)
            } else {
                (right, left)
            };
            let chars: Vec<char> = left.chars().collect();
            let mut row: Vec<usize> = (0..=chars.len()).collect();
            for (j, c) in right.chars().enumerate() {
                let mut diagonal = row[0];
                row[0] = j + 1;
                for (k, &d) in chars.iter().enumerate() {
                    let prev = row[k + 1];
                    row[k + 1] = (prev + 1)
                        .min(row[k] + 1)
                        .min(diagonal + usize::from(c != d));
                    diagonal = prev;
                }
            }
            out.push(Some(row[chars.len()] as i64));
        }
        Ok(Arc::new(Int64Array::from(out)))
    }
}

struct Soundex;
impl VArrowScalar for Soundex {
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
        let mut result = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) {
                result.push(None);
                continue;
            }
            let mut letters = values
                .value(i)
                .bytes()
                .filter(u8::is_ascii_alphabetic)
                .map(|c| c.to_ascii_uppercase());
            let Some(first) = letters.next() else {
                result.push(Some(String::new()));
                continue;
            };
            let code = |c| match c {
                b'B' | b'F' | b'P' | b'V' => b'1',
                b'C' | b'G' | b'J' | b'K' | b'Q' | b'S' | b'X' | b'Z' => b'2',
                b'D' | b'T' => b'3',
                b'L' => b'4',
                b'M' | b'N' => b'5',
                b'R' => b'6',
                _ => b'0',
            };
            let mut out = String::with_capacity(4);
            out.push(char::from(first));
            let mut prev = code(first);
            for c in letters {
                if matches!(c, b'H' | b'W') {
                    continue;
                }
                let next = code(c);
                if next != b'0' && next != prev {
                    out.push(char::from(next));
                    if out.len() == 4 {
                        break;
                    }
                }
                prev = next;
            }
            while out.len() < 4 {
                out.push('0');
            }
            result.push(Some(out));
        }
        Ok(Arc::new(StringArray::from(result)))
    }
}

struct Initcap;
impl VArrowScalar for Initcap {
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
        let delimiters = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut result = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || delimiters.is_null(i) {
                result.push(None);
                continue;
            }
            let mut upper = true;
            let mut out = String::with_capacity(values.value(i).len());
            for c in values.value(i).chars() {
                if delimiters.value(i).contains(c) {
                    out.push(c);
                    upper = true;
                } else {
                    if upper {
                        out.extend(c.to_uppercase());
                    } else {
                        out.extend(c.to_lowercase());
                    }
                    upper = false;
                }
            }
            result.push(Some(out));
        }
        Ok(Arc::new(StringArray::from(result)))
    }
}

struct Instr;
impl VArrowScalar for Instr {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|t| {
                ArrowFunctionSignature::exact(
                    vec![t.clone(), t, DataType::Int64, DataType::Int64],
                    DataType::Int64,
                )
            })
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let source = input.column(0);
        let needle = input.column(1);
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
        let strings = source.as_any().downcast_ref::<StringArray>();
        let string_needles = needle.as_any().downcast_ref::<StringArray>();
        let bytes = source.as_any().downcast_ref::<BinaryArray>();
        let byte_needles = needle.as_any().downcast_ref::<BinaryArray>();
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if input.columns().iter().any(|c| c.is_null(i)) {
                out.push(None);
                continue;
            }
            let (position, occurrence) = (positions.value(i), occurrences.value(i));
            if position == 0 || occurrence <= 0 {
                return Err("Invalid INSTR argument".into());
            }
            let (text, pattern, is_string): (&[u8], &[u8], bool) = if let Some(values) = strings {
                (
                    values.value(i).as_bytes(),
                    string_needles.unwrap().value(i).as_bytes(),
                    true,
                )
            } else {
                (
                    bytes.unwrap().value(i),
                    byte_needles.unwrap().value(i),
                    false,
                )
            };
            let len = if is_string {
                std::str::from_utf8(text).unwrap().chars().count()
            } else {
                text.len()
            };
            let start = if position > 0 {
                position - 1
            } else {
                (len as i64)
                    .saturating_add(position)
                    .saturating_add(i64::from(pattern.is_empty()))
            };
            let mut result = 0;
            if start >= 0 && start <= len as i64 {
                if pattern.is_empty() {
                    let index = if position > 0 {
                        start.checked_add(occurrence - 1)
                    } else {
                        start.checked_sub(occurrence - 1)
                    };
                    if let Some(index) = index.filter(|&j| j >= 0 && j <= len as i64) {
                        result = index + 1;
                    }
                } else {
                    let find = |iter: &mut dyn Iterator<Item = (usize, usize)>| {
                        let mut remaining = occurrence;
                        for (index, offset) in iter {
                            if (if position > 0 {
                                index as i64 >= start
                            } else {
                                index as i64 <= start
                            }) && text[offset..].starts_with(pattern)
                            {
                                remaining -= 1;
                                if remaining == 0 {
                                    return index as i64 + 1;
                                }
                            }
                        }
                        0
                    };
                    result = if is_string {
                        let text = std::str::from_utf8(text).unwrap();
                        if position > 0 {
                            find(
                                &mut text
                                    .char_indices()
                                    .enumerate()
                                    .map(|(i, (offset, _))| (i, offset)),
                            )
                        } else {
                            find(
                                &mut text
                                    .char_indices()
                                    .rev()
                                    .enumerate()
                                    .map(|(i, (offset, _))| (len - 1 - i, offset)),
                            )
                        }
                    } else if position > 0 {
                        find(&mut (0..len).map(|i| (i, i)))
                    } else {
                        find(&mut (0..len).rev().map(|i| (i, i)))
                    };
                }
            }
            out.push(Some(result));
        }
        Ok(Arc::new(Int64Array::from(out)))
    }
}
struct RegexpContains;
impl VArrowScalar for RegexpContains {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        prefix_signatures()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let source = input.column(0);
        let pattern = input.column(1);
        let mut out = Vec::with_capacity(input.num_rows());
        if let Some(values) = source.as_any().downcast_ref::<StringArray>() {
            let patterns = pattern.as_any().downcast_ref::<StringArray>().unwrap();
            let mut cache: Option<(String, regex::Regex)> = None;
            for i in 0..input.num_rows() {
                if source.is_null(i) || pattern.is_null(i) {
                    out.push(None);
                    continue;
                }
                let pat = patterns.value(i);
                if cache.as_ref().is_none_or(|(previous, _)| previous != pat) {
                    cache = Some((
                        pat.to_owned(),
                        regex::Regex::new(pat).map_err(|_| "Invalid regular expression")?,
                    ));
                }
                out.push(Some(cache.as_ref().unwrap().1.is_match(values.value(i))));
            }
        } else {
            let values = source.as_any().downcast_ref::<BinaryArray>().unwrap();
            let patterns = pattern.as_any().downcast_ref::<BinaryArray>().unwrap();
            let mut cache: Option<(String, regex::bytes::Regex)> = None;
            for i in 0..input.num_rows() {
                if source.is_null(i) || pattern.is_null(i) {
                    out.push(None);
                    continue;
                }
                let pat = std::str::from_utf8(patterns.value(i))
                    .map_err(|_| "Invalid regular expression")?;
                if cache.as_ref().is_none_or(|(previous, _)| previous != pat) {
                    cache = Some((
                        pat.to_owned(),
                        regex::bytes::RegexBuilder::new(pat)
                            .unicode(false)
                            .build()
                            .map_err(|_| "Invalid regular expression")?,
                    ));
                }
                out.push(Some(cache.as_ref().unwrap().1.is_match(values.value(i))));
            }
        }
        Ok(Arc::new(BooleanArray::from(out)))
    }
}

struct RegexpExtract;
impl VArrowScalar for RegexpExtract {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|t| {
                ArrowFunctionSignature::exact(
                    vec![t.clone(), t.clone(), DataType::Int64, DataType::Int64],
                    t,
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
        if let Some(values) = source.as_any().downcast_ref::<StringArray>() {
            let patterns = pattern.as_any().downcast_ref::<StringArray>().unwrap();
            let mut out = Vec::with_capacity(input.num_rows());
            let mut cache: Option<(String, regex::Regex)> = None;
            for i in 0..input.num_rows() {
                if input.columns().iter().any(|c| c.is_null(i)) {
                    out.push(None);
                    continue;
                }
                let (position, occurrence) = (positions.value(i), occurrences.value(i));
                if position <= 0 || occurrence <= 0 {
                    return Err("Position and occurrence must be positive".into());
                }
                let pattern = patterns.value(i);
                if cache
                    .as_ref()
                    .is_none_or(|(previous, _)| previous != pattern)
                {
                    cache = Some((
                        pattern.to_owned(),
                        regex::Regex::new(pattern).map_err(|_| "Invalid regular expression")?,
                    ));
                }
                let re = &cache.as_ref().unwrap().1;
                if re.captures_len() > 2 {
                    return Err("Regular expression has more than one capturing group".into());
                }
                let text = values.value(i);
                let pos = usize::try_from(position - 1).unwrap_or(usize::MAX);
                let offset = if pos == text.chars().count() {
                    Some(text.len())
                } else {
                    text.char_indices().nth(pos).map(|(j, _)| j)
                };
                let result = offset
                    .and_then(|offset| {
                        re.captures_iter(&text[offset..])
                            .nth((occurrence - 1) as usize)
                    })
                    .and_then(|c| {
                        c.get(if re.captures_len() == 1 { 0 } else { 1 })
                            .map(|m| m.as_str().to_owned())
                    });
                out.push(result);
            }
            Ok(Arc::new(StringArray::from(out)))
        } else {
            let values = source.as_any().downcast_ref::<BinaryArray>().unwrap();
            let patterns = pattern.as_any().downcast_ref::<BinaryArray>().unwrap();
            let mut out: Vec<Option<Vec<u8>>> = Vec::with_capacity(input.num_rows());
            let mut cache: Option<(String, regex::bytes::Regex)> = None;
            for i in 0..input.num_rows() {
                if input.columns().iter().any(|c| c.is_null(i)) {
                    out.push(None);
                    continue;
                }
                let (position, occurrence) = (positions.value(i), occurrences.value(i));
                if position <= 0 || occurrence <= 0 {
                    return Err("Position and occurrence must be positive".into());
                }
                let pattern = std::str::from_utf8(patterns.value(i))
                    .map_err(|_| "Invalid regular expression")?;
                if cache
                    .as_ref()
                    .is_none_or(|(previous, _)| previous != pattern)
                {
                    cache = Some((
                        pattern.to_owned(),
                        regex::bytes::RegexBuilder::new(pattern)
                            .unicode(false)
                            .build()
                            .map_err(|_| "Invalid regular expression")?,
                    ));
                }
                let re = &cache.as_ref().unwrap().1;
                if re.captures_len() > 2 {
                    return Err("Regular expression has more than one capturing group".into());
                }
                let text = values.value(i);
                let pos = usize::try_from(position - 1).unwrap_or(usize::MAX);
                let result = text
                    .get(pos..)
                    .and_then(|text| re.captures_iter(text).nth((occurrence - 1) as usize))
                    .and_then(|c| {
                        c.get(if re.captures_len() == 1 { 0 } else { 1 })
                            .map(|m| m.as_bytes().to_vec())
                    });
                out.push(result);
            }
            Ok(Arc::new(BinaryArray::from_iter(
                out.iter().map(|v| v.as_deref()),
            )))
        }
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
                if regex.captures_len() > 2 {
                    return Err("Regular expression has more than one capturing group".into());
                }
                if pat.is_empty() {
                    0
                } else if let Some((offset, _)) = text.char_indices().nth(index) {
                    regex
                        .captures_iter(&text[offset..])
                        .nth(nth)
                        .and_then(|c| c.get(if regex.captures_len() == 1 { 0 } else { 1 }))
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
                        regex::bytes::RegexBuilder::new(pat)
                            .unicode(false)
                            .build()
                            .map_err(|_| "Invalid regular expression")?,
                    ));
                }
                let regex = &byte_regex.as_ref().unwrap().1;
                if regex.captures_len() > 2 {
                    return Err("Regular expression has more than one capturing group".into());
                }
                if !pat.is_empty() && index < text.len() {
                    regex
                        .captures_iter(&text[index..])
                        .nth(nth)
                        .and_then(|c| c.get(if regex.captures_len() == 1 { 0 } else { 1 }))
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
                if lengths.value(i) < 0 {
                    return Err("Negative substring length".into());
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
                if lengths.value(i) < 0 {
                    return Err("Negative substring length".into());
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
    db.register_scalar_function::<FormatText>("bq_format_text")?;
    db.register_scalar_function::<FormatGrouped>("bq_format_grouped")?;
    db.register_scalar_function::<Replace>("bq_replace")?;
    db.register_scalar_function::<Trim>("bq_trim")?;
    db.register_scalar_function::<Ltrim>("bq_ltrim")?;
    db.register_scalar_function::<Rtrim>("bq_rtrim")?;
    db.register_scalar_function::<StartsWith>("bq_starts_with")?;
    db.register_scalar_function::<EndsWith>("bq_ends_with")?;
    db.register_scalar_function::<EditDistance>("bq_edit_distance")?;
    db.register_scalar_function::<Soundex>("bq_soundex")?;
    db.register_scalar_function::<Initcap>("bq_initcap")?;
    db.register_scalar_function::<Instr>("bq_instr")?;
    db.register_scalar_function::<RegexpContains>("bq_regexp_contains")?;
    db.register_scalar_function::<RegexpExtract>("bq_regexp_extract")?;
    db.register_scalar_function::<RegexpInstr>("bq_regexp_instr")?;
    db.register_scalar_function::<Substr>("bq_substr")
}
