use duckdb::{
    Connection,
    arrow::{
        array::{Array, BooleanArray, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use serde_json::Value;
use std::{error::Error, sync::Arc};
use unicode_normalization::UnicodeNormalization;

struct JsonArrayMutation;
struct JsonSet;
struct JsonDmlSet;
struct JsonParse;
struct JsonStringify;
struct JsonQuoteNonfinite;
struct JsonValidateCast;
struct JsonLaxNumber;
struct JsonFloat64;
struct JsonGeography;
struct JsonKeys;
struct JsonLegacyPath;
impl VArrowScalar for JsonLegacyPath {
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
        let mut out = Vec::with_capacity(values.len());
        for row in 0..values.len() {
            if values.is_null(row) {
                out.push(None);
                continue;
            }
            let chars: Vec<char> = values.value(row).chars().collect();
            let mut path = String::new();
            let mut i = 0;
            while i < chars.len() {
                if chars[i] == '"' {
                    path.push(chars[i]);
                    i += 1;
                    while i < chars.len() {
                        let c = chars[i];
                        path.push(c);
                        i += 1;
                        if c == '\\' && i < chars.len() {
                            path.push(chars[i]);
                            i += 1;
                        } else if c == '"' {
                            break;
                        }
                    }
                } else if chars[i] == '['
                    && chars
                        .get(i + 1)
                        .is_some_and(|c| *c == '\'' || c.is_alphabetic() || *c == '_')
                {
                    i += 1;
                    let quoted = chars[i] == '\'';
                    if quoted {
                        i += 1;
                    }
                    let mut key = String::new();
                    while i < chars.len()
                        && if quoted {
                            chars[i] != '\''
                        } else {
                            chars[i] != ']'
                        }
                    {
                        if quoted && chars[i] == '\\' {
                            i += 1;
                            if i >= chars.len() {
                                return Err("Invalid JSONPath".into());
                            }
                            if !matches!(chars[i], '\\' | '\'') {
                                key.push('\\');
                            }
                        }
                        key.push(chars[i]);
                        i += 1;
                    }
                    if !quoted && !key.chars().all(|c| c.is_alphanumeric() || c == '_') {
                        return Err("Invalid JSONPath".into());
                    }
                    if quoted {
                        if chars.get(i) != Some(&'\'') {
                            return Err("Invalid JSONPath".into());
                        }
                        i += 1;
                    }
                    if chars.get(i) != Some(&']') {
                        return Err("Invalid JSONPath".into());
                    }
                    i += 1;
                    path.push('.');
                    path.push_str(&serde_json::to_string(&key)?);
                } else {
                    path.push(chars[i]);
                    i += 1;
                }
            }
            out.push(Some(path));
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}
struct ContainsSubstr;
impl VArrowScalar for ContainsSubstr {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Boolean,
            ],
            DataType::Boolean,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let column = |i| {
            input
                .column(i)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
        };
        let (values, types, needles, scopes) = (column(0), column(1), column(2), column(3));
        let nulls = input
            .column(4)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            let needle: Option<String> = serde_json::from_str(needles.value(i))?;
            let needle = needle.ok_or("Search value cannot be NULL")?;
            let scope: Option<String> = serde_json::from_str(scopes.value(i))?;
            let scope = scope.ok_or("Invalid JSON scope")?;
            if !["JSON_KEYS", "JSON_VALUES", "JSON_KEYS_AND_VALUES"].contains(&scope.as_str()) {
                return Err("Invalid JSON scope".into());
            }
            if nulls.value(i) {
                output.push(None);
                continue;
            }
            let value: Value = serde_json::from_str(values.value(i))?;
            let needle = fold_search(&needle);
            output.push(search_value(&value, types.value(i), &needle, &scope));
        }
        Ok(Arc::new(BooleanArray::from(output)))
    }
}
fn fold_search(value: &str) -> String {
    unicase::UniCase::new(value.nfkc().collect::<String>()).to_folded_case()
}
fn search_value(value: &Value, typ: &str, needle: &str, scope: &str) -> Option<bool> {
    if typ.eq_ignore_ascii_case("JSON") {
        fn walk(v: &Value, needle: &str, scope: &str) -> bool {
            match v {
                Value::Object(map) => map.iter().any(|(key, value)| {
                    (scope != "JSON_VALUES" && fold_search(key).contains(needle))
                        || walk(value, needle, scope)
                }),
                Value::Array(items) => items.iter().any(|item| walk(item, needle, scope)),
                _ if scope != "JSON_KEYS" => fold_search(
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                        .as_str(),
                )
                .contains(needle),
                _ => false,
            }
        }
        return Some(walk(value, needle, scope));
    }
    if value.is_null() {
        return None;
    }
    let mut unknown = false;
    let mut search = |item: &Value, kind: &str| match search_value(item, kind, needle, scope) {
        Some(true) => true,
        None => {
            unknown = true;
            false
        }
        Some(false) => false,
    };
    if let (Value::Array(items), Some(element)) = (value, typ.strip_suffix("[]")) {
        return if items.iter().any(|item| search(item, element)) {
            Some(true)
        } else if unknown {
            None
        } else {
            Some(false)
        };
    }
    if let (Value::Object(map), Some(fields)) = (value, struct_fields(typ)) {
        return if fields
            .iter()
            .any(|(name, kind)| map.get(name).is_some_and(|item| search(item, kind)))
        {
            Some(true)
        } else if unknown {
            None
        } else {
            Some(false)
        };
    }
    Some(
        fold_search(
            value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string())
                .as_str(),
        )
        .contains(needle),
    )
}
impl VArrowScalar for JsonKeys {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let column = |i| {
            input
                .column(i)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
        };
        let (roots, depths, modes) = (column(0), column(1), column(2));
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if roots.is_null(i) {
                output.push(None);
                continue;
            }
            let mode: Option<String> = serde_json::from_str(modes.value(i))?;
            let Some(mode) = mode else {
                output.push(None);
                continue;
            };
            let depth: Option<i64> = serde_json::from_str(depths.value(i))?;
            if depth.is_some_and(|n| n <= 0) {
                return Err("Invalid JSON_KEYS max_depth".into());
            }
            let mode = mode.to_ascii_lowercase();
            if !["strict", "lax", "lax recursive"].contains(&mode.as_str()) {
                return Err("Invalid JSON_KEYS mode".into());
            }
            let value: Value = serde_json::from_str(roots.value(i))?;
            let mut keys = std::collections::BTreeSet::new();
            let mut budget = 10 * 1024 * 1024usize;
            collect_keys(
                &value,
                "",
                depth.unwrap_or(i64::MAX),
                &mode,
                false,
                &mut keys,
                &mut budget,
            )?;
            output.push(Some(serde_json::to_string(&keys)?));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
fn collect_keys(
    value: &Value,
    prefix: &str,
    depth: i64,
    mode: &str,
    in_array: bool,
    keys: &mut std::collections::BTreeSet<String>,
    budget: &mut usize,
) -> Result<(), Box<dyn Error>> {
    match value {
        Value::Object(map) if depth > 0 => {
            for (key, value) in map {
                let segment =
                    if !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || c == '_') {
                        key.clone()
                    } else {
                        serde_json::to_string(key).unwrap()
                    };
                let path = if prefix.is_empty() {
                    segment
                } else {
                    format!("{prefix}.{segment}")
                };
                if !keys.contains(&path) {
                    *budget = budget
                        .checked_sub(path.len())
                        .ok_or("JSON_KEYS result is too large")?;
                    keys.insert(path.clone());
                }
                collect_keys(value, &path, depth - 1, mode, false, keys, budget)?;
            }
        }
        Value::Array(values) if mode == "lax recursive" || mode == "lax" && !in_array => {
            for value in values {
                collect_keys(value, prefix, depth, mode, true, keys, budget)?;
            }
        }
        _ => {}
    }
    Ok(())
}
impl VArrowScalar for JsonStringify {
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
        let types = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || types.is_null(i) {
                output.push(None);
                continue;
            }
            let normalized = quote_nonfinite(values.value(i));
            let value: Value = serde_json::from_str(&normalized)?;
            let mut text = String::new();
            write_json_string(&value, types.value(i), &mut text)?;
            output.push(Some(text));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

impl VArrowScalar for JsonFloat64 {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Boolean],
            DataType::Float64,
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
        let safe = input
            .column(2)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) || modes.is_null(i) || safe.is_null(i) {
                output.push(None);
                continue;
            }
            let mode = modes.value(i);
            if mode != "round" && mode != "exact" {
                return Err("invalid wide number mode".into());
            }
            let text = values.value(i).trim();
            if text.len() > 2 * 1024 * 1024 {
                return Err("JSON number exceeds size limit".into());
            }
            serde_json::from_str::<&serde_json::value::RawValue>(text)
                .map_err(|_| "invalid JSON value")?;
            let is_number = text
                .as_bytes()
                .first()
                .is_some_and(|b| *b == b'-' || b.is_ascii_digit());
            let parsed = is_number
                .then(|| text.parse::<f64>().ok().filter(|v| v.is_finite()))
                .flatten();
            let result = parsed.filter(|v| {
                if mode != "exact" || text.contains(['.', 'e', 'E']) {
                    return true;
                }
                text.parse::<i128>().ok().is_some_and(|n| n == *v as i128)
            });
            if result.is_none() && !safe.value(i) {
                return Err(if is_number {
                    "JSON number cannot be converted to FLOAT64"
                } else {
                    "JSON input is not a number"
                }
                .into());
            }
            output.push(result);
        }
        Ok(Arc::new(duckdb::arrow::array::Float64Array::from(output)))
    }
}

