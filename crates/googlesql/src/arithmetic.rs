use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Int,
    Big,
}
struct Expr {
    sql: String,
    kind: Kind,
}
struct Parser<'a> {
    s: &'a str,
    i: usize,
    depth: usize,
    ops: usize,
}
impl Parser<'_> {
    fn whitespace(&mut self) {
        while self
            .s
            .as_bytes()
            .get(self.i)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.i += 1;
        }
    }
    fn expr(&mut self, min: u8) -> Option<Expr> {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let mut a = self.primary()?;
        loop {
            self.whitespace();
            let Some(&op) = self.s.as_bytes().get(self.i) else {
                break;
            };
            let op = op as char;
            let prec = match op {
                '+' | '-' => 1,
                '*' | '/' => 2,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.i += 1;
            self.ops += 1;
            if self.ops > 64 {
                return None;
            }
            let b = self.expr(prec + 1)?;
            let kind = if a.kind == Kind::Big || b.kind == Kind::Big {
                Kind::Big
            } else {
                Kind::Int
            };
            let sql = if kind == Kind::Big {
                let operand = |e: Expr| {
                    if e.kind == Kind::Big {
                        format!("({}).__bq_bignumeric", e.sql)
                    } else {
                        format!("CAST({} AS VARCHAR)", e.sql)
                    }
                };
                let op = match op {
                    '+' => "add",
                    '-' => "subtract",
                    '*' => "multiply",
                    '/' => "divide",
                    _ => unreachable!(),
                };
                format!("bq_big_arithmetic({}, {}, '{op}')", operand(a), operand(b))
            } else if op == '/' {
                return None;
            } else {
                format!("main.\"{op}\"({}, {})", a.sql, b.sql)
            };
            a = Expr { sql, kind };
        }
        self.depth -= 1;
        Some(a)
    }
    fn primary(&mut self) -> Option<Expr> {
        self.whitespace();
        let start = self.i;
        if self.s[start..].starts_with("CAST(? AS STRUCT(__bq_bignumeric VARCHAR))") {
            self.i += "CAST(? AS STRUCT(__bq_bignumeric VARCHAR))".len();
            return Some(Expr {
                sql: self.s[start..self.i].to_string(),
                kind: Kind::Big,
            });
        }
        if let Some(rest) = self.s[start..].strip_prefix("CAST(")
            && let Some((n, _)) = rest.split_once(" AS BIGINT)")
            && (n == "?" || n.parse::<i64>().is_ok())
        {
            self.i += "CAST( AS BIGINT)".len() + n.len();
            return Some(Expr {
                sql: self.s[start..self.i].to_string(),
                kind: Kind::Int,
            });
        }
        if self.s[start..].starts_with("bq_internal.\"big_cast\"(") {
            let mut depth = 0usize;
            let mut quoted = false;
            let mut end = None;
            for (offset, c) in self.s[start..]
                .char_indices()
                .skip("bq_internal.\"big_cast\"".len())
            {
                if c == '\'' {
                    quoted = !quoted;
                }
                if !quoted {
                    if c == '(' {
                        depth += 1;
                    }
                    if c == ')' {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(start + offset + 1);
                            break;
                        }
                    }
                }
            }
            self.i = end?;
            return Some(Expr {
                sql: self.s[start..self.i].to_string(),
                kind: Kind::Big,
            });
        }
        if self.s.as_bytes().get(start) == Some(&b'(') {
            self.i += 1;
            let e = self.expr(0)?;
            self.whitespace();
            if self.s.as_bytes().get(self.i) != Some(&b')') {
                return None;
            }
            self.i += 1;
            return Some(e);
        }
        let bytes = self.s.as_bytes();
        if matches!(bytes.get(self.i), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let before = self.i;
        while bytes.get(self.i).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
        }
        if self.i == before {
            return None;
        }
        if matches!(bytes.get(self.i), Some(b'.' | b'e' | b'E')) {
            return None;
        }
        Some(Expr {
            sql: self.s[start..self.i].to_string(),
            kind: Kind::Int,
        })
    }
}

