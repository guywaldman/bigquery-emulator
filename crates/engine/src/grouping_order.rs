use crate::lex;
use duckdb::{Statement, core::LogicalTypeId};

pub(super) fn rewrite(sql: &str, stmt: &Statement<'_>) -> Option<String> {
    let has = |word: &[u8]| {
        sql.as_bytes()
            .windows(word.len())
            .any(|part| part.eq_ignore_ascii_case(word))
    };
    if ![b"GROUPING".as_slice(), b"ROLLUP", b"CUBE"]
        .iter()
        .any(|word| has(word))
    {
        return None;
    }
    let tokens = lex::tokens(sql, false);
    let mut depth = 0usize;
    let mut depths = Vec::with_capacity(tokens.len());
    for t in &tokens {
        if !t.quoted && t.text == ")" {
            depth = depth.checked_sub(1)?;
        }
        depths.push(depth);
        if !t.quoted && t.text == "(" {
            depth += 1;
        }
    }
    let select = tokens
        .iter()
        .enumerate()
        .find(|(i, t)| depths[*i] == 0 && !t.quoted && t.text.eq_ignore_ascii_case("SELECT"))?
        .0;
    if tokens
        .get(select + 1)
        .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("DISTINCT"))
    {
        return None;
    }
    let from = (select + 1..tokens.len()).find(|&i| {
        depths[i] == 0 && !tokens[i].quoted && tokens[i].text.eq_ignore_ascii_case("FROM")
    })?;
    let order = (from + 1..tokens.len()).find(|&i| {
        depths[i] == 0
            && !tokens[i].quoted
            && tokens[i].text.eq_ignore_ascii_case("ORDER")
            && tokens
                .get(i + 1)
                .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("BY"))
    })?;
    if !(from + 1..order).any(|i| {
        depths[i] == 0
            && !tokens[i].quoted
            && ((tokens[i].text.eq_ignore_ascii_case("GROUPING")
                && tokens
                    .get(i + 1)
                    .is_some_and(|t| t.text.eq_ignore_ascii_case("SETS")))
                || ["ROLLUP", "CUBE"]
                    .iter()
                    .any(|word| tokens[i].text.eq_ignore_ascii_case(word)))
    }) {
        return None;
    }
    if (from + 1..order).any(|i| {
        depths[i] == 0
            && !tokens[i].quoted
            && ["UNION", "INTERSECT", "EXCEPT"]
                .iter()
                .any(|word| tokens[i].text.eq_ignore_ascii_case(word))
    }) {
        return None;
    }
    let split = |start: usize, end: usize| -> Vec<(usize, usize)> {
        let mut ranges = Vec::new();
        let mut first = start;
        for i in start..end {
            if depths[i] == 0 && !tokens[i].quoted && tokens[i].text == "," {
                ranges.push((first, i));
                first = i + 1;
            }
        }
        ranges.push((first, end));
        ranges
    };
    let projections = split(select + 1, from);
    if projections.len() != stmt.column_count()
        || projections.iter().any(|(a, b)| {
            a == b || (*a..*b).any(|i| depths[i] == 0 && !tokens[i].quoted && tokens[i].text == "*")
        })
    {
        return None;
    }
    let mut expressions = Vec::new();
    let mut aliases = Vec::new();
    for &(start, end) in &projections {
        let (expr_end, alias) = if end >= start + 2
            && !tokens[end - 2].quoted
            && tokens[end - 2].text.eq_ignore_ascii_case("AS")
        {
            (end - 2, Some(tokens[end - 1].text.clone()))
        } else if end == start + 1
            && (tokens[start].quoted || valid_identifier(&tokens[start].text))
        {
            (end, Some(tokens[start].text.clone()))
        } else {
            (end, None)
        };
        if expr_end <= start {
            return None;
        }
        let safe = (start..expr_end).all(|i| {
            let t = &tokens[i];
            if t.quoted {
                return false;
            }
            if valid_identifier(&t.text) {
                return !tokens.get(i + 1).is_some_and(|next| next.text == "(")
                    && ![
                        "SELECT",
                        "RAND",
                        "CURRENT_TIMESTAMP",
                        "CURRENT_DATE",
                        "CURRENT_TIME",
                        "CURRENT_DATETIME",
                    ]
                    .iter()
                    .any(|word| t.text.eq_ignore_ascii_case(word));
            }
            t.text.parse::<f64>().is_ok()
                || ["+", "-", "*", "/", "(", ")", "."].contains(&t.text.as_str())
        });
        expressions
            .push(safe.then(|| sql[tokens[start].start..tokens[expr_end - 1].end].to_owned()));
        aliases.push(alias);
    }
    let order_start = order + 2;
    let order_end = (order_start..tokens.len())
        .find(|&i| {
            depths[i] == 0
                && !tokens[i].quoted
                && ["LIMIT", "OFFSET", ";"]
                    .iter()
                    .any(|word| tokens[i].text.eq_ignore_ascii_case(word))
        })
        .unwrap_or(tokens.len());
    let mut insertions = Vec::new();
    for (start, mut end) in split(order_start, order_end) {
        if start == end {
            continue;
        }
        let mut nulls = None;
        if end >= start + 2
            && !tokens[end - 2].quoted
            && tokens[end - 2].text.eq_ignore_ascii_case("NULLS")
            && ["FIRST", "LAST"]
                .iter()
                .any(|w| tokens[end - 1].text.eq_ignore_ascii_case(w))
        {
            nulls = Some(tokens[end - 1].text.to_ascii_uppercase());
            end -= 2;
        }
        let mut direction = "ASC";
        if end > start
            && !tokens[end - 1].quoted
            && ["ASC", "DESC"]
                .iter()
                .any(|w| tokens[end - 1].text.eq_ignore_ascii_case(w))
        {
            if tokens[end - 1].text.eq_ignore_ascii_case("DESC") {
                direction = "DESC";
            }
            end -= 1;
        }
        if end != start + 1 {
            continue;
        }
        let term = &tokens[start];
        let index = if !term.quoted {
            if let Ok(n) = term.text.parse::<usize>() {
                n.checked_sub(1).filter(|i| *i < projections.len())
            } else {
                unique_alias(&aliases, &term.text)
            }
        } else {
            unique_alias(&aliases, &term.text)
        };
        let Some(index) = index else {
            continue;
        };
        if !matches!(
            stmt.column_logical_type(index).id(),
            LogicalTypeId::Double | LogicalTypeId::Float
        ) {
            continue;
        }
        let Some(expr) = &expressions[index] else {
            continue;
        };
        let nulls = nulls.unwrap_or_else(|| {
            if direction == "ASC" {
                "FIRST".to_owned()
            } else {
                "LAST".to_owned()
            }
        });
        insertions.push((term.start, format!("CASE WHEN ({expr}) IS NULL THEN NULL WHEN isnan({expr}) THEN 0 ELSE 1 END {direction} NULLS {nulls}, ")));
    }
    if insertions.is_empty() {
        return None;
    }
    let mut result = sql.to_owned();
    for (start, addition) in insertions.into_iter().rev() {
        result.insert_str(start, &addition);
    }
    Some(result)
}

fn valid_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn unique_alias(aliases: &[Option<String>], name: &str) -> Option<usize> {
    let mut matches = aliases
        .iter()
        .enumerate()
        .filter(|(_, a)| a.as_ref().is_some_and(|a| a.eq_ignore_ascii_case(name)));
    let index = matches.next()?.0;
    matches.next().is_none().then_some(index)
}
