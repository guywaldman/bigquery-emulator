use alloc::{borrow::Cow, format, string::ToString, vec::Vec};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql.contains(".*") {
        return Ok(Cow::Borrowed(sql));
    }
    let Some((prefix, select)) = crate::clause(sql, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((projection, from)) = crate::clause(select, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    let projection = projection.trim();
    if projection
        .get(..3)
        .is_some_and(|s| s.eq_ignore_ascii_case("AS "))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let (distinct, projection) = if projection
        .get(..9)
        .is_some_and(|s| s.eq_ignore_ascii_case("DISTINCT "))
    {
        ("DISTINCT ", projection[9..].trim_start())
    } else {
        ("", projection)
    };
    let chars: Vec<char> = format!("({projection})").chars().collect();
    let (items, _) = crate::function_args(&chars, 0)?;
    let mut changed = false;
    let mut output = Vec::with_capacity(items.len());
    for item in items {
        let expression = item.trim().strip_suffix(".*");
        if let Some(expr) = expression {
            let expr = expr.trim();
            let source = from.trim_start();
            let names_source = source
                .get(..expr.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(expr))
                && source
                    .get(expr.len()..)
                    .and_then(|s| s.chars().next())
                    .is_none_or(|c| c.is_whitespace() || c == ',' || c == ')');
            if !names_source && (expr.contains('.') || expr.ends_with(')') || expr.ends_with(']')) {
                changed = true;
                output.push(format!("unnest({expr})"));
                continue;
            }
        }
        output.push(item.to_string());
    }
    if !changed {
        return Ok(Cow::Borrowed(sql));
    }
    Ok(Cow::Owned(format!(
        "{prefix} SELECT {distinct}{} FROM {from}",
        output.join(", ")
    )))
}
