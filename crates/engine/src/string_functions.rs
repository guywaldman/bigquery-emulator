use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, BinaryArray, BooleanArray, Float64Array, Int64Array, ListArray, RecordBatch,
            StringArray,
            builder::{BinaryBuilder, Int64Builder, ListBuilder, StringBuilder},
        },
        datatypes::{DataType, Field},
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};
use unicode_normalization::UnicodeNormalization;

struct Normalize;
struct Like;
impl VArrowScalar for Like {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|typ| ArrowFunctionSignature::exact(vec![typ.clone(), typ], DataType::Boolean))
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input.column(0);
        let patterns = input.column(1);
        let mut result = Vec::with_capacity(input.num_rows());
        let mut cache: Option<(Vec<u8>, regex::bytes::Regex)> = None;
        let text = values.as_any().downcast_ref::<StringArray>();
        for i in 0..input.num_rows() {
            if values.is_null(i) || patterns.is_null(i) {
                result.push(None);
                continue;
            }
            let (value, pattern) = if let Some(values) = text {
                (
                    values.value(i).as_bytes(),
                    patterns
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .unwrap()
                        .value(i)
                        .as_bytes(),
                )
            } else {
                (
                    values
                        .as_any()
                        .downcast_ref::<BinaryArray>()
                        .unwrap()
                        .value(i),
                    patterns
                        .as_any()
                        .downcast_ref::<BinaryArray>()
                        .unwrap()
                        .value(i),
                )
            };
            if cache.as_ref().is_none_or(|(last, _)| last != pattern) {
                let mut re = String::from("\\A");
                if text.is_some() {
                    let mut chars = std::str::from_utf8(pattern)?.chars();
                    while let Some(ch) = chars.next() {
                        if ch == '\\' {
                            re.push_str(&regex::escape(
                                &chars.next().ok_or("Invalid LIKE pattern")?.to_string(),
                            ));
                        } else if ch == '%' {
                            re.push_str(".*");
                        } else if ch == '_' {
                            re.push('.');
                        } else {
                            re.push_str(&regex::escape(&ch.to_string()));
                        }
                    }
                } else {
                    let mut bytes = pattern.iter().copied();
                    while let Some(byte) = bytes.next() {
                        if byte == b'\\' {
                            re.push_str(&format!(
                                "\\x{:02X}",
                                bytes.next().ok_or("Invalid LIKE pattern")?
                            ));
                        } else if byte == b'%' {
                            re.push_str(".*");
                        } else if byte == b'_' {
                            re.push('.');
                        } else {
                            re.push_str(&format!("\\x{byte:02X}"));
                        }
                    }
                }
                re.push_str("\\z");
                let re = regex::bytes::RegexBuilder::new(&re)
                    .unicode(text.is_some())
                    .dot_matches_new_line(true)
                    .build()
                    .map_err(|_| "Invalid LIKE pattern")?;
                cache = Some((pattern.to_vec(), re));
            }
            result.push(Some(cache.as_ref().unwrap().1.is_match(value)));
        }
        Ok(Arc::new(BooleanArray::from(result)))
    }
}
struct SplitBytes;
impl VArrowScalar for SplitBytes {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary, DataType::Binary],
            DataType::List(Arc::new(Field::new("item", DataType::Binary, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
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
        let mut result = ListBuilder::new(BinaryBuilder::new());
        for i in 0..input.num_rows() {
            if a.is_null(i) || b.is_null(i) {
                result.append(false);
                continue;
            }
            let (value, delimiter) = (a.value(i), b.value(i));
            if delimiter.is_empty() {
                if value.is_empty() {
                    result.values().append_value([]);
                }
                for byte in value {
                    result.values().append_value([*byte]);
                }
            } else {
                let mut start = 0;
                while let Some(offset) = value[start..]
                    .windows(delimiter.len())
                    .position(|part| part == delimiter)
                {
                    result.values().append_value(&value[start..start + offset]);
                    start += offset + delimiter.len();
                }
                result.values().append_value(&value[start..]);
            }
            result.append(true);
        }
        Ok(Arc::new(result.finish()))
    }
}
struct NormalizeCasefold;
struct ToCodePoints;
impl VArrowScalar for ToCodePoints {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        let result = DataType::List(Arc::new(Field::new("item", DataType::Int64, true)));
        vec![
            ArrowFunctionSignature::exact(vec![DataType::Utf8], result.clone()),
            ArrowFunctionSignature::exact(vec![DataType::Binary], result),
        ]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input.column(0);
        let mut output = ListBuilder::new(Int64Builder::new());
        for i in 0..values.len() {
            if values.is_null(i) {
                output.append(false);
                continue;
            }
            if let Some(text) = values.as_any().downcast_ref::<StringArray>() {
                for c in text.value(i).chars() {
                    output.values().append_value(c as i64);
                }
            } else if let Some(bytes) = values.as_any().downcast_ref::<BinaryArray>() {
                for c in bytes.value(i) {
                    output.values().append_value(i64::from(*c));
                }
            } else {
                return Err("Invalid TO_CODE_POINTS input".into());
            }
            output.append(true);
        }
        Ok(Arc::new(output.finish()))
    }
}
struct CodePointsToString;
struct CodePointsToBytes;
struct AggregateStrings;
impl VArrowScalar for AggregateStrings {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .flat_map(|typ| {
                let list = DataType::List(Arc::new(Field::new("item", typ.clone(), true)));
                [
                    ArrowFunctionSignature::exact(vec![list.clone()], typ.clone()),
                    ArrowFunctionSignature::exact(vec![list, typ.clone()], typ),
                ]
            })
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let lists = input
            .column(0)
            .as_any()
            .downcast_ref::<ListArray>()
            .ok_or("invalid aggregate input")?;
        let binary = matches!(lists.value_type(), DataType::Binary);
        let mut bytes = BinaryBuilder::new();
        let mut strings = StringBuilder::new();
        for i in 0..lists.len() {
            if lists.is_null(i) || (input.num_columns() > 1 && input.column(1).is_null(i)) {
                if binary {
                    bytes.append_null()
                } else {
                    strings.append_null()
                }
                continue;
            }
            let list = lists.value(i);
            if list.is_empty() {
                if binary {
                    bytes.append_null()
                } else {
                    strings.append_null()
                }
                continue;
            }
            let delimiter: &[u8] = if input.num_columns() == 1 {
                b","
            } else if binary {
                input
                    .column(1)
                    .as_any()
                    .downcast_ref::<BinaryArray>()
                    .ok_or("invalid delimiter")?
                    .value(i)
            } else {
                input
                    .column(1)
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .ok_or("invalid delimiter")?
                    .value(i)
                    .as_bytes()
            };
            let binary_values = list.as_any().downcast_ref::<BinaryArray>();
            let string_values = list.as_any().downcast_ref::<StringArray>();
            let value = |j| -> Result<&[u8], Box<dyn Error>> {
                if let Some(values) = binary_values {
                    Ok(values.value(j))
                } else if let Some(values) = string_values {
                    Ok(values.value(j).as_bytes())
                } else {
                    Err("invalid aggregate value".into())
                }
            };
            let mut size = delimiter
                .len()
                .checked_mul(list.len() - 1)
                .ok_or("aggregate output too large")?;
            for j in 0..list.len() {
                size = size
                    .checked_add(value(j)?.len())
                    .ok_or("aggregate output too large")?;
            }
            if size > 10 * 1024 * 1024 {
                return Err("aggregate output too large".into());
            }
            let mut out = Vec::with_capacity(size);
            for j in 0..list.len() {
                if j != 0 {
                    out.extend_from_slice(delimiter);
                }
                out.extend_from_slice(value(j)?);
            }
            if binary {
                bytes.append_value(out)
            } else {
                strings.append_value(std::str::from_utf8(&out)?)
            }
        }
        if binary {
            Ok(Arc::new(bytes.finish()))
        } else {
            Ok(Arc::new(strings.finish()))
        }
    }
}
fn code_points(input: RecordBatch, bytes: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let lists = input
        .column(0)
        .as_any()
        .downcast_ref::<ListArray>()
        .unwrap();
    let mut result = Vec::with_capacity(lists.len());
    for i in 0..lists.len() {
        if lists.is_null(i) {
            result.push(None);
            continue;
        }
        let list = lists.value(i);
        let points = list
            .as_any()
            .downcast_ref::<Int64Array>()
            .ok_or("Invalid code points")?;
        if points.null_count() != 0 {
            result.push(None);
            continue;
        }
        let mut out = Vec::new();
        for j in 0..points.len() {
            let value = points.value(j);
            if bytes {
                out.push(u8::try_from(value).map_err(|_| "Invalid byte code point")?);
            } else {
                let c = u32::try_from(value)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or("Invalid Unicode code point")?;
                let mut buffer = [0; 4];
                out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
            }
            if out.len() > 10 * 1024 * 1024 {
                return Err("Code point output too large".into());
            }
        }
        result.push(Some(out));
    }
    if bytes {
        Ok(Arc::new(BinaryArray::from_iter(
            result.iter().map(|v| v.as_deref()),
        )))
    } else {
        Ok(Arc::new(StringArray::from(
            result
                .iter()
                .map(|v| v.as_ref().map(|v| std::str::from_utf8(v).unwrap()))
                .collect::<Vec<_>>(),
        )))
    }
}
macro_rules! code_points_impl {
    ($name:ident, $bytes:expr, $output:expr) => {
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::List(Arc::new(Field::new(
                        "item",
                        DataType::Int64,
                        true,
                    )))],
                    $output,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                code_points(input, $bytes)
            }
        }
    };
}
code_points_impl!(CodePointsToString, false, DataType::Utf8);
code_points_impl!(CodePointsToBytes, true, DataType::Binary);
impl VArrowScalar for Normalize {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        normalize(input, false)
    }
}
impl VArrowScalar for NormalizeCasefold {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        Normalize::signatures()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        normalize(input, true)
    }
}
fn normalize(input: RecordBatch, fold: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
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
        let normalized: String = match modes.value(i) {
            "NFC" => value.nfc().collect::<String>(),
            "NFD" => value.nfd().collect(),
            "NFKC" => value.nfkc().collect(),
            "NFKD" => value.nfkd().collect(),
            _ => return Err("Invalid normalization mode".into()),
        };
        output.push(Some(if fold {
            unicase::UniCase::new(normalized).to_folded_case()
        } else {
            normalized
        }));
    }
    Ok(Arc::new(StringArray::from(output)))
}
struct BytesAsciiCase;
impl VArrowScalar for BytesAsciiCase {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary, DataType::Boolean],
            DataType::Binary,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let upper = input
            .column(1)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut result = BinaryBuilder::new();
        for i in 0..input.num_rows() {
            if values.is_null(i) || upper.is_null(i) {
                result.append_null();
                continue;
            }
            let bytes: Vec<u8> = values
                .value(i)
                .iter()
                .map(|b| {
                    if upper.value(i) {
                        b.to_ascii_uppercase()
                    } else {
                        b.to_ascii_lowercase()
                    }
                })
                .collect();
            result.append_value(bytes);
        }
        Ok(Arc::new(result.finish()))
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
        let types = [
            DataType::Utf8,
            DataType::Binary,
            DataType::Int64,
            DataType::Float64,
            DataType::Boolean,
        ];
        types
            .iter()
            .cloned()
            .chain(
                types
                    .iter()
                    .cloned()
                    .map(|t| DataType::List(Arc::new(Field::new("item", t, true)))),
            )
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
            let result = format_text_value(values.as_ref(), i, literal.value(i));
            out.push(Some(result));
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}
fn format_text_value(values: &dyn Array, i: usize, quoted: bool) -> String {
    if values.is_null(i) {
        return "NULL".to_owned();
    }
    if let Some(list) = values.as_any().downcast_ref::<ListArray>() {
        let elements = list.value(i);
        let mut rendered = String::from("[");
        for index in 0..elements.len() {
            if index > 0 {
                rendered.push_str(", ");
            }
            rendered.push_str(&format_text_value(elements.as_ref(), index, quoted));
        }
        rendered.push(']');
        return rendered;
    }
    if let Some(v) = values.as_any().downcast_ref::<StringArray>() {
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
            let end = if groups.value(i).starts_with("hex") || groups.value(i) == "octal" {
                unsigned.len()
            } else {
                unsigned.find(['.', 'e', 'E']).unwrap_or(unsigned.len())
            };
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
            if width > 10_000 {
                return Err("FORMAT width exceeds limit".into());
            }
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
    vec![
        ArrowFunctionSignature::exact(vec![DataType::Utf8], DataType::Utf8),
        ArrowFunctionSignature::exact(vec![DataType::Utf8, DataType::Utf8], DataType::Utf8),
        ArrowFunctionSignature::exact(vec![DataType::Binary, DataType::Binary], DataType::Binary),
    ]
}
fn trim(input: RecordBatch, left: bool, right: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    if let Some(values) = input.column(0).as_any().downcast_ref::<StringArray>() {
        let chars = (input.num_columns() == 2).then(|| {
            input
                .column(1)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
        });
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || chars.is_some_and(|c| c.is_null(i)) {
                out.push(None);
                continue;
            }
            let mut v = values.value(i);
            if left {
                v = if let Some(chars) = chars {
                    v.trim_start_matches(|c| chars.value(i).contains(c))
                } else {
                    v.trim_start_matches(char::is_whitespace)
                };
            }
            if right {
                v = if let Some(chars) = chars {
                    v.trim_end_matches(|c| chars.value(i).contains(c))
                } else {
                    v.trim_end_matches(char::is_whitespace)
                };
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

struct CollatedInstr;
impl VArrowScalar for CollatedInstr {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Int64,
                DataType::Int64,
                DataType::Utf8,
            ],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let value = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let pattern = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let position = input
            .column(2)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let occurrence = input
            .column(3)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let specs = input
            .column(4)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if input.columns().iter().any(|c| c.is_null(i)) {
                output.push(None);
                continue;
            }
            let (text, needle, pos, nth, spec) = (
                value.value(i),
                pattern.value(i),
                position.value(i),
                occurrence.value(i),
                specs.value(i),
            );
            if pos == 0 || nth <= 0 {
                return Err("Invalid INSTR argument".into());
            }
            let result = if spec.is_empty() || spec == "binary" {
                let len = text.chars().count() as i64;
                let start = if pos > 0 {
                    pos - 1
                } else {
                    len.saturating_add(pos)
                        .saturating_add(i64::from(needle.is_empty()))
                };
                if needle.is_empty() {
                    let index = if pos > 0 {
                        start.checked_add(nth - 1)
                    } else {
                        start.checked_sub(nth - 1)
                    };
                    index.filter(|j| *j >= 0 && *j <= len).map_or(0, |j| j + 1)
                } else {
                    if start < 0 || start > len {
                        0
                    } else if pos > 0 {
                        text.char_indices()
                            .enumerate()
                            .filter(|(index, (offset, _))| {
                                *index as i64 >= start && text[*offset..].starts_with(needle)
                            })
                            .map(|(index, _)| index as i64 + 1)
                            .nth((nth - 1) as usize)
                            .unwrap_or(0)
                    } else {
                        text.char_indices()
                            .rev()
                            .enumerate()
                            .map(|(index, (offset, _))| (len - 1 - index as i64, offset))
                            .filter(|(index, offset)| {
                                *index <= start && text[*offset..].starts_with(needle)
                            })
                            .map(|(index, _)| index + 1)
                            .nth((nth - 1) as usize)
                            .unwrap_or(0)
                    }
                }
            } else {
                crate::collation::instr(text, needle, spec, pos, nth)?
            };
            output.push(Some(result));
        }
        Ok(Arc::new(Int64Array::from(output)))
    }
}
struct CollatedSplit;
impl VArrowScalar for CollatedSplit {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Utf8],
            DataType::List(Arc::new(Field::new("item", DataType::Utf8, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let patterns = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let specs = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = ListBuilder::new(StringBuilder::new());
        for i in 0..input.num_rows() {
            if values.is_null(i) || patterns.is_null(i) || specs.is_null(i) {
                output.append(false);
                continue;
            }
            let (value, pattern, spec) = (values.value(i), patterns.value(i), specs.value(i));
            if value.len() > 10 * 1024 * 1024 {
                return Err("SPLIT input too large".into());
            }
            let parts = if spec.is_empty() || spec == "binary" {
                if pattern.is_empty() {
                    if value.is_empty() {
                        vec![String::new()]
                    } else {
                        value
                            .chars()
                            .take(1_000_001)
                            .map(|c| c.to_string())
                            .collect()
                    }
                } else {
                    value
                        .split(pattern)
                        .take(1_000_001)
                        .map(str::to_owned)
                        .collect()
                }
            } else {
                crate::collation::split(value, pattern, spec)?
            };
            if parts.len() > 1_000_000 {
                return Err("SPLIT result too large".into());
            }
            for part in parts {
                output.values().append_value(part);
            }
            output.append(true);
        }
        Ok(Arc::new(output.finish()))
    }
}
struct CollatedStartsWith;
struct CollatedEndsWith;
struct CollatedLike;
impl VArrowScalar for CollatedLike {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Utf8],
            DataType::Boolean,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let patterns = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let specs = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut result = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || patterns.is_null(i) || specs.is_null(i) {
                result.push(None);
            } else {
                result.push(Some(crate::collation::like(
                    values.value(i),
                    patterns.value(i),
                    specs.value(i),
                )?));
            }
        }
        Ok(Arc::new(BooleanArray::from(result)))
    }
}
struct CollationKey;
impl VArrowScalar for CollationKey {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Binary,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let specs = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || specs.is_null(i) {
                output.push(None);
                continue;
            }
            let spec = specs.value(i);
            output.push(Some(if spec.is_empty() || spec == "binary" {
                values.value(i).as_bytes().to_vec()
            } else {
                crate::collation::sort_key(values.value(i), spec)?
            }));
        }
        Ok(Arc::new(BinaryArray::from_iter(
            output.iter().map(|v| v.as_deref()),
        )))
    }
}
fn collated_affix(input: RecordBatch, prefix: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let values = input
        .column(0)
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let patterns = input
        .column(1)
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let specs = input
        .column(2)
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    let mut output = Vec::with_capacity(input.num_rows());
    for i in 0..input.num_rows() {
        if values.is_null(i) || patterns.is_null(i) || specs.is_null(i) {
            output.push(None);
            continue;
        }
        let (value, pattern, spec) = (values.value(i), patterns.value(i), specs.value(i));
        let result = if spec.is_empty() || spec == "binary" {
            if prefix {
                value.starts_with(pattern)
            } else {
                value.ends_with(pattern)
            }
        } else {
            let direction = if prefix {
                crate::collation::Direction::First
            } else {
                crate::collation::Direction::Last
            };
            let matched = crate::collation::find(value, pattern, spec, direction)?;
            if prefix {
                matched.is_some_and(|(start, _)| start == 0)
            } else {
                matched.is_some_and(|(_, end)| end == value.encode_utf16().count())
            }
        };
        output.push(Some(result));
    }
    Ok(Arc::new(BooleanArray::from(output)))
}
macro_rules! collated_affix_impl {
    ($name:ident, $prefix:expr) => {
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Utf8, DataType::Utf8, DataType::Utf8],
                    DataType::Boolean,
                )]
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                collated_affix(input, $prefix)
            }
        }
    };
}
collated_affix_impl!(CollatedStartsWith, true);
collated_affix_impl!(CollatedEndsWith, false);

