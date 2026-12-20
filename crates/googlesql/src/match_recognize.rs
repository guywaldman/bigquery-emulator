use crate::lexer::{function_args, parenthesis_end, skip_comment, skip_quoted};
#[path = "match_recognize_stars.rs"]
mod stars;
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

fn pattern_clause(input: &str) -> Option<(&str, &str)> {
    let chars: Vec<char> = input.chars().collect();
    let token = crate::recursive_sets::tokens(&chars)
        .ok()?
        .into_iter()
        .find(|t| {
            t.depth == 0
                && t.word == "PATTERN"
                && crate::recursive_sets::skip_trivia(&chars, t.end)
                    .ok()
                    .is_some_and(|i| chars.get(i) == Some(&'('))
        })?;
    let before = chars[..token.start]
        .iter()
        .map(|c| c.len_utf8())
        .sum::<usize>();
    let after = chars[..token.end]
        .iter()
        .map(|c| c.len_utf8())
        .sum::<usize>();
    Some((input[..before].trim_end(), input[after..].trim_start()))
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
    let (head, pattern) = pattern_clause(head).ok_or("MATCH_RECOGNIZE requires PATTERN")?;
    let pattern = pattern.trim();
    if !pattern.starts_with('(') || !pattern.ends_with(')') {
        return Err("invalid MATCH_RECOGNIZE pattern");
    }
    let raw_symbols: Vec<&str> = pattern[1..pattern.len() - 1].split_whitespace().collect();
    let reluctant_pair = raw_symbols.len() == 2
        && raw_symbols
            .iter()
            .all(|s| s.strip_suffix("+?").is_some_and(identifier));
    let reluctant_single =
        raw_symbols.len() == 1 && raw_symbols[0].strip_suffix("+?").is_some_and(identifier);
    let star_sequence = reluctant_pair
        || ((2..=8).contains(&raw_symbols.len())
            || raw_symbols.len() == 1 && raw_symbols[0].ends_with("*?"))
            && raw_symbols.iter().all(|s| {
                s.strip_suffix("*?")
                    .or_else(|| s.strip_suffix('*'))
                    .is_some_and(identifier)
            });
    let pair_repeated = raw_symbols.len() == 2 && raw_symbols.iter().all(|s| s.ends_with('+'));
    let empty_alternative =
        raw_symbols.len() == 1 && raw_symbols[0].strip_suffix('|').is_some_and(identifier);
    let quantifier = if reluctant_single {
        None
    } else if empty_alternative {
        Some('?')
    } else if raw_symbols.len() == 1 {
        raw_symbols[0]
            .chars()
            .last()
            .filter(|c| matches!(c, '+' | '*' | '?'))
    } else {
        None
    };
    let repeated = matches!(quantifier, Some('+' | '*'));
    let nullable = matches!(quantifier, Some('*' | '?'));
    let symbols: Vec<&str> = raw_symbols
        .iter()
        .map(|s| {
            if reluctant_pair || reluctant_single {
                s.strip_suffix("+?").unwrap()
            } else if star_sequence {
                s.strip_suffix("*?")
                    .or_else(|| s.strip_suffix('*'))
                    .unwrap()
            } else if quantifier.is_some() || pair_repeated {
                &s[..s.len() - 1]
            } else {
                *s
            }
        })
        .collect();
    if symbols.is_empty()
        || (!star_sequence && symbols.len() > 2)
        || !symbols.iter().all(|s| identifier(s))
    {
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
        || symbols
            .iter()
            .enumerate()
            .any(|(i, s)| symbols[..i].iter().any(|p| p.eq_ignore_ascii_case(s)))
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
    if (repeated || pair_repeated) && overlap {
        return Err("overlapping quantified MATCH_RECOGNIZE is unsupported");
    }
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
    if star_sequence {
        return stars::wrap(
            &symbols,
            &predicates,
            &partition,
            order,
            measures,
            overlap,
            &raw_symbols,
        );
    }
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
        if !nullable && upper.starts_with("STRING_AGG(") && upper.ends_with(')') {
            let value = &expression.trim()[11..expression.trim().len() - 1];
            let (body, limit) = super::clause(value, "LIMIT")
                .map_or((value, String::new()), |(v, n)| (v, format!(" LIMIT {n}")));
            let ordering = if super::clause(body, "ORDER BY").is_some()
                || body
                    .trim_start()
                    .to_ascii_uppercase()
                    .starts_with("DISTINCT ")
            {
                String::new()
            } else {
                " ORDER BY r.__bq_mr_i".to_string()
            };
            projected.push(format!("STRING_AGG({body}{ordering}{limit}) AS {alias}"));
            continue;
        }
        if upper.starts_with("ARRAY_AGG(") && upper.ends_with(')') {
            let value = &expression.trim()[10..expression.trim().len() - 1];
            if value.trim().to_ascii_uppercase().starts_with("DISTINCT ") {
                return Err("unsupported MATCH_RECOGNIZE array measure");
            }
            let (body, limit) = super::clause(value, "LIMIT").unwrap_or((value, ""));
            let limit = if limit.is_empty() {
                String::new()
            } else {
                format!(" LIMIT {limit}")
            };
            let ordering = if super::clause(body, "ORDER BY").is_some() {
                String::new()
            } else {
                " ORDER BY r.__bq_mr_i".to_string()
            };
            projected.push(format!("ARRAY_AGG({body}{ordering}{limit}) AS {alias}"));
            continue;
        }
        if expression.trim().parse::<i64>().is_ok()
            || ["NULL", "TRUE", "FALSE"].iter().any(|word| upper == *word)
        {
            projected.push(m.clone());
            continue;
        }
        if !["MIN(", "MAX(", "SUM(", "AVG(", "COUNT(", "ANY_VALUE("]
            .iter()
            .any(|f| upper.starts_with(f))
            || !upper.ends_with(')')
        {
            return Err("unsupported MATCH_RECOGNIZE measure");
        }
        projected.push(m.clone());
    }
    if nullable {
        for measure in &mut projected {
            if measure.starts_with("c.__bq_mr_match ") {
                continue;
            }
            let (expr, alias) =
                super::clause(measure, "AS").ok_or("invalid MATCH_RECOGNIZE measure")?;
            let expr = expr.trim();
            if expr.parse::<i64>().is_ok()
                || ["NULL", "TRUE", "FALSE"]
                    .iter()
                    .any(|word| expr.eq_ignore_ascii_case(word))
            {
                continue;
            }
            let open = expr
                .find('(')
                .ok_or("unsupported MATCH_RECOGNIZE measure")?;
            let chars: Vec<char> = expr.chars().collect();
            if !expr.is_ascii() || parenthesis_end(&chars, open)? != chars.len() {
                return Err("unsupported nullable MATCH_RECOGNIZE measure");
            }
            let name = &expr[..open];
            let value = &expr[open + 1..expr.len() - 1];
            if name.eq_ignore_ascii_case("ARRAY_AGG") {
                *measure = format!("{expr} FILTER (WHERE r.__bq_mr_i IS NOT NULL) AS {alias}");
            } else if name.eq_ignore_ascii_case("COUNT") && value.trim() == "*" {
                *measure = format!("COUNT(r.__bq_mr_i) AS {alias}");
            } else {
                if value.trim().to_ascii_uppercase().starts_with("DISTINCT ") {
                    return Err("unsupported nullable MATCH_RECOGNIZE measure");
                }
                *measure = format!(
                    "{name}(CASE WHEN r.__bq_mr_i IS NOT NULL THEN {value} END) AS {alias}"
                );
            }
        }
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
            "QUALIFY (row_number() OVER (PARTITION BY {p_run}__bq_mr_run ORDER BY __bq_mr_i) % 2) IS NOT DISTINCT FROM 1"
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
    if pair_repeated {
        let pair_groups = format!("{p_run}__bq_mr_d0, __bq_mr_d1, __bq_mr_run");
        let suffix = format!(
            "), __bq_mr_checked AS (SELECT * FROM __bq_mr_input WHERE CASE WHEN contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), '__bq_mr_') THEN error('reserved MATCH_RECOGNIZE input column') ELSE TRUE END), __bq_mr_rows AS (SELECT *, row_number() OVER ({p_window}ORDER BY {order}) AS __bq_mr_i{p_project}, coalesce(({}), FALSE) AS __bq_mr_d0, coalesce(({}), FALSE) AS __bq_mr_d1 FROM __bq_mr_checked), __bq_mr_disjoint AS (SELECT * FROM __bq_mr_rows WHERE CASE WHEN __bq_mr_d0 AND __bq_mr_d1 THEN error('overlapping MATCH_RECOGNIZE predicates are unsupported') ELSE TRUE END), __bq_mr_runs AS (SELECT *, subtract(__bq_mr_i, row_number() OVER (PARTITION BY {p_run}__bq_mr_d0, __bq_mr_d1 ORDER BY __bq_mr_i)) AS __bq_mr_run FROM __bq_mr_disjoint), __bq_mr_marked AS (SELECT *, min(__bq_mr_i) OVER (PARTITION BY {pair_groups}) AS __bq_mr_start FROM __bq_mr_runs), __bq_mr_groups AS (SELECT DISTINCT __bq_mr_start, __bq_mr_d0, __bq_mr_d1{chosen_cols} FROM __bq_mr_marked), __bq_mr_neighbors AS (SELECT *, lead(__bq_mr_start) OVER ({p_window_alias}ORDER BY __bq_mr_start) AS __bq_mr_next, lead(__bq_mr_d1) OVER ({p_window_alias}ORDER BY __bq_mr_start) AS __bq_mr_next_d1 FROM __bq_mr_groups), __bq_mr_chosen AS (SELECT __bq_mr_start AS __bq_mr_i, __bq_mr_next{chosen_cols} FROM __bq_mr_neighbors WHERE __bq_mr_d0 AND __bq_mr_next_d1) SELECT {p_select}{} FROM (SELECT *, unnest([__bq_mr_i, __bq_mr_next]) AS __bq_mr_j FROM (SELECT *{number_column} FROM __bq_mr_chosen)) c JOIN __bq_mr_marked r ON r.__bq_mr_start IS NOT DISTINCT FROM c.__bq_mr_j{p_join} GROUP BY c.__bq_mr_i{p_group}{number_group}",
            predicates[0],
            predicates[1],
            projected.join(", ")
        );
        return Ok((prefix, suffix));
    }
    if quantifier == Some('?') {
        let suffix = format!(
            "), __bq_mr_checked AS (SELECT * FROM __bq_mr_input WHERE CASE WHEN contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), '__bq_mr_') THEN error('reserved MATCH_RECOGNIZE input column') ELSE TRUE END), __bq_mr_rows AS (SELECT *, row_number() OVER ({p_window}ORDER BY {order}) AS __bq_mr_i{p_project}, ({}) AS __bq_mr_d0 FROM __bq_mr_checked), __bq_mr_chosen AS (SELECT __bq_mr_i{chosen_cols} FROM __bq_mr_rows) SELECT {p_select}{} FROM (SELECT *{number_column} FROM __bq_mr_chosen) c LEFT JOIN __bq_mr_rows r ON r.__bq_mr_i IS NOT DISTINCT FROM c.__bq_mr_i AND r.__bq_mr_d0{p_join} GROUP BY c.__bq_mr_i{p_group}{number_group}",
            predicates[0],
            projected.join(", ")
        );
        return Ok((prefix, suffix));
    }
    if repeated {
        let groups = if p_alias.is_empty() {
            "__bq_mr_run".to_string()
        } else {
            format!("{}, __bq_mr_run", p_alias.join(", "))
        };
        let empty_matches = if nullable {
            format!(
                " UNION ALL SELECT __bq_mr_i, CAST(NULL AS BIGINT) AS __bq_mr_run{chosen_cols} FROM __bq_mr_rows WHERE NOT coalesce(__bq_mr_d0, FALSE)"
            )
        } else {
            String::new()
        };
        let join_kind = if nullable { "LEFT JOIN" } else { "JOIN" };
        let suffix = format!(
            "), __bq_mr_checked AS (SELECT * FROM __bq_mr_input WHERE CASE WHEN contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), '__bq_mr_') THEN error('reserved MATCH_RECOGNIZE input column') ELSE TRUE END), __bq_mr_rows AS (SELECT *, row_number() OVER ({p_window}ORDER BY {order}) AS __bq_mr_i{p_project}, ({}) AS __bq_mr_d0 FROM __bq_mr_checked), __bq_mr_candidates AS (SELECT *, subtract(__bq_mr_i, row_number() OVER ({p_window_alias}ORDER BY __bq_mr_i)) AS __bq_mr_run FROM __bq_mr_rows WHERE __bq_mr_d0), __bq_mr_chosen AS (SELECT min(__bq_mr_i) AS __bq_mr_i, __bq_mr_run{chosen_cols} FROM __bq_mr_candidates GROUP BY {groups}{empty_matches}) SELECT {p_select}{} FROM (SELECT *{number_column} FROM __bq_mr_chosen) c {join_kind} __bq_mr_candidates r ON r.__bq_mr_run IS NOT DISTINCT FROM c.__bq_mr_run{p_join} GROUP BY c.__bq_mr_i{p_group}{number_group}",
            predicates[0],
            projected.join(", ")
        );
        return Ok((prefix, suffix));
    }
    let suffix = format!(
        "), __bq_mr_checked AS (SELECT * FROM __bq_mr_input WHERE CASE WHEN contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), '__bq_mr_') THEN error('reserved MATCH_RECOGNIZE input column') ELSE TRUE END), __bq_mr_rows AS (SELECT *, row_number() OVER ({p_window}ORDER BY {order}) AS __bq_mr_i{p_project}, ({}) AS __bq_mr_d0{d1} FROM __bq_mr_checked), __bq_mr_flags AS (SELECT *, (__bq_mr_d0{second}) AS __bq_mr_ok FROM __bq_mr_rows WINDOW __bq_mr_w AS ({p_window_alias}ORDER BY __bq_mr_i)), __bq_mr_candidates AS (SELECT *, subtract(__bq_mr_i, row_number() OVER ({p_window_alias}ORDER BY __bq_mr_i)) AS __bq_mr_run FROM __bq_mr_flags WHERE __bq_mr_ok), __bq_mr_chosen AS (SELECT __bq_mr_i{chosen_cols} FROM __bq_mr_candidates {filter}) SELECT {p_select}{} FROM (SELECT *, unnest([{indices}]) AS __bq_mr_j FROM (SELECT *{number_column} FROM __bq_mr_chosen)) c JOIN __bq_mr_rows r ON r.__bq_mr_i IS NOT DISTINCT FROM c.__bq_mr_j{p_join} GROUP BY c.__bq_mr_i{p_group}{number_group}",
        predicates[0],
        projected.join(", "),
    );
    Ok((prefix, suffix))
}

fn source_start(chars: &[char], end: usize) -> Result<usize, &'static str> {
    if chars.get(end.wrapping_sub(1)) != Some(&')') {
        let mut start = end;
        while start > 0
            && (chars[start - 1].is_ascii_alphanumeric()
                || matches!(chars[start - 1], '_' | '.' | '`'))
        {
            start -= 1;
        }
        return Ok(start);
    }
    let mut stack = Vec::new();
    let mut i = 0;
    while i < end {
        if let Some(next) = skip_comment(chars, i)? {
            i = next;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(chars, i).ok_or("unterminated quote")?;
            continue;
        }
        if chars[i] == '(' {
            stack.push(i);
        }
        if chars[i] == ')' {
            let start = stack.pop().ok_or("unbalanced parenthesis")?;
            if i + 1 == end {
                return Ok(start);
            }
        }
        i += 1;
    }
    Ok(end)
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
            let source_start = source_start(&chars, source_end)?;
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
