use super::*;

use bigquerysql::ast::{Expr, StatementKind as K, StatementList};

fn text(sql: &str, span: bigquerysql::Span) -> &str {
    sql[span.start..span.end].trim()
}

fn names(items: &bigquerysql::ast::IdentifierList) -> Vec<String> {
    items.names.iter().map(|n| n.name.clone()).collect()
}

pub(super) fn validate_script(items: &StatementList, depth: usize) -> Result<()> {
    if depth >= 50 {
        return Err(Error::InvalidQuery("Script nesting limit exceeded".into()));
    }
    if items.len() > 10_000 {
        return Err(Error::InvalidQuery("Script is too large".into()));
    }
    let nested = |items: &StatementList| validate_script(items, depth + 1);
    for statement in items {
        match &statement.kind {
            K::If(s) => {
                nested(&s.then_list)?;
                if let Some(clauses) = &s.elseif_clauses {
                    for c in &clauses.clauses {
                        nested(&c.statements)?;
                    }
                }
                if let Some(body) = &s.else_list {
                    nested(body)?;
                }
            }
            K::Case(s) => {
                for c in &s.when_then.clauses {
                    nested(&c.statements)?;
                }
                if let Some(body) = &s.else_list {
                    nested(body)?;
                }
            }
            K::While(s) if s.label.is_none() => nested(&s.statements)?,
            K::Repeat(s) if s.label.is_none() => nested(&s.statements)?,
            K::ForIn(s) if s.label.is_none() => nested(&s.statements)?,
            K::BeginEndBlock(s) if s.label.is_none() => {
                nested(&s.statements)?;
                if let Some(h) = &s.handlers {
                    nested(&h.handler.statements)?;
                }
            }
            K::Break(s) if s.label.is_none() => {}
            K::Continue(s) if s.label.is_none() => {}
            K::While(_)
            | K::Repeat(_)
            | K::ForIn(_)
            | K::BeginEndBlock(_)
            | K::Break(_)
            | K::Continue(_) => {
                return Err(Error::InvalidQuery("Script labels are unsupported".into()));
            }
            _ => {}
        }
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
enum Flow {
    Normal,
    Break,
    Continue,
    Return,
}
struct Runner<'a> {
    engine: &'a Engine,
    source: &'a str,
    db: &'a Connection,
    project: &'a str,
    default: Option<&'a str>,
    config: &'a Value,
    variables: std::collections::HashMap<String, String>,
    scopes: Vec<Vec<String>>,
    steps: usize,
    cancellation: Option<&'a super::QueryCancellation>,
    transaction: bool,
    transaction_id: Option<String>,
    jobs: std::collections::VecDeque<Value>,
    jobs_bytes: usize,
    next_id: u64,
    script_id: u64,
    cleanup_ids: Vec<String>,
    output: Option<QueryResult>,
    call_depth: usize,
}
type TempTableMapping = Vec<(String, String, bool)>;

pub(super) fn cte_scopes(tokens: &[lex::Token], depths: &[usize]) -> Vec<(String, usize, usize)> {
    let mut ctes = Vec::new();
    for (start, token) in tokens.iter().enumerate() {
        if token.quoted || !token.text.eq_ignore_ascii_case("WITH") {
            continue;
        }
        let level = depths[start];
        let end = (start + 1..tokens.len())
            .find(|&i| {
                depths[i] < level
                    || (depths[i] == level && !tokens[i].quoted && tokens[i].text == ";")
            })
            .unwrap_or(tokens.len());
        let mut cursor = start + 1;
        let recursive = tokens.get(cursor).is_some_and(|t| t.keyword("RECURSIVE"));
        if recursive {
            cursor += 1;
        }
        while cursor < end {
            let name = &tokens[cursor];
            if !name.quoted
                && !name
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            {
                break;
            }
            cursor += 1;
            if cursor < end && !tokens[cursor].quoted && tokens[cursor].text == "(" {
                cursor += 1;
                while cursor < end && !(tokens[cursor].text == ")" && depths[cursor] == level) {
                    cursor += 1;
                }
                cursor += 1;
            }
            if cursor + 1 >= end
                || tokens[cursor].quoted
                || !tokens[cursor].text.eq_ignore_ascii_case("AS")
                || tokens[cursor + 1].text != "("
            {
                break;
            }
            cursor += 2;
            while cursor < end && !(tokens[cursor].text == ")" && depths[cursor] == level) {
                cursor += 1;
            }
            if cursor >= end {
                break;
            }
            let visible = if recursive { start } else { cursor + 1 };
            ctes.push((name.text.to_ascii_lowercase(), visible, end));
            cursor += 1;
            if cursor >= end || tokens[cursor].quoted || tokens[cursor].text != "," {
                break;
            }
            cursor += 1;
        }
    }
    ctes
}

fn relation_has_alias(
    tokens: &[lex::Token],
    depths: &[usize],
    start: usize,
    end: usize,
    level: usize,
    name: &str,
) -> bool {
    for i in start..end {
        if depths[i] != level
            || tokens[i].quoted
            || !["FROM", "JOIN"]
                .iter()
                .any(|word| tokens[i].text.eq_ignore_ascii_case(word))
        {
            continue;
        }
        let mut j = i + 1;
        let mut base = None;
        if tokens.get(j).is_some_and(|t| t.text == "(") {
            j += 1;
            while j < end && !(tokens[j].text == ")" && depths[j] == level) {
                j += 1;
            }
            j += 1;
        } else if let Some(token) = tokens.get(j) {
            base = token.text.rsplit('.').next();
            j += 1;
            if tokens.get(j).is_some_and(|t| t.text == "(") {
                j += 1;
                while j < end && !(tokens[j].text == ")" && depths[j] == level) {
                    j += 1;
                }
                j += 1;
                base = None;
            } else {
                while j + 1 < end && tokens[j].text == "." {
                    base = Some(tokens[j + 1].text.as_str());
                    j += 2;
                }
            }
        }
        if tokens.get(j).is_some_and(|t| t.keyword("AS")) {
            j += 1;
        }
        let alias = tokens
            .get(j)
            .filter(|t| {
                t.quoted
                    || ![
                        "WHERE", "JOIN", "CROSS", "LEFT", "RIGHT", "FULL", "INNER", "ON", "GROUP",
                        "ORDER", "LIMIT", "HAVING", "QUALIFY", "UNION", ",", ")", ";",
                    ]
                    .iter()
                    .any(|word| t.text.eq_ignore_ascii_case(word))
            })
            .map(|t| t.text.as_str())
            .or(base);
        if alias.is_some_and(|alias| alias.eq_ignore_ascii_case(name)) {
            return true;
        }
    }
    false
}

fn temp_struct_update(db: &duckdb::Connection, sql: &str) -> Result<Option<String>> {
    let tokens = lex::tokens(sql, false);
    if tokens.len() < 7 || !tokens[0].text.eq_ignore_ascii_case("UPDATE") {
        return Ok(None);
    }
    let Some(set) = tokens.iter().position(|t| t.keyword("SET")) else {
        return Ok(None);
    };
    if tokens
        .get(set + 2)
        .is_none_or(|t| t.quoted || t.text != ".")
        || tokens
            .get(set + 4)
            .is_none_or(|t| t.quoted || t.text != "=")
    {
        return Ok(None);
    }
    let target = if tokens.get(2).is_some_and(|t| !t.quoted && t.text == ".") {
        if tokens[1].text.eq_ignore_ascii_case("temp")
            && tokens
                .get(3)
                .is_some_and(|t| t.text.eq_ignore_ascii_case("main"))
            && tokens.get(4).is_some_and(|t| !t.quoted && t.text == ".")
        {
            &tokens[5]
        } else {
            return Ok(None);
        }
    } else {
        &tokens[1]
    };
    let temporary: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM duckdb_tables() WHERE temporary AND lower(table_name)=lower(?))",
        [&target.text], |row| row.get(0),
    )?;
    if !temporary {
        return Ok(None);
    }
    let mut depth = 0usize;
    let mut end = tokens.len();
    for (index, token) in tokens.iter().enumerate().skip(set + 5) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            "," if depth == 0 => return Ok(None),
            ";" if depth == 0 => {
                end = index;
                break;
            }
            word if depth == 0 && word.eq_ignore_ascii_case("WHERE") => {
                end = index;
                break;
            }
            _ => {}
        }
    }
    let end_byte = tokens.get(end).map_or(sql.len(), |t| t.start);
    let value = sql[tokens[set + 4].end..end_byte].trim();
    if value.is_empty() {
        return Ok(None);
    }
    let root = googlesql::ident(&tokens[set + 1].text);
    let field = googlesql::ident(&tokens[set + 3].text);
    let field_literal = tokens[set + 3].text.replace('\'', "''");
    Ok(Some(format!(
        "{} {root}=CASE WHEN typeof(struct_extract({root}, '{field_literal}')) IS NULL THEN NULL WHEN {root} IS NULL THEN NULL ELSE struct_update({root}, {field}:=({value})) END {}",
        &sql[..tokens[set].end],
        &sql[end_byte..]
    )))
}

fn temp_array_types(sql: &str) -> String {
    fn rewrite(chars: &[char], depth: usize) -> String {
        if depth > 64 {
            return chars.iter().collect();
        }
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            if matches!(chars[i], '\'' | '"' | '`') {
                let quote = chars[i];
                out.push(quote);
                i += 1;
                while i < chars.len() {
                    let c = chars[i];
                    out.push(c);
                    i += 1;
                    if c == quote {
                        if chars.get(i) == Some(&quote) {
                            out.push(quote);
                            i += 1;
                        } else {
                            break;
                        }
                    }
                }
            } else if (i == 0 || !chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_')
                && chars
                    .get(i..i + 5)
                    .is_some_and(|v| v.iter().map(|c| c.to_ascii_uppercase()).eq("ARRAY".chars()))
            {
                let mut open = i + 5;
                while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                    open += 1;
                }
                if chars.get(open) != Some(&'<') {
                    out.push(chars[i]);
                    i += 1;
                    continue;
                }
                let mut depth = 1usize;
                let mut end = open + 1;
                while end < chars.len() && depth > 0 {
                    if chars[end] == '<' {
                        depth += 1;
                    }
                    if chars[end] == '>' {
                        depth -= 1;
                    }
                    end += 1;
                }
                if depth != 0 {
                    out.push(chars[i]);
                    i += 1;
                    continue;
                }
                out.push_str(&rewrite(&chars[open + 1..end - 1], depth + 1));
                out.push_str("[]");
                i = end;
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        out
    }
    let tokens = lex::tokens(sql, false);
    if !tokens.get(4).is_some_and(|t| !t.quoted && t.text == "(") {
        return sql.to_owned();
    }
    let mut depth = 0usize;
    for token in tokens.iter().skip(4) {
        if !token.quoted && token.text == "(" {
            depth += 1;
        }
        if !token.quoted && token.text == ")" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                let start = tokens[4].end;
                let body: Vec<char> = sql[start..token.start].chars().collect();
                return format!(
                    "{}{}{}",
                    &sql[..start],
                    rewrite(&body, 0),
                    &sql[token.start..]
                );
            }
        }
    }
    sql.to_owned()
}

