use super::*;
use bigquerysql::ast::{Type, TypeKind};

pub(super) fn data_type(typ: &Type) -> Result<Value> {
    if typ.parameters.is_some() || typ.collate.is_some() {
        return Err(Error::Invalid(
            "parameterized procedure types are unsupported".into(),
        ));
    }
    Ok(match &typ.kind {
        TypeKind::Simple(path) => json!({"typeKind":path.to_string().to_ascii_uppercase()}),
        TypeKind::Array(element) => {
            json!({"typeKind":"ARRAY", "arrayElementType":data_type(element)?})
        }
        TypeKind::Struct(fields) => {
            json!({"typeKind":"STRUCT", "structType":{"fields":fields.iter().map(|field| Ok(json!({"name":field.name.as_ref().map(|n| &n.name), "type":data_type(&field.ty)?}))).collect::<Result<Vec<_>>>()?}})
        }
        _ => {
            return Err(Error::Invalid(
                "unsupported procedure parameter type".into(),
            ));
        }
    })
}

pub(super) fn type_sql(value: &Value) -> Result<String> {
    let kind = value["typeKind"]
        .as_str()
        .unwrap_or("")
        .to_ascii_uppercase();
    match kind.as_str() {
        "INT64" | "FLOAT64" | "NUMERIC" | "BIGNUMERIC" | "BOOL" | "STRING" | "BYTES" | "DATE"
        | "DATETIME" | "TIME" | "TIMESTAMP" | "JSON" | "GEOGRAPHY" => Ok(kind),
        "ARRAY" => Ok(format!("ARRAY<{}>", type_sql(&value["arrayElementType"])?)),
        "STRUCT" => {
            let fields = value["structType"]["fields"]
                .as_array()
                .ok_or_else(|| Error::Invalid("missing struct fields".into()))?;
            let fields = fields
                .iter()
                .map(|field| {
                    let typ = type_sql(&field["type"])?;
                    Ok(match field["name"].as_str() {
                        Some("") => typ,
                        Some(name)
                            if name.bytes().enumerate().all(|(i, b)| {
                                b == b'_'
                                    || b.is_ascii_alphabetic()
                                    || (i > 0 && b.is_ascii_digit())
                            }) =>
                        {
                            format!("`{name}` {typ}")
                        }
                        Some(_) => {
                            return Err(Error::Invalid("unsupported struct field name".into()));
                        }
                        None => typ,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(format!("STRUCT<{}>", fields.join(", ")))
        }
        _ => Err(Error::Invalid(
            "unsupported procedure parameter type".into(),
        )),
    }
}

pub(super) fn validate(value: &Value) -> Result<()> {
    if value["language"].as_str().unwrap_or("SQL") != "SQL" {
        return Err(Error::Invalid("only SQL procedures are supported".into()));
    }
    let body = value["definitionBody"]
        .as_str()
        .ok_or_else(|| Error::Invalid("missing definitionBody".into()))?;
    let script = frontend::on_parser_stack(|| bigquerysql::parse_script(body))
        .map_err(|e| Error::Invalid(e.to_string()))?;
    super::script::validate_script(&script.statements, 0)?;
    if !value["arguments"].is_null() && !value["arguments"].is_array() {
        return Err(Error::Invalid("arguments must be an array".into()));
    }
    let mut names = std::collections::HashSet::new();
    for arg in value["arguments"].as_array().into_iter().flatten() {
        let name = arg["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing argument name".into()))?;
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(Error::Invalid("duplicate argument name".into()));
        }
        if !matches!(arg["mode"].as_str().unwrap_or("IN"), "IN" | "OUT" | "INOUT") {
            return Err(Error::Invalid("invalid argument mode".into()));
        }
        type_sql(&arg["dataType"])?;
    }
    Ok(())
}
