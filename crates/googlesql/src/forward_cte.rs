use alloc::{borrow::Cow, format, string::String, vec::Vec};

fn whitespace(chars: &[char], mut i: usize) -> usize {
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    i
}
fn word(chars: &[char], i: usize) -> Option<(String, usize)> {
    let mut end = i;
    if !chars
        .get(end)
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
    {
        return None;
    }
    while chars
        .get(end)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    {
        end += 1;
    }
    Some((chars[i..end].iter().collect(), end))
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .trim_start()
        .get(..4)
        .is_some_and(|word| word.eq_ignore_ascii_case("WITH"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    if sql.contains("--") || sql.contains("/*") || sql.contains('`') {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut cursor = whitespace(&chars, 0);
    let Some((first, end)) = word(&chars, cursor) else {
        return Ok(Cow::Borrowed(sql));
    };
    if !first.eq_ignore_ascii_case("WITH") {
        return Ok(Cow::Borrowed(sql));
    }
    cursor = whitespace(&chars, end);
    let Some((recursive, end)) = word(&chars, cursor) else {
        return Ok(Cow::Borrowed(sql));
    };
    if !recursive.eq_ignore_ascii_case("RECURSIVE") {
        return Ok(Cow::Borrowed(sql));
    }
    cursor = whitespace(&chars, end);
    let mut names = Vec::new();
    let mut declarations = Vec::new();
    let mut bodies = Vec::new();
    loop {
        crate::cancellation::check()?;
        if names.len() >= 1024 {
            return Err("too many common table expressions");
        }
        let start = cursor;
        let Some((name, end)) = word(&chars, cursor) else {
            return Ok(Cow::Borrowed(sql));
        };
        cursor = whitespace(&chars, end);
        if chars.get(cursor) == Some(&'(') {
            cursor = whitespace(&chars, crate::lexer::parenthesis_end(&chars, cursor)?);
        }
        let Some((as_word, end)) = word(&chars, cursor) else {
            return Ok(Cow::Borrowed(sql));
        };
        if !as_word.eq_ignore_ascii_case("AS") {
            return Ok(Cow::Borrowed(sql));
        }
        cursor = whitespace(&chars, end);
        if chars.get(cursor) != Some(&'(') {
            return Ok(Cow::Borrowed(sql));
        }
        let body_start = cursor + 1;
        cursor = crate::lexer::parenthesis_end(&chars, cursor)?;
        let body: String = chars[body_start..cursor - 1].iter().collect();
        let body_chars: Vec<char> = body.chars().collect();
        let tokens = crate::recursive_sets::tokens(&body_chars)?;
        if tokens.iter().any(|t| t.word == "WITH") {
            return Ok(Cow::Borrowed(sql));
        }
        names.push(name.to_ascii_uppercase());
        declarations.push(chars[start..cursor].iter().collect::<String>());
        bodies.push(body_chars);
        cursor = whitespace(&chars, cursor);
        if chars.get(cursor) != Some(&',') {
            break;
        }
        cursor = whitespace(&chars, cursor + 1);
    }
    if names.len() < 2
        || names
            .iter()
            .enumerate()
            .any(|(i, n)| names[..i].contains(n))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let mut deps = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        let tokens = crate::recursive_sets::tokens(body)?;
        let mut row = Vec::new();
        for pair in tokens.windows(2) {
            if pair[0].depth == pair[1].depth
                && body[pair[0].end..pair[1].start].contains(&',')
                && names.contains(&pair[1].word)
            {
                return Ok(Cow::Borrowed(sql));
            }
            if !matches!(pair[0].word.as_str(), "FROM" | "JOIN") || pair[0].depth != pair[1].depth {
                continue;
            }
            if !body[pair[0].end..pair[1].start]
                .iter()
                .all(|c| c.is_whitespace())
            {
                continue;
            }
            if body.get(pair[1].end) == Some(&'.') {
                continue;
            }
            if let Some(j) = names.iter().position(|name| *name == pair[1].word)
                && i != j
                && !row.contains(&j)
            {
                row.push(j);
            }
        }
        deps.push(row);
    }
    let mut order = Vec::new();
    while order.len() < names.len() {
        let Some(next) = (0..names.len())
            .find(|i| !order.contains(i) && deps[*i].iter().all(|j| order.contains(j)))
        else {
            return Err("cyclic common table expression dependencies");
        };
        order.push(next);
    }
    if order.iter().copied().eq(0..names.len()) {
        return Ok(Cow::Borrowed(sql));
    }
    let remaining: String = chars[cursor..].iter().collect();
    Ok(Cow::Owned(format!(
        "WITH RECURSIVE {} {remaining}",
        order
            .into_iter()
            .map(|i| declarations[i].clone())
            .collect::<Vec<_>>()
            .join(", ")
    )))
}
