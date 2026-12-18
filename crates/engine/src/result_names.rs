use arrow_schema::Schema;
use std::collections::HashSet;

pub(crate) fn names(schema: &Schema, sql: &str) -> Vec<String> {
    let mut quoted = None;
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
                && sql.contains('`')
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
    let mut used = HashSet::new();
    base.into_iter()
        .map(|name| {
            if used.insert(name.to_ascii_lowercase()) {
                return name;
            }
            for n in 1usize.. {
                let candidate = format!("{name}_{n}");
                let key = candidate.to_ascii_lowercase();
                if !reserved.contains(&key) && used.insert(key) {
                    return candidate;
                }
            }
            unreachable!()
        })
        .collect()
}