struct CollatedStrpos;
impl VArrowScalar for CollatedStrpos {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8; 3],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let columns: Vec<_> = input
            .columns()
            .iter()
            .map(|column| column.as_any().downcast_ref::<StringArray>().unwrap())
            .collect();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if columns.iter().any(|column| column.is_null(i)) {
                output.push(None);
                continue;
            }
            let (value, pattern, spec) = (
                columns[0].value(i),
                columns[1].value(i),
                columns[2].value(i),
            );
            let position = if spec.is_empty() || spec == "binary" {
                value
                    .find(pattern)
                    .map_or(0, |index| value[..index].chars().count() as i64 + 1)
            } else {
                let found = crate::collation::find(
                    value,
                    pattern,
                    spec,
                    crate::collation::Direction::First,
                )?;
                if pattern.is_empty() {
                    1
                } else {
                    found.map_or(0, |(index, _)| {
                        value
                            .chars()
                            .scan(0, |n, c| {
                                let previous = *n;
                                *n += c.len_utf16();
                                Some(previous)
                            })
                            .take_while(|n| *n < index)
                            .count() as i64
                            + 1
                    })
                }
            };
            output.push(Some(position));
        }
        Ok(Arc::new(Int64Array::from(output)))
    }
}

struct CollatedReplace;
impl VArrowScalar for CollatedReplace {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8; 4],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let columns: Vec<_> = input
            .columns()
            .iter()
            .map(|column| column.as_any().downcast_ref::<StringArray>().unwrap())
            .collect();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if columns.iter().any(|column| column.is_null(i)) {
                output.push(None);
                continue;
            }
            let (value, pattern, replacement, spec) = (
                columns[0].value(i),
                columns[1].value(i),
                columns[2].value(i),
                columns[3].value(i),
            );
            let result = if spec.is_empty() || spec == "binary" {
                if pattern.is_empty() {
                    value.to_owned()
                } else {
                    let count = value.matches(pattern).count();
                    let length = value
                        .len()
                        .saturating_sub(count.saturating_mul(pattern.len()))
                        .saturating_add(count.saturating_mul(replacement.len()));
                    if length > 10 * 1024 * 1024 {
                        return Err("REPLACE result too large".into());
                    }
                    value.replace(pattern, replacement)
                }
            } else {
                crate::collation::replace(value, pattern, replacement, spec)?
            };
            if result.len() > 10 * 1024 * 1024 {
                return Err("REPLACE result too large".into());
            }
            output.push(Some(result));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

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
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .flat_map(|t| {
                [
                    ArrowFunctionSignature::exact(vec![t.clone(), t.clone()], DataType::Int64),
                    ArrowFunctionSignature::exact(
                        vec![t.clone(), t, DataType::Int64],
                        DataType::Int64,
                    ),
                ]
            })
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input.column(0);
        let b = input.column(1);
        let limit = input
            .columns()
            .get(2)
            .map(|column| column.as_any().downcast_ref::<Int64Array>().unwrap());
        let mut out = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if a.is_null(i) || b.is_null(i) || limit.is_some_and(|limit| limit.is_null(i)) {
                out.push(None);
                continue;
            }
            let bound = match limit {
                Some(limit) if limit.value(i) < 0 => {
                    return Err("Invalid EDIT_DISTANCE maximum".into());
                }
                Some(limit) => usize::try_from(limit.value(i)).unwrap_or(usize::MAX),
                None => usize::MAX,
            };
            let values = |column: &Arc<dyn Array>| -> Vec<u32> {
                if let Some(text) = column.as_any().downcast_ref::<StringArray>() {
                    text.value(i).chars().map(u32::from).collect()
                } else {
                    column
                        .as_any()
                        .downcast_ref::<BinaryArray>()
                        .unwrap()
                        .value(i)
                        .iter()
                        .copied()
                        .map(u32::from)
                        .collect()
                }
            };
            let left = values(a);
            let right = values(b);
            out.push(Some(edit_distance(&left, &right, bound) as i64));
        }
        Ok(Arc::new(Int64Array::from(out)))
    }
}
fn edit_distance(a: &[u32], b: &[u32], limit: usize) -> usize {
    let (a, b) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if b.len() - a.len() >= limit {
        return limit;
    }
    let cap = limit.min(b.len());
    let infinity = cap.saturating_add(1);
    let mut previous: Vec<usize> = (0..=a.len()).map(|i| i.min(infinity)).collect();
    let mut current = vec![infinity; a.len() + 1];
    for (j, c) in b.iter().enumerate() {
        let j = j + 1;
        current[0] = j.min(infinity);
        let from = j.saturating_sub(cap).max(1);
        let to = j.saturating_add(cap).min(a.len());
        if from <= to {
            if from > 1 {
                current[from - 1] = infinity;
            }
            for i in from..=to {
                current[i] = previous[i]
                    .saturating_add(1)
                    .min(current[i - 1].saturating_add(1))
                    .min(previous[i - 1].saturating_add(usize::from(*c != a[i - 1])))
                    .min(infinity);
            }
            if to < a.len() {
                current[to + 1] = infinity;
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[a.len()].min(cap)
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
struct RegexpMatch;
impl VArrowScalar for RegexpContains {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        prefix_signatures()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        regexp_test(input, false)
    }
}
impl VArrowScalar for RegexpMatch {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        prefix_signatures()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        regexp_test(input, true)
    }
}
fn regexp_test(input: RecordBatch, full: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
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
                let expression = if full {
                    format!(r"\A(?:{pat})\z")
                } else {
                    pat.to_owned()
                };
                cache = Some((
                    pat.to_owned(),
                    regex::Regex::new(&expression).map_err(|_| "Invalid regular expression")?,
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
            let raw = patterns.value(i);
            let escaped;
            let pat = if full && !raw.is_ascii() {
                use std::fmt::Write;
                let mut text = String::new();
                for byte in raw {
                    if byte.is_ascii() {
                        text.push(*byte as char);
                    } else {
                        write!(text, "\\x{byte:02x}")?;
                    }
                }
                escaped = text;
                escaped.as_str()
            } else {
                std::str::from_utf8(raw).map_err(|_| "Invalid regular expression")?
            };
            if cache.as_ref().is_none_or(|(previous, _)| previous != pat) {
                let expression = if full {
                    format!(r"\A(?:{pat})\z")
                } else {
                    pat.to_owned()
                };
                cache = Some((
                    pat.to_owned(),
                    regex::bytes::RegexBuilder::new(&expression)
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

fn captures_from<'a>(
    regex: &regex::Regex,
    text: &'a str,
    mut offset: usize,
    occurrence: usize,
) -> Option<regex::Captures<'a>> {
    let mut found = 0;
    let mut previous_end = None;
    loop {
        let captures = regex.captures_at(text, offset)?;
        let whole = captures.get(0)?;
        let empty = whole.start() == whole.end();
        if !(empty && previous_end == Some(whole.end())) {
            if found == occurrence {
                return Some(captures);
            }
            found += 1;
        }
        previous_end = Some(whole.end());
        offset = if empty {
            whole.end() + text[whole.end()..].chars().next()?.len_utf8()
        } else {
            whole.end()
        };
    }
}
fn byte_captures_from<'a>(
    regex: &regex::bytes::Regex,
    text: &'a [u8],
    mut offset: usize,
    occurrence: usize,
) -> Option<regex::bytes::Captures<'a>> {
    let mut found = 0;
    let mut previous_end = None;
    loop {
        let captures = regex.captures_at(text, offset)?;
        let whole = captures.get(0)?;
        let empty = whole.start() == whole.end();
        if !(empty && previous_end == Some(whole.end())) {
            if found == occurrence {
                return Some(captures);
            }
            found += 1;
        }
        previous_end = Some(whole.end());
        offset = if empty {
            whole.end().checked_add(1)?
        } else {
            whole.end()
        };
        if offset > text.len() {
            return None;
        }
    }
}

struct RegexpReplace;
impl VArrowScalar for RegexpReplace {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|t| ArrowFunctionSignature::exact(vec![t.clone(), t.clone(), t.clone()], t))
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let (source, pattern, replacement) = (input.column(0), input.column(1), input.column(2));
        let strings = source.as_any().downcast_ref::<StringArray>();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if input.columns().iter().any(|column| column.is_null(i)) {
                output.push(None);
                continue;
            }
            let (text, pat, replace, unicode) = if let Some(values) = strings {
                (
                    values.value(i).as_bytes(),
                    pattern
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .unwrap()
                        .value(i)
                        .as_bytes(),
                    replacement
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .unwrap()
                        .value(i)
                        .as_bytes(),
                    true,
                )
            } else {
                (
                    source
                        .as_any()
                        .downcast_ref::<BinaryArray>()
                        .unwrap()
                        .value(i),
                    pattern
                        .as_any()
                        .downcast_ref::<BinaryArray>()
                        .unwrap()
                        .value(i),
                    replacement
                        .as_any()
                        .downcast_ref::<BinaryArray>()
                        .unwrap()
                        .value(i),
                    false,
                )
            };
            let pat = std::str::from_utf8(pat).map_err(|_| "Invalid regular expression")?;
            let regex = regex::bytes::RegexBuilder::new(pat)
                .unicode(unicode)
                .build()
                .map_err(|_| "Invalid regular expression")?;
            let mut j = 0;
            while j < replace.len() {
                if replace[j] == b'\\' {
                    j += 1;
                    let c = *replace.get(j).ok_or("Invalid regexp replacement")?;
                    if c != b'\\'
                        && (!c.is_ascii_digit() || usize::from(c - b'0') >= regex.captures_len())
                    {
                        return Err("Invalid regexp replacement".into());
                    }
                }
                j += 1;
            }
            let mut out = Vec::new();
            let mut previous = 0;
            let append = |out: &mut Vec<u8>, bytes: &[u8]| -> Result<(), Box<dyn Error>> {
                if out.len().saturating_add(bytes.len()) > 10 * 1024 * 1024 {
                    return Err("Regexp replacement result too large".into());
                }
                out.extend_from_slice(bytes);
                Ok(())
            };
            for captures in regex.captures_iter(text) {
                let whole = captures.get(0).unwrap();
                if unicode {
                    let text = std::str::from_utf8(text)?;
                    if !text.is_char_boundary(whole.start()) || !text.is_char_boundary(whole.end())
                    {
                        continue;
                    }
                }
                append(&mut out, &text[previous..whole.start()])?;
                let mut j = 0;
                while j < replace.len() {
                    if replace[j] == b'\\' {
                        j += 1;
                        let c = replace[j];
                        if c == b'\\' {
                            append(&mut out, b"\\")?;
                        } else if let Some(group) = captures.get(usize::from(c - b'0')) {
                            append(&mut out, group.as_bytes())?;
                        }
                    } else {
                        append(&mut out, &replace[j..j + 1])?;
                    }
                    j += 1;
                }
                previous = whole.end();
            }
            append(&mut out, &text[previous..])?;
            output.push(Some(out));
        }
        if strings.is_some() {
            let result = output
                .into_iter()
                .map(|value| value.map(String::from_utf8).transpose())
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Arc::new(StringArray::from(result)))
        } else {
            Ok(Arc::new(BinaryArray::from_iter(
                output.iter().map(|v| v.as_deref()),
            )))
        }
    }
}

