use bigquerysql::Type;

pub(super) fn coerce(value: &str, from: &Type, to: &Type) -> Option<String> {
    fn inner(value: &str, from: &Type, to: &Type, depth: usize) -> Option<String> {
        if depth > 32 {
            return None;
        }
        if from == to {
            return Some(value.to_owned());
        }
        match (from, to) {
            (Type::Struct(from), Type::Struct(to)) if from.len() == to.len() => {
                let name = format!("__bq_cast_{depth}");
                let fields = from
                    .iter()
                    .zip(to.iter())
                    .enumerate()
                    .map(|(i, (from, to))| {
                        let field = format!("struct_extract_at({name}, {})", i + 1);
                        Some(format!(
                            "{} := {}",
                            googlesql::ident(to.name.as_deref().filter(|s| !s.is_empty())?),
                            inner(&field, &from.ty, &to.ty, depth + 1)?
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?;
                if fields.is_empty() {
                    return None;
                }
                Some(format!(
                    "list_extract(list_transform([{value}], lambda {name}: CASE WHEN {name} IS NULL THEN NULL ELSE struct_pack({}) END), 1)",
                    fields.join(", ")
                ))
            }
            (Type::Array(from), Type::Array(to)) => {
                let name = format!("__bq_cast_{depth}");
                Some(format!(
                    "list_transform({value}, lambda {name}: {})",
                    inner(&name, from, to, depth + 1)?
                ))
            }
            (Type::Int64, Type::Float64 | Type::Numeric)
            | (Type::Numeric, Type::Float64)
            | (Type::Int64 | Type::Float64 | Type::Numeric | Type::String, Type::Int64)
            | (Type::Bool | Type::Int64 | Type::String, Type::Bool)
            | (
                Type::Bool | Type::Int64 | Type::Float64 | Type::Numeric | Type::String,
                Type::String,
            )
            | (Type::Float64 | Type::String, Type::Float64) => {
                let function = match to {
                    Type::Int64 => format!("bq_internal.cast_int64({value})"),
                    Type::Bool => format!("bq_internal.cast_bool({value})"),
                    Type::String => format!("bq_internal.string_cast({value})"),
                    _ => format!("CAST({value} AS {})", super::expr::sql_type(to)?),
                };
                Some(function)
            }
            _ => None,
        }
    }
    inner(value, from, to, 0)
}

#[cfg(test)]
mod tests {
    use crate::{Engine, frontend};
    use serde_json::json;

    #[test]
    fn positional_struct_cast_uses_resolved_frontend() {
        let engine = Engine::open(None).unwrap();
        let config = json!({});
        for (sql, expected) in [
            (
                "SELECT CAST(STRUCT(42 AS a) AS STRUCT<b FLOAT64>) v",
                json!({"v":{"b":42.0}}),
            ),
            (
                "SELECT CAST(STRUCT(STRUCT(42 AS a) AS x) AS STRUCT<y STRUCT<b FLOAT64>>) v",
                json!({"v":{"y":{"b":42.0}}}),
            ),
            (
                "SELECT CAST(CAST(NULL AS STRUCT<a INT64>) AS STRUCT<b FLOAT64>) v",
                json!({"v":null}),
            ),
        ] {
            assert_eq!(
                frontend::resolved_query(&engine, None, sql, &config).rows,
                vec![expected],
                "{sql}"
            );
        }
    }
    #[test]
    fn implicit_struct_coercion_routes() {
        let engine = Engine::open(None).unwrap();
        for (sql, expected) in [
            (
                "SELECT IF(FALSE, STRUCT(11 AS a), STRUCT(22 AS b)) v",
                vec![json!({"v":{"a":22}})],
            ),
            (
                "SELECT STRUCT(11 AS a) v UNION ALL SELECT STRUCT(22 AS b)",
                vec![json!({"v":{"a":11}}), json!({"v":{"a":22}})],
            ),
        ] {
            assert_eq!(
                frontend::resolved_query(&engine, None, sql, &json!({})).rows,
                expected,
                "{sql}"
            );
        }
    }
}
