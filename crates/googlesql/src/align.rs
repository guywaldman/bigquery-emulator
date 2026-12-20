use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn identifier(value: &str) -> bool {
    let mut chars = value.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn split_alias(value: &str, default: &str) -> Result<(String, String), &'static str> {
    let (expr, alias) = super::clause(value, "AS").unwrap_or((value, default));
    let expr = expr.trim();
    let alias = alias.trim();
    if expr.is_empty() || !identifier(alias) {
        return Err("invalid ALIGN expression or alias");
    }
    Ok((expr.to_string(), alias.to_string()))
}

fn output_range(value: &str) -> Result<(Option<&str>, Option<&str>), &'static str> {
    let value = value.trim();
    if !value
        .get(..5)
        .is_some_and(|v| v.eq_ignore_ascii_case("RANGE"))
        || !value.as_bytes().get(5).is_some_and(u8::is_ascii_whitespace)
    {
        return Err("unsupported ALIGN output bounds");
    }
    let value = value[5..].trim();
    let (from, to) = super::clause(value, "TO").unwrap_or((value, ""));
    let lower = if let Some((before, bound)) = super::clause(from, "FROM") {
        if !before.is_empty() || bound.is_empty() {
            return Err("invalid ALIGN output range");
        }
        if bound.eq_ignore_ascii_case("UNBOUNDED PRECEDING") {
            None
        } else {
            Some(bound)
        }
    } else if from.trim().is_empty() {
        None
    } else {
        return Err("invalid ALIGN output range");
    };
    let upper = if to.trim().is_empty() || to.eq_ignore_ascii_case("UNBOUNDED FOLLOWING") {
        None
    } else {
        Some(to)
    };
    if lower.is_some_and(|v| {
        !v.trim_start()
            .get(..9)
            .is_some_and(|p| p.eq_ignore_ascii_case("TIMESTAMP"))
    }) || upper.is_some_and(|v| {
        !v.trim_start()
            .get(..9)
            .is_some_and(|p| p.eq_ignore_ascii_case("TIMESTAMP"))
    }) {
        return Err("unsupported ALIGN output bound");
    }
    Ok((lower, upper))
}

struct Metric {
    expression: String,
    alias: String,
}
struct Estimator {
    aggregate: String,
    lower: Option<String>,
    upper: Option<String>,
}

fn decimal(number: &str) -> Option<&str> {
    let number = number.trim();
    let number = if matches!(number.as_bytes().first(), Some(b'\'' | b'"')) {
        if number.len() < 2 || number.as_bytes().first() != number.as_bytes().last() {
            return None;
        }
        &number[1..number.len() - 1]
    } else {
        number
    };
    let mut parts = number.split('.');
    let integer = parts.next().unwrap_or("");
    let fractional = parts.next();
    (!integer.is_empty()
        && integer.bytes().all(|c| c.is_ascii_digit())
        && fractional
            .is_none_or(|s| !s.is_empty() && s.len() <= 6 && s.bytes().all(|c| c.is_ascii_digit()))
        && parts.next().is_none()
        && number
            .parse::<f64>()
            .ok()
            .is_some_and(|n| n.is_finite() && n > 0.0))
    .then_some(number)
}

