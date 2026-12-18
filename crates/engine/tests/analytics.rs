use serde_json::json;

#[test]
fn nested_and_analytics() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"events"},"schema":{"fields":[
        {"name":"id","type":"INTEGER"},
        {"name":"tags","type":"STRING","mode":"REPEATED"},
        {"name":"profile","type":"RECORD","fields":[{"name":"city","type":"STRING"},{"name":"age","type":"INTEGER"}]},
        {"name":"items","type":"RECORD","mode":"REPEATED","fields":[{"name":"sku","type":"STRING"},{"name":"qty","type":"INTEGER"}]}
    ]}})).unwrap();
    engine.insert("p", "d", "events", &[json!({"id":1,"tags":["a","b"],"profile":{"city":"Haifa","age":5},"items":[{"sku":"x","qty":2}]})]).unwrap();
    let result = engine.read_table("p", "d", "events", 0, 10).unwrap();
    assert_eq!(result.rows[0]["profile"]["city"], "Haifa");
    assert_eq!(result.rows[0]["tags"], json!(["a", "b"]));
    assert_eq!(result.rows[0]["items"][0]["qty"], 2);
    assert_eq!(result.schema["fields"][3]["mode"], "REPEATED");
    let result = engine
        .query(
            "p",
            "SELECT tag FROM `p.d.events` CROSS JOIN UNNEST(tags) AS tag ORDER BY tag",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"tag":"a"}), json!({"tag":"b"})]);
    let config = json!({"queryParameters":[{"name":"ids","parameterType":{"type":"ARRAY","arrayType":{"type":"INT64"}},"parameterValue":{"arrayValues":[{"value":"1"},{"value":"2"}]}}]});
    let result = engine
        .query("p", "SELECT x FROM UNNEST(@ids) AS x ORDER BY x", &config)
        .unwrap();
    assert_eq!(result.rows, vec![json!({"x":1}), json!({"x":2})]);
}

#[test]
fn empty_and_null_arrays() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"name":"ids","parameterType":{"type":"ARRAY","arrayType":{"type":"INT64"}},"parameterValue":{"arrayValues":[]}}]});
    let result = engine
        .query("p", "SELECT x FROM UNNEST(@ids) AS x", &config)
        .unwrap();
    assert!(result.rows.is_empty());
}

#[test]
fn common_analytics_functions() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT SAFE_DIVIDE(1,0) AS v", json!(null)),
        ("SELECT SAFE_DIVIDE(6,2) AS v", json!(3.0)),
        ("SELECT REGEXP_CONTAINS('hello','ell') AS v", json!(true)),
        (
            "SELECT STRUCT(1 AS id, 'bob' AS name) AS v",
            json!({"id":1,"name":"bob"}),
        ),
        (
            "SELECT DATE_DIFF(DATE '2024-03-01', DATE '2024-02-28', DAY) AS v",
            json!(2),
        ),
        (
            "SELECT FORMAT_DATE('%Y%m%d', DATE '2024-02-29') AS v",
            json!("20240229"),
        ),
        (
            "SELECT DATE_ADD(DATE '2024-02-29', INTERVAL 1 DAY) AS v",
            json!("2024-03-01"),
        ),
        (
            "SELECT UNIX_SECONDS(TIMESTAMP '2024-01-01 00:00:00+00') AS v",
            json!(1704067200),
        ),
        ("SELECT JSON_VALUE('{\"x\":42}','$.x') AS v", json!("42")),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
}

#[test]
fn ddl_dml_and_merge() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let run = |sql: &str| {
        engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    };
    run("CREATE TABLE IF NOT EXISTS `p.d.target` (id INT64, value STRING)");
    run("CREATE TABLE IF NOT EXISTS `p.d.source` (id INT64, value STRING)");
    assert_eq!(
        run("INSERT INTO `p.d.target` VALUES (1, 'old')").dml_affected_rows,
        Some(1)
    );
    assert_eq!(
        run("INSERT INTO `p.d.source` VALUES (1, 'new'), (2, 'added')").dml_affected_rows,
        Some(2)
    );
    let result = run(
        "MERGE INTO `p.d.target` AS t USING `p.d.source` AS s ON t.id = s.id WHEN MATCHED THEN UPDATE SET value = s.value WHEN NOT MATCHED THEN INSERT (id, value) VALUES (s.id, s.value)",
    );
    assert_eq!(result.dml_affected_rows, Some(2));
    assert_eq!(
        run("SELECT * FROM `p.d.target` ORDER BY id").rows,
        vec![
            json!({"id":1,"value":"new"}),
            json!({"id":2,"value":"added"})
        ]
    );
    assert_eq!(
        run("UPDATE `p.d.target` SET value = 'changed' WHERE id = 1").dml_affected_rows,
        Some(1)
    );
    assert_eq!(
        run("DELETE FROM `p.d.target` WHERE id = 2").dml_affected_rows,
        Some(1)
    );
    run("CREATE OR REPLACE TABLE `p.d.target` AS SELECT 9 AS id");
    assert_eq!(
        run("SELECT * FROM `p.d.target`").rows,
        vec![json!({"id":9})]
    );
    run("DROP TABLE IF EXISTS `p.d.target`");
}

#[test]
fn quoted_text_struct_parameters_and_default_project() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("other", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("other", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    engine.insert("other", "d", "t", &[json!({"n":7})]).unwrap();
    let config = json!({"defaultDataset":{"projectId":"other","datasetId":"d"},"queryParameters":[{"name":"p","parameterType":{"type":"STRUCT","structTypes":[{"name":"id","type":{"type":"INT64"}},{"name":"name","type":{"type":"STRING"}}]},"parameterValue":{"structValues":{"id":{"value":"7"},"name":{"value":"Ada"}}}}]});
    let result = engine.query("p", "SELECT @p.id AS id, @p.name AS name, 'it''s fine' AS text, REGEXP_CONTAINS('a1', r'\\d+') AS ok FROM t -- @ignored\n", &config).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"id":7,"name":"Ada","text":"it's fine","ok":true})]
    );
}

#[test]
fn date_array_and_safe_functions() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "DATE_SUB(DATE '2025-01-01', INTERVAL 1 DAY)",
            json!("2024-12-31"),
        ),
        ("DATE_TRUNC(DATE '2024-02-27', MONTH)", json!("2024-02-01")),
        ("PARSE_DATE('%Y%m%d','20011231')", json!("2001-12-31")),
        (
            "TIMESTAMP_DIFF(TIMESTAMP '2024-01-01 01:00:00', TIMESTAMP '2024-01-01 00:00:00', MINUTE)",
            json!(60),
        ),
        (
            "UNIX_MICROS(TIMESTAMP_SECONDS(1704067200))",
            json!(1704067200000000_i64),
        ),
        (
            "UNIX_SECONDS(TIMESTAMP_SECONDS(1704067200))",
            json!(1704067200_i64),
        ),
        ("SAFE_ADD(9223372036854775807,1)", json!(null)),
        ("REGEXP_REPLACE('abcabc','a','x')", json!("xbcxbc")),
        ("[3,4,5][SAFE_OFFSET(8)]", json!(null)),
        ("[3,4,5][OFFSET(1)]", json!(4)),
    ] {
        let query = format!("SELECT {sql} AS value");
        let result = engine
            .query("p", &query, &json!({}))
            .unwrap_or_else(|e| panic!("{query}: {e}"));
        assert_eq!(result.rows[0]["value"], expected, "{sql}");
    }
}
