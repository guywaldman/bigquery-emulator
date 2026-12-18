use serde_json::json;

#[test]
fn large_structured_membership() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for n in [17, 32, 65, 256] {
        let values = (0..n)
            .map(|i| format!("STRUCT({i} AS different, 2 AS name)"))
            .collect::<Vec<_>>()
            .join(",");
        for (lhs, expected) in [
            (format!("STRUCT({} AS a, 2 AS b)", n - 1), json!(true)),
            ("STRUCT(-1 AS a, 2 AS b)".to_string(), json!(false)),
            ("STRUCT(NULL AS a, 2 AS b)".to_string(), json!(null)),
        ] {
            for (op, expected) in [
                ("IN", expected.clone()),
                (
                    "NOT IN",
                    expected.as_bool().map(|v| json!(!v)).unwrap_or(json!(null)),
                ),
            ] {
                let sql = format!("SELECT {lhs} {op} ({values}) AS v");
                let result = engine
                    .query("p", &sql, &json!({}))
                    .unwrap_or_else(|e| panic!("{n}: {e}"));
                assert_eq!(result.rows[0]["v"], expected, "{n} {op}");
            }
        }
    }
    let values = (0..32).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT BIGNUMERIC '1.00000000000000000000000000000000000001' IN ({values}, BIGNUMERIC '1.00000000000000000000000000000000000001') AS v"
    );
    assert_eq!(
        engine.query("p", &sql, &json!({})).unwrap().rows[0]["v"],
        true
    );
}
