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
    let implicit = engine
        .query(
            "p",
            "SELECT tag FROM `p.d.events`, UNNEST(tags) AS tag ORDER BY tag",
            &json!({}),
        )
        .unwrap();
    assert_eq!(implicit.rows, result.rows);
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
    assert_eq!(
        run("INSERT `p.d.target` VALUES (3, NULL)").dml_affected_rows,
        Some(1)
    );
    assert_eq!(
        run("DELETE `p.d.target` WHERE id = 3").dml_affected_rows,
        Some(1)
    );
    assert!(
        engine
            .query(
                "p",
                "INSERT `p.d.target` VALUES (4, 'ok'), ('bad', 'invalid')",
                &json!({})
            )
            .is_err()
    );
    assert_eq!(
        run("SELECT * FROM `p.d.target` ORDER BY id").rows,
        vec![json!({"id":1,"value":"changed"})]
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

#[test]
fn long_scoped_and_recursive_ctes() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"x"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    engine.insert("p", "d", "x", &[json!({"n":9})]).unwrap();
    let cfg = json!({"defaultDataset":{"datasetId":"d"}});
    let sql = "WITH outer_cte AS (WITH x AS (SELECT 1 AS n) SELECT n FROM x) SELECT n FROM x";
    assert_eq!(
        engine.query("p", sql, &cfg).unwrap().rows,
        vec![json!({"n":9})]
    );
    let recursive = "WITH RECURSIVE r AS (SELECT 1 AS n UNION ALL SELECT n+1 FROM r WHERE n<5) SELECT max(n) AS n FROM r";
    assert_eq!(
        engine.query("p", recursive, &cfg).unwrap().rows,
        vec![json!({"n":5})]
    );
    let mut sql = String::from("WITH ");
    for i in 0..500 {
        if i > 0 {
            sql.push_str(", ");
        }
        sql.push_str(&format!("c{i} AS (SELECT {i} AS n)"));
    }
    sql.push_str(" SELECT n FROM c499");
    let start = std::time::Instant::now();
    assert_eq!(
        engine.query("p", &sql, &cfg).unwrap().rows,
        vec![json!({"n":499})]
    );
    eprintln!("500 CTEs ({} bytes): {:?}", sql.len(), start.elapsed());
    let mut chain = String::from("WITH c0 AS (SELECT 0 AS n)");
    for i in 1..300 {
        chain.push_str(&format!(", c{i} AS (SELECT n+1 AS n FROM c{})", i - 1));
    }
    chain.push_str(" SELECT n FROM c299");
    let start = std::time::Instant::now();
    assert_eq!(
        engine.query("p", &chain, &cfg).unwrap().rows,
        vec![json!({"n":299})]
    );
    eprintln!(
        "300 CTE chain ({} bytes): {:?}",
        chain.len(),
        start.elapsed()
    );
}

#[test]
fn typed_query_parameters() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let params = json!({"queryParameters":[
        {"name":"n","parameterType":{"type":"NUMERIC"},"parameterValue":{"value":"12345678901234567890.123456789"}},
        {"name":"b","parameterType":{"type":"BYTES"},"parameterValue":{"value":"AAEC"}},
        {"name":"d","parameterType":{"type":"DATE"},"parameterValue":{"value":"2024-02-29"}},
        {"name":"t","parameterType":{"type":"TIME"},"parameterValue":{"value":"12:34:56.123456"}},
        {"name":"dt","parameterType":{"type":"DATETIME"},"parameterValue":{"value":"2024-02-29T12:34:56"}},
        {"name":"ts","parameterType":{"type":"TIMESTAMP"},"parameterValue":{"value":"2024-02-29T12:34:56+00:00"}},
        {"name":"null","parameterType":{"type":"INT64"},"parameterValue":{"value":null}},
        {"name":"arr","parameterType":{"type":"ARRAY","arrayType":{"type":"INT64"}},"parameterValue":{"arrayValues":[{"value":"1"},{"value":null},{"value":"3"}]}}
    ]});
    let result = engine.query("p", "SELECT @n AS n, @b AS b, @d AS d, @t AS t, @dt AS dt, @ts AS ts, @null AS nulle, @arr AS arr", &params).unwrap();
    assert_eq!(result.rows[0]["n"], "12345678901234567890.123456789");
    assert_eq!(result.rows[0]["b"], "AAEC");
    assert_eq!(result.rows[0]["d"], "2024-02-29");
    assert_eq!(result.rows[0]["arr"], json!([1, null, 3]));
    let types: Vec<_> = result.schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "NUMERIC",
            "BYTES",
            "DATE",
            "TIME",
            "DATETIME",
            "TIMESTAMP",
            "INTEGER",
            "INTEGER"
        ]
    );
    assert_eq!(result.schema["fields"][7]["mode"], "REPEATED");
}

