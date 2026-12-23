use bq_engine::Engine;
use serde_json::json;

#[test]
fn analyzers_and_search_queries() {
    let engine = Engine::open(None).unwrap();
    let cases = [
        (
            "SELECT TEXT_ANALYZE('Hello, WORLD!') AS v",
            json!(["hello", "world"]),
        ),
        (
            "SELECT TEXT_ANALYZE('Hello, WORLD!', analyzer=>'NO_OP_ANALYZER') AS v",
            json!(["Hello, WORLD!"]),
        ),
        (
            "SELECT TEXT_ANALYZE('I like 2 PIEs', analyzer=>'PATTERN_ANALYZER') AS v",
            json!(["like", "pies"]),
        ),
        (
            "SELECT TEXT_ANALYZE('A-b C', analyzer_options=>'{\"delimiters\":[\"-\"]}') AS v",
            json!(["a", "b c"]),
        ),
        (
            "SELECT TEXT_ANALYZE('Pie Pie X', analyzer_options=>'{\"token_filters\":[{\"normalizer\":{\"mode\":\"LOWER\"}},{\"stop_words\":[\"pie\"]}]}') AS v",
            json!(["x"]),
        ),
        (
            "SELECT TEXT_ANALYZE('Straße', analyzer_options=>'{\"token_filters\":[{\"normalizer\":{\"mode\":\"ICU_NORMALIZE\"}}]}') AS v",
            json!(["strasse"]),
        ),
        (
            "SELECT TEXT_ANALYZE('a1 B22', analyzer=>'PATTERN_ANALYZER', analyzer_options=>'{\"patterns\":[\"[0-9]+\"]}') AS v",
            json!(["1", "22"]),
        ),
        (
            "SELECT SEARCH(JSON '{\"city\":\"Paris\"}','city',json_scope=>'JSON_KEYS') AS v",
            json!(true),
        ),
        (
            "SELECT SEARCH('foobar-example','example foobar') AS v",
            json!(true),
        ),
        (
            "SELECT SEARCH('foo baz.bar','\"foo bar\"') AS v",
            json!(false),
        ),
        (
            "SELECT SEARCH('foo baz.bar','\"foo baz\"') AS v",
            json!(true),
        ),
        (
            "SELECT SEARCH('foobar-example','`Foobar`') AS v",
            json!(false),
        ),
        (
            "SELECT SEARCH('foobar-example','`foobar-example`') AS v",
            json!(true),
        ),
        (
            "SELECT SEARCH('abc','x OR (abc AND abc)') AS v",
            json!(true),
        ),
        ("SELECT SEARCH(['foo','bar'],'foo bar') AS v", json!(false)),
        ("SELECT SEARCH(['foo',NULL],'bar') AS v", json!(null)),
        (
            "SELECT SEARCH('Kim Lee','Kim', analyzer=>'NO_OP_ANALYZER') AS v",
            json!(false),
        ),
    ];
    for (sql, expected) in cases {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
    for sql in [
        "SELECT SEARCH('x',NULL)",
        "SELECT SEARCH('x','')",
        "SELECT TEXT_ANALYZE('a',analyzer=>'BAD')",
        "SELECT TEXT_ANALYZE('a',analyzer=>'NO_OP_ANALYZER',analyzer_options=>'{\"delimiters\":[\",\"]}')",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn search_index_all_columns_and_options_survive_restart() {
    let path = std::env::temp_dir().join(format!("bq-search-index-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"id","type":"INTEGER"},{"name":"label","type":"STRING"}]}})).unwrap();
        engine.query("p","CREATE SEARCH INDEX idx ON `p.d.t` (ALL COLUMNS) OPTIONS(analyzer='NO_OP_ANALYZER')",&json!({})).unwrap();
        let indexes = engine
            .query(
                "p",
                "SELECT index_name,index_status FROM `p.d.INFORMATION_SCHEMA.SEARCH_INDEXES`",
                &json!({}),
            )
            .unwrap();
        assert_eq!(
            indexes.rows,
            vec![json!({"index_name":"idx","index_status":"TEMPORARILY DISABLED"})]
        );
        let options = engine.query("p","SELECT option_value FROM `p.d.INFORMATION_SCHEMA.SEARCH_INDEX_OPTIONS` WHERE option_name='analyzer'",&json!({})).unwrap();
        assert_eq!(options.rows, vec![json!({"option_value":"NO_OP_ANALYZER"})]);
        assert!(
            engine
                .query(
                    "p",
                    "CREATE SEARCH INDEX idx ON `p.d.t` (ALL COLUMNS)",
                    &json!({})
                )
                .is_err()
        );
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        assert!(
            engine
                .query(
                    "p",
                    "CREATE SEARCH INDEX idx ON `p.d.t` (ALL COLUMNS)",
                    &json!({})
                )
                .is_err()
        );
        engine
            .query("p", "DROP SEARCH INDEX idx ON `p.d.t`", &json!({}))
            .unwrap();
        engine.query("p","CREATE SEARCH INDEX named ON `p.d.t` (label) OPTIONS(analyzer='PATTERN_ANALYZER', analyzer_options='{\"patterns\":[\"[a-z]+\"]}')",&json!({})).unwrap();
        assert!(engine.query("p","CREATE SEARCH INDEX invalid ON `p.d.t` (ALL COLUMNS) OPTIONS(analyzer='NO_OP_ANALYZER', analyzer_options='{\"delimiters\":[\",\"]}')",&json!({})).is_err());
        engine
            .query("p", "DROP SEARCH INDEX named ON `p.d.t`", &json!({}))
            .unwrap();
        engine
            .query(
                "p",
                "CREATE SEARCH INDEX idx ON `p.d.t` (ALL COLUMNS)",
                &json!({}),
            )
            .unwrap();
        engine.query("p", "DROP TABLE `p.d.t`", &json!({})).unwrap();
        engine
            .query("p", "CREATE TABLE `p.d.t` (label STRING)", &json!({}))
            .unwrap();
        engine
            .query(
                "p",
                "CREATE SEARCH INDEX idx ON `p.d.t` (ALL COLUMNS)",
                &json!({}),
            )
            .unwrap();
        assert!(
            engine
                .query(
                    "p",
                    "CREATE SEARCH INDEX bad ON `p.d.t` (ALL COLUMNS) junk",
                    &json!({})
                )
                .is_err()
        );
    }
    std::fs::remove_file(path).unwrap();
}
