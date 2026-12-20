use crate::{QueryCancellation, Result, lex};
use duckdb::Connection;
use duckdb::core::{LogicalTypeHandle, LogicalTypeId};

fn same_shape(a: &LogicalTypeHandle, b: &LogicalTypeHandle, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    if a.id() == LogicalTypeId::SqlNull || b.id() == LogicalTypeId::SqlNull {
        return true;
    }
    match (a.id(), b.id()) {
        (LogicalTypeId::Struct, LogicalTypeId::Struct) => {
            a.num_children() == b.num_children()
                && (0..a.num_children()).all(|i| {
                    a.child_name(i).eq_ignore_ascii_case(&b.child_name(i))
                        && same_shape(&a.child(i), &b.child(i), depth + 1)
                })
        }
        (LogicalTypeId::List, LogicalTypeId::List) => {
            same_shape(&a.child(0), &b.child(0), depth + 1)
        }
        (LogicalTypeId::Struct | LogicalTypeId::List, _)
        | (_, LogicalTypeId::Struct | LogicalTypeId::List) => false,
        _ => true,
    }
}

fn project_path(
    root: &str,
    list_type: &LogicalTypeHandle,
    fields: &[&str],
    cancel: Option<&QueryCancellation>,
) -> Result<Option<String>> {
    if list_type.id() != LogicalTypeId::List {
        return Ok(None);
    }
    let mut element_type = list_type.child(0);
    let mut expression = root.to_owned();
    for field in fields {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        if element_type.id() != LogicalTypeId::Struct {
            return Ok(None);
        }
        let Some(index) = (0..element_type.num_children())
            .find(|i| element_type.child_name(*i).eq_ignore_ascii_case(field))
        else {
            return Ok(None);
        };
        let next_type = element_type.child(index);
        expression = format!(
            "list_transform(({expression}), lambda __bq_array_path: __bq_array_path.{})",
            googlesql::ident(field)
        );
        if next_type.id() == LogicalTypeId::List {
            expression = format!("flatten({expression})");
            element_type = next_type.child(0);
        } else {
            element_type = next_type;
        }
    }
    Ok(Some(expression))
}

fn bind_root(
    db: &Connection,
    sql: &str,
    tokens: &[lex::Token],
    function: usize,
    root: &str,
) -> Option<LogicalTypeHandle> {
    if let Ok(stmt) = db.prepare(&format!("SELECT {root}")) {
        return Some(stmt.column_logical_type(0));
    }
    let mut depth = 0usize;
    let mut depths = Vec::with_capacity(function + 1);
    let mut enclosing = Vec::new();
    for (i, token) in tokens[..=function].iter().enumerate() {
        if !token.quoted && matches!(token.text.as_str(), ")" | "]" | "}") {
            depth = depth.saturating_sub(1);
            enclosing.pop();
        }
        depths.push(depth);
        if !token.quoted && matches!(token.text.as_str(), "(" | "[" | "{") {
            enclosing.push((depth, i));
            depth += 1;
        }
    }
    for scope in (0..=depths[function]).rev() {
        let mut end = if scope == depths[function] {
            function
        } else if let Some((_, open)) = enclosing.iter().rev().find(|(level, _)| *level == scope) {
            *open
        } else {
            continue;
        };
        if tokens[end].text == "(" && end > 0 && tokens[end - 1].text.eq_ignore_ascii_case("UNNEST")
        {
            end -= 1;
        }
        while end >= 2
            && tokens[end - 1].text == "("
            && tokens[end - 2].text.eq_ignore_ascii_case("UNNEST")
        {
            end -= 2;
        }
        let Some(from) = (0..end).rev().find(|&i| {
            depths[i] == scope && !tokens[i].quoted && tokens[i].text.eq_ignore_ascii_case("FROM")
        }) else {
            continue;
        };
        while end > from + 1
            && !tokens[end - 1].quoted
            && (tokens[end - 1].text == ","
                || ["JOIN", "CROSS", "LEFT", "INNER", "OUTER", "LATERAL"]
                    .iter()
                    .any(|word| tokens[end - 1].text.eq_ignore_ascii_case(word)))
        {
            end -= 1;
        }
        if end <= from + 1 {
            continue;
        }
        let from_clause = &sql[tokens[from].start..tokens[end - 1].end];
        let statement = format!("SELECT {root} {from_clause} LIMIT 0");
        if let Ok(stmt) = db.prepare(&statement) {
            return Some(stmt.column_logical_type(0));
        }
    }
    let scope = depths[function];
    let mut depth = scope;
    let mut from = None;
    let mut end = tokens.len();
    for (i, token) in tokens.iter().enumerate().skip(function + 1) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" if depth == scope => {
                end = i;
                break;
            }
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            _ if depth == scope && from.is_none() && token.text.eq_ignore_ascii_case("FROM") => {
                from = Some(i)
            }
            _ if depth == scope
                && from.is_some()
                && [
                    "WHERE",
                    "GROUP",
                    "HAVING",
                    "QUALIFY",
                    "ORDER",
                    "LIMIT",
                    "UNION",
                    "EXCEPT",
                    "INTERSECT",
                ]
                .iter()
                .any(|word| token.text.eq_ignore_ascii_case(word)) =>
            {
                end = i;
                break;
            }
            _ => {}
        }
    }
    if let Some(from) = from.filter(|from| *from + 1 < end) {
        let from_clause = &sql[tokens[from].start..tokens[end - 1].end];
        if let Ok(stmt) = db.prepare(&format!("SELECT {root} {from_clause} LIMIT 0")) {
            return Some(stmt.column_logical_type(0));
        }
    }
    None
}

