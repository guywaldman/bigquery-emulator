use crate::lexer::{function_args, skip_comment, skip_quoted};
use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn struct_subquery(sql: &str) -> Result<String, &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let words = crate::recursive_sets::tokens(&chars)?;
    let mut edits = Vec::new();
    let mut names: Option<Vec<String>> = None;
    for word in &words {
        if word.depth == 0
            && word.word == "SELECT"
            && let Some((replacement, end)) =
                crate::value_table::rewrite(&chars, word.end, false, 0)?
        {
            let prefix = "SELECT struct_pack(";
            let mut replacement = replacement;
            if replacement.starts_with(prefix) {
                let body: Vec<char> = replacement.chars().collect();
                let (fields, _) = function_args(&body, prefix.len() - 1)?;
                let parsed: Option<Vec<_>> = fields.iter().map(|f| f.split_once(":=")).collect();
                if let Some(parsed) = parsed {
                    if let Some(names) = &names {
                        if names.len() == parsed.len() {
                            let fields: Vec<_> = names
                                .iter()
                                .zip(parsed)
                                .map(|(name, (_, value))| format!("{name} := {value}"))
                                .collect();
                            replacement = format!("SELECT struct_pack({}) ", fields.join(", "));
                        }
                    } else {
                        names = Some(
                            parsed
                                .iter()
                                .map(|(name, _)| name.trim().to_string())
                                .collect(),
                        );
                    }
                }
            }
            edits.push((word.start, end, replacement));
        }
    }
    let mut result = chars;
    for (start, end, replacement) in edits.into_iter().rev() {
        result.splice(start..end, replacement.chars());
    }
    Ok(result.into_iter().collect())
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    crate::cancellation::check()?;
    let bytes = sql.as_bytes();
    if !bytes.windows(3).enumerate().any(|(index, word)| {
        if !word.eq_ignore_ascii_case(b"ANY")
            && !word.eq_ignore_ascii_case(b"ALL")
            && !word.eq_ignore_ascii_case(b"SOM")
        {
            return false;
        }
        let before = bytes[..index].trim_ascii_end();
        before
            .last()
            .is_some_and(|c| matches!(c, b'=' | b'<' | b'>'))
            || before
                .get(before.len().saturating_sub(4)..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"LIKE"))
    }) {
        return Ok(Cow::Borrowed(sql));
    }
    if ["__bq_left", "__bq_value", "__bq_test", "__bq_quant"]
        .iter()
        .any(|name| {
            bytes
                .windows(name.len())
                .any(|word| word.eq_ignore_ascii_case(name.as_bytes()))
        })
    {
        return Err("reserved identifier in quantified comparison");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut changed = false;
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
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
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
            let word: String = chars[start..i].iter().collect();
            let any = word.eq_ignore_ascii_case("ANY") || word.eq_ignore_ascii_case("SOME");
            if !any && !word.eq_ignore_ascii_case("ALL") {
                out.push_str(&word);
                continue;
            }
            let left = out.trim_end();
            let (prefix, op) = if left
                .get(left.len().saturating_sub(8)..)
                .is_some_and(|s| s.eq_ignore_ascii_case("NOT LIKE"))
            {
                (&left[..left.len() - 8], "NOT LIKE")
            } else if left
                .get(left.len().saturating_sub(4)..)
                .is_some_and(|s| s.eq_ignore_ascii_case("LIKE"))
            {
                (&left[..left.len() - 4], "LIKE")
            } else if let Some(op) = ["<=", ">=", "!=", "<>", "=", "<", ">"]
                .iter()
                .find(|op| left.ends_with(**op))
            {
                (&left[..left.len() - op.len()], *op)
            } else {
                out.push_str(&word);
                continue;
            };
            let prefix = prefix.trim_end();
            let Some(lhs_start) = crate::simple_operand_start(prefix) else {
                out.push_str(&word);
                continue;
            };
            let lhs = &prefix[lhs_start..];
            let mut at = i;
            while chars.get(at).is_some_and(|c| c.is_whitespace()) {
                at += 1;
            }
            let unnest = chars
                .get(at..at + 6)
                .is_some_and(|w| w.iter().collect::<String>().eq_ignore_ascii_case("UNNEST"));
            if unnest {
                at += 6;
                while chars.get(at).is_some_and(|c| c.is_whitespace()) {
                    at += 1;
                }
            }
            if chars.get(at) != Some(&'(') {
                out.push_str(&word);
                continue;
            }
            let (args, end) = function_args(&chars, at)?;
            if args.is_empty() || (unnest && args.len() != 1) {
                out.push_str(&word);
                continue;
            }
            let contents: String = chars[at + 1..end - 1].iter().collect();
            let mut lhs = Cow::Borrowed(lhs);
            let mut tuple_args = args;
            let mut collation: Option<String> = None;
            let mut has_collation = false;
            let tuple = !unnest
                && !crate::first_keyword(&contents).eq_ignore_ascii_case("SELECT")
                && !crate::first_keyword(&contents).eq_ignore_ascii_case("WITH");
            if tuple && op.contains("LIKE") {
                let mut unwrap = |value: &mut String| -> Result<(), &'static str> {
                    if let Some((plain, spec)) = crate::functions::unwrap_collation(value) {
                        has_collation = true;
                        let neutral = spec.trim() == "''" || spec.trim() == "\"\"";
                        if !neutral {
                            if collation.as_ref().is_some_and(|old| {
                                !old.trim()
                                    .trim_matches(['\'', '"'])
                                    .eq_ignore_ascii_case(spec.trim().trim_matches(['\'', '"']))
                            }) {
                                return Err("Conflicting collations");
                            }
                            collation = Some(spec);
                        }
                        *value = plain;
                    }
                    Ok(())
                };
                if crate::functions::unwrap_collation(lhs.as_ref()).is_some() {
                    unwrap(lhs.to_mut())?;
                }
                for arg in &mut tuple_args {
                    unwrap(arg)?;
                }
            }
            let mut literal_contents = None;
            if op.contains("LIKE")
                && !tuple
                && let Some((plain_lhs, plain_contents, spec)) =
                    collated_like_source(&lhs, &contents, unnest)?
            {
                lhs = Cow::Owned(plain_lhs);
                literal_contents = Some(plain_contents);
                collation = Some(spec);
            }
            if !op.contains("LIKE") {
                let collated = if tuple {
                    match collated_literals(&lhs, &contents, tuple, unnest)? {
                        Some(result) => Some(result),
                        None => collated_like_source(&lhs, &contents, unnest)?,
                    }
                } else {
                    collated_like_source(&lhs, &contents, unnest)?
                };
                if let Some((plain_lhs, plain_contents, spec)) = collated {
                    lhs = Cow::Owned(plain_lhs);
                    literal_contents = Some(plain_contents);
                    collation = Some(spec);
                }
            }
            let contents = if let Some(contents) = literal_contents {
                contents
            } else if tuple && has_collation {
                tuple_args.join(", ")
            } else {
                contents
            };
            let contents = if !unnest && !tuple {
                struct_subquery(&contents)?
            } else {
                contents
            };
            let source = if unnest {
                format!("UNNEST({contents}) AS __bq_quant(__bq_value)")
            } else if crate::first_keyword(&contents).eq_ignore_ascii_case("SELECT")
                || crate::first_keyword(&contents).eq_ignore_ascii_case("WITH")
            {
                format!("({contents}) AS __bq_quant(__bq_value)")
            } else {
                format!("UNNEST([{contents}]) AS __bq_quant(__bq_value)")
            };
            let (decisive, value, default) = if any {
                ("TRUE", "TRUE", "FALSE")
            } else {
                ("FALSE", "FALSE", "TRUE")
            };
            let comparison = if op.contains("LIKE") {
                let predicate = if let Some(spec) = collation.filter(|spec| {
                    !spec
                        .trim()
                        .trim_matches(['\'', '"'])
                        .eq_ignore_ascii_case("binary")
                }) {
                    format!("bq_collated_like(__bq_left, __bq_value, {spec})")
                } else {
                    "bq_like(__bq_left, __bq_value)".into()
                };
                format!(
                    "{}{predicate}",
                    if op.starts_with("NOT") { "NOT " } else { "" }
                )
            } else if let Some(spec) = collation {
                format!(
                    "bq_collation_key(__bq_left, {spec}) {op} bq_collation_key(__bq_value, {spec})"
                )
            } else if matches!(op, "<" | ">" | "<=" | ">=") {
                format!("bq_internal.`quantified_order`(__bq_left, __bq_value, '{op}')")
            } else {
                let nan_result = if matches!(op, "!=" | "<>") {
                    "TRUE"
                } else {
                    "FALSE"
                };
                format!(
                    "CASE WHEN __bq_left IS NULL OR __bq_value IS NULL THEN NULL WHEN (typeof(__bq_left) = 'FLOAT64' AND isnan(TRY_CAST(__bq_left AS DOUBLE))) OR (typeof(__bq_value) = 'FLOAT64' AND isnan(TRY_CAST(__bq_value AS DOUBLE))) THEN {nan_result} ELSE __bq_left {op} __bq_value END"
                )
            };
            let replacement = format!(
                "(SELECT CASE WHEN countif(__bq_test IS {decisive}) > 0 THEN {value} WHEN countif(__bq_test IS NULL) > 0 THEN NULL ELSE {default} END FROM (SELECT {comparison} AS __bq_test FROM (SELECT {lhs} AS __bq_left, __bq_value FROM {source})))"
            );
            out.truncate(lhs_start);
            out.push_str(&replacement);
            i = end;
            changed = true;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    if changed {
        Ok(Cow::Owned(out))
    } else {
        Ok(Cow::Borrowed(sql))
    }
}

