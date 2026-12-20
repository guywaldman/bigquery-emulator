use super::{args, parenthesis_end, skip_comment, skip_quoted};
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

fn replace_symbol_fields(
    value: &str,
    symbols: &[&str],
) -> Result<(String, Option<usize>), &'static str> {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::new();
    let mut found = None;
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(&chars[i..end]);
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated MATCH_RECOGNIZE measure")?;
            out.extend(&chars[i..end]);
            i = end;
        } else if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if chars.get(i) == Some(&'.')
                && let Some(index) = symbols.iter().position(|s| s.eq_ignore_ascii_case(&word))
            {
                if found.is_some_and(|previous| previous != index) {
                    return Err("multiple MATCH_RECOGNIZE symbols in aggregate");
                }
                found = Some(index);
                out.push_str("r.");
                i += 1;
                continue;
            }
            out.push_str(&word);
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok((out, found))
}

fn replace_match_functions(value: &str, symbols: &[&str]) -> Result<String, &'static str> {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(&chars[i..end]);
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated MATCH_RECOGNIZE measure")?;
            out.extend(&chars[i..end]);
            i = end;
        } else if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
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
            if chars.get(open) == Some(&'(') {
                let end = parenthesis_end(&chars, open)?;
                if chars[open + 1..end - 1].iter().all(|c| c.is_whitespace()) {
                    if name.eq_ignore_ascii_case("MATCH_ROW_NUMBER") {
                        out.push_str("add(subtract(r.__bq_mr_i, c.__bq_mr_i), 1)");
                        i = end;
                        continue;
                    }
                    if name.eq_ignore_ascii_case("MATCH_NUMBER") {
                        out.push_str("c.__bq_mr_match");
                        i = end;
                        continue;
                    }
                    if name.eq_ignore_ascii_case("CLASSIFIER") {
                        out.push_str("CASE");
                        for (j, sym) in symbols.iter().enumerate() {
                            out.push_str(&format!(
                                " WHEN r.__bq_mr_i < c.__bq_mr_e{j} THEN '{sym}'"
                            ));
                        }
                        out.push_str(" END");
                        i = end;
                        continue;
                    }
                }
            }
            out.push_str(&name);
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(out)
}

