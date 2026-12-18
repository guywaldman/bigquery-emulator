use crate::{Result, lex, union_struct};
use duckdb::Connection;

pub(super) fn rewrite(
    db: &Connection,
    sql: &str,
    values: &[duckdb::types::Value],
    cancellation: Option<&crate::QueryCancellation>,
) -> Result<Option<String>> {
    rewrite_inner(db, sql, values, cancellation, 0)
}

fn rewrite_inner(
    db: &Connection,
    sql: &str,
    values: &[duckdb::types::Value],
    cancellation: Option<&crate::QueryCancellation>,
    depth_limit: usize,
) -> Result<Option<String>> {
    if depth_limit >= 32 {
        return Ok(None);
    }
    let contains = |word: &[u8]| {
        sql.as_bytes()
            .windows(word.len())
            .any(|w| w.eq_ignore_ascii_case(word))
    };
    if !(contains(b"IF") || contains(b"COALESCE") || contains(b"CASE") || sql.contains("||")) {
        return Ok(None);
    }
    let tokens = lex::tokens(sql, false);
    let mut depth = 0usize;
    let mut select = None;
    let mut from = None;
    let mut source_end = sql.len();
    for (i, t) in tokens.iter().enumerate() {
        if t.quoted {
            continue;
        }
        match t.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            _ if depth == 0 && select.is_none() && t.text.eq_ignore_ascii_case("SELECT") => {
                select = Some(i)
            }
            _ if depth == 0
                && select.is_some()
                && from.is_none()
                && t.text.eq_ignore_ascii_case("FROM") =>
            {
                from = Some(i)
            }
            _ if depth == 0
                && from.is_some()
                && [
                    "WHERE",
                    "GROUP",
                    "HAVING",
                    "QUALIFY",
                    "ORDER",
                    "LIMIT",
                    "UNION",
                    "INTERSECT",
                    "EXCEPT",
                ]
                .iter()
                .any(|w| t.text.eq_ignore_ascii_case(w))
                || depth == 0 && from.is_some() && t.text == ";" =>
            {
                source_end = t.start;
                break;
            }
            _ => {}
        }
    }
    let Some(select) = select else {
        return Ok(None);
    };
    if !tokens.first().is_some_and(|t| {
        t.text.eq_ignore_ascii_case("WITH") || t.text.eq_ignore_ascii_case("SELECT")
    }) {
        return Ok(None);
    }
    let prefix = &sql[..tokens[select].start];
    if let Some(from) = from
        && tokens.get(from + 1).is_some_and(|t| t.text == "(")
        && tokens
            .get(from + 2)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("SELECT"))
    {
        let mut level = 0usize;
        for token in tokens.iter().skip(from + 1) {
            if token.quoted {
                continue;
            }
            match token.text.as_str() {
                "(" => level += 1,
                ")" => {
                    level = level.saturating_sub(1);
                    if level == 0 {
                        let start = tokens[from + 2].start;
                        let inner = format!("{prefix}{}", &sql[start..token.start]);
                        let mut inner_values = Vec::new();
                        for (index, parameter) in tokens
                            .iter()
                            .filter(|t| !t.quoted && t.text == "?")
                            .enumerate()
                        {
                            let Some(value) = values.get(index) else {
                                return Ok(None);
                            };
                            if parameter.start < tokens[select].start
                                || parameter.start >= start && parameter.start < token.start
                            {
                                inner_values.push(value.clone());
                            }
                        }
                        if let Some(rewritten) =
                            rewrite_inner(db, &inner, &inner_values, cancellation, depth_limit + 1)?
                            && let Some(rewritten) = rewritten.strip_prefix(prefix)
                        {
                            let mut result = sql.to_owned();
                            result.replace_range(start..token.start, rewritten);
                            return Ok(Some(
                                rewrite_inner(db, &result, values, cancellation, depth_limit + 1)?
                                    .unwrap_or(result),
                            ));
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    let source = from.map_or("", |from| &sql[tokens[from].start..source_end]);
    let from = from.unwrap_or(tokens.len());
    let mut candidates: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut subqueries = Vec::new();
    let mut subquery_depth = 0usize;
    for i in select + 1..from {
        let t = &tokens[i];
        if t.quoted {
            continue;
        }
        if subquery_depth == 0
            && ["IF", "IFNULL", "COALESCE"]
                .iter()
                .any(|w| t.text.eq_ignore_ascii_case(w))
            && tokens.get(i + 1).is_some_and(|v| v.text == "(")
        {
            let mut level = 0usize;
            let mut starts = vec![i + 2];
            let mut ends = Vec::new();
            for (j, p) in tokens.iter().enumerate().take(from).skip(i + 1) {
                if p.quoted {
                    continue;
                }
                match p.text.as_str() {
                    "(" | "[" => level += 1,
                    ")" | "]" => {
                        level = level.saturating_sub(1);
                        if level == 0 {
                            ends.push(j);
                            break;
                        }
                    }
                    "," if level == 1 => {
                        ends.push(j);
                        starts.push(j + 1);
                    }
                    _ => {}
                }
            }
            if starts.len() == ends.len() {
                let skip = usize::from(t.text.eq_ignore_ascii_case("IF"));
                if starts.len() >= skip + 2
                    && (!t.text.eq_ignore_ascii_case("IF") || starts.len() == 3)
                {
                    let spans = starts[skip..]
                        .iter()
                        .zip(&ends[skip..])
                        .filter_map(|(&a, &b)| branch_span(sql, &tokens, a, b))
                        .collect::<Vec<_>>();
                    if spans.len() == starts.len() - skip {
                        candidates.push(spans);
                    }
                }
            }
        }
        if subquery_depth == 0 && t.text.eq_ignore_ascii_case("CASE") {
            let mut level = 0usize;
            let mut start = None;
            let mut spans = Vec::new();
            let mut complete = false;
            for (j, p) in tokens.iter().enumerate().take(from).skip(i + 1) {
                if p.quoted {
                    continue;
                }
                match p.text.as_str() {
                    "(" | "[" => level += 1,
                    ")" | "]" => level = level.saturating_sub(1),
                    _ if level == 0 && p.text.eq_ignore_ascii_case("CASE") => break,
                    _ if level == 0
                        && ["WHEN", "ELSE", "END"]
                            .iter()
                            .any(|w| p.text.eq_ignore_ascii_case(w)) =>
                    {
                        if let Some(a) = start.take() {
                            if let Some(span) = branch_span(sql, &tokens, a, j) {
                                spans.push(span);
                            } else {
                                break;
                            }
                        }
                        if p.text.eq_ignore_ascii_case("ELSE") {
                            start = Some(j + 1);
                        }
                        if p.text.eq_ignore_ascii_case("END") {
                            complete = true;
                            break;
                        }
                    }
                    _ if level == 0 && p.text.eq_ignore_ascii_case("THEN") => start = Some(j + 1),
                    _ => {}
                }
            }
            if complete && spans.len() >= 2 {
                candidates.push(spans);
            }
        }
        if subquery_depth == 0 && t.text == "(" && tokens.get(i + 1).is_some_and(|t| t.text == "(")
        {
            let mut close = i + 2;
            let mut nested = 0usize;
            while close < from {
                if !tokens[close].quoted {
                    match tokens[close].text.as_str() {
                        "(" | "[" => nested += 1,
                        ")" if nested == 0 => break,
                        ")" | "]" => nested = nested.saturating_sub(1),
                        _ => {}
                    }
                }
                close += 1;
            }
            if close + 4 < from
                && tokens[close + 1].text == "|"
                && tokens[close + 2].text == "|"
                && tokens[close + 3].text == "("
            {
                let mut end = close + 4;
                let mut nested = 0usize;
                while end < from {
                    if !tokens[end].quoted {
                        match tokens[end].text.as_str() {
                            "(" | "[" => nested += 1,
                            ")" if nested == 0 => break,
                            ")" | "]" => nested = nested.saturating_sub(1),
                            _ => {}
                        }
                    }
                    end += 1;
                }
                if end + 1 < from
                    && tokens[end + 1].text == ")"
                    && let (Some(left), Some(right)) = (
                        branch_span(sql, &tokens, i + 2, close),
                        branch_span(sql, &tokens, close + 4, end),
                    )
                {
                    candidates.push(vec![left, right]);
                }
            }
        }
        match t.text.as_str() {
            "(" | "[" => {
                let is_subquery = tokens.get(i + 1).is_some_and(|next| {
                    !next.quoted
                        && (next.text.eq_ignore_ascii_case("SELECT")
                            || next.text.eq_ignore_ascii_case("WITH"))
                });
                subquery_depth += usize::from(is_subquery);
                subqueries.push(is_subquery);
            }
            ")" | "]" => {
                subquery_depth -= usize::from(subqueries.pop().unwrap_or(false));
            }
            _ => {}
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    if let Some(control) = cancellation {
        control.check()?;
    }
    let expressions = candidates
        .iter()
        .flatten()
        .map(|&(a, b)| &sql[a..b])
        .collect::<Vec<_>>();
    let probe = format!(
        "{prefix} SELECT {} {source} LIMIT 0",
        expressions.join(", ")
    );
    let mut probe_values = Vec::new();
    let mut parameter = 0;
    for t in &tokens {
        if !t.quoted && t.text == "?" {
            let Some(value) = values.get(parameter) else {
                return Ok(None);
            };
            if t.start < tokens[select].start
                || from < tokens.len() && t.start >= tokens[from].start && t.start < source_end
            {
                probe_values.push(value);
            }
            parameter += 1;
        }
    }
    let Ok(mut stmt) = db.prepare(&probe) else {
        if let Some(control) = cancellation {
            control.check()?;
        }
        return Ok(None);
    };
    if stmt.query(duckdb::params_from_iter(probe_values)).is_err() {
        if let Some(control) = cancellation {
            control.check()?;
        }
        return Ok(None);
    }
    if let Some(control) = cancellation {
        control.check()?;
    }
    if stmt.column_count() != expressions.len() {
        return Ok(None);
    }
    let mut edits = Vec::new();
    let mut offset = 0;
    for spans in candidates {
        use duckdb::core::LogicalTypeId;
        let types: Vec<_> = (0..spans.len())
            .map(|index| stmt.column_logical_type(offset + index))
            .collect();
        let big = |typ: &duckdb::core::LogicalTypeHandle| {
            typ.id() == LogicalTypeId::Struct
                && typ.num_children() == 1
                && typ.child_name(0) == "__bq_bignumeric"
        };
        let numeric = |typ: &duckdb::core::LogicalTypeHandle| {
            big(typ)
                || matches!(
                    typ.id(),
                    LogicalTypeId::SqlNull
                        | LogicalTypeId::Tinyint
                        | LogicalTypeId::Smallint
                        | LogicalTypeId::Integer
                        | LogicalTypeId::Bigint
                        | LogicalTypeId::UTinyint
                        | LogicalTypeId::USmallint
                        | LogicalTypeId::UInteger
                        | LogicalTypeId::UBigint
                        | LogicalTypeId::Decimal
                        | LogicalTypeId::Float
                        | LogicalTypeId::Double
                )
        };
        if types.iter().any(big) && types.iter().all(numeric) {
            let float = types
                .iter()
                .any(|typ| matches!(typ.id(), LogicalTypeId::Float | LogicalTypeId::Double));
            for (index, &(a, b)) in spans.iter().enumerate() {
                if float && big(&types[index]) {
                    edits.push((
                        a,
                        b,
                        format!("CAST(({}).__bq_bignumeric AS DOUBLE)", &sql[a..b]),
                    ));
                } else if !float
                    && !big(&types[index])
                    && types[index].id() != LogicalTypeId::SqlNull
                {
                    edits.push((
                        a,
                        b,
                        format!("bq_internal.big_cast({},false,false,false)", &sql[a..b]),
                    ));
                }
            }
            offset += spans.len();
            continue;
        }
        let mut left = None;
        for (index, &(a, b)) in spans.iter().enumerate() {
            union_struct::refine_baseline(&mut left, stmt.column_logical_type(offset + index));
            let Some(left) = &left else { continue };
            let name = "__bq_conditional_value";
            if let Some(value) =
                union_struct::projection(name, left, &stmt.column_logical_type(offset + index), 0)?
            {
                edits.push((
                    a,
                    b,
                    format!(
                        "list_extract(list_transform([{}], lambda {name}: {value}), 1)",
                        &sql[a..b]
                    ),
                ));
            }
        }
        offset += spans.len();
    }
    if edits.is_empty() {
        return Ok(None);
    }
    let mut result = sql.to_owned();
    edits.sort_by_key(|edit| edit.0);
    if edits.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Ok(None);
    }
    for (a, b, value) in edits.into_iter().rev() {
        result.replace_range(a..b, &value);
    }
    Ok(Some(result))
}

fn delimited_column(
    sql: &str,
    tokens: &[lex::Token],
    a: usize,
    b: usize,
) -> Option<(usize, usize)> {
    let span = column_span(sql, tokens, a, b)?;
    if !sql[tokens[a - 1].end..span.0].trim().is_empty()
        || !sql[span.1..tokens[b].start].trim().is_empty()
    {
        return None;
    }
    Some(span)
}

fn branch_span(sql: &str, tokens: &[lex::Token], a: usize, b: usize) -> Option<(usize, usize)> {
    if let Some(span) = delimited_column(sql, tokens, a, b) {
        return Some(span);
    }
    let array = tokens.get(a).is_some_and(|t| !t.quoted && t.text == "[");
    let cast_null = tokens
        .get(a)
        .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("CAST"))
        && tokens
            .get(a + 2)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("NULL"));
    if b <= a + 2
        || tokens[a].quoted
        || if array {
            tokens[b - 1].text != "]"
        } else {
            !(tokens[a].text.eq_ignore_ascii_case("struct_pack") || cast_null)
                || tokens[a + 1].text != "("
                || tokens[b - 1].text != ")"
        }
    {
        return None;
    }
    if !sql[tokens[a - 1].end..tokens[a].start].trim().is_empty()
        || !sql[tokens[b - 1].end..tokens[b].start].trim().is_empty()
    {
        return None;
    }
    let mut depth = 0usize;
    let start = if array { a } else { a + 1 };
    for (index, token) in tokens[start..b].iter().enumerate() {
        if token.quoted {
            continue;
        }
        if token.text == "?" {
            return None;
        }
        if token.text.eq_ignore_ascii_case("SELECT") {
            return None;
        }
        if tokens
            .get(start + index + 1)
            .is_some_and(|next| next.text == "(")
            && token
                .text
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
            && !["CAST", "STRUCT_PACK", "STRUCT", "DECIMAL"]
                .iter()
                .any(|name| token.text.eq_ignore_ascii_case(name))
        {
            return None;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => {
                depth = depth.checked_sub(1)?;
            }
            _ => {}
        }
        if depth == 0 && token.start != tokens[b - 1].start {
            return None;
        }
    }
    (depth == 0).then_some((tokens[a].start, tokens[b - 1].end))
}

fn column_span(sql: &str, tokens: &[lex::Token], a: usize, b: usize) -> Option<(usize, usize)> {
    if a >= b {
        return None;
    }
    for (index, t) in tokens[a..b].iter().enumerate() {
        if index % 2 == 0 {
            if !t.quoted
                && !t
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_')
            {
                return None;
            }
        } else if t.quoted || t.text != "." {
            return None;
        }
        if index > 0 && !sql[tokens[a + index - 1].end..t.start].trim().is_empty() {
            return None;
        }
    }
    if (b - a).is_multiple_of(2) {
        return None;
    }
    Some((tokens[a].start, tokens[b - 1].end))
}
