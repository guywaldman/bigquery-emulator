use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

struct Token {
    text: String,
    start: usize,
    end: usize,
    depth: usize,
}

fn tokens(chars: &[char]) -> Result<Vec<Token>, &'static str> {
    let mut out = Vec::new();
    let (mut i, mut depth) = (0, 0usize);
    while i < chars.len() {
        if i % 1024 == 0 {
            super::cancellation::check()?;
        }
        if let Some(end) = super::skip_comment(chars, i)? {
            i = end;
            continue;
        }
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if matches!(chars[i], '\'' | '"' | '`') {
            i = super::skip_quoted(chars, i).ok_or("unterminated quote")?;
        } else if chars[i].is_ascii_alphanumeric() || chars[i] == '_' {
            i += 1;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
        } else {
            if chars[i] == ')' {
                depth = depth.checked_sub(1).ok_or("unbalanced parentheses")?;
            }
            i += 1;
        }
        out.push(Token {
            text: chars[start..i].iter().collect(),
            start,
            end: i,
            depth,
        });
        if chars[start] == '(' {
            depth += 1;
        }
    }
    if depth != 0 {
        return Err("unbalanced parentheses");
    }
    Ok(out)
}

fn eq(t: &Token, s: &str) -> bool {
    t.text.eq_ignore_ascii_case(s)
}
fn ident(t: &Token) -> bool {
    t.text.starts_with('`')
        || t.text
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
}

fn select_scopes(tokens: &[Token]) -> Result<Vec<Option<usize>>, &'static str> {
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut scopes = Vec::with_capacity(tokens.len());
    for (i, token) in tokens.iter().enumerate() {
        if i.is_multiple_of(1024) {
            super::cancellation::check()?;
        }
        stack.truncate(token.depth + 1);
        while stack.len() <= token.depth {
            stack.push(stack.last().copied().flatten());
        }
        if eq(token, "SELECT") {
            stack[token.depth] = Some(i);
        }
        scopes.push(stack[token.depth]);
    }
    Ok(scopes)
}

fn rename_qualifier(sql: &str, from: &str, to: &str) -> Result<String, &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let tokens = tokens(&chars)?;
    let mut out = String::new();
    let mut pos = 0;
    for pair in tokens.windows(2) {
        if pair[0].text.eq_ignore_ascii_case(from) && eq(&pair[1], ".") {
            out.extend(&chars[pos..pair[0].start]);
            out.push_str(to);
            pos = pair[0].end;
        }
    }
    out.extend(&chars[pos..]);
    Ok(out)
}

