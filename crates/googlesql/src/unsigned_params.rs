use alloc::{borrow::Cow, format, string::String, vec::Vec};

pub(super) fn rewrite<'a>(
    sql: &'a str,
    parameter_type: &dyn Fn(&crate::Parameter) -> Result<Option<String>, &'static str>,
) -> Result<Cow<'a, str>, &'static str> {
    if !sql.contains(['@', '?']) {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut changes = Vec::new();
    let mut i = 0;
    let mut check = 0;
    let mut positional = 0usize;
    while i < chars.len() {
        if i >= check {
            crate::cancellation::check()?;
            check = i.saturating_add(1024);
        }
        if let Some(end) = crate::skip_comment(&chars, i)? {
            i = end;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = crate::skip_quoted(&chars, i).ok_or("unterminated quote")?;
            continue;
        }
        if chars[i] == '?' {
            if parameter_type(&crate::Parameter::Positional(positional))?
                .is_some_and(|t| t.eq_ignore_ascii_case("UBIGINT"))
            {
                changes.push((i, i + 1, "CAST(? AS UINT64)".into()));
            }
            positional += 1;
            i += 1;
            continue;
        }
        if chars[i] != '@' {
            i += 1;
            continue;
        }
        if chars.get(i + 1) == Some(&'@') {
            i += 2;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            continue;
        }
        let start = i;
        i += 1;
        let name = if chars.get(i) == Some(&'`') {
            let end = crate::skip_quoted(&chars, i).ok_or("invalid named parameter")?;
            let name: String = chars[i + 1..end - 1].iter().collect();
            i = end;
            name.replace("\\`", "`")
        } else {
            let name_start = i;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            if i == name_start {
                continue;
            }
            chars[name_start..i].iter().collect()
        };
        if parameter_type(&crate::Parameter::Named(name))?
            .is_some_and(|t| t.eq_ignore_ascii_case("UBIGINT"))
        {
            let token: String = chars[start..i].iter().collect();
            changes.push((start, i, format!("CAST({token} AS UINT64)")));
        }
    }
    if changes.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    let mut result = String::new();
    let mut previous = 0;
    for (start, end, replacement) in changes {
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
    use crate::Parameter;
    use alloc::string::String;

    #[test]
    fn only_rewrites_typed_parameters_outside_quotes_and_comments() {
        let types = |p: &Parameter| {
            Ok(match p {
                Parameter::Named(name) if name == "u" || name == "space name" => {
                    Some(String::from("UBIGINT"))
                }
                Parameter::Positional(0) => Some(String::from("UBIGINT")),
                _ => None,
            })
        };
        let sql = "SELECT @u, @`space name`, ?, '@u ?', @@time_zone -- @u ?\n";
        assert_eq!(
            rewrite(sql, &types).unwrap(),
            "SELECT CAST(@u AS UINT64), CAST(@`space name` AS UINT64), CAST(? AS UINT64), '@u ?', @@time_zone -- @u ?\n"
        );
    }
}
