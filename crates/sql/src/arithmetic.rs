use alloc::{
    format,
    string::{String, ToString},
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
        let text = "CAST(? AS BIGINT)";
        if self.s[start..].starts_with(text) {
            self.i += text.len();
            return Some(Expr {
                sql: text.to_string(),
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

pub(crate) fn rewrite(sql: String) -> String {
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
