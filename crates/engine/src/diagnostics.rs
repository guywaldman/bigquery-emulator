use crate::Error;

pub(crate) fn query(
    error: duckdb::Error,
    sql: Option<&str>,
    project: &str,
    default: Option<&str>,
    region: &str,
) -> Error {
    let text = error.to_string();
    #[cfg(test)]
    eprintln!("DuckDB error: {text}");

    if let Some(value) = text
        .strip_prefix("Conversion Error: Type INT128 with value ")
        .and_then(|s| {
            s.split_once(
                " can't be cast because the value is out of range for the destination type UINT64",
            )
        })
        .and_then(|(value, _)| value.parse::<i128>().ok())
        .filter(|value| {
            *value > u64::MAX as i128 && text.contains("when casting from source column sum(")
        })
    {
        return Error::InvalidQuery(format!("UINT64 sum overflow: {value}"));
    }

    if let Some(encoded) = text
        .strip_prefix("Invalid Input Error: __bq_user_error_v1__")
        .and_then(|s| s.lines().next())
        && let Ok(bytes) =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded)
        && let Ok(message) = String::from_utf8(bytes)
    {
        return Error::InvalidQuery(message.split_whitespace().collect::<Vec<_>>().join(" "));
    }

    if let Some(line) = text
        .strip_prefix("Invalid Input Error: ")
        .and_then(|text| text.lines().next())
    {
        for (field, limit) in [
            ("months", 120_000_i64),
            ("days", 3_660_000_i64),
            ("microseconds", 316_224_000_000_000_000_i64),
        ] {
            let prefix = format!("Interval field {field} '");
            let suffix = format!("' is out of range -{limit} to {limit}");
            if let Some(value) = line
                .strip_prefix(&prefix)
                .and_then(|value| value.strip_suffix(&suffix))
                .and_then(|value| value.parse::<i64>().ok())
                && !(-limit..=limit).contains(&value)
            {
                return Error::InvalidQuery(format!(
                    "Interval field {field} '{value}' is out of range -{limit} to {limit}"
                ));
            }
        }
    }

    let name = |prefix: &str, suffix: &str| {
        let value = text.strip_prefix(prefix)?.split_once(suffix)?.0;
        if value.is_empty() || !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        Some(value)
    };
    let missing_table = name("Catalog Error: Table with name ", " does not exist").or_else(|| {
        let qualified = text
            .strip_prefix("Catalog Error: Table with name \"")?
            .split_once("\" does not exist because schema \"")?
            .0;
        let (schema, table) = qualified.rsplit_once('.')?;
        if !schema.starts_with("bq_")
            || table.is_empty()
            || !table.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return None;
        }
        Some(table)
    });
    if let Some(table) = missing_table.and_then(|name| sql.and_then(|sql| source_table(sql, name)))
    {
        let parts: Vec<_> = table.split('.').collect();
        let qualified = match parts.as_slice() {
            [project, dataset, table] => format!("{project}:{dataset}.{table}"),
            [dataset, table] => format!("{project}:{dataset}.{table}"),
            [table] if default.is_some() => format!("{project}:{}.{table}", default.unwrap()),
            [table] => {
                return Error::InvalidQuery(format!(
                    "Table \"{table}\" must be qualified with a dataset (e.g. dataset.table)."
                ));
            }
            _ => table,
        };
        return Error::NotFound(format!(
            "Not found: Table {qualified} was not found in location {region}"
        ));
    }
    let column_at = |column| Some((column, location(sql?, column)?));
    let message = if let Some((column, at)) =
        name("Binder Error: Referenced column \"", "\"").and_then(column_at)
    {
        format!("Unrecognized name: {column}{at}")
    } else if let Some((column, at)) =
        name("Binder Error: Ambiguous reference to column name \"", "\"").and_then(column_at)
    {
        format!("Column name {column} is ambiguous{at}")
    } else if let Some((column, at)) = name(
        "Binder Error: column \"",
        "\" must appear in the GROUP BY clause",
    )
    .and_then(column_at)
    {
        format!(
            "SELECT list expression references column {column} which is neither grouped nor aggregated{at}"
        )
    } else if let Some(function) = name(
        "Catalog Error: Scalar Function with name ",
        " does not exist",
    )
    .filter(|name| sql.is_some_and(|sql| location(sql, name).is_some()))
    {
        format!("Function not found: {function}")
    } else if text.starts_with("Parser Error:") {
        "Syntax error in query".into()
    } else if let Some(message) = [
        "Duplicate map key",
        "Duplicate map key argument",
        "Map key already exists",
        "Map key does not exist",
        "Map key not found",
    ]
    .into_iter()
    .find(|message| text.lines().next() == Some(format!("Invalid Input Error: {message}").as_str()))
    {
        message.into()
    } else if let Some(message) = [
        "Sequence step cannot be 0",
        "The offset to the function LAG must not be null",
        "The offset to the function LAG must not be negative",
        "The offset to the function LEAD must not be null",
        "The offset to the function LEAD must not be negative",
        "The N value for the NthValue function must not be NULL",
        "The N value for the NthValue function must be positive",
        "The N value (number of buckets) for the NTILE function must not be NULL",
        "The N value (number of buckets) for the NTILE function must be positive",
        "The second argument to APPROX_TOP_COUNT function must not be NULL",
        "The second argument to APPROX_TOP_COUNT function must be positive",
        "The second argument to APPROX_TOP_COUNT function cannot be greater than 100000",
        "The second argument to APPROX_TOP_SUM function must not be NULL",
        "The second argument to APPROX_TOP_SUM function must be positive",
        "The second argument to APPROX_TOP_SUM function cannot be greater than 100000",
        "Sequence arguments cannot be NaN",
        "Sequence step cannot be infinite",
        "Generated array exceeds size limit",
        "Generated arrays exceed batch size limit",
        "Invalid UTF-8 bytes",
        "Invalid ASCII input",
        "Invalid regular expression",
        "Regular expression has more than one capturing group",
        "Invalid REGEXP_INSTR argument",
        "Invalid normalization mode",
        "ARRAY_FIRST cannot get the first element of an empty array",
        "ARRAY_LAST cannot get the last element of an empty array",
        "Invalid empty time zone",
        "Invalid time zone",
        "Invalid TIMESTAMP value",
        "NaN is not a valid JSON number",
        "Infinity is not a valid JSON number",
        "-Infinity is not a valid JSON number",
        "Invalid JSONPath",
        "Cannot SET field of non-object JSON value",
        "Cannot SET array offset of non-array JSON value",
        "Cannot SET a NULL offset of JSON",
        "MAP_FROM_ARRAY element is NULL",
        "Window size cannot be null",
        "Window size cannot contain months",
        "Window size cannot be zero",
        "Window size cannot be negative",
        "Step size cannot be null",
        "Step size cannot contain months",
        "Step size cannot be zero",
        "Step size cannot be negative",
        "Origin cannot be null",
        "Window size must be at least step size",
        "Vector input cannot be empty",
        "Vector input cannot contain NULL",
        "Vector input must be finite",
        "JSON array index is too large",
        "JSON_ARRAY_INSERT path must end in an array index",
        "JSON_VALUE_ARRAY cannot return an array containing NULL",
        "invalid JSON conversion to INT64",
        "JSON number has a fractional part",
        "JSON number is out of INT64 range",
        "JSON number is out of INT32 range",
        "JSON number is out of UINT32 range",
        "JSON number is out of UINT64 range",
        "JSON input is not an integer",
        "JSON input is not an array",
        "JSON input is not a boolean",
        "JSON input is not a string",
        "JSON input is not a number",
        "JSON number cannot be converted to FLOAT64",
        "JSON number is out of FLOAT range",
        "JSON number loses FLOAT precision",
        "Unnested arrays under STRICT mode must have equal lengths",
        "UNNEST does not allow NULL mode argument",
        "invalid JSON conversion to BOOL",
        "invalid JSON conversion to STRING",
    ]
    .into_iter()
    .find(|message| text.starts_with(&format!("Invalid Input Error: {message}")))
    {
        message.into()
    } else if text.starts_with("Invalid Input Error: math domain error") {
        "Mathematical function domain error".into()
    } else if text.starts_with("Invalid Input Error: floating point overflow") {
        "Floating point overflow".into()
    } else if text.starts_with("Invalid Input Error: Illegal NULL separator in STRING_AGG") {
        "Illegal NULL separator in STRING_AGG".into()
    } else if text.starts_with("Invalid Input Error: empty array") {
        "Cannot access an element of an empty array".into()
    } else if text.starts_with("Out of Range Error:")
        && text.to_ascii_lowercase().contains("overflow")
    {
        "Integer or numeric overflow".into()
    } else if text.starts_with("Invalid Input Error: division by zero") {
        "Division by zero".into()
    } else if text.starts_with("Invalid Input Error: Invalid RANGE_BUCKET boundaries") {
        "RANGE_BUCKET boundaries must be sorted and cannot contain NULL or NaN".into()
    } else if text.starts_with(
        "Invalid Input Error: MERGE INTO command cannot affect the same target row more than once.",
    ) {
        "UPDATE/MERGE must match at most one source row for each target row".into()
    } else if text.starts_with("Invalid Input Error: JSON is not comparable") {
        "JSON values are not comparable".into()
    } else if text.starts_with("Invalid Input Error: Unequal ARRAY_ZIP lengths") {
        "ARRAY_ZIP arrays must have equal lengths in STRICT mode".into()
    } else if let Some(index) = text
        .strip_prefix("Invalid Input Error: Cannot SET negative offset of JSON array: ")
        .and_then(|s| s.lines().next())
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|index| *index < 0)
    {
        format!("Cannot SET negative offset of JSON array: {index}")
    } else if let Some(index) = text
        .strip_prefix("Invalid Input Error: array index out of bounds: ")
        .and_then(|s| s.lines().next())
        .and_then(|s| s.parse::<i64>().ok())
    {
        format!("Array index {index} is out of bounds")
    } else if text.starts_with("Invalid Input Error: array index out of bounds") {
        "Array index out of bounds".into()
    } else if text.starts_with("Invalid Input Error: invalid or overflowing BIGNUMERIC") {
        "Invalid or overflowing BIGNUMERIC value".into()
    } else if let Some(function) = name("Binder Error: Macro ", "(").and_then(|name| {
        sql.and_then(|sql| {
            crate::lex::tokens(sql, true)
                .into_iter()
                .find(|token| !token.quoted && token.text.eq_ignore_ascii_case(name))
        })
    }) {
        format!("No matching signature for function {}", function.text)
    } else if text.starts_with("Binder Error: Could not choose a best candidate function")
        || text.starts_with("Binder Error: No function matches")
    {
        "No matching signature for function or operator".into()
    } else if let Some(message) = vector_dimensions(&text) {
        message
    } else if let Some(message) = integer_cast_range(&text) {
        message
    } else if text.starts_with("Conversion Error:") || text.starts_with("Out of Range Error:") {
        "Invalid value or type in query".into()
    } else {
        "Invalid query".into()
    };
    Error::InvalidQuery(message)
}