impl VArrowScalar for JsonLaxNumber {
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
            let number: f64 = values.value(i).trim().parse()?;
            if !number.is_finite() {
                return Err("invalid JSON number".into());
            }
            let mut text = serde_json::to_string(&number)?;
            if let Some(mantissa) = text.strip_suffix(".0") {
                text = mantissa.to_owned();
            }
            if text == "-0" {
                text = "0".into();
            }
            output.push(Some(text));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

impl VArrowScalar for JsonQuoteNonfinite {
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
        Ok(Arc::new(StringArray::from(
            (0..values.len())
                .map(|i| (!values.is_null(i)).then(|| quote_nonfinite(values.value(i))))
                .collect::<Vec<_>>(),
        )))
    }
}

impl VArrowScalar for JsonValidateCast {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Boolean],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        use duckdb::arrow::array::builder::StringBuilder;
        let values = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let types = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let safe = input
            .column(2)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = StringBuilder::new();
        for i in 0..values.len() {
            if values.is_null(i) || types.is_null(i) || safe.is_null(i) {
                output.append_null();
                continue;
            }
            let value = values.value(i);
            if let Some(kind) = nonfinite_number(value) {
                if safe.value(i) {
                    output.append_null();
                } else {
                    return Err(kind.into());
                }
            } else if types.value(i).contains("__bq_bignumeric")
                || types.value(i).contains("TIMESTAMP")
            {
                let raw: Box<serde_json::value::RawValue> = serde_json::from_str(value)?;
                let mut normalized = String::with_capacity(value.len());
                normalize_cast_json(&raw, types.value(i), &mut normalized)?;
                output.append_value(normalized);
            } else {
                output.append_value(value);
            }
        }
        Ok(Arc::new(output.finish()))
    }
}

