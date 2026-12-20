use crate::recursive_sets::{gap, tokens};
use alloc::{borrow::Cow, format, string::String, vec::Vec};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql.contains('.')
        || sql
            .as_bytes()
            .windows(6)
            .filter(|word| word.eq_ignore_ascii_case(b"SELECT"))
            .take(2)
            .count()
            < 2
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let words = tokens(&chars)?;
    let mut changes = Vec::new();
    for i in 1..words.len().saturating_sub(1) {
        let source = &words[i - 1];
        let root = &words[i];
        let field = &words[i + 1];
        if source.word != "FROM"
            || source.depth != root.depth
            || root.depth != field.depth
            || !gap(&chars, source, root)
            || chars[root.end..field.start]
                .iter()
                .copied()
                .filter(|c| !c.is_whitespace())
                .ne(['.'])
        {
            continue;
        }
        if !(0..i)
            .rev()
            .take_while(|&j| words[j].depth >= root.depth)
            .any(|j| words[j].depth == root.depth && words[j].word == "SELECT")
        {
            continue;
        }
        let Some(parent) = (0..i)
            .rev()
            .find(|&j| words[j].word == "SELECT" && words[j].depth < root.depth)
        else {
            continue;
        };
        let scope = words[parent].depth;
        let scope_end = (i + 1..words.len())
            .find(|&j| {
                words[j].depth < scope
                    || (words[j].depth == scope
                        && ["UNION", "INTERSECT", "EXCEPT"].contains(&words[j].word.as_str()))
            })
            .unwrap_or(words.len());
        let mut alias_found = false;
        for j in parent + 1..scope_end {
            if words[j].depth != scope || !["FROM", "JOIN"].contains(&words[j].word.as_str()) {
                continue;
            }
            let Some(table) = words
                .get(j + 1)
                .filter(|w| w.depth == scope && gap(&chars, &words[j], w))
            else {
                continue;
            };
            if ["UNNEST", "SELECT"].contains(&table.word.as_str()) {
                continue;
            }
            let mut k = j + 1;
            while k + 1 < scope_end
                && words[k + 1].depth == scope
                && chars[words[k].end..words[k + 1].start]
                    .iter()
                    .copied()
                    .filter(|c| !c.is_whitespace())
                    .eq(['.'])
            {
                k += 1;
            }
            if words
                .get(k + 1)
                .is_some_and(|w| w.depth == scope && w.word == "AS" && gap(&chars, &words[k], w))
            {
                k += 1;
            }
            if words.get(k + 1).is_some_and(|w| {
                w.depth == scope && w.word == root.word && gap(&chars, &words[k], w)
            }) {
                alias_found = true;
                break;
            }
        }
        if !alias_found {
            continue;
        }
        let mut end = i + 1;
        while end + 1 < words.len()
            && words[end + 1].depth == root.depth
            && chars[words[end].end..words[end + 1].start]
                .iter()
                .copied()
                .filter(|c| !c.is_whitespace())
                .eq(['.'])
        {
            end += 1;
        }
        let path: String = chars[root.start..words[end].end].iter().collect();
        changes.push((root.start, words[end].end, format!("UNNEST(CASE WHEN ends_with(pg_typeof({path}), '[]') THEN {path} ELSE error('UNNEST requires ARRAY') END)")));
    }
    if changes.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    let mut result = String::new();
    let mut last = 0;
    for (start, end, replacement) in changes {
        result.extend(chars[last..start].iter());
        result.push_str(&replacement);
        last = end;
    }
    result.extend(chars[last..].iter());
    Ok(Cow::Owned(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_extract_and_unrelated_relations() {
        let query = "SELECT EXTRACT(YEAR FROM t.d) FROM source t";
        assert_eq!(rewrite(query).unwrap(), query);
        let query = "SELECT (SELECT 1 FROM t.d) FROM source other";
        assert_eq!(rewrite(query).unwrap(), query);
    }
}