pub(super) fn collated_like_source(
    lhs: &str,
    source: &str,
    unnest: bool,
) -> Result<Option<(String, String, String)>, &'static str> {
    fn has_collate(s: &str) -> bool {
        s.as_bytes()
            .windows(7)
            .any(|w| w.eq_ignore_ascii_case(b"COLLATE"))
    }
    fn merge(spec: &mut Option<String>, next: &str) -> Result<bool, &'static str> {
        if !string_literal(next) {
            return Ok(false);
        }
        let name = next.trim().trim_matches(['\'', '"']);
        if name.is_empty() {
            return Ok(true);
        }
        if spec.as_ref().is_some_and(|old| {
            !old.trim()
                .trim_matches(['\'', '"'])
                .eq_ignore_ascii_case(name)
        }) {
            return Err("Conflicting collations");
        }
        *spec = Some(next.to_string());
        Ok(true)
    }
    fn value(
        s: &str,
        spec: &mut Option<String>,
        depth: usize,
    ) -> Result<Option<String>, &'static str> {
        if depth >= 64 {
            return Err("collation nesting limit exceeded");
        }
        let s = s.trim();
        if let Some((plain, next)) = crate::functions::unwrap_collation(s) {
            if has_collate(&plain) || !merge(spec, &next)? {
                return Ok(None);
            }
            return Ok(Some(plain));
        }
        let chars: Vec<char> = s.chars().collect();
        if s.starts_with('(') && crate::lexer::parenthesis_end(&chars, 0).ok() == Some(chars.len())
        {
            let body = s[1..s.len() - 1].trim();
            if crate::first_keyword(body).eq_ignore_ascii_case("SELECT") {
                return Ok(query(body, spec, depth + 1)?.map(|q| format!("({q})")));
            }
        }
        if has_collate(s) {
            Ok(None)
        } else {
            Ok(Some(s.to_string()))
        }
    }
    fn array(
        s: &str,
        spec: &mut Option<String>,
        depth: usize,
    ) -> Result<Option<String>, &'static str> {
        if depth >= 64 {
            return Err("collation nesting limit exceeded");
        }
        let s = s.trim();
        if !has_collate(s) {
            return Ok(Some(s.to_string()));
        }
        if s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("CAST")) {
            let chars: Vec<char> = s.chars().collect();
            let mut open = 4;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if chars.get(open) != Some(&'(') {
                return Ok(None);
            }
            let (args, end) = function_args(&chars, open)?;
            if end != chars.len() || args.len() != 1 {
                return Ok(None);
            }
            let Some((input, typ)) = crate::clause(&args[0], "AS") else {
                return Ok(None);
            };
            if !typ.trim().eq_ignore_ascii_case("VARCHAR[]")
                && !typ.trim().eq_ignore_ascii_case("ARRAY<STRING>")
            {
                return Ok(None);
            }
            let Some(input) = array(input, spec, depth + 1)? else {
                return Ok(None);
            };
            return Ok(Some(format!("CAST({input} AS {})", typ.trim())));
        }
        if s.get(..12)
            .is_some_and(|p| p.eq_ignore_ascii_case("ARRAY_CONCAT"))
        {
            let chars: Vec<char> = s.chars().collect();
            let mut open = 12;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if chars.get(open) != Some(&'(') {
                return Ok(None);
            }
            let (args, end) = function_args(&chars, open)?;
            if end != chars.len() {
                return Ok(None);
            }
            let mut rewritten = Vec::new();
            for arg in args {
                let Some(arg) = array(&arg, spec, depth + 1)? else {
                    return Ok(None);
                };
                rewritten.push(arg);
            }
            return Ok(Some(format!("ARRAY_CONCAT({})", rewritten.join(", "))));
        }
        let Some(open) = s.find('[') else {
            return Ok(None);
        };
        let prefix = s[..open].trim();
        if !prefix.is_empty() && !prefix.eq_ignore_ascii_case("ARRAY<STRING>") {
            return Ok(None);
        }
        let chars: Vec<char> = s[open..].chars().collect();
        let (items, end) = function_args(&chars, 0)?;
        if end != chars.len() {
            return Ok(None);
        }
        let mut rewritten = Vec::new();
        for item in items {
            let Some(item) = value(&item, spec, depth + 1)? else {
                return Ok(None);
            };
            rewritten.push(item);
        }
        Ok(Some(format!("{prefix}[{}]", rewritten.join(", "))))
    }
    fn query(
        s: &str,
        spec: &mut Option<String>,
        depth: usize,
    ) -> Result<Option<String>, &'static str> {
        if depth >= 64 {
            return Err("collation nesting limit exceeded");
        }
        let chars: Vec<char> = s.chars().collect();
        let tokens = crate::recursive_sets::tokens(&chars)?;
        let unions: Vec<_> = tokens
            .iter()
            .filter(|t| t.depth == 0 && t.word == "UNION")
            .collect();
        if !unions.is_empty() {
            let mut output = String::new();
            let mut start = 0;
            for union in unions {
                let arm: String = chars[start..union.start].iter().collect();
                let Some(arm) = query(&arm, spec, depth + 1)? else {
                    return Ok(None);
                };
                output.push_str(&arm);
                let mut end = union.end;
                if let Some(next) = tokens.iter().find(|t| t.start >= end && t.depth == 0)
                    && matches!(next.word.as_str(), "ALL" | "DISTINCT")
                    && chars[end..next.start].iter().all(|c| c.is_whitespace())
                {
                    end = next.end;
                }
                output.push(' ');
                output.extend(chars[union.start..end].iter());
                output.push(' ');
                start = end;
            }
            let arm: String = chars[start..].iter().collect();
            let Some(arm) = query(&arm, spec, depth + 1)? else {
                return Ok(None);
            };
            output.push_str(&arm);
            return Ok(Some(output));
        }
        if tokens
            .iter()
            .any(|t| t.depth == 0 && matches!(t.word.as_str(), "INTERSECT" | "EXCEPT"))
        {
            return Ok(None);
        }
        let rest = s.trim().get(6..).unwrap_or("").trim();
        let (projection, from) =
            crate::clause(rest, "FROM").map_or((rest, None), |(p, f)| (p, Some(f)));
        if from.is_some_and(has_collate) {
            return Ok(None);
        }
        let chars: Vec<char> = format!("({projection})").chars().collect();
        let (items, _) = function_args(&chars, 0)?;
        if items.len() != 1 {
            return Ok(None);
        }
        let projection = items[0].trim();
        let projection = if projection
            .get(..6)
            .is_some_and(|v| v.eq_ignore_ascii_case("UNNEST"))
        {
            let chars: Vec<char> = projection.chars().collect();
            let open = crate::recursive_sets::skip_trivia(&chars, 6)?;
            if chars.get(open) != Some(&'(') {
                return Ok(None);
            }
            let (args, end) = function_args(&chars, open)?;
            if end != chars.len() || args.len() != 1 {
                return Ok(None);
            }
            let Some(input) = array(&args[0], spec, depth + 1)? else {
                return Ok(None);
            };
            format!("UNNEST({input})")
        } else {
            let Some(projection) = value(projection, spec, depth + 1)? else {
                return Ok(None);
            };
            projection
        };
        Ok(Some(match from {
            Some(from) => format!("SELECT {projection} FROM {from}"),
            None => format!("SELECT {projection}"),
        }))
    }
    let mut spec = None;
    let Some(lhs) = value(lhs, &mut spec, 0)? else {
        return Ok(None);
    };
    let source = if unnest {
        array(source, &mut spec, 0)?
    } else if crate::first_keyword(source).eq_ignore_ascii_case("SELECT") {
        query(source, &mut spec, 0)?
    } else {
        let chars: Vec<char> = format!("({source})").chars().collect();
        let (items, _) = function_args(&chars, 0)?;
        let mut output = Vec::with_capacity(items.len());
        for item in items {
            let Some(item) = value(&item, &mut spec, 0)? else {
                return Ok(None);
            };
            output.push(item);
        }
        Some(output.join(", "))
    };
    let (Some(source), Some(spec)) = (source, spec) else {
        return Ok(None);
    };
    Ok(Some((lhs, source, spec)))
}