struct RegexpExtractAllStrings;
impl VArrowScalar for RegexpExtractAllStrings {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::List(Arc::new(Field::new("item", DataType::Utf8, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let patterns = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = duckdb::arrow::array::builder::ListBuilder::new(StringBuilder::new());
        let mut cache: Option<(String, regex::Regex)> = None;
        for row in 0..input.num_rows() {
            if values.is_null(row) || patterns.is_null(row) {
                output.append(false);
                continue;
            }
            let pattern = patterns.value(row);
            if pattern.len() > 1024 * 1024 {
                return Err("Invalid regular expression".into());
            }
            if cache
                .as_ref()
                .is_none_or(|(previous, _)| previous != pattern)
            {
                let compiled =
                    regex::Regex::new(pattern).map_err(|_| "Invalid regular expression")?;
                if compiled.captures_len() > 2 {
                    return Err("Regular expression has more than one capturing group".into());
                }
                cache = Some((pattern.to_owned(), compiled));
            }
            let regex = &cache.as_ref().unwrap().1;
            let value = values.value(row);
            let mut offset = 0usize;
            let mut work = 0usize;
            while let Some(captures) = regex.captures_at(value, offset) {
                let whole = captures.get(0).unwrap();
                let empty = whole.start() == whole.end();
                if empty && whole.end() == value.len() && !value.is_empty() {
                    break;
                }
                let matched = captures
                    .get(if regex.captures_len() == 1 { 0 } else { 1 })
                    .map_or("", |m| m.as_str());
                work = work.saturating_add(matched.len() + 1);
                if work > 10 * 1024 * 1024 {
                    return Err("Regexp result too large".into());
                }
                output.values().append_value(matched);
                offset = if empty {
                    match value[whole.end()..].chars().next() {
                        Some(c) => whole.end() + c.len_utf8(),
                        None => break,
                    }
                } else {
                    whole.end()
                };
                if offset > value.len() {
                    break;
                }
            }
            output.append(true);
        }
        Ok(Arc::new(output.finish()))
    }
}

struct RegexpExtractAllBytes;
impl VArrowScalar for RegexpExtractAllBytes {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary, DataType::Binary],
            DataType::List(Arc::new(Field::new("item", DataType::Binary, true))),
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let patterns = input
            .column(1)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let mut output = duckdb::arrow::array::builder::ListBuilder::new(BinaryBuilder::new());
        let mut cache: Option<(String, regex::bytes::Regex)> = None;
        for row in 0..input.num_rows() {
            if values.is_null(row) || patterns.is_null(row) {
                output.append(false);
                continue;
            }
            let raw_pattern = patterns.value(row);
            if raw_pattern.len() > 1024 * 1024 {
                return Err("Invalid regular expression".into());
            }
            let pattern = if raw_pattern.is_ascii() {
                std::borrow::Cow::Borrowed(std::str::from_utf8(raw_pattern).unwrap())
            } else {
                let mut pattern = String::with_capacity(raw_pattern.len());
                let mut backslashes = 0usize;
                for byte in raw_pattern {
                    if !byte.is_ascii() && backslashes % 2 == 1 {
                        return Err("Invalid regular expression".into());
                    }
                    backslashes = if *byte == b'\\' { backslashes + 1 } else { 0 };
                    if byte.is_ascii() {
                        pattern.push(char::from(*byte));
                    } else {
                        pattern.push_str(&format!("\\x{byte:02X}"));
                    }
                }
                std::borrow::Cow::Owned(pattern)
            };
            if cache
                .as_ref()
                .is_none_or(|(previous, _)| previous != pattern.as_ref())
            {
                let compiled = regex::bytes::RegexBuilder::new(&pattern)
                    .unicode(false)
                    .build()
                    .map_err(|_| "Invalid regular expression")?;
                if compiled.captures_len() > 2 {
                    return Err("Regular expression has more than one capturing group".into());
                }
                cache = Some((pattern.into_owned(), compiled));
            }
            let regex = &cache.as_ref().unwrap().1;
            let value = values.value(row);
            let mut offset = 0usize;
            let mut work = 0usize;
            while let Some(captures) = regex.captures_at(value, offset) {
                let whole = captures.get(0).unwrap();
                let empty = whole.start() == whole.end();
                if empty && whole.end() == value.len() && !value.is_empty() {
                    break;
                }
                let matched = captures
                    .get(if regex.captures_len() == 1 { 0 } else { 1 })
                    .map_or(&[][..], |m| m.as_bytes());
                work = work.saturating_add(matched.len() + 1);
                if work > 10 * 1024 * 1024 {
                    return Err("Regexp result too large".into());
                }
                output.values().append_value(matched);
                offset = if empty { whole.end() + 1 } else { whole.end() };
                if offset > value.len() {
                    break;
                }
            }
            output.append(true);
        }
        Ok(Arc::new(output.finish()))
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
                    .and_then(|offset| captures_from(re, text, offset, (occurrence - 1) as usize))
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
                let result = (pos <= text.len())
                    .then(|| byte_captures_from(re, text, pos, (occurrence - 1) as usize))
                    .flatten()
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
                    captures_from(regex, text, offset, nth)
                        .and_then(|c| c.get(if regex.captures_len() == 1 { 0 } else { 1 }))
                        .map(|m| {
                            1 + text[..if end == 0 { m.start() } else { m.end() }]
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
                    byte_captures_from(regex, text, index, nth)
                        .and_then(|c| c.get(if regex.captures_len() == 1 { 0 } else { 1 }))
                        .map(|m| 1 + if end == 0 { m.start() } else { m.end() })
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
struct StringToBytes;
impl VArrowScalar for StringToBytes {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Binary,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        use base64::Engine;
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
        let mut output = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || formats.is_null(i) {
                output.push(None);
                continue;
            }
            let value = values.value(i);
            if value.len() > 16 * 1024 * 1024 {
                return Err("Encoded input too large".into());
            }
            let format = formats.value(i).to_ascii_lowercase();
            let decoded = match format.as_str() {
                "utf8" | "utf-8" => value.as_bytes().to_vec(),
                "ascii" if value.is_ascii() => value.as_bytes().to_vec(),
                "ascii" => return Err("Invalid ASCII input".into()),
                "base32" => {
                    let text = value.trim_end_matches('=');
                    if value.len() % 8 != 0 || value.len() - text.len() != (8 - text.len() % 8) % 8
                    {
                        return Err("Invalid base32 input".into());
                    }
                    let mut decoded = Vec::with_capacity(text.len() * 5 / 8);
                    let mut accumulator = 0u32;
                    let mut bits = 0;
                    for c in text.bytes() {
                        let digit = match c {
                            b'A'..=b'Z' => c - b'A',
                            b'2'..=b'7' => c - b'2' + 26,
                            _ => return Err("Invalid base32 input".into()),
                        };
                        accumulator = (accumulator << 5) | u32::from(digit);
                        bits += 5;
                        if bits >= 8 {
                            bits -= 8;
                            decoded.push((accumulator >> bits) as u8);
                            accumulator &= (1 << bits) - 1;
                        }
                    }
                    if bits >= 5 || accumulator != 0 {
                        return Err("Invalid base32 input".into());
                    }
                    decoded
                }
                "base64" | "base64m" => {
                    let text = if format == "base64m" {
                        value
                            .chars()
                            .filter(|c| !c.is_ascii_whitespace())
                            .collect::<String>()
                    } else {
                        value.to_owned()
                    };
                    base64::engine::general_purpose::STANDARD
                        .decode(text)
                        .map_err(|_| "Invalid base64 input")?
                }
                "base2" | "base8" | "base16" | "hex" => {
                    let (radix, bits) = match format.as_str() {
                        "base2" => (2, 1),
                        "base8" => (8, 3),
                        _ => (16, 4),
                    };
                    let total = value
                        .len()
                        .checked_mul(bits)
                        .ok_or("Encoded input too large")?;
                    if total.div_ceil(8) > 10 * 1024 * 1024 {
                        return Err("Decoded result too large".into());
                    }
                    let mut bytes = Vec::with_capacity(total.div_ceil(8));
                    let mut remaining = if total % 8 == 0 { 8 } else { total % 8 };
                    let mut current = 0u8;
                    for digit in value.bytes() {
                        let n = char::from(digit)
                            .to_digit(radix)
                            .ok_or("Invalid encoded input")?;
                        for shift in (0..bits).rev() {
                            current = (current << 1) | ((n >> shift) & 1) as u8;
                            remaining -= 1;
                            if remaining == 0 {
                                bytes.push(current);
                                current = 0;
                                remaining = 8;
                            }
                        }
                    }
                    bytes
                }
                _ => return Err("Unsupported byte format".into()),
            };
            if decoded.len() > 10 * 1024 * 1024 {
                return Err("Decoded result too large".into());
            }
            output.push(Some(decoded));
        }
        Ok(Arc::new(BinaryArray::from_iter(
            output.iter().map(|v| v.as_deref()),
        )))
    }
}

struct BytesToString;
impl VArrowScalar for BytesToString {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Binary, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        use base64::Engine;
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap();
        let formats = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || formats.is_null(i) {
                output.push(None);
                continue;
            }
            let value = values.value(i);
            let format = formats.value(i).to_ascii_lowercase();
            let length = match format.as_str() {
                "base2" => value.len().saturating_mul(8),
                "base8" => value.len().saturating_mul(8).div_ceil(3),
                "base16" | "hex" => value.len().saturating_mul(2),
                "base32" => value.len().div_ceil(5).saturating_mul(8),
                "base64" | "base64m" => {
                    let n = value.len().div_ceil(3).saturating_mul(4);
                    n.saturating_add(if format == "base64m" {
                        n.saturating_sub(1) / 76
                    } else {
                        0
                    })
                }
                _ => value.len(),
            };
            if length > 10 * 1024 * 1024 {
                return Err("Encoded result too large".into());
            }
            let result = match format.as_str() {
                "utf8" | "utf-8" => std::str::from_utf8(value)
                    .map_err(|_| "Invalid UTF-8 bytes")?
                    .to_owned(),
                "ascii" if value.is_ascii() => std::str::from_utf8(value)?.to_owned(),
                "ascii" => return Err("Invalid ASCII input".into()),
                "base32" => {
                    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
                    let mut result = String::with_capacity(length);
                    let mut accumulator = 0u32;
                    let mut bits = 0;
                    for byte in value {
                        accumulator = (accumulator << 8) | u32::from(*byte);
                        bits += 8;
                        while bits >= 5 {
                            bits -= 5;
                            result.push(alphabet[((accumulator >> bits) & 31) as usize] as char);
                        }
                        accumulator &= (1 << bits) - 1;
                    }
                    if bits != 0 {
                        result.push(alphabet[(accumulator << (5 - bits)) as usize] as char);
                    }
                    while !result.len().is_multiple_of(8) {
                        result.push('=');
                    }
                    result
                }
                format @ ("base64" | "base64m") => {
                    let encoded = base64::engine::general_purpose::STANDARD.encode(value);
                    if format == "base64m" {
                        encoded
                            .as_bytes()
                            .chunks(76)
                            .map(std::str::from_utf8)
                            .collect::<Result<Vec<_>, _>>()?
                            .join("\n")
                    } else {
                        encoded
                    }
                }
                format @ ("base2" | "base8" | "base16" | "hex") => {
                    let bits = match format {
                        "base2" => 1,
                        "base8" => 3,
                        _ => 4,
                    };
                    let n = value.len() * 8;
                    let padding = (bits - n % bits) % bits;
                    let alphabet = b"0123456789abcdef";
                    let mut result = String::with_capacity((n + padding) / bits);
                    for pos in (0..n + padding).step_by(bits) {
                        let mut digit = 0;
                        for offset in 0..bits {
                            let bit = pos + offset;
                            digit <<= 1;
                            if bit >= padding {
                                let index = bit - padding;
                                digit |= (value[index / 8] >> (7 - index % 8)) & 1;
                            }
                        }
                        result.push(alphabet[digit as usize] as char);
                    }
                    result
                }
                _ => return Err("Unsupported byte format".into()),
            };
            output.push(Some(result));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

struct SplitSubstr;
impl VArrowScalar for SplitSubstr {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Int64,
                DataType::Int64,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let text = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let delimiters = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let starts = input
            .column(2)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let counts = input
            .column(3)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if text.is_null(i) || delimiters.is_null(i) || starts.is_null(i) || counts.is_null(i) {
                output.push(None);
                continue;
            }
            let (value, delimiter, start, count) = (
                text.value(i),
                delimiters.value(i),
                starts.value(i),
                counts.value(i),
            );
            if delimiter.is_empty() || count < 0 {
                return Err("Invalid SPLIT_SUBSTR delimiter or count".into());
            }
            if value.is_empty() || count == 0 {
                output.push(Some(""));
                continue;
            }
            let index = if start < 0 {
                let total = value.match_indices(delimiter).count() + 1;
                total.saturating_sub(usize::try_from(start.unsigned_abs()).unwrap_or(usize::MAX))
            } else {
                usize::try_from(start)
                    .unwrap_or(usize::MAX)
                    .saturating_sub(1)
            };
            let begin = if index == 0 {
                0
            } else {
                let Some((position, _)) = value.match_indices(delimiter).nth(index - 1) else {
                    output.push(Some(""));
                    continue;
                };
                position + delimiter.len()
            };
            let end = value[begin..]
                .match_indices(delimiter)
                .nth(
                    usize::try_from(count)
                        .unwrap_or(usize::MAX)
                        .saturating_sub(1),
                )
                .map_or(value.len(), |(index, _)| begin + index);
            output.push(Some(&value[begin..end]));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

struct JsonPretty;
impl VArrowScalar for JsonPretty {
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
        for i in 0..values.len() {
            if values.is_null(i) {
                output.push(None);
                continue;
            }
            let bytes = values.value(i).as_bytes();
            let mut result = Vec::with_capacity(bytes.len().min(10 * 1024 * 1024));
            let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
            for (index, &byte) in bytes.iter().enumerate() {
                if quoted {
                    result.push(byte);
                    if escaped {
                        escaped = false;
                    } else if byte == b'\\' {
                        escaped = true;
                    } else if byte == b'"' {
                        quoted = false;
                    }
                } else {
                    match byte {
                        b'"' => {
                            quoted = true;
                            result.push(byte);
                        }
                        b'{' | b'[' => {
                            result.push(byte);
                            depth += 1;
                            if !matches!(bytes.get(index + 1), Some(b'}' | b']')) {
                                result.push(b'\n');
                                result.extend(std::iter::repeat_n(b' ', depth * 2));
                            }
                        }
                        b'}' | b']' => {
                            depth = depth.saturating_sub(1);
                            if index > 0 && !matches!(bytes[index - 1], b'{' | b'[') {
                                result.push(b'\n');
                                result.extend(std::iter::repeat_n(b' ', depth * 2));
                            }
                            result.push(byte);
                        }
                        b',' => {
                            result.push(byte);
                            result.push(b'\n');
                            result.extend(std::iter::repeat_n(b' ', depth * 2));
                        }
                        b':' => result.extend_from_slice(b": "),
                        _ => result.push(byte),
                    }
                }
                if result.len() > 10 * 1024 * 1024 {
                    return Err("JSON result too large".into());
                }
            }
            output.push(Some(String::from_utf8(result)?));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

struct FromProtoPrimitive;
impl VArrowScalar for FromProtoPrimitive {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [
            DataType::Boolean,
            DataType::Binary,
            DataType::Utf8,
            DataType::Int64,
            DataType::Float64,
        ]
        .into_iter()
        .map(|t| ArrowFunctionSignature::exact(vec![t.clone()], t))
        .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        Ok(input.column(0).clone())
    }
}
struct ScalarLpad;
struct ScalarRpad;
fn pad_signatures() -> Vec<ArrowFunctionSignature> {
    let mut result = Vec::new();
    for t in [DataType::Binary, DataType::Utf8] {
        result.push(ArrowFunctionSignature::exact(
            vec![t.clone(), DataType::Int64],
            t.clone(),
        ));
        result.push(ArrowFunctionSignature::exact(
            vec![t.clone(), DataType::Int64, t.clone()],
            t,
        ));
    }
    result
}
fn pad(input: RecordBatch, left: bool) -> Result<Arc<dyn Array>, Box<dyn Error>> {
    let values = input.column(0);
    let lengths = input
        .column(1)
        .as_any()
        .downcast_ref::<Int64Array>()
        .unwrap();
    let pattern = (input.num_columns() == 3).then(|| input.column(2));
    if let Some(values) = values.as_any().downcast_ref::<StringArray>() {
        let patterns = pattern.map(|p| p.as_any().downcast_ref::<StringArray>().unwrap());
        let mut out = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || lengths.is_null(i) || patterns.is_some_and(|p| p.is_null(i)) {
                out.push(None);
                continue;
            }
            let length =
                usize::try_from(lengths.value(i)).map_err(|_| "Negative padding length")?;
            if length > 10 * 1024 * 1024 {
                return Err("Padding result too large".into());
            }
            let chars: Vec<char> = values.value(i).chars().take(length).collect();
            let fill: Vec<char> = patterns.map_or(" ", |p| p.value(i)).chars().collect();
            if fill.is_empty() {
                return Err("Empty padding pattern".into());
            }
            let count = length.saturating_sub(chars.len());
            let padding = (0..count).map(|j| fill[j % fill.len()]);
            let value: String = if left {
                padding.chain(chars).collect()
            } else {
                chars.into_iter().chain(padding).collect()
            };
            if value.len() > 10 * 1024 * 1024 {
                return Err("Padding result too large".into());
            }
            out.push(Some(value));
        }
        Ok(Arc::new(StringArray::from(out)))
    } else {
        let values = values.as_any().downcast_ref::<BinaryArray>().unwrap();
        let patterns = pattern.map(|p| p.as_any().downcast_ref::<BinaryArray>().unwrap());
        let mut out = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || lengths.is_null(i) || patterns.is_some_and(|p| p.is_null(i)) {
                out.push(None);
                continue;
            }
            let length =
                usize::try_from(lengths.value(i)).map_err(|_| "Negative padding length")?;
            if length > 10 * 1024 * 1024 {
                return Err("Padding result too large".into());
            }
            let value = values.value(i);
            let value = &value[..value.len().min(length)];
            let fill = patterns.map_or(b" ".as_slice(), |p| p.value(i));
            if fill.is_empty() {
                return Err("Empty padding pattern".into());
            }
            let count = length.saturating_sub(value.len());
            let padding = (0..count).map(|j| fill[j % fill.len()]);
            out.push(Some(if left {
                padding.chain(value.iter().copied()).collect::<Vec<_>>()
            } else {
                value.iter().copied().chain(padding).collect::<Vec<_>>()
            }));
        }
        Ok(Arc::new(BinaryArray::from_iter(
            out.iter().map(|v| v.as_deref()),
        )))
    }
}
macro_rules! pad_impl {
    ($name:ident, $left:expr) => {
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                pad_signatures()
            }
            fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                pad(input, $left)
            }
        }
    };
}
pad_impl!(ScalarLpad, true);
pad_impl!(ScalarRpad, false);

