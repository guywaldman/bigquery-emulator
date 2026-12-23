use alloc::vec::Vec;

pub(super) fn safe_operand(value: &str) -> bool {
    let value = value.trim();
    if value.split('.').all(|part| {
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    }) {
        return true;
    }
    let Some(open) = value.find('(') else {
        return false;
    };
    if !value[..open].trim().eq_ignore_ascii_case("CAST") {
        return false;
    }
    let chars: Vec<char> = value.chars().collect();
    if super::function_args(&chars, open)
        .ok()
        .is_none_or(|(_, end)| end != chars.len())
    {
        return false;
    }
    let Some((literal, typ)) = super::clause(&value[open + 1..value.len() - 1], "AS") else {
        return false;
    };
    if !["DOUBLE", "FLOAT64"]
        .iter()
        .any(|t| typ.eq_ignore_ascii_case(t))
    {
        return false;
    }
    let literal: Vec<char> = literal.trim().chars().collect();
    matches!(literal.first(), Some('\'' | '"'))
        && super::skip_quoted(&literal, 0) == Some(literal.len())
}

pub(super) fn has_checked_binary(upper: &str) -> bool {
    [
        "BQ_INTERNAL.`COVAR_POP_CHECKED`(",
        "BQ_INTERNAL.`COVAR_SAMP_CHECKED`(",
        "BQ_INTERNAL.`CORR_CHECKED`(",
        "BQ_INTERNAL.\"COVAR_POP_CHECKED\"(",
        "BQ_INTERNAL.\"COVAR_SAMP_CHECKED\"(",
        "BQ_INTERNAL.\"CORR_CHECKED\"(",
    ]
    .iter()
    .any(|name| upper.contains(name))
}