fn collated_literals(
    lhs: &str,
    contents: &str,
    tuple: bool,
    unnest: bool,
) -> Result<Option<(String, String, String)>, &'static str> {
    let has_collate = |value: &str| {
        value
            .as_bytes()
            .windows(7)
            .any(|word| word.eq_ignore_ascii_case(b"COLLATE"))
    };
    if !has_collate(lhs) && !has_collate(contents) {
        return Ok(None);
    }
    let (items, prefix, suffix) = if tuple {
        let chars: Vec<char> = format!("({contents})").chars().collect();
        let (items, end) = function_args(&chars, 0)?;
        if end != chars.len() {
            return Ok(None);
        }
        (items, "", "")
    } else if unnest {
        let text = contents.trim();
        let Some(open) = text.find('[') else {
            return Ok(None);
        };
        let prefix = &text[..open];
        if !prefix.trim().is_empty() && !prefix.trim().eq_ignore_ascii_case("ARRAY<STRING>") {
            return Ok(None);
        }
        let chars: Vec<char> = text[open..].chars().collect();
        let (items, end) = function_args(&chars, 0)?;
        if end != chars.len() {
            return Ok(None);
        }
        (items, prefix, "]")
    } else {
        return Ok(None);
    };
    let mut spec: Option<String> = None;
    let mut unwrap = |value: &str| -> Result<Option<String>, &'static str> {
        let (plain, current) =
            if let Some((plain, current)) = crate::functions::unwrap_collation(value) {
                if !string_literal(&current) {
                    return Ok(None);
                }
                (plain, Some(current))
            } else {
                (value.trim().to_string(), None)
            };
        if !string_literal(&plain) && !plain.eq_ignore_ascii_case("NULL") {
            return Ok(None);
        }
        if let Some(current) = current {
            if current.trim().trim_matches(['\'', '"']).is_empty() {
                return Ok(Some(plain));
            }
            if spec.as_ref().is_some_and(|old| {
                !old.trim()
                    .trim_matches(['\'', '"'])
                    .eq_ignore_ascii_case(current.trim().trim_matches(['\'', '"']))
            }) {
                return Err("Conflicting collations");
            }
            spec = Some(current);
        }
        Ok(Some(plain))
    };
    let Some(lhs) = unwrap(lhs)? else {
        return Ok(None);
    };
    let mut result = Vec::with_capacity(items.len());
    for item in &items {
        let Some(item) = unwrap(item)? else {
            return Ok(None);
        };
        result.push(item);
    }
    let Some(spec) = spec else {
        return Ok(None);
    };
    let contents = if tuple {
        result.join(", ")
    } else {
        format!("{prefix}[{}{suffix}", result.join(", "))
    };
    Ok(Some((lhs, contents, spec)))
}

fn string_literal(value: &str) -> bool {
    let chars: Vec<char> = value.trim().chars().collect();
    matches!(chars.first(), Some('\'' | '"')) && skip_quoted(&chars, 0) == Some(chars.len())
}
