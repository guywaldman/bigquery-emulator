use arrow_schema::Schema;
use std::collections::{HashMap, HashSet};

pub(crate) fn names(schema: &Schema, sql: &str) -> Vec<String> {
    let mut quoted = None;
    let has_quoted_names = sql.contains('`');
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
            if identifier || quoted_name {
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
