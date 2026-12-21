pub(super) struct Token {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) text: String,
    pub(super) quoted: bool,
}

impl Token {
    pub(super) fn keyword(&self, word: &str) -> bool {
        !self.quoted && self.text.eq_ignore_ascii_case(word)
    }
}

pub(super) fn depths(tokens: &[Token]) -> Vec<usize> {
    let mut depths = Vec::with_capacity(tokens.len());
    let mut depth = 0usize;
    for token in tokens {
        if !token.quoted && token.text == ")" {
            depth = depth.saturating_sub(1);
        }
        depths.push(depth);
        if !token.quoted && token.text == "(" {
            depth += 1;
        }
    }
    depths
}

pub(super) fn closing_parenthesis(tokens: &[Token], open: usize) -> Option<usize> {
    if tokens.get(open)?.text != "(" {
        return None;
    }
    let mut depth = 1usize;
    for (index, token) in tokens.iter().enumerate().skip(open + 1) {
        if token.keyword("(") {
            depth += 1;
        } else if token.keyword(")") {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

pub(super) fn retry_correlated_equality(sql: &str) -> Option<String> {
    let words = tokens(sql, false);
    if !words.first().is_some_and(|word| {
        !word.quoted
            && (word.text.eq_ignore_ascii_case("SELECT") || word.text.eq_ignore_ascii_case("WITH"))
    }) || words
        .iter()
        .filter(|word| word.keyword("EXISTS"))
        .take(2)
        .count()
        != 2
    {
        return None;
    }
    let positions: Vec<_> = words
        .windows(4)
        .filter(|parts| {
            !parts[0].quoted
                && parts[0].text.eq_ignore_ascii_case("bq_internal")
                && parts[1].text == "."
                && parts[2].quoted
                && parts[2].text.eq_ignore_ascii_case("eq")
                && parts[3].text == "("
        })
        .map(|parts| (parts[0].start, parts[2].end))
        .collect();
    if positions.is_empty() {
        return None;
    }
    let mut result = sql.to_owned();
    for (start, end) in positions.into_iter().rev() {
        result.replace_range(start..end, "bq_generic_eq");
    }
    Some(result)
}

fn is_read_only_select(words: &[Token]) -> bool {
    if !words.first().is_some_and(|w| {
        !w.quoted && (w.text.eq_ignore_ascii_case("SELECT") || w.text.eq_ignore_ascii_case("WITH"))
    }) {
        return false;
    }
    let mut depth = 0usize;
    for (index, word) in words.iter().enumerate() {
        if !word.quoted && word.text == ";" && index + 1 != words.len() {
            return false;
        }
        if !word.quoted
            && depth == 0
            && ["INSERT", "UPDATE", "DELETE", "MERGE", "CREATE", "DROP"]
                .iter()
                .any(|v| word.text.eq_ignore_ascii_case(v))
        {
            return false;
        }
        if !word.quoted && word.text == "(" {
            depth += 1;
        }
        if !word.quoted && word.text == ")" {
            depth = depth.saturating_sub(1);
        }
    }
    true
}

pub(super) fn has_lateral_array_subquery(sql: &str) -> bool {
    if !sql
        .as_bytes()
        .windows(6)
        .any(|w| w.eq_ignore_ascii_case(b"UNNEST"))
        || !sql
            .as_bytes()
            .windows(5)
            .any(|w| w.eq_ignore_ascii_case(b"ARRAY"))
    {
        return false;
    }
    let words = tokens(sql, false);
    is_read_only_select(&words)
        && words.windows(5).any(|w| {
            !w[0].quoted
                && w[0].text.eq_ignore_ascii_case("UNNEST")
                && w[1].text == "("
                && !w[2].quoted
                && w[2].text.eq_ignore_ascii_case("ARRAY")
                && w[3].text == "("
                && !w[4].quoted
                && w[4].text.eq_ignore_ascii_case("SELECT")
        })
}

pub(super) fn correlated_binding_error(error: &str) -> bool {
    matches!(
        error.lines().next().map(str::trim),
        Some(
            "Invalid Error: unordered_map::at" | "Invalid Error: unordered_map::at: key not found"
        )
    )
}

pub(super) fn retry_correlated_binding(sql: &str) -> Option<String> {
    retry_correlated_generated_array(sql)
        .or_else(|| retry_correlated_equality(sql))
        .or_else(|| retry_scalar_projection(sql))
}

pub(super) fn retry_correlated_generated_array(sql: &str) -> Option<String> {
    retry_correlated_generated_array_inner(sql, 0)
}

fn retry_correlated_generated_array_inner(sql: &str, depth_limit: usize) -> Option<String> {
    if depth_limit >= 32 {
        return None;
    }
    let contains = |word: &[u8]| {
        sql.as_bytes()
            .windows(word.len())
            .any(|part| part.eq_ignore_ascii_case(word))
    };
    if !contains(b"UNNEST")
        || !(contains(b"GENERATE_ARRAY") || contains(b"JSON_QUERY_ARRAY") || contains(b"ARRAY"))
    {
        return None;
    }
    let tokens = tokens(sql, false);
    if !is_read_only_select(&tokens) {
        return None;
    }
    let parameters = tokens
        .iter()
        .filter(|token| !token.quoted && token.text == "?")
        .collect::<Vec<_>>();
    if !parameters.is_empty() {
        let mut numbered = sql.to_owned();
        for (index, token) in parameters.into_iter().enumerate().rev() {
            numbered.replace_range(token.start..token.end, &format!("${}", index + 1));
        }
        return retry_correlated_generated_array_inner(&numbered, depth_limit + 1);
    }
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.quoted
            || token.text != "("
            || !tokens.get(index + 1).is_some_and(|next| {
                !next.quoted
                    && ["SELECT", "WITH"]
                        .iter()
                        .any(|word| next.text.eq_ignore_ascii_case(word))
            })
        {
            index += 1;
            continue;
        }
        let close = closing_parenthesis(&tokens, index)? + 1;
        let begin = token.end;
        let end = tokens[close - 1].start;
        if let Some(rewritten) =
            retry_correlated_generated_array_inner(&sql[begin..end], depth_limit + 1)
        {
            let mut result = sql.to_owned();
            result.replace_range(begin..end, &rewritten);
            return Some(result);
        }
        index = close;
    }
    let mut depth = 0usize;
    let mut select = None;
    let mut from = None;
    let mut join = None;
    for (i, token) in tokens.iter().enumerate() {
        if token.quoted {
            continue;
        }
        if token.text == "(" {
            depth += 1;
            continue;
        }
        if token.text == ")" {
            depth = depth.checked_sub(1)?;
            continue;
        }
        if depth != 0 {
            continue;
        }
        if from.is_none() && token.text.eq_ignore_ascii_case("SELECT") {
            select = Some(i);
        }
        if from.is_none() && token.text.eq_ignore_ascii_case("FROM") {
            from = Some(i);
            continue;
        }
        if let Some(start) = from {
            if token.text.eq_ignore_ascii_case("JOIN") {
                if tokens.get(i + 1).is_some_and(|t| t.keyword("UNNEST")) {
                    let prefix = if i > start + 2
                        && tokens[i - 1].text.eq_ignore_ascii_case("OUTER")
                        && tokens[i - 2].text.eq_ignore_ascii_case("LEFT")
                    {
                        i - 2
                    } else if i > start + 1
                        && ["CROSS", "LEFT", "INNER"]
                            .iter()
                            .any(|word| tokens[i - 1].text.eq_ignore_ascii_case(word))
                    {
                        i - 1
                    } else if i > start + 1
                        && ["RIGHT", "FULL", "OUTER"]
                            .iter()
                            .any(|word| tokens[i - 1].text.eq_ignore_ascii_case(word))
                    {
                        return None;
                    } else {
                        i
                    };
                    join = Some((prefix, i + 1));
                }
                break;
            }
            if token.text == "," && tokens.get(i + 1).is_some_and(|t| t.keyword("UNNEST")) {
                join = Some((i, i + 1));
                break;
            }
            if token.text == ","
                || ["WHERE", "GROUP", "ORDER", "QUALIFY", "LIMIT", "UNION"]
                    .iter()
                    .any(|word| token.text.eq_ignore_ascii_case(word))
            {
                break;
            }
        }
    }
    let from = from?;
    let (join_start, unnest) = join?;
    let select = select?;
    for index in select + 1..from {
        if !tokens[index].quoted
            && tokens[index].text == "*"
            && !(index >= 2
                && tokens[index - 1].text == "("
                && tokens[index - 2].text.eq_ignore_ascii_case("COUNT")
                && tokens.get(index + 1).is_some_and(|token| token.text == ")"))
            && !(index > select + 1
                && !["(", ",", ".", "SELECT"]
                    .iter()
                    .any(|text| tokens[index - 1].text.eq_ignore_ascii_case(text))
                && tokens.get(index + 1).is_some_and(|token| {
                    !["FROM", ")", ","]
                        .iter()
                        .any(|text| token.text.eq_ignore_ascii_case(text))
                }))
        {
            return None;
        }
    }
    if join_start <= from + 1 || tokens.get(unnest + 1)?.text != "(" {
        return None;
    }
    let close = closing_parenthesis(&tokens, unnest + 1)?;
    let expression = sql[tokens[unnest + 1].end..tokens[close].start].trim();
    let upper = expression.to_ascii_uppercase();
    if !upper.contains("GENERATE_ARRAY")
        && !upper.contains("JSON_QUERY_ARRAY")
        && !(tokens
            .get(unnest + 2)
            .is_some_and(|t| t.text.eq_ignore_ascii_case("ARRAY"))
            && tokens.get(unnest + 3).is_some_and(|t| t.text == "(")
            && tokens
                .get(unnest + 4)
                .is_some_and(|t| t.text.eq_ignore_ascii_case("SELECT")))
    {
        return None;
    }
    let last = join_start - 1;
    let alias = if tokens[last].text == ")" {
        if last < from + 4 || tokens[last - 2].text != "(" {
            return None;
        }
        &tokens[last - 3].text
    } else {
        &tokens[last].text
    };
    if alias.is_empty() || !alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let source = sql[tokens[from + 1].start..tokens[join_start].start].trim();
    let scalar_alias = source
        .trim_start()
        .to_ascii_uppercase()
        .starts_with("UNNEST(")
        && tokens[last].text == ")"
        && tokens[last - 1].text.eq_ignore_ascii_case(alias);
    if !scalar_alias {
        for index in (select + 1..from).chain(close + 1..tokens.len()) {
            if tokens[index].text.eq_ignore_ascii_case(alias)
                && tokens.get(index + 1).is_none_or(|next| next.text != ".")
                && index
                    .checked_sub(1)
                    .and_then(|previous| tokens.get(previous))
                    .is_none_or(|previous| previous.text != ".")
            {
                return None;
            }
        }
    }
    let mut generated = "__bq_lateral_array".to_owned();
    let lowercase = sql.to_ascii_lowercase();
    while lowercase.contains(&generated) {
        generated.push('_');
    }
    let join_sql = if tokens[join_start].text == "," {
        format!(
            "CROSS JOIN {}",
            &sql[tokens[unnest].start..tokens[unnest + 1].end]
        )
    } else {
        sql[tokens[join_start].start..tokens[unnest + 1].end].to_owned()
    };
    Some(format!(
        "{}(SELECT *, {expression} AS {} FROM {source}) AS {} {}{}{}",
        &sql[..tokens[from + 1].start],
        googlesql::ident(&generated),
        googlesql::ident(alias),
        join_sql,
        googlesql::ident(&generated),
        &sql[tokens[close].start..]
    ))
}

pub(super) fn retry_scalar_projection(sql: &str) -> Option<String> {
    let words = tokens(sql, false);
    if !is_read_only_select(&words) {
        return None;
    }
    let mut edits = Vec::new();
    for (i, word) in words.iter().enumerate() {
        if word.quoted
            || !word.text.eq_ignore_ascii_case("SELECT")
            || i < 3
            || words[i - 1].text != "("
            || words[i - 2].quoted
            || !words[i - 2].text.eq_ignore_ascii_case("SELECT")
            || words[i - 3].text != "("
        {
            continue;
        }
        let mut end = i + 1;
        while end < words.len() && words[end].text != ")" {
            let t = &words[end];
            if t.quoted
                || !t
                    .text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.$+-*/%".contains(c))
                || [
                    "SELECT",
                    "FROM",
                    "WHERE",
                    "AS",
                    "DISTINCT",
                    "OVER",
                    "LIMIT",
                    "GROUP",
                    "ORDER",
                    "HAVING",
                    "QUALIFY",
                    "UNION",
                    "EXCEPT",
                    "INTERSECT",
                ]
                .iter()
                .any(|v| t.text.eq_ignore_ascii_case(v))
            {
                break;
            }
            end += 1;
        }
        if end > i + 1 && end < words.len() && words[end].text == ")" {
            edits.push((word.start, word.end));
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut result = sql.to_owned();
    for (start, end) in edits.into_iter().rev() {
        result.replace_range(start..end, "");
    }
    Some(result)
}

pub(super) fn retry_unnest_struct_fields(sql: &str) -> Option<String> {
    let words = tokens(sql, false);
    if !words.first().is_some_and(|word| {
        !word.quoted
            && (word.text.eq_ignore_ascii_case("SELECT") || word.text.eq_ignore_ascii_case("WITH"))
    }) {
        return None;
    }
    let mut edits = Vec::new();
    for index in 1..words.len().saturating_sub(1) {
        if !words[index].text.eq_ignore_ascii_case("UNNEST")
            || words[index].quoted
            || words[index + 1].text != "("
            || !["FROM", "JOIN", ","]
                .iter()
                .any(|word| words[index - 1].text.eq_ignore_ascii_case(word))
        {
            continue;
        }
        let mut depth = 1usize;
        let mut end = index + 2;
        while end < words.len() && depth > 0 {
            if words[end].text == "(" {
                depth += 1;
            }
            if words[end].text == ")" {
                depth -= 1;
            }
            end += 1;
        }
        if depth != 0 {
            return None;
        }
        let simple_identifier = end == index + 4
            && words[index + 2]
                .text
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        let typed_parameter = words[index + 2].text.eq_ignore_ascii_case("CAST")
            && sql[words[index + 2].start..words[end - 1].start].contains("STRUCT(");
        if !simple_identifier && !typed_parameter {
            continue;
        }
        let next = words.get(end);
        if next.is_some_and(|word| {
            ![
                "WHERE", "GROUP", "HAVING", "ORDER", "LIMIT", "QUALIFY", "WINDOW", ")", ",",
            ]
            .iter()
            .any(|end| word.text.eq_ignore_ascii_case(end))
        }) {
            continue;
        }
        let start = words[index].start;
        let finish = words[end - 1].end;
        edits.push((
            start,
            finish,
            format!(
                "(SELECT unnest(__bq_struct_item) FROM {} AS __bq_struct_items(__bq_struct_item))",
                &sql[start..finish]
            ),
        ));
    }
    if edits.is_empty() {
        return None;
    }
    let mut result = sql.to_owned();
    for (start, end, value) in edits.into_iter().rev() {
        result.replace_range(start..end, &value);
    }
    Some(result)
}
pub(super) struct DdlTableTarget<'a> {
    pub(super) table: (&'a str, &'a str, &'a str),
    pub(super) end: usize,
    pub(super) conditional: bool,
    pub(super) replace: bool,
}

pub(super) fn ddl_table_target<'a>(
    tokens: &'a [Token],
    project: &'a str,
    default: Option<&'a str>,
) -> Option<DdlTableTarget<'a>> {
    let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| t.keyword(word));
    let create = is(0, "CREATE");
    if !create && !is(0, "DROP") {
        return None;
    }
    let replace = create && is(1, "OR") && is(2, "REPLACE");
    let mut index = if replace { 3 } else { 1 };
    if !is(index, "TABLE") {
        return None;
    }
    index += 1;
    let conditional = if create {
        is(index, "IF") && is(index + 1, "NOT") && is(index + 2, "EXISTS")
    } else {
        is(index, "IF") && is(index + 1, "EXISTS")
    };
    if conditional {
        index += if create { 3 } else { 2 };
    }
    let (target, end) = table_reference(tokens, index, project, default)?;
    Some(DdlTableTarget {
        table: target,
        end,
        conditional,
        replace,
    })
}

pub(super) fn table_reference<'a>(
    tokens: &'a [Token],
    start: usize,
    project: &'a str,
    default: Option<&'a str>,
) -> Option<((&'a str, &'a str, &'a str), usize)> {
    let first = tokens.get(start)?;
    if first.text == "(" {
        return None;
    }
    let mut parts: Vec<&str> = first.text.split('.').collect();
    let mut index = start;
    while tokens.get(index + 1).is_some_and(|t| t.text == ".") {
        index += 2;
        parts.push(&tokens.get(index)?.text);
    }
    if parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    let table = match parts.as_slice() {
        [p, d, t] => (*p, *d, *t),
        [d, t] => (project, *d, *t),
        [t] => (project, default?, *t),
        _ => return None,
    };
    Some((table, index + 1))
}

// Only on a failed bind. DuckDB reports the byte position of a native list_extract
// that received a STRUCT, even for nested calls or mixed array and record columns.
pub(super) fn struct_subscripts(db: &duckdb::Connection, sql: &str) -> Option<String> {
    let tokens = tokens(sql, false);
    if !matches!(
        tokens.first()?.text.to_ascii_uppercase().as_str(),
        "SELECT" | "WITH"
    ) || tokens[..tokens.len() - 1]
        .iter()
        .any(|t| t.text == ";" && !t.quoted)
    {
        return None;
    }
    let mut candidates = Vec::new();
    let mut probe = sql.to_owned();
    for parts in tokens.windows(4) {
        let [schema, dot, name, open] = parts else {
            unreachable!()
        };
        if schema.text != "bq_internal" || dot.text != "." || open.text != "(" {
            continue;
        }
        let replacement = match name.text.as_str() {
            "array_offset" | "subscript" => "bq_internal.field_at",
            "array_ordinal" => "struct_extract_at",
            _ => continue,
        };
        let span = schema.start..name.end;
        probe.replace_range(
            span.clone(),
            &format!("{:width$}", "list_extract", width = span.len()),
        );
        candidates.push((span, replacement));
    }
    let mut result = sql.to_owned();
    let mut changed = false;
    for _ in 0..candidates.len().min(64) {
        let position: Option<usize> = db
            .query_row(
                "SELECT (json_serialize_plan(?) ->> 'position')::UBIGINT",
                [&probe],
                |row| row.get(0),
            )
            .ok()?;
        let Some(position) = position else {
            break;
        };
        let index = candidates
            .iter()
            .position(|(span, _)| span.start == position)?;
        let (span, replacement) = candidates.swap_remove(index);
        let value = format!("{replacement:width$}", width = span.len());
        probe.replace_range(span.clone(), &value);
        result.replace_range(span, &value);
        changed = true;
    }
    changed.then_some(result)
}

pub(super) fn tokens(sql: &str, google_sql: bool) -> Vec<Token> {
    let b = sql.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b[i] == b'-' && b.get(i + 1) == Some(&b'-') || google_sql && b[i] == b'#' {
            i += if b[i] == b'#' { 1 } else { 2 };
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(b.len());
            continue;
        }
        let start = i;
        if b[i] == b'\'' || b[i] == b'"' || google_sql && b[i] == b'`' {
            let q = b[i];
            i += 1;
            while i < b.len() {
                if b[i] == q {
                    i += 1;
                    if b.get(i) == Some(&q) {
                        i += 1;
                    } else {
                        break;
                    }
                } else if b[i] == b'\\' && i + 1 < b.len() {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if (q == b'"' || google_sql) && i > start + 1 && b[i - 1] == q {
                result.push(Token {
                    start,
                    end: i,
                    text: sql[start + 1..i - 1]
                        .replace(&format!("{0}{0}", q as char), &(q as char).to_string()),
                    quoted: true,
                });
            }
            continue;
        }
        if b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 128 {
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 128) {
                i += 1;
            }
        } else {
            i += 1;
        }
        result.push(Token {
            start,
            end: i,
            text: sql[start..i].to_owned(),
            quoted: false,
        });
    }
    result
}

pub(super) fn bignumeric_order(sql: &str, stmt: &duckdb::Statement<'_>) -> Option<String> {
    use duckdb::core::LogicalTypeId;
    #[derive(Clone, Copy, PartialEq)]
    enum OrderingKind {
        Other,
        Big,
        Float,
        Array,
        FloatArray,
        Range,
    }
    let kinds: Vec<_> = (0..stmt.column_count())
        .map(|i| {
            let ty = stmt.column_logical_type(i);
            match ty.id() {
                LogicalTypeId::Struct
                    if ty.num_children() == 1
                        && ty.child_name(0) == "__bq_bignumeric"
                        && ty.child(0).id() == LogicalTypeId::Varchar =>
                {
                    OrderingKind::Big
                }
                LogicalTypeId::Struct
                    if ty.num_children() == 2
                        && ty.child_name(0) == "__bq_range_start"
                        && ty.child_name(1) == "__bq_range_end" =>
                {
                    OrderingKind::Range
                }
                LogicalTypeId::Float | LogicalTypeId::Double => OrderingKind::Float,
                LogicalTypeId::List => match ty.child(0).id() {
                    LogicalTypeId::Float | LogicalTypeId::Double => OrderingKind::FloatArray,
                    LogicalTypeId::Struct | LogicalTypeId::List => OrderingKind::Other,
                    _ => OrderingKind::Array,
                },
                _ => OrderingKind::Other,
            }
        })
        .collect();
    if kinds.iter().all(|kind| *kind == OrderingKind::Other) {
        return None;
    }
    let tokens = tokens(sql, false);
    if !tokens.first()?.text.eq_ignore_ascii_case("SELECT")
        || tokens
            .iter()
            .enumerate()
            .any(|(i, t)| !t.quoted && t.text == ";" && i + 1 != tokens.len())
        || tokens
            .get(1)
            .is_some_and(|t| t.text.eq_ignore_ascii_case("DISTINCT"))
    {
        return None;
    }
    let mut names = Vec::new();
    let mut sources = Vec::new();
    let mut index = 1;
    loop {
        let name = tokens.get(index)?;
        if !name.quoted
            && !name
                .text
                .as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        {
            return None;
        }
        index += 1;
        let mut last = name;
        while tokens.get(index).is_some_and(|t| t.text == ".") {
            let field = tokens.get(index + 1)?;
            if !field.quoted
                && !field
                    .text
                    .as_bytes()
                    .first()
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            {
                return None;
            }
            last = field;
            index += 2;
        }
        sources.push(&sql[name.start..last.end]);
        let name = if tokens.get(index).is_some_and(|t| t.keyword("AS")) {
            index += 1;
            let alias = tokens.get(index)?;
            index += 1;
            alias
        } else {
            last
        };
        names.push(&name.text);
        match tokens.get(index)? {
            t if !t.quoted && t.text == "," => index += 1,
            t if t.keyword("FROM") => break,
            _ => return None,
        }
    }
    if names.len() != kinds.len() {
        return None;
    }
    let mut depth = 0usize;
    let mut order = None;
    for (i, t) in tokens.iter().enumerate() {
        if !t.quoted {
            match t.text.as_str() {
                "(" => depth += 1,
                ")" => depth = depth.checked_sub(1)?,
                _ if depth == 0
                    && t.text.eq_ignore_ascii_case("ORDER")
                    && tokens
                        .get(i + 1)
                        .is_some_and(|n| n.text.eq_ignore_ascii_case("BY")) =>
                {
                    order = Some(i + 2)
                }
                _ => {}
            }
        }
    }
    let mut i = order?;
    let mut replacements = Vec::new();
    loop {
        let key = tokens.get(i)?;
        if !key.quoted
            && !key
                .text
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            return None;
        }
        let mut last = key;
        while tokens.get(i + 1).is_some_and(|t| t.text == ".") {
            let field = tokens.get(i + 2)?;
            if !field.quoted
                && !field
                    .text
                    .as_bytes()
                    .first()
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            {
                return None;
            }
            last = field;
            i += 2;
        }
        let key_end = last.end;
        let qualified = key_end != key.end;
        let matches = names
            .iter()
            .enumerate()
            .filter(|(index, name)| {
                if qualified {
                    sources[*index].eq_ignore_ascii_case(&sql[key.start..key_end])
                } else {
                    name.eq_ignore_ascii_case(&last.text)
                }
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let computed = tokens.get(i + 1).is_some_and(|t| t.text == "(");
        if computed {
            let mut level = 0usize;
            let mut close = i + 1;
            let mut has_range = false;
            while let Some(token) = tokens.get(close) {
                if !token.quoted {
                    if token.text == "(" {
                        level += 1;
                    } else if token.text == ")" {
                        level = level.checked_sub(1)?;
                        if level == 0 {
                            break;
                        }
                    }
                }
                has_range |= names.iter().enumerate().any(|(index, name)| {
                    kinds[index] == OrderingKind::Range && name.eq_ignore_ascii_case(&token.text)
                });
                close += 1;
            }
            if level != 0 || !has_range {
                return None;
            }
            let end = tokens.get(close)?.end;
            replacements.push((
                key.start,
                end,
                format!("bq_internal.sort_key({})", &sql[key.start..end]),
            ));
            i = close;
        }
        if !computed && matches.len() == 1 && kinds[matches[0]] != OrderingKind::Other {
            let source = sources[matches[0]];
            let mut end = key_end;
            let arithmetic = if kinds[matches[0]] == OrderingKind::Big {
                match (tokens.get(i + 1), tokens.get(i + 2)) {
                    (Some(op), Some(value))
                        if !op.quoted
                            && matches!(op.text.as_str(), "+" | "-" | "*" | "/")
                            && !value.quoted
                            && value.text.parse::<i64>().is_ok() =>
                    {
                        end = value.end;
                        i += 2;
                        Some(format!("{source} {} {}", op.text, value.text))
                    }
                    _ => None,
                }
            } else {
                None
            };
            let replacement = if kinds[matches[0]] == OrderingKind::Range {
                let desc = tokens
                    .get(i + 1)
                    .is_some_and(|t| t.text.eq_ignore_ascii_case("DESC"));
                if tokens.get(i + 1).is_some_and(|t| {
                    t.text.eq_ignore_ascii_case("ASC") || t.text.eq_ignore_ascii_case("DESC")
                }) {
                    end = tokens[i + 1].end;
                }
                let direction = if desc { "DESC" } else { "ASC" };
                let lower_nulls = if desc { "LAST" } else { "FIRST" };
                let upper_nulls = if desc { "FIRST" } else { "LAST" };
                let null_index = if end == key_end { i + 1 } else { i + 2 };
                let whole_nulls = if tokens
                    .get(null_index)
                    .is_some_and(|t| t.text.eq_ignore_ascii_case("NULLS"))
                {
                    let value = tokens.get(null_index + 1)?;
                    if !value.text.eq_ignore_ascii_case("FIRST")
                        && !value.text.eq_ignore_ascii_case("LAST")
                    {
                        return None;
                    }
                    end = value.end;
                    if value.text.eq_ignore_ascii_case("FIRST") {
                        "FIRST"
                    } else {
                        "LAST"
                    }
                } else {
                    lower_nulls
                };
                format!(
                    "CASE WHEN {source} IS NULL THEN NULL ELSE 1 END {direction} NULLS {whole_nulls}, ({source}).__bq_range_start {direction} NULLS {lower_nulls}, ({source}).__bq_range_end {direction} NULLS {upper_nulls}"
                )
            } else if kinds[matches[0]] == OrderingKind::Big {
                format!(
                    "bq_internal.big_scaled({})",
                    arithmetic.as_deref().unwrap_or(source)
                )
            } else if matches!(
                kinds[matches[0]],
                OrderingKind::Array | OrderingKind::FloatArray
            ) {
                let finite = if kinds[matches[0]] == OrderingKind::FloatArray {
                    ", finite := NOT coalesce(isnan(__bq_item), false)"
                } else {
                    ""
                };
                format!(
                    "list_transform({source}, lambda __bq_item: struct_pack(present := __bq_item IS NOT NULL{finite}, value := __bq_item))"
                )
            } else {
                format!("bq_internal.sort_key({source})")
            };
            replacements.push((key.start, end, replacement));
        }
        i += 1;
        if tokens.get(i).is_some_and(|t| {
            !t.quoted && (t.text.eq_ignore_ascii_case("ASC") || t.text.eq_ignore_ascii_case("DESC"))
        }) {
            i += 1;
        }
        if tokens
            .get(i)
            .is_some_and(|t| t.text.eq_ignore_ascii_case("NULLS"))
        {
            if !tokens.get(i + 1).is_some_and(|t| {
                t.text.eq_ignore_ascii_case("FIRST") || t.text.eq_ignore_ascii_case("LAST")
            }) {
                return None;
            }
            i += 2;
        }
        match tokens.get(i) {
            None => break,
            Some(t) if !t.quoted && t.text == ";" && i + 1 == tokens.len() => break,
            Some(t) if !t.quoted && t.text == "," => i += 1,
            Some(t)
                if !t.quoted
                    && (t.text.eq_ignore_ascii_case("LIMIT")
                        || t.text.eq_ignore_ascii_case("OFFSET")) =>
            {
                break;
            }
            _ => return None,
        }
    }
    if replacements.is_empty() {
        return None;
    }
    let mut result = sql.to_owned();
    for (start, end, source) in replacements.into_iter().rev() {
        result.replace_range(start..end, &source);
    }
    Some(result)
}

#[cfg(test)]
mod correlation_tests {
    use super::*;

    #[test]
    fn legacy_float_order_uses_shared_sort_key() {
        let engine = crate::Engine::open(None).unwrap();
        let db = engine.lock().unwrap();
        let sql = "SELECT x FROM (VALUES (1.0::DOUBLE), ('NaN'::DOUBLE), (NULL::DOUBLE), (-1.0::DOUBLE)) t(x) ORDER BY x DESC NULLS FIRST";
        let stmt = db.prepare(sql).unwrap();
        let rewritten = bignumeric_order(sql, &stmt).unwrap();
        let mut stmt = db.prepare(&rewritten).unwrap();
        let rows: Vec<Option<f64>> = stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        assert!(rows[0].is_none());
        assert_eq!(rows[1], Some(1.0));
        assert_eq!(rows[2], Some(-1.0));
        assert!(rows[3].unwrap().is_nan());
    }

    #[test]
    fn token_scopes_ignore_quoted_delimiters_and_keywords() {
        let tokens = tokens("SELECT (`)`, (x)), `SELECT` /* ) */", true);
        assert!(tokens[0].keyword("select"));
        assert!(!tokens.last().unwrap().keyword("SELECT"));
        assert_eq!(closing_parenthesis(&tokens, 1), Some(7));
        assert_eq!(depths(&tokens), vec![0, 0, 1, 1, 1, 2, 1, 0, 0, 0]);
    }

    #[test]
    fn recognizes_platform_specific_correlated_binding_errors() {
        for error in [
            "Invalid Error: unordered_map::at",
            "Invalid Error: unordered_map::at: key not found",
        ] {
            assert!(correlated_binding_error(error));
        }
        assert!(!correlated_binding_error("Invalid Error: another error"));
        assert!(!correlated_binding_error(
            "Invalid Error: unordered_map::at: different failure"
        ));
    }

    #[test]
    fn generated_array_retry_rejects_exposed_source_structs_and_mutations() {
        for sql in [
            "SELECT * FROM t CROSS JOIN UNNEST(bq_internal.generate_array(1,t.n)) x(x)",
            "SELECT * FROM t, UNNEST(bq_internal.generate_array(1,t.n)) x(x)",
            "SELECT to_json(t) FROM t, UNNEST(bq_internal.generate_array(1,t.n)) x(x)",
            "SELECT to_json(t) FROM t CROSS JOIN UNNEST(bq_internal.generate_array(1,t.n)) x(x)",
            "SELECT count(struct_pack(*)) FROM t CROSS JOIN UNNEST(bq_internal.generate_array(1,t.n)) x(x)",
            "SELECT x FROM t CROSS JOIN UNNEST(bq_internal.generate_array(1,t.n)) x(x) WHERE to_json(t) IS NOT NULL",
            "INSERT INTO dest SELECT x FROM t CROSS JOIN UNNEST(bq_internal.generate_array(1,t.n)) x(x)",
        ] {
            assert!(retry_correlated_generated_array(sql).is_none(), "{sql}");
        }
    }

    #[test]
    fn parameterized_preflight_does_not_execute_volatile_source() {
        let engine = crate::Engine::open(None).unwrap();
        engine
            .lock()
            .unwrap()
            .execute_batch("CREATE SEQUENCE main.__bq_retry_sequence START 1")
            .unwrap();
        let config = serde_json::json!({"parameterMode":"POSITIONAL", "queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
        let sql = "WITH t AS (SELECT nextval('__bq_retry_sequence') AS id, ? AS n) SELECT id, x FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(?,n)) x ORDER BY x";
        let result = engine.query("p", sql, &config).unwrap();
        assert_eq!(
            result.rows,
            vec![
                serde_json::json!({"id":1,"x":1}),
                serde_json::json!({"id":1,"x":2})
            ]
        );
        let next: i64 = engine
            .lock()
            .unwrap()
            .query_row("SELECT nextval('__bq_retry_sequence')", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(next, 2);
    }

    #[test]
    fn scalar_retry_keeps_table_and_array_subqueries() {
        let sql = "WITH t AS (SELECT 1 AS x) SELECT (SELECT (SELECT x + y) FROM UNNEST([2]) y), EXISTS(SELECT 1), 1 IN (SELECT 1) FROM t, UNNEST(ARRAY(SELECT 1)) a, (SELECT 1 AS n) b";
        let result = retry_scalar_projection(sql).unwrap();
        assert_eq!(
            result,
            "WITH t AS (SELECT 1 AS x) SELECT (SELECT ( x + y) FROM UNNEST([2]) y), EXISTS(SELECT 1), 1 IN (SELECT 1) FROM t, UNNEST(ARRAY(SELECT 1)) a, (SELECT 1 AS n) b"
        );
        assert!(
            retry_scalar_projection(
                "WITH t AS (SELECT 1) INSERT INTO t SELECT (SELECT (SELECT 1))"
            )
            .is_none()
        );
    }
}
