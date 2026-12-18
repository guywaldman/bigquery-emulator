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
            eq(&ts[i], "WITH")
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
    if markers.len() != 1 {
        return Err("multiple GROUP ROWS declarations are unsupported");
    }
    let m = markers[0];
    if ts[m].depth != 1
        || m == 0
        || !eq(&ts[m - 1], "(")
        || !ts.get(m + 7).is_some_and(|t| eq(t, "SELECT"))
    {
        return Err("unsupported GROUP ROWS scope");
    }
    let end = (m + 7..ts.len())
        .find(|&i| eq(&ts[i], ")") && ts[i].depth == 0)
        .ok_or("invalid GROUP ROWS scope")?;
    if ts[m + 7..end]
        .iter()
        .any(|t| eq(t, "SELECT") && t.depth != 1)
    {
        return Err("nested GROUP ROWS query is unsupported");
    }
    let froms: Vec<usize> = ts
        .iter()
        .enumerate()
        .filter(|(_, t)| t.depth == 0 && eq(t, "FROM"))
        .map(|(i, _)| i)
        .collect();
    if froms.len() != 1
        || ts.iter().any(|t| {
            t.depth == 0
                && ["WITH", "UNION", "INTERSECT", "EXCEPT"]
                    .iter()
                    .any(|w| eq(t, w))
        })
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
    if source.is_empty() || !ident(&source[0]) {
        return Err("GROUP ROWS requires a single physical relation");
    }
    let mut n = 1;
    while n + 1 < source.len() && eq(&source[n], ".") && ident(&source[n + 1]) {
        n += 2;
    }
    let table = &source[n - 1].text;
    let alias = if n == source.len() {
        table.trim_matches('`').rsplit('.').next().unwrap_or("")
    } else if n + 1 == source.len() && ident(&source[n]) {
        &source[n].text
    } else if n + 2 == source.len() && eq(&source[n], "AS") && ident(&source[n + 1]) {
        &source[n + 1].text
    } else {
        return Err("GROUP ROWS requires a single physical relation");
    };
    if alias.is_empty() {
        return Err("invalid GROUP ROWS source alias");
    }
    if ts[m + 7..end]
        .windows(2)
        .any(|w| eq(&w[0], "AS") && eq(&w[1], "STRUCT"))
    {
        return Err("SELECT AS STRUCT in GROUP ROWS is unsupported");
    }
    let group_name = &ts[m + 1].text;
    let mut replacements = Vec::new();
    replacements.push((ts[m+1].end, ts[m+6].end, format!(" AS (SELECT __bq_group_row.* FROM UNNEST(list({})) AS __bq_group_items(__bq_group_row))", if alias.starts_with('`') { super::ident(alias.trim_matches('`')) } else { alias.to_string() })));
    for i in m + 7..end {
        if ts[i].text.eq_ignore_ascii_case(alias) && ts.get(i + 1).is_some_and(|t| eq(t, ".")) {
            return Err("qualified outer references in GROUP ROWS are unsupported");
        }
        if eq(&ts[i], group_name)
            && ts.get(i + 1).is_some_and(|t| eq(t, "("))
            && ts.get(i + 2).is_some_and(|t| eq(t, ")"))
        {
            if i == 0 || !["FROM", "JOIN", ","].iter().any(|w| eq(&ts[i - 1], w)) {
                return Err("unsupported GROUP ROWS reference");
            }
            replacements.push((ts[i + 1].start, ts[i + 2].end, String::new()));
        }
    }
    if replacements.len() == 1 {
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
    Ok(Cow::Owned(out))
}