pub(super) fn aggregate_expression(expr: &str) -> Option<String> {
    if expr.len() > 65536 {
        return None;
    }
    let (expr, alias) = super::clause(expr, "AS").map_or((expr, None), |(a, b)| (a, Some(b)));
    let chars: Vec<char> = expr.chars().collect();
    let mut values = Vec::new();
    let mut operators = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        let start = i;
        while let Some(c) = chars.get(i) {
            if *c == '"' || *c == '`' {
                i = super::skip_quoted(&chars, i)?;
            } else if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '?') {
                i += 1;
            } else {
                break;
            }
        }
        if i == start {
            return None;
        }
        if chars.get(i) == Some(&'(') {
            i = super::function_args(&chars, i).ok()?.1;
        }
        values.push(chars[start..i].iter().collect::<String>());
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        if i == chars.len() {
            break;
        }
        if !matches!(chars[i], '+' | '-' | '*' | '/') {
            return None;
        }
        operators.push(chars[i]);
        i += 1;
    }
    if operators.is_empty()
        || values.len() != operators.len() + 1
        || !values.iter().any(|v| {
            let value = v.to_ascii_uppercase();
            [
                "BIG_SUM",
                "BIG_AVG",
                "BIG_MIN",
                "BIG_MAX",
                "STDDEV_SAMP",
                "VARIANCE_POP",
                "CORR",
                "APPROX_COUNT_DISTINCT",
                "APPROX_QUANTILES",
                "GROUPING(",
            ]
            .iter()
            .any(|name| value.contains(name))
        })
    {
        return None;
    }
    if values.len() == 2 {
        for quantile_index in 0..2 {
            let value = &values[quantile_index];
            for prefix in [
                "bq_internal.`array_offset`",
                "bq_internal.`array_ordinal`",
                "bq_internal.`array_safe_offset`",
                "bq_internal.`array_safe_ordinal`",
            ] {
                if !value
                    .strip_prefix(prefix)
                    .is_some_and(|suffix| suffix.starts_with('('))
                {
                    continue;
                }
                let chars: Vec<_> = value.chars().collect();
                let (args, _) = super::function_args(&chars, prefix.len()).ok()?;
                let [array, index] = args.as_slice() else {
                    continue;
                };
                let qprefix = "bq_internal.`approx_quantiles`";
                if !array.starts_with(&format!("{qprefix}(")) {
                    continue;
                }
                let chars: Vec<_> = array.chars().collect();
                let (args, _) = super::function_args(&chars, qprefix.len()).ok()?;
                let [aggregate, n] = args.as_slice() else {
                    continue;
                };
                let other = &values[1 - quantile_index];
                let q =
                    format!("{prefix}(bq_internal.`approx_quantiles`(bq_values.v0, {n}), {index})");
                let (left, right) = if quantile_index == 0 {
                    (q.as_str(), "bq_values.v1")
                } else {
                    ("bq_values.v1", q.as_str())
                };
                let result = format!(
                    "list_transform([struct_pack(v0 := {aggregate}, v1 := {other})], lambda bq_values: {left} {} {right})[1]",
                    operators[0]
                );
                return Some(if let Some(alias) = alias {
                    format!("{result} AS {alias}")
                } else {
                    result
                });
            }
        }
    }
    let fields = values
        .iter()
        .enumerate()
        .map(|(i, v)| format!("v{i} := {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let approximate = values
        .iter()
        .any(|v| v.to_ascii_uppercase().starts_with("APPROX_COUNT_DISTINCT("));
    let grouping = values
        .iter()
        .any(|v| v.to_ascii_uppercase().contains("GROUPING("));
    if approximate
        && values.iter().any(|v| {
            let v = v.to_ascii_uppercase();
            !v.starts_with("APPROX_COUNT_DISTINCT(")
                && !(v.starts_with("CAST(")
                    && (v.ends_with(" AS BIGINT)") || v.ends_with(" AS DOUBLE)")))
        })
    {
        return None;
    }
    let float = values.iter().any(|v| {
        let v = v.to_ascii_uppercase();
        v.starts_with("STDDEV_SAMP(")
            || v.contains("VARIANCE_POP")
            || v.starts_with("CORR(")
            || (approximate && v.ends_with(" AS DOUBLE)"))
    }) || (approximate && operators.contains(&'/'));
    let integer_grouping = grouping
        && values.iter().all(|value| {
            let value = value.to_ascii_uppercase();
            value.contains("GROUPING(") || value.ends_with(" AS BIGINT)")
        });
    let integer = (approximate || integer_grouping) && !float;
    let operand = |i| {
        if float {
            format!("CAST(bq_values.v{i} AS DOUBLE)")
        } else if integer {
            format!("CAST(bq_values.v{i} AS BIGINT)")
        } else {
            format!("bq_values.v{i}")
        }
    };
    let mut body = operand(0);
    for (i, op) in operators.iter().enumerate() {
        body.push_str(&format!(" {op} {}", operand(i + 1)));
    }
    let mut result =
        format!("list_transform([struct_pack({fields})], lambda bq_values: {body})[1]");
    if float {
        result = format!("CAST({result} AS DOUBLE)");
    } else if integer {
        result = format!("CAST({result} AS BIGINT)");
    }
    if let Some(alias) = alias {
        result.push_str(&format!(" AS {alias}"));
    }
    Some(result)
}

fn rewrite_aggregate_arithmetic(sql: &str) -> Option<String> {
    if !sql.contains("big_")
        && ![
            "STDDEV_SAMP",
            "CORR",
            "APPROX_COUNT_DISTINCT",
            "approx_quantiles",
            "GROUPING(",
        ]
        .iter()
        .any(|name| sql.contains(name))
    {
        return None;
    }
    let (prefix, select) = super::clause(sql, "SELECT")?;
    let (projection, from) = super::clause(select, "FROM")?;
    let wrapped = format!("({projection})");
    let chars: Vec<char> = wrapped.chars().collect();
    let (items, _) = super::function_args(&chars, 0).ok()?;
    let mut changed = false;
    let items = items
        .iter()
        .map(|item| {
            if let Some(rewritten) = aggregate_expression(item) {
                changed = true;
                rewritten
            } else {
                item.clone()
            }
        })
        .collect::<Vec<_>>();
    changed.then(|| {
        let separator = if prefix.is_empty() { "" } else { "\n" };
        format!("{prefix}{separator}SELECT {} FROM {from}", items.join(", "))
    })
}

pub(crate) fn rewrite(sql: String) -> String {
    if let Some(rewritten) = rewrite_aggregate_arithmetic(&sql) {
        return rewritten;
    }
    if !sql.contains("__bq_bignumeric") && !sql.contains("big_cast") {
        return sql;
    }
    if !sql
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("SELECT "))
    {
        return sql;
    }
    let rest = &sql[7..];
    if rest.len() > 8192 {
        return sql;
    }
    let mut p = Parser {
        s: rest,
        i: 0,
        depth: 0,
        ops: 0,
    };
    let Some(expr) = p.expr(0) else {
        return sql;
    };
    if expr.kind != Kind::Big {
        return sql;
    }
    p.whitespace();
    let tail = &rest[p.i..];
    if !tail.is_empty()
        && !tail
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("AS "))
        && tail != ";"
    {
        return sql;
    }
    if tail.is_empty() {
        format!("SELECT {}", expr.sql)
    } else {
        format!("SELECT {} {tail}", expr.sql)
    }
}