fn compatible_literal(
    db: &Connection,
    sql: &str,
    tokens: &[lex::Token],
    start: usize,
    end: usize,
    element_type: &LogicalTypeHandle,
    cancel: Option<&QueryCancellation>,
) -> Result<bool> {
    let mut pieces = Vec::new();
    let mut piece_start = tokens[start].end;
    let mut depth = 0usize;
    for token in &tokens[start + 1..end] {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "," if depth == 0 => {
                pieces.push(&sql[piece_start..token.start]);
                piece_start = token.end;
            }
            _ => {}
        }
    }
    pieces.push(&sql[piece_start..tokens[end].start]);
    if pieces.len() > 16 {
        return Ok(false);
    }
    for piece in pieces {
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        if piece.trim().is_empty() {
            continue;
        }
        let Ok(stmt) = db.prepare(&format!("SELECT {piece}")) else {
            return Ok(false);
        };
        if !same_shape(element_type, &stmt.column_logical_type(0), 0) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn indexed_path(
    db: &Connection,
    sql: &str,
    tokens: &[lex::Token],
    function: usize,
    cancel: Option<&QueryCancellation>,
) -> Result<Option<(usize, String)>> {
    let start = function + 2;
    if !tokens
        .get(start)
        .is_some_and(|t| t.text.eq_ignore_ascii_case("bq_internal"))
        || !tokens.get(start + 1).is_some_and(|t| t.text == ".")
    {
        return Ok(None);
    }
    let Some(method) = tokens.get(start + 2) else {
        return Ok(None);
    };
    let method_name = method.text.trim_matches(['`', '"']);
    if ![
        "array_offset",
        "array_ordinal",
        "array_safe_offset",
        "array_safe_ordinal",
    ]
    .iter()
    .any(|name| method_name.eq_ignore_ascii_case(name))
        || !tokens.get(start + 3).is_some_and(|t| t.text == "(")
    {
        return Ok(None);
    }
    let mut depth = 0usize;
    let mut dots = Vec::new();
    let mut comma = None;
    let mut close = None;
    for (i, t) in tokens.iter().enumerate().skip(start + 4) {
        if t.quoted {
            continue;
        }
        match t.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" if depth == 0 => {
                close = Some(i);
                break;
            }
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "." if depth == 0 && comma.is_none() => dots.push(i),
            "," if depth == 0 && comma.is_none() => comma = Some(i),
            _ => {}
        }
    }
    let (Some(comma), Some(close)) = (comma, close) else {
        return Ok(None);
    };
    let mut end = close + 1;
    let mut tail = Vec::new();
    while tokens.get(end).is_some_and(|t| t.text == ".") {
        let Some(field) = tokens.get(end + 1) else {
            return Ok(None);
        };
        if field.quoted
            || !field
                .text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Ok(None);
        }
        tail.push(field.text.as_str());
        end += 2;
    }
    if !tokens.get(end).is_some_and(|t| t.text == ")") {
        return Ok(None);
    }
    for dot in dots {
        let mut fields = Vec::new();
        let mut j = dot;
        while j + 1 < comma && tokens[j].text == "." {
            let field = &tokens[j + 1];
            if field.quoted
                || !field
                    .text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                break;
            }
            fields.push(field.text.as_str());
            j += 2;
        }
        if j != comma || fields.is_empty() {
            continue;
        }
        let root = &sql[tokens[start + 4].start..tokens[dot].start];
        if root.contains('?') {
            continue;
        }
        let Some(root_type) = bind_root(db, sql, tokens, function, root) else {
            continue;
        };
        if root_type.id() != LogicalTypeId::List {
            continue;
        }
        if tokens[start + 4].text == "["
            && (tokens[dot - 1].text != "]"
                || !compatible_literal(
                    db,
                    sql,
                    tokens,
                    start + 4,
                    dot - 1,
                    &root_type.child(0),
                    cancel,
                )?)
        {
            continue;
        }
        let mut element_type = root_type.child(0);
        let mut expression = root.to_owned();
        for (position, field) in fields.iter().enumerate() {
            if element_type.id() != LogicalTypeId::Struct {
                return Ok(None);
            }
            let Some(index) = (0..element_type.num_children())
                .find(|i| element_type.child_name(*i).eq_ignore_ascii_case(field))
            else {
                return Ok(None);
            };
            let next = element_type.child(index);
            let projection = format!("__bq_array_path.{}", googlesql::ident(field));
            if position + 1 == fields.len() {
                if next.id() != LogicalTypeId::List {
                    return Ok(None);
                }
                let index = &sql[tokens[comma].end..tokens[close].start];
                expression = format!(
                    "list_transform(({expression}), lambda __bq_array_path: bq_internal.{}({projection}, {index}))",
                    googlesql::ident(method_name)
                );
                element_type = next.child(0);
            } else {
                expression =
                    format!("list_transform(({expression}), lambda __bq_array_path: {projection})");
                if next.id() == LogicalTypeId::List {
                    expression = format!("flatten({expression})");
                    element_type = next.child(0);
                } else {
                    element_type = next;
                }
            }
        }
        for field in tail {
            if let Some(cancel) = cancel {
                cancel.check()?;
            }
            if element_type.id() != LogicalTypeId::Struct {
                return Ok(None);
            }
            let Some(index) = (0..element_type.num_children())
                .find(|i| element_type.child_name(*i).eq_ignore_ascii_case(field))
            else {
                return Ok(None);
            };
            let next = element_type.child(index);
            expression = format!(
                "list_transform(({expression}), lambda __bq_array_path: __bq_array_path.{})",
                googlesql::ident(field)
            );
            if next.id() == LogicalTypeId::List {
                expression = format!("flatten({expression})");
                element_type = next.child(0);
            } else {
                element_type = next;
            }
        }
        return Ok(Some((end, expression)));
    }
    Ok(None)
}