fn normalize_cast_json(
    raw: &serde_json::value::RawValue,
    typ: &str,
    output: &mut String,
) -> Result<(), Box<dyn Error>> {
    if raw.get() == "null" {
        output.push_str("null");
    } else if typ == "STRUCT(__bq_bignumeric VARCHAR)" {
        let value: std::collections::BTreeMap<String, String> = serde_json::from_str(raw.get())?;
        let number = value
            .get("__bq_bignumeric")
            .ok_or("invalid BIGNUMERIC JSON")?;
        let parsed: Box<serde_json::value::RawValue> = serde_json::from_str(number)?;
        if !parsed
            .get()
            .bytes()
            .next()
            .is_some_and(|b| b == b'-' || b.is_ascii_digit())
        {
            return Err("invalid BIGNUMERIC JSON".into());
        }
        output.push_str(parsed.get());
    } else if typ == "TIMESTAMP" {
        let mut value: String = serde_json::from_str(raw.get())?;
        if value.as_bytes().get(10) == Some(&b' ') {
            value.replace_range(10..11, "T");
        }
        output.push_str(&serde_json::to_string(&value)?);
    } else if let Some(inner) = typ.strip_suffix("[]") {
        let items: Vec<Box<serde_json::value::RawValue>> = serde_json::from_str(raw.get())?;
        output.push('[');
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                output.push(',');
            }
            normalize_cast_json(item, inner, output)?;
        }
        output.push(']');
    } else if let Some(fields) = struct_fields(typ) {
        let values: std::collections::BTreeMap<String, Box<serde_json::value::RawValue>> =
            serde_json::from_str(raw.get())?;
        output.push('{');
        for (i, (name, value)) in values.iter().enumerate() {
            if i > 0 {
                output.push(',');
            }
            output.push_str(&serde_json::to_string(name)?);
            output.push(':');
            if let Some((_, ty)) = fields.iter().find(|(field, _)| field == name) {
                normalize_cast_json(value, ty, output)?;
            } else {
                output.push_str(value.get());
            }
        }
        output.push('}');
    } else {
        output.push_str(raw.get());
    }
    Ok(())
}

fn find_nonfinite(input: &str) -> Option<(usize, &'static str)> {
    let mut quoted = false;
    let mut escaped = false;
    for (i, byte) in input.bytes().enumerate() {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else if byte == b'"' {
            quoted = true;
        } else if input.as_bytes()[i..].starts_with(b"NaN") {
            return Some((i, "NaN"));
        } else if input.as_bytes()[i..].starts_with(b"-Infinity") {
            return Some((i, "-Infinity"));
        } else if input.as_bytes()[i..].starts_with(b"Infinity") {
            return Some((i, "Infinity"));
        }
    }
    None
}

fn nonfinite_number(input: &str) -> Option<&'static str> {
    match find_nonfinite(input)?.1 {
        "NaN" => Some("NaN is not a valid JSON number"),
        "-Infinity" => Some("-Infinity is not a valid JSON number"),
        _ => Some("Infinity is not a valid JSON number"),
    }
}