fn relative_bound(value: &str) -> Result<(String, bool), &'static str> {
    let value = value.trim();
    let (magnitude, following) = if let Some((v, tail)) = super::clause(value, "FOLLOWING") {
        if !tail.is_empty() {
            return Err("invalid ALIGN bound");
        }
        (v, true)
    } else if let Some((v, tail)) = super::clause(value, "PRECEDING") {
        if !tail.is_empty() {
            return Err("invalid ALIGN bound");
        }
        (v, false)
    } else {
        (value, false)
    };
    let amount = if let Some((v, tail)) = super::clause(magnitude, "PERIOD") {
        if !tail.is_empty() {
            return Err("invalid ALIGN period multiplier");
        }
        if v.trim().parse::<f64>().ok().is_some_and(|n| n <= 0.0) {
            return Err("ALIGN PERIOD multiplier must be positive");
        }
        let n = decimal(v).ok_or("invalid ALIGN period multiplier")?;
        format!("(__bq_align_step * CAST({n} AS DECIMAL(18,6)))")
    } else {
        let words = magnitude.split_ascii_whitespace().collect::<Vec<_>>();
        if words.len() != 3 || !words[0].eq_ignore_ascii_case("INTERVAL") {
            return Err("unsupported ALIGN relative bound");
        }
        let raw_number = words[1].trim_matches(['\'', '"']);
        if raw_number.parse::<f64>().ok().is_some_and(|n| n <= 0.0) {
            return Err("ALIGN bound interval must be positive");
        }
        let n = decimal(words[1]).ok_or("invalid ALIGN interval bound")?;
        let factor = match words[2].to_ascii_uppercase().as_str() {
            "MICROSECOND" => 1_i64,
            "MILLISECOND" => 1000,
            "SECOND" => 1000000,
            "MINUTE" => 60000000,
            "HOUR" => 3600000000,
            "DAY" => 86400000000,
            _ => return Err("unsupported ALIGN interval bound"),
        };
        if !words[2].eq_ignore_ascii_case("SECOND") && n.contains('.') {
            return Err("invalid ALIGN interval bound");
        }
        format!("(CAST({n} AS DECIMAL(18,6)) * {factor})")
    };
    let magnitude = format!(
        "CASE WHEN {amount} < 1 OR {amount} <> trunc({amount}) THEN error('invalid ALIGN submicrosecond bound') ELSE CAST({amount} AS BIGINT) END"
    );
    Ok((
        if following {
            magnitude
        } else {
            format!("-({magnitude})")
        },
        following,
    ))
}

fn window(spec: &str) -> Result<(Option<String>, Option<String>), &'static str> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok((None, None));
    }
    if spec.eq_ignore_ascii_case("UNBOUNDED PRECEDING") {
        return Ok((None, Some("0".to_string())));
    }
    if spec.eq_ignore_ascii_case("UNBOUNDED FOLLOWING") {
        return Ok((Some("0".to_string()), None));
    }
    if let Some(rest) = spec.get(5..).filter(|_| {
        spec.get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("RANGE"))
            && spec.as_bytes().get(5).is_some_and(u8::is_ascii_whitespace)
    }) {
        let (from, to) = super::clause(rest.trim(), "TO").unwrap_or((rest.trim(), ""));
        let lower = if let Some((before, bound)) = super::clause(from, "FROM") {
            if !before.is_empty() {
                return Err("invalid ALIGN range");
            }
            if bound.eq_ignore_ascii_case("UNBOUNDED PRECEDING") {
                None
            } else {
                Some(relative_bound(bound)?.0)
            }
        } else if from.trim().is_empty() {
            Some("0".to_string())
        } else {
            return Err("invalid ALIGN range");
        };
        let upper = if to.trim().is_empty() {
            Some("0".to_string())
        } else if to.trim().eq_ignore_ascii_case("UNBOUNDED FOLLOWING") {
            None
        } else {
            Some(relative_bound(to)?.0)
        };
        return Ok((lower, upper));
    }
    let (value, following) = relative_bound(spec)?;
    Ok(if following {
        (Some("0".to_string()), Some(value))
    } else {
        (Some(value), Some("0".to_string()))
    })
}

