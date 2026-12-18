use crate::lexer::{function_args, skip_comment, skip_quoted};
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

#[derive(Clone)]
pub(super) struct Token {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) depth: usize,
    pub(super) word: String,
}
struct Relation {
    sql: String,
    columns: Vec<String>,
}
struct Op {
    start: usize,
    end: usize,
    mode: String,
    kind: String,
    quantifier: String,
    names: Option<Vec<String>>,
    corresponding: bool,
}

pub(super) fn tokens(chars: &[char]) -> Result<Vec<Token>, &'static str> {
    crate::cancellation::check()?;
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = skip_comment(chars, i)? {
            i = end;
        } else if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            out.push(Token {
                start,
                end: i,
                depth,
                word: chars[start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_uppercase(),
            });
        } else {
            match chars[i] {
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
            i += 1;
        }
    }
    Ok(out)
}
pub(super) fn gap(chars: &[char], a: &Token, b: &Token) -> bool {
    let mut i = a.end;
    while i < b.start {
        if chars[i].is_whitespace() {
            i += 1;
        } else if let Ok(Some(end)) = skip_comment(chars, i) {
            if end > b.start {
                return false;
            }
            i = end;
        } else {
            return false;
        }
    }
    true
}

pub(super) fn skip_trivia(chars: &[char], mut cursor: usize) -> Result<usize, &'static str> {
    while cursor < chars.len() {
        if chars[cursor].is_whitespace() {
            cursor += 1;
        } else if let Some(end) = skip_comment(chars, cursor)? {
            cursor = end;
        } else {
            break;
        }
    }
    Ok(cursor)
}
fn identifier(value: &str) -> Option<String> {
    let v = value.trim();
    let quoted = v.starts_with('`') && v.ends_with('`');
    let v = v
        .strip_prefix('`')
        .and_then(|s| s.strip_suffix('`'))
        .unwrap_or(v);
    if v.is_empty()
        || (!quoted
            && !v
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_'))
        || (!quoted
            && ["NULL", "TRUE", "FALSE"]
                .iter()
                .any(|word| v.eq_ignore_ascii_case(word)))
        || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    Some(v.to_string())
}
fn columns(sql: &str) -> Result<Option<Vec<String>>, &'static str> {
    let chars: Vec<char> = sql.trim().chars().collect();
    let words = tokens(&chars)?;
    let Some(first) = words.first() else {
        return Ok(None);
    };
    if first.depth != 0 || first.word != "SELECT" {
        return Ok(None);
    }
    let mut start = first.end;
    if words
        .get(1)
        .is_some_and(|w| w.depth == 0 && matches!(w.word.as_str(), "ALL" | "DISTINCT"))
    {
        start = words[1].end;
    }
    let end = words
        .iter()
        .find(|w| {
            w.depth == 0
                && w.start >= start
                && matches!(
                    w.word.as_str(),
                    "FROM"
                        | "WHERE"
                        | "GROUP"
                        | "HAVING"
                        | "QUALIFY"
                        | "ORDER"
                        | "LIMIT"
                        | "WINDOW"
                )
        })
        .map_or(chars.len(), |w| w.start);
    let projection: String = chars[start..end].iter().collect();
    let wrapper: Vec<char> = format!("({projection})").chars().collect();
    let (fields, _) = function_args(&wrapper, 0)?;
    if fields.is_empty() {
        return Ok(None);
    }
    if fields.len() == 1 && fields[0].trim() == "*" {
        let Some(from) = words
            .iter()
            .find(|w| w.depth == 0 && w.start >= end && w.word == "FROM")
        else {
            return Ok(None);
        };
        if words.iter().any(|w| {
            w.depth == 0 && w.start > from.start && matches!(w.word.as_str(), "JOIN" | "UNNEST")
        }) {
            return Ok(None);
        }
        let mut open = from.end;
        while chars.get(open).is_some_and(|c| c.is_whitespace()) {
            open += 1;
        }
        if chars.get(open) != Some(&'(') {
            return Ok(None);
        }
        let (_, close) = function_args(&chars, open)?;
        let inner: String = chars[open + 1..close - 1].iter().collect();
        return Ok(parse(&inner, 1)?.map(|r| r.columns));
    }
    let mut names: Vec<String> = Vec::new();
    for field in fields {
        let fchars: Vec<char> = field.chars().collect();
        let ftokens = tokens(&fchars)?;
        let name = if let Some(as_token) = ftokens
            .iter()
            .rev()
            .find(|t| t.depth == 0 && t.word == "AS")
        {
            identifier(&fchars[as_token.end..].iter().collect::<String>())
        } else {
            let field = field.trim();
            if !field.chars().any(char::is_whitespace) {
                identifier(field.rsplit('.').next().unwrap_or(field))
            } else if let Some(last) = ftokens.iter().rev().find(|t| t.depth == 0) {
                let suffix: String = fchars[last.end..].iter().collect();
                let prefix: String = fchars[..last.start].iter().collect();
                let prefix = prefix.trim_end();
                if suffix.trim().is_empty()
                    && !prefix.is_empty()
                    && fchars
                        .get(last.start.wrapping_sub(1))
                        .is_some_and(|c| c.is_whitespace())
                    && !prefix.ends_with([
                        '+', '-', '*', '/', '%', '=', '<', '>', '|', '&', '^', '.', ',',
                    ])
                {
                    identifier(&fchars[last.start..last.end].iter().collect::<String>())
                } else {
                    None
                }
            } else {
                None
            }
        };
        if name.is_none() && field.trim() == "*" {
            return Ok(None);
        }
        names.push(name.unwrap_or_default());
    }
    Ok(Some(names))
}
fn operators(chars: &[char]) -> Result<Vec<Op>, &'static str> {
    let words = tokens(chars)?;
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let t = &words[i];
        if t.depth != 0 || !matches!(t.word.as_str(), "UNION" | "INTERSECT" | "EXCEPT") {
            i += 1;
            continue;
        }
        let Some(q) = words.get(i + 1).filter(|q| {
            q.depth == 0 && gap(chars, t, q) && matches!(q.word.as_str(), "ALL" | "DISTINCT")
        }) else {
            i += 1;
            continue;
        };
        let before = i.checked_sub(1).and_then(|j| words.get(j));
        let mode_word = before
            .filter(|p| {
                p.depth == 0
                    && gap(chars, p, t)
                    && matches!(p.word.as_str(), "FULL" | "LEFT" | "INNER" | "STRICT")
            })
            .or_else(|| {
                let outer =
                    before.filter(|p| p.depth == 0 && p.word == "OUTER" && gap(chars, p, t))?;
                i.checked_sub(2).and_then(|j| words.get(j)).filter(|p| {
                    p.depth == 0
                        && matches!(p.word.as_str(), "FULL" | "LEFT")
                        && gap(chars, p, outer)
                })
            });
        let start = mode_word.map_or(t.start, |p| p.start);
        let mut end = q.end;
        let mut mode = mode_word.map_or("".to_string(), |p| p.word.clone());
        let mut corresponding = false;
        let mut names = None;
        let mut next_index = i + 2;
        let mut previous = q;
        if let Some(after) = words.get(next_index).filter(|w| {
            w.depth == 0
                && gap(chars, q, w)
                && matches!(w.word.as_str(), "STRICT" | "INNER" | "LEFT" | "FULL")
        }) {
            if !mode.is_empty() {
                return Err("duplicate set operation mode");
            }
            mode = after.word.clone();
            previous = after;
            next_index += 1;
        }
        if let Some(next) = words
            .get(next_index)
            .filter(|w| w.depth == 0 && gap(chars, previous, w))
        {
            if next.word == "CORRESPONDING" {
                corresponding = true;
                end = next.end;
                if let Some(by) = words
                    .get(next_index + 1)
                    .filter(|w| w.depth == 0 && w.word == "BY" && gap(chars, next, w))
                {
                    let mut open = by.end;
                    while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                        open += 1;
                    }
                    if chars.get(open) != Some(&'(') {
                        return Ok(Vec::new());
                    }
                    let (fields, close) = function_args(chars, open)?;
                    let mut parsed: Vec<String> = Vec::new();
                    for f in fields {
                        let Some(name) = identifier(&f) else {
                            return Ok(Vec::new());
                        };
                        if parsed.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                            return Err("duplicate CORRESPONDING column");
                        }
                        parsed.push(name);
                    }
                    if parsed.is_empty() {
                        return Err("empty CORRESPONDING column list");
                    }
                    names = Some(parsed);
                    end = close;
                }
            } else if next.word == "BY"
                && let Some(name) = words
                    .get(next_index + 1)
                    .filter(|w| w.depth == 0 && w.word == "NAME" && gap(chars, next, w))
            {
                corresponding = true;
                end = name.end;
                if mode.is_empty() {
                    mode = "STRICT".into();
                }
                if let Some(on) = words
                    .get(next_index + 2)
                    .filter(|w| w.depth == 0 && w.word == "ON" && gap(chars, name, w))
                {
                    let mut open = on.end;
                    while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                        open += 1;
                    }
                    if chars.get(open) != Some(&'(') {
                        return Ok(Vec::new());
                    }
                    let (fields, close) = function_args(chars, open)?;
                    let mut parsed: Vec<String> = Vec::new();
                    for f in fields {
                        let Some(name) = identifier(&f) else {
                            return Ok(Vec::new());
                        };
                        if parsed.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                            return Err("duplicate BY NAME column");
                        }
                        parsed.push(name);
                    }
                    if parsed.is_empty() {
                        return Err("empty BY NAME column list");
                    }
                    names = Some(parsed);
                    end = close;
                }
            }
        }
        out.push(Op {
            start,
            end,
            mode,
            kind: t.word.clone(),
            quantifier: q.word.clone(),
            names,
            corresponding,
        });
        i += 2;
    }
    Ok(out)
}
fn quote(name: &str) -> String {
    format!("`{name}`")
}
fn lookup<'a>(columns: &'a [String], name: &str) -> Option<&'a String> {
    if name.is_empty() {
        return None;
    }
    columns.iter().find(|v| v.eq_ignore_ascii_case(name))
}
fn project(relation: &Relation, names: &[String], pad: bool) -> Option<String> {
    let mut fields = Vec::new();
    for name in names {
        if let Some(source) = lookup(&relation.columns, name) {
            fields.push(format!("{} AS {}", quote(source), quote(name)));
        } else if pad {
            fields.push(format!("NULL AS {}", quote(name)));
        } else {
            return None;
        }
    }
    Some(format!(
        "SELECT {} FROM ({}) AS __bq_set_input",
        fields.join(", "),
        relation.sql
    ))
}
fn combine(left: Relation, right: Relation, op: &Op) -> Result<Option<Relation>, &'static str> {
    if !op.corresponding {
        if left.columns.len() != right.columns.len() {
            return Ok(None);
        }
        return Ok(Some(Relation {
            sql: format!(
                "({}) {} {} ({})",
                left.sql, op.kind, op.quantifier, right.sql
            ),
            columns: left.columns,
        }));
    }
    let mode = if op.mode.is_empty() {
        "INNER"
    } else {
        &op.mode
    };
    let names = if let Some(names) = &op.names {
        names.clone()
    } else {
        match mode {
            "INNER" => left
                .columns
                .iter()
                .filter(|n| lookup(&right.columns, n).is_some())
                .cloned()
                .collect(),
            "LEFT" => left
                .columns
                .iter()
                .filter(|n| !n.is_empty())
                .cloned()
                .collect(),
            "STRICT" => left.columns.clone(),
            "FULL" => {
                let mut names: Vec<String> = left
                    .columns
                    .iter()
                    .filter(|n| !n.is_empty())
                    .cloned()
                    .collect();
                for n in &right.columns {
                    if !n.is_empty() && lookup(&names, n).is_none() {
                        names.push(n.clone());
                    }
                }
                names
            }
            _ => return Ok(None),
        }
    };
    if names.is_empty() {
        return Err("CORRESPONDING requires a common column");
    }
    if names.iter().any(|name| name.is_empty()) {
        return Err("CORRESPONDING requires named columns");
    }
    for name in &names {
        if left
            .columns
            .iter()
            .filter(|n| n.eq_ignore_ascii_case(name))
            .count()
            > 1
            || right
                .columns
                .iter()
                .filter(|n| n.eq_ignore_ascii_case(name))
                .count()
                > 1
        {
            return Err("ambiguous CORRESPONDING column");
        }
    }
    if names
        .iter()
        .any(|name| lookup(&left.columns, name).is_none() && lookup(&right.columns, name).is_none())
    {
        return Err("missing CORRESPONDING column");
    }
    if mode == "STRICT"
        && (left.columns.len() != right.columns.len()
            || left
                .columns
                .iter()
                .any(|n| lookup(&right.columns, n).is_none()))
    {
        return Err("BY NAME columns do not match");
    }
    let Some(a) = project(&left, &names, mode == "FULL") else {
        return Err("missing CORRESPONDING column");
    };
    let Some(b) = project(&right, &names, matches!(mode, "FULL" | "LEFT")) else {
        return Err("missing CORRESPONDING column");
    };
    Ok(Some(Relation {
        sql: format!("({a}) {} {} ({b})", op.kind, op.quantifier),
        columns: names,
    }))
}
fn parse(sql: &str, depth: usize) -> Result<Option<Relation>, &'static str> {
    if depth > 32 {
        return Ok(None);
    }
    let text = sql.trim().trim_end_matches(';').trim();
    let chars: Vec<char> = text.chars().collect();
    if chars.first() == Some(&'(')
        && let Ok((_, end)) = function_args(&chars, 0)
        && end == chars.len()
    {
        return parse(&chars[1..end - 1].iter().collect::<String>(), depth + 1);
    }
    let words = tokens(&chars)?;
    if words
        .first()
        .is_some_and(|word| word.depth == 0 && word.word == "WITH")
    {
        let mut cursor = words[0].end;
        loop {
            let Some(as_word) = words
                .iter()
                .find(|word| word.start >= cursor && word.depth == 0 && word.word == "AS")
            else {
                return Ok(None);
            };
            let open = skip_trivia(&chars, as_word.end)?;
            if chars.get(open) != Some(&'(') {
                return Ok(None);
            }
            let (_, end) = function_args(&chars, open)?;
            cursor = skip_trivia(&chars, end)?;
            if chars.get(cursor) != Some(&',') {
                break;
            }
            cursor += 1;
        }
        let prefix: String = chars[..cursor].iter().collect();
        let body: String = chars[cursor..].iter().collect();
        return Ok(parse(&body, depth + 1)?.map(|mut relation| {
            relation.sql = format!("{prefix}{}", relation.sql);
            relation
        }));
    }
    let ops = operators(&chars)?;
    if ops.is_empty() {
        return Ok(columns(text)?.map(|columns| Relation {
            sql: text.to_string(),
            columns,
        }));
    }
    if tokens(&chars)?
        .iter()
        .any(|w| w.depth == 0 && matches!(w.word.as_str(), "ORDER" | "LIMIT" | "OFFSET"))
    {
        return Ok(None);
    }
    let mut cursor = 0;
    let mut relation = None;
    for (index, op) in ops.iter().enumerate() {
        let arm: String = chars[cursor..op.start].iter().collect();
        let Some(arm) = parse(&arm, depth + 1)? else {
            return Ok(None);
        };
        relation = Some(if let Some(left) = relation {
            let Some(merged) = combine(left, arm, &ops[index - 1])? else {
                return Ok(None);
            };
            merged
        } else {
            arm
        });
        cursor = op.end;
    }
    let last: String = chars[cursor..].iter().collect();
    let Some(right) = parse(&last, depth + 1)? else {
        return Ok(None);
    };
    let Some(left) = relation else {
        return Ok(None);
    };
    combine(left, right, ops.last().unwrap())
}
fn has_set_by_name(sql: &str) -> Result<bool, &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let words = tokens(&chars)?;
    Ok(words.windows(4).any(|w| {
        matches!(w[0].word.as_str(), "UNION" | "INTERSECT" | "EXCEPT")
            && matches!(w[1].word.as_str(), "ALL" | "DISTINCT")
            && w[2].word == "BY"
            && w[3].word == "NAME"
            && w.iter().all(|t| t.depth == w[0].depth)
            && w.windows(2).all(|pair| gap(&chars, &pair[0], &pair[1]))
    }))
}