fn quote_nonfinite(mut input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    while let Some((position, number)) = find_nonfinite(input) {
        output.push_str(&input[..position]);
        output.push('"');
        output.push_str(number);
        output.push('"');
        input = &input[position + number.len()..];
    }
    output.push_str(input);
    output
}

fn struct_fields(typ: &str) -> Option<Vec<(String, &str)>> {
    let fields = typ.strip_prefix("STRUCT(")?.strip_suffix(')')?;
    let mut parts = Vec::new();
    let (mut start, mut depth, mut quoted) = (0, 0usize, false);
    let bytes = fields.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' if quoted && bytes.get(i + 1) == Some(&b'"') => i += 1,
            b'"' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => depth = depth.checked_sub(1)?,
            b',' if !quoted && depth == 0 => {
                parts.push(fields[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(fields[start..].trim());
    parts
        .into_iter()
        .map(|part| {
            let split = if part.starts_with('"') {
                let bytes = part.as_bytes();
                let mut i = 1;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        if bytes.get(i + 1) == Some(&b'"') {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                (i < bytes.len()).then_some(i + 1)?
            } else {
                part.find(char::is_whitespace)?
            };
            let raw = &part[..split];
            let name = if raw.starts_with('"') {
                raw[1..raw.len() - 1].replace("\"\"", "\"")
            } else {
                raw.to_owned()
            };
            Some((name, part[split..].trim()))
        })
        .collect()
}

fn write_json_string(value: &Value, typ: &str, output: &mut String) -> Result<(), Box<dyn Error>> {
    if value.is_null() {
        output.push_str("null");
        return Ok(());
    }
    #[cfg(feature = "geo")]
    if typ == "GEOMETRY" {
        let text = value.as_str().ok_or("invalid geography JSON")?;
        output.push_str(&serde_json::to_string(&geography_json_text(text))?);
        return Ok(());
    }
    if let Some(inner) = typ.strip_suffix("[]")
        && let Some(items) = value.as_array()
    {
        output.push('[');
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            write_json_string(item, inner, output)?;
        }
        output.push(']');
    } else if let Some(fields) = struct_fields(typ)
        && let Some(object) = value.as_object()
    {
        output.push('{');
        for (index, (name, field_type)) in fields.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            output.push_str(&serde_json::to_string(name)?);
            output.push(':');
            write_json_string(object.get(name).unwrap_or(&Value::Null), field_type, output)?;
        }
        output.push('}');
    } else if typ == "BLOB" {
        let text = value.as_str().ok_or("invalid bytes JSON")?;
        output.push_str(&serde_json::to_string(&encode_blob_json(text)?)?);
    } else if matches!(
        typ,
        "BIGINT"
            | "INTEGER"
            | "SMALLINT"
            | "TINYINT"
            | "UBIGINT"
            | "UINTEGER"
            | "USMALLINT"
            | "UTINYINT"
    ) && (value
        .as_i64()
        .is_some_and(|number| !(-9_007_199_254_740_992..=9_007_199_254_740_992).contains(&number))
        || value
            .as_u64()
            .is_some_and(|number| number > 9_007_199_254_740_992))
    {
        output.push_str(&serde_json::to_string(&value.to_string())?);
    } else {
        output.push_str(&serde_json::to_string(value)?);
    }
    Ok(())
}
fn encode_blob_json(text: &str) -> Result<String, Box<dyn Error>> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'x') && i + 3 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 2..i + 4])?;
            decoded.push(u8::from_str_radix(hex, 16)?);
            i += 4;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    Ok(STANDARD.encode(decoded))
}

#[cfg(feature = "geo")]
fn geography_json_text(text: &str) -> String {
    text.replace(" (", "(")
}
fn normalize_geography_json(
    raw: &serde_json::value::RawValue,
    typ: &str,
    output: &mut String,
) -> Result<(), Box<dyn Error>> {
    if raw.get() == "null" {
        output.push_str("null");
        return Ok(());
    }
    #[cfg(feature = "geo")]
    if typ == "GEOMETRY" {
        let value: String = serde_json::from_str(raw.get())?;
        output.push_str(&serde_json::to_string(&geography_json_text(&value))?);
        return Ok(());
    }
    if typ == "BLOB" {
        let value: String = serde_json::from_str(raw.get())?;
        output.push_str(&serde_json::to_string(&encode_blob_json(&value)?)?);
    } else if let Some(inner) = typ.strip_suffix("[]") {
        let items: Vec<Box<serde_json::value::RawValue>> = serde_json::from_str(raw.get())?;
        output.push('[');
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                output.push(',');
            }
            normalize_geography_json(item, inner, output)?;
        }
        output.push(']');
    } else if let Some(fields) = struct_fields(typ) {
        let values: std::collections::BTreeMap<String, Box<serde_json::value::RawValue>> =
            serde_json::from_str(raw.get())?;
        output.push('{');
        for (i, (name, value)) in values.iter().enumerate() {
            if i > 0 {
                output.push(',');
            }
            output.push_str(&serde_json::to_string(name)?);
            output.push(':');
            if let Some((_, field_type)) = fields.iter().find(|(field, _)| field == name) {
                normalize_geography_json(value, field_type, output)?;
            } else {
                output.push_str(value.get());
            }
        }
        output.push('}');
    } else {
        output.push_str(raw.get());
    }
    Ok(())
}
impl VArrowScalar for JsonGeography {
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
            .ok_or("invalid JSON")?;
        let types = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("invalid type")?;
        let mut out = Vec::with_capacity(values.len());
        for i in 0..values.len() {
            if values.is_null(i) || types.is_null(i) {
                out.push(None);
                continue;
            }
            let value: Box<serde_json::value::RawValue> = serde_json::from_str(values.value(i))?;
            let mut result = String::with_capacity(values.value(i).len());
            normalize_geography_json(&value, types.value(i), &mut result)?;
            out.push(Some(result));
        }
        Ok(Arc::new(StringArray::from(out)))
    }
}

