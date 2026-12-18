use crate::{Error, Result, lex};
use duckdb::{
    Connection,
    core::{LogicalTypeHandle, LogicalTypeId},
};

fn has_untyped_null(ty: &LogicalTypeHandle, depth: usize) -> bool {
    if depth > 50 {
        return false;
    }
    match ty.id() {
        LogicalTypeId::SqlNull => true,
        LogicalTypeId::Struct => {
            (0..ty.num_children()).any(|i| has_untyped_null(&ty.child(i), depth + 1))
        }
        LogicalTypeId::List => has_untyped_null(&ty.child(0), depth + 1),
        _ => false,
    }
}

fn fill_untyped_nulls(
    left: LogicalTypeHandle,
    right: LogicalTypeHandle,
    depth: usize,
) -> LogicalTypeHandle {
    if depth > 50 {
        return left;
    }
    if left.id() == LogicalTypeId::SqlNull {
        return right;
    }
    match (left.id(), right.id()) {
        (LogicalTypeId::Struct, LogicalTypeId::Struct)
            if left.num_children() == right.num_children() =>
        {
            let names = (0..left.num_children())
                .map(|i| left.child_name(i))
                .collect::<Vec<_>>();
            let fields = names
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    (
                        name.as_str(),
                        fill_untyped_nulls(left.child(i), right.child(i), depth + 1),
                    )
                })
                .collect::<Vec<_>>();
            LogicalTypeHandle::struct_type(&fields)
        }
        (LogicalTypeId::List, LogicalTypeId::List) => LogicalTypeHandle::list(&fill_untyped_nulls(
            left.child(0),
            right.child(0),
            depth + 1,
        )),
        _ => left,
    }
}

pub(super) fn refine_baseline(first: &mut Option<LogicalTypeHandle>, current: LogicalTypeHandle) {
    if first.is_none() && current.id() != LogicalTypeId::SqlNull {
        *first = Some(current);
    } else if first.as_ref().is_some_and(|ty| has_untyped_null(ty, 0)) {
        *first = Some(fill_untyped_nulls(first.take().unwrap(), current, 0));
    }
}

pub(super) fn projection(
    value: &str,
    left: &LogicalTypeHandle,
    right: &LogicalTypeHandle,
    depth: usize,
) -> Result<Option<String>> {
    if depth > 50 {
        return Err(Error::InvalidQuery("STRUCT nesting too deep".into()));
    }
    if left.id() == LogicalTypeId::Struct && right.id() == LogicalTypeId::Struct {
        if left.num_children() != right.num_children() {
            return Err(Error::InvalidQuery(
                "STRUCT fields must have the same count".into(),
            ));
        }
        let mut changed = false;
        let mut fields = Vec::with_capacity(left.num_children());
        for index in 0..left.num_children() {
            let name = left.child_name(index);
            if name.is_empty() {
                return Ok(None);
            }
            let item = format!("struct_extract_at({value}, {})", index + 1);
            let nested = projection(&item, &left.child(index), &right.child(index), depth + 1)?;
            changed |= name != right.child_name(index) || nested.is_some();
            fields.push(format!(
                "{} := {}",
                googlesql::ident(&name),
                nested.unwrap_or(item)
            ));
        }
        if changed {
            return Ok(Some(format!(
                "CASE WHEN {value} IS NULL THEN NULL ELSE struct_pack({}) END",
                fields.join(", ")
            )));
        }
    } else if left.id() == LogicalTypeId::List && right.id() == LogicalTypeId::List {
        let name = format!("__bq_union_element_{depth}");
        if let Some(inner) = projection(&name, &left.child(0), &right.child(0), depth + 1)? {
            return Ok(Some(format!(
                "list_transform({value}, lambda {name}: {inner})"
            )));
        }
    }
    Ok(None)
}

pub(super) fn rewrite(
    db: &Connection,
    sql: &str,
    values: &[duckdb::types::Value],
    cancellation: Option<&crate::QueryCancellation>,
) -> Result<Option<String>> {
    rewrite_inner(db, sql, values, cancellation, 0, true)
}

