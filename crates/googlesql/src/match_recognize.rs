use crate::lexer::{function_args, parenthesis_end, skip_comment, skip_quoted};
use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn args(s: &str) -> Result<Vec<String>, &'static str> {
    let chars: Vec<char> = format!("({s})").chars().collect();
    Ok(function_args(&chars, 0)?.0)
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn wrap(spec: &str) -> Result<(String, String), &'static str> {
    let spec = spec.trim();
    let chars: Vec<char> = spec.chars().collect();
    if chars.first() != Some(&'(') || parenthesis_end(&chars, 0)? != chars.len() {
        return Err("invalid MATCH_RECOGNIZE");
    }
    let inner: String = chars[1..chars.len() - 1].iter().collect();
    if inner.to_ascii_lowercase().contains("__bq_mr_") {
        return Err("reserved MATCH_RECOGNIZE name");
    }
    let (head, define) =
        super::clause(&inner, "DEFINE").ok_or("MATCH_RECOGNIZE requires DEFINE")?;
    let (head, pattern) =
        super::clause(head, "PATTERN").ok_or("MATCH_RECOGNIZE requires PATTERN")?;
    let pattern = pattern.trim();
    if !pattern.starts_with('(') || !pattern.ends_with(')') {
        return Err("invalid MATCH_RECOGNIZE pattern");
    }
    let symbols: Vec<&str> = pattern[1..pattern.len() - 1].split_whitespace().collect();
    if symbols.is_empty() || symbols.len() > 2 || !symbols.iter().all(|s| identifier(s)) {
        return Err("unsupported MATCH_RECOGNIZE pattern");
    }
    let mut predicates = Vec::new();
    for sym in &symbols {
        let mut found = None;
        for definition in args(define)? {
            let (name, expr) = super::clause(definition.trim(), "AS")
                .ok_or("invalid MATCH_RECOGNIZE definition")?;
            if !identifier(name) || expr.is_empty() {
                return Err("invalid MATCH_RECOGNIZE definition");
            }
            if name.eq_ignore_ascii_case(sym) {
                if found.is_some() {
                    return Err("duplicate MATCH_RECOGNIZE definition");
                }
                found = Some(expr.to_string());
            }
        }
        predicates.push(found.ok_or("missing MATCH_RECOGNIZE definition")?);
    }
    if args(define)?.len() != symbols.len()
        || (symbols.len() == 2 && symbols[0].eq_ignore_ascii_case(symbols[1]))
    {
        return Err("unsupported MATCH_RECOGNIZE definitions");
    }
    let (head, measures) =
        super::clause(head, "MEASURES").ok_or("MATCH_RECOGNIZE requires MEASURES")?;
    let (measures, skip) =
        super::clause(measures, "AFTER MATCH SKIP").unwrap_or((measures, "PAST LAST ROW"));
    let overlap = if skip.eq_ignore_ascii_case("TO NEXT ROW") {
        true
    } else if skip.eq_ignore_ascii_case("PAST LAST ROW") {
        false
    } else {
        return Err("unsupported MATCH_RECOGNIZE skip");
    };
    let (partition, order) =
        super::clause(head, "ORDER BY").ok_or("MATCH_RECOGNIZE requires ORDER BY")?;
    if order.is_empty() {
        return Err("MATCH_RECOGNIZE requires ORDER BY");
    }
    let partition = if partition.trim().is_empty() {
        Vec::new()
    } else {
        let p = partition.trim();
        let (empty, p) =
            super::clause(p, "PARTITION BY").ok_or("invalid MATCH_RECOGNIZE partition")?;
        if !empty.is_empty() {
            return Err("invalid MATCH_RECOGNIZE partition");
        }
        let ps = args(p)?;
        if ps.iter().any(|p| !identifier(p)) {
            return Err("unsupported MATCH_RECOGNIZE partition expression");
        }
        ps
    };
    // Only aggregate expressions are accepted: a scalar expression would otherwise be
    // evaluated once per grouped match rather than once per matched row.
    let measures = args(measures)?;
    if measures.is_empty() {
        return Err("MATCH_RECOGNIZE requires measures");
    }
    let mut projected = Vec::new();
    let mut number = false;
    for m in &measures {
        let (expression, alias) =
            super::clause(m, "AS").ok_or("MATCH_RECOGNIZE measure needs alias")?;
        if alias.is_empty() || expression.contains('.') {
            return Err("unsupported MATCH_RECOGNIZE measure");
        }
        let upper = expression.trim().to_ascii_uppercase();
        if upper == "MATCH_NUMBER()" {
            number = true;
            projected.push(format!("c.__bq_mr_match AS {alias}"));
            continue;
        }
        if upper.starts_with("ARRAY_AGG(") && upper.ends_with(')') {
            let value = &expression.trim()[10..expression.trim().len() - 1];
            if super::clause(value, "ORDER BY").is_some()
                || super::clause(value, "LIMIT").is_some()
                || value.trim().to_ascii_uppercase().starts_with("DISTINCT ")
            {
                return Err("unsupported MATCH_RECOGNIZE array measure");
            }
            projected.push(format!(
                "ARRAY_AGG({value} ORDER BY r.__bq_mr_i) AS {alias}"
            ));
            continue;
        }
        if !["MIN(", "MAX(", "SUM(", "AVG(", "COUNT("]
            .iter()
            .any(|f| upper.starts_with(f))
            || !upper.ends_with(')')
        {
            return Err("unsupported MATCH_RECOGNIZE measure");
        }
        projected.push(m.clone());
    }
    let p_window = if partition.is_empty() {
        String::new()
    } else {
        format!("PARTITION BY {} ", partition.join(", "))
    };
    let p_alias: Vec<String> = (0..partition.len())
        .map(|i| format!("__bq_mr_p{i}"))
        .collect();
    let p_project = partition
        .iter()
        .zip(&p_alias)
        .map(|(p, a)| format!(", {p} AS {a}"))
        .collect::<String>();
    let p_window_alias = if p_alias.is_empty() {
        String::new()
    } else {
        format!("PARTITION BY {} ", p_alias.join(", "))
    };
    let p_join = p_alias
        .iter()
        .map(|p| format!(" AND r.{p} IS NOT DISTINCT FROM c.{p}"))
        .collect::<String>();
    let p_select = partition
        .iter()
        .zip(&p_alias)
        .map(|(p, a)| format!("c.{a} AS {p}, "))
        .collect::<String>();
    let p_group = p_alias
        .iter()
        .map(|p| format!(", c.{p}"))
        .collect::<String>();
    let p_run = if p_alias.is_empty() {
        String::new()
    } else {
        format!("{}, ", p_alias.join(", "))
    };
    let second = if symbols.len() == 2 {
        " AND lead(__bq_mr_d1) OVER (__bq_mr_w)"
    } else {
        ""
    };
    let d1 = if symbols.len() == 2 {
        format!(", ({}) AS __bq_mr_d1", predicates[1])
    } else {
        String::new()
    };
    let filter = if !overlap && symbols.len() == 2 {
        format!(
            "QUALIFY CAST((row_number() OVER (PARTITION BY {p_run}__bq_mr_run ORDER BY __bq_mr_i) % 2) AS BOOLEAN)"
        )
    } else {
        String::new()
    };
    let chosen_cols = p_alias.iter().map(|p| format!(", {p}")).collect::<String>();
    let indices = if symbols.len() == 2 {
        "__bq_mr_i, add(__bq_mr_i, 1)"
    } else {
        "__bq_mr_i"
    };
    let number_column = if number {
        format!(", row_number() OVER ({p_window_alias}ORDER BY __bq_mr_i) AS __bq_mr_match")
    } else {
        String::new()
    };
    let number_group = if number { ", c.__bq_mr_match" } else { "" };
    let prefix = "WITH __bq_mr_input AS (".to_string();
    let suffix = format!(
        "), __bq_mr_checked AS (SELECT * FROM __bq_mr_input WHERE CASE WHEN contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), '__bq_mr_') THEN error('reserved MATCH_RECOGNIZE input column') ELSE TRUE END), __bq_mr_rows AS (SELECT *, row_number() OVER ({p_window}ORDER BY {order}) AS __bq_mr_i{p_project}, ({}) AS __bq_mr_d0{d1} FROM __bq_mr_checked), __bq_mr_flags AS (SELECT *, (__bq_mr_d0{second}) AS __bq_mr_ok FROM __bq_mr_rows WINDOW __bq_mr_w AS ({p_window_alias}ORDER BY __bq_mr_i)), __bq_mr_candidates AS (SELECT *, subtract(__bq_mr_i, row_number() OVER ({p_window_alias}ORDER BY __bq_mr_i)) AS __bq_mr_run FROM __bq_mr_flags WHERE __bq_mr_ok), __bq_mr_chosen AS (SELECT __bq_mr_i{chosen_cols} FROM __bq_mr_candidates {filter}) SELECT {p_select}{} FROM (SELECT *, unnest([{indices}]) AS __bq_mr_j FROM (SELECT *{number_column} FROM __bq_mr_chosen)) c JOIN __bq_mr_rows r ON r.__bq_mr_i IS NOT DISTINCT FROM c.__bq_mr_j{p_join} GROUP BY c.__bq_mr_i{p_group}{number_group}",
        predicates[0],
        projected.join(", "),
    );
    Ok((prefix, suffix))
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    rewrite_depth(sql, 0)
}