pub(super) fn rewrite(
    db: &Connection,
    sql: &str,
    cancel: Option<&QueryCancellation>,
) -> Result<Option<String>> {
    if !sql
        .as_bytes()
        .windows(6)
        .any(|w| w.eq_ignore_ascii_case(b"UNNEST"))
        && !sql
            .as_bytes()
            .windows(7)
            .any(|w| w.eq_ignore_ascii_case(b"FLATTEN"))
    {
        return Ok(None);
    }
    if sql.len() > 1_000_000
        || sql
            .as_bytes()
            .windows(15)
            .any(|word| word.eq_ignore_ascii_case(b"__bq_array_path"))
    {
        return Ok(None);
    }
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let tokens = lex::tokens(sql, false);
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    if tokens
        .iter()
        .enumerate()
        .any(|(i, t)| !t.quoted && t.text == ";" && i + 1 < tokens.len())
    {
        return Ok(None);
    }
    let mut edits = Vec::new();
    let mut candidates = 0usize;
    let mut attempts = 0usize;
    for (i, func) in tokens.iter().enumerate() {
        if func.quoted
            || !(func.text.eq_ignore_ascii_case("UNNEST")
                || func.text.eq_ignore_ascii_case("FLATTEN"))
            || !tokens.get(i + 1).is_some_and(|t| t.text == "(")
        {
            continue;
        }
        candidates += 1;
        if candidates > 16 {
            return Ok(None);
        }
        if func.text.eq_ignore_ascii_case("FLATTEN")
            && let Some((end, expression)) = indexed_path(db, sql, &tokens, i, cancel)?
        {
            if edits
                .iter()
                .any(|(a, b, _)| func.start < *b && *a < tokens[end].end)
            {
                return Ok(None);
            }
            edits.push((func.start, tokens[end].end, expression));
            continue;
        }
        if !tokens.get(i + 2).is_some_and(|t| t.text == "[") {
            let mut depth = 0usize;
            let mut dots = Vec::new();
            let mut close = None;
            for (j, token) in tokens.iter().enumerate().skip(i + 2) {
                if token.quoted {
                    continue;
                }
                match token.text.as_str() {
                    "(" | "[" | "{" => depth += 1,
                    ")" if depth == 0 => {
                        close = Some(j);
                        break;
                    }
                    ")" | "]" | "}" => depth = depth.saturating_sub(1),
                    "." if depth == 0 => dots.push(j),
                    _ => {}
                }
            }
            let Some(close) = close else { continue };
            for dot in dots {
                attempts += 1;
                if attempts > 16 {
                    return Ok(None);
                }
                let mut fields = Vec::new();
                let mut j = dot;
                while j + 1 < close && tokens[j].text == "." {
                    let field = &tokens[j + 1];
                    if field.quoted
                        || !field
                            .text
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                        || !field
                            .text
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        break;
                    }
                    fields.push(field.text.as_str());
                    j += 2;
                }
                if fields.is_empty() || fields.len() > 16 || j != close {
                    continue;
                }
                let root = &sql[tokens[i + 2].start..tokens[dot].start];
                if root.contains('?') {
                    continue;
                }
                let Some(root_type) = bind_root(db, sql, &tokens, i, root) else {
                    continue;
                };
                if let Some(expression) = project_path(root, &root_type, &fields, cancel)? {
                    let start = if func.text.eq_ignore_ascii_case("FLATTEN") {
                        func.start
                    } else {
                        tokens[i + 2].start
                    };
                    let finish = if func.text.eq_ignore_ascii_case("FLATTEN") {
                        tokens[close].end
                    } else {
                        tokens[close].start
                    };
                    if edits.iter().any(|(a, b, _)| start < *b && *a < finish) {
                        return Ok(None);
                    }
                    edits.push((start, finish, expression));
                    break;
                }
            }
            continue;
        }
        let mut depth = 0usize;
        let mut end = None;
        for (j, token) in tokens.iter().enumerate().skip(i + 2) {
            if token.quoted {
                continue;
            }
            if token.text == "[" {
                depth += 1;
            }
            if token.text == "]" {
                depth -= 1;
                if depth == 0 {
                    end = Some(j);
                    break;
                }
            }
        }
        let Some(end) = end else { continue };
        let mut fields = Vec::new();
        let mut j = end + 1;
        while j + 1 < tokens.len() && tokens[j].text == "." {
            let field = &tokens[j + 1];
            if field.quoted
                || !field
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                || !field
                    .text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                break;
            }
            fields.push(field.text.as_str());
            j += 2;
        }
        if fields.is_empty() || fields.len() > 16 || !tokens.get(j).is_some_and(|t| t.text == ")") {
            continue;
        }
        let root = &sql[tokens[i + 2].start..tokens[end].end];
        if root.contains('?') {
            continue;
        }
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let Ok(root_stmt) = db.prepare(&format!("SELECT {root}")) else {
            continue;
        };
        let list_type = root_stmt.column_logical_type(0);
        if list_type.id() != LogicalTypeId::List {
            continue;
        }
        let root_type = list_type.child(0);
        if root_type.id() != LogicalTypeId::Struct {
            continue;
        }
        if !compatible_literal(db, sql, &tokens, i + 2, end, &root_type, cancel)? {
            continue;
        }
        let Some(expression) = project_path(root, &list_type, &fields, cancel)? else {
            continue;
        };
        let (start, finish) = if func.text.eq_ignore_ascii_case("FLATTEN") {
            (func.start, tokens[j].end)
        } else {
            (tokens[i + 2].start, tokens[j].start)
        };
        if edits
            .iter()
            .any(|(other_start, other_end, _)| start < *other_end && *other_start < finish)
        {
            return Ok(None);
        }
        edits.push((start, finish, expression));
    }
    if edits.is_empty() {
        return Ok(None);
    }
    let mut result = sql.to_owned();
    for (start, end, expression) in edits.into_iter().rev() {
        result.replace_range(start..end, &expression);
    }
    Ok(Some(result))
}