fn rewrite_inner(
    db: &Connection,
    sql: &str,
    values: &[duckdb::types::Value],
    cancellation: Option<&crate::QueryCancellation>,
    nesting: usize,
    scan_nested: bool,
) -> Result<Option<String>> {
    if nesting >= 32 {
        return Ok(None);
    }
    let contains = |word: &[u8]| {
        sql.as_bytes()
            .windows(word.len())
            .any(|w| w.eq_ignore_ascii_case(word))
    };
    if !(contains(b"INTERSECT") || contains(b"EXCEPT") || contains(b"UNION")) {
        return Ok(None);
    }
    if let Some(control) = cancellation {
        control.check()?;
    }
    let tokens = lex::tokens(sql, false);
    if let Some(control) = cancellation {
        control.check()?;
    }
    if tokens
        .first()
        .is_some_and(|t| t.text.eq_ignore_ascii_case("CREATE"))
    {
        let mut depth = 0usize;
        for (i, token) in tokens.iter().enumerate() {
            if token.quoted {
                continue;
            }
            match token.text.as_str() {
                "(" | "[" => depth += 1,
                ")" | "]" => depth = depth.saturating_sub(1),
                _ if depth == 0
                    && token.text.eq_ignore_ascii_case("AS")
                    && tokens.get(i + 1).is_some_and(|t| {
                        t.text.eq_ignore_ascii_case("SELECT") || t.text.eq_ignore_ascii_case("WITH")
                    }) =>
                {
                    let start = tokens[i + 1].start;
                    return Ok(rewrite(db, &sql[start..], values, cancellation)?
                        .map(|query| format!("{}{query}", &sql[..start])));
                }
                _ => {}
            }
        }
        return Ok(None);
    }
    let prefix_end = if tokens
        .first()
        .is_some_and(|t| t.text.eq_ignore_ascii_case("WITH"))
    {
        let mut depth = 0usize;
        let mut select = None;
        for token in &tokens {
            if token.quoted {
                continue;
            }
            match token.text.as_str() {
                "(" | "[" => depth += 1,
                ")" | "]" => depth = depth.saturating_sub(1),
                _ if depth == 0 && token.text.eq_ignore_ascii_case("SELECT") => {
                    select = Some(token.start);
                    break;
                }
                _ => {}
            }
        }
        let Some(select) = select else {
            return Ok(None);
        };
        select
    } else if tokens
        .first()
        .is_some_and(|t| t.text.eq_ignore_ascii_case("SELECT"))
    {
        0
    } else {
        return Ok(None);
    };
    let prefix = &sql[..prefix_end];
    let mut depth = 0usize;
    for (i, token) in tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| scan_nested && token.start >= prefix_end)
    {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            _ if depth == 0
                && token.text.eq_ignore_ascii_case("FROM")
                && tokens.get(i + 1).is_some_and(|t| t.text == "(")
                && tokens
                    .get(i + 2)
                    .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("SELECT")) =>
            {
                let mut level = 0usize;
                for end in tokens.iter().skip(i + 1) {
                    if end.quoted {
                        continue;
                    }
                    match end.text.as_str() {
                        "(" => level += 1,
                        ")" => {
                            level = level.saturating_sub(1);
                            if level == 0 {
                                let start = tokens[i + 2].start;
                                let inner = format!("{prefix}{}", &sql[start..end.start]);
                                let mut params = Vec::new();
                                for (index, param) in tokens
                                    .iter()
                                    .filter(|t| !t.quoted && t.text == "?")
                                    .enumerate()
                                {
                                    let Some(value) = values.get(index) else {
                                        return Ok(None);
                                    };
                                    if param.start < prefix_end
                                        || param.start >= start && param.start < end.start
                                    {
                                        params.push(value.clone());
                                    }
                                }
                                if let Some(rewritten) = rewrite_inner(
                                    db,
                                    &inner,
                                    &params,
                                    cancellation,
                                    nesting + 1,
                                    true,
                                )? && let Some(rewritten) = rewritten.strip_prefix(prefix)
                                {
                                    let mut result = sql.to_owned();
                                    result.replace_range(start..end.start, rewritten);
                                    return Ok(Some(
                                        rewrite_inner(
                                            db,
                                            &result,
                                            values,
                                            cancellation,
                                            nesting + 1,
                                            false,
                                        )?
                                        .unwrap_or(result),
                                    ));
                                }
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                break;
            }
            _ => {}
        }
    }
    let mut depth = 0usize;
    let mut unions = Vec::new();
    let mut suffix = sql.len();
    for (index, token) in tokens.iter().enumerate() {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            _ if depth == 0
                && ["UNION", "INTERSECT", "EXCEPT"]
                    .iter()
                    .any(|op| token.text.eq_ignore_ascii_case(op)) =>
            {
                unions.push(index);
            }
            _ if depth == 0
                && (token.text.eq_ignore_ascii_case("ORDER")
                    || token.text.eq_ignore_ascii_case("LIMIT")
                    || token.text == ";") =>
            {
                if unions.is_empty() {
                    return Ok(None);
                }
                suffix = token.start;
                break;
            }
            _ => {}
        }
    }
    if unions.is_empty() {
        return Ok(None);
    }
    let mut branches = Vec::new();
    let mut operators = Vec::new();
    let mut branch_start = prefix_end;
    for &index in &unions {
        let mut start = index + 1;
        if tokens.get(start).is_some_and(|t| {
            t.text.eq_ignore_ascii_case("ALL") || t.text.eq_ignore_ascii_case("DISTINCT")
        }) {
            start += 1;
        }
        if !tokens
            .get(start)
            .is_some_and(|t| t.text.eq_ignore_ascii_case("SELECT"))
        {
            return Ok(None);
        }
        branches.push(&sql[branch_start..tokens[index].start]);
        operators.push(&sql[tokens[index].start..tokens[start].start]);
        branch_start = tokens[start].start;
    }
    branches.push(&sql[branch_start..suffix]);
    let count_parameters = |text: &str| {
        lex::tokens(text, false)
            .iter()
            .filter(|t| !t.quoted && t.text == "?")
            .count()
    };
    let prefix_count = count_parameters(prefix);
    let mut offset = prefix_count;
    if offset > values.len() {
        return Ok(None);
    }
    if branches.len() > 128 {
        return Err(Error::InvalidQuery("Too many UNION branches".into()));
    }
    let check = || cancellation.map_or(Ok(()), |control| control.check());
    let mut first = None;
    let mut types: Vec<Option<LogicalTypeHandle>> = Vec::new();
    let mut changed = false;
    let mut queries = Vec::with_capacity(branches.len());
    for (branch_index, branch) in branches.iter().enumerate() {
        check()?;
        let count = count_parameters(branch);
        if offset + count > values.len() {
            return Ok(None);
        }
        let mut stmt = match db.prepare(&format!("{prefix} SELECT * FROM ({branch}\n) LIMIT 0")) {
            Ok(s) => s,
            Err(_) => {
                check()?;
                return Ok(None);
            }
        };
        if stmt
            .query(duckdb::params_from_iter(
                values[..prefix_count]
                    .iter()
                    .chain(values[offset..offset + count].iter()),
            ))
            .is_err()
        {
            check()?;
            return Ok(None);
        }
        check()?;
        offset += count;
        let baseline = first.as_ref().unwrap_or(&stmt);
        let column_count = baseline.column_count();
        if stmt.column_count() != column_count {
            return Ok(None);
        }
        if types.is_empty() {
            types = (0..column_count).map(|_| None).collect();
        }
        let columns = (0..column_count)
            .map(|i| format!("__bq_union_col_{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut projected = Vec::with_capacity(column_count);
        for (i, first_type) in types.iter_mut().enumerate() {
            if i.is_multiple_of(256) {
                check()?;
            }
            let value = format!("__bq_union_col_{i}");
            let alias = googlesql::ident(
                baseline
                    .column_name(i)
                    .map_err(|_| Error::InvalidQuery("Invalid UNION column".into()))?,
            );
            let bound = format!("__bq_union_value_{i}");
            let current = stmt.column_logical_type(i);
            refine_baseline(first_type, stmt.column_logical_type(i));
            let expression = if branch_index == 0 {
                None
            } else if let Some(first_type) = first_type {
                projection(&bound, first_type, &current, 0)?
            } else {
                None
            };
            changed |= expression.is_some();
            let value = expression.map_or_else(
                || value.clone(),
                |expression| {
                    format!(
                        "list_extract(list_transform([{value}], lambda {bound}: {expression}), 1)"
                    )
                },
            );
            projected.push(format!("{value} AS {alias}"));
        }
        queries.push(format!(
            "SELECT {} FROM ({branch}\n) AS __bq_union_branch_{branch_index}({columns})",
            projected.join(", ")
        ));
        if first.is_none() {
            first = Some(stmt);
        }
    }
    if offset + count_parameters(&sql[suffix..]) != values.len() {
        return Ok(None);
    }
    if !changed {
        return Ok(None);
    }
    let mut result = format!("{prefix} {}", queries.remove(0));
    for (op, query) in operators.into_iter().zip(queries) {
        result.push_str(&format!(" {op} {query}"));
    }
    result.push(' ');
    result.push_str(&sql[suffix..]);
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_is_not_swallowed() {
        let db = Connection::open_in_memory().unwrap();
        let control = crate::QueryCancellation::default();
        control.cancel();
        assert!(
            rewrite(
                &db,
                "SELECT STRUCT_PACK(a := 1) UNION ALL SELECT STRUCT_PACK(b := 2)",
                &[],
                Some(&control)
            )
            .is_err()
        );
    }
}
