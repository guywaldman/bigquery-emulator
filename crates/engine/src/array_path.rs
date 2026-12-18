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
    let bytes = sql.as_bytes();
    if !bytes.iter().enumerate().any(|(i, byte)| {
        *byte == b']'
            && bytes[i + 1..]
                .iter()
                .copied()
                .find(|c| !c.is_ascii_whitespace())
                == Some(b'.')
    }) {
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
    for (i, func) in tokens.iter().enumerate() {
        if func.quoted
            || !(func.text.eq_ignore_ascii_case("UNNEST")
                || func.text.eq_ignore_ascii_case("FLATTEN"))
            || !tokens.get(i + 1).is_some_and(|t| t.text == "(")
            || !tokens.get(i + 2).is_some_and(|t| t.text == "[")
        {
            continue;
        }
        candidates += 1;
        if candidates > 16 {
            return Ok(None);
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
            fields.push(&field.text);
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
        let mut pieces = Vec::new();
        let mut start = tokens[i + 2].end;
        let mut nesting = 0usize;
        for token in &tokens[i + 3..end] {
            if token.quoted {
                continue;
            }
            match token.text.as_str() {
                "(" | "[" | "{" => nesting += 1,
                ")" | "]" | "}" => nesting = nesting.saturating_sub(1),
                "," if nesting == 0 => {
                    pieces.push(&sql[start..token.start]);
                    start = token.end;
                }
                _ => {}
            }
        }
        pieces.push(&sql[start..tokens[end].start]);
        if pieces.len() > 16 {
            continue;
        }
        let mut compatible = true;
        for piece in pieces {
            if let Some(cancel) = cancel {
                cancel.check()?;
            }
            if piece.trim().is_empty() {
                continue;
            }
            let Ok(stmt) = db.prepare(&format!("SELECT {piece}")) else {
                compatible = false;
                break;
            };
            if !same_shape(&root_type, &stmt.column_logical_type(0), 0) {
                compatible = false;
                break;
            }
        }
        if !compatible {
            continue;
        }
        let mut expression = root.to_owned();
        let mut valid = true;
        let mut element_type = root_type;
        for field in fields {
            if let Some(cancel) = cancel {
                cancel.check()?;
            }
            if element_type.id() != LogicalTypeId::Struct {
                valid = false;
                break;
            }
            let Some(index) = (0..element_type.num_children())
                .find(|i| element_type.child_name(*i).eq_ignore_ascii_case(field))
            else {
                valid = false;
                break;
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
        if !valid {
            continue;
        }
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
