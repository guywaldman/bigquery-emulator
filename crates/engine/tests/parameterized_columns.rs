use bq_engine::Engine;
use serde_json::json;

#[test]
fn sized_string_and_bytes_schema_and_writes() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.sql_t` (s STRING(2), b BYTES(2))",
        &json!({}),
    )
    .unwrap();
    let schema = e.get_table("p", "d", "sql_t").unwrap()["schema"].clone();
    assert_eq!(schema["fields"][0]["maxLength"], "2");
    assert_eq!(schema["fields"][1]["maxLength"], "2");
    e.query(
        "p",
        "INSERT INTO `p.d.sql_t` VALUES ('éa', b'ab')",
        &json!({}),
    )
    .unwrap();
    assert!(
        e.query(
            "p",
            "INSERT INTO `p.d.sql_t` VALUES ('abc', b'ab')",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "INSERT INTO `p.d.sql_t` VALUES ('ab', b'abc')",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(e.table_row_count("p", "d", "sql_t").unwrap(), 1);
    e.create_table(
        "p",
        "d",
        json!({"tableReference":{"tableId":"api_t"},"schema":schema}),
    )
    .unwrap();
    assert_eq!(e.get_table("p", "d", "api_t").unwrap()["schema"], schema);
    e.write_job_rows(
        "p",
        "d",
        "api_t",
        &schema,
        &[json!({"s":"ok","b":"YWI="})],
        &json!({"writeDisposition":"WRITE_APPEND"}),
    )
    .unwrap();
    assert!(
        e.write_job_rows(
            "p",
            "d",
            "api_t",
            &schema,
            &[json!({"s":"abc","b":"YWI="})],
            &json!({"writeDisposition":"WRITE_APPEND"})
        )
        .is_err()
    );
    assert!(e.update_table("p", "d", "api_t", json!({"schema":{"fields":[{"name":"s","type":"STRING","maxLength":"3"},{"name":"b","type":"BYTES","maxLength":"2"}]}}), false).is_err());
    assert_eq!(e.table_row_count("p", "d", "api_t").unwrap(), 1);
    assert!(
        e.query(
            "p",
            "INSERT INTO `p.d.api_t` VALUES ('abc', b'ab')",
            &json!({})
        )
        .is_err()
    );
    assert!(e.create_table("p", "d", json!({"tableReference":{"tableId":"bad"},"schema":{"fields":[{"name":"x","type":"INTEGER","maxLength":"2"}]}})).is_err());
    e.query(
        "p",
        "CREATE TABLE `p.d.required_t` (s STRING(2) NOT NULL)",
        &json!({}),
    )
    .unwrap();
    assert_eq!(
        e.get_table("p", "d", "required_t").unwrap()["schema"]["fields"][0]["mode"],
        "REQUIRED"
    );
    assert!(
        e.query(
            "p",
            "CREATE TABLE `p.d.nested_t` (a ARRAY<STRING(2)>)",
            &json!({})
        )
        .is_err()
    );
}
