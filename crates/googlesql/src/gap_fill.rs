use crate::lexer::{function_args, skip_comment, skip_quoted};
use alloc::{
    borrow::Cow,
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

fn name(s: &str) -> Result<String, &'static str> {
    let s = s.trim();
    if s.len() < 2
        || !matches!(s.as_bytes()[0], b'\'' | b'"')
        || s.as_bytes()[0] != s.as_bytes()[s.len() - 1]
    {
        return Err("expected column name");
    }
    let n = &s[1..s.len() - 1];
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("invalid column name");
    }
    Ok(format!("`{n}`"))
}
fn list(s: &str) -> Result<Vec<String>, &'static str> {
    let s = s.trim();
    if !s.starts_with('[') || !s.ends_with(']') {
        return Err("expected array");
    }
    let chars: Vec<char> = s.chars().collect();
    let (args, end) = function_args(&chars, 0)?;
    if end != chars.len() {
        return Err("invalid array");
    }
    Ok(args)
}
fn render(args: &[String]) -> Result<String, &'static str> {
    if args.len() < 3 {
        return Err("invalid GAP_FILL arguments");
    }
    let source = args[0].trim();
    let source = if source
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("TABLE"))
        && source
            .as_bytes()
            .get(5)
            .is_some_and(u8::is_ascii_whitespace)
    {
        let n = source[5..].trim();
        if n.is_empty()
            || !(n.starts_with('`')
                && n.ends_with('`')
                && n.len() > 2
                && !n[1..n.len() - 1].contains('`')
                || n.split('.').all(|p| {
                    !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                }))
        {
            return Err("invalid GAP_FILL table");
        }
        n.to_string()
    } else if source.starts_with('(') && source.ends_with(')') {
        source.to_string()
    } else {
        return Err("invalid GAP_FILL table");
    };
    if source.to_ascii_lowercase().contains("bq_gap_") {
        return Err("unsupported GAP_FILL source name");
    }
    let mut ts = None;
    let mut width = None;
    let mut parts = Vec::new();
    let mut values = Vec::new();
    let mut origin = None;
    let mut ignore = true;
    let mut seen = BTreeSet::new();
    for (i, arg) in args[1..].iter().enumerate() {
        let (key, value) = if let Some((k, v)) = arg.split_once("=>") {
            (k.trim().to_ascii_lowercase(), v.trim())
        } else if i == 0 {
            ("ts_column".to_string(), arg.trim())
        } else if i == 1 {
            ("bucket_width".to_string(), arg.trim())
        } else {
            return Err("invalid GAP_FILL argument");
        };
        if !seen.insert(key.clone()) {
            return Err("duplicate GAP_FILL argument");
        }
        match key.as_str() {
            "ts_column" if ts.is_none() => ts = Some(name(value)?),
            "bucket_width" if width.is_none() => width = Some(value.to_string()),
            "partitioning_columns" => {
                parts = list(value)?
                    .iter()
                    .map(|v| name(v))
                    .collect::<Result<_, _>>()?
            }
            "value_columns" => {
                for item in list(value)? {
                    let chars: Vec<char> = item.trim().chars().collect();
                    if chars.first() != Some(&'(') {
                        return Err("invalid GAP_FILL value column");
                    }
                    let (pair, end) = function_args(&chars, 0)?;
                    if end != chars.len() || pair.len() != 2 {
                        return Err("invalid GAP_FILL value column");
                    }
                    let col = name(&pair[0])?;
                    let method = name(&pair[1])?.to_ascii_lowercase();
                    if !matches!(method.as_str(), "`null`" | "`locf`" | "`linear`") {
                        return Err("invalid GAP_FILL method");
                    }
                    values.push((col, method));
                }
            }
            "origin" if origin.is_none() => origin = Some(value.to_string()),
            "ignore_null_values" if value.eq_ignore_ascii_case("true") => ignore = true,
            "ignore_null_values" if value.eq_ignore_ascii_case("false") => ignore = false,
            _ => return Err("invalid GAP_FILL argument"),
        }
    }
    let ts = ts.ok_or("missing timestamp column")?;
    let width = width.ok_or("missing bucket width")?;
    let default_columns = !seen.contains("value_columns");
    if !default_columns && values.is_empty() {
        return Err("empty GAP_FILL value columns unsupported");
    }
    let all = parts
        .iter()
        .chain(values.iter().map(|v| &v.0))
        .chain(core::iter::once(&ts))
        .collect::<Vec<_>>();
    for (i, x) in all.iter().enumerate() {
        if all[..i].iter().any(|y| x.eq_ignore_ascii_case(y)) {
            return Err("duplicate GAP_FILL column");
        }
    }
    let origin_check = origin
        .as_ref()
        .map(|value| {
            format!(
                "WHEN typeof(bq_lo) <> typeof({value}) THEN error('GAP_FILL origin type mismatch')"
            )
        })
        .unwrap_or_default();
    let origin = origin.unwrap_or("DATETIME '1950-01-01 00:00:00'".to_string());
    let p_alias = (0..parts.len())
        .map(|i| format!("bq_p{i}"))
        .collect::<Vec<_>>();
    let v_alias = (0..values.len())
        .map(|i| format!("bq_v{i}"))
        .collect::<Vec<_>>();
    let mut source_cols = vec![format!("{ts} AS bq_ts")];
    source_cols.extend(
        parts
            .iter()
            .zip(&p_alias)
            .map(|(c, a)| format!("{c} AS {a}")),
    );
    source_cols.extend(
        values
            .iter()
            .zip(&v_alias)
            .map(|((c, _), a)| format!("{c} AS {a}")),
    );
    let projection = |x: &[String]| {
        if x.is_empty() {
            String::new()
        } else {
            format!(", {}", x.join(", "))
        }
    };
    let p = projection(&p_alias);
    let v = projection(&v_alias);
    let grouping = if p_alias.is_empty() {
        String::new()
    } else {
        format!("GROUP BY {}", p_alias.join(", "))
    };
    let partition = if p_alias.is_empty() {
        String::new()
    } else {
        format!("PARTITION BY {}", p_alias.join(", "))
    };
    let null_values = projection(
        &v_alias
            .iter()
            .map(|_| "NULL".to_string())
            .collect::<Vec<_>>(),
    );
    let mut windows = Vec::new();
    let mut result = vec![format!("bq_ts AS {ts}")];
    result.extend(
        parts
            .iter()
            .zip(&p_alias)
            .map(|(col, a)| format!("{a} AS {col}")),
    );
    for (i, ((col, method), a)) in values.iter().zip(&v_alias).enumerate() {
        let pred = if ignore {
            format!("NOT bq_generated AND {a} IS NOT NULL")
        } else {
            "NOT bq_generated".to_string()
        };
        windows.push(format!("last_value(CASE WHEN {pred} THEN struct_pack(t := bq_ts, v := {a}) END IGNORE NULLS) OVER ({partition} ORDER BY bq_ts, bq_generated ROWS UNBOUNDED PRECEDING) AS bq_prev{i}"));
        if method == "`linear`" {
            windows.push(format!("first_value(CASE WHEN {pred} THEN struct_pack(t := bq_ts, v := {a}) END IGNORE NULLS) OVER ({partition} ORDER BY bq_ts, bq_generated ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING) AS bq_next{i}"));
        }
        let expression = match method.as_str() {
            "`null`" => format!("CASE WHEN bq_prev{i}.t = bq_ts THEN bq_prev{i}.v ELSE NULL END"),
            "`locf`" => format!("bq_prev{i}.v"),
            _ => format!(
                "CASE WHEN typeof({a}) NOT IN ('INT64', 'FLOAT64') THEN error('unsupported GAP_FILL linear type') WHEN typeof({a}) = 'INT64' AND (abs(CAST(bq_prev{i}.v AS DOUBLE)) >= 9007199254740992 OR abs(CAST(bq_next{i}.v AS DOUBLE)) >= 9007199254740992) THEN error('GAP_FILL integer precision unsupported') WHEN bq_prev{i}.t = bq_ts THEN bq_prev{i}.v ELSE cast_to_type(bq_prev{i}.v + (bq_next{i}.v-bq_prev{i}.v) * (epoch_us(CAST(bq_ts AS DATETIME))-epoch_us(CAST(bq_prev{i}.t AS DATETIME))) / (epoch_us(CAST(bq_next{i}.t AS DATETIME))-epoch_us(CAST(bq_prev{i}.t AS DATETIME))), {a}) END"
            ),
        };
        result.push(format!("{expression} AS {col}"));
    }
    let bucket =
        format!("time_bucket({width}, CAST(bq_lo AS DATETIME), CAST({origin} AS DATETIME))");
    let months = format!("(date_part('year', {width}) * 12 + date_part('month', {width}))");
    let days = format!("date_part('day', {width})");
    let micros = format!(
        "(date_part('hour', {width}) * 3600000000 + date_part('minute', {width}) * 60000000 + date_part('microsecond', {width}))"
    );
    let min_step = format!("({months} * 2419200000000 + {days} * 86400000000 + {micros})");
    let source_partition = if p_alias.is_empty() {
        String::new()
    } else {
        format!("{}, ", p_alias.join(", "))
    };
    let guarded_width = format!(
        "CASE {origin_check} WHEN typeof(bq_lo) NOT IN ('DATE', 'DATETIME', 'TIMESTAMP') THEN error('GAP_FILL timestamp type unsupported') WHEN {months} <> 0 THEN error('GAP_FILL month widths unsupported') WHEN bq_duplicates > 1 THEN error('multiple events in GAP_FILL bucket are unsupported') WHEN {months} < 0 OR {days} < 0 OR {micros} < 0 OR {min_step} <= 0 OR ({months} > 0 AND ({days} > 0 OR {micros} > 0)) THEN error('invalid GAP_FILL width') WHEN typeof(bq_lo) = 'DATE' AND {micros} > 0 THEN error('invalid DATE GAP_FILL width') WHEN typeof(bq_lo) = 'TIMESTAMP' AND {months} > 0 THEN error('invalid TIMESTAMP GAP_FILL width') WHEN (epoch_us(CAST(bq_hi AS DATETIME)) - epoch_us(CAST(bq_lo AS DATETIME))) / {min_step} > 1000000 THEN error('GAP_FILL exceeds limit') ELSE {width} END"
    );
    let source_prefix = if default_columns {
        "bq_input AS bq_original, "
    } else {
        ""
    };
    let source_alias = if default_columns { " AS bq_input" } else { "" };
    let setup = format!(
        r#"
        bq_gap_raw AS (SELECT {source_prefix}{} FROM {source}{source_alias}),
        bq_gap_source AS (
            SELECT *, count(*) OVER (PARTITION BY {source_partition}
                time_bucket({width}, CAST(bq_ts AS DATETIME), CAST({origin} AS DATETIME))) AS bq_duplicates
            FROM bq_gap_raw
        ),
        bq_gap_bounds AS (
            SELECT min(bq_ts) bq_lo, max(bq_ts) bq_hi, max(bq_duplicates) bq_duplicates {p}
            FROM bq_gap_source WHERE bq_ts IS NOT NULL {grouping}
        ),
        bq_gap_grid AS (
            SELECT cast_to_type(bq_grid_time, bq_lo) AS bq_ts {p}
            FROM bq_gap_bounds, LATERAL generate_series(
                CASE WHEN {bucket} < CAST(bq_lo AS DATETIME) THEN {bucket} + {width} ELSE {bucket} END,
                CAST(bq_hi AS DATETIME), {guarded_width}) AS bq_series(bq_grid_time)
        )"#,
        source_cols.join(", ")
    );
    if default_columns {
        let replacements = parts
            .iter()
            .zip(&p_alias)
            .map(|(col, alias)| format!("bq_gap_grid.{alias} AS {col}"))
            .collect::<Vec<_>>();
        let replace = if replacements.is_empty() {
            String::new()
        } else {
            format!(" REPLACE ({})", replacements.join(", "))
        };
        let mut predicates = vec!["bq_gap_grid.bq_ts = bq_gap_source.bq_ts".to_string()];
        predicates.extend(p_alias.iter().map(|alias| {
            format!("bq_gap_grid.{alias} IS NOT DISTINCT FROM bq_gap_source.{alias}")
        }));
        return Ok(format!(
            "(WITH {setup} SELECT bq_gap_grid.bq_ts AS {ts}, bq_original.* EXCEPT ({ts}){replace} FROM bq_gap_grid LEFT JOIN bq_gap_source ON {})",
            predicates.join(" AND ")
        ));
    }
    Ok(format!(
        r#"(
        WITH {setup},
        bq_gap_timeline AS (
            SELECT bq_ts {p} {v}, FALSE AS bq_generated FROM bq_gap_source WHERE bq_ts IS NOT NULL
            UNION ALL SELECT bq_ts {p} {null_values}, TRUE AS bq_generated FROM bq_gap_grid
        ),
        bq_gap_filled AS (SELECT *, {} FROM bq_gap_timeline)
        SELECT {} FROM bq_gap_filled WHERE bq_generated
    )"#,
        windows.join(", "),
        result.join(", ")
    ))
}
pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(8)
        .any(|w| w.eq_ignore_ascii_case(b"GAP_FILL"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut next = 0;
    while i < chars.len() {
        if i >= next {
            crate::cancellation::check()?;
            next = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated quote")?;
            out.extend(chars[i..end].iter());
            i = end;
        } else if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
        } else if (i == 0 || !chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_')
            && chars.get(i..i + 8).is_some_and(|w| {
                w.iter()
                    .zip("GAP_FILL".chars())
                    .all(|(a, b)| a.eq_ignore_ascii_case(&b))
            })
        {
            let mut open = i + 8;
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