fn metric_expression(
    value: &str,
    estimators: &mut Vec<Estimator>,
    depth: usize,
) -> Result<String, &'static str> {
    if depth > 64 || value.to_ascii_lowercase().contains("__bq_align_") {
        return Err("unsupported ALIGN metric expression");
    }
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = super::skip_comment(&chars, i)? {
            out.extend(&chars[i..end]);
            i = end;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = super::skip_quoted(&chars, i).ok_or("unterminated quote")?;
            out.extend(&chars[i..end]);
            i = end;
            continue;
        }
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            let mut open = i;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if chars.get(open) != Some(&'(') {
                out.extend(&chars[start..i]);
                continue;
            }
            let end = super::lexer::parenthesis_end(&chars, open)?;
            let mut next = end;
            while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                next += 1;
            }
            let within_end = next + 6;
            let has_within = chars.get(next..within_end).is_some_and(|s| {
                s.iter()
                    .copied()
                    .map(|c| c.to_ascii_uppercase())
                    .eq("WITHIN".chars())
            }) && chars
                .get(within_end)
                .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_');
            if has_within {
                if ![
                    "SUM",
                    "AVG",
                    "MIN",
                    "MAX",
                    "COUNT",
                    "FIRST_VALUE",
                    "LAST_VALUE",
                ]
                .iter()
                .any(|f| name.eq_ignore_ascii_case(f))
                {
                    return Err("unsupported ALIGN estimator");
                }
                let (args, _) = super::function_args(&chars, open)?;
                if args.len() != 1
                    || args[0].trim().is_empty()
                    || args[0].trim() == "*" && !name.eq_ignore_ascii_case("COUNT")
                    || [
                        "SELECT",
                        "WITHIN",
                        "OVER",
                        "COLLATE",
                        "ALIGNED_TIMESTAMP",
                        "__BQ_ALIGN_",
                        "SUM(",
                        "AVG(",
                        "MIN(",
                        "MAX(",
                        "COUNT(",
                    ]
                    .iter()
                    .any(|word| args[0].to_ascii_uppercase().contains(word))
                {
                    return Err("unsupported ALIGN estimator argument");
                }
                let mut within = within_end;
                while chars.get(within).is_some_and(|c| c.is_whitespace()) {
                    within += 1;
                }
                if chars.get(within) != Some(&'(') {
                    return Err("invalid ALIGN WITHIN");
                }
                let stop = super::lexer::parenthesis_end(&chars, within)?;
                let spec: String = chars[within + 1..stop - 1].iter().collect();
                let (lower, upper) = window(&spec)?;
                let aggregate: String = if name.eq_ignore_ascii_case("FIRST_VALUE") {
                    format!("first({} ORDER BY __bq_align_source_ts)", args[0])
                } else if name.eq_ignore_ascii_case("LAST_VALUE") {
                    format!("last({} ORDER BY __bq_align_source_ts)", args[0])
                } else {
                    chars[start..end].iter().collect()
                };
                out.push_str(&format!("__bq_align_estimator_{}", estimators.len()));
                estimators.push(Estimator {
                    aggregate,
                    lower,
                    upper,
                });
                i = stop;
            } else {
                out.extend(&chars[start..=open]);
                let inside: String = chars[open + 1..end - 1].iter().collect();
                out.push_str(&metric_expression(&inside, estimators, depth + 1)?);
                out.push(')');
                i = end;
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(out)
}