fn measure(expression: &str, symbols: &[&str]) -> Result<String, &'static str> {
    let chars: Vec<char> = expression.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut aggregates = Vec::new();
    while i < chars.len() {
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(&chars[i..end]);
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated MATCH_RECOGNIZE measure")?;
            out.extend(&chars[i..end]);
            i = end;
        } else if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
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
                out.push_str(&name);
                continue;
            }
            let end = parenthesis_end(&chars, open)?;
            let raw: String = chars[open + 1..end - 1].iter().collect();
            if name.eq_ignore_ascii_case("MATCH_NUMBER") && raw.trim().is_empty() {
                out.push_str("c.__bq_mr_match");
                i = end;
                continue;
            }
            if ![
                "MIN",
                "MAX",
                "SUM",
                "AVG",
                "COUNT",
                "ARRAY_AGG",
                "STRING_AGG",
                "FIRST",
                "LAST",
            ]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
            {
                return Err("unsupported MATCH_RECOGNIZE measure");
            }
            let (mut body, symbol) = replace_symbol_fields(&raw, symbols)?;
            body = replace_match_functions(&body, symbols)?;
            let upper_body = body.to_ascii_uppercase();
            let distinct = upper_body.trim_start().starts_with("DISTINCT ");
            if distinct
                && !name.eq_ignore_ascii_case("ARRAY_AGG")
                && !name.eq_ignore_ascii_case("COUNT")
            {
                return Err("unsupported DISTINCT MATCH_RECOGNIZE measure");
            }
            if ["FIRST", "LAST", "ARRAY_AGG", "STRING_AGG"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n))
                && !upper_body.contains("ORDER BY")
            {
                let raw_compact = raw
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
                    .to_ascii_uppercase();
                let ordering = if distinct && raw_compact == "DISTINCTMATCH_ROW_NUMBER()" {
                    Some("add(subtract(r.__bq_mr_i, c.__bq_mr_i), 1)")
                } else if distinct {
                    None
                } else {
                    Some("r.__bq_mr_i")
                };
                if let Some(ordering) = ordering {
                    if let Some((before, limit)) = crate::clause(&body, "LIMIT") {
                        body = format!("{before} ORDER BY {ordering} LIMIT {limit}");
                    } else {
                        body.push_str(&format!(" ORDER BY {ordering}"));
                    }
                }
            }
            let condition = symbol.map_or_else(
                || "r.__bq_mr_i IS NOT NULL".to_string(),
                |index| {
                    let start = if index == 0 {
                        "c.__bq_mr_i".to_string()
                    } else {
                        format!("c.__bq_mr_e{}", index - 1)
                    };
                    format!("r.__bq_mr_i >= {start} AND r.__bq_mr_i < c.__bq_mr_e{index}")
                },
            );
            let aggregate = if name.eq_ignore_ascii_case("ARRAY_AGG")
                && crate::clause(&body, "LIMIT").is_some()
            {
                let (input, limit) = crate::clause(&body, "LIMIT").unwrap();
                let limit = limit
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "unsupported MATCH_RECOGNIZE array limit")?;
                format!(
                    "CASE WHEN {limit} = 0 THEN NULL ELSE list_slice(list({input}) FILTER (WHERE {condition}), 1, {limit}) END"
                )
            } else if name.eq_ignore_ascii_case("STRING_AGG") {
                let (arguments, ordering) = crate::clause(&body, "ORDER BY")
                    .map_or((body.as_str(), String::new()), |(a, b)| {
                        (a, format!(" ORDER BY {b}"))
                    });
                let mut values = args(arguments)?;
                if values.is_empty() || values.len() > 2 {
                    return Err("invalid STRING_AGG measure");
                }
                values[0] = format!("CASE WHEN {condition} THEN {} END", values[0]);
                format!("{name}({}{ordering})", values.join(", "))
            } else {
                format!("{name}({body}) FILTER (WHERE {condition})")
            };
            out.push_str(&format!("__bq_mr_values.v{}", aggregates.len()));
            aggregates.push(aggregate);
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    if !aggregates.is_empty() {
        if aggregates.len() == 1 && out.trim() == "__bq_mr_values.v0" {
            return Ok(aggregates.remove(0));
        }
        let fields = aggregates
            .iter()
            .enumerate()
            .map(|(i, value)| format!("v{i} := {value}"))
            .collect::<Vec<_>>()
            .join(", ");
        return Ok(format!(
            "list_extract(list_transform([struct_pack({fields})], lambda __bq_mr_values: {out}), 1)"
        ));
    }
    if out.contains("c.__bq_mr_match")
        || expression.trim().parse::<i64>().is_ok()
        || ["NULL", "TRUE", "FALSE"]
            .iter()
            .any(|s| expression.trim().eq_ignore_ascii_case(s))
    {
        Ok(out)
    } else {
        Err("unsupported MATCH_RECOGNIZE measure")
    }
}