fn rewrite_depth(sql: &str, depth: usize) -> Result<Cow<'_, str>, &'static str> {
    if depth >= 64 {
        return Err("MATCH_RECOGNIZE nesting limit exceeded");
    }
    if !sql
        .as_bytes()
        .windows(15)
        .any(|w| w.eq_ignore_ascii_case(b"MATCH_RECOGNIZE"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    crate::cancellation::check()?;
    let chars: Vec<char> = sql.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).ok_or("unterminated quote")?;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            i = end;
            continue;
        }
        let word = "MATCH_RECOGNIZE";
        if (i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_'))
            && chars
                .get(i + word.len())
                .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
            && chars[i..]
                .iter()
                .take(word.len())
                .copied()
                .map(|c| c.to_ascii_uppercase())
                .eq(word.chars())
        {
            let mut p = i + word.len();
            while chars.get(p).is_some_and(|c| c.is_whitespace()) {
                p += 1;
            }
            if chars.get(p) != Some(&'(') {
                i += word.len();
                continue;
            }
            let end = parenthesis_end(&chars, p)?;
            let mut source_end = i;
            while source_end > 0 && chars[source_end - 1].is_whitespace() {
                source_end -= 1;
            }
            if source_end > 0 && chars[source_end - 1] == '>' {
                i = end;
                continue;
            }
            let mut source_start = source_end;
            while source_start > 0
                && (chars[source_start - 1].is_ascii_alphanumeric()
                    || matches!(chars[source_start - 1], '_' | '.' | '`'))
            {
                source_start -= 1;
            }
            if source_start == source_end {
                return Err("unsupported MATCH_RECOGNIZE source");
            }
            let before: String = chars[..source_start].iter().collect();
            if !before
                .split_whitespace()
                .last()
                .is_some_and(|w| w.eq_ignore_ascii_case("FROM"))
            {
                i = end;
                continue;
            }
            let source: String = chars[source_start..source_end].iter().collect();
            let spec: String = chars[p..end].iter().collect();
            let (prefix, suffix) = wrap(&spec)?;
            let tail: String = chars[end..].iter().collect();
            let result = format!("{before}({prefix}SELECT * FROM {source}{suffix}) {tail}");
            return Ok(Cow::Owned(rewrite_depth(&result, depth + 1)?.into_owned()));
        }
        i += 1;
    }
    Ok(Cow::Borrowed(sql))
}