impl VArrowScalar for JsonParse {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Boolean],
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
        let safe = input
            .column(2)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if values.is_null(i) {
                output.push(None);
                continue;
            }
            let result = parse_json(values.value(i), modes.value(i));
            match result {
                Ok(value) => output.push(Some(value)),
                Err(_) if safe.value(i) => output.push(None),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

fn decimal_parts(value: &str) -> Option<(String, i64)> {
    let (mantissa, exponent) = value.split_once(['e', 'E']).unwrap_or((value, "0"));
    let exponent: i64 = exponent.parse().ok()?;
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let negative = whole.starts_with('-');
    let digits = format!("{}{fraction}", whole.trim_start_matches('-'));
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(("0".into(), 0));
    }
    let trimmed = digits.trim_end_matches('0');
    let trailing = i64::try_from(digits.len() - trimmed.len()).ok()?;
    let scale = exponent
        .checked_sub(i64::try_from(fraction.len()).ok()?)?
        .checked_add(trailing)?;
    Some((
        if negative {
            format!("-{trimmed}")
        } else {
            trimmed.to_owned()
        },
        scale,
    ))
}

fn exact_float_integer(value: &str, number: f64) -> bool {
    if value.len() > 400 {
        return false;
    }
    let Ok(integer) = value.parse::<num_bigint::BigInt>() else {
        return false;
    };
    let bits = number.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32 - 1023 - 52;
    let mut mantissa = num_bigint::BigInt::from((bits & ((1u64 << 52) - 1)) | (1u64 << 52));
    if bits >> 63 != 0 {
        mantissa = -mantissa;
    }
    if exponent >= 0 {
        mantissa << exponent as usize == integer
    } else {
        let shift = (-exponent) as usize;
        (&mantissa >> shift) << shift == mantissa && (mantissa >> shift) == integer
    }
}

fn parse_json(input: &str, mode: &str) -> Result<String, &'static str> {
    if !matches!(mode, "exact" | "round") {
        return Err("invalid wide_number_mode");
    }
    let _: Value = serde_json::from_str(input).map_err(|_| "invalid JSON")?;
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
        } else if bytes[i] == b'-' || bytes[i].is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len()
                && matches!(bytes[i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
            {
                i += 1;
            }
            let text = &input[start..i];
            if text.parse::<i64>().is_ok() || text.parse::<u64>().is_ok() {
                continue;
            }
            let number: f64 = text.parse().map_err(|_| "invalid JSON number")?;
            if !number.is_finite() {
                return Err("JSON number out of range");
            }
            if mode == "exact"
                && !(decimal_parts(text) == decimal_parts(&number.to_string())
                    || exact_float_integer(text, number))
            {
                return Err("JSON number cannot be represented exactly");
            }
            if mode == "round" {
                output.push_str(&input[copied..start]);
                output.push_str(&number.to_string());
                copied = i;
            }
        } else {
            i += 1;
        }
    }
    output.push_str(&input[copied..]);
    Ok(output)
}