struct ScalarUnicode;
impl VArrowScalar for ScalarUnicode {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Int64,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        Ok(Arc::new(Int64Array::from(
            (0..a.len())
                .map(|i| (!a.is_null(i)).then(|| a.value(i).chars().next().map_or(0, |c| c as i64)))
                .collect::<Vec<_>>(),
        )))
    }
}
struct ScalarLength;
struct ScalarAscii;
struct ScalarReverse;
struct ScalarTranslate;

fn scalar_signatures(output: bool) -> Vec<ArrowFunctionSignature> {
    [DataType::Utf8, DataType::Binary]
        .into_iter()
        .map(|data_type| {
            ArrowFunctionSignature::exact(
                vec![data_type.clone()],
                if output { data_type } else { DataType::Int64 },
            )
        })
        .collect()
}
impl VArrowScalar for ScalarLength {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        scalar_signatures(false)
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let value = input.column(0);
        let output: Vec<Option<i64>> = if let Some(a) = value.as_any().downcast_ref::<StringArray>()
        {
            (0..a.len())
                .map(|i| (!a.is_null(i)).then(|| a.value(i).chars().count() as i64))
                .collect()
        } else {
            let a = value.as_any().downcast_ref::<BinaryArray>().unwrap();
            (0..a.len())
                .map(|i| (!a.is_null(i)).then(|| a.value(i).len() as i64))
                .collect()
        };
        Ok(Arc::new(Int64Array::from(output)))
    }
}
impl VArrowScalar for ScalarAscii {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        scalar_signatures(false)
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let value = input.column(0);
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if value.is_null(i) {
                output.push(None);
                continue;
            }
            let bytes = if let Some(a) = value.as_any().downcast_ref::<StringArray>() {
                a.value(i).as_bytes()
            } else {
                value
                    .as_any()
                    .downcast_ref::<BinaryArray>()
                    .unwrap()
                    .value(i)
            };
            let first = bytes.first().copied().unwrap_or(0);
            if value.data_type() == &DataType::Utf8 && first >= 128 {
                return Err("ASCII requires an ASCII character".into());
            }
            output.push(Some(i64::from(first)));
        }
        Ok(Arc::new(Int64Array::from(output)))
    }
}
impl VArrowScalar for ScalarReverse {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        scalar_signatures(true)
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let value = input.column(0);
        if let Some(a) = value.as_any().downcast_ref::<StringArray>() {
            let out: Vec<Option<String>> = (0..a.len())
                .map(|i| (!a.is_null(i)).then(|| a.value(i).chars().rev().collect()))
                .collect();
            Ok(Arc::new(StringArray::from(out)))
        } else {
            let a = value.as_any().downcast_ref::<BinaryArray>().unwrap();
            let out: Vec<Option<Vec<u8>>> = (0..a.len())
                .map(|i| (!a.is_null(i)).then(|| a.value(i).iter().rev().copied().collect()))
                .collect();
            Ok(Arc::new(BinaryArray::from_iter(
                out.iter().map(|v| v.as_deref()),
            )))
        }
    }
}
impl VArrowScalar for ScalarTranslate {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Utf8, DataType::Binary]
            .into_iter()
            .map(|t| ArrowFunctionSignature::exact(vec![t.clone(), t.clone(), t.clone()], t))
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let (a, b, c) = (input.column(0), input.column(1), input.column(2));
        if let (Some(a), Some(b), Some(c)) = (
            a.as_any().downcast_ref::<StringArray>(),
            b.as_any().downcast_ref::<StringArray>(),
            c.as_any().downcast_ref::<StringArray>(),
        ) {
            let mut out = Vec::with_capacity(a.len());
            for i in 0..a.len() {
                if a.is_null(i) || b.is_null(i) || c.is_null(i) {
                    out.push(None);
                    continue;
                }
                let mut map = std::collections::HashMap::new();
                let mut targets = c.value(i).chars();
                for ch in b.value(i).chars() {
                    if map.insert(ch, targets.next()).is_some() {
                        return Err("Duplicate character in TRANSLATE source".into());
                    }
                }
                out.push(Some(
                    a.value(i)
                        .chars()
                        .filter_map(|ch| map.get(&ch).copied().unwrap_or(Some(ch)))
                        .collect::<String>(),
                ));
            }
            Ok(Arc::new(StringArray::from(out)))
        } else {
            let (a, b, c) = (
                a.as_any().downcast_ref::<BinaryArray>().unwrap(),
                b.as_any().downcast_ref::<BinaryArray>().unwrap(),
                c.as_any().downcast_ref::<BinaryArray>().unwrap(),
            );
            let mut out = Vec::with_capacity(a.len());
            for i in 0..a.len() {
                if a.is_null(i) || b.is_null(i) || c.is_null(i) {
                    out.push(None);
                    continue;
                }
                let mut map = [None; 256];
                let mut seen = [false; 256];
                for (j, ch) in b.value(i).iter().copied().enumerate() {
                    if seen[ch as usize] {
                        return Err("Duplicate byte in TRANSLATE source".into());
                    }
                    seen[ch as usize] = true;
                    map[ch as usize] = c.value(i).get(j).copied();
                }
                out.push(Some(
                    a.value(i)
                        .iter()
                        .copied()
                        .filter_map(|ch| {
                            if seen[ch as usize] {
                                map[ch as usize]
                            } else {
                                Some(ch)
                            }
                        })
                        .collect::<Vec<_>>(),
                ));
            }
            Ok(Arc::new(BinaryArray::from_iter(
                out.iter().map(|v| v.as_deref()),
            )))
        }
    }
}

pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<StringToBytes>("bq_string_to_bytes")?;
    db.register_scalar_function::<BytesToString>("bq_bytes_to_string")?;
    db.register_scalar_function::<BytesAsciiCase>("bq_bytes_ascii_case")?;
    db.register_scalar_function::<SplitSubstr>("bq_split_substr")?;
    db.register_scalar_function::<JsonPretty>("bq_json_pretty")?;
    db.register_scalar_function::<FromProtoPrimitive>("bq_from_proto_primitive")?;
    db.register_scalar_function::<ScalarLpad>("bq_scalar_lpad")?;
    db.register_scalar_function::<ScalarRpad>("bq_scalar_rpad")?;
    db.register_scalar_function::<ScalarUnicode>("bq_scalar_unicode")?;
    db.register_scalar_function::<ScalarLength>("bq_scalar_length")?;
    db.register_scalar_function::<ScalarAscii>("bq_scalar_ascii")?;
    db.register_scalar_function::<ScalarReverse>("bq_scalar_reverse")?;
    db.register_scalar_function::<ScalarTranslate>("bq_scalar_translate")?;
    db.register_scalar_function::<Normalize>("bq_normalize")?;
    db.register_scalar_function::<ToCodePoints>("bq_to_code_points")?;
    db.register_scalar_function::<CodePointsToString>("bq_code_points_to_string")?;
    db.register_scalar_function::<CodePointsToBytes>("bq_code_points_to_bytes")?;
    db.register_scalar_function::<AggregateStrings>("bq_aggregate_strings")?;
    db.execute_batch("CREATE OR REPLACE MACRO bq_internal.string_agg_native (v BLOB) AS unhex(string_agg(hex(v), '2C')), (v) AS string_agg(v)")?;
    db.execute_batch("CREATE OR REPLACE MACRO bq_internal.string_agg_window (v BLOB) AS bq_string_agg_bytes(v), (v) AS string_agg(v), (v BLOB, d BLOB) AS bq_string_agg_bytes(v, d), (v, d) AS string_agg(v, d)")?;
    db.register_scalar_function::<NormalizeCasefold>("bq_normalize_casefold")?;
    db.register_scalar_function::<Like>("bq_like")?;
    db.register_scalar_function::<CollatedLike>("bq_collated_like")?;
    db.register_scalar_function::<SplitBytes>("bq_split_bytes")?;
    db.execute_batch("CREATE OR REPLACE MACRO bq_internal.split_values (v BLOB, d BLOB) AS bq_split_bytes(v,d), (v,d) AS string_split(v,d)")?;
    db.register_scalar_function::<SafeUtf8>("bq_safe_utf8")?;
    db.register_scalar_function::<FormatText>("bq_format_text")?;
    db.register_scalar_function::<FormatGrouped>("bq_format_grouped")?;
    db.register_scalar_function::<Replace>("bq_replace")?;
    db.register_scalar_function::<Trim>("bq_trim")?;
    db.register_scalar_function::<Ltrim>("bq_ltrim")?;
    db.register_scalar_function::<Rtrim>("bq_rtrim")?;
    db.register_scalar_function::<CollatedInstr>("bq_collated_instr")?;
    db.register_scalar_function::<CollatedSplit>("bq_collated_split")?;
    db.register_scalar_function::<CollatedStartsWith>("bq_collated_starts_with")?;
    db.register_scalar_function::<CollationKey>("bq_collation_key")?;
    db.register_scalar_function::<CollatedEndsWith>("bq_collated_ends_with")?;
    db.register_scalar_function::<CollatedStrpos>("bq_collated_strpos")?;
    db.register_scalar_function::<CollatedReplace>("bq_collated_replace")?;
    db.register_scalar_function::<StartsWith>("bq_starts_with")?;
    db.register_scalar_function::<EndsWith>("bq_ends_with")?;
    db.register_scalar_function::<EditDistance>("bq_edit_distance")?;
    db.register_scalar_function::<Soundex>("bq_soundex")?;
    db.register_scalar_function::<Initcap>("bq_initcap")?;
    db.register_scalar_function::<Instr>("bq_instr")?;
    db.register_scalar_function::<RegexpContains>("bq_regexp_contains")?;
    db.register_scalar_function::<RegexpMatch>("bq_regexp_match")?;
    db.register_scalar_function::<RegexpReplace>("bq_regexp_replace")?;
    db.register_scalar_function::<RegexpExtract>("bq_regexp_extract")?;
    db.register_scalar_function::<RegexpExtractAllBytes>("bq_regexp_extract_all_bytes")?;
    db.register_scalar_function::<RegexpExtractAllStrings>("bq_regexp_extract_all_strings")?;
    db.execute_batch("CREATE OR REPLACE MACRO bq_internal.regexp_extract_all (v VARCHAR, p VARCHAR) AS bq_regexp_extract_all_strings(v, p), (v BLOB, p BLOB) AS bq_regexp_extract_all_bytes(v, p)")?;
    db.register_scalar_function::<RegexpInstr>("bq_regexp_instr")?;
    db.register_scalar_function::<Substr>("bq_substr")
}
