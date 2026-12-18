use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn qualified_replacements(value: &str) -> Result<bool, &'static str> {
    let chars: Vec<char> = value.chars().collect();
    let tokens = crate::recursive_sets::tokens(&chars)?;
    let Some(start) = tokens
        .iter()
        .position(|t| t.depth == 0 && t.word == "REPLACE")
    else {
        return Ok(true);
    };
    for (i, token) in tokens.iter().enumerate().skip(start + 1) {
        if [
            "AS", "TRUE", "FALSE", "NULL", "CASE", "WHEN", "THEN", "ELSE", "END", "AND", "OR",
            "NOT",
        ]
        .contains(&token.word.as_str())
        {
            continue;
        }
        if i > 0 && tokens[i - 1].word == "AS" {
            continue;
        }
        let before = chars[..token.start]
            .iter()
            .rev()
            .find(|c| !c.is_whitespace());
        let after = chars[token.end..].iter().find(|c| !c.is_whitespace());
        if before == Some(&'.') || after == Some(&'.') || after == Some(&'(') {
            continue;
        }
        return Ok(false);
    }
    Ok(true)
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql.contains(".*") {
        return Ok(Cow::Borrowed(sql));
    }
    let Some((prefix, select)) = crate::clause(sql, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    let (projection, from) =
        crate::clause(select, "FROM").map_or((select, None), |(p, f)| (p, Some(f)));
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
    let (projection, semicolon) = projection
        .strip_suffix(';')
        .map_or((projection, ""), |p| (p.trim_end(), ";"));
    let chars: Vec<char> = format!("({projection})").chars().collect();
    let (items, _) = crate::function_args(&chars, 0)?;
    let single = items.len() == 1;
    let mut changed = false;
    let mut output = Vec::with_capacity(items.len());
    let mut lateral = Vec::new();
    for item in items {
        let Some(star) = item.find(".*") else {
            output.push(item);
            continue;
        };
        let expr = item[..star].trim();
        let modifier = item[star + 2..].trim();
        let names_source = from.is_some_and(|from| {
            let source = from.trim_start();
            source
                .get(..expr.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(expr))
                && source
                    .get(expr.len()..)
                    .and_then(|s| s.chars().next())
                    .is_none_or(|c| c.is_whitespace() || c == ',' || c == ')')
        });
        if names_source || !(expr.contains('.') || expr.ends_with(')') || expr.ends_with(']')) {
            output.push(item);
            continue;
        }
        if modifier.is_empty() {
            changed = true;
            output.push(format!("unnest({expr})"));
            continue;
        }
        let supported = from.is_some_and(|from| {
            ![
                "WHERE",
                "GROUP BY",
                "HAVING",
                "QUALIFY",
                "WINDOW",
                "ORDER BY",
                "UNION",
                "INTERSECT",
                "EXCEPT",
            ]
            .iter()
            .any(|word| crate::clause(from, word).is_some())
        });
        if !single || !supported || !qualified_replacements(modifier)? {
            output.push(item);
            continue;
        }
        let mut alias = "__bq_struct_star".to_string();
        while sql.to_ascii_lowercase().contains(&alias) {
            alias.push('_');
        }
        changed = true;
        lateral.push(format!("CROSS JOIN (SELECT unnest({expr})) AS {alias}"));
        output.push(format!("{alias}.* {modifier}"));
    }
    if !changed {
        return Ok(Cow::Borrowed(sql));
    }
    let source = from.map_or_else(String::new, |from| {
        format!(" FROM {from} {}", lateral.join(" "))
    });
    Ok(Cow::Owned(format!(
        "{prefix} SELECT {distinct}{}{source}{semicolon}",
        output.join(", ")
    )))
}