#[test]
fn many_named_parameters_and_long_literal() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let mut sql = String::from("SELECT ");
    let mut params = Vec::new();
    for i in 0..1000 {
        if i > 0 {
            sql.push(',');
        }
        sql.push_str(&format!("@p{i} AS c{i}"));
        params.push(json!({"name":format!("p{i}"),"parameterType":{"type":"INT64"},"parameterValue":{"value":i.to_string()}}));
    }
    let start = std::time::Instant::now();
    let result = engine
        .query("p", &sql, &json!({"queryParameters":params}))
        .unwrap();
    assert_eq!(result.rows[0]["c999"], 999);
    eprintln!("1000 named parameters: {:?}", start.elapsed());
    let text = "x".repeat(1_000_000);
    let query = format!("SELECT length('{text}') AS n");
    let start = std::time::Instant::now();
    assert_eq!(
        engine.query("p", &query, &json!({})).unwrap().rows[0]["n"],
        1_000_000
    );
    eprintln!("1 MB literal: {:?}", start.elapsed());
}

#[test]
fn rand_is_volatile_per_row_and_preserves_the_input() {
    let db = bq_engine::Engine::open(None).unwrap();
    let result = db
        .query(
            "p",
            "SELECT x, RAND() AS r FROM UNNEST(GENERATE_ARRAY(1, 128)) x ORDER BY RAND()",
            &json!({}),
        )
        .unwrap();
    let mut keys = Vec::new();
    for row in &result.rows {
        assert!((0.0..1.0).contains(&row["r"].as_f64().unwrap()));
        keys.push(row["x"].as_i64().unwrap());
    }
    assert!(
        result
            .rows
            .windows(2)
            .any(|pair| pair[0]["r"] != pair[1]["r"])
    );
    assert!(!keys.is_sorted());
    keys.sort_unstable();
    assert_eq!(keys, (1..=128).collect::<Vec<_>>());
}

#[test]
fn generated_labels_and_null_semantics() {
    let db = bq_engine::Engine::open(None).unwrap();
    let query = "
        SELECT FORMAT('user_%06d', 123) AS label,
               SPLIT('a,b,c') AS parts,
               CONCAT('x', 2, 'y') AS joined,
               CONCAT('x', NULL) AS missing,
               LPAD('a',3) AS padded,
               RPAD('b',3,'0') AS filled,
               GREATEST(1,NULL,3) AS unknown,
               LEAST(3,2,4) AS smallest,
               ARRAY_TO_STRING(['a',NULL,'b'], ',', '_') AS labels,
               DIV(9007199254740993,1) AS exact,
               LOGICAL_AND(x) AS every_x, LOGICAL_OR(x) AS any_x
        FROM UNNEST([TRUE, FALSE, NULL]) AS x";
    let result = db.query("p", query, &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({
            "label":"user_000123", "parts":["a","b","c"], "joined":"x2y", "missing":null,
            "padded":"  a", "filled":"b00", "unknown":null, "smallest":2, "labels":"a,_,b",
            "exact":9007199254740993_i64,"every_x":false,"any_x":true
        })
    );
    assert!(matches!(db.query("p", "SELECT DIV(1,0)", &json!({})),
        Err(bq_engine::Error::InvalidQuery(message)) if message == "Division by zero"));
}

#[test]
fn range_bucket_handles_duplicates_and_rejects_invalid_boundaries() {
    let db = bq_engine::Engine::open(None).unwrap();
    let result = db
        .query(
            "p",
            "SELECT RANGE_BUCKET(x,[1,2,2,4]) AS bucket FROM UNNEST([NULL,0,1,2,5]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result
            .rows
            .iter()
            .map(|r| r["bucket"].clone())
            .collect::<Vec<_>>(),
        vec![json!(null), json!(0), json!(1), json!(3), json!(4)]
    );
    let result = db
        .query(
            "p",
            "SELECT RANGE_BUCKET('b',['a','c']) AS s, RANGE_BUCKET(1,[]) AS z",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0], json!({"s":1,"z":0}));
    for bounds in ["[2,1]", "[NULL,2]", "[1.0,CAST('NaN' AS FLOAT64)]"] {
        assert!(
            db.query("p", &format!("SELECT RANGE_BUCKET(1,{bounds})"), &json!({}))
                .is_err()
        );
    }
}