impl Runner<'_> {
    fn record_sql_job(&mut self, sql: &str, start: i64) {
        let size = if sql.len() <= 64 * 1024 { sql.len() } else { 0 };
        while self.jobs.len() >= 512 || self.jobs_bytes.saturating_add(size) > 1024 * 1024 {
            if let Some(old) = self.jobs.pop_front() {
                self.jobs_bytes = self
                    .jobs_bytes
                    .saturating_sub(old["query"].as_str().map_or(0, str::len));
            } else {
                break;
            }
        }
        let mut job = json!({"statementType":googlesql::first_keyword(sql).to_ascii_uppercase(), "startTime":start.to_string(), "endTime":chrono::Utc::now().timestamp_millis().to_string()});
        if size > 0 {
            job["query"] = json!(sql);
            self.jobs_bytes += size;
        }
        if let Some(id) = &self.transaction_id {
            job["transactionId"] = json!(id);
        }
        self.jobs.push_back(job);
    }
    fn unique(&mut self) -> String {
        self.next_id += 1;
        format!("__bq_script_{}_{}", self.script_id, self.next_id)
    }
    fn mark_temp_tables(&self, sql: &str) -> Result<(String, TempTableMapping)> {
        if self.default.is_none()
            && !sql
                .as_bytes()
                .windows(8)
                .any(|word| word.eq_ignore_ascii_case(b"_SESSION"))
        {
            return Ok((sql.to_owned(), Vec::new()));
        }
        let tokens = lex::tokens(sql, true);
        let depths = lex::depths(&tokens);
        let relation = |i: usize| {
            !tokens[i].text.eq_ignore_ascii_case("FROM")
                || (0..i)
                    .rev()
                    .take_while(|&j| depths[j] >= depths[i])
                    .any(|j| {
                        depths[j] == depths[i]
                            && !tokens[j].quoted
                            && ["SELECT", "UPDATE", "DELETE", "MERGE"]
                                .iter()
                                .any(|w| tokens[j].text.eq_ignore_ascii_case(w))
                    })
        };
        if !tokens.iter().enumerate().any(|(i, t)| {
            !t.quoted
                && relation(i)
                && ["FROM", "JOIN", "INTO", "UPDATE", "TABLE", "MERGE"]
                    .iter()
                    .any(|w| t.text.eq_ignore_ascii_case(w))
                && tokens.get(i + 1).is_some_and(|next| {
                    next.quoted
                        || next
                            .text
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                })
        }) {
            return Ok((sql.to_owned(), Vec::new()));
        }
        let mut stmt = self
            .db
            .prepare("SELECT table_name FROM duckdb_tables() WHERE temporary")?;
        let mut rows = stmt.query([])?;
        let mut tables = std::collections::HashSet::new();
        while let Some(row) = rows.next()? {
            tables.insert(row.get::<_, String>(0)?.to_ascii_lowercase());
        }
        let ctes = cte_scopes(&tokens, &depths);
        let is_create = tokens.first().is_some_and(|t| t.keyword("CREATE"))
            && tokens.get(1).is_some_and(|t| {
                !t.quoted
                    && ["TEMP", "TEMPORARY"]
                        .iter()
                        .any(|w| t.text.eq_ignore_ascii_case(w))
            })
            && tokens.get(2).is_some_and(|t| t.keyword("TABLE"));
        let mut replacements = Vec::new();
        let mut mapping = Vec::new();
        for (i, keyword) in tokens.iter().enumerate() {
            if keyword.quoted
                || !relation(i)
                || !["FROM", "JOIN", "INTO", "UPDATE", "TABLE", "MERGE"]
                    .iter()
                    .any(|w| keyword.text.eq_ignore_ascii_case(w))
            {
                continue;
            }
            let mut index = i + 1;
            if is_create
                && i == 2
                && tokens.get(index).is_some_and(|t| t.keyword("IF"))
                && tokens.get(index + 1).is_some_and(|t| t.keyword("NOT"))
                && tokens.get(index + 2).is_some_and(|t| t.keyword("EXISTS"))
            {
                index += 3;
            }
            if keyword.keyword("TABLE")
                && tokens
                    .first()
                    .is_some_and(|t| t.keyword("ALTER") || t.keyword("DROP"))
                && tokens.get(index).is_some_and(|t| t.keyword("IF"))
                && tokens.get(index + 1).is_some_and(|t| t.keyword("EXISTS"))
            {
                index += 2;
            }
            if keyword.text.eq_ignore_ascii_case("MERGE")
                && tokens.get(index).is_some_and(|t| t.keyword("INTO"))
            {
                continue;
            }
            let session = tokens.get(index).is_some_and(|t| t.keyword("_SESSION"))
                && tokens
                    .get(index + 1)
                    .is_some_and(|t| !t.quoted && t.text == ".");
            if session {
                index += 2;
            }
            let Some(target) = tokens.get(index) else {
                continue;
            };
            let create_target = is_create && i == 2;
            if tokens
                .get(index + 1)
                .is_some_and(|t| !t.quoted && (t.text == "." || t.text == "(" && !create_target))
            {
                continue;
            }
            let key = target.text.to_ascii_lowercase();
            if (!create_target && !tables.contains(&key))
                || (!session
                    && !create_target
                    && ctes
                        .iter()
                        .any(|(name, start, end)| name == &key && *start <= index && index < *end))
            {
                continue;
            }
            let mut marker = format!("__bq_temp_ref_{}_{}", self.script_id, mapping.len());
            while sql.to_ascii_lowercase().contains(&marker) {
                marker.push('_');
            }
            replacements.push((target.start, target.end, marker.clone()));
            mapping.push((marker, target.text.clone(), session));
        }
        let mut marked = sql.to_owned();
        for (start, end, marker) in replacements.into_iter().rev() {
            marked.replace_range(start..end, &marker);
        }
        Ok((marked, mapping))
    }
    fn bind_marked(
        &self,
        sql: &str,
        config: &Value,
        inspect_columns: bool,
    ) -> Result<(String, Vec<duckdb::types::Value>)> {
        let (marked, mapping) = self.mark_temp_tables(sql)?;
        let source = self.rewrite_inner(&marked, inspect_columns)?;
        let project = config["defaultDataset"]["projectId"]
            .as_str()
            .unwrap_or(self.project);
        let frontend::QueryPreparation {
            sql: mut native,
            values,
            ..
        } = (frontend::Binder {
            engine: self.engine,
            db: Some(self.db),
            project,
            dataset: self.default,
            config,
        })
        .prepare(&source, true)?;
        for (marker, name, session) in mapping {
            let name = if session {
                format!("temp.main.{}", googlesql::ident(&name))
            } else {
                googlesql::ident(&name)
            };
            let translated = self.default.map_or_else(
                || googlesql::ident(&marker),
                |default| googlesql::tbl(project, default, &marker),
            );
            native = native.replace(&translated, &name);
        }
        Ok((native, values))
    }
    fn source_columns(
        &self,
        prefix: &str,
        source: &str,
    ) -> Result<std::collections::HashSet<String>> {
        let query = format!("{prefix} SELECT * FROM {source}");
        let invalid_scope = || Error::InvalidQuery("Cannot resolve script variable scope".into());
        let (native, values) = self
            .bind_marked(&query, self.config, false)
            .map_err(|_| invalid_scope())?;
        let mut stmt = self
            .db
            .prepare(&format!("DESCRIBE {native}"))
            .map_err(|_| invalid_scope())?;
        let mut rows = stmt
            .query(duckdb::params_from_iter(values.iter()))
            .map_err(|_| invalid_scope())?;
        let mut columns = std::collections::HashSet::new();
        while let Some(row) = rows.next().map_err(|_| invalid_scope())? {
            columns.insert(
                row.get::<_, String>(0)
                    .map_err(|_| invalid_scope())?
                    .to_ascii_lowercase(),
            );
        }
        Ok(columns)
    }
    fn rewrite_inner(&self, sql: &str, inspect_columns: bool) -> Result<String> {
        let tokens = lex::tokens(sql, true);
        let depths = lex::depths(&tokens);
        let declaration = if tokens.first().is_some_and(|t| t.keyword("CREATE"))
            && tokens.get(1).is_some_and(|t| {
                !t.quoted
                    && ["TEMP", "TEMPORARY"]
                        .iter()
                        .any(|w| t.text.eq_ignore_ascii_case(w))
            })
            && tokens.get(2).is_some_and(|t| t.keyword("TABLE"))
            && tokens.get(4).is_some_and(|t| !t.quoted && t.text == "(")
        {
            (5..tokens.len())
                .find(|&i| !tokens[i].quoted && tokens[i].text == ")" && depths[i] == depths[4])
                .map(|end| (4, end))
        } else {
            None
        };
        let insert_columns = if tokens.first().is_some_and(|t| t.keyword("INSERT"))
            && tokens.get(1).is_some_and(|t| t.keyword("INTO"))
            && tokens.get(3).is_some_and(|t| !t.quoted && t.text == "(")
        {
            (4..tokens.len())
                .find(|&i| !tokens[i].quoted && tokens[i].text == ")" && depths[i] == depths[3])
                .map(|end| (3, end))
        } else {
            None
        };
        let mut scopes = Vec::new();
        if inspect_columns && !self.variables.is_empty() {
            if tokens.first().is_some_and(|t| t.keyword("UPDATE"))
                && let Some(set) = tokens.iter().position(|t| t.keyword("SET"))
                && tokens[set + 1..]
                    .iter()
                    .any(|t| !t.quoted && self.variables.contains_key(&t.text.to_ascii_lowercase()))
            {
                let source = &sql[tokens[0].end..tokens[set].start];
                scopes.push((0, tokens.len(), 0, self.source_columns("", source)?));
            }
            if tokens.first().is_some_and(|t| t.keyword("DELETE"))
                && tokens.get(1).is_some_and(|t| t.keyword("FROM"))
                && let Some(where_index) = tokens.iter().position(|t| t.keyword("WHERE"))
                && tokens[where_index + 1..]
                    .iter()
                    .any(|t| !t.quoted && self.variables.contains_key(&t.text.to_ascii_lowercase()))
            {
                let source = &sql[tokens[1].end..tokens[where_index].start];
                scopes.push((0, tokens.len(), 0, self.source_columns("", source)?));
            }
            for (start, token) in tokens.iter().enumerate() {
                if token.quoted || !token.text.eq_ignore_ascii_case("SELECT") {
                    continue;
                }
                let level = depths[start];
                let end = (start + 1..tokens.len())
                    .find(|&i| {
                        depths[i] < level
                            || (depths[i] == level
                                && !tokens[i].quoted
                                && ["UNION", "EXCEPT", "INTERSECT"]
                                    .iter()
                                    .any(|w| tokens[i].text.eq_ignore_ascii_case(w)))
                    })
                    .unwrap_or(tokens.len());
                let from = (start + 1..end).find(|&i| {
                    depths[i] == level
                        && !tokens[i].quoted
                        && tokens[i].text.eq_ignore_ascii_case("FROM")
                });
                let mut columns = std::collections::HashSet::new();
                if let Some(from) = from {
                    let source_end = (from + 1..end)
                        .find(|&i| {
                            depths[i] == level
                                && !tokens[i].quoted
                                && [
                                    "WHERE", "GROUP", "HAVING", "QUALIFY", "WINDOW", "ORDER",
                                    "LIMIT",
                                ]
                                .iter()
                                .any(|w| tokens[i].text.eq_ignore_ascii_case(w))
                        })
                        .unwrap_or(end);
                    let candidate = (start + 1..from).chain(source_end..end).any(|i| {
                        let t = &tokens[i];
                        !t.quoted
                            && self.variables.contains_key(&t.text.to_ascii_lowercase())
                            && !tokens.get(i.wrapping_sub(1)).is_some_and(|p| {
                                !p.quoted
                                    && (p.text == "."
                                        || p.text == "@"
                                        || p.text.eq_ignore_ascii_case("AS"))
                            })
                            && !tokens.get(i + 1).is_some_and(|n| n.text == "(")
                            && !(tokens.get(i + 1).is_some_and(|n| n.text == ".")
                                && relation_has_alias(&tokens, &depths, start, end, level, &t.text))
                    });
                    if candidate {
                        let end_byte = tokens.get(source_end).map_or(sql.len(), |t| t.start);
                        let source = &sql[tokens[from].end..end_byte];
                        let with = (0..start)
                            .rev()
                            .take_while(|&i| depths[i] >= level)
                            .find(|&i| {
                                depths[i] == level
                                    && (tokens[i].keyword("WITH") || tokens[i].keyword("SELECT"))
                            })
                            .filter(|&i| tokens[i].keyword("WITH"));
                        let prefix = with.map_or("", |i| &sql[tokens[i].start..token.start]);
                        columns = self.source_columns(prefix, source)?;
                    }
                }
                scopes.push((start, end, level, columns));
            }
        }
        let mut unnests = Vec::new();
        for (i, token) in tokens.iter().enumerate() {
            if token.quoted
                || !token.text.eq_ignore_ascii_case("UNNEST")
                || !tokens.get(i + 1).is_some_and(|t| t.text == "(")
            {
                continue;
            }
            let mut depth = 0usize;
            for (end, item) in tokens.iter().enumerate().skip(i + 1) {
                if !item.quoted && item.text == "(" {
                    depth += 1;
                }
                if !item.quoted && item.text == ")" {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let mut alias = end + 1;
                        if tokens.get(alias).is_some_and(|t| t.keyword("AS")) {
                            alias += 1;
                        }
                        if let Some(alias) = tokens.get(alias).filter(|t| {
                            !t.quoted
                                && t.text
                                    .chars()
                                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                        }) {
                            let owner = scopes
                                .iter()
                                .filter(|(start, end, _, _)| *start <= i && i < *end)
                                .max_by_key(|(start, _, level, _)| (*level, *start))
                                .map(|(start, _, _, _)| *start);
                            unnests.push((
                                i,
                                end,
                                alias.start,
                                alias.text.to_ascii_lowercase(),
                                owner,
                            ));
                        }
                        break;
                    }
                }
            }
        }
        let mut output = sql.to_owned();
        let mut replacements = Vec::new();
        for (i, token) in tokens.iter().enumerate() {
            if token.keyword("_SESSION") && tokens.get(i + 1).is_some_and(|t| t.text == ".") {
                replacements.push((token.start, tokens[i + 1].end, String::new()));
                continue;
            }
            if declaration.is_some_and(|(start, end)| start < i && i < end)
                || insert_columns.is_some_and(|(start, end)| start < i && i < end)
                || unnests
                    .iter()
                    .any(|(_, _, alias, _, _)| *alias == token.start)
            {
                continue;
            }
            let previous = tokens.get(i.wrapping_sub(1));
            let next = tokens.get(i + 1);
            let implicit_alias = previous.is_some_and(|p| {
                token.start > p.end
                    && (p.quoted
                        || p.text
                            .chars()
                            .last()
                            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == ')'))
                    && ![
                        "SELECT", "DISTINCT", "ALL", "THEN", "ELSE", "WHEN", "BY", "AND", "OR",
                        "NOT", "IS", "FROM", "OFFSET", "LIMIT", "INTERVAL",
                    ]
                    .iter()
                    .any(|w| p.text.eq_ignore_ascii_case(w))
            }) && next.is_none_or(|n| {
                !n.quoted
                    && [",", ")", ";", "FROM"]
                        .iter()
                        .any(|w| n.text.eq_ignore_ascii_case(w))
            });
            let relation_from = previous.is_some_and(|t| t.keyword("FROM"))
                && (i >= 2 && tokens[i - 2].text.eq_ignore_ascii_case("DELETE")
                    || (0..i.saturating_sub(1))
                        .rev()
                        .take_while(|&j| depths[j] >= depths[i])
                        .any(|j| {
                            depths[j] == depths[i]
                                && !tokens[j].quoted
                                && tokens[j].text.eq_ignore_ascii_case("SELECT")
                        }));
            if token.quoted
                || implicit_alias
                || relation_from
                || previous.is_some_and(|t| {
                    !t.quoted
                        && ["AS", "JOIN", "INTO", "UPDATE", "TABLE"]
                            .iter()
                            .any(|word| t.text.eq_ignore_ascii_case(word))
                })
                || tokens.get(i.wrapping_sub(1)).is_some_and(|t| t.text == ".")
                || tokens.get(i.wrapping_sub(1)).is_some_and(|t| t.text == "@")
                || tokens.get(i + 1).is_some_and(|t| t.text == "(")
            {
                continue;
            }
            let scope = scopes
                .iter()
                .filter(|(start, end, _, _)| *start <= i && i < *end)
                .max_by_key(|(start, _, level, _)| (*level, *start));
            let key = token.text.to_ascii_lowercase();
            if next.is_some_and(|n| n.text == ".")
                && scope.is_some_and(|(start, end, level, _)| {
                    relation_has_alias(&tokens, &depths, *start, *end, *level, &key)
                })
            {
                continue;
            }
            let in_own_unnest = unnests.iter().any(|(start, end, _, alias, owner)| {
                *start < i
                    && i < *end
                    && alias == &key
                    && scope.is_some_and(|s| Some(s.0) == *owner)
            });
            let column = !in_own_unnest
                && scope.is_some_and(|(start, _, _, columns)| {
                    columns.contains(&key)
                        || unnests
                            .iter()
                            .any(|(_, _, _, alias, owner)| alias == &key && *owner == Some(*start))
                });
            if !column && let Some(name) = self.variables.get(&token.text.to_ascii_lowercase()) {
                let alias = previous.is_some_and(|p| p.keyword("SELECT"))
                    && next.is_none_or(|n| n.keyword("FROM") || n.keyword(";"));
                replacements.push((
                    token.start,
                    token.end,
                    format!(
                        "getvariable('{}'){}",
                        name.replace('\'', "''"),
                        if alias {
                            format!(" AS `{}`", token.text)
                        } else {
                            String::new()
                        }
                    ),
                ));
            }
        }
        for (start, end, value) in replacements.into_iter().rev() {
            output.replace_range(start..end, &value);
        }
        Ok(output)
    }
    fn bind(&self, sql: &str, config: &Value) -> Result<(String, Vec<duckdb::types::Value>)> {
        let (sql, values) = self.bind_marked(sql, config, true)?;
        Ok((wildcard::expand(self.db, sql)?, values))
    }
    fn execute_query(&self, sql: &str, config: &Value) -> Result<QueryResult> {
        self.execute_query_inner(sql, config, true)
    }
    fn execute_query_inner(
        &self,
        source: &str,
        config: &Value,
        rewrite: bool,
    ) -> Result<QueryResult> {
        let (sql, values) = if rewrite {
            self.bind(source, config)?
        } else {
            let frontend::QueryPreparation { sql, values, .. } = (frontend::Binder {
                engine: self.engine,
                db: Some(self.db),
                project: self.project,
                dataset: self.default,
                config,
            })
            .prepare(source, true)?;
            (wildcard::expand(self.db, sql)?, values)
        };
        let retry;
        let mut stmt = match self.db.prepare(&sql) {
            Ok(stmt) => stmt,
            Err(error) if lex::correlated_binding_error(&error.to_string()) => {
                retry = lex::retry_correlated_binding(&sql).ok_or_else(|| {
                    diagnostics::query(error, Some(source), self.project, self.default, "US")
                })?;
                self.db.prepare(&retry).map_err(|error| {
                    diagnostics::query(error, Some(source), self.project, self.default, "US")
                })?
            }
            Err(error) => {
                return Err(diagnostics::query(
                    error,
                    Some(source),
                    self.project,
                    self.default,
                    "US",
                ));
            }
        };
        let logical_types: Vec<_> = (0..stmt.column_count())
            .map(|index| stmt.column_logical_type(index))
            .collect();
        let stream = stmt
            .stream_arrow(duckdb::params_from_iter(values.iter()))
            .map_err(|e| diagnostics::query(e, Some(source), self.project, self.default, "US"))?;
        let original = stream.get_schema();
        let names = result_names::names(&original, source);
        let fields = original
            .fields()
            .iter()
            .zip(names)
            .enumerate()
            .map(|(index, (field, name))| {
                logical_types
                    .get(index)
                    .map_or_else(
                        || field.as_ref().clone(),
                        |typ| json_schema::annotate(field, typ),
                    )
                    .with_name(name)
            })
            .collect::<Vec<_>>();
        let renamed = std::sync::Arc::new(arrow_schema::Schema::new_with_metadata(
            fields,
            original.metadata().clone(),
        ));
        let schema = schema_from_arrow(&renamed);
        let mut rows = Vec::new();
        let mut bytes = 0usize;
        for batch in stream {
            let batch = batch?;
            let columns = batch
                .columns()
                .iter()
                .zip(renamed.fields())
                .map(|(array, field)| {
                    if array.data_type() == field.data_type() {
                        Ok(array.clone())
                    } else {
                        json_schema::retype(array, field.data_type())
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            let batch = arrow_array::RecordBatch::try_new(renamed.clone(), columns)
                .map_err(|e| Error::Internal(e.to_string()))?;
            let data = encode_json_rows(&batch)?;
            bytes = bytes.saturating_add(data.len());
            if bytes > 10 * 1024 * 1024 {
                return Err(Error::Invalid("query result exceeds 10 MiB".into()));
            }
            rows.extend(
                serde_json::from_slice::<Vec<Value>>(&data)
                    .map_err(|e| Error::Internal(e.to_string()))?,
            );
        }
        Ok(QueryResult {
            schema,
            total_rows: rows.len() as u64,
            rows,
            dml_affected_rows: None,
            script_jobs: Vec::new(),
        })
    }
    fn temporary_query(
        &mut self,
        expressions: &[String],
        casts: &[Option<String>],
    ) -> Result<String> {
        let name = self.unique();
        let fields = expressions
            .iter()
            .zip(casts)
            .enumerate()
            .map(|(i, (value, typ))| match typ {
                Some(typ) => format!("CAST(({value}) AS {typ}) AS v{i}"),
                None => format!("({value}) AS v{i}"),
            })
            .collect::<Vec<_>>()
            .join(",");
        let (query, values) = self.bind(&format!("SELECT {fields}"), self.config)?;
        self.db.execute(
            &format!("CREATE TEMP TABLE {} AS {query}", googlesql::ident(&name)),
            duckdb::params_from_iter(values.iter()),
        )?;
        Ok(name)
    }
    fn declare(
        &mut self,
        names: &[String],
        typ: &Option<String>,
        default: &Option<String>,
    ) -> Result<()> {
        for name in names {
            if self.variables.contains_key(&name.to_ascii_lowercase()) {
                return Err(Error::InvalidQuery("Variable already declared".into()));
            }
        }
        let expression = default.clone().unwrap_or_else(|| "NULL".into());
        let temp = self.temporary_query(&[expression], std::slice::from_ref(typ))?;
        let result = (|| -> Result<()> {
            for name in names {
                let id = self.unique();
                self.db.execute_batch(&format!(
                    "SET VARIABLE {} = (SELECT v0 FROM {})",
                    googlesql::ident(&id),
                    googlesql::ident(&temp)
                ))?;
                self.cleanup_ids.push(id.clone());
                self.variables.insert(name.to_ascii_lowercase(), id);
                self.scopes
                    .last_mut()
                    .unwrap()
                    .push(name.to_ascii_lowercase());
            }
            Ok(())
        })();
        self.db
            .execute_batch(&format!("DROP TABLE {}", googlesql::ident(&temp)))?;
        result
    }
    fn assign(&mut self, names: &[String], values: &[String]) -> Result<()> {
        let mut ids = Vec::new();
        let mut types = Vec::new();
        for name in names {
            let id = self
                .variables
                .get(&name.to_ascii_lowercase())
                .ok_or_else(|| Error::InvalidQuery("Undeclared variable".into()))?
                .clone();
            let typ: String = self.db.query_row(
                &format!("SELECT typeof(getvariable('{}'))", id.replace('\'', "''")),
                [],
                |row| row.get(0),
            )?;
            ids.push(id);
            types.push(Some(typ));
        }
        let temp = self.temporary_query(values, &types)?;
        let result = (|| -> Result<()> {
            for (index, id) in ids.iter().enumerate() {
                self.db.execute_batch(&format!(
                    "SET VARIABLE {} = (SELECT v{index} FROM {})",
                    googlesql::ident(id),
                    googlesql::ident(&temp)
                ))?;
            }
            Ok(())
        })();
        self.db
            .execute_batch(&format!("DROP TABLE {}", googlesql::ident(&temp)))?;
        result
    }
    fn boolean(&self, expression: &str) -> Result<bool> {
        let (query, values) = self.bind(&format!("SELECT ({expression})"), self.config)?;
        Ok(self
            .db
            .query_row(&query, duckdb::params_from_iter(values.iter()), |row| {
                row.get::<_, Option<bool>>(0)
            })?
            .unwrap_or(false))
    }
    fn string(&self, expression: &str) -> Result<String> {
        let (query, values) = self.bind(&format!("SELECT ({expression})"), self.config)?;
        self.db
            .query_row(&query, duckdb::params_from_iter(values.iter()), |row| {
                row.get(0)
            })
            .map_err(Into::into)
    }
    fn routine_name(
        &self,
        name: &bigquerysql::ast::PathExpression,
    ) -> Result<(String, String, String)> {
        let sql = name.to_sql();
        let tokens = lex::tokens(&sql, true);
        let ((p, d, n), end) = lex::table_reference(&tokens, 0, self.project, self.default)
            .ok_or_else(|| Error::InvalidQuery("Expected a qualified routine name".into()))?;
        if end != tokens.len() {
            return Err(Error::InvalidQuery("Invalid routine name".into()));
        }
        Ok((p.into(), d.into(), n.into()))
    }
    fn create_procedure(
        &self,
        procedure: &bigquerysql::ast::CreateProcedureStatement,
    ) -> Result<()> {
        use bigquerysql::ast::{CreateScope, FunctionParameterType, ProcedureParameterMode};
        if self.transaction {
            return Err(Error::InvalidQuery(
                "Persistent DDL in transactions is unsupported".into(),
            ));
        }
        if procedure.scope != CreateScope::Default
            || procedure.options.is_some()
            || procedure.connection.is_some()
            || procedure.language.is_some()
        {
            return Err(Error::InvalidQuery(
                "Unsupported procedure definition".into(),
            ));
        }
        let body = procedure
            .body
            .as_ref()
            .ok_or_else(|| Error::InvalidQuery("Missing procedure body".into()))?;
        let (p, d, name) = self.routine_name(&procedure.name)?;
        let arguments = procedure.parameters.parameters.iter().map(|arg| {
            let name = arg.name.as_ref().ok_or_else(|| Error::InvalidQuery("Missing parameter name".into()))?;
            if arg.default_value.is_some() || arg.alias.is_some() || arg.is_not_aggregate { return Err(Error::InvalidQuery("Unsupported procedure parameter".into())); }
            let FunctionParameterType::Simple(typ) = &arg.ty else { return Err(Error::InvalidQuery("Unsupported parameter type".into())); };
            let mode = match arg.mode { ProcedureParameterMode::NotSet | ProcedureParameterMode::In => "IN", ProcedureParameterMode::Out => "OUT", ProcedureParameterMode::InOut => "INOUT" };
            Ok(json!({"name":name.name,"mode":mode,"dataType":crate::procedure::data_type(typ)?}))
        }).collect::<Result<Vec<_>>>()?;
        let value = json!({"routineReference":{"routineId":name},"routineType":"PROCEDURE","language":"SQL","arguments":arguments,"definitionBody":text(self.source, body.span)});
        match self.engine.create_routine(&p, &d, value.clone()) {
            Err(Error::Conflict(_)) if procedure.is_or_replace => {
                self.engine.update_routine(&p, &d, &name, value)?;
            }
            Err(Error::Conflict(_)) if procedure.is_if_not_exists => {}
            Err(error) => return Err(error),
            Ok(_) => {}
        }
        Ok(())
    }
    fn call_procedure(&mut self, call: &bigquerysql::ast::CallStatement) -> Result<()> {
        use bigquerysql::ast::TvfArgumentValue;
        if self.call_depth >= 50 {
            return Err(Error::InvalidQuery("Procedure call depth exceeded".into()));
        }
        let (p, d, name) = self.routine_name(&call.name)?;
        let resource = self.engine.get_routine(&p, &d, &name)?;
        if resource["routineType"] != "PROCEDURE" {
            return Err(Error::InvalidQuery("Routine is not a procedure".into()));
        }
        let args = resource["arguments"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if args.len() != call.args.len() {
            return Err(Error::InvalidQuery(
                "Procedure argument count mismatch".into(),
            ));
        }
        let mut expressions = Vec::new();
        let mut casts = Vec::new();
        let mut outputs = Vec::new();
        for (index, (parameter, argument)) in args.iter().zip(&call.args).enumerate() {
            let TvfArgumentValue::Expr(expression) = &argument.value else {
                return Err(Error::InvalidQuery("Invalid procedure argument".into()));
            };
            let value = text(self.source, expression.span());
            let mode = parameter["mode"].as_str().unwrap_or("IN");
            let parameter_type = crate::procedure::type_sql(&parameter["dataType"])?;
            if mode != "IN" {
                let tokens = lex::tokens(value, true);
                if tokens.len() != 1 || (tokens[0].quoted && !value.starts_with('`')) {
                    return Err(Error::InvalidQuery(
                        "OUT argument must be a variable".into(),
                    ));
                }
                let id = self
                    .variables
                    .get(&tokens[0].text.to_ascii_lowercase())
                    .ok_or_else(|| Error::InvalidQuery("OUT argument must be a variable".into()))?;
                if outputs.iter().any(|(_, other, _)| other == id) {
                    return Err(Error::InvalidQuery("Duplicate OUT argument".into()));
                }
                let typ: String = self.db.query_row(
                    &format!("SELECT typeof(getvariable('{}'))", id.replace('\'', "''")),
                    [],
                    |row| row.get(0),
                )?;
                outputs.push((index, id.clone(), typ));
            }
            let (type_query, type_values) = self.bind(
                &format!("SELECT TYPEOF(({value})), TYPEOF(CAST(NULL AS {parameter_type}))"),
                self.config,
            )?;
            let (actual, expected): (String, String) = self.db.query_row(
                &type_query,
                duckdb::params_from_iter(type_values.iter()),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let widening = mode == "IN"
                && matches!(
                    (actual.as_str(), expected.as_str()),
                    ("INT64", "NUMERIC" | "BIGNUMERIC" | "FLOAT64")
                        | ("NUMERIC", "BIGNUMERIC" | "FLOAT64")
                        | ("BIGNUMERIC", "FLOAT64")
                );
            let untyped_null = mode == "IN"
                && matches!(lex::tokens(value, true).as_slice(), [t] if t.keyword("NULL"));
            if actual != expected && !widening && !untyped_null {
                return Err(Error::InvalidQuery(
                    "Procedure argument type mismatch".into(),
                ));
            }
            expressions.push(if mode == "OUT" {
                "NULL".into()
            } else {
                value.into()
            });
            casts.push(Some(parameter_type));
        }
        let values = if expressions.is_empty() {
            self.temporary_query(&["1".into()], &[None])?
        } else {
            self.temporary_query(&expressions, &casts)?
        };
        for (index, _, typ) in &outputs {
            let actual: String = self.db.query_row(
                &format!("SELECT typeof(v{index}) FROM {}", googlesql::ident(&values)),
                [],
                |row| row.get(0),
            )?;
            if actual != *typ {
                let _ = self
                    .db
                    .execute_batch(&format!("DROP TABLE {}", googlesql::ident(&values)));
                return Err(Error::InvalidQuery("OUT argument type mismatch".into()));
            }
        }
        let body = resource["definitionBody"]
            .as_str()
            .ok_or_else(|| Error::InvalidQuery("Missing procedure body".into()))?;
        let script = frontend::on_parser_stack(|| bigquerysql::parse_script(body))
            .map_err(|e| Error::InvalidQuery(e.to_string()))?;
        let mut procedure_config = self.config.clone();
        if procedure_config["defaultDataset"].is_object() {
            procedure_config["defaultDataset"]["projectId"] = json!(p);
        }
        let mut child = Runner {
            engine: self.engine,
            source: body,
            db: self.db,
            project: &p,
            default: self.default,
            config: &procedure_config,
            variables: Default::default(),
            scopes: Vec::new(),
            steps: self.steps,
            cancellation: self.cancellation,
            transaction: self.transaction,
            transaction_id: self.transaction_id.clone(),
            jobs: std::mem::take(&mut self.jobs),
            jobs_bytes: self.jobs_bytes,
            next_id: self.next_id,
            script_id: self.script_id,
            cleanup_ids: Vec::new(),
            output: None,
            call_depth: self.call_depth + 1,
        };
        let result = (|| -> Result<()> {
            for (index, arg) in args.iter().enumerate() {
                let id = child.unique();
                child.db.execute_batch(&format!(
                    "SET VARIABLE {} = (SELECT v{index} FROM {})",
                    googlesql::ident(&id),
                    googlesql::ident(&values)
                ))?;
                child.cleanup_ids.push(id.clone());
                child
                    .variables
                    .insert(arg["name"].as_str().unwrap().to_ascii_lowercase(), id);
            }
            if !matches!(
                frontend::on_parser_stack(|| child.scoped(&script.statements))?,
                Flow::Normal | Flow::Return
            ) {
                return Err(Error::InvalidQuery("Invalid procedure control flow".into()));
            }
            if !outputs.is_empty() {
                let fields = outputs
                    .iter()
                    .enumerate()
                    .map(|(i, (index, _, typ))| {
                        let id = &child.variables
                            [&args[*index]["name"].as_str().unwrap().to_ascii_lowercase()];
                        format!(
                            "CAST(getvariable('{}') AS {typ}) AS v{i}",
                            id.replace('\'', "''")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let stage = child.unique();
                child.db.execute_batch(&format!(
                    "CREATE TEMP TABLE {} AS SELECT {fields}",
                    googlesql::ident(&stage)
                ))?;
                let assigned = (|| -> Result<()> {
                    for (i, (_, id, _)) in outputs.iter().enumerate() {
                        child.db.execute_batch(&format!(
                            "SET VARIABLE {} = (SELECT v{i} FROM {})",
                            googlesql::ident(id),
                            googlesql::ident(&stage)
                        ))?;
                    }
                    Ok(())
                })();
                let cleanup = child
                    .db
                    .execute_batch(&format!("DROP TABLE {}", googlesql::ident(&stage)));
                assigned?;
                cleanup?;
            }
            Ok(())
        })();
        for id in &child.cleanup_ids {
            let _ = child
                .db
                .execute_batch(&format!("RESET VARIABLE {}", googlesql::ident(id)));
        }
        let _ = self
            .db
            .execute_batch(&format!("DROP TABLE {}", googlesql::ident(&values)));
        self.steps = child.steps;
        self.transaction = child.transaction;
        self.transaction_id = child.transaction_id;
        self.jobs = child.jobs;
        self.jobs_bytes = child.jobs_bytes;
        self.next_id = child.next_id;
        if child.output.is_some() {
            self.output = child.output;
        }
        result
    }
    fn scoped(&mut self, statements: &StatementList) -> Result<Flow> {
        self.scopes.push(Vec::new());
        let result = self.run(statements);
        for name in self.scopes.pop().unwrap().into_iter().rev() {
            if let Some(id) = self.variables.remove(&name) {
                let _ = self
                    .db
                    .execute_batch(&format!("RESET VARIABLE {}", googlesql::ident(&id)));
            }
        }
        result
    }
    fn dynamic(
        &mut self,
        expression: &str,
        into: &[String],
        using: &[(String, Option<String>)],
    ) -> Result<()> {
        let sql = self.string(expression)?;
        let tokens = lex::tokens(&sql, true);
        if tokens
            .iter()
            .enumerate()
            .any(|(i, t)| !t.quoted && t.text == ";" && i + 1 != tokens.len())
            || !googlesql::first_keyword(&sql).eq_ignore_ascii_case("SELECT")
        {
            return Err(Error::InvalidQuery("Unsupported dynamic statement".into()));
        }
        let named = using.iter().any(|(_, name)| name.is_some());
        if named && using.iter().any(|(_, name)| name.is_none()) {
            return Err(Error::InvalidQuery("Mixed parameter modes".into()));
        }
        let mut params = Vec::new();
        for (expression, name) in using {
            let result = self.execute_query(&format!("SELECT {expression} AS v"), self.config)?;
            let field = &result.schema["fields"][0];
            let typ = field["type"]
                .as_str()
                .ok_or_else(|| Error::InvalidQuery("Invalid parameter type".into()))?;
            if !matches!(typ, "INTEGER" | "FLOAT" | "STRING" | "BOOLEAN") {
                return Err(Error::InvalidQuery(
                    "Unsupported dynamic parameter type".into(),
                ));
            }
            let value = result
                .rows
                .first()
                .and_then(|row| row.get("v"))
                .cloned()
                .unwrap_or(Value::Null);
            let value = match value {
                Value::Null => Value::Null,
                Value::String(value) => json!(value),
                value => json!(value.to_string()),
            };
            let mut parameter =
                json!({"parameterType":{"type":typ},"parameterValue":{"value":value}});
            if let Some(name) = name {
                parameter["name"] = json!(name);
            }
            params.push(parameter);
        }
        let config = json!({"queryParameters":params,"parameterMode":if named {"NAMED"} else {"POSITIONAL"}});
        if into.is_empty() {
            self.output = Some(self.execute_query_inner(&sql, &config, false)?);
            return Ok(());
        }
        let frontend::QueryPreparation {
            sql: native,
            values,
            ..
        } = (frontend::Binder {
            engine: self.engine,
            db: Some(self.db),
            project: self.project,
            dataset: self.default,
            config: &config,
        })
        .prepare(&sql, true)?;
        let native = wildcard::expand(self.db, native)?;
        let temp = self.unique();
        self.db.execute(
            &format!("CREATE TEMP TABLE {} AS {native}", googlesql::ident(&temp)),
            duckdb::params_from_iter(values.iter()),
        )?;
        let result = (|| -> Result<()> {
            let count: u64 = self.db.query_row(
                &format!("SELECT count(*) FROM {}", googlesql::ident(&temp)),
                [],
                |r| r.get(0),
            )?;
            if count > 1 {
                return Err(Error::InvalidQuery(
                    "EXECUTE IMMEDIATE INTO returned more than one row".into(),
                ));
            }
            let mut statement = self.db.prepare(&format!(
                "SELECT * FROM {} LIMIT 0",
                googlesql::ident(&temp)
            ))?;
            let stream = statement.stream_arrow([])?;
            let columns: Vec<String> = stream
                .get_schema()
                .fields()
                .iter()
                .map(|field| field.name().clone())
                .collect();
            drop(stream);
            drop(statement);
            if columns.len() != into.len() {
                return Err(Error::InvalidQuery(
                    "EXECUTE IMMEDIATE INTO arity mismatch".into(),
                ));
            }
            let assignments = columns
                .iter()
                .map(|name| format!("(SELECT `{}` FROM `{}`)", name.replace('`', "\\`"), temp))
                .collect::<Vec<_>>();
            self.assign(into, &assignments)
        })();
        self.db
            .execute_batch(&format!("DROP TABLE {}", googlesql::ident(&temp)))?;
        result
    }
    fn create_temp_function(
        &self,
        function: &bigquerysql::ast::CreateFunctionStatement,
    ) -> Result<()> {
        use bigquerysql::ast::{
            FunctionBody, FunctionParameterType, ProcedureParameterMode, TemplatedTypeKind,
        };
        let [name] = function.declaration.name.names.as_slice() else {
            return Err(Error::InvalidQuery("Invalid function name".into()));
        };
        let mut arguments: Vec<(String, Option<String>)> = Vec::new();
        for arg in &function.declaration.parameters.parameters {
            let name = arg
                .name
                .as_ref()
                .ok_or_else(|| Error::InvalidQuery("Invalid function argument".into()))?;
            if self.source.as_bytes().get(name.span.start) == Some(&b'`')
                || arg.alias.is_some()
                || arg.default_value.is_some()
                || arg.mode != ProcedureParameterMode::NotSet
            {
                return Err(Error::InvalidQuery("Invalid function argument".into()));
            }
            if arg.is_not_aggregate {
                return Err(Error::InvalidQuery(
                    "NOT AGGREGATE arguments are unsupported".into(),
                ));
            }
            let typ = match &arg.ty {
                FunctionParameterType::Simple(typ) => Some(text(self.source, typ.span).to_owned()),
                FunctionParameterType::Templated(typ) if typ.kind == TemplatedTypeKind::AnyType => {
                    None
                }
                _ => return Err(Error::InvalidQuery("Invalid function argument type".into())),
            };
            let name = googlesql::ident(&name.name);
            if arguments
                .iter()
                .any(|(existing, _)| existing.eq_ignore_ascii_case(&name))
            {
                return Err(Error::InvalidQuery("Duplicate function argument".into()));
            }
            arguments.push((name, typ));
        }
        let return_type = function.returns.as_ref().map(|t| text(self.source, t.span));
        let Some(FunctionBody::Sql(body)) = &function.body else {
            return Err(Error::InvalidQuery("Invalid function body".into()));
        };
        let body = text(self.source, body.expression.span());
        let aggregate = function.is_aggregate;
        if aggregate {
            if arguments.iter().any(|(_, typ)| {
                typ.as_ref()
                    .is_some_and(|t| t.to_ascii_uppercase().contains("NOT AGGREGATE"))
            }) {
                return Err(Error::InvalidQuery(
                    "NOT AGGREGATE arguments are unsupported".into(),
                ));
            }
            let body = body.to_owned();
            let body_tokens = lex::tokens(&body, true);
            let allowed = ["SUM", "AVG", "MIN", "MAX", "COUNT"];
            if body_tokens.len() < 3
                || body_tokens[0].quoted
                || !allowed
                    .iter()
                    .any(|name| body_tokens[0].text.eq_ignore_ascii_case(name))
                || body_tokens[1].text != "("
                || body_tokens.last().is_none_or(|t| t.text != ")")
            {
                return Err(Error::InvalidQuery(
                    "Unsupported aggregate function body".into(),
                ));
            }
            let mut depth = 0usize;
            for (i, token) in body_tokens.iter().enumerate().skip(1) {
                if !token.quoted && token.text == "(" {
                    depth += 1;
                }
                if !token.quoted && token.text == ")" {
                    depth = depth.checked_sub(1).ok_or_else(|| {
                        Error::InvalidQuery("Invalid aggregate function body".into())
                    })?;
                    if depth == 0 && i + 1 != body_tokens.len() {
                        return Err(Error::InvalidQuery(
                            "Unsupported aggregate function body".into(),
                        ));
                    }
                }
                if i > 1
                    && !token.quoted
                    && (allowed
                        .iter()
                        .any(|name| token.text.eq_ignore_ascii_case(name))
                        || ["SELECT", "DISTINCT", "HAVING", "ORDER", "LIMIT"]
                            .iter()
                            .any(|name| token.text.eq_ignore_ascii_case(name)))
                {
                    return Err(Error::InvalidQuery(
                        "Unsupported aggregate function body".into(),
                    ));
                }
            }
            if depth != 0 {
                return Err(Error::InvalidQuery(
                    "Invalid aggregate function body".into(),
                ));
            }
            let (body, values) = bind_sql(self.project, None, &body, &json!({}))?;
            if !values.is_empty() {
                return Err(Error::InvalidQuery(
                    "Temporary function parameters are unsupported".into(),
                ));
            }
            let translated = lex::tokens(&body, true);
            let open = translated
                .iter()
                .position(|t| !t.quoted && t.text == "(")
                .ok_or_else(|| Error::InvalidQuery("Invalid aggregate function body".into()))?;
            let close = translated
                .last()
                .filter(|t| !t.quoted && t.text == ")")
                .ok_or_else(|| Error::InvalidQuery("Invalid aggregate function body".into()))?;
            let mut inner = body[translated[open].end..close.start].to_owned();
            let inner_tokens = lex::tokens(&inner, true);
            let mut replacements = Vec::new();
            let mut bindings = Vec::new();
            for (argument, typ) in &arguments {
                let mut used = false;
                for (i, token) in inner_tokens.iter().enumerate() {
                    if (token.quoted && inner.as_bytes()[token.start] != b'"')
                        || inner_tokens
                            .get(i.wrapping_sub(1))
                            .is_some_and(|t| t.text == "." || t.text.eq_ignore_ascii_case("AS"))
                        || inner_tokens.get(i + 1).is_some_and(|t| t.text == "(")
                    {
                        continue;
                    }
                    if argument.trim_matches('"').eq_ignore_ascii_case(&token.text) {
                        replacements.push((
                            token.start,
                            token.end,
                            format!("__bq_udaf_args.{argument}"),
                        ));
                        used = true;
                    }
                }
                if used {
                    let value = if let Some(typ) = typ {
                        self.udf_cast(argument, typ, "argument")?
                    } else {
                        argument.clone()
                    };
                    bindings.push(format!("{argument} := {value}"));
                }
            }
            replacements.sort_unstable_by_key(|(start, _, _)| *start);
            for (start, end, replacement) in replacements.into_iter().rev() {
                inner.replace_range(start..end, &replacement);
            }
            let inner = if bindings.is_empty() {
                inner
            } else {
                format!(
                    "list_extract(list_transform([struct_pack({})], lambda __bq_udaf_args: {inner}), 1)",
                    bindings.join(",")
                )
            };
            let body = format!("{}({inner})", &body[..translated[open].start]);
            return self.finish_temp_function(
                &name.name,
                &arguments,
                body,
                return_type,
                false,
                false,
            );
        }
        let mut body = body.to_owned();
        let body_tokens = lex::tokens(&body, true);
        let has_subquery = body_tokens.iter().any(|t| t.keyword("SELECT"));
        let mut ranges = Vec::new();
        let mut stack = Vec::new();
        let mut scopes = Vec::new();
        let mut depths = Vec::with_capacity(body_tokens.len());
        for (i, token) in body_tokens.iter().enumerate() {
            depths.push(stack.len());
            if !token.quoted && token.text == "(" {
                stack.push(i);
            }
            if !token.quoted
                && token.text == ")"
                && let Some(start) = stack.pop()
            {
                scopes.push((start, i));
            }
        }
        let mut replacements = Vec::new();
        for (i, pair) in body_tokens.windows(2).enumerate() {
            if pair[0].quoted
                || !pair[0].text.eq_ignore_ascii_case("AS")
                || !arguments.iter().any(|(argument, _)| {
                    argument
                        .trim_matches('"')
                        .eq_ignore_ascii_case(&pair[1].text)
                })
            {
                continue;
            }
            if let Some(&(start, end)) = scopes
                .iter()
                .filter(|&&(start, end)| {
                    start < i
                        && i < end
                        && depths[i] == depths[start] + 1
                        && body_tokens
                            .get(start + 1)
                            .is_some_and(|t| t.keyword("SELECT"))
                        && body_tokens[start + 1..i]
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(offset, t)| {
                                !t.quoted
                                    && depths[start + 1 + offset] == depths[i]
                                    && ["FROM", "JOIN", "WHERE", "GROUP", "HAVING", "ORDER"]
                                        .iter()
                                        .any(|word| t.text.eq_ignore_ascii_case(word))
                            })
                            .is_some_and(|(_, token)| {
                                token.text.eq_ignore_ascii_case("FROM")
                                    || token.text.eq_ignore_ascii_case("JOIN")
                            })
                })
                .max_by_key(|&&(start, _)| start)
            {
                let alias = format!("__bq_udf_alias_{}_{}", self.script_id, i);
                replacements.push((pair[1].start, pair[1].end, format!("`{alias}`")));
                ranges.push((start, end, pair[1].text.to_ascii_lowercase(), alias));
            }
        }
        for (i, window) in body_tokens.windows(3).enumerate() {
            if window[1].text != "."
                || window[0].quoted
                || body_tokens
                    .get(i.wrapping_sub(1))
                    .is_some_and(|token| token.text == ".")
            {
                continue;
            }
            if let Some((_, _, _, alias)) = ranges
                .iter()
                .filter(|(start, end, name, _)| {
                    *start < i && i < *end && name.eq_ignore_ascii_case(&window[0].text)
                })
                .max_by_key(|(start, _, _, _)| *start)
            {
                replacements.push((window[0].start, window[0].end, format!("`{alias}`")));
            } else if arguments.iter().any(|(argument, _)| {
                argument
                    .trim_matches('"')
                    .eq_ignore_ascii_case(&window[0].text)
            }) {
                replacements.push((
                    window[0].start,
                    window[2].end,
                    format!(
                        "(`{}`).`{}`",
                        window[0].text.replace('`', "\\`"),
                        window[2].text.replace('`', "\\`")
                    ),
                ));
            }
        }
        replacements.sort_unstable_by_key(|(start, _, _)| *start);
        for (start, end, replacement) in replacements.into_iter().rev() {
            body.replace_range(start..end, &replacement);
        }
        let (body, values) = bind_sql(self.project, None, &body, &json!({}))?;
        if !values.is_empty() {
            return Err(Error::InvalidQuery(
                "Temporary function parameters are unsupported".into(),
            ));
        }
        self.finish_temp_function(
            &name.name,
            &arguments,
            body,
            return_type,
            has_subquery,
            true,
        )
    }
    fn finish_temp_function(
        &self,
        name: &str,
        arguments: &[(String, Option<String>)],
        mut body: String,
        return_type: Option<&str>,
        has_subquery: bool,
        bind_arguments: bool,
    ) -> Result<()> {
        if let Some(typ) = return_type {
            let value = self.udf_cast("__bq_udf_result", typ, "return")?;
            body = if has_subquery {
                format!("(SELECT {value} FROM (SELECT {body} AS __bq_udf_result))")
            } else {
                format!(
                    "list_extract(list_transform([{body}], lambda __bq_udf_result: {value}), 1)"
                )
            };
        }
        for (argument, typ) in arguments.iter().rev().filter(|_| bind_arguments) {
            let value = if let Some(typ) = typ {
                self.udf_cast(argument, typ, "argument")?
            } else {
                argument.clone()
            };
            body = if has_subquery {
                format!("(SELECT {body} FROM (SELECT {value} AS {argument}))")
            } else {
                format!("list_extract(list_transform([{value}], lambda {argument}: {body}), 1)")
            };
        }
        let names = arguments
            .iter()
            .map(|(name, typ)| {
                if bind_arguments || typ.is_none() {
                    return Ok(name.clone());
                }
                let typ = typ.as_deref().unwrap_or_default();
                let sql_type = match typ.to_ascii_uppercase().as_str() {
                    "INT64" | "INTEGER" => "BIGINT",
                    "FLOAT64" | "FLOAT" => "DOUBLE",
                    "STRING" => "VARCHAR",
                    "BYTES" => "BLOB",
                    "BOOL" | "BOOLEAN" => "BOOLEAN",
                    _ => {
                        return Err(Error::InvalidQuery(
                            "Unsupported aggregate function argument type".into(),
                        ));
                    }
                };
                Ok(format!("{name} {sql_type}"))
            })
            .collect::<Result<Vec<_>>>()?
            .join(",");
        self.db.execute_batch(&format!(
            "CREATE TEMP MACRO {}({names}) AS ({body})",
            googlesql::ident(name)
        ))?;
        Ok(())
    }
    fn udf_cast(&self, argument: &str, typ: &str, kind: &str) -> Result<String> {
        let (cast, values) = bind_sql(
            self.project,
            None,
            &format!(
                "SELECT CAST(`{}` AS {typ})",
                argument.trim_matches('"').replace('`', "\\`")
            ),
            &json!({}),
        )?;
        if !values.is_empty() {
            return Err(Error::InvalidQuery(format!("Invalid function {kind} type")));
        }
        let cast = cast
            .strip_prefix("SELECT ")
            .ok_or_else(|| Error::Internal("Invalid translated cast".into()))?;
        Ok(format!(
            "CASE WHEN {argument} IS NULL OR can_cast_implicitly({argument}, {cast}) THEN {cast} ELSE error('Invalid function {kind} type') END"
        ))
    }
    fn tick(&mut self) -> Result<()> {
        if let Some(control) = self.cancellation {
            control.check()?;
        }
        self.steps += 1;
        if self.steps > 100_000 {
            return Err(Error::InvalidQuery(
                "Script execution limit exceeded".into(),
            ));
        }
        Ok(())
    }
    fn run(&mut self, statements: &StatementList) -> Result<Flow> {
        let source = self.source;
        let expr = |e: &Expr| text(source, e.span()).to_owned();
        for statement in statements {
            self.tick()?;
            match &statement.kind {
                K::CreateProcedure(procedure) => self.create_procedure(procedure)?,
                K::Call(call) => {
                    let names = &call.name.names;
                    if names.len() == 2
                        && names[0].name.eq_ignore_ascii_case("BQ")
                        && names[1]
                            .name
                            .eq_ignore_ascii_case("REFRESH_MATERIALIZED_VIEW")
                    {
                        if self.transaction {
                            return Err(Error::InvalidQuery(
                                "materialized view refresh in a transaction is unsupported".into(),
                            ));
                        }
                        let [argument] = call.args.as_slice() else {
                            return Err(Error::InvalidQuery(
                                "materialized view refresh requires one argument".into(),
                            ));
                        };
                        let bigquerysql::ast::TvfArgumentValue::Expr(expression) = &argument.value
                        else {
                            return Err(Error::InvalidQuery(
                                "invalid materialized view name".into(),
                            ));
                        };
                        let value = text(self.source, expression.span());
                        let (query, values) =
                            self.bind(&format!("SELECT CAST(({value}) AS VARCHAR)"), self.config)?;
                        let name: Option<String> = self.db.query_row(
                            &query,
                            duckdb::params_from_iter(values.iter()),
                            |row| row.get(0),
                        )?;
                        let name = name.ok_or_else(|| {
                            Error::InvalidQuery("materialized view name must not be NULL".into())
                        })?;
                        let parts: Vec<_> = name.split('.').collect();
                        let [p, d, t] = parts.as_slice() else {
                            return Err(Error::InvalidQuery(
                                "materialized view name must be project.dataset.table".into(),
                            ));
                        };
                        if parts.iter().any(|v| v.is_empty()) {
                            return Err(Error::InvalidQuery(
                                "invalid materialized view name".into(),
                            ));
                        }
                        crate::materialized::refresh(self.engine, self.db, p, d, t)?;
                    } else {
                        self.call_procedure(call)?;
                    }
                }
                K::Drop(drop)
                    if drop.object_kind == bigquerysql::ast::SchemaObjectKind::Procedure =>
                {
                    if self.transaction {
                        return Err(Error::InvalidQuery(
                            "Persistent DDL in transactions is unsupported".into(),
                        ));
                    }
                    let (p, d, name) = self.routine_name(&drop.name)?;
                    match self.engine.get_routine(&p, &d, &name) {
                        Ok(routine) if routine["routineType"] == "PROCEDURE" => {
                            self.engine.delete_routine(&p, &d, &name)?
                        }
                        Err(Error::NotFound(_)) if drop.is_if_exists => {}
                        Ok(_) => {
                            return Err(Error::InvalidQuery("Routine is not a procedure".into()));
                        }
                        Err(error) => return Err(error),
                    }
                }
                K::VariableDeclaration(s) => self.declare(
                    &names(&s.names),
                    &s.ty.as_ref().map(|t| text(source, t.span).to_owned()),
                    &s.default.as_ref().map(&expr),
                )?,
                K::SingleAssignment(s) => {
                    self.assign(std::slice::from_ref(&s.variable.name), &[expr(&s.value)])?
                }
                K::AssignmentFromStruct(s) => {
                    let Expr::StructConstructorWithParens { fields, .. } = &s.value else {
                        return Err(Error::InvalidQuery("Assignment arity mismatch".into()));
                    };
                    let names = names(&s.variables);
                    if names.len() != fields.len() {
                        return Err(Error::InvalidQuery("Assignment arity mismatch".into()));
                    }
                    self.assign(&names, &fields.iter().map(&expr).collect::<Vec<_>>())?;
                }
                K::SystemVariableAssignment(s) => {
                    if !expr(&s.variable).eq_ignore_ascii_case("@@time_zone") {
                        return Err(Error::InvalidQuery("Unknown system variable".into()));
                    }
                    let zone = self.string(&expr(&s.value))?;
                    if !temporal::valid_time_zone(&zone) {
                        return Err(Error::Invalid("Invalid time zone".into()));
                    }
                    self.db
                        .execute("SET VARIABLE __bq_time_zone = ?", [&zone])?;
                }
                K::If(s) => {
                    let mut selected = s.else_list.as_ref();
                    if self.boolean(&expr(&s.condition))? {
                        selected = Some(&s.then_list);
                    } else if let Some(clauses) = &s.elseif_clauses {
                        for c in &clauses.clauses {
                            if self.boolean(&expr(&c.condition))? {
                                selected = Some(&c.statements);
                                break;
                            }
                        }
                    }
                    if let Some(body) = selected {
                        let flow = self.scoped(body)?;
                        if flow != Flow::Normal {
                            return Ok(flow);
                        }
                    }
                }
                K::Case(s) => {
                    self.scopes.push(Vec::new());
                    let hidden = self.unique();
                    let result = (|| -> Result<Flow> {
                        if let Some(value) = &s.expr {
                            self.declare(std::slice::from_ref(&hidden), &None, &Some(expr(value)))?;
                        }
                        let mut selected = s.else_list.as_ref();
                        for branch in &s.when_then.clauses {
                            let condition = expr(&branch.condition);
                            let condition = if s.expr.is_some() {
                                format!("{hidden} = ({condition})")
                            } else {
                                condition
                            };
                            if self.boolean(&condition)? {
                                selected = Some(&branch.statements);
                                break;
                            }
                        }
                        self.scoped(selected.ok_or_else(|| {
                            Error::InvalidQuery("CASE has no matching branch".into())
                        })?)
                    })();
                    for name in self.scopes.pop().unwrap().into_iter().rev() {
                        if let Some(id) = self.variables.remove(&name) {
                            let _ = self.db.execute_batch(&format!(
                                "RESET VARIABLE {}",
                                googlesql::ident(&id)
                            ));
                        }
                    }
                    let flow = result?;
                    if flow != Flow::Normal {
                        return Ok(flow);
                    }
                }
                K::While(s) => loop {
                    self.tick()?;
                    if let Some(condition) = &s.condition
                        && !self.boolean(&expr(condition))?
                    {
                        break;
                    }
                    match self.scoped(&s.statements)? {
                        Flow::Break => break,
                        Flow::Return => return Ok(Flow::Return),
                        Flow::Normal | Flow::Continue => {}
                    }
                },
                K::Repeat(s) => loop {
                    self.tick()?;
                    match self.scoped(&s.statements)? {
                        Flow::Break => break,
                        Flow::Return => return Ok(Flow::Return),
                        Flow::Normal | Flow::Continue => {}
                    }
                    if self.boolean(&expr(&s.until.condition))? {
                        break;
                    }
                },
                K::ForIn(s) => {
                    let name = &s.variable.name;
                    let query = text(source, s.query.span);
                    let body = &s.statements;
                    if self.variables.contains_key(&name.to_ascii_lowercase()) {
                        return Err(Error::InvalidQuery("Variable already declared".into()));
                    }
                    let (query, values) = self.bind(query, self.config)?;
                    let temp = self.unique();
                    self.db.execute(
                        &format!("CREATE TEMP TABLE {} AS {query}", googlesql::ident(&temp)),
                        duckdb::params_from_iter(values.iter()),
                    )?;
                    let result = (|| -> Result<Flow> {
                        let count: u64 = self.db.query_row(
                            &format!("SELECT count(*) FROM {}", googlesql::ident(&temp)),
                            [],
                            |r| r.get(0),
                        )?;
                        let id = self.unique();
                        self.cleanup_ids.push(id.clone());
                        self.variables.insert(name.to_ascii_lowercase(), id.clone());
                        let result = (|| -> Result<Flow> {
                            for index in 0..count {
                                self.tick()?;
                                self.db.execute_batch(&format!("SET VARIABLE {} = (SELECT item FROM {} item LIMIT 1 OFFSET {index})", googlesql::ident(&id), googlesql::ident(&temp)))?;
                                match self.scoped(body)? {
                                    Flow::Break => break,
                                    Flow::Return => return Ok(Flow::Return),
                                    Flow::Normal | Flow::Continue => {}
                                }
                            }
                            Ok(Flow::Normal)
                        })();
                        self.variables.remove(&name.to_ascii_lowercase());
                        let _ = self
                            .db
                            .execute_batch(&format!("RESET VARIABLE {}", googlesql::ident(&id)));
                        result
                    })();
                    self.db
                        .execute_batch(&format!("DROP TABLE {}", googlesql::ident(&temp)))?;
                    if result? == Flow::Return {
                        return Ok(Flow::Return);
                    }
                }
                K::BeginEndBlock(s) => match self.scoped(&s.statements) {
                    Ok(flow) if flow != Flow::Normal => return Ok(flow),
                    Ok(_) => {}
                    Err(_)
                        if s.handlers.is_some()
                            && !s.handlers.as_ref().unwrap().handler.statements.is_empty() =>
                    {
                        let flow = self.scoped(&s.handlers.as_ref().unwrap().handler.statements)?;
                        if flow != Flow::Normal {
                            return Ok(flow);
                        }
                    }
                    Err(error) => return Err(error),
                },
                K::Break(_) => return Ok(Flow::Break),
                K::Continue(_) => return Ok(Flow::Continue),
                K::Return(_) => return Ok(Flow::Return),
                K::ExecuteImmediate(s) => {
                    let into = s
                        .into_clause
                        .as_ref()
                        .map(|c| names(&c.identifiers))
                        .unwrap_or_default();
                    let using: Vec<_> = s
                        .using_clause
                        .as_ref()
                        .map(|c| {
                            c.args
                                .iter()
                                .map(|a| {
                                    (expr(&a.expr), a.alias.as_ref().map(|a| a.name.name.clone()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    self.dynamic(&expr(&s.sql), &into, &using)?;
                }
                _ => {
                    let sql = text(source, statement.span);
                    let job_start = chrono::Utc::now().timestamp_millis();
                    let tokens = lex::tokens(sql, true);
                    let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| t.keyword(word));
                    if is(0, "CREATE")
                        && (is(1, "TEMP") || is(1, "TEMPORARY"))
                        && (is(2, "FUNCTION") || (is(2, "AGGREGATE") && is(3, "FUNCTION")))
                    {
                        let K::CreateFunction(function) = &statement.kind else {
                            return Err(Error::InvalidQuery("Invalid function".into()));
                        };
                        self.create_temp_function(function)?;
                    } else if matches!(
                        googlesql::first_keyword(sql).to_ascii_uppercase().as_str(),
                        "SELECT" | "WITH"
                    ) {
                        self.output = Some(self.execute_query(sql, self.config)?);
                    } else {
                        let temporary_table = is(0, "CREATE")
                            && (is(1, "TEMP") || is(1, "TEMPORARY"))
                            && is(2, "TABLE");
                        let table_ddl = (is(0, "ALTER") || is(0, "DROP")) && is(1, "TABLE");
                        let mut table_index = if table_ddl && is(2, "IF") && is(3, "EXISTS") {
                            4
                        } else {
                            2
                        };
                        let session_table =
                            table_ddl && is(table_index, "_SESSION") && is(table_index + 1, ".");
                        if session_table {
                            table_index += 2;
                        }
                        let temporary_target = if table_ddl
                            && let Some(target) = tokens.get(table_index)
                            && !target.text.contains('.')
                            && !is(table_index + 1, ".")
                        {
                            session_table || self.db.query_row(
                                "SELECT EXISTS(SELECT 1 FROM duckdb_tables() WHERE temporary AND lower(table_name) = lower(?))",
                                [&target.text], |row| row.get::<_, bool>(0),
                            )?
                        } else {
                            false
                        };
                        let temporary_alter = temporary_target && is(0, "ALTER");
                        if temporary_target && is(0, "DROP") {
                            if tokens.len() != table_index + 1 {
                                return Err(Error::InvalidQuery(
                                    "Invalid DROP TABLE statement".into(),
                                ));
                            }
                            self.db.execute_batch(&format!(
                                "DROP TABLE {}temp.main.{}",
                                if is(2, "IF") { "IF EXISTS " } else { "" },
                                googlesql::ident(&tokens[table_index].text)
                            ))?;
                            self.record_sql_job(sql, job_start);
                            continue;
                        }
                        let transaction = (is(0, "BEGIN") || is(0, "COMMIT") || is(0, "ROLLBACK"))
                            && (tokens.len() == 1 || is(1, "TRANSACTION"));
                        let dml =
                            is(0, "INSERT") || is(0, "UPDATE") || is(0, "DELETE") || is(0, "MERGE");
                        if table_ddl && !temporary_target {
                            if self.transaction {
                                return Err(Error::InvalidQuery(
                                    "Persistent DDL in transactions is unsupported".into(),
                                ));
                            }
                            let project = self.config["defaultDataset"]["projectId"]
                                .as_str()
                                .unwrap_or(self.project);
                            let ((p, d, t), end) =
                                lex::table_reference(&tokens, table_index, project, self.default)
                                    .ok_or_else(|| {
                                    Error::InvalidQuery("Expected a qualified table name".into())
                                })?;
                            let _history = self.engine.history_scope(history::Scope::Table((
                                p.into(),
                                d.into(),
                                t.into(),
                            )))?;
                            if is(0, "DROP") {
                                if end != tokens.len() {
                                    return Err(Error::InvalidQuery(
                                        "Invalid DROP TABLE statement".into(),
                                    ));
                                }
                                match self.engine.get_table(p, d, t) {
                                    Ok(table)
                                        if table["type"] == "VIEW"
                                            || table["type"] == "MATERIALIZED_VIEW" =>
                                    {
                                        return Err(Error::InvalidQuery("Not a table".into()));
                                    }
                                    Ok(_) => self.engine.delete_table(p, d, t)?,
                                    Err(Error::NotFound(_)) if is(2, "IF") => {}
                                    Err(error) => return Err(error),
                                }
                            } else if !ddl::execute(
                                self.engine,
                                project,
                                self.default,
                                sql,
                                self.config,
                                &tokens,
                                None,
                            )? {
                                let (native, values) = self.bind(sql, self.config)?;
                                if values.is_empty() {
                                    self.db.execute_batch(&native)?;
                                } else {
                                    self.db.execute(
                                        &native,
                                        duckdb::params_from_iter(values.iter()),
                                    )?;
                                }
                            }
                            self.record_sql_job(sql, job_start);
                            continue;
                        }
                        if (is(0, "INSERT") || is(0, "UPDATE") || is(0, "MERGE"))
                            && self
                                .engine
                                .parameterized_big_target(self.project, self.default, sql)?
                                .is_some()
                        {
                            return Err(Error::InvalidQuery(
                                "script mutations on parameterized BIGNUMERIC are unsupported"
                                    .into(),
                            ));
                        }
                        let persistent_ddl = !temporary_table && is(0, "CREATE");
                        if persistent_ddl {
                            if self.transaction {
                                return Err(Error::InvalidQuery(
                                    "Persistent DDL in transactions is unsupported".into(),
                                ));
                            }
                            let project = self.config["defaultDataset"]["projectId"]
                                .as_str()
                                .unwrap_or(self.project);
                            if is(1, "SCHEMA") {
                                if !ddl::execute(
                                    self.engine,
                                    project,
                                    self.default,
                                    sql,
                                    self.config,
                                    &tokens,
                                    None,
                                )? {
                                    return Err(Error::InvalidQuery(
                                        "Unsupported schema statement".into(),
                                    ));
                                }
                                self.record_sql_job(sql, job_start);
                                continue;
                            }
                            let target = lex::ddl_table_target(&tokens, project, self.default)
                                .ok_or_else(|| {
                                    Error::InvalidQuery("Expected a qualified table name".into())
                                })?;
                            let (p, d, t) = target.table;
                            let depths = lex::depths(&tokens);
                            let query_start = tokens
                                .iter()
                                .enumerate()
                                .skip(target.end)
                                .find(|(i, token)| depths[*i] == 0 && token.keyword("AS"))
                                .and_then(|(i, _)| tokens.get(i + 1))
                                .map(|token| token.start);
                            let script_query = query_start
                                .map(|start| {
                                    self.bind(sql[start..].trim_end_matches(';'), self.config)
                                        .map(|(query, values)| (self.db, query, values))
                                })
                                .transpose()?;
                            let _creation = if is(0, "CREATE") {
                                Some(self.engine.table_creation_lock(p, d, t)?)
                            } else {
                                None
                            };
                            let _history = self.engine.history_scope(history::Scope::Table((
                                p.into(),
                                d.into(),
                                t.into(),
                            )))?;
                            if !ddl::execute(
                                self.engine,
                                project,
                                self.default,
                                sql,
                                self.config,
                                &tokens,
                                script_query,
                            )? {
                                let (native, values) = self.bind(sql, self.config)?;
                                if values.is_empty() {
                                    self.db.execute_batch(&native)?;
                                } else {
                                    self.db.execute(
                                        &native,
                                        duckdb::params_from_iter(values.iter()),
                                    )?;
                                }
                            }
                            self.record_sql_job(sql, job_start);
                            continue;
                        }
                        if !temporary_table && !temporary_alter && !transaction && !dml {
                            return Err(Error::InvalidQuery("Unsupported script statement".into()));
                        }
                        let record_mark = if is(0, "UPDATE") || is(0, "MERGE") {
                            let mut index = if is(0, "MERGE") && is(1, "INTO") {
                                2
                            } else {
                                1
                            };
                            let session = is(index, "_SESSION")
                                && tokens.get(index + 1).is_some_and(|t| t.keyword("."));
                            if session {
                                index += 2;
                            }
                            let table = tokens.get(index).map(|token| token.text.as_str());
                            let temp = if let Some(table) = table {
                                self.db.query_row("SELECT EXISTS(SELECT 1 FROM duckdb_tables() WHERE temporary AND lower(table_name)=lower(?))", [table], |row| row.get::<_, bool>(0))?
                            } else {
                                false
                            };
                            let target = if temp && (session || !is(index + 1, ".")) {
                                Some(format!("temp.main.{}", googlesql::ident(table.unwrap())))
                            } else {
                                lex::table_reference(&tokens, index, self.project, self.default)
                                    .map(|((p, d, t), _)| tbl(p, d, t))
                            };
                            if let Some(target) = target {
                                let schema = if let Ok(mut stmt) =
                                    self.db.prepare(&format!("SELECT * FROM {target} LIMIT 0"))
                                {
                                    let stream = stmt.stream_arrow([])?;
                                    Some(schema_from_arrow(&stream.get_schema()))
                                } else {
                                    None
                                };
                                if let Some(fields) =
                                    schema.as_ref().and_then(|s| s["fields"].as_array())
                                {
                                    record_dml::mark_fields(sql, fields)?
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let source = record_mark
                            .as_ref()
                            .map_or(sql, |(source, _, _)| source.as_str());
                        let (native, values) = self.bind(source, self.config)?;
                        let native = if let Some((_, prefix, fields)) = &record_mark {
                            record_dml::lower(&native, prefix, fields)?
                        } else {
                            native
                        };
                        let native = if temporary_table {
                            temp_array_types(&native)
                        } else {
                            native
                        };
                        let native = if is(0, "UPDATE") {
                            temp_struct_update(self.db, &native)?.unwrap_or(native)
                        } else {
                            native
                        };
                        let native = if is(0, "INSERT") {
                            crate::prepare_record_insert(self.db, &native, &values)?
                                .unwrap_or(native)
                        } else {
                            native
                        };
                        if values.is_empty() {
                            self.db.execute_batch(&native)?;
                        } else {
                            self.db
                                .execute(&native, duckdb::params_from_iter(values.iter()))?;
                        }
                        if transaction {
                            self.transaction = is(0, "BEGIN");
                            if self.transaction {
                                self.transaction_id =
                                    Some(format!("txn_{}_{}", self.script_id, self.steps));
                            }
                        }
                    }
                    self.record_sql_job(sql, job_start);
                    if is(0, "COMMIT") || is(0, "ROLLBACK") {
                        self.transaction_id = None;
                    }
                }
            }
        }
        Ok(Flow::Normal)
    }
}

pub(super) fn statement_type(sql: &str) -> Option<&'static str> {
    let first = googlesql::first_keyword(sql);
    if [
        "DECLARE", "EXECUTE", "IF", "WHILE", "LOOP", "REPEAT", "FOR", "SET", "CALL",
    ]
    .iter()
    .any(|word| first.eq_ignore_ascii_case(word))
    {
        return Some("SCRIPT");
    }
    if !first.eq_ignore_ascii_case("CREATE")
        && !first.eq_ignore_ascii_case("DROP")
        && !sql.contains(';')
    {
        return None;
    }
    let tokens = lex::tokens(sql, true);
    let multiple = tokens
        .iter()
        .enumerate()
        .any(|(i, t)| !t.quoted && t.text == ";" && i + 1 < tokens.len());
    if first.eq_ignore_ascii_case("CREATE") {
        let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| t.keyword(word));
        let temporary_function = (is(1, "TEMP") || is(1, "TEMPORARY"))
            && (is(2, "FUNCTION") || (is(2, "AGGREGATE") && is(3, "FUNCTION")));
        if temporary_function && !multiple {
            return Some("CREATE_FUNCTION");
        }
        if tokens.iter().take(4).any(|t| t.keyword("PROCEDURE")) {
            return Some(
                if frontend::on_parser_stack(|| bigquerysql::parse_script(sql))
                    .is_ok_and(|s| s.statements.len() > 1)
                {
                    "SCRIPT"
                } else {
                    "CREATE_PROCEDURE"
                },
            );
        }
    }
    if first.eq_ignore_ascii_case("DROP") && tokens.get(1).is_some_and(|t| t.keyword("PROCEDURE")) {
        return Some(if multiple { "SCRIPT" } else { "DROP_PROCEDURE" });
    }
    multiple.then_some("SCRIPT")
}

pub(super) fn is_script(sql: &str) -> bool {
    statement_type(sql).is_some()
}

pub(super) fn execute(
    engine: &Engine,
    project: &str,
    sql: &str,
    config: &Value,
) -> Result<QueryResult> {
    let mutating = lex::tokens(sql, true).iter().any(|token| {
        !token.quoted
            && ["INSERT", "UPDATE", "DELETE", "MERGE"]
                .iter()
                .any(|word| token.text.eq_ignore_ascii_case(word))
    });
    let mut source = std::borrow::Cow::Borrowed(sql);
    let script = frontend::on_parser_stack(|| {
        let mut next = 0;
        for _ in 0..16 {
            if let Some(control) = &engine.cancellation {
                control.check()?;
            }
            match bigquerysql::parse_script(&source) {
                Ok(script) => {
                    validate_script(&script.statements, 0)?;
                    return Ok(script);
                }
                Err(error) => {
                    let Some(offset) = error.span().filter(|span| {
                        span.start > next
                            && source
                                .get(span.start..span.end)
                                .is_some_and(|s| s.eq_ignore_ascii_case("OFFSET"))
                    }) else {
                        return Err(Error::InvalidQuery(error.to_string()));
                    };
                    const LIMIT: &str = "LIMIT 9223372036854775807 ";
                    source.to_mut().insert_str(offset.start, LIMIT);
                    next = offset.start + LIMIT.len();
                }
            }
        }
        Err(Error::InvalidQuery(
            "Too many standalone OFFSET clauses".into(),
        ))
    })?;
    let _history_mutation = if mutating {
        Some(engine.history_scope(history::Scope::All)?)
    } else {
        None
    };
    let session = config["__sessionId"]
        .as_str()
        .map(|id| engine.session(project, id))
        .transpose()?;
    let guard = session
        .as_ref()
        .map(|connection| {
            connection
                .lock()
                .map_err(|_| Error::Internal("session unavailable".into()))
        })
        .transpose()?;
    let owned = if guard.is_none() {
        Some(engine.lock()?.try_clone()?)
    } else {
        None
    };
    let db = guard
        .as_deref()
        .or(owned.as_ref())
        .ok_or_else(|| Error::Internal("connection unavailable".into()))?;
    let _interrupt = engine
        .cancellation
        .as_ref()
        .map(|c| c.register(db))
        .transpose()?;
    #[cfg(feature = "geo")]
    geo::configure(db)?;
    #[cfg(not(feature = "geo"))]
    db.execute_batch("SET search_path='bq_internal,main'")?;
    let default = config["defaultDataset"]["datasetId"].as_str();
    static NEXT_SCRIPT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let mut runner = Runner {
        engine,
        source: &source,
        db,
        project,
        default,
        config,
        variables: Default::default(),
        scopes: Vec::new(),
        steps: 0,
        cancellation: engine.cancellation.as_deref(),
        transaction: false,
        transaction_id: None,
        jobs: std::collections::VecDeque::new(),
        jobs_bytes: 0,
        next_id: 0,
        script_id: NEXT_SCRIPT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        cleanup_ids: Vec::new(),
        output: None,
        call_depth: 0,
    };
    let result = runner.scoped(&script.statements);
    if result.is_err() {
        let _ = runner.db.execute_batch("ROLLBACK");
    }
    for id in &runner.cleanup_ids {
        let _ = runner
            .db
            .execute_batch(&format!("RESET VARIABLE {}", googlesql::ident(id)));
    }
    if !matches!(result?, Flow::Normal | Flow::Return) {
        return Err(Error::InvalidQuery("Loop control outside loop".into()));
    }
    let mut output = runner.output.unwrap_or(QueryResult {
        schema: json!({"fields":[]}),
        rows: Vec::new(),
        total_rows: 0,
        dml_affected_rows: None,
        script_jobs: Vec::new(),
    });
    output.script_jobs = runner.jobs.into();
    Ok(output)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    #[test]
    fn multiple_offset_clauses_preserve_identifiers_and_limits() {
        let engine = crate::Engine::open(None).unwrap();
        let sql = "DECLARE n INT64 DEFAULT 1; CREATE TEMP TABLE a AS SELECT offset AS v, 'OFFSET x' AS note FROM UNNEST([1,2]) WITH /* comment */ OFFSET ORDER BY offset LIMIT 1 OFFSET n; CREATE TEMP TABLE b AS SELECT offset AS v FROM UNNEST([3,4]) WITH OFFSET ORDER BY offset IN (0,1), offset + 1 OFFSET n; CREATE TEMP TABLE c AS SELECT offset AS v FROM UNNEST([5,6]) WITH OFFSET ORDER BY offset OFFSET n; SELECT a.v AS a, b.v AS b, c.v AS c, a.note AS note FROM a,b,c;";
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(
            result.rows,
            vec![json!({"a":1,"b":1,"c":1,"note":"OFFSET x"})]
        );
    }

    #[test]
    fn script_ast_spans_and_control_flow() {
        let engine = crate::Engine::open(None).unwrap();
        for (sql, expected) in [
            (
                "DECLARE x STRING DEFAULT 'é'; DECLARE n INT64 DEFAULT 0; IF TRUE THEN SET n = 2; END IF; SELECT CONCAT(x, CAST(n AS STRING)) AS v;",
                json!({"v":"é2"}),
            ),
            (
                "DECLARE n INT64 DEFAULT 1; SELECT x FROM UNNEST([1,2]) x ORDER BY x OFFSET n; SELECT 9 AS v;",
                json!({"v":9}),
            ),
            (
                "DECLARE n INT64 DEFAULT 1; SELECT x FROM UNNEST([1,2]) x ORDER BY x OFFSET n; SELECT x FROM UNNEST([3,4]) x ORDER BY x OFFSET n;",
                json!({"x":4}),
            ),
            (
                "DECLARE n INT64 DEFAULT 1; SELECT x FROM UNNEST([1,2]) x OFFSET (n); SELECT x FROM UNNEST([3,4]) x OFFSET (n);",
                json!({"x":4}),
            ),
            (
                "DECLARE n INT64 DEFAULT 1; SELECT x FROM UNNEST([1,2]) x OFFSET n; SELECT x FROM UNNEST([3,4]) x OFFSET n;",
                json!({"x":4}),
            ),
        ] {
            assert_eq!(
                engine.query("p", sql, &json!({})).unwrap().rows[0],
                expected,
                "{sql}"
            );
        }
        let deep = format!("{}SELECT 1;{}", "BEGIN ".repeat(50), " END;".repeat(50));
        assert!(engine.query("p", &deep, &json!({})).is_err());
        assert!(
            engine
                .query(
                    "p",
                    "label: LOOP BREAK label; END LOOP; SELECT 1",
                    &json!({})
                )
                .is_err()
        );
    }
}
