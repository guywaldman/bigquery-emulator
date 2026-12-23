use bq_engine::Engine;
use serde_json::json;

#[test]
fn catalog_insert_and_query() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"id","type":"INTEGER"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"id":1}), json!({"id":2})])
        .unwrap();
    let result = engine.read_table("p", "d", "t", 1, 1).unwrap();
    assert_eq!(result.total_rows, 2);
    assert_eq!(result.rows, vec![json!({"id":2})]);
    let result = engine
        .query("p", "SELECT COUNT(*) AS n FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["n"], 2);
}

#[test]
fn parameters_and_external_access() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT @x + @x AS n", &json!({"queryParameters":[{"name":"x","parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]})).unwrap();
    assert_eq!(result.rows[0]["n"], 4);
    assert!(
        engine
            .query("p", "SET enable_external_access=true", &json!({}))
            .is_err()
    );
}

#[test]
fn ddl_and_api_share_tables() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query("p", "CREATE TABLE `p.d.t` (id BIGINT)", &json!({}))
        .unwrap();
    engine
        .insert("p", "d", "t", &[json!({"id":9223372036854775807_i64})])
        .unwrap();
    let result = engine
        .query("p", "SELECT id FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["id"], 9223372036854775807_i64);
    assert_eq!(engine.list_tables("p", "d").unwrap().len(), 1);
    engine.query("p", "DROP TABLE `p.d.t`", &json!({})).unwrap();
    assert!(engine.get_table("p", "d", "t").is_err());
}

#[test]
fn unquoted_tables_and_default_dataset() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query("p", "CREATE TABLE d.t (id BIGINT)", &json!({}))
        .unwrap();
    engine
        .query("p", "INSERT INTO p.d.t VALUES (7)", &json!({}))
        .unwrap();
    let result = engine
        .query(
            "p",
            "SELECT id FROM t",
            &json!({"defaultDataset":{"datasetId":"d"}}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["id"], 7);
}

#[test]
fn persistence_and_atomic_insert() {
    let path = std::env::temp_dir().join(format!(
        "bq-engine-{}-{}.duckdb",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let engine = Engine::open(Some(&path)).unwrap();
        let dataset = json!({"datasetReference":{"datasetId":"d"}});
        engine.create_dataset("p", dataset.clone()).unwrap();
        assert!(matches!(
            engine.create_dataset("p", dataset),
            Err(bq_engine::Error::Conflict(_))
        ));
        let table = json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"id","type":"INTEGER","mode":"REQUIRED"}]}});
        engine.create_table("p", "d", table.clone()).unwrap();
        assert!(matches!(
            engine.create_table("p", "d", table),
            Err(bq_engine::Error::Conflict(_))
        ));
        assert!(
            engine
                .insert("p", "d", "t", &[json!({"id":1}), json!({"id":null})])
                .is_err()
        );
        assert_eq!(
            engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
            0
        );
        engine.insert("p", "d", "t", &[json!({"id":2})]).unwrap();
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        assert!(engine.get_dataset("p", "d").is_ok());
        assert_eq!(
            engine.read_table("p", "d", "t", 0, 10).unwrap().rows,
            vec![json!({"id":2})]
        );
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn appender_converts_text_to_numeric_and_date() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"id","type":"INTEGER"},{"name":"date","type":"DATE"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"id":"123","date":"2020-01-01"})])
        .unwrap();
    let result = engine.read_table("p", "d", "t", 0, 10).unwrap();
    assert_eq!(result.rows[0]["id"], 123);
    assert_eq!(result.rows[0]["date"], "2020-01-01");
}

#[test]
fn sql_names_parameters_and_comments() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset(
            "p",
            serde_json::json!({"datasetReference":{"datasetId":"d"}}),
        )
        .unwrap();
    engine.create_table("p", "d", serde_json::json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[serde_json::json!({"n": 4})])
        .unwrap();
    let config = serde_json::json!({"defaultDataset":{"datasetId":"d"},"queryParameters":[{"name":"v","parameterType":{"type":"INT64"},"parameterValue":{"value":"4"}}]});
    let result = engine.query("p", "WITH x AS (SELECT n FROM `p.d.t` WHERE n = @v /* FROM ignored @no */) SELECT n, '@ignored' AS s FROM x -- FROM ignored @no\n", &config).unwrap();
    assert_eq!(result.rows, vec![serde_json::json!({"n":4,"s":"@ignored"})]);
    let result = engine
        .query("p", "SELECT SAFE_CAST('bad' AS INT64) AS n FROM t", &config)
        .unwrap();
    assert_eq!(result.rows, vec![serde_json::json!({"n":null})]);
}

#[test]
fn flat_type_wire_values() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"t"},"schema":{"fields":[
                {"name":"b","type":"BYTES"}, {"name":"ts","type":"TIMESTAMP"},
                {"name":"n","type":"NUMERIC"}, {"name":"date","type":"DATE"},
                {"name":"dt","type":"DATETIME"}, {"name":"flag","type":"BOOL"}
            ]}}),
        )
        .unwrap();
    engine.insert("p", "d", "t", &[json!({
        "b":"AP8BYWJj", "ts":"1969-12-31T23:59:59.500000Z", "n":"12345678901234567890123456789.123456789",
        "date":"2024-01-02", "dt":"2024-01-02T03:04:05.123456", "flag":true
    })]).unwrap();
    let result = engine
        .query("p", "SELECT * FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["b"], "AP8BYWJj");
    assert_eq!(result.rows[0]["ts"], "-0.500000000");
    assert_eq!(
        result.rows[0]["n"],
        "12345678901234567890123456789.123456789"
    );
    assert_eq!(result.rows[0]["date"], "2024-01-02");
    assert_eq!(result.rows[0]["dt"], "2024-01-02T03:04:05.123456");
    assert_eq!(result.rows[0]["flag"], true);
    assert!(
        engine
            .insert("p", "d", "t", &[json!({"b":"invalid!"})])
            .is_err()
    );
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
        1
    );
}
#[test]
fn query_result_names_preserve_distinct_values() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT 1 AS a, 2 AS a, 3 AS a_1, 4, 5 + 6",
            &serde_json::json!({}),
        )
        .unwrap();
    let fields = result.schema["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["a", "a_2", "a_1", "f3_", "f4_"]
    );
    assert_eq!(result.rows[0]["a"], 1);
    assert_eq!(result.rows[0]["a_2"], 2);
    assert_eq!(result.rows[0]["a_1"], 3);
    assert_eq!(result.rows[0]["f3_"], 4);
    assert_eq!(result.rows[0]["f4_"], 11);
}
