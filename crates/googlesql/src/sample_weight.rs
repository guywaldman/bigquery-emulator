use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn word(chars: &[char], mut i: usize) -> (String, usize) {
    let start = i;
    while chars
        .get(i)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    {
        i += 1;
    }
    (chars[start..i].iter().collect(), i)
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(11)
        .any(|w| w.eq_ignore_ascii_case(b"TABLESAMPLE"))
        || !sql
            .as_bytes()
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"WEIGHT"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    crate::query_blocks::rewrite(sql, rewrite_block)
}

fn rewrite_block(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(11)
        .any(|w| w.eq_ignore_ascii_case(b"TABLESAMPLE"))
        || !sql
            .as_bytes()
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"WEIGHT"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut stack = Vec::new();
    let mut pairs = Vec::new();
    let mut changes = Vec::new();
    let mut i = 0;
    let mut next_check = 0;
    while i < chars.len() {
        if i >= next_check {
            crate::cancellation::check()?;
            next_check = i.saturating_add(1024);
        }
        if let Some(end) = crate::skip_comment(&chars, i)? {
            i = end;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = crate::skip_quoted(&chars, i).ok_or("unterminated quote")?;
            continue;
        }
        if chars[i] == '(' {
            stack.push(i);
            i += 1;
            continue;
        }
        if chars[i] == ')' {
            if let Some(open) = stack.pop() {
                pairs.push((open, i));
            }
            i += 1;
            continue;
        }
        if !(chars[i].is_ascii_alphabetic() || chars[i] == '_') {
            i += 1;
            continue;
        }
        let start = i;
        let (token, end) = word(&chars, i);
        i = end;
        if !token.eq_ignore_ascii_case("TABLESAMPLE") {
            continue;
        }
        let mut source_end = start;
        while source_end > 0 && chars[source_end - 1].is_whitespace() {
            source_end -= 1;
        }
        let Some((source_start, _)) = pairs
            .iter()
            .rev()
            .find(|(_, close)| close + 1 == source_end)
            .copied()
        else {
            continue;
        };
        let prefix: String = chars[..source_start].iter().collect();
        if !prefix
            .split_whitespace()
            .last()
            .is_some_and(|w| w.eq_ignore_ascii_case("FROM") || w.eq_ignore_ascii_case("JOIN"))
        {
            continue;
        }
        let mut pos = crate::recursive_sets::skip_trivia(&chars, end)?;
        let (method, next) = word(&chars, pos);
        let method = method.to_ascii_uppercase();
        if method != "BERNOULLI" && method != "RESERVOIR" {
            continue;
        }
        pos = crate::recursive_sets::skip_trivia(&chars, next)?;
        if chars.get(pos) != Some(&'(') {
            continue;
        }
        let sample_end = crate::lexer::parenthesis_end(&chars, pos)?;
        let arg: String = chars[pos + 1..sample_end - 1].iter().collect();
        let pieces: Vec<&str> = arg.split_whitespace().collect();
        if pieces.len() != 2 {
            continue;
        }
        let size = pieces[0];
        let valid = if method == "BERNOULLI" && pieces[1].eq_ignore_ascii_case("PERCENT") {
            size.parse::<f64>()
                .is_ok_and(|v| v.is_finite() && (0.0..=100.0).contains(&v))
        } else if method == "RESERVOIR" && pieces[1].eq_ignore_ascii_case("ROWS") {
            size.parse::<i64>().is_ok_and(|v| v >= 0)
        } else {
            false
        };
        if !valid {
            continue;
        }
        pos = crate::recursive_sets::skip_trivia(&chars, sample_end)?;
        let (with, next) = word(&chars, pos);
        if !with.eq_ignore_ascii_case("WITH") {
            continue;
        }
        pos = crate::recursive_sets::skip_trivia(&chars, next)?;
        let (weight, next) = word(&chars, pos);
        if !weight.eq_ignore_ascii_case("WEIGHT") {
            continue;
        }
        let mut finish = next;
        pos = crate::recursive_sets::skip_trivia(&chars, next)?;
        let (maybe_as, after_word) = word(&chars, pos);
        let (alias, end_alias) = if maybe_as.eq_ignore_ascii_case("AS") {
            let p = crate::recursive_sets::skip_trivia(&chars, after_word)?;
            word(&chars, p)
        } else if !maybe_as.is_empty()
            && ![
                "WHERE",
                "GROUP",
                "ORDER",
                "HAVING",
                "QUALIFY",
                "LIMIT",
                "JOIN",
                "LEFT",
                "RIGHT",
                "FULL",
                "CROSS",
                "INNER",
                "UNION",
                "EXCEPT",
                "INTERSECT",
                "ON",
                "WINDOW",
            ]
            .iter()
            .any(|k| maybe_as.eq_ignore_ascii_case(k))
        {
            (maybe_as, after_word)
        } else {
            ("weight".to_string(), finish)
        };
        if alias.is_empty()
            || !alias
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            continue;
        }
        finish = end_alias;
        let source: String = chars[source_start..source_end].iter().collect();
        let sample: String = chars[start..sample_end].iter().collect();
        let collision = format!(
            "contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), 'struct({} ') OR contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), ', {} ')",
            alias.to_ascii_lowercase(),
            alias.to_ascii_lowercase()
        );
        let alias = crate::ident(&alias);
        let result = if method == "BERNOULLI" {
            format!(
                "(SELECT *, CASE WHEN {collision} THEN error('duplicate TABLESAMPLE weight column') WHEN {size} = 0 THEN CAST(NULL AS DOUBLE) ELSE 100.0 / {size} END AS {alias} FROM {source} {sample})"
            )
        } else {
            if sql
                .as_bytes()
                .windows(17)
                .any(|w| w.eq_ignore_ascii_case(b"__bq_sample_count"))
            {
                continue;
            }
            format!(
                "(SELECT * EXCLUDE (__bq_sample_count), CASE WHEN {collision} THEN error('duplicate TABLESAMPLE weight column') WHEN {size} = 0 THEN CAST(NULL AS DOUBLE) ELSE greatest(1.0, __bq_sample_count / {size}) END AS {alias} FROM (SELECT *, CASE WHEN contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), '__bq_sample_count') THEN error('reserved TABLESAMPLE input column') ELSE COUNT(*) OVER () END AS __bq_sample_count FROM {source}) {sample})"
            )
        };
        changes.push((source_start, finish, result));
        i = finish;
    }
    if changes.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    let mut result = String::new();
    let mut previous = 0;
    for (start, end, replacement) in changes {
        if start < previous {
            return Err("overlapping TABLESAMPLE expressions");
        }
        result.extend(&chars[previous..start]);
        result.push_str(&replacement);
        previous = end;
    }
    result.extend(&chars[previous..]);
    Ok(Cow::Owned(result))
}

#[cfg(test)]
mod tests {
    use super::rewrite;

    #[test]
    fn ignores_literals_comments_and_dynamic_sizes() {
        for sql in [
            "SELECT 'TABLESAMPLE RESERVOIR(2 ROWS) WITH WEIGHT'",
            "SELECT 1 -- TABLESAMPLE RESERVOIR(2 ROWS) WITH WEIGHT",
            "SELECT * FROM (SELECT 1) TABLESAMPLE BERNOULLI(@p PERCENT) WITH WEIGHT",
            "SELECT * FROM (SELECT 1) TABLESAMPLE RESERVOIR(2 ROWS PARTITION BY x) WITH WEIGHT",
        ] {
            assert_eq!(rewrite(sql).unwrap(), sql);
        }
    }
}
