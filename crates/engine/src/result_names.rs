use arrow_schema::Schema;
use std::collections::{HashMap, HashSet};

fn pivot_star(sql: &str) -> bool {
    let tokens = crate::lex::tokens(sql, false);
    let mut depth = 0usize;
    let mut star = false;
    let mut in_pivot = false;
    let mut in_values = false;
    let mut null_value = false;
    for (i, token) in tokens.iter().enumerate() {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" => depth += 1,
            ")" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    in_pivot = false;
                }
            }
            _ if depth == 0 && token.text.eq_ignore_ascii_case("SELECT") => {
                star = tokens.get(i + 1).is_some_and(|t| t.text == "*")
                    && tokens
                        .get(i + 2)
                        .is_some_and(|t| t.text.eq_ignore_ascii_case("FROM"));
            }
            _ if depth == 0 && token.text.eq_ignore_ascii_case("PIVOT") => in_pivot = true,
            _ if in_pivot && depth == 1 && token.text.eq_ignore_ascii_case("IN") => {
                in_values = true
            }
            _ if in_pivot
                && in_values
                && depth == 2
                && token.text.eq_ignore_ascii_case("NULL")
                && tokens
                    .get(i + 1)
                    .is_some_and(|t| matches!(t.text.as_str(), "," | ")")) =>
            {
                null_value = true
            }
            _ => {}
        }
    }
    star && null_value
}

pub(crate) fn names(schema: &Schema, sql: &str) -> Vec<String> {
    let mut quoted = None;
    let has_quoted_names = sql.contains('`');
    let mut generated_pivot_names = None;
    let base: Vec<String> = schema
        .fields()
        .iter()
        .enumerate()
        .map(|(i, field)| {
            let name = field.name();
            let mut chars = name.chars();
            let identifier = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
                && chars.all(|c| c.is_alphanumeric() || c == '_')
                && !matches!(
                    name.to_ascii_uppercase().as_str(),
                    "NULL" | "TRUE" | "FALSE"
                );
            let quoted_name = !identifier
                && has_quoted_names
                && quoted
                    .get_or_insert_with(|| {
                        crate::lex::tokens(sql, true)
                            .into_iter()
                            .filter(|token| token.quoted && sql.as_bytes()[token.start] == b'`')
                            .map(|token| token.text.to_ascii_lowercase())
                            .collect::<HashSet<_>>()
                    })
                    .contains(&name.to_ascii_lowercase());
            let pivot_name = name.eq_ignore_ascii_case("NULL")
                && !schema
                    .fields()
                    .iter()
                    .any(|field| field.name().eq_ignore_ascii_case("NULL_1"))
                && *generated_pivot_names.get_or_insert_with(|| pivot_star(sql));
            if identifier || quoted_name || pivot_name {
                name.clone()
            } else {
                format!("f{i}_")
            }
        })
        .collect();
    let reserved: HashSet<_> = base.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut suffixes = HashMap::new();
    base.into_iter()
        .map(|name| {
            let next = suffixes.entry(name.to_ascii_lowercase()).or_insert(0usize);
            if *next == 0 {
                *next = 1;
                return name;
            }
            loop {
                let candidate = format!("{name}_{next}");
                *next += 1;
                if !reserved.contains(&candidate.to_ascii_lowercase()) {
                    return candidate;
                }
            }
        })
        .collect()
}
