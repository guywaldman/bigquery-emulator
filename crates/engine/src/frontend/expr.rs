use bigquerysql::Type;
use bigquerysql::resolved::Function;
use bigquerysql::resolved::{
    AnalyticCall, ErrorMode, Expr, NullHandlingModifier, ParameterBinding, SubqueryType, Value,
};

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub(super) fn sql_type(ty: &Type) -> Option<String> {
    Some(match ty {
        Type::Bool => "BOOLEAN".into(),
        Type::Int64 => "BIGINT".into(),
        Type::Float64 => "DOUBLE".into(),
        Type::String => "VARCHAR".into(),
        Type::Bytes => "BLOB".into(),
        Type::Numeric => "DECIMAL(38,9)".into(),
        Type::BigNumeric => "STRUCT(__bq_bignumeric VARCHAR)".into(),
        Type::Date => "DATE".into(),
        Type::Datetime => "TIMESTAMP".into(),
        Type::Timestamp => "TIMESTAMPTZ".into(),
        Type::Time => "TIME".into(),
        Type::Json => "JSON".into(),
        Type::Array(inner) => format!("{}[]", sql_type(inner)?),
        Type::Struct(fields) if !fields.is_empty() => {
            if fields.len() == 1
                && fields[0]
                    .name
                    .as_deref()
                    .is_some_and(|name| matches!(name, "__bq_bignumeric" | "__bq_timestamp_picos"))
            {
                return None;
            }
            let mut names = std::collections::HashSet::new();
            let fields = fields
                .iter()
                .map(|f| {
                    let name = f.name.clone().filter(|s| !s.is_empty())?;
                    if !names.insert(name.to_ascii_lowercase()) {
                        return None;
                    }
                    Some(format!("{} {}", googlesql::ident(&name), sql_type(&f.ty)?))
                })
                .collect::<Option<Vec<_>>>()?;
            format!("STRUCT({})", fields.join(", "))
        }
        _ => return None,
    })
}

pub(super) fn supported_type(ty: &Type) -> bool {
    sql_type(ty).is_some()
}

fn literal(value: &Value, ty: &Type) -> Option<String> {
    Some(match value {
        Value::Null => format!("CAST(NULL AS {})", sql_type(ty)?),
        Value::Int64(v) if *ty == Type::Int64 => format!("CAST({v} AS BIGINT)"),
        Value::Bool(v) => v.to_string(),
        Value::Float64(v) if *ty == Type::Float64 => {
            if v.is_nan() {
                "CAST('NaN' AS DOUBLE)".into()
            } else if *v == f64::INFINITY {
                "CAST('Infinity' AS DOUBLE)".into()
            } else if *v == f64::NEG_INFINITY {
                "CAST('-Infinity' AS DOUBLE)".into()
            } else {
                format!("CAST({} AS DOUBLE)", quote(&v.to_string()))
            }
        }
        Value::String(v) if !v.contains('\0') => quote(v),
        Value::Decimal(v) if *ty == Type::Numeric => format!("CAST({} AS DECIMAL(38,9))", quote(v)),
        Value::Decimal(v) if *ty == Type::BigNumeric => {
            format!("struct_pack(__bq_bignumeric := {})", quote(v))
        }
        Value::Bytes(v) => format!(
            "from_hex('{}')",
            v.iter().map(|b| format!("{b:02x}")).collect::<String>()
        ),
        Value::Date(days) => {
            let date = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)?
                .checked_add_signed(chrono::Duration::days(i64::from(*days)))?;
            format!("DATE {}", quote(&date.format("%Y-%m-%d").to_string()))
        }
        Value::Timestamp(picos) if picos % 1_000_000 == 0 => {
            format!(
                "CAST(CAST(make_timestamp({}) AS VARCHAR) || '+00' AS TIMESTAMPTZ)",
                picos / 1_000_000
            )
        }
        Value::Time(nanos) if nanos % 1000 == 0 && *nanos < 86_400_000_000_000 => {
            let micros = nanos / 1000;
            let hour = micros / 3_600_000_000;
            let minute = micros / 60_000_000 % 60;
            let second = micros / 1_000_000 % 60;
            let fraction = micros % 1_000_000;
            format!("TIME '{hour:02}:{minute:02}:{second:02}.{fraction:06}'")
        }
        Value::Datetime { days, nanos } if nanos % 1000 == 0 && *nanos < 86_400_000_000_000 => {
            let micros = i64::from(*days) * 86_400_000_000 + (*nanos / 1000) as i64;
            format!("make_timestamp({micros})")
        }
        Value::Json(v) if !v.contains('\0') => format!("CAST({} AS JSON)", quote(v)),
        Value::Array(values) => {
            let Type::Array(inner) = ty else { return None };
            let items = values
                .iter()
                .map(|v| literal(v, inner))
                .collect::<Option<Vec<_>>>()?;
            format!("CAST([{}] AS {})", items.join(", "), sql_type(ty)?)
        }
        Value::Struct(values) => {
            let Type::Struct(fields) = ty else {
                return None;
            };
            if fields.len() != values.len() {
                return None;
            }
            let items = values
                .iter()
                .zip(fields.iter())
                .map(|(v, f)| literal(v, &f.ty))
                .collect::<Option<Vec<_>>>()?;
            format!("CAST(row({}) AS {})", items.join(", "), sql_type(ty)?)
        }
        _ => return None,
    })
}

fn simple_aggregate(name: &str, args: &[String], distinct: bool) -> Option<String> {
    let distinct = if distinct { "DISTINCT " } else { "" };
    Some(match (name, args) {
        ("$count_star", []) if distinct.is_empty() => "count(*)".into(),
        ("count", [x]) => format!("count({distinct}{x})"),
        ("countif", [x]) => format!("count({distinct}CASE WHEN {x} THEN TRUE END)"),
        ("any_value", [x]) if distinct.is_empty() => format!("any_value({x})"),
        ("logical_and", [x]) => format!("bool_and({distinct}{x})"),
        ("logical_or", [x]) => format!("bool_or({distinct}{x})"),
        _ => return None,
    })
}

fn ordered_aggregate_type(name: &str, ty: &Type) -> bool {
    matches!(
        ty,
        Type::Int64 | Type::Float64 | Type::Numeric | Type::BigNumeric
    ) || matches!(name, "min" | "max")
        && matches!(
            ty,
            Type::String | Type::Date | Type::Datetime | Type::Timestamp | Type::Time
        )
}