pub(super) fn rewrite(sql: &str) -> Result<alloc::borrow::Cow<'_, str>, &'static str> {
    rewrite_inner(sql, 0)
}

fn rewrite_inner(sql: &str, depth: usize) -> Result<alloc::borrow::Cow<'_, str>, &'static str> {
    crate::cancellation::check()?;
    if depth > 32 {
        return Err("set expression nesting limit exceeded");
    }
    let bytes = sql.as_bytes();
    let has_corresponding = bytes
        .windows(13)
        .any(|w| w.eq_ignore_ascii_case(b"CORRESPONDING"));
    let maybe_by_name = bytes.windows(2).any(|w| w.eq_ignore_ascii_case(b"BY"))
        && bytes.windows(4).any(|w| w.eq_ignore_ascii_case(b"NAME"));
    if !has_corresponding && !maybe_by_name {
        return Ok(alloc::borrow::Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut nested = String::new();
    let mut i = 0;
    let mut changed = false;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated quote")?;
            nested.extend(chars[i..end].iter());
            i = end;
        } else if let Some(end) = skip_comment(&chars, i)? {
            nested.extend(chars[i..end].iter());
            i = end;
        } else if chars[i] == '(' {
            let (_, end) = function_args(&chars, i)?;
            let inner: String = chars[i + 1..end - 1].iter().collect();
            let rewritten = rewrite_inner(&inner, depth + 1)?;
            changed |= rewritten.as_ref() != inner;
            nested.push('(');
            nested.push_str(&rewritten);
            nested.push(')');
            i = end;
        } else {
            nested.push(chars[i]);
            i += 1;
        }
    }
    let original = sql;
    let sql = if changed { nested.as_str() } else { original };
    let has_by_name = maybe_by_name && has_set_by_name(sql)?;
    if !has_corresponding && !has_by_name {
        return if changed {
            Ok(alloc::borrow::Cow::Owned(nested))
        } else {
            Ok(alloc::borrow::Cow::Borrowed(original))
        };
    }
    if let Some(relation) = parse(sql, 0)?
        && (!has_by_name || !has_set_by_name(&relation.sql)?)
    {
        return Ok(alloc::borrow::Cow::Owned(relation.sql));
    }
    match fallback(sql)? {
        Some(sql) => Ok(alloc::borrow::Cow::Owned(sql)),
        None if has_by_name => Err("BY NAME requires resolvable column names"),
        None if changed => Ok(alloc::borrow::Cow::Owned(nested)),
        None => Ok(alloc::borrow::Cow::Borrowed(original)),
    }
}

