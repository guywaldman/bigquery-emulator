use duckdb::{
    Connection,
    arrow::{
        array::{Array, BinaryArray, Int64Array, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{error::Error, sync::Arc};

pub(crate) fn name(value: &str) -> String {
    if let Some(inner) = value.strip_suffix("[]") {
        return format!("ARRAY<{}>", name(inner));
    }
    if value == "STRUCT(__bq_bignumeric VARCHAR)" {
        return "BIGNUMERIC".into();
    }
    if value == "STRUCT(__bq_timestamp_picos HUGEINT)" {
        return "TIMESTAMP".into();
    }
    if value == "STRUCT(__bq_vector FLOAT[])"
        || value
            .strip_prefix("STRUCT(__bq_vector FLOAT[")
            .and_then(|v| v.strip_suffix("])"))
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
    {
        return "VECTOR".into();
    }
    if let Some(fields) = value
        .strip_prefix("STRUCT(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let mut parts = Vec::new();
        let (mut start, mut depth, mut quoted) = (0, 0usize, false);
        let bytes = fields.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => {
                    if quoted && bytes.get(i + 1) == Some(&b'"') {
                        i += 1;
                    } else {
                        quoted = !quoted;
                    }
                }
                b'(' if !quoted => depth += 1,
                b')' if !quoted => depth = depth.saturating_sub(1),
                b',' if !quoted && depth == 0 => {
                    parts.push(fields[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        parts.push(fields[start..].trim());
        let parsed: Option<Vec<_>> = parts
            .iter()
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
                    (i + 1 < bytes.len()).then_some(i + 1)?
                } else {
                    part.find(char::is_whitespace)?
                };
                Some((part[..split].trim(), part[split..].trim()))
            })
            .collect();
        if let Some(parsed) = parsed {
            if parsed.len() == 2
                && parsed[0].0 == "__bq_range_start"
                && parsed[1].0 == "__bq_range_end"
            {
                return format!("RANGE<{}>", name(parsed[0].1));
            }
            let fields = parsed
                .into_iter()
                .map(|(field, typ)| {
                    let field = if field.starts_with('"') {
                        format!(
                            "`{}`",
                            field[1..field.len() - 1]
                                .replace("\"\"", "\"")
                                .replace('`', "\\`")
                        )
                    } else {
                        field.to_owned()
                    };
                    if field
                        .strip_prefix("__bq_anon_")
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                    {
                        name(typ)
                    } else {
                        format!("{field} {}", name(typ))
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            return format!("STRUCT<{fields}>");
        }
    }
    if value.starts_with("DECIMAL(") {
        return "NUMERIC".into();
    }
    match value {
        "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" | "HUGEINT" | "UTINYINT" | "USMALLINT"
        | "\"NULL\"" | "NULL" => "INT64",
        "UINTEGER" => "UINT32",
        "UBIGINT" => "UINT64",
        "DOUBLE" | "FLOAT" => "FLOAT64",
        "VARCHAR" => "STRING",
        "GEOMETRY" => "GEOGRAPHY",
        "BLOB" => "BYTES",
        "BOOLEAN" => "BOOL",
        "TIMESTAMP" => "DATETIME",
        "TIMESTAMP WITH TIME ZONE" => "TIMESTAMP",
        other => other,
    }
    .into()
}
struct TypeName;
impl VArrowScalar for TypeName {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        Ok(Arc::new(StringArray::from_iter(
            (0..a.len()).map(|i| (!a.is_null(i)).then(|| name(a.value(i)))),
        )))
    }
}
struct BitCount;
impl VArrowScalar for BitCount {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        [DataType::Int64, DataType::Binary]
            .into_iter()
            .map(|t| ArrowFunctionSignature::exact(vec![t], DataType::Int64))
            .collect()
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let a = input.column(0);
        let ints = a.as_any().downcast_ref::<Int64Array>();
        let bytes = a.as_any().downcast_ref::<BinaryArray>();
        Ok(Arc::new(Int64Array::from_iter((0..a.len()).map(|i| {
            if a.is_null(i) {
                None
            } else if let Some(a) = ints {
                Some(i64::from(a.value(i).count_ones()))
            } else {
                Some(
                    bytes
                        .unwrap()
                        .value(i)
                        .iter()
                        .map(|b| i64::from(b.count_ones()))
                        .sum(),
                )
            }
        }))))
    }
}
pub fn install(db: &Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<TypeName>("bq_type_name")?;
    db.register_scalar_function::<BitCount>("bq_bit_count")
}

#[cfg(test)]
mod tests {
    use super::name;
    #[test]
    fn quoted_struct_fields() {
        assert_eq!(
            name("STRUCT(\"foo bar\" BIGINT, nested STRUCT(x DECIMAL(38,9))[])"),
            "STRUCT<`foo bar` INT64, nested ARRAY<STRUCT<x NUMERIC>>>"
        );
    }
}
