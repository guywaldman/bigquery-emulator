use alloc::{borrow::Cow, format, string::ToString, vec::Vec};

pub(crate) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(5)
        .any(|part| part.eq_ignore_ascii_case(b"GROUP"))
    {
        return Ok(sql.into());
    }
    let Some((prefix, after_select)) = super::clause(sql, "SELECT") else {
        return Ok(sql.into());
    };
    let Some((projection, from)) = super::clause(after_select, "FROM") else {
        return Ok(sql.into());
    };
    let Some((source, after_group)) = super::clause(from, "GROUP BY") else {
        return Ok(sql.into());
    };
    let Some(after_all) = after_group.get(3..).filter(|_| {
        after_group
            .get(..3)
            .is_some_and(|s| s.eq_ignore_ascii_case("ALL"))
    }) else {
        return Ok(sql.into());
    };
    if after_all
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace() && c != ';')
    {
        return Ok(sql.into());
    }
    let chars: Vec<char> = format!("({projection})").chars().collect();
    let (items, _) = super::function_args(&chars, 0)?;
    if !items
        .iter()
        .any(|item| super::clause(item, "OVER").is_some())
    {
        return Ok(sql.into());
    }
    let mut keys = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let upper = item.to_ascii_uppercase();
        if super::clause(item, "OVER").is_some()
            || [
                "COUNT(",
                "SUM(",
                "MIN(",
                "MAX(",
                "AVG(",
                "ARRAY_AGG(",
                "STRING_AGG(",
            ]
            .iter()
            .any(|name| upper.trim_start().starts_with(name))
        {
            continue;
        }
        let expression = super::clause(item, "AS")
            .map_or_else(
                || item.split_ascii_whitespace().next().unwrap_or(""),
                |(expr, _)| expr,
            )
            .trim();
        if super::clause(item, "AS").is_none() {
            let mut parts = item.split_ascii_whitespace();
            parts.next();
            if let Some(alias) = parts.next()
                && (parts.next().is_some()
                    || !alias
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '`'))
            {
                return Ok(sql.into());
            }
        }
        if expression.is_empty()
            || !expression
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '`')
        {
            return Ok(sql.into());
        }
        keys.push((index + 1).to_string());
    }
    let group = if keys.is_empty() {
        "()".into()
    } else {
        keys.join(", ")
    };
    Ok(Cow::Owned(format!(
        "{prefix} SELECT {projection} FROM {source} GROUP BY {group} {after_all}"
    )))
}