fn fallback(sql: &str) -> Result<Option<String>, &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let words = tokens(&chars)?;
    let adjacent = |a: &Token, b: &Token| gap(&chars, a, b);
    if words
        .first()
        .is_some_and(|w| w.word == "SELECT" && w.depth == 0)
        && words
            .iter()
            .filter(|w| w.depth == 0 && matches!(w.word.as_str(), "UNION" | "INTERSECT" | "EXCEPT"))
            .count()
            == 1
        && !words
            .iter()
            .any(|w| w.depth == 0 && matches!(w.word.as_str(), "ORDER" | "LIMIT" | "OFFSET"))
    {
        for index in 0..words.len().saturating_sub(4) {
            let w = &words[index..];
            if w[0].depth != 0
                || w[0].word != "FULL"
                || w[1].word != "UNION"
                || !matches!(w[2].word.as_str(), "ALL" | "DISTINCT")
                || !w[..5].windows(2).all(|pair| adjacent(&pair[0], &pair[1]))
            {
                continue;
            }
            let end_word = if w[3].word == "CORRESPONDING" && w[4].word == "BY" {
                4
            } else if w[3].word == "BY"
                && w[4].word == "NAME"
                && w.get(5)
                    .is_some_and(|next| next.word == "ON" && adjacent(&w[4], next))
            {
                5
            } else {
                continue;
            };
            let mut open = w[end_word].end;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if chars.get(open) != Some(&'(') {
                continue;
            }
            let (fields, end) = function_args(&chars, open)?;
            if fields.is_empty() {
                return Err("empty CORRESPONDING column list");
            }
            let mut names = Vec::new();
            for field in &fields {
                let field = field.trim();
                let name = field
                    .strip_prefix('`')
                    .and_then(|v| v.strip_suffix('`'))
                    .unwrap_or(field);
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return Err("invalid CORRESPONDING column name");
                }
                if names.iter().any(|v: &String| v.eq_ignore_ascii_case(name)) {
                    return Err("duplicate CORRESPONDING column name");
                }
                names.push(name.to_string());
            }
            let prefix: String = chars[..w[0].start].iter().collect();
            let suffix: String = chars[end..].iter().collect();
            let suffix = suffix.trim().trim_end_matches(';').trim_end();
            let projection = names
                .iter()
                .map(|n| alloc::format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let distinct = if w[2].word == "DISTINCT" {
                "DISTINCT "
            } else {
                ""
            };
            return Ok(Some(alloc::format!(
                "SELECT {distinct}{projection} FROM ({prefix} UNION ALL BY NAME {suffix}) AS __bq_corresponding"
            )));
        }
    }
    let mut output = String::new();
    let mut cursor = 0;
    let mut index = 0;
    while index + 3 < words.len() {
        let w = &words[index..];
        if w[0].word == "FULL"
            && w[1].word == "UNION"
            && matches!(w[2].word.as_str(), "ALL" | "DISTINCT")
            && adjacent(&w[0], &w[1])
            && adjacent(&w[1], &w[2])
            && adjacent(&w[2], &w[3])
        {
            let modifier_end = if w[3].word == "CORRESPONDING" {
                if w.get(4)
                    .is_some_and(|next| next.word == "BY" && adjacent(&w[3], next))
                {
                    None
                } else {
                    Some(3)
                }
            } else if w[3].word == "BY"
                && w.get(4)
                    .is_some_and(|next| next.word == "NAME" && adjacent(&w[3], next))
            {
                if w.get(5)
                    .is_some_and(|next| next.word == "ON" && adjacent(&w[4], next))
                {
                    None
                } else {
                    Some(4)
                }
            } else {
                None
            };
            if let Some(last) = modifier_end {
                output.extend(chars[cursor..w[0].start].iter());
                output.push_str(if w[2].word == "ALL" {
                    "UNION ALL BY NAME"
                } else {
                    "UNION BY NAME"
                });
                cursor = w[last].end;
                index += last + 1;
                continue;
            }
        }
        index += 1;
    }
    if cursor == 0 {
        return Ok(None);
    }
    output.extend(chars[cursor..].iter());
    Ok(Some(output))
}