fn vector_dimensions(text: &str) -> Option<String> {
    let text = text.strip_prefix("Invalid Input Error: ")?.lines().next()?;
    if let Some(rest) = text.strip_prefix("Input ARRAY does not have a matching array_length (") {
        let (length, rest) = rest.split_once(") with the dims (")?;
        let dims = rest.strip_suffix(')')?.parse::<i64>().ok()?;
        let length = length.parse::<u64>().ok()?;
        return Some(format!(
            "Input ARRAY does not have a matching array_length ({length}) with the dims ({dims})"
        ));
    }
    let rest = text.strip_prefix("VECTOR(")?;
    let (dims, rest) = rest.split_once(") has dims ")?;
    let (repeated, actual) = rest.split_once(" but got a vector with dims ")?;
    let dims = dims.parse::<u64>().ok()?;
    if repeated.parse::<u64>().ok()? != dims {
        return None;
    }
    let actual = actual.parse::<u64>().ok()?;
    Some(format!(
        "VECTOR({dims}) has dims {dims} but got a vector with dims {actual}"
    ))
}

fn integer_cast_range(text: &str) -> Option<String> {
    let text = text.strip_prefix("Conversion Error: Type ")?;
    let (_, rest) = text.split_once(" with value ")?;
    let (value, destination) = rest
        .split_once(" can't be cast because the value is out of range for the destination type ")?;
    let destination = destination.split_whitespace().next()?;
    if !matches!(destination, "INT32" | "INT64" | "UINT32" | "UINT64")
        || value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.' | b'e' | b'E'))
        || value.parse::<f64>().is_err()
    {
        return None;
    }
    Some(format!("{destination} cast out of range: {value}"))
}

fn location(sql: &str, name: &str) -> Option<String> {
    let pos = crate::lex::tokens(sql, true)
        .into_iter()
        .find(|token| !token.quoted && token.text.eq_ignore_ascii_case(name))?
        .start;
    let prefix = &sql[..pos];
    let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = prefix.rsplit('\n').next()?.chars().count() + 1;
    Some(format!(" at [{line}:{column}]"))
}

fn source_table(sql: &str, name: &str) -> Option<String> {
    let tokens = crate::lex::tokens(sql, true);
    for (i, token) in tokens.iter().enumerate() {
        if token.quoted
            || !matches!(
                token.text.to_ascii_uppercase().as_str(),
                "FROM" | "JOIN" | "UPDATE" | "INTO"
            )
        {
            continue;
        }
        let first = tokens.get(i + 1)?;
        let mut parts = vec![first.text.as_str()];
        let mut index = i + 2;
        while tokens.get(index).is_some_and(|t| t.text == ".") {
            parts.push(tokens.get(index + 1)?.text.as_str());
            index += 2;
        }
        let table = parts.join(".");
        if table
            .split('.')
            .next_back()
            .is_some_and(|part| part.eq_ignore_ascii_case(name))
            && table
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Some(table);
        }
    }
    None
}