fn metrics(value: &str) -> Result<(Vec<Metric>, Vec<Estimator>), &'static str> {
    let wrapped: Vec<char> = format!("({value})").chars().collect();
    let (items, _) = super::function_args(&wrapped, 0)?;
    if items.is_empty() {
        return Err("empty ALIGN metrics");
    }
    let mut metrics = Vec::new();
    let mut estimators = Vec::new();
    for item in items {
        let (expr, alias) = super::clause(&item, "AS").ok_or("ALIGN metric requires alias")?;
        let alias = alias.trim();
        if !identifier(alias)
            || alias.to_ascii_lowercase().starts_with("__bq_align_")
            || metrics
                .iter()
                .any(|m: &Metric| m.alias.eq_ignore_ascii_case(alias))
        {
            return Err("invalid ALIGN metric alias");
        }
        let expression = metric_expression(expr, &mut estimators, 0)?;
        metrics.push(Metric {
            expression,
            alias: alias.to_string(),
        });
    }
    if estimators.is_empty() {
        return Err("ALIGN requires an estimator");
    }
    Ok((metrics, estimators))
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(5)
        .any(|w| w.eq_ignore_ascii_case(b"ALIGN"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let Some((prefix, from)) = super::clause(sql, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((source, align)) = super::clause(from, "ALIGN") else {
        return Ok(Cow::Borrowed(sql));
    };
    let source = source.trim();
    let valid_source = source.starts_with('(') && source.ends_with(')')
        || source.starts_with('`')
            && source.ends_with('`')
            && source.len() > 2
            && !source[1..source.len() - 1].contains('`')
        || source.split('.').all(identifier);
    if !valid_source || source.to_ascii_lowercase().contains("__bq_align_") {
        return Err("unsupported ALIGN input");
    }
    let chars: Vec<char> = align.chars().collect();
    if chars.first() != Some(&'(') {
        return Err("invalid ALIGN clause");
    }
    let end = super::lexer::parenthesis_end(&chars, 0)?;
    let body: String = chars[1..end - 1].iter().collect();
    let body = body.trim();
    let (body, metric_clause) =
        super::clause(body, "METRICS").map_or((body, None), |(a, b)| (a, Some(b)));
    let (metric_list, estimators) = metric_clause.map(metrics).transpose()?.unwrap_or_default();
    let (head, partition) = super::clause(body, "PARTITION BY").unwrap_or((body, ""));
    let (head, output_clause) =
        super::clause(head, "OUTPUT WITHIN").map_or((head, None), |(a, b)| (a, Some(b)));
    let (output_lower, output_upper) = output_clause
        .map(output_range)
        .transpose()?
        .unwrap_or((None, None));
    let (head, origin) = super::clause(head, "ORIGIN").map_or((head, None), |(a, b)| (a, Some(b)));
    let (timestamp, period) = super::clause(head, "PERIOD").ok_or("ALIGN requires PERIOD")?;
    let timestamp = timestamp.trim();
    let timestamp = if timestamp.is_empty() {
        "timestamp"
    } else {
        let Some(rest) = timestamp.get(9..) else {
            return Err("invalid ALIGN TIMESTAMP");
        };
        if !timestamp[..9].eq_ignore_ascii_case("TIMESTAMP")
            || !rest.starts_with(char::is_whitespace)
        {
            return Err("invalid ALIGN TIMESTAMP");
        }
        rest.trim()
    };
    let default_name = if identifier(timestamp) {
        timestamp
    } else {
        "timestamp"
    };
    let (timestamp, ts_alias) = split_alias(timestamp, default_name)?;
    if timestamp.to_ascii_lowercase().contains("__bq_align_")
        || ts_alias.to_ascii_lowercase().starts_with("__bq_align_")
    {
        return Err("unsupported ALIGN timestamp expression");
    }
    if period.trim().is_empty() || origin.is_some_and(|v| v.trim().is_empty()) {
        return Err("invalid ALIGN period or origin");
    }
    let origin = origin.map(|v| {
        if v.trim().eq_ignore_ascii_case("EPOCH") {
            "TIMESTAMP '1970-01-01 00:00:00+00'"
        } else {
            v.trim()
        }
    });
    let lower_sql = output_lower.map_or("CAST(NULL AS BIGINT)".to_string(), |v| {
        format!("epoch_us({v})")
    });
    let upper_sql = output_upper.map_or("CAST(NULL AS BIGINT)".to_string(), |v| {
        format!("epoch_us({v})")
    });
    let origin_sql = origin.map_or(
        "coalesce(__bq_align_output_hi, __bq_align_output_lo, 0)".to_string(),
        |v| format!("epoch_us({v})"),
    );
    let lower_check = if output_lower.is_some() {
        "WHEN __bq_align_output_lo IS NULL THEN error('invalid ALIGN lower bound')"
    } else {
        ""
    };
    let upper_check = if output_upper.is_some() {
        "WHEN __bq_align_output_hi IS NULL THEN error('invalid ALIGN upper bound')"
    } else {
        ""
    };
    let mut parts = Vec::new();
    if !partition.trim().is_empty() {
        let wrapped: Vec<char> = format!("({partition})").chars().collect();
        let (values, _) = super::function_args(&wrapped, 0)?;
        for value in values {
            let default = value.trim();
            let (expr, alias) = split_alias(&value, default)?;
            if expr.to_ascii_uppercase().contains("COLLATE")
                || expr.to_ascii_lowercase().contains("__bq_align_")
            {
                return Err("unsupported ALIGN partition expression");
            }
            if alias.eq_ignore_ascii_case(&ts_alias)
                || alias.eq_ignore_ascii_case("aligned_timestamp")
                || alias.to_ascii_lowercase().starts_with("__bq_align_")
                || parts
                    .iter()
                    .any(|(_, old): &(String, String)| alias.eq_ignore_ascii_case(old))
            {
                return Err("duplicate ALIGN column");
            }
            parts.push((expr, alias));
        }
    }
    if metric_list.iter().any(|m| {
        m.alias.eq_ignore_ascii_case(&ts_alias)
            || parts
                .iter()
                .any(|(_, name)| name.eq_ignore_ascii_case(&m.alias))
    }) {
        return Err("duplicate ALIGN column");
    }
    let references = |sql: &str, name: &str| {
        sql.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| word.eq_ignore_ascii_case(name))
    };
    if estimators.iter().any(|m| {
        !timestamp.eq_ignore_ascii_case(&ts_alias) && references(&m.aggregate, &ts_alias)
            || parts.iter().any(|(expr, alias)| {
                !expr.eq_ignore_ascii_case(alias) && references(&m.aggregate, alias)
            })
    }) {
        return Err("unsupported ALIGN estimator alias reference");
    }
    let fields = parts
        .iter()
        .map(|(p, a)| format!(", {p} AS {a}"))
        .collect::<String>();
    let names = parts.iter().map(|(_, a)| a.as_str()).collect::<Vec<_>>();
    let group = if names.is_empty() {
        String::new()
    } else {
        format!(" GROUP BY {}", names.join(", "))
    };
    let output = names
        .iter()
        .map(|name| format!("{name}, "))
        .collect::<String>();
    let ts_result = super::timestamp_from_micros(
        "CAST(__bq_align_origin + __bq_align_n * __bq_align_step AS BIGINT)",
    );
    let row = if metric_list.is_empty() {
        ""
    } else {
        ", __bq_align_source AS __bq_align_row"
    };
    let source_alias = if metric_list.is_empty() {
        ""
    } else {
        " AS __bq_align_source"
    };
    let mut lower_offsets = Vec::new();
    let mut upper_offsets = Vec::new();
    for estimator in &estimators {
        match (&estimator.lower, &estimator.upper) {
            (Some(lo), Some(hi)) => {
                lower_offsets.push(format!("-({hi})"));
                upper_offsets.push(format!("-({lo})"));
            }
            (None, Some(hi)) => {
                lower_offsets.push(format!("-({hi})"));
                upper_offsets.push(format!("-({hi}) + __bq_align_step"));
            }
            (Some(lo), None) => {
                lower_offsets.push(format!("-({lo}) - __bq_align_step"));
                upper_offsets.push(format!("-({lo})"));
            }
            (None, None) => {}
        }
    }
    let extreme = |values: &[String], function: &str| match values.len() {
        0 => "0".to_string(),
        1 => values[0].clone(),
        _ => format!("{function}({})", values.join(", ")),
    };
    let lower = extreme(&lower_offsets, "least");
    let upper = extreme(&upper_offsets, "greatest");
    let window_checks = estimators
        .iter()
        .filter_map(|m| m.lower.as_ref().zip(m.upper.as_ref()))
        .map(|(lo, hi)| format!(" WHEN ({lo}) >= ({hi}) THEN error('empty ALIGN metric range')"))
        .collect::<String>();
    let mut range_lo = "__bq_align_lo + __bq_align_lower".to_string();
    let mut range_hi = "__bq_align_hi + __bq_align_upper".to_string();
    if output_lower.is_some() {
        range_lo = format!("greatest({range_lo}, __bq_align_output_lo)");
    }
    if output_upper.is_some() {
        range_hi = format!("least({range_hi}, __bq_align_output_hi)");
    }
    let lo = "CAST(__bq_align_range_lo - __bq_align_origin AS BIGINT)";
    let hi = "CAST(__bq_align_range_hi - __bq_align_origin - 1 AS BIGINT)";
    let first = format!(
        "-divide(-({lo}), __bq_align_step) + CASE WHEN -({lo}) % __bq_align_step < 0 THEN 1 ELSE 0 END"
    );
    let last = format!(
        "divide({hi}, __bq_align_step) - CASE WHEN {hi} % __bq_align_step < 0 THEN 1 ELSE 0 END"
    );
    let aligned = "CAST(__bq_align_origin + __bq_align_n * __bq_align_step AS BIGINT)";
    let metric_exprs = estimators.iter().enumerate().map(|(i, m)| {
        let partitions = names.iter().map(|name| format!(" AND __bq_align_source_rows.{name} IS NOT DISTINCT FROM __bq_align_points.{name}")).collect::<String>();
        let lower = m.lower.as_ref().map_or(String::new(), |v| format!(" AND epoch_us(__bq_align_ts) > {aligned} + ({v})"));
        let upper = m.upper.as_ref().map_or(String::new(), |v| format!(" AND epoch_us(__bq_align_ts) <= {aligned} + ({v})"));
        format!(", (SELECT {} FROM (SELECT __bq_align_ts AS __bq_align_source_ts, __bq_align_row.* FROM __bq_align_input AS __bq_align_source_rows WHERE TRUE{partitions}{lower}{upper})) AS __bq_align_estimator_{i}", m.aggregate)
    }).collect::<String>();
    let metric_values = metric_list
        .iter()
        .map(|m| format!(", {} AS {}", m.expression, m.alias))
        .collect::<String>();
    let metric_names = metric_list
        .iter()
        .map(|m| format!("{}, ", m.alias))
        .collect::<String>();
    let keep = if metric_list.is_empty() {
        String::new()
    } else {
        format!(
            " WHERE {}",
            metric_list
                .iter()
                .map(|m| format!("{} IS NOT NULL", m.alias))
                .collect::<Vec<_>>()
                .join(" OR ")
        )
    };
    let work_check = if metric_list.is_empty() {
        String::new()
    } else {
        format!(" OR __bq_align_work * {} > 2000000", estimators.len())
    };
    let guard_columns = alloc::vec!["NULL"; names.len() + metric_list.len() + 1].join(", ");
    let suffix: String = chars[end..].iter().collect();
    Ok(Cow::Owned(format!(
        r#"{prefix} FROM (
      WITH __bq_align_input AS MATERIALIZED (SELECT {timestamp} AS __bq_align_ts{fields}{row} FROM (SELECT * FROM {source} LIMIT 100001){source_alias}),
      __bq_align_group AS (SELECT min(CASE WHEN typeof(__bq_align_ts) <> 'TIMESTAMP' THEN error('ALIGN requires TIMESTAMP') ELSE epoch_us(__bq_align_ts) END) AS __bq_align_lo, max(epoch_us(__bq_align_ts)) AS __bq_align_hi,
        count(*) AS __bq_align_count, count(__bq_align_ts) AS __bq_align_nonnull,
        count(DISTINCT __bq_align_ts) AS __bq_align_unique{group_fields} FROM __bq_align_input{group}),
      __bq_align_options AS (SELECT {period} AS __bq_align_interval, {lower_sql} AS __bq_align_output_lo, {upper_sql} AS __bq_align_output_hi),
      __bq_align_width AS MATERIALIZED (SELECT *, {origin_sql} AS __bq_align_origin FROM __bq_align_options),
      __bq_align_raw_width AS (SELECT *, CASE
        WHEN __bq_align_interval IS NULL THEN error('ALIGN PERIOD evaluated to NULL')
        WHEN __bq_align_origin IS NULL THEN error('ALIGN ORIGIN evaluated to NULL')
        {lower_check} {upper_check}
        WHEN __bq_align_output_lo >= __bq_align_output_hi THEN error('empty ALIGN output range')
        WHEN date_part('year', __bq_align_interval) <> 0 OR date_part('month', __bq_align_interval) <> 0 THEN error('ALIGN period requires a fixed duration')
        ELSE CAST(CAST(date_part('day', __bq_align_interval) AS HUGEINT) * 86400000000 + CAST(date_part('hour', __bq_align_interval) AS HUGEINT) * 3600000000 + CAST(date_part('minute', __bq_align_interval) AS HUGEINT) * 60000000 + CAST(date_part('microsecond', __bq_align_interval) AS HUGEINT) AS BIGINT) END AS __bq_align_raw_step FROM __bq_align_width),
      __bq_align_validated_width AS MATERIALIZED (SELECT *, CASE WHEN __bq_align_raw_step <= 0 THEN error('ALIGN PERIOD must be positive') ELSE __bq_align_raw_step END AS __bq_align_step FROM __bq_align_raw_width),
      __bq_align_extended AS (SELECT *, {lower} AS __bq_align_lower, {upper} AS __bq_align_upper FROM __bq_align_group CROSS JOIN __bq_align_validated_width),
      __bq_align_ranges AS (SELECT *, {range_lo} AS __bq_align_range_lo, {range_hi} AS __bq_align_range_hi FROM __bq_align_extended),
      __bq_align_indices AS (SELECT *, CASE WHEN __bq_align_count <> __bq_align_nonnull THEN error('Timestamp value in a time-series cannot be NULL') WHEN __bq_align_count <> __bq_align_unique THEN error('Timestamp values must be unique within a partition') WHEN __bq_align_step <= 0 THEN error('ALIGN PERIOD must be positive'){window_checks} ELSE {first} END AS __bq_align_first,
        ({last}) AS __bq_align_last FROM __bq_align_ranges WHERE __bq_align_count > 0),
      __bq_align_checked AS (SELECT *, sum(__bq_align_count) OVER () AS __bq_align_input_count, sum(greatest(CAST(0 AS HUGEINT), __bq_align_last - __bq_align_first + 1)) OVER () AS __bq_align_total,
        sum(CAST(__bq_align_count AS HUGEINT) * greatest(CAST(0 AS HUGEINT), __bq_align_last - __bq_align_first + 1)) OVER () AS __bq_align_work FROM __bq_align_indices),
      __bq_align_points AS (SELECT *, {ts_result} AS aligned_timestamp FROM __bq_align_checked,
      UNNEST(generate_series(CAST(__bq_align_first AS BIGINT), CAST(CASE WHEN __bq_align_input_count > 100000 OR __bq_align_total > 1048576{work_check} THEN error('ALIGN output exceeds limit') ELSE __bq_align_last END AS BIGINT))) AS __bq_align_generated(__bq_align_n)),
      __bq_align_estimators AS (SELECT *{metric_exprs} FROM __bq_align_points),
      __bq_align_values AS (SELECT {output}aligned_timestamp AS {ts_alias}{metric_values} FROM __bq_align_estimators)
      SELECT {output}{metric_names}{ts_alias} FROM __bq_align_values{keep}
      UNION ALL SELECT {guard_columns} FROM __bq_align_validated_width WHERE __bq_align_step IS NULL
    ) {suffix}"#,
        group_fields = if names.is_empty() {
            String::new()
        } else {
            format!(", {}", names.join(", "))
        }
    )))
}
