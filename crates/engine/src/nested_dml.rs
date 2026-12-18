use crate::{Engine, Error, Result, lex};

pub(super) fn rewrite(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    sql: &str,
) -> Result<Option<String>> {
    if !sql.contains('(') {
        return Ok(None);
    }
    let tokens = lex::tokens(sql, true);
    let is = |i: usize, word: &str| {
        tokens
            .get(i)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
    };
    if !is(0, "UPDATE") {
        return Ok(None);
    }
    let Some(((p, d, t), n)) = lex::table_reference(&tokens, 1, project, default) else {
        return Ok(None);
    };
    let n = if is(n, "SET") {
        n
    } else if is(n, "AS") && is(n + 2, "SET") {
        n + 2
    } else if is(n + 1, "SET") {
        n + 1
    } else {
        return Ok(None);
    };
    if !is(n + 1, "(") {
        return Ok(None);
    }
    let update = is(n + 2, "UPDATE");
    let insert = is(n + 2, "INSERT");
    if !update && !insert && !is(n + 2, "DELETE") {
        return Ok(None);
    }
    let Some(target) = tokens.get(n + 3) else {
        return Ok(None);
    };
    if target.quoted && sql.as_bytes()[target.start] != b'`' {
        return Ok(None);
    }
    let resource = engine.get_table(p, d, t)?;
    let field = resource["schema"]["fields"]
        .as_array()
        .and_then(|fields| {
            fields.iter().find(|f| {
                f["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(&target.text))
            })
        })
        .ok_or_else(|| Error::InvalidQuery("Unknown array field".into()))?;
    if field["mode"] != "REPEATED" {
        return Err(Error::InvalidQuery(format!(
            "Nested {} target must be an array",
            if update {
                "UPDATE"
            } else if insert {
                "INSERT"
            } else {
                "DELETE"
            }
        )));
    }
    if (update || insert) && matches!(field["type"].as_str(), Some("STRUCT" | "RECORD")) {
        return Ok(None);
    }
    let name = field["name"]
        .as_str()
        .ok_or_else(|| Error::InvalidQuery("Unknown array field".into()))?;
    if insert {
        let query_start = if is(n + 4, "SELECT") {
            Some((n + 4, false))
        } else if is(n + 4, "(") && is(n + 5, "SELECT") {
            Some((n + 5, true))
        } else {
            None
        };
        if let Some((start, parenthesized)) = query_start {
            let mut depth = if parenthesized { 2usize } else { 1usize };
            let mut close = None;
            for (i, token) in tokens.iter().enumerate().skip(start) {
                if token.quoted {
                    continue;
                }
                match token.text.as_str() {
                    "(" => depth += 1,
                    ")" => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(i);
                            break;
                        }
                    }
                    _ if depth == 1 && token.text.eq_ignore_ascii_case("ASSERT_ROWS_MODIFIED") => {
                        return Ok(None);
                    }
                    _ => {}
                }
            }
            let Some(close) = close else {
                return Ok(None);
            };
            if parenthesized && (close == 0 || !is(close - 1, ")")) {
                return Ok(None);
            }
            if tokens.get(close + 1).is_some_and(|t| {
                !t.quoted && (t.text == "," || t.text.eq_ignore_ascii_case("THEN"))
            }) {
                return Ok(None);
            }
            let end = if parenthesized {
                tokens[close - 1].start
            } else {
                tokens[close].start
            };
            let query = &sql[tokens[start].start..end];
            let field = format!("`{}`", name.replace('`', "\\`"));
            return Ok(Some(format!(
                "{} {field} = CASE WHEN {field} IS NULL THEN ERROR('Cannot execute nested INSERT on NULL array') ELSE ARRAY_CONCAT({field}, ARRAY({query})) END {}",
                &sql[..tokens[n].end],
                &sql[tokens[close].end..]
            )));
        }
        if !is(n + 4, "VALUES") {
            return Ok(None);
        }
        let mut i = n + 5;
        let mut values = Vec::new();
        loop {
            if !is(i, "(") {
                return Ok(None);
            }
            let start = i + 1;
            let mut depth = 1usize;
            i += 1;
            while let Some(token) = tokens.get(i) {
                if !token.quoted {
                    if depth == 1 && token.text == "," {
                        return Ok(None);
                    }
                    if token.text == "(" {
                        depth += 1;
                    }
                    if token.text == ")" {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
                i += 1;
            }
            if !is(i, ")") || i == start {
                return Ok(None);
            }
            values.push(&sql[tokens[start].start..tokens[i].start]);
            i += 1;
            if is(i, ",") {
                i += 1;
                continue;
            }
            if !is(i, ")")
                || tokens.get(i + 1).is_some_and(|t| {
                    !t.quoted && (t.text == "," || t.text.eq_ignore_ascii_case("THEN"))
                })
            {
                return Ok(None);
            }
            let field = format!("`{}`", name.replace('`', "\\`"));
            return Ok(Some(format!(
                "{} {field} = CASE WHEN {field} IS NULL THEN ERROR('Cannot execute nested INSERT on NULL array') ELSE ARRAY_CONCAT({field}, [{}]) END {}",
                &sql[..tokens[n].end],
                values.join(","),
                &sql[tokens[i].end..]
            )));
        }
    }
    let mut next = n + 4;
    let mut offset_alias = None;
    if is(next, "WITH") && is(next + 1, "OFFSET") {
        next += 2;
        if is(next, "AS") {
            let Some(alias) = tokens.get(next + 1) else {
                return Ok(None);
            };
            if alias.quoted && sql.as_bytes()[alias.start] != b'`' {
                return Ok(None);
            }
            offset_alias = Some(alias.text.as_str());
            next += 2;
        } else {
            offset_alias = Some("offset");
        }
    }
    let value_start = if update {
        if !is(next, "SET")
            || tokens.get(next + 1).is_none_or(|v| {
                !v.text.eq_ignore_ascii_case(&target.text)
                    || (v.quoted && sql.as_bytes()[v.start] != b'`')
            })
            || !is(next + 2, "=")
        {
            return Ok(None);
        }
        next += 3;
        Some(next)
    } else {
        None
    };
    let mut depth = 1usize;
    let mut where_index = None;
    let mut close = None;
    for (i, token) in tokens.iter().enumerate().skip(next) {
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
        if token.text.eq_ignore_ascii_case("SELECT") || (update && token.text == "?") {
            return Ok(None);
        }
        if depth == 1 && token.text.eq_ignore_ascii_case("WHERE") && where_index.is_none() {
            where_index = Some(i);
        }
    }
    let (Some(where_index), Some(close)) = (where_index, close) else {
        return Ok(None);
    };
    if (!update && where_index != next)
        || (update && where_index == next)
        || close == where_index + 1
        || tokens
            .get(close + 1)
            .is_some_and(|t| !t.quoted && (t.text == "," || t.text.eq_ignore_ascii_case("THEN")))
        || offset_alias.is_some_and(|alias| alias.eq_ignore_ascii_case(&target.text))
    {
        return Ok(None);
    }
    let (item, offset) = (0..128)
        .map(|i| {
            (
                format!("__bq_nested_item_{i}"),
                format!("__bq_nested_offset_{i}"),
            )
        })
        .find(|(item, offset)| {
            !tokens
                .iter()
                .any(|t| t.text.eq_ignore_ascii_case(item) || t.text.eq_ignore_ascii_case(offset))
        })
        .ok_or_else(|| Error::InvalidQuery("Nested DML identifier limit exceeded".into()))?;
    let replace = |start: usize, end: usize| {
        let mut expression = sql[tokens[start].start..tokens[end].start].to_owned();
        for (i, token) in tokens[start..end].iter().enumerate().rev() {
            if (!token.quoted || sql.as_bytes()[token.start] == b'`')
                && (i == 0 || !matches!(tokens[start + i - 1].text.as_str(), "." | "@"))
            {
                let replacement =
                    if offset_alias.is_some_and(|alias| token.text.eq_ignore_ascii_case(alias)) {
                        Some(&offset)
                    } else if token.text.eq_ignore_ascii_case(name) {
                        Some(&item)
                    } else {
                        None
                    };
                if let Some(replacement) = replacement {
                    expression.replace_range(
                        token.start - tokens[start].start..token.end - tokens[start].start,
                        replacement,
                    );
                }
            }
        }
        expression
    };
    let predicate = replace(where_index + 1, close);
    let field = format!("`{}`", name.replace('`', "\\`"));
    let body = if let Some(start) = value_start {
        let value = replace(start, where_index);
        format!(
            "SELECT CASE WHEN bq_internal.`countif_bool`(({predicate})) IS TRUE THEN ({value}) ELSE {item} END FROM UNNEST({field}) AS {item} WITH OFFSET AS {offset} ORDER BY {offset}"
        )
    } else {
        format!(
            "SELECT {item} FROM UNNEST({field}) AS {item} WITH OFFSET AS {offset} WHERE bq_internal.`countif_bool`(({predicate})) IS NOT TRUE ORDER BY {offset}"
        )
    };
    let operation = if update { "UPDATE" } else { "DELETE" };
    Ok(Some(format!(
        "{} {field} = CASE WHEN {field} IS NULL THEN ERROR('Cannot execute nested {operation} on NULL array') ELSE ARRAY({body}) END {}",
        &sql[..tokens[n].end],
        &sql[tokens[close].end..]
    )))
}
