use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(super) fn rewrite(order: &str) -> Result<String, &'static str> {
    let chars: Vec<char> = format!("({order})").chars().collect();
    let (terms, _) = crate::lexer::function_args(&chars, 0)?;
    let mut result = Vec::with_capacity(terms.len());
    for term in terms {
        let mut expression = term.trim_end();
        let mut suffix = "";
        for word in ["NULLS FIRST", "NULLS LAST"] {
            if let Some(prefix) = strip_suffix(expression, word) {
                suffix = &term[prefix.trim_end().len()..];
                expression = prefix.trim_end();
                break;
            }
        }
        for word in ["ASC", "DESC"] {
            if let Some(prefix) = strip_suffix(expression, word) {
                let start = prefix.trim_end().len();
                suffix = &term[start..];
                expression = prefix.trim_end();
                break;
            }
        }
        if expression.is_empty() {
            return Err("invalid aggregate ordering");
        }
        let collated = expression
            .as_bytes()
            .windows(7)
            .any(|part| part.eq_ignore_ascii_case(b"COLLATE"))
            && crate::recursive_sets::tokens(&expression.chars().collect::<Vec<_>>())?
                .iter()
                .any(|word| word.word == "COLLATE");
        if collated {
            result.push(term.to_string());
        } else {
            result.push(format!("bq_internal.`sort_key`({expression}\n){suffix}"));
        }
    }
    Ok(result.join(", "))
}

fn strip_suffix<'a>(value: &'a str, suffix: &str) -> Option<&'a str> {
    let start = value.len().checked_sub(suffix.len())?;
    if start == 0
        || !value.as_bytes()[start - 1].is_ascii_whitespace()
        || !value[start..].eq_ignore_ascii_case(suffix)
    {
        return None;
    }
    Some(&value[..start])
}
