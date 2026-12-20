use crate::lex;

fn statement(sql: &str) -> Option<String> {
    let start = sql.trim_start();
    if !start
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("GRAPH"))
        && !["--", "/*", "#"]
            .iter()
            .any(|prefix| start.starts_with(prefix))
    {
        return None;
    }
    let tokens = lex::tokens(sql, true);
    if !tokens
        .first()
        .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("GRAPH"))
    {
        return None;
    }
    let mut depth = 0usize;
    let mut seen_return = false;
    let mut end = sql.len();
    for (index, token) in tokens.iter().enumerate().skip(1) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            ";" if depth == 0 && index + 1 == tokens.len() => end = token.start,
            _ if depth == 0 && token.text.eq_ignore_ascii_case("RETURN") => seen_return = true,
            _ if depth == 0
                && seen_return
                && (token.text.eq_ignore_ascii_case("LIMIT")
                    || token.text.eq_ignore_ascii_case("OFFSET")
                    || token.text.eq_ignore_ascii_case("ORDER")
                        && tokens.get(index + 1).is_some_and(|next| {
                            !next.quoted && next.text.eq_ignore_ascii_case("BY")
                        })) =>
            {
                end = token.start;
                break;
            }
            _ => {}
        }
    }
    let suffix = sql[end..].trim().trim_end_matches(';').trim();
    let body = sql[tokens[0].end..end].trim();
    Some(format!("SELECT * FROM GRAPH_TABLE({body}) {suffix}"))
}

fn with_projection(sql: &str) -> Option<String> {
    let tokens = lex::tokens(sql, true);
    for (start, token) in tokens.iter().enumerate() {
        if token.quoted
            || !token.text.eq_ignore_ascii_case("GRAPH_TABLE")
            || !tokens.get(start + 1).is_some_and(|t| t.text == "(")
            || start == 0
            || tokens[start - 1].quoted
            || !(tokens[start - 1].text == ","
                || ["FROM", "JOIN"]
                    .iter()
                    .any(|w| tokens[start - 1].text.eq_ignore_ascii_case(w)))
        {
            continue;
        }
        let mut depth = 1usize;
        let mut with = None;
        for index in start + 2..tokens.len() {
            let t = &tokens[index];
            if t.quoted {
                continue;
            }
            if t.text == "(" {
                depth += 1;
            }
            if t.text == ")" {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            if depth != 1 {
                continue;
            }
            if t.text.eq_ignore_ascii_case("NEXT") {
                break;
            }
            if t.text.eq_ignore_ascii_case("WITH") {
                if with.is_some() {
                    break;
                }
                with = Some(index);
            }
            if t.text.eq_ignore_ascii_case("RETURN") {
                let with = with?;
                if !tokens.get(index + 1).is_some_and(|t| t.text == "*")
                    || !tokens.get(index + 2).is_some_and(|t| t.text == ")")
                {
                    break;
                }
                let projection = sql[tokens[with].end..t.start].trim();
                if projection.is_empty() {
                    break;
                }
                let aggregate = tokens[with + 1..index].windows(2).any(|w| {
                    !w[0].quoted
                        && [
                            "COUNT",
                            "COUNTIF",
                            "SUM",
                            "AVG",
                            "MIN",
                            "MAX",
                            "ARRAY_AGG",
                            "STRING_AGG",
                        ]
                        .iter()
                        .any(|v| w[0].text.eq_ignore_ascii_case(v))
                        && w[1].text == "("
                });
                if aggregate
                    && tokens[with + 1..index]
                        .iter()
                        .any(|t| !t.quoted && t.text.eq_ignore_ascii_case("OVER"))
                {
                    return None;
                }
                let has_group = tokens[with + 1..index].windows(2).any(|w| {
                    !w[0].quoted
                        && !w[1].quoted
                        && w[0].text.eq_ignore_ascii_case("GROUP")
                        && w[1].text.eq_ignore_ascii_case("BY")
                });
                let group = if aggregate && !has_group {
                    " GROUP BY ALL"
                } else {
                    ""
                };
                return Some(format!(
                    "{} RETURN {}{}{}",
                    &sql[..tokens[with].start],
                    projection,
                    group,
                    &sql[tokens[index + 1].end..]
                ));
            }
        }
    }
    None
}

pub(super) fn rewrite(sql: &str) -> Option<String> {
    let graph = statement(sql);
    let base = graph.as_deref().unwrap_or(sql);
    with_projection(base).or(graph)
}

#[cfg(test)]
mod tests {
    use crate::Engine;
    use serde_json::json;
    #[test]
    fn ignores_non_relation_function_calls() {
        assert!(super::rewrite("SELECT GRAPH_TABLE(g MATCH (n) WITH 1 AS x RETURN *)").is_none());
        assert!(super::rewrite("SELECT 'GRAPH_TABLE(g MATCH (n) WITH 1 AS x RETURN *)'").is_none());
    }
    #[test]
    fn graph_statement_returns_ordered_rows() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let config = json!({"defaultDataset":{"datasetId":"d"}});
        engine
            .query(
                "p",
                "CREATE TABLE people AS SELECT 2 AS id UNION ALL SELECT 1",
                &config,
            )
            .unwrap();
        engine
            .query(
                "p",
                "CREATE PROPERTY GRAPH g NODE TABLES (people KEY(id) LABEL Human PROPERTIES(id))",
                &config,
            )
            .unwrap();
        let rows = engine
            .query(
                "p",
                "GRAPH g MATCH (n:Human) RETURN n.id AS id ORDER BY id LIMIT 1",
                &config,
            )
            .unwrap()
            .rows;
        assert_eq!(rows, vec![json!({"id":1})]);
        let rows = engine
            .query(
                "p",
                "SELECT * FROM GRAPH_TABLE(g MATCH (n:Human) WITH n.id AS id RETURN *) ORDER BY id",
                &config,
            )
            .unwrap()
            .rows;
        assert_eq!(rows, vec![json!({"id":1}), json!({"id":2})]);
        let rows = engine
            .query(
                "p",
                "SELECT * FROM GRAPH_TABLE(g MATCH (n:Human) WITH COUNT(*) AS count RETURN *)",
                &config,
            )
            .unwrap()
            .rows;
        assert_eq!(rows, vec![json!({"count":2})]);
        let rows = engine.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (n:Human) WITH n.id - n.id AS k, COUNT(*) AS c RETURN *)", &config).unwrap().rows;
        assert_eq!(rows, vec![json!({"k":0,"c":2})]);
        let rows = engine
            .query(
                "p",
                "GRAPH g MATCH (n:Human) RETURN n.id AS id ORDER BY id DESC LIMIT 1;",
                &config,
            )
            .unwrap()
            .rows;
        assert_eq!(rows, vec![json!({"id":2})]);
        let rows = engine.query("p", "-- comment\nGRAPH g MATCH (n:Human) RETURN 'ORDER BY' AS text, n.id AS id ORDER BY id LIMIT 1;", &config).unwrap().rows;
        assert_eq!(rows, vec![json!({"text":"ORDER BY","id":1})]);
        assert!(
            engine
                .query("p", "GRAPH g MATCH (n:Human) RETURN missing.id", &config)
                .is_err()
        );
    }
}
