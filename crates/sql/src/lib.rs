#![no_std]
extern crate alloc;
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
pub fn ns(p: &str, d: &str) -> String {
    fn hex(s: &str) -> String {
        s.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }
    format!("bq_{}_{}", hex(p), hex(d))
}
pub fn tbl(p: &str, d: &str, t: &str) -> String {
    format!("{}.{}", ident(&ns(p, d)), ident(t))
}
#[derive(Debug, PartialEq, Eq)]
pub enum Parameter {
    Named(String),
    Positional(usize),
}
pub fn translate(
    project: &str,
    default: Option<&str>,
    sql: &str,
) -> Result<(String, Vec<Parameter>), &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut params = Vec::new();
    let mut i = 0;
    let mut table = false;
    let mut ctes: Vec<String> = Vec::new();
    let mut cte_next = false;
    let mut cte_depth = None;
    let mut depth = 0usize;
    let mut positional = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '-' && chars.get(i + 1) == Some(&'-') || c == '#' {
            while i < chars.len() {
                let ch = chars[i];
                out.push(ch);
                i += 1;
                if ch == '\n' {
                    break;
                }
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            out.push_str("/*");
            i += 2;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    out.push_str("*/");
                    i += 2;
                    closed = true;
                    break;
                }
                out.push(chars[i]);
                i += 1;
            }
            if !closed {
                return Err("unterminated comment");
            }
            continue;
        }
        if c == '\'' || c == '"' || c == '`' {
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                i += 1;
                if ch == c {
                    if chars.get(i) == Some(&c) {
                        value.push(ch);
                        value.push(ch);
                        i += 1;
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    value.push(ch);
                    if ch == '\\' && i < chars.len() {
                        value.push(chars[i]);
                        i += 1;
                    }
                }
            }
            if !closed {
                return Err("unterminated quoted string or identifier");
            }
            if c == '`' {
                if table {
                    out.push_str(&table_name(project, default, &value, &ctes));
                } else {
                    out.push_str(&ident(&value));
                }
            } else {
                out.push(c);
                out.push_str(&value);
                out.push(c);
            }
            table = false;
            continue;
        }
        if c == '@' || c == '?' {
            i += 1;
            if c == '@' {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                if start == i {
                    return Err("invalid named parameter");
                }
                params.push(Parameter::Named(chars[start..i].iter().collect()));
            } else {
                params.push(Parameter::Positional(positional));
                positional += 1;
            }
            out.push('?');
            table = false;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric()
                    || chars[i] == '_'
                    || chars[i] == '.'
                    || (table && chars[i] == '-'))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let upper = word.to_ascii_uppercase();
            if cte_next {
                let mut j = i;
                while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                if chars.get(j).is_some_and(|c| *c == 'A' || *c == 'a')
                    && chars.get(j + 1).is_some_and(|c| *c == 'S' || *c == 's')
                {
                    ctes.push(word.clone());
                }
                cte_next = false;
            }
            if table {
                if chars.get(i) == Some(&'(') {
                    out.push_str(&word);
                } else {
                    out.push_str(&table_name(project, default, &word, &ctes));
                }
                table = false;
            } else {
                match upper.as_str() {
                    "INT64" => out.push_str("BIGINT"),
                    "FLOAT64" => out.push_str("DOUBLE"),
                    "SAFE_CAST" => out.push_str("TRY_CAST"),
                    _ => out.push_str(&word),
                };
                table = matches!(
                    upper.as_str(),
                    "FROM" | "JOIN" | "UPDATE" | "INTO" | "TABLE"
                );
                if upper == "WITH" {
                    cte_next = true;
                    cte_depth = Some(depth);
                } else if upper == "SELECT" && cte_depth == Some(depth) {
                    cte_depth = None;
                }
            }
            continue;
        }
        out.push(c);
        i += 1;
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth = depth.saturating_sub(1);
        }
        if c == ',' && cte_depth == Some(depth) {
            cte_next = true;
        }
        if !c.is_whitespace() {
            table = false;
        }
    }
    Ok((out, params))
}
fn table_name(project: &str, default: Option<&str>, name: &str, ctes: &[String]) -> String {
    let parts: Vec<_> = name.split('.').collect();
    match parts.as_slice() {
        [p, d, t] => tbl(p, d, t),
        [d, t] => tbl(project, d, t),
        [t] if default.is_some() && !ctes.iter().any(|c| c.eq_ignore_ascii_case(t)) => {
            tbl(project, default.unwrap(), t)
        }
        [t] => ident(t),
        _ => name.to_string(),
    }
}