pub(super) fn wrap(
    symbols: &[&str],
    predicates: &[String],
    partition: &[String],
    order: &str,
    measures: &str,
    overlap: bool,
    raw_symbols: &[&str],
) -> Result<(String, String), &'static str> {
    let reluctant: Vec<bool> = raw_symbols.iter().map(|s| s.ends_with("*?")).collect();
    let reluctant_pair = raw_symbols.len() == 2 && raw_symbols.iter().all(|s| s.ends_with("+?"));
    let projected = args(measures)?
        .into_iter()
        .map(|m| {
            let (expr, alias) =
                crate::clause(&m, "AS").ok_or("MATCH_RECOGNIZE measure needs alias")?;
            if alias.is_empty() {
                return Err("MATCH_RECOGNIZE measure needs alias");
            }
            Ok(format!("{} AS {alias}", measure(expr, symbols)?))
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    if projected.is_empty() {
        return Err("MATCH_RECOGNIZE requires measures");
    }
    let p_alias: Vec<String> = (0..partition.len())
        .map(|i| format!("__bq_mr_p{i}"))
        .collect();
    let p_project = partition
        .iter()
        .zip(&p_alias)
        .map(|(p, a)| format!(", {p} AS {a}"))
        .collect::<String>();
    let p_input = if partition.is_empty() {
        String::new()
    } else {
        format!("PARTITION BY {} ", partition.join(", "))
    };
    let p_window = if p_alias.is_empty() {
        String::new()
    } else {
        format!("PARTITION BY {} ", p_alias.join(", "))
    };
    let p_cols = p_alias
        .iter()
        .map(|p| format!(", b0.{p}"))
        .collect::<String>();
    let p_group = p_alias
        .iter()
        .map(|p| format!(", c.{p}"))
        .collect::<String>();
    let p_select = partition
        .iter()
        .zip(&p_alias)
        .map(|(p, a)| format!("c.{a} AS {p}, "))
        .collect::<String>();
    let p_join = |a: &str, b: &str| {
        p_alias
            .iter()
            .map(|p| format!(" AND {a}.{p} IS NOT DISTINCT FROM {b}.{p}"))
            .collect::<String>()
    };
    let ds = predicates
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if reluctant[i] {
                format!(", CASE WHEN FALSE THEN ({p}) ELSE FALSE END AS __bq_mr_d{i}")
            } else {
                format!(", coalesce(({p}), FALSE) AS __bq_mr_d{i}")
            }
        })
        .collect::<String>();
    let overlap_checks = (0..symbols.len())
        .flat_map(|i| {
            ((i + 1)..symbols.len()).map(move |j| format!("(__bq_mr_d{i} AND __bq_mr_d{j})"))
        })
        .collect::<Vec<_>>();
    let overlap_check = if overlap_checks.is_empty() {
        "FALSE".to_string()
    } else {
        overlap_checks.join(" OR ")
    };
    let boundaries = (0..symbols.len()).map(|i| if reluctant_pair && i == 1 {
        format!(", add(__bq_mr_i, 1) AS __bq_mr_e{i}")
    } else if reluctant[i] {
        format!(", __bq_mr_i AS __bq_mr_e{i}")
    } else {
        format!(", coalesce(min(CASE WHEN NOT __bq_mr_d{i} THEN __bq_mr_i END) OVER ({p_window}ORDER BY __bq_mr_i ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING), add(max(__bq_mr_i) OVER ({p_window}), 1)) AS __bq_mr_e{i}")
    }).collect::<String>();
    let mut joins = String::new();
    let mut endpoints = String::new();
    for i in 0..symbols.len() {
        if i == 0 {
            endpoints.push_str(", b0.__bq_mr_e0 AS __bq_mr_e0");
        } else {
            let previous = "b0.__bq_mr_e0".to_string();
            let previous = (1..i).fold(previous, |prev, j| {
                format!("coalesce(b{j}.__bq_mr_e{j}, {prev})")
            });
            joins.push_str(&format!(
                " LEFT JOIN __bq_mr_bounds b{i} ON b{i}.__bq_mr_i = {previous}{}",
                p_join("b0", &format!("b{i}"))
            ));
            endpoints.push_str(&format!(
                ", coalesce(b{i}.__bq_mr_e{i}, {previous}) AS __bq_mr_e{i}"
            ));
        }
    }
    let last = symbols.len() - 1;
    let chosen = if overlap {
        "SELECT * FROM __bq_mr_candidates".to_string()
    } else {
        format!(
            "SELECT * EXCLUDE (__bq_mr_previous) FROM (SELECT *, max(__bq_mr_e{last}) OVER ({p_window}ORDER BY __bq_mr_i ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS __bq_mr_previous FROM __bq_mr_candidates) WHERE __bq_mr_previous IS NULL OR __bq_mr_i >= __bq_mr_previous"
        )
    };
    let ends_group = (0..symbols.len())
        .map(|i| format!(", c.__bq_mr_e{i}"))
        .collect::<String>();
    let candidate_filter = if reluctant_pair {
        " WHERE b0.__bq_mr_d0 AND b1.__bq_mr_d1"
    } else {
        ""
    };
    let suffix = format!(
        "), __bq_mr_checked AS (SELECT * FROM __bq_mr_input WHERE CASE WHEN contains(lower(pg_typeof(struct_pack(*COLUMNS(*)))), '__bq_mr_') THEN error('reserved MATCH_RECOGNIZE input column') ELSE TRUE END), __bq_mr_rows AS (SELECT *, row_number() OVER ({p_input}ORDER BY {order}) AS __bq_mr_i{p_project}{ds} FROM __bq_mr_checked), __bq_mr_disjoint AS (SELECT * FROM __bq_mr_rows WHERE CASE WHEN {overlap_check} THEN error('overlapping MATCH_RECOGNIZE predicates are unsupported') ELSE TRUE END), __bq_mr_bounds AS (SELECT *{boundaries} FROM __bq_mr_disjoint), __bq_mr_candidates AS (SELECT b0.__bq_mr_i{p_cols}{endpoints} FROM __bq_mr_bounds b0{joins}{candidate_filter}), __bq_mr_chosen AS ({chosen}), __bq_mr_numbered AS (SELECT *, row_number() OVER ({p_window}ORDER BY __bq_mr_i) AS __bq_mr_match FROM __bq_mr_chosen) SELECT {p_select}{} FROM __bq_mr_numbered c LEFT JOIN __bq_mr_disjoint r ON r.__bq_mr_i >= c.__bq_mr_i AND r.__bq_mr_i < c.__bq_mr_e{last}{} GROUP BY c.__bq_mr_i, c.__bq_mr_match{ends_group}{p_group}",
        projected.join(", "),
        p_join("r", "c")
    );
    Ok(("WITH __bq_mr_input AS (".to_string(), suffix))
}
