use bq_engine::Engine;
use serde_json::json;

#[test]
fn double_quoted_temporal_formats() {
    let e = Engine::open(None).unwrap();
    for (sql, expected, typ) in [
        (
            r#"SELECT PARSE_DATE("%m-%d","02-03") AS v"#,
            json!("1970-02-03"),
            "DATE",
        ),
        (
            r#"SELECT UNIX_MICROS(PARSE_TIMESTAMP("%F %H:%M:%E6S","1970-01-01 00:00:00.123456")) AS v"#,
            json!(123456),
            "INTEGER",
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
        assert_eq!(r.schema["fields"][0]["type"], typ);
    }
}