pub(super) fn rewrite_implicit(
    db: &Connection,
    sql: &str,
    cancel: Option<&QueryCancellation>,
) -> Result<Option<String>> {
    if sql.len() > 1_000_000 || !sql.contains('.') {
        return Ok(None);
    }
    let tokens = lex::tokens(sql, false);
    let mut depth = 0usize;
    let mut scopes = Vec::with_capacity(tokens.len());
    for token in &tokens {
        if !token.quoted && matches!(token.text.as_str(), ")" | "]" | "}") {
            depth = depth.saturating_sub(1);
        }
        scopes.push(depth);
        if !token.quoted && matches!(token.text.as_str(), "(" | "[" | "{") {
            depth += 1;
        }
    }
    let mut edits = Vec::new();
    for i in 1..tokens.len().saturating_sub(2) {
        if tokens[i - 1].quoted
            || !(tokens[i - 1].text == "," || tokens[i - 1].text.eq_ignore_ascii_case("JOIN"))
            || tokens[i + 1].text != "."
        {
            continue;
        }
        let scope = scopes[i];
        let Some(clause) = (0..i).rev().find(|&j| {
            scopes[j] == scope
                && !tokens[j].quoted
                && [
                    "FROM", "SELECT", "WHERE", "GROUP", "HAVING", "QUALIFY", "ORDER", "LIMIT",
                ]
                .iter()
                .any(|word| tokens[j].text.eq_ignore_ascii_case(word))
        }) else {
            continue;
        };
        if !tokens[clause].text.eq_ignore_ascii_case("FROM") {
            continue;
        }
        let identifier = |token: &lex::Token| {
            token.quoted
                || token
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        };
        if !identifier(&tokens[i]) || !identifier(&tokens[i + 2]) {
            continue;
        }
        let mut end = i + 3;
        while end + 1 < tokens.len() && tokens[end].text == "." && identifier(&tokens[end + 1]) {
            end += 2;
        }
        let root = &sql[tokens[i].start..tokens[end - 1].end];
        if let Some(cancel) = cancel {
            cancel.check()?;
        }
        let Some(typ) = bind_root(db, sql, &tokens, i, root) else {
            continue;
        };
        if typ.id() != LogicalTypeId::List {
            continue;
        }
        let alias_pos = if tokens
            .get(end)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("AS"))
        {
            end + 1
        } else {
            end
        };
        let alias = tokens.get(alias_pos).filter(|t| {
            identifier(t)
                && (t.quoted
                    || ![
                        "WHERE", "JOIN", "LEFT", "RIGHT", "FULL", "CROSS", "ON", "WITH", "ORDER",
                        "GROUP", "LIMIT", "QUALIFY", "HAVING",
                    ]
                    .iter()
                    .any(|word| t.text.eq_ignore_ascii_case(word)))
        });
        let (name, finish) = if let Some(alias) = alias {
            (alias.text.as_str(), alias.end)
        } else {
            (tokens[end - 1].text.as_str(), tokens[end - 1].end)
        };
        if tokens
            .get(alias.map_or(end, |_| alias_pos + 1))
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("WITH"))
        {
            continue;
        }
        let name = googlesql::ident(name);
        edits.push((
            tokens[i].start,
            finish,
            format!("UNNEST({root}) AS {name}({name})"),
        ));
        if edits.len() > 16 {
            return Ok(None);
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    let mut result = sql.to_owned();
    for (start, end, replacement) in edits.into_iter().rev() {
        result.replace_range(start..end, &replacement);
    }
    Ok(Some(result))
}
