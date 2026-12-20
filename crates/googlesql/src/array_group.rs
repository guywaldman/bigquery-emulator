use alloc::{format, string::String};

pub(super) fn render(arg: &str) -> Result<String, &'static str> {
    let (value, group) = super::clause(arg, "GROUP BY").ok_or("missing ARRAY_AGG GROUP BY")?;
    let (group, limit) = super::clause(group, "LIMIT").map_or((group, None), |(a, b)| (a, Some(b)));
    let (key, order) =
        super::clause(group, "ORDER BY").map_or((group, None), |(a, b)| (a, Some(b)));
    let (value, ignore) = if let Some((v, tail)) = super::clause(value, "IGNORE NULLS") {
        if !tail.is_empty() {
            return Err("unsupported multi-level ARRAY_AGG");
        }
        (v, true)
    } else if let Some((v, tail)) = super::clause(value, "RESPECT NULLS") {
        if !tail.is_empty() {
            return Err("unsupported multi-level ARRAY_AGG");
        }
        (v, false)
    } else {
        (value, false)
    };
    let value = if super::starts_distinct(value) {
        value[8..].trim_start()
    } else {
        value.trim()
    };
    let mut chars = value.chars();
    if !chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        || !value.eq_ignore_ascii_case(key.trim())
    {
        return Err("unsupported multi-level ARRAY_AGG");
    }
    let direction = if let Some(order) = order {
        let mut words = order.split_ascii_whitespace();
        if !words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case(value))
        {
            return Err("unsupported multi-level ARRAY_AGG ordering");
        }
        let direction = words.next().unwrap_or("ASC");
        if !(direction.eq_ignore_ascii_case("ASC") || direction.eq_ignore_ascii_case("DESC"))
            || words.next().is_some()
        {
            return Err("unsupported multi-level ARRAY_AGG ordering");
        }
        Some(direction.to_ascii_uppercase())
    } else {
        None
    };
    if let Some(n) = limit
        && (n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err("ARRAY_AGG LIMIT must be a non-negative integer");
    }
    let row = if direction.is_some() {
        format!(
            "struct_pack(present := {value} IS NOT NULL, key := bq_internal.`sort_key`({value}), v := {value})"
        )
    } else {
        format!("struct_pack(v := {value})")
    };
    let ordered = direction.is_some();
    let order = direction.map_or(String::new(), |d| format!(" ORDER BY {row} {d}"));
    let filter = if ignore {
        format!(" FILTER (WHERE {value} IS NOT NULL)")
    } else {
        String::new()
    };
    let array = format!(
        "list_transform(list(DISTINCT {row}{order}){filter}, lambda __bq_group_item: __bq_group_item.v)"
    );
    let array = if let Some(n) = limit {
        format!("CASE WHEN {n} = 0 THEN NULL ELSE list_slice({array}, 1, {n}) END")
    } else {
        array
    };
    Ok(if ordered {
        format!(
            "CASE WHEN typeof(first({value})) IN ('FLOAT', 'DOUBLE', 'JSON') OR starts_with(typeof(first({value})), 'STRUCT(') OR ends_with(typeof(first({value})), '[]') THEN error('unsupported multi-level ARRAY_AGG ordering type') ELSE {array} END"
        )
    } else {
        array
    })
}
