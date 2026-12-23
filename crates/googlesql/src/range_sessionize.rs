use crate::lexer::{function_args, skip_comment, skip_quoted};
use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

fn literal(value: &str) -> Option<String> {
    let value = value.trim();
    let quote = value.chars().next()?;
    if !matches!(quote, '\'' | '"') || !value.ends_with(quote) {
        return None;
    }
    if value.len() < 2 {
        return None;
    }
    let name = &value[1..value.len() - 1];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(format!("`{name}`"))
}

fn render(args: &[String]) -> Result<String, &'static str> {
    if !(3..=4).contains(&args.len()) {
        return Err("invalid RANGE_SESSIONIZE arguments");
    }
    let table = args[0].trim();
    let source = if table
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("TABLE"))
        && table.as_bytes().get(5).is_some_and(u8::is_ascii_whitespace)
    {
        let name = table[5..].trim();
        if name.is_empty()
            || !(name.starts_with('`')
                && name.ends_with('`')
                && name.len() > 2
                && !name[1..name.len() - 1].contains('`')
                || name.split('.').all(|part| {
                    !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                }))
        {
            return Err("invalid RANGE_SESSIONIZE table");
        }
        name.to_string()
    } else if table.starts_with('(') && table.ends_with(')') {
        table.to_string()
    } else {
        return Err("invalid RANGE_SESSIONIZE table");
    };
    let range = literal(&args[1]).ok_or("invalid range column")?;
    let parts = args[2].trim();
    if !parts.starts_with('[') || !parts.ends_with(']') {
        return Err("invalid partition columns");
    }
    let chars: Vec<char> = parts.chars().collect();
    let (parts, end) = function_args(&chars, 0)?;
    if end != chars.len() {
        return Err("invalid partition columns");
    }
    let parts: Vec<String> = parts
        .iter()
        .map(|p| literal(p).ok_or("invalid partition column"))
        .collect::<Result<_, _>>()?;
    let mode = if args.len() == 4 {
        literal(&args[3]).ok_or("invalid session mode")?
    } else {
        "`MEETS`".to_string()
    };
    let compare = if mode.eq_ignore_ascii_case("`MEETS`") {
        ">"
    } else if mode.eq_ignore_ascii_case("`OVERLAPS`") {
        ">="
    } else {
        return Err("invalid session mode");
    };
    let mut partition_columns = vec![format!("(bq_row.{range} IS NULL)")];
    partition_columns.extend(parts.iter().map(|p| format!("bq_row.{p}")));
    let keys = partition_columns.join(", ");
    let partition = format!("PARTITION BY {keys} ");
    let session_partition = format!("{keys}, bq_group");
    let ordering = format!(
        "{partition}ORDER BY (bq_row.{range}).__bq_range_start NULLS FIRST, (bq_row.{range}).__bq_range_end NULLS LAST"
    );
    let prior = format!("{ordering} ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING");
    Ok(format!(
        r#"(
        SELECT bq_row.*,
            CASE WHEN bq_row.{range} IS NULL THEN NULL ELSE struct_pack(
                __bq_range_start := CASE WHEN bool_or((bq_row.{range}).__bq_range_start IS NULL) OVER (PARTITION BY {session_partition})
                    THEN NULL ELSE min((bq_row.{range}).__bq_range_start) OVER (PARTITION BY {session_partition}) END,
                __bq_range_end := CASE WHEN bool_or((bq_row.{range}).__bq_range_end IS NULL) OVER (PARTITION BY {session_partition})
                    THEN NULL ELSE max((bq_row.{range}).__bq_range_end) OVER (PARTITION BY {session_partition}) END
            ) END AS session_range
        FROM (
            SELECT *, sum(bq_new) OVER ({ordering} ROWS UNBOUNDED PRECEDING) AS bq_group
            FROM (
                SELECT *, CASE WHEN bq_prior_count = 0 THEN 1 WHEN bq_unbounded > 0 THEN 0
                    WHEN (bq_row.{range}).__bq_range_start {compare} bq_prior_end THEN 1 ELSE 0 END AS bq_new
                FROM (
                    SELECT *, count(*) OVER ({prior}) AS bq_prior_count,
                        count(*) FILTER (WHERE (bq_row.{range}).__bq_range_end IS NULL) OVER ({prior}) AS bq_unbounded,
                        max((bq_row.{range}).__bq_range_end) OVER ({prior}) AS bq_prior_end
                    FROM (SELECT bq_input AS bq_row FROM {source} AS bq_input)
                )
            )
        )
    )"#
    ))
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(16)
        .any(|w| w.eq_ignore_ascii_case(b"RANGE_SESSIONIZE"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated quote")?;
            out.extend(chars[i..end].iter());
            i = end;
        } else if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
        } else if (i == 0 || !chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_')
            && chars.get(i..i + 16).is_some_and(|v| {
                v.iter()
                    .zip("RANGE_SESSIONIZE".chars())
                    .all(|(a, b)| a.eq_ignore_ascii_case(&b))
            })
        {
            let mut open = i + 16;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if chars.get(open) != Some(&'(') {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            let (args, end) = function_args(&chars, open)?;
            out.push_str(&render(&args)?);
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(Cow::Owned(out))
}
