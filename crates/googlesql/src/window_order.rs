use crate::lexer::{parenthesis_end, skip_comment, skip_quoted};
use alloc::{borrow::Cow, string::String, vec::Vec};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(4)
        .any(|word| word.eq_ignore_ascii_case(b"OVER"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut last = 0;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = skip_comment(&chars, i)? {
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
            if !chars[start..i]
                .iter()
                .copied()
                .map(|c| c.to_ascii_uppercase())
                .eq("OVER".chars())
            {
                continue;
            }
            let mut open = i;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if chars.get(open) != Some(&'(') {
                continue;
            }
            let end = parenthesis_end(&chars, open)?;
            let spec: String = chars[open + 1..end - 1].iter().collect();
            if let Some((_, frame)) = crate::clause(&spec, "RANGE") {
                let words: Vec<_> = frame.split_ascii_whitespace().collect();
                if words.iter().enumerate().any(|(i, word)| {
                    (word.eq_ignore_ascii_case("PRECEDING")
                        || word.eq_ignore_ascii_case("FOLLOWING"))
                        && (i == 0 || !words[i - 1].eq_ignore_ascii_case("UNBOUNDED"))
                }) {
                    i = end;
                    continue;
                }
            }
            if let Some((prefix, order)) = crate::clause(&spec, "ORDER BY") {
                let mut split = order.len();
                for word in ["ROWS", "RANGE", "GROUPS"] {
                    if let Some((before, _)) = crate::clause(order, word) {
                        split = split.min(before.len());
                    }
                }
                let key = order[..split].trim_end();
                if !key.is_empty() && !contains_aggregate(key)? {
                    let rewritten = crate::aggregate_order::rewrite(key)?;
                    out.extend(chars[last..open + 1].iter());
                    out.push_str(prefix);
                    out.push_str(" ORDER BY ");
                    out.push_str(&rewritten);
                    out.push_str(&order[split..]);
                    out.push(')');
                    last = end;
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    if last == 0 {
        Ok(Cow::Borrowed(sql))
    } else {
        out.extend(chars[last..].iter());
        Ok(Cow::Owned(out))
    }
}

fn contains_aggregate(sql: &str) -> Result<bool, &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    for word in crate::recursive_sets::tokens(&chars)? {
        if [
            "SUM",
            "AVG",
            "MIN",
            "MAX",
            "COUNT",
            "COUNTIF",
            "ANY_VALUE",
            "ARRAY_AGG",
            "ARRAY_CONCAT_AGG",
            "STRING_AGG",
            "MIN_BY",
            "MAX_BY",
            "CORR",
            "COVAR_POP",
            "COVAR_SAMP",
            "VAR_POP",
            "VAR_SAMP",
            "STDDEV",
            "STDDEV_POP",
            "STDDEV_SAMP",
            "BIT_AND",
            "BIT_OR",
            "BIT_XOR",
            "LOGICAL_AND",
            "LOGICAL_OR",
            "APPROX_COUNT_DISTINCT",
            "APPROX_QUANTILES",
            "APPROX_TOP_COUNT",
            "APPROX_TOP_SUM",
        ]
        .contains(&word.word.as_str())
            && chars.get(crate::recursive_sets::skip_trivia(&chars, word.end)?) == Some(&'(')
        {
            return Ok(true);
        }
    }
    Ok(false)
}