struct JsonRemove;
impl VArrowScalar for JsonRemove {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let root = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let path = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if root.is_null(i) {
                output.push(None);
                continue;
            }
            let mut value: Value = serde_json::from_str(root.value(i))?;
            let path: Option<String> = serde_json::from_str(path.value(i))?;
            if let Some(path) = path {
                let parts = parse_path(&path).ok_or("Invalid JSONPath")?;
                let (last, parents) = parts.split_last().ok_or("Cannot remove JSON root")?;
                let mut target = Some(&mut value);
                for part in parents {
                    target = target.and_then(|v| match part {
                        Path::Key(key) => v.get_mut(key),
                        Path::Index(index) => v.get_mut(*index),
                    });
                }
                match (target, last) {
                    (Some(Value::Object(object)), Path::Key(key)) => {
                        object.remove(key);
                    }
                    (Some(Value::Array(array)), Path::Index(index)) if *index < array.len() => {
                        array.remove(*index);
                    }
                    _ => {}
                }
            }
            output.push(Some(value.to_string()));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
struct JsonStrip;
impl VArrowScalar for JsonStrip {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Boolean,
                DataType::Boolean,
                DataType::Boolean,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let root = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let path = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let arrays = input
            .column(2)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let empty = input
            .column(3)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let skip = input
            .column(4)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if root.is_null(i) {
                output.push(None);
                continue;
            }
            let mut value: Value = serde_json::from_str(root.value(i))?;
            if !skip.value(i) {
                let path: Option<String> = serde_json::from_str(path.value(i))?;
                if let Some(path) = path {
                    let parts = parse_path(&path).ok_or("Invalid JSONPath")?;
                    let mut target = Some(&mut value);
                    for part in parts {
                        target = target.and_then(|v| match part {
                            Path::Key(key) => v.get_mut(&key),
                            Path::Index(index) => v.get_mut(index),
                        });
                    }
                    if let Some(target) = target
                        && strip_nulls(target, arrays.value(i), empty.value(i))
                    {
                        *target = Value::Null;
                    }
                }
            }
            output.push(Some(value.to_string()));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
fn strip_nulls(value: &mut Value, arrays: bool, empty: bool) -> bool {
    match value {
        Value::Null => true,
        Value::Object(object) => {
            object.retain(|_, value| !strip_nulls(value, arrays, empty));
            empty && object.is_empty()
        }
        Value::Array(items) => {
            if arrays {
                items.retain_mut(|value| !strip_nulls(value, arrays, empty));
            } else {
                for value in items.iter_mut().filter(|value| !value.is_null()) {
                    if strip_nulls(value, arrays, empty) {
                        *value = Value::Null;
                    }
                }
            }
            arrays && empty && items.is_empty()
        }
        _ => false,
    }
}
impl VArrowScalar for JsonDmlSet {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let column = |i| {
            input
                .column(i)
                .as_any()
                .downcast_ref::<StringArray>()
                .unwrap()
        };
        let (roots, paths, values) = (column(0), column(1), column(2));
        let mut output = Vec::with_capacity(input.num_rows());
        let mut input_bytes = 0usize;
        for i in 0..input.num_rows() {
            let root = if roots.is_null(i) {
                "__bq_sql_null__"
            } else {
                roots.value(i)
            };
            let value_size = if values.is_null(i) {
                0
            } else {
                values.value(i).len()
            };
            input_bytes = input_bytes
                .checked_add(root.len())
                .and_then(|n| n.checked_add(paths.value(i).len()))
                .and_then(|n| n.checked_add(value_size))
                .ok_or("JSON update exceeds work limit")?;
            if input_bytes > 256 * 1024 * 1024 {
                return Err("JSON update exceeds work limit".into());
            }
            let path: Vec<Value> = serde_json::from_str(paths.value(i))?;
            if path.len() > 50 {
                return Err("JSON update path too deep".into());
            }
            let value = if values.is_null(i) || values.value(i) == "__bq_sql_null__" {
                None
            } else {
                Some(values.value(i))
            };
            if root == "__bq_sql_null__" && value.is_none() {
                output.push(Some(root.to_owned()));
            } else {
                let root = if root == "__bq_sql_null__" {
                    "null"
                } else {
                    root
                };
                output.push(Some(update_json_object(root, &path, value, &mut 0)?));
            }
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

fn update_json_object(
    root: &str,
    path: &[Value],
    value: Option<&str>,
    padding: &mut usize,
) -> Result<String, Box<dyn Error>> {
    use serde_json::value::RawValue;
    let Some((part, tail)) = path.split_first() else {
        return Ok(value.unwrap_or("null").to_owned());
    };
    if part.is_null() {
        return Err("Cannot SET a NULL offset of JSON".into());
    }
    if let Some(index) = part.as_i64().filter(|index| *index < 0) {
        return Err(format!("Cannot SET negative offset of JSON array: {index}").into());
    }
    if let Some(key) = part.as_str() {
        let mut object: std::collections::BTreeMap<String, Box<RawValue>> = if root.trim() == "null"
        {
            if value.is_none() {
                return Ok(root.to_owned());
            }
            Default::default()
        } else {
            serde_json::from_str(root).map_err(|_| "Cannot SET field of non-object JSON value")?
        };
        if tail.is_empty() && value.is_none() {
            object.remove(key);
        } else if let Some(existing) = object.get(key) {
            let updated = update_json_object(existing.get(), tail, value, padding)?;
            object.insert(key.to_owned(), RawValue::from_string(updated)?);
        } else if value.is_some() {
            let updated = update_json_object("null", tail, value, padding)?;
            object.insert(key.to_owned(), RawValue::from_string(updated)?);
        }
        Ok(serde_json::to_string(&object)?)
    } else if let Some(index) = part.as_u64() {
        let index = usize::try_from(index).map_err(|_| "JSON index out of range")?;
        if index > 1_000_000 {
            return Err("JSON index out of range".into());
        }
        let mut array: Vec<Box<RawValue>> = if root.trim() == "null" {
            if value.is_none() {
                return Ok(root.to_owned());
            }
            Vec::new()
        } else {
            serde_json::from_str(root)
                .map_err(|_| "Cannot SET array offset of non-array JSON value")?
        };
        if index >= array.len() {
            if value.is_none() {
                return Ok(root.to_owned());
            }
            let extra = index + 1 - array.len();
            *padding = padding
                .checked_add(extra)
                .ok_or("JSON update exceeds work limit")?;
            if *padding > 1_000_001 {
                return Err("JSON update exceeds work limit".into());
            }
            while array.len() <= index {
                array.push(RawValue::from_string("null".into())?);
            }
        }
        if tail.is_empty() && value.is_none() {
            array.remove(index);
        } else {
            let updated = update_json_object(array[index].get(), tail, value, padding)?;
            array[index] = RawValue::from_string(updated)?;
        }
        Ok(serde_json::to_string(&array)?)
    } else {
        Err("Invalid JSON update path".into())
    }
}

impl VArrowScalar for JsonSet {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Boolean,
                DataType::Boolean,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let root = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let paths = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let values = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let create = input
            .column(3)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let skip = input
            .column(4)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if root.is_null(i) {
                output.push(None);
                continue;
            }
            let mut root: Value = serde_json::from_str(root.value(i))?;
            if skip.value(i) {
                output.push(Some(root.to_string()));
                continue;
            }
            if !paths.is_null(i) {
                let path: Option<String> = serde_json::from_str(paths.value(i))?;
                if let Some(path) = path {
                    let parts = parse_path(&path).ok_or("Invalid JSONPath")?;
                    if parts.len() > 128
                        || parts
                            .iter()
                            .try_fold(0usize, |total, part| match part {
                                Path::Index(index) => total.checked_add(*index),
                                _ => Some(total),
                            })
                            .is_none_or(|total| total > 1_000_000)
                    {
                        return Err("JSON path exceeds limit".into());
                    }
                    let value = if values.is_null(i) {
                        Value::Null
                    } else {
                        serde_json::from_str(values.value(i))?
                    };
                    set_path(&mut root, &parts, value, create.value(i));
                }
            }
            output.push(Some(root.to_string()));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}

fn set_path(target: &mut Value, path: &[Path], value: Value, create: bool) {
    let Some((head, tail)) = path.split_first() else {
        *target = value;
        return;
    };
    if target.is_null() && create {
        *target = match head {
            Path::Key(_) => Value::Object(Default::default()),
            Path::Index(_) => Value::Array(Vec::new()),
        };
    }
    match (head, target) {
        (Path::Key(key), Value::Object(object)) => {
            if create || object.contains_key(key) {
                set_path(
                    object.entry(key.clone()).or_insert(Value::Null),
                    tail,
                    value,
                    create,
                );
            }
        }
        (Path::Index(index), Value::Array(array)) => {
            if *index >= array.len() && create {
                array.resize(index + 1, Value::Null);
            }
            if let Some(child) = array.get_mut(*index) {
                set_path(child, tail, value, create);
            }
        }
        _ => {}
    }
}
impl VArrowScalar for JsonArrayMutation {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Boolean,
                DataType::Boolean,
            ],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let strings: Vec<_> = (0..3)
            .map(|i| {
                input
                    .column(i)
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .unwrap()
            })
            .collect();
        let each = input
            .column(3)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let insert = input
            .column(4)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        for i in 0..input.num_rows() {
            if strings[0].is_null(i) || strings[1].is_null(i) || each.is_null(i) {
                output.push(None);
                continue;
            }
            let mut root: Value = serde_json::from_str(strings[0].value(i))?;
            let value: Value = if strings[2].is_null(i) {
                Value::Null
            } else {
                serde_json::from_str(strings[2].value(i))?
            };
            let path: Option<String> = serde_json::from_str(strings[1].value(i))?;
            let Some(path) = path else {
                output.push(Some(root.to_string()));
                continue;
            };
            let mut path = parse_path(&path).ok_or("Invalid JSONPath")?;
            let index = if insert.value(i) {
                match path.pop() {
                    Some(Path::Index(n)) => Some(n),
                    _ => return Err("JSON_ARRAY_INSERT path must end in an array index".into()),
                }
            } else {
                None
            };
            let mut target = Some(&mut root);
            for part in path {
                target = target.and_then(|v| match part {
                    Path::Key(k) => v.get_mut(&k),
                    Path::Index(n) => v.get_mut(n),
                });
            }
            if let Some(target) = target {
                if target.is_null() {
                    *target = Value::Array(Vec::new());
                }
                if let Value::Array(array) = target {
                    let values = match value {
                        Value::Array(items) if each.value(i) => items,
                        other => vec![other],
                    };
                    if let Some(index) = index {
                        if index > 1_000_000 {
                            return Err("JSON array index is too large".into());
                        }
                        if index > array.len() {
                            array.resize(index, Value::Null);
                        }
                        array.splice(index..index, values);
                    } else {
                        array.extend(values);
                    }
                }
            }
            output.push(Some(root.to_string()));
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
pub(crate) enum Path {
    Key(String),
    Index(usize),
}
pub(crate) fn parse_path(path: &str) -> Option<Vec<Path>> {
    parse_path_impl(path, false)
}

pub(crate) fn parse_strict_path(path: &str) -> Option<Vec<Path>> {
    parse_path_impl(path, true)
}

fn parse_path_impl(path: &str, strict: bool) -> Option<Vec<Path>> {
    let chars: Vec<char> = path.chars().collect();
    if chars.first() != Some(&'$') {
        return None;
    }
    let mut i = 1;
    let mut parts = Vec::new();
    while i < chars.len() {
        match chars[i] {
            '.' => {
                i += 1;
                let start = i;
                if chars.get(i) == Some(&'"') {
                    let start = i;
                    i += 1;
                    while let Some(c) = chars.get(i) {
                        if *c == '\\' {
                            i += 2;
                            continue;
                        }
                        if *c == '"' {
                            break;
                        }
                        i += 1;
                    }
                    if chars.get(i) != Some(&'"') {
                        return None;
                    }
                    let quoted: String = chars[start..=i].iter().collect();
                    parts.push(Path::Key(serde_json::from_str(&quoted).ok()?));
                    i += 1;
                } else {
                    while chars.get(i).is_some_and(|c| {
                        if strict {
                            c.is_alphanumeric() || *c == '_'
                        } else {
                            *c != '.' && *c != '['
                        }
                    }) {
                        i += 1;
                    }
                    if i == start {
                        return None;
                    }
                    parts.push(Path::Key(chars[start..i].iter().collect()));
                }
            }
            '[' => {
                i += 1;
                while chars.get(i).is_some_and(|c| c.is_whitespace()) {
                    i += 1;
                }
                let start = i;
                while chars.get(i).is_some_and(|c| c.is_ascii_digit()) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let index = chars[start..i].iter().collect::<String>().parse().ok()?;
                while chars.get(i).is_some_and(|c| c.is_whitespace()) {
                    i += 1;
                }
                if chars.get(i) != Some(&']') {
                    return None;
                }
                parts.push(Path::Index(index));
                i += 1;
            }
            _ => return None,
        }
    }
    Some(parts)
}
pub(crate) fn install(db: &Connection) -> Result<(), duckdb::Error> {
    db.register_scalar_function::<JsonArrayMutation>("bq_json_array_mutation")?;
    db.register_scalar_function::<JsonSet>("bq_json_set")?;
    db.register_scalar_function::<JsonDmlSet>("bq_json_dml_set")?;
    db.register_scalar_function::<JsonRemove>("bq_json_remove")?;
    db.register_scalar_function::<JsonStrip>("bq_json_strip")?;
    db.register_scalar_function::<JsonParse>("bq_parse_json")?;
    db.register_scalar_function::<JsonKeys>("bq_json_keys")?;
    db.register_scalar_function::<JsonLegacyPath>("bq_json_legacy_path")?;
    db.register_scalar_function::<ContainsSubstr>("bq_contains_substr")?;
    db.register_scalar_function::<JsonGeography>("bq_json_special")?;
    #[cfg(feature = "geo")]
    db.register_scalar_function::<JsonGeography>("bq_json_geography")?;
    db.register_scalar_function::<JsonQuoteNonfinite>("bq_json_quote_nonfinite")?;
    db.register_scalar_function::<JsonValidateCast>("bq_json_validate_cast")?;
    db.register_scalar_function::<JsonLaxNumber>("bq_json_lax_number")?;
    db.register_scalar_function::<JsonFloat64>("bq_json_float64")?;
    db.register_scalar_function::<JsonStringify>("bq_json_stringify")
}

#[cfg(test)]
mod tests {
    use super::parse_json;

    #[test]
    fn wide_numbers_are_checked_with_bounded_work() {
        let long = format!("1.{}", "0".repeat(100_000));
        assert!(parse_json(&long, "exact").is_ok());
        let lossy = format!("0.{}1", "0".repeat(100_000));
        assert!(parse_json(&lossy, "exact").is_err());
        assert!(parse_json("1e99999999999999999999999", "exact").is_err());
    }
}