pub(crate) fn rewrite_scoped(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(5)
        .any(|s| s.eq_ignore_ascii_case(b"GROUP"))
        || !sql
            .as_bytes()
            .windows(4)
            .any(|s| s.eq_ignore_ascii_case(b"ROWS"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    super::query_blocks::rewrite(sql, rewrite)
}

pub(crate) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(5)
        .any(|s| s.eq_ignore_ascii_case(b"GROUP"))
        || !sql
            .as_bytes()
            .windows(4)
            .any(|s| s.eq_ignore_ascii_case(b"ROWS"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let ts = tokens(&chars)?;
    let markers: Vec<usize> = (0..ts.len().saturating_sub(6))
        .filter(|&i| {
            ts[i].depth > 0
                && eq(&ts[i], "WITH")
                && ident(&ts[i + 1])
                && eq(&ts[i + 2], "(")
                && eq(&ts[i + 3], ")")
                && eq(&ts[i + 4], "AS")
                && eq(&ts[i + 5], "GROUP")
                && eq(&ts[i + 6], "ROWS")
        })
        .collect();
    if markers.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    if markers.len() > 64 {
        return Err("GROUP ROWS nesting limit exceeded");
    }
    let m = *markers.last().unwrap();
    let marker_depth = ts[m].depth;
    if marker_depth == 0 || m == 0 || !eq(&ts[m - 1], "(") {
        return Err("unsupported GROUP ROWS scope");
    }
    let end = (m + 7..ts.len())
        .find(|&i| eq(&ts[i], ")") && ts[i].depth == marker_depth - 1)
        .ok_or("invalid GROUP ROWS scope")?;
    let body_select = (m + 7..end)
        .find(|&i| eq(&ts[i], "SELECT") && ts[i].depth == marker_depth)
        .ok_or("invalid GROUP ROWS query")?;
    if body_select != m + 7 && !eq(&ts[m + 7], ",") {
        return Err("invalid GROUP ROWS query");
    }
    if ts[m + 7..end]
        .iter()
        .any(|t| eq(t, "WITH") && t.depth > marker_depth)
    {
        return Err("nested GROUP ROWS query with WITH is unsupported");
    }
    if ts[m + 7..end].windows(3).any(|w| {
        ["FROM", "JOIN"].iter().any(|word| eq(&w[0], word))
            && eq(&w[1], &ts[m + 1].text)
            && !eq(&w[2], "(")
    }) {
        return Err("GROUP ROWS name shadows a table");
    }
    let froms: Vec<usize> = ts
        .iter()
        .enumerate()
        .filter(|(_, t)| t.depth == 0 && eq(t, "FROM"))
        .map(|(i, _)| i)
        .collect();
    if froms.len() != 1
        || ts
            .iter()
            .any(|t| t.depth == 0 && ["UNION", "INTERSECT", "EXCEPT"].iter().any(|w| eq(t, w)))
    {
        return Err("GROUP ROWS requires a single physical relation");
    }
    let f = froms[0];
    let source_end = (f + 1..ts.len())
        .find(|&i| {
            ts[i].depth == 0
                && [
                    "WHERE", "GROUP", "HAVING", "QUALIFY", "ORDER", "LIMIT", "WINDOW", ";",
                ]
                .iter()
                .any(|w| eq(&ts[i], w))
        })
        .unwrap_or(ts.len());
    let source = &ts[f + 1..source_end];
    if source.is_empty() {
        return Err("GROUP ROWS requires a single relation");
    }
    let (n, table, scalar) =
        if eq(&source[0], "UNNEST") && source.get(1).is_some_and(|t| eq(t, "(")) {
            let close = source
                .iter()
                .position(|t| eq(t, ")") && t.depth == 0)
                .ok_or("invalid GROUP ROWS source")?;
            let safe = source[2..close].iter().all(|t| {
                t.text.starts_with(['\'', '"'])
                    || t.text.chars().all(|c| c.is_ascii_digit())
                    || [
                        "NULL",
                        "TRUE",
                        "FALSE",
                        "CAST",
                        "AS",
                        "ARRAY",
                        "INT64",
                        "INT32",
                        "UINT32",
                        "UINT64",
                        "INTEGER",
                        "STRING",
                        "BOOL",
                        "BOOLEAN",
                        "FLOAT64",
                        "DOUBLE",
                        "FLOAT",
                        "NUMERIC",
                        "BIGNUMERIC",
                        "[",
                        "]",
                        "(",
                        ")",
                        ",",
                        "+",
                        "-",
                        ".",
                        "<",
                        ">",
                    ]
                    .iter()
                    .any(|word| eq(t, word))
            });
            if !safe {
                return Err("GROUP ROWS UNNEST input type is unsupported");
            }
            (close + 1, None, true)
        } else if eq(&source[0], "(") {
            let close = source
                .iter()
                .position(|t| eq(t, ")") && t.depth == 0)
                .ok_or("invalid GROUP ROWS source")?;
            (close + 1, None, false)
        } else if ident(&source[0]) {
            let mut n = 1;
            while n + 1 < source.len() && eq(&source[n], ".") && ident(&source[n + 1]) {
                n += 2;
            }
            (n, Some(source[n - 1].text.as_str()), false)
        } else {
            return Err("GROUP ROWS requires a single relation");
        };
    let alias = if n == source.len() {
        table.map(|table| table.trim_matches('`').rsplit('.').next().unwrap_or(""))
    } else if n + 1 == source.len() && ident(&source[n]) {
        Some(source[n].text.as_str())
    } else if n + 2 == source.len() && eq(&source[n], "AS") && ident(&source[n + 1]) {
        Some(source[n + 1].text.as_str())
    } else {
        None
    }
    .ok_or("GROUP ROWS requires a single relation with an alias")?;
    if alias.is_empty() {
        return Err("invalid GROUP ROWS source alias");
    }
    let group_name = &ts[m + 1].text;
    let mut replacements = Vec::new();
    let alias_sql = if alias.starts_with('`') {
        super::ident(alias.trim_matches('`'))
    } else {
        alias.to_string()
    };
    let row = if scalar {
        format!("struct_pack({alias_sql} := {alias_sql})")
    } else {
        alias_sql
    };
    replacements.push((ts[m + 1].end, ts[m + 6].end, format!(" AS (SELECT __bq_group_row.* FROM UNNEST(list({row})) AS __bq_group_items(__bq_group_row))")));
    if let Some((replacement, projection_end)) =
        super::value_table::rewrite(&chars, ts[body_select].end, false, marker_depth)?
    {
        replacements.push((ts[body_select].start, projection_end, replacement));
    }
    let references: Vec<_> = (m + 7..end)
        .filter(|&i| {
            eq(&ts[i], group_name)
                && ts.get(i + 1).is_some_and(|t| eq(t, "("))
                && ts.get(i + 2).is_some_and(|t| eq(t, ")"))
        })
        .collect();
    let qualified_alias = if references.len() == 1
        && references[0] > 0
        && eq(&ts[references[0] - 1], "FROM")
        && !ts[m + 7..end]
            .iter()
            .any(|t| t.depth == marker_depth && eq(t, "JOIN"))
    {
        let reference_depth = ts[references[0]].depth;
        let mut next = references[0] + 3;
        if ts.get(next).is_some_and(|t| eq(t, "AS")) {
            next += 1;
        }
        let reserved = [
            "WHERE",
            "GROUP",
            "HAVING",
            "ORDER",
            "LIMIT",
            "QUALIFY",
            "WINDOW",
            "UNION",
            "EXCEPT",
            "INTERSECT",
        ];
        let target = if let Some(alias) = ts.get(next).filter(|t| {
            t.depth == reference_depth && ident(t) && !reserved.iter().any(|word| eq(t, word))
        }) {
            next += 1;
            alias.text.as_str()
        } else {
            group_name.as_str()
        };
        if next >= end
            || ts[next].depth < reference_depth
            || reserved.iter().any(|word| eq(&ts[next], word))
        {
            Some(target)
        } else {
            None
        }
    } else {
        None
    };
    let scopes = select_scopes(&ts)?;
    let mut referenced = false;
    for i in m + 7..end {
        if ts[i].text.eq_ignore_ascii_case(alias) && ts.get(i + 1).is_some_and(|t| eq(t, ".")) {
            if references.len() != 1 || scopes[i] != scopes[references[0]] {
                return Err("qualified outer references across GROUP ROWS scopes are unsupported");
            }
            if ts.get(i + 3).is_some_and(|t| eq(t, "(")) {
                return Err("qualified function in GROUP ROWS is unsupported");
            }
            let target = qualified_alias
                .ok_or("qualified outer references in GROUP ROWS are unsupported")?;
            if let Some((_, _, projection)) = replacements
                .iter_mut()
                .find(|(start, end, _)| ts[i].start >= *start && ts[i].start < *end)
            {
                if alias.eq_ignore_ascii_case("bq_internal") {
                    return Err("reserved GROUP ROWS source alias");
                }
                *projection = rename_qualifier(projection, alias, target)?;
            } else {
                replacements.push((ts[i].start, ts[i].end, target.to_string()));
            }
        }
        if references.contains(&i) {
            if i == 0 || !["FROM", "JOIN", ","].iter().any(|w| eq(&ts[i - 1], w)) {
                return Err("unsupported GROUP ROWS reference");
            }
            referenced = true;
            replacements.push((ts[i + 1].start, ts[i + 2].end, String::new()));
        }
    }
    replacements.sort_unstable_by_key(|(start, _, _)| *start);
    if !referenced {
        return Err("unreferenced GROUP ROWS declaration is unsupported");
    }
    let mut out = String::new();
    let mut pos = 0;
    for (start, end, replacement) in replacements {
        out.extend(&chars[pos..start]);
        out.push_str(&replacement);
        pos = end;
    }
    out.extend(&chars[pos..]);
    if markers.len() > 1 {
        return Ok(Cow::Owned(rewrite(&out)?.into_owned()));
    }
    Ok(Cow::Owned(out))
}
