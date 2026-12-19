use crate::lexer::{function_args, skip_comment, skip_quoted};
use alloc::{borrow::Cow, format, string::String, vec::Vec};

fn render(name: &str, args: &[String]) -> Result<String, &'static str> {
    let hop = name.eq_ignore_ascii_case("HOP");
    let required = if hop { 4 } else { 3 };
    if !(required..=required + 1).contains(&args.len()) {
        return Err("invalid window table function arguments");
    }
    let table = args[0].trim();
    let source = if table
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("TABLE"))
        && table.as_bytes().get(5).is_some_and(u8::is_ascii_whitespace)
    {
        let table = table[5..].trim();
        if table.is_empty()
            || !table.split('.').all(|p| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '`')
            })
        {
            return Err("invalid window table source");
        }
        table
    } else if table.starts_with('(') && table.ends_with(')') {
        table
    } else {
        return Err("invalid window table source");
    };
    let col = args[1].trim();
    if col.len() < 2
        || !matches!(col.as_bytes()[0], b'\'' | b'"')
        || col.as_bytes()[0] != col.as_bytes()[col.len() - 1]
    {
        return Err("invalid window timestamp column");
    }
    let path = &col[1..col.len() - 1];
    if !path
        .split('.')
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err("invalid window timestamp column");
    }
    let ts = format!(
        "bq_original.{}",
        path.split('.')
            .map(|s| format!("`{s}`"))
            .collect::<Vec<_>>()
            .join(".")
    );
    let width = &args[2];
    let step_config = if hop {
        format!(", {} AS s", args[3])
    } else {
        String::new()
    };
    let step = if hop { "s" } else { "w" };
    let step_output = if hop { "" } else { ", w AS s" };
    let origin = if let Some(arg) = args.get(required) {
        let (key, value) = arg.split_once("=>").ok_or("invalid window origin")?;
        if !key.trim().eq_ignore_ascii_case("origin") {
            return Err("invalid window origin");
        }
        value.trim()
    } else {
        "TIMESTAMP '1970-01-01 00:00:00+00'"
    };
    Ok(format!(
        r#"(WITH bq_window_config AS MATERIALIZED (
        SELECT {width} AS w, {origin} AS o {step_config}
      ), bq_window_validated AS MATERIALIZED (
        SELECT * {step_output}, bq_internal.`tvf_window_count`(w, {step}, o) AS n FROM bq_window_config
      ), bq_window_indices AS MATERIALIZED (
        SELECT *, UNNEST(bq_internal.`tvf_indices`(n)) AS bq_i FROM bq_window_validated
      )
      SELECT bq_filtered.*,
        bq_internal.`tvf_timestamp`(bq_internal.`tvf_window_start`({ts}, s, o, bq_i)) AS WINDOW_START,
        bq_internal.`tvf_timestamp`(bq_internal.`tvf_window_end`({ts}, s, o, bq_i, w)) AS WINDOW_END
      FROM (SELECT bq_input AS bq_original, struct_pack(*COLUMNS(lambda bq_col: bq_internal.`tvf_keep_column`(bq_col))) AS bq_filtered FROM {source} AS bq_input) AS bq_rows CROSS JOIN bq_window_indices
      WHERE n > 0 AND bq_internal.`tvf_require_timestamp`({ts}) AND bq_internal.`tvf_active`({ts}, s, o, bq_i, w))"#
    ))
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut changed = false;
    while i < chars.len() {
        if i % 1024 == 0 {
            crate::cancellation::check()?;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated quote")?;
            out.extend(chars[i..end].iter());
            i = end;
        } else if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
        } else {
            let name = ["TUMBLE", "HOP"].into_iter().find(|name| {
                (i == 0 || !chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_')
                    && chars.get(i..i + name.len()).is_some_and(|v| {
                        v.iter()
                            .zip(name.chars())
                            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
                    })
                    && chars
                        .get(i + name.len())
                        .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
            });
            if let Some(name) = name {
                let mut open = i + name.len();
                while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                    open += 1;
                }
                if chars.get(open) == Some(&'(') {
                    let (args, end) = function_args(&chars, open)?;
                    out.push_str(&render(name, &args)?);
                    i = end;
                    changed = true;
                    continue;
                }
            }
            out.push(chars[i]);
            i += 1;
        }
    }
    if changed {
        Ok(Cow::Owned(out))
    } else {
        Ok(Cow::Borrowed(sql))
    }
}
