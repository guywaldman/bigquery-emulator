use bq_engine::Engine;
use serde_json::json;

#[test]
fn window_function_arguments_are_validated() {
    let e = Engine::open(None).unwrap();
    for function in ["LAG", "LEAD"] {
        for offset in ["-1", "CAST(NULL AS INT64)"] {
            let sql =
                format!("SELECT {function}(x, {offset}) OVER (ORDER BY x) FROM UNNEST([1,2]) x");
            assert!(e.query("p", &sql, &json!({})).is_err(), "{sql}");
        }
    }
    for n in ["-1", "0", "CAST(NULL AS INT64)"] {
        for function in [format!("NTH_VALUE(x, {n})"), format!("NTILE({n})")] {
            let sql = format!("SELECT {function} OVER (ORDER BY x) FROM UNNEST([1,2]) x");
            assert!(e.query("p", &sql, &json!({})).is_err(), "{sql}");
        }
    }
    let sql = "SELECT LAG(x, @n) OVER (ORDER BY x) AS v FROM UNNEST([1,2]) x ORDER BY x";
    assert_eq!(
        e.query("p", "SELECT LAG(x) OVER (ORDER BY x) AS lagged, LEAD(x) OVER (ORDER BY x) AS lead FROM UNNEST([1,2]) x ORDER BY x", &json!({})).unwrap().rows,
        vec![json!({"lagged":null,"lead":2}), json!({"lagged":1,"lead":null})]
    );
    for (value, expected) in [
        ("-1", None),
        ("1", Some(vec![json!({"v":null}), json!({"v":1})])),
    ] {
        let cfg = json!({"queryParameters":[{"name":"n","parameterType":{"type":"INT64"},"parameterValue":{"value":value}}]});
        let result = e.query("p", sql, &cfg);
        match expected {
            Some(rows) => assert_eq!(result.unwrap().rows, rows),
            None => assert!(result.is_err()),
        }
    }
    let sql = "SELECT x, LAG(x, 0) OVER (ORDER BY x) AS lagged, LEAD(x, 1, 9) OVER (ORDER BY x) AS lead, NTH_VALUE(x, 1) OVER (ORDER BY x) AS nth, NTILE(2) OVER (ORDER BY x) AS bucket FROM UNNEST([1,2]) x ORDER BY x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"x":1,"lagged":1,"lead":2,"nth":1,"bucket":1}),
            json!({"x":2,"lagged":2,"lead":9,"nth":1,"bucket":2})
        ]
    );
    let sql = "SELECT NTH_VALUE(x, 1 IGNORE NULLS) OVER (ORDER BY i ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) AS ignored, NTH_VALUE(x, 1 RESPECT NULLS) OVER (ORDER BY i ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) AS respected FROM UNNEST([NULL,1]) x WITH OFFSET i ORDER BY i";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"ignored":1,"respected":null}),
            json!({"ignored":1,"respected":null})
        ]
    );
}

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