#[cfg(test)]
mod tests {
    use super::rewrite;
    #[test]
    fn leaves_expressions_beyond_limits_unchanged() {
        let value = "CAST(? AS STRUCT(__bq_bignumeric VARCHAR))";
        let many_ops = alloc::format!("SELECT {value}{}", " + 1".repeat(65));
        let deep = alloc::format!("SELECT {}{value}{}", "(".repeat(65), ")".repeat(65));
        let long = alloc::format!("SELECT {value}{}", " ".repeat(8193));
        for sql in [many_ops, deep, long] {
            assert_eq!(rewrite(sql.clone()), sql);
        }
        assert!(rewrite(alloc::format!("select ({value} + 1) as x")).contains("bq_big_arithmetic"));
    }

    #[test]
    fn rewrites_known_decimal_and_leaves_other_queries_alone() {
        let (translated, _) = crate::translate_typed("p", None, "SELECT (@n * 2 + 1) / 3", &|_| {
            Ok(Some("STRUCT(__bq_bignumeric VARCHAR)".into()))
        })
        .unwrap();
        assert_eq!(translated.matches("bq_big_arithmetic").count(), 3);
        let literal =
            "SELECT (bq_internal.\"big_cast\"('1.25', false, false, false) * 2 + 1) / 3 AS value";
        assert!(rewrite(literal.into()).contains("bq_big_arithmetic"));
        for sql in [
            "SELECT (a + 1) / 2",
            "SELECT 1 + 2",
            "SELECT (CAST(? AS STRUCT(__bq_bignumeric VARCHAR)) + 1e2)",
        ] {
            assert_eq!(rewrite(sql.into()), sql);
        }
    }
}