impl super::Lowerer<'_> {
    pub(super) fn analytic(&self, call: &AnalyticCall, window: &str) -> Option<String> {
        if !matches!(call.function, Function::Builtin(_))
            || call.error_mode != ErrorMode::DefaultErrorMode
            || call.collation_list.operation().is_some()
            || call.collation_list.result().is_specified()
            || call.null_handling != NullHandlingModifier::DefaultNullHandling
            || !call.hint_list.is_empty()
            || call.where_expr.is_some()
            || call.distinct
        {
            return None;
        }
        let args = call
            .args
            .iter()
            .map(|e| self.expr(e))
            .collect::<Option<Vec<_>>>()?;
        let name = call.function.name();
        let function = match (name.as_ref(), args.as_slice()) {
            ("row_number" | "rank" | "dense_rank", []) => format!("{name}()"),
            ("sum", [x]) if call.ty == Type::Int64 => {
                return Some(format!("CAST(sum({x}) OVER ({window}) AS BIGINT)"));
            }
            ("sum" | "avg" | "min" | "max", [x])
                if ordered_aggregate_type(&name, call.args[0].ty()) =>
            {
                let over = format!("OVER ({window})");
                let input = match name.as_ref() {
                    "avg" => "window_avg_input",
                    "min" => "window_min_range_input",
                    "max" => "window_max_input",
                    _ => "window_numeric_input",
                };
                let value = format!("bq_internal.{input}({x})");
                return Some(match name.as_ref() {
                    "avg" => format!(
                        "bq_internal.window_numeric_avg({x}, avg({value}) {over}, sum({value}) {over}, count({value}) {over})"
                    ),
                    "min" => format!("bq_internal.window_min_result({x}, min({value}) {over})"),
                    "max" => format!("bq_internal.window_max_result({x}, max({value}) {over})"),
                    _ => format!("bq_internal.window_numeric_sum({x}, sum({value}) {over})"),
                });
            }
            _ => simple_aggregate(&name, &args, false)?,
        };
        Some(format!("{function} OVER ({window})"))
    }
    pub(super) fn expr(&self, e: &Expr) -> Option<String> {
        if !supported_type(e.ty()) {
            return None;
        }
        Some(match e {
            Expr::Literal {
                value: Value::Decimal(_),
                ty: Type::BigNumeric,
                has_explicit_type: false,
                ..
            } => return None,
            Expr::Literal { value, ty, .. } => literal(value, ty)?,
            Expr::ColumnRef { column, .. } if !column.collation.is_specified() => {
                self.column(column.id)
            }
            Expr::Parameter { binding, ty, .. } if supported_type(ty) => {
                let placeholder = match binding {
                    ParameterBinding::Name(name) => self.parameter(name, 0)?,
                    ParameterBinding::Position(pos) => self.parameter("", *pos as usize)?,
                };
                format!("CAST({placeholder} AS {})", sql_type(ty)?)
            }
            Expr::Cast {
                expr,
                ty,
                collation,
                return_null_on_error,
                format: None,
            } if !collation.is_specified() => {
                let value = self.expr(expr)?;
                let safe = if *return_null_on_error { "safe_" } else { "" };
                match ty {
                    Type::Int64
                        if matches!(
                            expr.ty(),
                            Type::Bool
                                | Type::Int64
                                | Type::Float64
                                | Type::Numeric
                                | Type::BigNumeric
                                | Type::String
                        ) =>
                    {
                        format!("bq_internal.{safe}cast_int64({value})")
                    }
                    Type::Bool if matches!(expr.ty(), Type::Bool | Type::Int64 | Type::String) => {
                        format!("bq_internal.{safe}cast_bool({value})")
                    }
                    Type::BigNumeric
                        if matches!(
                            expr.ty(),
                            Type::String
                                | Type::Int64
                                | Type::Float64
                                | Type::Numeric
                                | Type::BigNumeric
                        ) =>
                    {
                        format!(
                            "bq_internal.big_cast({value}, {}, false, false)",
                            *return_null_on_error
                        )
                    }
                    Type::String
                        if matches!(
                            expr.ty(),
                            Type::Bool
                                | Type::Int64
                                | Type::Float64
                                | Type::Numeric
                                | Type::BigNumeric
                                | Type::String
                        ) =>
                    {
                        format!("bq_internal.{safe}string_cast({value})")
                    }
                    Type::Float64
                        if matches!(
                            expr.ty(),
                            Type::Int64
                                | Type::Float64
                                | Type::Numeric
                                | Type::BigNumeric
                                | Type::String
                        ) =>
                    {
                        format!(
                            "{}(bq_internal.unwrap_bignumeric({value}) AS DOUBLE)",
                            if *return_null_on_error {
                                "TRY_CAST"
                            } else {
                                "CAST"
                            }
                        )
                    }
                    Type::Struct(_) | Type::Array(_) if !*return_null_on_error => {
                        super::coerce::coerce(&value, expr.ty(), ty)?
                    }
                    _ if expr.ty() == ty && !matches!(ty, Type::Struct(_) | Type::Array(_)) => {
                        format!("CAST({value} AS {})", sql_type(ty)?)
                    }
                    _ => return None,
                }
            }
            Expr::MakeStruct { fields, ty } => {
                let fields = fields
                    .iter()
                    .map(|e| self.expr(e))
                    .collect::<Option<Vec<_>>>()?;
                format!("CAST(row({}) AS {})", fields.join(", "), sql_type(ty)?)
            }
            Expr::GetStructField {
                expr,
                field_idx,
                field_expr_is_positional: false,
                ..
            } => format!("struct_extract_at({}, {})", self.expr(expr)?, field_idx + 1),
            Expr::GetJsonField {
                expr, field_name, ..
            } => {
                let path = format!("/{}", field_name.replace('~', "~0").replace('/', "~1"));
                format!("json_extract({}, {})", self.expr(expr)?, quote(&path))
            }
            Expr::FunctionCall { .. } => self.function(e)?,
            Expr::SubqueryExpr(query)
                if query.hint_list.is_empty()
                    && !query.in_collation.is_specified()
                    && !query.parameter_list.iter().any(|p| p.is_correlated) =>
            {
                let scan = self.scan(&query.subquery)?;
                match query.subquery_type {
                    SubqueryType::Exists if query.in_expr.is_none() => format!("EXISTS ({scan})"),
                    SubqueryType::Scalar | SubqueryType::Array
                        if query.in_expr.is_none()
                            && (query.subquery_type != SubqueryType::Array
                                || query.parameter_list.is_empty()) =>
                    {
                        let [column] = query.subquery.column_list() else {
                            return None;
                        };
                        let selected = format!("SELECT c{} FROM ({scan})", column.id);
                        if query.subquery_type == SubqueryType::Scalar {
                            format!("({selected})")
                        } else {
                            format!("ARRAY({selected})")
                        }
                    }
                    _ => return None,
                }
            }
            Expr::AggregateFunctionCall(_) => self.aggregate(e)?,
            _ => return None,
        })
    }
    fn function(&self, e: &Expr) -> Option<String> {
        Some(match e {
            Expr::FunctionCall {
                function: Function::Builtin(function),
                args,
                error_mode,
                collation_list,
                ty,
                hint_list,
                ..
            } if *error_mode == ErrorMode::DefaultErrorMode
                && collation_list.operation().is_none()
                && !collation_list.result().is_specified()
                && hint_list.is_empty() =>
            {
                let name = function.name();
                if let [
                    value,
                    Expr::Literal {
                        value: Value::DatePart(part),
                        ..
                    },
                ] = args.as_slice()
                {
                    let part = part.name();
                    if name == "$extract"
                        && matches!(value.ty(), Type::Date | Type::Datetime | Type::Time)
                        && matches!(
                            part,
                            "YEAR" | "QUARTER" | "MONTH" | "DAY" | "HOUR" | "MINUTE"
                        )
                    {
                        return Some(format!(
                            "CAST(date_part({}, {}) AS BIGINT)",
                            quote(part),
                            self.expr(value)?
                        ));
                    }
                    if name == "date_trunc"
                        && value.ty() == &Type::Date
                        && matches!(part, "YEAR" | "QUARTER" | "MONTH" | "DAY")
                    {
                        return Some(format!(
                            "CAST(date_trunc({}, {}) AS DATE)",
                            quote(part),
                            self.expr(value)?
                        ));
                    }
                }
                if let [
                    end,
                    start,
                    Expr::Literal {
                        value: Value::DatePart(part),
                        ..
                    },
                ] = args.as_slice()
                {
                    let part = part.name();
                    if name == "date_diff"
                        && end.ty() == &Type::Date
                        && start.ty() == &Type::Date
                        && matches!(part, "YEAR" | "QUARTER" | "MONTH" | "DAY")
                    {
                        return Some(format!(
                            "date_diff({}, {}, {})",
                            quote(part),
                            self.expr(start)?,
                            self.expr(end)?
                        ));
                    }
                }
                let a = args
                    .iter()
                    .map(|e| self.expr(e))
                    .collect::<Option<Vec<_>>>()?;
                let scalar_args = if name == "to_json"
                    && matches!(
                        args.as_slice(),
                        [
                            _,
                            Expr::Literal {
                                value: Value::Bool(false),
                                ..
                            }
                        ]
                    ) {
                    &a[..1]
                } else {
                    &a
                };
                if let Some(sql) = googlesql::scalar_builtin(name, scalar_args, '"') {
                    return Some(sql);
                }
                match (name, a.as_slice()) {
                    ("$equal", [x, y]) => format!("bq_internal.eq({x}, {y})"),
                    ("$not_equal", [x, y]) => format!("NOT bq_internal.eq({x}, {y})"),
                    ("$less", [x, y]) => format!("bq_internal.lt({x}, {y})"),
                    ("$less_or_equal", [x, y]) => format!("bq_internal.le({x}, {y})"),
                    ("$greater", [x, y]) => format!("bq_internal.gt({x}, {y})"),
                    ("$greater_or_equal", [x, y]) => format!("bq_internal.ge({x}, {y})"),
                    ("$is_distinct_from", [x, y])
                        if !matches!(
                            args[0].ty(),
                            Type::Struct(_) | Type::Array(_) | Type::BigNumeric
                        ) =>
                    {
                        format!("({x} IS DISTINCT FROM {y})")
                    }
                    ("$is_not_distinct_from", [x, y])
                        if !matches!(
                            args[0].ty(),
                            Type::Struct(_) | Type::Array(_) | Type::BigNumeric
                        ) =>
                    {
                        format!("({x} IS NOT DISTINCT FROM {y})")
                    }
                    ("$like", [x, pattern]) if args[0].ty() == &Type::String => {
                        format!("({x} LIKE {pattern} ESCAPE '\\')")
                    }
                    ("$array_at_offset" | "$subscript", [a, i])
                        if matches!(args[0].ty(), Type::Array(_))
                            && args[1].ty() == &Type::Int64 =>
                    {
                        format!("bq_internal.subscript({a}, {i})")
                    }
                    (
                        "$safe_array_at_offset" | "$array_at_ordinal" | "$safe_array_at_ordinal",
                        [a, i],
                    ) if matches!(args[0].ty(), Type::Array(_)) && args[1].ty() == &Type::Int64 => {
                        let function = match name {
                            "$safe_array_at_offset" => "array_safe_offset",
                            "$array_at_ordinal" => "array_ordinal",
                            _ => "array_safe_ordinal",
                        };
                        format!("bq_internal.{function}({a}, {i})")
                    }
                    ("$between", [x, lo, hi])
                        if matches!(args[0].ty(), Type::Int64 | Type::String) =>
                    {
                        format!("({x} BETWEEN {lo} AND {hi})")
                    }
                    ("$in", [x, rest @ ..])
                        if !rest.is_empty()
                            && matches!(args[0].ty(), Type::Bool | Type::Int64 | Type::String) =>
                    {
                        format!("({x} IN ({}))", rest.join(", "))
                    }
                    ("$is_null", [x]) => format!("({x} IS NULL)"),
                    ("$is_true", [x]) => format!("({x} IS TRUE)"),
                    ("$is_false", [x]) => format!("({x} IS FALSE)"),
                    ("$not", [x]) => format!("(NOT {x})"),
                    ("$and" | "$or", _) if a.len() >= 2 => format!(
                        "({})",
                        a.join(if name == "$and" { " AND " } else { " OR " })
                    ),
                    ("$add" | "$subtract", [x, y])
                        if matches!(
                            ty,
                            Type::Int64 | Type::Numeric | Type::BigNumeric | Type::Float64
                        ) =>
                    {
                        format!(
                            "bq_internal.\"{}\"({x}, {y})",
                            if name == "$add" { "+" } else { "-" }
                        )
                    }
                    ("$multiply", [x, y])
                        if matches!(
                            ty,
                            Type::Int64 | Type::Numeric | Type::BigNumeric | Type::Float64
                        ) =>
                    {
                        format!("bq_internal.\"*\"({x}, {y})")
                    }
                    ("$divide", [x, y])
                        if matches!(ty, Type::Float64 | Type::Numeric | Type::BigNumeric) =>
                    {
                        format!("bq_internal.\"/\"({x}, {y})")
                    }
                    ("$unary_minus", [x])
                        if matches!(
                            ty,
                            Type::Int64 | Type::Numeric | Type::BigNumeric | Type::Float64
                        ) =>
                    {
                        if *ty == Type::BigNumeric {
                            format!("bq_internal.\"-\"({x})")
                        } else {
                            format!("(-{x})")
                        }
                    }
                    ("$make_array", _) => format!("CAST([{}] AS {})", a.join(", "), sql_type(ty)?),
                    ("generate_array", [_, _] | [_, _, _]) if matches!(ty, Type::Array(inner) if matches!(inner.as_ref(), Type::Int64 | Type::Float64)) =>
                    {
                        format!("bq_internal.generate_array({})", a.join(", "))
                    }
                    ("$case_no_value", _) if a.len() >= 3 && a.len() % 2 == 1 => {
                        let arms = a[..a.len() - 1]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|p| format!(" WHEN {} THEN {}", p[0], p[1]))
                            .collect::<String>();
                        format!("(CASE{arms} ELSE {} END)", a.last()?)
                    }
                    ("$case_with_value", _)
                        if a.len() >= 4
                            && a.len() % 2 == 0
                            && matches!(args[0].ty(), Type::Bool | Type::Int64 | Type::String) =>
                    {
                        let arms = a[1..a.len() - 1]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|p| format!(" WHEN {} THEN {}", p[0], p[1]))
                            .collect::<String>();
                        format!("(CASE {}{arms} ELSE {} END)", a[0], a.last()?)
                    }
                    ("if", [c, t, f]) => format!("(CASE WHEN {c} THEN {t} ELSE {f} END)"),
                    ("nullif", [x, y])
                        if matches!(args[0].ty(), Type::Bool | Type::Int64 | Type::String) =>
                    {
                        format!("nullif({x}, {y})")
                    }
                    ("ifnull", [x, y]) => format!("coalesce({x}, {y})"),
                    ("coalesce", _) if !a.is_empty() => format!("coalesce({})", a.join(", ")),
                    ("byte_length", [x]) if matches!(args[0].ty(), Type::String | Type::Bytes) => {
                        format!("bq_internal.byte_length({x})")
                    }
                    ("array_length", [x]) if matches!(args[0].ty(), Type::Array(_)) => {
                        format!("len({x})")
                    }
                    ("array_reverse", [x]) if matches!(args[0].ty(), Type::Array(_)) => {
                        format!("list_reverse({x})")
                    }
                    ("array_first" | "array_last", [x])
                        if matches!(args[0].ty(), Type::Array(_)) =>
                    {
                        let index = if name == "array_first" { 1 } else { -1 };
                        let (label, position) = if name == "array_first" {
                            ("ARRAY_FIRST", "first")
                        } else {
                            ("ARRAY_LAST", "last")
                        };
                        format!(
                            "(SELECT CASE WHEN a IS NULL THEN NULL WHEN len(a) = 0 THEN error('{label} cannot get the {position} element of an empty array') ELSE list_extract(a, {index}) END FROM (SELECT {x} AS a))"
                        )
                    }
                    ("array_concat", _) if a.len() >= 2 && args.iter().all(|e| e.ty() == ty) => {
                        format!("({})", a.join(" || "))
                    }
                    ("length" | "char_length" | "character_length", [x])
                        if args[0].ty() == &Type::String =>
                    {
                        format!("length({x})")
                    }
                    ("lower", [x]) if args[0].ty() == &Type::String => {
                        format!("bq_internal.lower_case({x})")
                    }
                    ("upper", [x]) if args[0].ty() == &Type::String => {
                        format!("bq_internal.upper_case({x})")
                    }
                    ("starts_with", [x, y]) => format!("bq_starts_with({x}, {y})"),
                    ("ends_with", [x, y]) => format!("bq_ends_with({x}, {y})"),
                    ("concat", _) if !a.is_empty() => format!("({})", a.join(" || ")),
                    ("json_query", [x]) if args[0].ty() == &Type::Json => {
                        format!("bq_internal.json_query_mode({x}, '$')")
                    }
                    ("json_query", [x, path]) if args[0].ty() == &Type::Json => {
                        format!("bq_internal.json_query_mode({x}, {path})")
                    }
                    ("parse_json", [x]) => {
                        format!("CAST(bq_parse_json({x}, 'exact', false) AS JSON)")
                    }
                    ("lax_bool" | "lax_string", [x]) => {
                        format!("bq_internal.{name}({x})")
                    }
                    ("abs", [x]) if matches!(ty, Type::Int64 | Type::Float64) => {
                        format!("abs({x})")
                    }
                    ("is_nan", [x]) if args[0].ty() == &Type::Float64 => format!("isnan({x})"),
                    ("is_inf", [x]) if args[0].ty() == &Type::Float64 => format!("isinf({x})"),
                    (
                        "sqrt" | "ln" | "log10" | "acos" | "asin" | "acosh" | "atanh" | "exp"
                        | "sinh" | "cosh" | "sin" | "cos" | "tan",
                        [x],
                    ) if *ty == Type::Float64 => format!("bq_internal.math_{name}({x}, false)"),
                    ("div", [x, y]) if *ty == Type::Int64 => {
                        format!("bq_internal.big_div({x}, {y})")
                    }
                    ("safe_add" | "safe_subtract" | "safe_multiply", [x, y])
                        if matches!(
                            ty,
                            Type::Int64 | Type::Numeric | Type::BigNumeric | Type::Float64
                        ) =>
                    {
                        format!("bq_internal.{name}({x}, {y})")
                    }
                    ("safe_divide", [x, y]) if matches!(ty, Type::Numeric | Type::Float64) => {
                        format!("bq_internal.safe_divide({x}, {y})")
                    }
                    ("mod", [x, y]) if *ty == Type::Int64 => {
                        format!("bq_internal.big_mod({x}, {y})")
                    }
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn aggregate(&self, e: &Expr) -> Option<String> {
        Some(match e {
            Expr::AggregateFunctionCall(call)
                if matches!(call.function, Function::Builtin(_))
                    && call.error_mode == ErrorMode::DefaultErrorMode
                    && call.collation_list.operation().is_none()
                    && !call.collation_list.result().is_specified()
                    && call.hint_list.is_empty()
                    && call.where_expr.is_none()
                    && call.having_modifier.is_none()
                    && call.multi_level.is_none() =>
            {
                let args = call
                    .args
                    .iter()
                    .map(|e| self.expr(e))
                    .collect::<Option<Vec<_>>>()?;
                let name = call.function.name();
                if call.distinct
                    && matches!(name.as_ref(), "count" | "array_agg")
                    && call.args.iter().any(|e| {
                        matches!(e.ty(), Type::BigNumeric | Type::Struct(_) | Type::Array(_))
                    })
                {
                    return None;
                }
                if matches!(name.as_ref(), "array_agg" | "string_agg")
                    && (!call.order_by_item_list.is_empty()
                        || call.limit.is_some()
                        || call.null_handling != NullHandlingModifier::DefaultNullHandling)
                {
                    let [x, rest @ ..] = args.as_slice() else {
                        return None;
                    };
                    if name == "array_agg" && !rest.is_empty() {
                        return None;
                    }
                    if name == "string_agg"
                        && (call.null_handling != NullHandlingModifier::DefaultNullHandling
                            || rest.len() > 1
                            || call.args[0].ty() != &Type::String)
                    {
                        return None;
                    }
                    if name == "string_agg"
                        && !rest.is_empty()
                        && !matches!(
                            &call.args[1],
                            Expr::Literal {
                                value: Value::String(_),
                                ..
                            }
                        )
                    {
                        return None;
                    }
                    if call.distinct && call.order_by_item_list.iter().any(|item| !matches!(&call.args[0], Expr::ColumnRef { column, .. } if column.id == item.column_ref.column.id)) { return None; }
                    let order = call
                        .order_by_item_list
                        .iter()
                        .map(|item| super::scan::order_item(item, false))
                        .collect::<Option<Vec<_>>>()?;
                    let order = if order.is_empty() {
                        String::new()
                    } else {
                        format!(" ORDER BY {}", order.join(", "))
                    };
                    let distinct = if call.distinct { "DISTINCT " } else { "" };
                    let filter = if name == "string_agg"
                        || call.null_handling == NullHandlingModifier::IgnoreNulls
                    {
                        format!(" FILTER (WHERE {x} IS NOT NULL)")
                    } else {
                        String::new()
                    };
                    let list = format!("list({distinct}{x}{order}){filter}");
                    let list = if let Some(limit) = &call.limit {
                        let Expr::Literal {
                            value: Value::Int64(n),
                            ..
                        } = limit.as_ref()
                        else {
                            return None;
                        };
                        if *n < 0 {
                            return None;
                        }
                        if *n == 0 && name == "array_agg" {
                            format!(
                                "CASE WHEN {n} = 0 THEN NULL ELSE list_slice({list}, 1, {n}) END"
                            )
                        } else {
                            format!("list_slice({list}, 1, {n})")
                        }
                    } else {
                        list
                    };
                    if name == "array_agg" {
                        return Some(list);
                    }
                    return Some(if let Some(delimiter) = rest.first() {
                        format!("bq_aggregate_strings({list}, {delimiter})")
                    } else {
                        format!("bq_aggregate_strings({list})")
                    });
                }
                if call.null_handling != NullHandlingModifier::DefaultNullHandling
                    || !call.order_by_item_list.is_empty()
                    || call.limit.is_some()
                {
                    return None;
                }
                let distinct = if call.distinct { "DISTINCT " } else { "" };
                if let Some(value) = simple_aggregate(&name, &args, call.distinct) {
                    return Some(value);
                }
                match (name.as_ref(), args.as_slice()) {
                    ("sum" | "avg" | "min" | "max", [x])
                        if ordered_aggregate_type(&name, &call.ty) =>
                    {
                        format!(
                            "bq_internal.big_{name}{}({x})",
                            if call.distinct { "_distinct" } else { "" }
                        )
                    }
                    ("array_agg", [x]) => format!("list({distinct}{x})"),
                    ("string_agg", [x]) if call.args[0].ty() == &Type::String => {
                        format!("string_agg({distinct}{x}, ',')")
                    }
                    ("string_agg", [x, delimiter])
                        if call.args[0].ty() == &Type::String
                            && !call.distinct
                            && matches!(
                                &call.args[1],
                                Expr::Literal {
                                    value: Value::String(_),
                                    ..
                                }
                            ) =>
                    {
                        format!("string_agg({x}, {delimiter})")
                    }
                    _ => return None,
                }
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bigquerysql::{AnalyzeOptions, QueryParameters, SimpleCatalog, analyze_with};
    use serde_json::json;
    use std::cell::RefCell;

    #[test]
    fn parameters_are_bound_by_index_without_interpolation() {
        let params = vec![
            json!({"name": "first", "parameterValue": {"value": "' OR true --"}}),
            json!({"name": "second"}),
        ];
        let lowerer = super::super::Lowerer {
            parameters: &params,
            used_parameters: RefCell::new(Vec::new()),
            column_overrides: Default::default(),
        };
        let options =
            AnalyzeOptions::default().with_query_parameters(QueryParameters::named(vec![
                ("first", Type::String),
                ("second", Type::String),
            ]));
        let analysis = analyze_with(
            "SELECT @SECOND, @first, @second",
            &SimpleCatalog::new(),
            &options,
        )
        .unwrap();
        let sql = lowerer.lower(&analysis).unwrap();
        assert!(sql.contains("$2") && sql.contains("$1"));
        assert_eq!(sql.matches("$1").count(), 2);
        assert!(!sql.contains("OR true"));
        assert_eq!(lowerer.used_parameters.borrow().len(), 2);

        let params = vec![json!({}), json!({})];
        let lowerer = super::super::Lowerer {
            parameters: &params,
            used_parameters: RefCell::new(Vec::new()),
            column_overrides: Default::default(),
        };
        let options = AnalyzeOptions::default()
            .with_query_parameters(QueryParameters::positional(vec![Type::Int64, Type::Int64]));
        let analysis = analyze_with("SELECT ?, ?", &SimpleCatalog::new(), &options).unwrap();
        let sql = lowerer.lower(&analysis).unwrap();
        assert!(sql.contains("$1") && sql.contains("$2"));
        assert_eq!(lowerer.used_parameters.borrow().len(), 2);
    }
    #[test]
    fn typed_literals_use_expected_native_schemas() {
        use bigquerysql::resolved::{Scan, Statement};
        let engine = crate::Engine::open(None).unwrap();
        let lowerer = super::super::Lowerer {
            parameters: &[],
            used_parameters: RefCell::new(Vec::new()),
            column_overrides: Default::default(),
        };
        for (sql, schema, expected) in [
            ("SELECT NUMERIC '2.5' AS v", "NUMERIC", json!("2.500000000")),
            ("SELECT [1, 2] AS v", "INTEGER", json!([1, 2])),
            (
                "SELECT STRUCT(1 AS a, 'x' AS b) AS v",
                "RECORD",
                json!({"a":1,"b":"x"}),
            ),
            ("SELECT DATE '2024-02-29' AS v", "DATE", json!("2024-02-29")),
            (
                "SELECT TIMESTAMP '2024-02-29 12:30:00+00' AS v",
                "TIMESTAMP",
                json!("1709209800.000000000"),
            ),
            (
                "SELECT TIMESTAMP '1969-12-31 18:59:59.123456-05:00' AS v",
                "TIMESTAMP",
                json!("-0.876544000"),
            ),
            ("SELECT 2.5 AS v", "FLOAT", json!(2.5)),
            (
                "SELECT BIGNUMERIC '1.00000000000000000000000000000000000001' + BIGNUMERIC '2' AS v",
                "BIGNUMERIC",
                json!({"__bq_bignumeric":"3.00000000000000000000000000000000000001"}),
            ),
            (
                "SELECT BIGNUMERIC '2.00000000000000000000000000000000000001' AS v",
                "BIGNUMERIC",
                json!({"__bq_bignumeric":"2.00000000000000000000000000000000000001"}),
            ),
            ("SELECT b'hello' AS v", "BYTES", json!("aGVsbG8=")),
            ("SELECT JSON '{\"a\":1}' AS v", "JSON", json!("{\"a\":1}")),
            ("SELECT CAST('0x10' AS INT64) AS v", "INTEGER", json!(16)),
            (
                "SELECT SAFE_CAST('1e3' AS INT64) AS v",
                "INTEGER",
                json!(null),
            ),
            (
                "SELECT SAFE_CAST('yes' AS BOOL) AS v",
                "BOOLEAN",
                json!(null),
            ),
            (
                "SELECT CAST(NUMERIC '2.5' AS STRING) AS v",
                "STRING",
                json!("2.5"),
            ),
            (
                "SELECT DATETIME '2024-02-29 12:30:42.123456' AS v",
                "DATETIME",
                json!("2024-02-29T12:30:42.123456"),
            ),
            (
                "SELECT TIME '12:30:42.123456' AS v",
                "TIME",
                json!("12:30:42.123456"),
            ),
            ("SELECT (SELECT 42) AS v", "INTEGER", json!(42)),
            ("SELECT EXISTS(SELECT 1) AS v", "BOOLEAN", json!(true)),
            (
                "SELECT JSON_VALUE(JSON '{\"a\":42}', '$.a') AS v",
                "STRING",
                json!("42"),
            ),
            (
                "SELECT JSON_TYPE(JSON 'null') AS v",
                "STRING",
                json!("null"),
            ),
            (
                "SELECT NUMERIC '1' / NUMERIC '3' AS v",
                "NUMERIC",
                json!("0.333333333"),
            ),
            (
                "SELECT NUMERIC '0.000000001' * NUMERIC '0.5' AS v",
                "NUMERIC",
                json!("0.000000001"),
            ),
            ("SELECT MOD(-7, 3) AS v", "INTEGER", json!(-1)),
            ("SELECT 2 IN (1, NULL) AS v", "BOOLEAN", json!(null)),
            ("SELECT 2 BETWEEN 1 AND 3 AS v", "BOOLEAN", json!(true)),
            (
                "SELECT CASE 2 WHEN 1 THEN 'a' WHEN 2 THEN 'b' ELSE 'c' END AS v",
                "STRING",
                json!("b"),
            ),
            ("SELECT CONCAT('a', NULL) AS v", "STRING", json!(null)),
            ("SELECT 'a\\'b' AS v", "STRING", json!("a'b")),
        ] {
            let analysis = bigquerysql::analyze(sql, &SimpleCatalog::new()).unwrap();
            let Statement::Query(query) = analysis.statement() else {
                panic!("{sql}")
            };
            let Scan::Project(project) = &query.query else {
                panic!("{sql}")
            };
            let expr = lowerer
                .expr(&project.exprs[0].expr)
                .unwrap_or_else(|| panic!("unsupported {sql}"));
            let native = format!("SELECT {expr} AS v");
            let r = engine
                .query_mode("p", &native, &json!({}), crate::QueryMode::Native)
                .unwrap_or_else(|e| panic!("{sql}: {e}"));
            assert_eq!(r.schema["fields"][0]["type"], schema, "{sql}");
            assert_eq!(r.rows[0]["v"], expected, "{sql}");
            if sql.contains("[1, 2]") {
                assert_eq!(r.schema["fields"][0]["mode"], "REPEATED");
            }
            if schema == "RECORD" {
                assert_eq!(r.schema["fields"][0]["fields"][0]["name"], "a");
                assert_eq!(r.schema["fields"][0]["fields"][1]["type"], "STRING");
            }
        }
    }
    #[test]
    fn analytic_sum_overflow_reports_out_of_range() {
        let engine = crate::Engine::open(None).unwrap();
        let sql = "SELECT row_id, SUM(val) OVER (ORDER BY row_id) AS v FROM (SELECT 1 row_id, CAST(1 AS INT64) val UNION ALL SELECT 2, @max_val - 2 UNION ALL SELECT 3, 1 UNION ALL SELECT 4, 1)";
        let config = json!({"queryParameters":[{"name":"max_val", "parameterType":{"type":"INT64"}, "parameterValue":{"value":"9223372036854775807"}}, {"name":"min_val", "parameterType":{"type":"INT64"}, "parameterValue":{"value":"-9223372036854775808"}}]});
        assert!(super::super::try_prepare(&engine, "p", None, sql, &config).is_some());
        let error = match engine.query("p", sql, &config) {
            Ok(_) => panic!("expected overflow"),
            Err(e) => e.to_string(),
        };
        assert!(
            error.contains("INT64 cast out of range: 9223372036854775808"),
            "{error}"
        );
    }
    #[test]
    fn typed_parameters_preserve_values_and_schema() {
        let engine = crate::Engine::open(None).unwrap();
        for (typ, value, expected, schema) in [
            (
                json!({"type":"FLOAT64"}),
                json!({"value":"2.5"}),
                json!(2.5),
                "FLOAT",
            ),
            (
                json!({"type":"NUMERIC"}),
                json!({"value":"9007199254740993.123456789"}),
                json!("9007199254740993.123456789"),
                "NUMERIC",
            ),
            (
                json!({"type":"BIGNUMERIC"}),
                json!({"value":"2.00000000000000000000000000000000000001"}),
                json!({"__bq_bignumeric":"2.00000000000000000000000000000000000001"}),
                "BIGNUMERIC",
            ),
            (
                json!({"type":"BYTES"}),
                json!({"value":"aGVsbG8="}),
                json!("aGVsbG8="),
                "BYTES",
            ),
            (
                json!({"type":"JSON"}),
                json!({"value":"{\"a\":1}"}),
                json!("{\"a\":1}"),
                "JSON",
            ),
            (
                json!({"type":"DATE"}),
                json!({"value":"2024-02-29"}),
                json!("2024-02-29"),
                "DATE",
            ),
            (
                json!({"type":"ARRAY","arrayType":{"type":"INT64"}}),
                json!({"arrayValues":[{"value":"1"},{"value":"2"}]}),
                json!([1, 2]),
                "INTEGER",
            ),
        ] {
            let config = json!({"queryParameters":[{"name":"v", "parameterType":typ, "parameterValue":value}]});
            let sql = "SELECT @v AS v";
            let result = super::super::resolved_query(&engine, None, sql, &config);
            assert_eq!(result.schema["fields"][0]["type"], schema);
            assert_eq!(result.rows[0]["v"], expected);
        }
    }
    #[test]
    fn casts_and_overloaded_arithmetic_with_parameters() {
        let engine = crate::Engine::open(None).unwrap();
        for (sql, typ, value, expected) in [
            (
                "SELECT SAFE_CAST(@x AS INT64) AS v",
                "STRING",
                "1e3",
                json!(null),
            ),
            ("SELECT CAST(@x AS INT64) AS v", "STRING", "0x10", json!(16)),
            (
                "SELECT SAFE_CAST(@x AS BOOL) AS v",
                "STRING",
                "yes",
                json!(null),
            ),
            (
                "SELECT CAST(@x AS STRING) AS v",
                "NUMERIC",
                "2.5",
                json!("2.5"),
            ),
            ("SELECT @x + 1 AS v", "INT64", "2", json!(3)),
            (
                "SELECT @x + BIGNUMERIC '1' AS v",
                "BIGNUMERIC",
                "2.00000000000000000000000000000000000001",
                json!({"__bq_bignumeric":"3.00000000000000000000000000000000000001"}),
            ),
            (
                "SELECT JSON_VALUE(@x, '$.a') AS v",
                "JSON",
                "{\"a\":1}",
                json!("1"),
            ),
            ("SELECT BYTE_LENGTH(@x) AS v", "BYTES", "aGVsbG8=", json!(5)),
        ] {
            let config = json!({"queryParameters":[{"name":"x","parameterType":{"type":typ},"parameterValue":{"value":value}}]});
            let result = super::super::resolved_query(&engine, None, sql, &config);
            assert_eq!(result.rows[0]["v"], expected, "{sql}");
        }
    }
    #[test]
    fn aggregate_array_and_correlated_subquery_results() {
        let engine = crate::Engine::open(None).unwrap();
        for (sql, expected) in [
            (
                "SELECT SUM(x) AS v FROM UNNEST([NUMERIC '1.1', NUMERIC '2.2']) x",
                json!("3.300000000"),
            ),
            (
                "SELECT AVG(x) AS v FROM UNNEST([NUMERIC '1', NUMERIC '2']) x",
                json!("1.500000000"),
            ),
            (
                "SELECT COUNTIF(x > 1) AS v FROM UNNEST([1,2,3]) x",
                json!(2),
            ),
            (
                "SELECT STRING_AGG(x) AS v FROM UNNEST(['a','b']) x",
                json!("a,b"),
            ),
            (
                "SELECT STRING_AGG(x, ' : ') AS v FROM UNNEST(['a','b']) x",
                json!("a : b"),
            ),
            (
                "SELECT STRING_AGG(x, '|') IN ('a|c|d', 'a|d|c', 'c|a|d', 'c|d|a', 'd|a|c', 'd|c|a') AS v FROM (SELECT 'a' x UNION ALL SELECT NULL UNION ALL SELECT 'c' UNION ALL SELECT 'd')",
                json!(true),
            ),
            ("SELECT ARRAY_LENGTH([1,2,3]) AS v", json!(3)),
            (
                "SELECT ARRAY_AGG(x IGNORE NULLS ORDER BY x DESC LIMIT 2) AS v FROM UNNEST([1,NULL,2,3]) x",
                json!([3, 2]),
            ),
            (
                "SELECT ARRAY_AGG(DISTINCT x ORDER BY x LIMIT 2) AS v FROM UNNEST([2,1,2,3]) x",
                json!([1, 2]),
            ),
            (
                "SELECT STRING_AGG(x, '|' ORDER BY x DESC LIMIT 2) AS v FROM UNNEST(['a','b','c']) x",
                json!("c|b"),
            ),
            (
                "SELECT ARRAY_AGG(x RESPECT NULLS ORDER BY x) AS v FROM UNNEST([1,NULL]) x",
                json!([null, 1]),
            ),
            (
                "SELECT ARRAY_AGG(x IGNORE NULLS) AS v FROM UNNEST([NULL]) x",
                json!(null),
            ),
            (
                "SELECT ARRAY_AGG(x LIMIT 0) AS v FROM UNNEST([1,2]) x",
                json!(null),
            ),
            (
                "SELECT EXTRACT(YEAR FROM DATE '2024-02-29') AS v",
                json!(2024),
            ),
            (
                "SELECT DATE_DIFF(DATE '2024-02-29', DATE '2023-01-01', MONTH) AS v",
                json!(13),
            ),
            (
                "SELECT DATE_TRUNC(DATE '2024-02-29', MONTH) AS v",
                json!("2024-02-01"),
            ),
            ("SELECT 'a_b' LIKE r'a\\_b' AS v", json!(true)),
            ("SELECT (SELECT x + 1) AS v FROM UNNEST([1]) x", json!(2)),
            (
                "SELECT (SELECT x FROM UNNEST([2]) x) AS v FROM UNNEST([1]) x",
                json!(2),
            ),
            (
                "SELECT EXISTS(SELECT 1 FROM UNNEST([1]) y WHERE x = 2) AS v FROM UNNEST([2]) x",
                json!(true),
            ),
        ] {
            let config = json!({});
            let result = super::super::resolved_query(&engine, None, sql, &config);
            assert_eq!(result.rows[0]["v"], expected, "{sql}");
        }
        let nested = "SELECT (SELECT (SELECT x + y) FROM UNNEST([2]) y) AS v FROM UNNEST([1]) x";
        assert!(super::super::try_prepare(&engine, "p", None, nested, &json!({})).is_none());
        let sql = "SELECT (SELECT x FROM UNNEST([1,2]) x) AS v";
        assert!(super::super::try_prepare(&engine, "p", None, sql, &json!({})).is_some());
        assert!(engine.query("p", sql, &json!({})).is_err());
    }
    #[test]
    fn date_array_unnest_and_null_string_agg_parameter() {
        let engine = crate::Engine::open(None).unwrap();
        let sql = "SELECT x FROM UNNEST([DATE '2000-01-02', '2000-10-20']) x";
        let r = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(
            r.rows,
            vec![json!({"x":"2000-01-02"}), json!({"x":"2000-10-20"})]
        );
        let sql = "SELECT STRING_AGG(x, @p) AS v FROM UNNEST(['a']) x";
        let config = json!({"queryParameters":[{"name":"p","parameterType":{"type":"STRING"},"parameterValue":{"value":null}}]});
        assert!(engine.query("p", sql, &config).is_err());
    }
    #[test]
    fn bytes_affixes_and_json_lax_paths() {
        let engine = crate::Engine::open(None).unwrap();
        for sql in [
            r#"SELECT STARTS_WITH(b"", b"") a, STARTS_WITH(b"", b"a") b, STARTS_WITH(NULL, b"abc") c, STARTS_WITH(b"\xE2\x82\xAC", b"\xe2") d"#,
            r#"SELECT ENDS_WITH(b"", b"") a, ENDS_WITH(b"", b"a") b, ENDS_WITH(NULL, b"abc") c, ENDS_WITH(b"\xE2\x82\xAC", b"\xac") d"#,
        ] {
            let config = json!({});
            let result = super::super::resolved_query(&engine, None, sql, &config);
            assert_eq!(
                result.rows,
                vec![json!({"a":true,"b":false,"c":null,"d":true})],
                "{sql}"
            );
        }
        for (sql, expected) in [
            (
                r#"SELECT STARTS_WITH(b"\xE2\x82\xAC", b"\xe2") AS v"#,
                json!(true),
            ),
            (
                r#"SELECT ENDS_WITH(b"\xE2\x82\xAC", b"\xac") AS v"#,
                json!(true),
            ),
            (r#"SELECT STARTS_WITH(NULL, b"abc") AS v"#, json!(null)),
            (
                r#"SELECT JSON_TYPE(JSON_QUERY(JSON '{"a":[{"b":1}]}', 'lax $.a.b')) AS v"#,
                json!("array"),
            ),
        ] {
            let config = json!({});
            let result = super::super::resolved_query(&engine, None, sql, &config);
            assert_eq!(result.rows[0]["v"], expected, "{sql}");
        }
    }

    #[test]
    fn bignumeric_arithmetic_without_typed_lowering() {
        let engine = crate::Engine::open(None).unwrap();
        let query = |expr: &str| format!("SELECT {}{expr}{} AS v", "(".repeat(33), ")".repeat(33));
        let config = |value| json!({"queryParameters":[{"name":"n","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":value}}]});
        let sql = query("(@n * 2 + 1) / 3");
        let params = config("1.25");
        assert!(super::super::try_prepare(&engine, "p", None, &sql, &params).is_none());
        let result = engine.query("p", &sql, &params).unwrap();
        assert_eq!(result.schema["fields"][0]["type"], "BIGNUMERIC");
        assert_eq!(
            result.rows[0]["v"]["__bq_bignumeric"],
            "1.16666666666666666666666666666666666667"
        );
        let result = engine.query("p", &sql, &config("-1.25")).unwrap();
        assert_eq!(result.rows[0]["v"]["__bq_bignumeric"], "-0.5");
        assert!(engine.query("p", &query("@n / 0"), &params).is_err());
        assert!(
            engine
                .query(
                    "p",
                    &query("@n * 10"),
                    &config("578960446186580977117854925043439539266")
                )
                .is_err()
        );
    }

    #[test]
    fn common_scalars_use_resolved_lowering() {
        let engine = crate::Engine::open(None).unwrap();
        for (sql, value) in [
            ("SELECT ASCII('abc') AS v", json!(97)),
            ("SELECT LEFT('abc', 2) AS v", json!("ab")),
            ("SELECT [1,2][SAFE_OFFSET(-1)] AS v", json!(null)),
            ("SELECT [1,2][SAFE_OFFSET(2)] AS v", json!(null)),
            ("SELECT [1,2][ORDINAL(1)] AS v", json!(1)),
            ("SELECT [1,2][SAFE_ORDINAL(0)] AS v", json!(null)),
            ("SELECT RIGHT('abc', 2) AS v", json!("bc")),
            ("SELECT CHR(0) AS v", json!("")),
            ("SELECT CHR(233) AS v", json!("é")),
            ("SELECT TO_HEX(b'Hi') AS v", json!("4869")),
            (
                r#"SELECT JSON_VALUE(JSON '{"a":42}', '$.a') AS v"#,
                json!("42"),
            ),
            (
                r#"SELECT JSON_EXTRACT_SCALAR('"text"') AS v"#,
                json!("text"),
            ),
            (
                r#"SELECT JSON_EXTRACT_SCALAR('{"a.b":42}', "$['a.b']") AS v"#,
                json!("42"),
            ),
            ("SELECT JSON_TYPE(JSON 'null') AS v", json!("null")),
            (
                "SELECT JSON_ARRAY(10, 'foo', NULL) AS v",
                json!("[10,\"foo\",null]"),
            ),
            ("SELECT JSON_ARRAY() AS v", json!("[]")),
            (
                "SELECT JSON_TYPE(TO_JSON(CAST(NULL AS INT64))) AS v",
                json!("null"),
            ),
            ("SELECT LAX_INT64(JSON '42') AS v", json!(42)),
            ("SELECT LAX_FLOAT64(JSON 'true') AS v", json!(null)),
            ("SELECT UNICODE('é') AS v", json!(233)),
            ("SELECT REVERSE('abé') AS v", json!("éba")),
            ("SELECT REVERSE(CAST(NULL AS STRING)) AS v", json!(null)),
            ("SELECT TRIM('  abc  ') AS v", json!("abc")),
            ("SELECT LTRIM('xxabc', 'x') AS v", json!("abc")),
            ("SELECT RTRIM('abcxx', 'x') AS v", json!("abc")),
            ("SELECT REGEXP_CONTAINS('abc', '^a') AS v", json!(true)),
            ("SELECT REGEXP_INSTR('abc123', '[0-9]+') AS v", json!(4)),
            ("SELECT REGEXP_INSTR('éxéx', 'x', 2, 2) AS v", json!(4)),
            ("SELECT REGEXP_REPLACE('abc', 'b', 'X') AS v", json!("aXc")),
            ("SELECT EDIT_DISTANCE('cat', 'cut') AS v", json!(1)),
            ("SELECT BIT_COUNT(7) AS v", json!(3)),
            ("SELECT TO_BASE32(b'hello') AS v", json!("NBSWY3DP")),
            (
                "SELECT NORMALIZE_AND_CASEFOLD('Straße') AS v",
                json!("strasse"),
            ),
            ("SELECT TO_CODE_POINTS('Aé') AS v", json!([65, 233])),
            ("SELECT CODE_POINTS_TO_STRING([65, 233]) AS v", json!("Aé")),
            (
                "SELECT SAFE_CONVERT_BYTES_TO_STRING(b'abc') AS v",
                json!("abc"),
            ),
        ] {
            let result = super::super::resolved_query(&engine, None, sql, &json!({}));
            assert_eq!(result.rows[0]["v"], value, "{sql}");
            let expression = sql
                .strip_prefix("SELECT ")
                .unwrap()
                .strip_suffix(" AS v")
                .unwrap();
            let fallback = format!(
                "SELECT {}{expression}{} AS v",
                "(".repeat(33),
                ")".repeat(33)
            );
            assert!(super::super::try_prepare(&engine, "p", None, &fallback, &json!({})).is_none());
            let result = engine
                .query("p", &fallback, &json!({}))
                .unwrap_or_else(|e| panic!("{fallback}: {e}"));
            assert_eq!(result.rows[0]["v"], value, "{fallback}");
        }
        for sql in [
            "SELECT SAFE.LEFT('abc', -1) AS v",
            "SELECT SAFE.CHR(-1) AS v",
        ] {
            let result = engine.query("p", sql, &json!({})).unwrap();
            assert_eq!(result.rows[0]["v"], json!(null), "{sql}");
        }
        let unsupported_option = "SELECT TO_JSON(1, stringify_wide_numbers => TRUE)";
        assert!(
            super::super::try_prepare(&engine, "p", None, unsupported_option, &json!({})).is_none()
        );
        for sql in [
            "SELECT BIT_COUNT('not an integer')",
            "SELECT REGEXP_INSTR('a')",
            "SELECT [1,2][ORDINAL(0)]",
        ] {
            assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
        }
    }
}
