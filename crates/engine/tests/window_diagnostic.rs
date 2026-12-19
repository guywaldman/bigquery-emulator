use bq_engine::Engine;
use serde_json::json;

#[test]
fn negative_window_offsets_preserve_the_actual_backend_reason() {
    let e = Engine::open(None).unwrap();
    let cfg = json!({"queryParameters":[{"name":"n","parameterType":{"type":"INT64"},"parameterValue":{"value":"-1"}}]});
    for frame in ["ROWS", "RANGE"] {
        for boundary in [
            "@n PRECEDING AND CURRENT ROW",
            "CURRENT ROW AND @n FOLLOWING",
        ] {
            let sql = format!(
                "SELECT SUM(x) OVER (ORDER BY x {frame} BETWEEN {boundary}) AS v FROM UNNEST([1,2]) x"
            );
            let err = e.query("p", &sql, &cfg).err().unwrap();
            assert_eq!(
                err.to_string(),
                "Window frame offset for PRECEDING or FOLLOWING must be non-negative, but was -1",
                "{sql}"
            );
        }
    }
    let valid = json!({"queryParameters":[{"name":"n","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    let result = e.query("p", "SELECT SUM(x) OVER (ORDER BY x ROWS BETWEEN @n PRECEDING AND CURRENT ROW) AS v FROM UNNEST([1,2]) x ORDER BY x", &valid).unwrap();
    assert_eq!(result.rows, vec![json!({"v":1}), json!({"v":3})]);
    let err = e
        .query("p", "SELECT missing FROM UNNEST([1]) x WHERE x=1", &cfg)
        .err()
        .unwrap();
    assert!(!err.to_string().contains("Window frame"));
}
