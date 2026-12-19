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
    let struct_fields = if matches!(field["type"].as_str(), Some("STRUCT" | "RECORD")) {
        field["fields"].as_array()
    } else {
        None
    };
    if insert && struct_fields.is_some() {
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
    let mut update_field = None;
    let value_start = if update {
        if !is(next, "SET") {
            return Ok(None);
        }
        next += 1;
        if let Some(fields) = struct_fields {
            if tokens
                .get(next)
                .is_some_and(|v| v.text.eq_ignore_ascii_case(&target.text))
                && is(next + 1, ".")
            {
                next += 2;
            }
            let Some(candidate) = tokens.get(next) else {
                return Ok(None);
            };
            let Some(field) = fields.iter().find(|field| {
                field["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(&candidate.text))
            }) else {
                return Ok(None);
            };
            update_field = field["name"].as_str();
            next += 1;
            if !is(next, "=") {
                return Ok(None);
            }
            next += 1;
        } else {
            if tokens.get(next).is_none_or(|v| {
                !v.text.eq_ignore_ascii_case(&target.text)
                    || (v.quoted && sql.as_bytes()[v.start] != b'`')
            }) || !is(next + 1, "=")
            {
                return Ok(None);
            }
            next += 2;
        }
        Some(next)
    } else {
        None
    };
    let mut depth = 1usize;
    let mut where_index = None;
    let mut assertion_index = None;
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
        if depth == 1 && token.text.eq_ignore_ascii_case("ASSERT_ROWS_MODIFIED") {
            assertion_index = Some(i);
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
    let assertion = if let Some(index) = assertion_index {
        if index <= where_index + 1 {
            return Ok(None);
        }
        let expression = &tokens[index + 1..close];
        let valid = match expression {
            [number] => {
                !number.quoted
                    && (number.text.bytes().all(|c| c.is_ascii_digit())
                        || number.text.eq_ignore_ascii_case("NULL"))
            }
            [sign, number] if !sign.quoted && !number.quoted => {
                (matches!(sign.text.as_str(), "+" | "-")
                    && number.text.bytes().all(|c| c.is_ascii_digit()))
                    || (sign.text == "@"
                        && number
                            .text
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'_'))
            }
            _ => false,
        };
        if !valid {
            return Ok(None);
        }
        Some(sql[tokens[index].end..tokens[close].start].trim())
    } else {
        None
    };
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
    let replace = |start: usize, end: usize, item: &str, offset: &str| {
        let mut expression = sql[tokens[start].start..tokens[end].start].to_owned();
        for (i, token) in tokens[start..end].iter().enumerate().rev() {
            if (!token.quoted || sql.as_bytes()[token.start] == b'`')
                && (i == 0
                    || (!matches!(tokens[start + i - 1].text.as_str(), "." | "@")
                        && !tokens[start + i - 1].text.eq_ignore_ascii_case("AS")))
            {
                let replacement =
                    if offset_alias.is_some_and(|alias| token.text.eq_ignore_ascii_case(alias)) {
                        Some(offset.to_owned())
                    } else if token.text.eq_ignore_ascii_case(name) {
                        Some(item.to_owned())
                    } else if (token.quoted
                        || ![
                            "TRUE", "FALSE", "NULL", "AND", "OR", "NOT", "IS", "CASE", "WHEN",
                            "THEN", "ELSE", "END",
                        ]
                        .iter()
                        .any(|word| token.text.eq_ignore_ascii_case(word)))
                        && struct_fields.is_some_and(|fields| {
                            fields.iter().any(|field| {
                                field["name"]
                                    .as_str()
                                    .is_some_and(|name| name.eq_ignore_ascii_case(&token.text))
                            })
                        })
                        && !tokens
                            .get(start + i + 1)
                            .is_some_and(|next| next.text == "(")
                    {
                        Some(format!("{item}.`{}`", token.text.replace('`', "\\`")))
                    } else {
                        None
                    };
                if let Some(replacement) = replacement {
                    expression.replace_range(
                        token.start - tokens[start].start..token.end - tokens[start].start,
                        &replacement,
                    );
                }
            }
        }
        expression
    };
    let predicate = replace(
        where_index + 1,
        assertion_index.unwrap_or(close),
        &item,
        &offset,
    );
    let field = format!("`{}`", name.replace('`', "\\`"));
    let body = if let Some(start) = value_start {
        let mut value = replace(start, where_index, &item, &offset);
        if let (Some(fields), Some(update_field)) = (struct_fields, update_field) {
            let members = fields
                .iter()
                .map(|field| {
                    let name = field["name"].as_str().unwrap_or("");
                    let quoted = format!("`{}`", name.replace('`', "\\`"));
                    if name.eq_ignore_ascii_case(update_field) {
                        format!("({value}) AS {quoted}")
                    } else {
                        format!("{item}.{quoted} AS {quoted}")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            value = format!("IF({item} IS NULL, NULL, STRUCT({members}))");
        }
        format!(
            "SELECT CASE WHEN bq_internal.`countif_bool`(({predicate})) IS TRUE THEN ({value}) ELSE {item} END FROM UNNEST({field}) AS {item} WITH OFFSET AS {offset} ORDER BY {offset}"
        )
    } else {
        format!(
            "SELECT {item} FROM UNNEST({field}) AS {item} WITH OFFSET AS {offset} WHERE bq_internal.`countif_bool`(({predicate})) IS NOT TRUE ORDER BY {offset}"
        )
    };
    let operation = if update { "UPDATE" } else { "DELETE" };
    let value = if let Some(expected) = assertion {
        let state = format!("{item}_state");
        let row = format!("{item}_row");
        let hit = format!("{item}_hit");
        let saved = format!("{item}_value");
        let position = format!("{offset}_value");
        if tokens.iter().any(|t| {
            [&state, &row, &hit, &saved, &position]
                .iter()
                .any(|name| t.text.eq_ignore_ascii_case(name))
        }) {
            return Ok(None);
        }
        let saved_item = format!("{row}.{saved}");
        let saved_offset = format!("{row}.{position}");
        let selected = format!("{row}.{hit}");
        let count = format!("(SELECT COUNTIF({selected}) FROM UNNEST({state}) AS {row})");
        let values = if let Some(start) = value_start {
            let mut value = replace(start, where_index, &saved_item, &saved_offset);
            if let (Some(fields), Some(update_field)) = (struct_fields, update_field) {
                let members = fields
                    .iter()
                    .map(|field| {
                        let name = field["name"].as_str().unwrap_or("");
                        let quoted = format!("`{}`", name.replace('`', "\\`"));
                        if name.eq_ignore_ascii_case(update_field) {
                            format!("({value}) AS {quoted}")
                        } else {
                            format!("{saved_item}.{quoted} AS {quoted}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                value = format!("IF({saved_item} IS NULL, NULL, STRUCT({members}))");
            }
            format!(
                "SELECT IF({selected}, ({value}), {saved_item}) FROM UNNEST({state}) AS {row} ORDER BY {saved_offset}"
            )
        } else {
            format!(
                "SELECT {saved_item} FROM UNNEST({state}) AS {row} WHERE NOT {selected} ORDER BY {saved_offset}"
            )
        };
        format!(
            "(SELECT IF(({expected}) IS NULL, ERROR('ASSERT_ROWS_MODIFIED must be non-NULL'), IF({count} = ({expected}), ARRAY({values}), ERROR(FORMAT('ASSERT_ROWS_MODIFIED expected %d array elements modified, but found %d', ({expected}), {count})))) FROM UNNEST([STRUCT(ARRAY(SELECT AS STRUCT {item} AS {saved}, {offset} AS {position}, (({predicate}) IS TRUE) AS {hit} FROM UNNEST({field}) AS {item} WITH OFFSET AS {offset} ORDER BY {offset}) AS {state})]))"
        )
    } else {
        format!("ARRAY({body})")
    };
    Ok(Some(format!(
        "{} {field} = CASE WHEN {field} IS NULL THEN ERROR('Cannot execute nested {operation} on NULL array') ELSE {value} END {}",
        &sql[..tokens[n].end],
        &sql[tokens[close].end..]
    )))
}
