use crate::{Engine, Error, Result, lex};
use duckdb::params;
use serde_json::{Value, json};

fn contains_string(field: &Value) -> bool {
    matches!(field["type"].as_str(), Some("STRING"))
        || field["fields"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(contains_string))
}
fn field<'a>(fields: &'a [Value], path: &str) -> Option<&'a Value> {
    let mut parts = path.split('.');
    let first = parts.next()?;
    let mut current = fields.iter().find(|f| {
        f["name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(first))
    })?;
    for name in parts {
        current = current["fields"].as_array()?.iter().find(|f| {
            f["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })?;
    }
    Some(current)
}
pub(crate) fn execute(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    sql: &str,
    tokens: &[lex::Token],
) -> Result<bool> {
    let is = |i: usize, s: &str| tokens.get(i).is_some_and(|t| t.keyword(s));
    let create = is(0, "CREATE");
    if !(create || is(0, "DROP")) || !is(1, "SEARCH") || !is(2, "INDEX") {
        return Ok(false);
    }
    let mut i = 3;
    let conditional = if is(i, "IF") {
        i += 1;
        if create {
            if !is(i, "NOT") {
                return Err(Error::InvalidQuery("invalid index guard".into()));
            }
            i += 1;
        }
        if !is(i, "EXISTS") {
            return Err(Error::InvalidQuery("invalid index guard".into()));
        }
        i += 1;
        true
    } else {
        false
    };
    let name = tokens
        .get(i)
        .ok_or_else(|| Error::InvalidQuery("index name required".into()))?
        .text
        .clone();
    i += 1;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(Error::InvalidQuery("invalid index name".into()));
    }
    if !is(i, "ON") {
        return Err(Error::InvalidQuery("index table required".into()));
    }
    i += 1;
    let ((p, d, t), end) = lex::table_reference(tokens, i, project, default)
        .ok_or_else(|| Error::InvalidQuery("index table required".into()))?;
    i = end;
    if !create {
        if i < tokens.len() && !(i + 1 == tokens.len() && is(i, ";")) {
            return Err(Error::InvalidQuery("invalid DROP SEARCH INDEX".into()));
        }
        let db = engine.lock()?;
        let removed = db.execute("DELETE FROM bq_search_index_options WHERE project=? AND dataset=? AND table_name=? AND index_name=?",params![p,d,t,name])?;
        return Ok(removed != 0);
    }
    if !is(i, "(") {
        return Ok(false);
    }
    let close = lex::closing_parenthesis(tokens, i)
        .ok_or_else(|| Error::InvalidQuery("invalid index columns".into()))?;
    let all = close == i + 3 && is(i + 1, "ALL") && is(i + 2, "COLUMNS");
    let has_options = is(close + 1, "OPTIONS");
    if !all && !has_options {
        let db = engine.lock()?;
        let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM bq_search_index_options WHERE project=? AND dataset=? AND table_name=? AND index_name=?)",params![p,d,t,name],|r|r.get(0))?;
        if exists {
            if conditional {
                return Ok(true);
            }
            return Err(Error::Conflict("search index already exists".into()));
        }
        return Ok(false);
    }
    if !has_options
        && close + 1 < tokens.len()
        && !(close + 2 == tokens.len() && is(close + 1, ";"))
    {
        return Err(Error::InvalidQuery("invalid index options".into()));
    }
    let table = engine.get_table(p, d, t)?;
    let fields = table["schema"]["fields"]
        .as_array()
        .ok_or_else(|| Error::InvalidQuery("index schema required".into()))?;
    let columns = if all {
        if !fields.iter().any(contains_string) {
            return Err(Error::InvalidQuery(
                "search index requires STRING fields".into(),
            ));
        }
        json!("ALL COLUMNS")
    } else {
        let mut names = Vec::new();
        let mut cursor = i + 1;
        while cursor < close {
            let mut path = tokens[cursor].text.clone();
            cursor += 1;
            while is(cursor, ".") && cursor + 1 < close {
                path.push('.');
                path.push_str(&tokens[cursor + 1].text);
                cursor += 2;
            }
            if !field(fields, &path).is_some_and(contains_string) {
                return Err(Error::InvalidQuery(
                    "search index requires STRING fields".into(),
                ));
            }
            names.push(path);
            if cursor < close {
                if !is(cursor, ",") {
                    return Err(Error::InvalidQuery("invalid index columns".into()));
                }
                cursor += 1;
            }
        }
        if names.is_empty() {
            return Err(Error::InvalidQuery("index columns required".into()));
        }
        json!(names)
    };
    let mut analyzer = "LOG_ANALYZER".to_owned();
    let mut options = "{}".to_owned();
    let mut options_present = false;
    if has_options {
        i = close + 2;
        if !is(i, "(") {
            return Err(Error::InvalidQuery("invalid index options".into()));
        }
        i += 1;
        let mut seen = std::collections::HashSet::new();
        while !is(i, ")") {
            let key = tokens
                .get(i)
                .ok_or_else(|| Error::InvalidQuery("invalid index options".into()))?
                .text
                .to_ascii_lowercase();
            i += 1;
            if !seen.insert(key.clone()) || !is(i, "=") {
                return Err(Error::InvalidQuery("invalid index options".into()));
            }
            i += 1;
            let token = tokens
                .get(i)
                .ok_or_else(|| Error::InvalidQuery("invalid index options".into()))?;
            if !token.quoted || !matches!(sql.as_bytes().get(token.start), Some(b'\'' | b'"')) {
                return Err(Error::InvalidQuery("index options must be literals".into()));
            }
            match key.as_str() {
                "analyzer" => analyzer = token.text.clone(),
                "analyzer_options" => {
                    options = token.text.clone();
                    options_present = true;
                }
                _ => return Err(Error::InvalidQuery("invalid index option".into())),
            }
            i += 1;
            if is(i, ",") {
                i += 1;
            } else if !is(i, ")") {
                return Err(Error::InvalidQuery("invalid index options".into()));
            }
        }
        i += 1;
        if i < tokens.len() && !(i + 1 == tokens.len() && is(i, ";")) {
            return Err(Error::InvalidQuery("invalid index options".into()));
        }
    }
    crate::text_search::validate_analyzer(&analyzer, &options)?;
    let db = engine.lock()?;
    let exists: bool=db.query_row("SELECT EXISTS(SELECT 1 FROM bq_search_index_options WHERE project=? AND dataset=? AND table_name=? AND index_name=?) OR EXISTS(SELECT 1 FROM duckdb_indexes() WHERE schema_name=? AND index_name=?)",params![p,d,t,name,googlesql::ns(p,d),format!("{name}:{t}")],|r|r.get(0))?;
    if exists {
        if conditional {
            return Ok(true);
        }
        return Err(Error::Conflict("search index already exists".into()));
    }
    db.execute("INSERT INTO bq_search_index_options VALUES (?,?,?,?,?)",params![p,d,t,name,json!({"columns":columns,"analyzer":analyzer,"analyzerOptions":if options_present {Some(options)} else {None}}).to_string()])?;
    Ok(true)
}
