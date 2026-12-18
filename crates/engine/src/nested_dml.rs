use crate::{Engine, Error, Result, lex};

pub(super) fn rewrite(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    sql: &str,
) -> Result<Option<String>> {
    if !sql
        .as_bytes()
        .windows(6)
        .any(|w| w.eq_ignore_ascii_case(b"DELETE"))
    {
        return Ok(None);
    }
    let tokens = lex::tokens(sql, true);
    if !tokens
        .first()
        .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("UPDATE"))
    {
        return Ok(None);
    }
    let Some(((p, d, t), after_table)) = lex::table_reference(&tokens, 1, project, default) else {
        return Ok(None);
    };
    let is = |i: usize, word: &str| {
        tokens
            .get(i)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
    };
    if !is(after_table, "SET") || !is(after_table + 1, "(") || !is(after_table + 2, "DELETE") {
        return Ok(None);
    }
    let Some(target) = tokens.get(after_table + 3) else {
        return Ok(None);
    };
    let mut where_index = after_table + 4;
    let mut offset_alias: Option<&str> = None;
    if is(where_index, "WITH") && is(where_index + 1, "OFFSET") {
        where_index += 2;
        if is(where_index, "AS") {
            let Some(alias) = tokens.get(where_index + 1) else {
                return Ok(None);
            };
            if alias.quoted && sql.as_bytes()[alias.start] != b'`' {
                return Ok(None);
            }
            offset_alias = Some(&alias.text);
            where_index += 2;
        } else {
            offset_alias = Some("offset");
        }
    }
    if !is(where_index, "WHERE")
        || offset_alias.is_some_and(|alias| alias.eq_ignore_ascii_case(&target.text))
    {
        return Ok(None);
    }
    if target.quoted && sql.as_bytes()[target.start] != b'`' {
        return Ok(None);
    }
    let mut depth = 1usize;
    let mut close = None;
    for (i, token) in tokens.iter().enumerate().skip(where_index + 1) {
        if token.quoted {
            continue;
        }
        if token.text == "(" {
            depth += 1;
        }
        if token.text == ")" {
            depth -= 1;
            if depth == 0 {
                close = Some(i);
                break;
            }
        }
        if token.text.eq_ignore_ascii_case("SELECT") {
            return Ok(None);
        }
    }
    let Some(close) = close else {
        return Ok(None);
    };
    if close == where_index + 1
        || tokens
            .get(close + 1)
            .is_some_and(|t| !t.quoted && (t.text == "," || t.text.eq_ignore_ascii_case("THEN")))
    {
        return Ok(None);
    }
    let resource = engine.get_table(p, d, t)?;
    let field = resource["schema"]["fields"]
        .as_array()
        .and_then(|fields| {
            fields.iter().find(|f| {
                f["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&target.text))
            })
        })
        .ok_or_else(|| Error::InvalidQuery("Unknown array field".into()))?;
    if field["mode"].as_str() != Some("REPEATED") {
        return Err(Error::InvalidQuery(
            "Nested DELETE target must be an array".into(),
        ));
    }
    let name = field["name"]
        .as_str()
        .ok_or_else(|| Error::InvalidQuery("Unknown array field".into()))?;
    let mut suffix = 0usize;
    let (item, offset) = loop {
        let item = format!("__bq_nested_item_{suffix}");
        let offset = format!("__bq_nested_offset_{suffix}");
        if !tokens.iter().any(|token| {
            token.text.eq_ignore_ascii_case(&item) || token.text.eq_ignore_ascii_case(&offset)
        }) {
            break (item, offset);
        }
        suffix += 1;
        if suffix > 128 {
            return Err(Error::InvalidQuery(
                "Nested DELETE identifier limit exceeded".into(),
            ));
        }
    };
    let start = tokens[where_index].end;
    let mut predicate = sql[start..tokens[close].start].to_owned();
    for (i, token) in tokens[where_index + 1..close].iter().enumerate().rev() {
        let previous = if i == 0 {
            None
        } else {
            tokens.get(where_index + i)
        };
        if (!token.quoted || sql.as_bytes()[token.start] == b'`')
            && previous.is_none_or(|p| p.text != "." && p.text != "@")
        {
            if offset_alias.is_some_and(|alias| token.text.eq_ignore_ascii_case(alias)) {
                predicate.replace_range(token.start - start..token.end - start, &offset);
            } else if token.text.eq_ignore_ascii_case(name) {
                predicate.replace_range(token.start - start..token.end - start, &item);
            }
        }
    }
    let field = format!("`{}`", name.replace('`', "\\`"));
    Ok(Some(format!(
        "{} {field} = CASE WHEN {field} IS NULL THEN ERROR('Cannot execute nested DELETE on NULL array') ELSE ARRAY(SELECT {item} FROM UNNEST({field}) AS {item} WITH OFFSET AS {offset} WHERE bq_internal.`countif_bool`(({predicate})) IS NOT TRUE ORDER BY {offset}) END {}",
        &sql[..tokens[after_table].end],
        &sql[tokens[close].end..]
    )))
}
