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

#[test]
fn parameterized_numeric_rounding_and_overflow() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.n` (v NUMERIC(5,2))", &json!({}))
        .unwrap();
    let schema = e.get_table("p", "d", "n").unwrap()["schema"].clone();
    assert_eq!(schema["fields"][0]["precision"], "5");
    assert_eq!(schema["fields"][0]["scale"], "2");
    e.query(
        "p",
        "INSERT INTO `p.d.n` VALUES (1.125), (-1.125)",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query("p", "SELECT v FROM `p.d.n` ORDER BY v", &json!({}))
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":"-1.13"}), json!({"v":"1.13"})]);
    assert!(
        e.query("p", "INSERT INTO `p.d.n` VALUES (1000)", &json!({}))
            .is_err()
    );
    assert!(
        e.query("p", "INSERT INTO `p.d.n` VALUES (999.995)", &json!({}))
            .is_err()
    );
    assert_eq!(e.table_row_count("p", "d", "n").unwrap(), 2);
    e.create_table(
        "p",
        "d",
        json!({"tableReference":{"tableId":"n2"},"schema":schema}),
    )
    .unwrap();
    assert_eq!(e.get_table("p", "d", "n2").unwrap()["schema"], schema);
    e.write_job_rows(
        "p",
        "d",
        "n2",
        &schema,
        &[json!({"v":"1.125"})],
        &json!({"writeDisposition":"WRITE_APPEND"}),
    )
    .unwrap();
    let r = e.query("p", "SELECT v FROM `p.d.n2`", &json!({})).unwrap();
    assert_eq!(r.rows[0]["v"], "1.13");
    assert!(
        e.write_job_rows(
            "p",
            "d",
            "n2",
            &schema,
            &[json!({"v":"9999"})],
            &json!({"writeDisposition":"WRITE_APPEND"})
        )
        .is_err()
    );
    assert_eq!(e.table_row_count("p", "d", "n2").unwrap(), 1);
    assert!(e.create_table("p", "d", json!({"tableReference":{"tableId":"bad"},"schema":{"fields":[{"name":"x","type":"BIGNUMERIC","precision":"38"}]}})).is_err());
    assert!(
        e.query(
            "p",
            "CREATE TABLE `p.d.bad_sql` (v BIGNUMERIC(38))",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn parameterized_numeric_expressions_keep_numeric_semantics() {
    fn comparable(rows: Vec<serde_json::Value>) -> Vec<String> {
        rows.into_iter()
            .map(|row| {
                let text = row["value"].as_str().unwrap().to_owned();
                if text.contains('.') && text.parse::<f64>().is_ok() {
                    text.trim_end_matches('0').trim_end_matches('.').to_owned()
                } else {
                    text
                }
            })
            .collect()
    }
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.n` (v NUMERIC(5,2))", &json!({}))
        .unwrap();
    e.query("p", "INSERT INTO `p.d.n` VALUES (1.23), (2.34)", &json!({}))
        .unwrap();
    for expression in [
        "TYPEOF(v)",
        "v + NUMERIC '0.001'",
        "v * NUMERIC '2'",
        "v / NUMERIC '2'",
        "SUM(v) OVER ()",
        "AVG(v) OVER ()",
        "MIN(v) OVER ()",
        "MAX(v) OVER ()",
    ] {
        let parameterized = e
            .query(
                "p",
                &format!("SELECT {expression} AS value FROM `p.d.n` ORDER BY v"),
                &json!({}),
            )
            .unwrap_or_else(|e| panic!("{expression}: {e}"));
        let plain = e.query("p", &format!("SELECT {expression} AS value FROM UNNEST([NUMERIC '1.23',NUMERIC '2.34']) v ORDER BY v"), &json!({})).unwrap();
        assert_eq!(
            comparable(parameterized.rows),
            comparable(plain.rows),
            "{expression}"
        );
        assert_eq!(parameterized.schema, plain.schema, "{expression}");
    }
    for expression in ["SUM(v)", "SUM(DISTINCT v)", "AVG(v)", "MIN(v)", "MAX(v)"] {
        let parameterized = e
            .query(
                "p",
                &format!("SELECT {expression} AS value FROM `p.d.n`"),
                &json!({}),
            )
            .unwrap_or_else(|e| panic!("{expression}: {e}"));
        let plain = e
            .query(
                "p",
                &format!(
                    "SELECT {expression} AS value FROM UNNEST([NUMERIC '1.23',NUMERIC '2.34']) v"
                ),
                &json!({}),
            )
            .unwrap();
        assert_eq!(
            comparable(parameterized.rows),
            comparable(plain.rows),
            "{expression}"
        );
        assert_eq!(parameterized.schema, plain.schema, "{expression}");
    }
}

#[test]
fn nested_and_repeated_parameterized_numeric_writes() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"r","type":"RECORD","fields":[{"name":"x","type":"NUMERIC","precision":"5","scale":"2"}]},{"name":"a","type":"NUMERIC","mode":"REPEATED","precision":"5","scale":"2"}]});
    e.create_table(
        "p",
        "d",
        json!({"tableReference":{"tableId":"nested"},"schema":schema}),
    )
    .unwrap();
    e.insert(
        "p",
        "d",
        "nested",
        &[json!({"r":{"x":"1.125"},"a":["2.345","-3.455"]})],
    )
    .unwrap();
    let r = e
        .query("p", "SELECT r.x AS x, a FROM `p.d.nested`", &json!({}))
        .unwrap();
    assert_eq!(r.rows[0], json!({"x":"1.13","a":["2.35","-3.46"]}));
    assert!(
        e.insert("p", "d", "nested", &[json!({"r":{"x":"1000"},"a":[]})])
            .is_err()
    );
    assert!(
        e.insert("p", "d", "nested", &[json!({"r":{"x":"1"},"a":["1000"]})])
            .is_err()
    );
    assert_eq!(e.table_row_count("p", "d", "nested").unwrap(), 1);
    e.query(
        "p",
        "INSERT INTO `p.d.nested` VALUES (STRUCT(1.125 AS x), [2.345])",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query("p", "SELECT SUM(r.x) AS x FROM `p.d.nested`", &json!({}))
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.rows[0]["x"], "2.260000000");
    let mut changed = schema.clone();
    changed["fields"][0]["fields"][0]["scale"] = json!("1");
    assert!(
        e.update_table("p", "d", "nested", json!({"schema":changed}), false)
            .is_err()
    );
    assert_eq!(e.get_table("p", "d", "nested").unwrap()["schema"], schema);
}
