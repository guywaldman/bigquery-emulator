use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

struct Token {
    start: usize,
    end: usize,
    depth: usize,
    text: String,
}

fn ordinal(sql: &str, index: usize) -> Option<String> {
    let (_, projection) = crate::clause(sql, "SELECT")?;
    let (projection, _) = crate::clause(projection, "FROM")?;
    let wrapped: Vec<char> = format!("({projection})").chars().collect();
    let (items, _) = crate::function_args(&wrapped, 0).ok()?;
    let item = items.get(index.checked_sub(1)?)?.trim();
    let expression = crate::clause(item, "AS").map_or(item, |(expr, _)| expr.trim());
    if expression.split('.').all(|part| {
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    }) {
        Some(expression.to_string())
    } else {
        None
    }
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(7)
        .any(|w| w.eq_ignore_ascii_case(b"COLLATE"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    crate::query_blocks::rewrite(sql, rewrite_block)
}

fn rewrite_block(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(7)
        .any(|w| w.eq_ignore_ascii_case(b"COLLATE"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut depth = 0usize;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if let Some(end) = crate::skip_comment(&chars, i)? {
            i = end;
            continue;
        }
        let start = i;
        if matches!(chars[i], '\'' | '"' | '`') {
            i = crate::skip_quoted(&chars, i).ok_or("unterminated quote")?;
        } else if chars[i].is_ascii_alphanumeric() || chars[i] == '_' {
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
        } else {
            if chars[i] == ')' {
                depth = depth.saturating_sub(1);
            }
            i += 1;
        }
        tokens.push(Token {
            start,
            end: i,
            depth,
            text: chars[start..i].iter().collect(),
        });
        if chars[start] == '(' {
            depth += 1;
        }
    }
    let mut in_order = vec![false];
    let mut in_partition = vec![false];
    let mut changes = Vec::new();
    for (n, token) in tokens.iter().enumerate() {
        in_order.resize(token.depth + 1, false);
        in_partition.resize(token.depth + 1, false);
        if token.text.eq_ignore_ascii_case("BY")
            && n > 0
            && tokens[n - 1].depth == token.depth
            && tokens[n - 1].text.eq_ignore_ascii_case("ORDER")
        {
            in_order[token.depth] = true;
            in_partition[token.depth] = false;
        } else if token.text.eq_ignore_ascii_case("BY")
            && n > 0
            && tokens[n - 1].depth == token.depth
            && tokens[n - 1].text.eq_ignore_ascii_case("PARTITION")
        {
            in_partition[token.depth] = true;
            in_order[token.depth] = false;
        } else if [
            "FROM",
            "WHERE",
            "GROUP",
            "HAVING",
            "QUALIFY",
            "LIMIT",
            "ROWS",
            "RANGE",
            "UNION",
            "EXCEPT",
            "INTERSECT",
            "WINDOW",
        ]
        .iter()
        .any(|word| token.text.eq_ignore_ascii_case(word))
        {
            in_order[token.depth] = false;
            in_partition[token.depth] = false;
        }
        if token.text.eq_ignore_ascii_case("COLLATE")
            && (in_order[token.depth] || in_partition[token.depth])
            && n > 0
            && tokens[n - 1].depth == token.depth
            && (tokens[n - 1].text == "," || tokens[n - 1].text.eq_ignore_ascii_case("BY"))
            && tokens
                .get(n + 1)
                .is_some_and(|t| t.text == "(" && t.depth == token.depth)
        {
            let open = tokens[n + 1].start;
            let (args, end) = crate::function_args(&chars, open)?;
            if let [value, spec] = args.as_slice() {
                changes.push((
                    token.start,
                    end,
                    format!("bq_collation_key({value}, {spec})"),
                ));
                continue;
            }
        }
        if !token.text.eq_ignore_ascii_case("COLLATE")
            || !in_order[token.depth]
            || n == 0
            || n + 1 >= tokens.len()
        {
            continue;
        }
        let spec = &tokens[n + 1];
        if spec.depth != token.depth || spec.text.len() < 2 {
            continue;
        }
        let quote = spec.text.as_bytes()[0];
        let value = &spec.text[1..spec.text.len() - 1];
        if !matches!(quote, b'\'' | b'"')
            || spec.text.as_bytes()[spec.text.len() - 1] != quote
            || !value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b':'))
        {
            continue;
        }
        let mut first = n - 1;
        while first >= 2 && tokens[first - 1].text == "." && tokens[first - 2].depth == token.depth
        {
            first -= 2;
        }
        if tokens[first].depth != token.depth || first == 0 {
            continue;
        }
        let previous = &tokens[first - 1];
        if previous.depth != token.depth
            || !(previous.text == "," || previous.text.eq_ignore_ascii_case("BY"))
        {
            continue;
        }
        let name: String = chars[tokens[first].start..tokens[n - 1].end]
            .iter()
            .collect();
        let expression = if let Ok(index) = name.parse::<usize>() {
            if token.depth != 0 {
                continue;
            }
            let Some(expr) = ordinal(sql, index) else {
                continue;
            };
            expr
        } else if name.split('.').all(|part| {
            let mut c = part.chars();
            c.next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
        }) {
            name
        } else {
            continue;
        };
        changes.push((
            tokens[first].start,
            spec.end,
            format!("bq_collation_key({expression}, '{value}')"),
        ));
    }
    if changes.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    let mut out = String::new();
    let mut start = 0;
    for (from, to, replacement) in changes {
        out.extend(&chars[start..from]);
        out.push_str(&replacement);
        start = to;
    }
    out.extend(&chars[start..]);
    Ok(Cow::Owned(out))
}
