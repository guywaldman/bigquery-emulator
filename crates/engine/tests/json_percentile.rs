use bq_engine::Engine;
use serde_json::json;

#[test]
fn json_set_creates_and_pads_paths_in_order() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("JSON_SET(JSON '[1]', '$[3]', 42)", "[1,null,null,42]"),
        (
            "JSON_SET(JSON '{}', '$.x[2].y', 42)",
            "{\"x\":[null,null,{\"y\":42}]}",
        ),
        (
            "JSON_SET(JSON '{}', '$.x', JSON '[]', '$.x[2]', 42)",
            "{\"x\":[null,null,42]}",
        ),
        (
            "JSON_SET(JSON '{}', '$.a', 1, '$.b', 2)",
            "{\"a\":1,\"b\":2}",
        ),
        ("JSON_SET(JSON '{\"a\":1}', '$.a.x', 2)", "{\"a\":1}"),
        ("JSON_SET(JSON '[1]', '$[1]', 2)", "[1,2]"),
        (
            "JSON_SET(JSON '{}', '$.x', 2, create_if_missing => FALSE)",
            "{}",
        ),
        ("JSON_SET(JSON 'null', '$.x', 1)", "{\"x\":1}"),
        ("JSON_SET(JSON '{\"x\":1}', NULL, 2)", "{\"x\":1}"),
        (
            "JSON_SET(JSON '{\"x\":1}', '$.x', 2, create_if_missing => NULL)",
            "{\"x\":1}",
        ),
        (
            "JSON_SET(JSON '{\"x\":1}', '$.x', JSON 'null')",
            "{\"x\":null}",
        ),
    ] {
        let out = e
            .query(
                "p",
                &format!("SELECT {sql} AS v, TYPEOF({sql}) AS t"),
                &json!({}),
            )
            .unwrap();
        assert_eq!(out.rows[0]["v"], expected, "{sql}");
        assert_eq!(out.rows[0]["t"], "JSON");
        assert_eq!(out.schema["fields"][0]["type"], "JSON");
    }
    assert!(
        e.query(
            "p",
            "SELECT JSON_SET(JSON '[]', '$[1000001]', 1)",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn percentile_null_treatment_and_boundaries() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER() AS c, PERCENTILE_DISC(x, 0.5 RESPECT NULLS) OVER() AS d, PERCENTILE_CONT(x, 0.5 IGNORE NULLS) OVER() AS ci, PERCENTILE_DISC(x, 0.5 IGNORE NULLS) OVER() AS di FROM UNNEST([NULL,2,4,6]) x";
    let out = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(out.rows[0], json!({"c":3.0,"d":2,"ci":4.0,"di":4}));
    assert_eq!(out.schema["fields"][0]["type"], "FLOAT");
    assert_eq!(out.schema["fields"][1]["type"], "INTEGER");
    let out = e.query("p", "SELECT DISTINCT PERCENTILE_CONT(x, 0 RESPECT NULLS) OVER() AS lo, PERCENTILE_DISC(x, 1 RESPECT NULLS) OVER() AS hi FROM UNNEST([NULL,2,4,6]) x", &json!({})).unwrap();
    assert!(out.rows[0]["lo"].is_null());
    assert_eq!(out.rows[0]["hi"], 6);
    let out = e.query("p", "SELECT DISTINCT PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER() AS c, PERCENTILE_DISC(x, 0.5 RESPECT NULLS) OVER() AS d FROM UNNEST([NULL,NULL]) x", &json!({})).unwrap();
    assert!(out.rows[0]["c"].is_null() && out.rows[0]["d"].is_null());
    let out = e.query("p", "SELECT DISTINCT PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER() AS c, PERCENTILE_DISC(x, 0.5 RESPECT NULLS) OVER() AS d, PERCENTILE_CONT(x, 0.5) OVER() AS default_c, PERCENTILE_DISC(x, 0.5) OVER() AS default_d FROM UNNEST([NULL,2]) x", &json!({})).unwrap();
    assert_eq!(
        out.rows[0],
        json!({"c":2.0,"d":null,"default_c":2.0,"default_d":2})
    );
    let out = e.query("p", "WITH t AS (SELECT 1 g, NULL x UNION ALL SELECT 1, 2 UNION ALL SELECT 2, 4 UNION ALL SELECT 2, 6) SELECT DISTINCT g, PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER(PARTITION BY g) AS c FROM t ORDER BY g", &json!({})).unwrap();
    assert_eq!(
        out.rows,
        vec![json!({"g":1,"c":2.0}), json!({"g":2,"c":5.0})]
    );
    let out = e.query("p", "SELECT DISTINCT TYPEOF(PERCENTILE_CONT(x, NUMERIC '0.5' RESPECT NULLS) OVER()) AS t FROM UNNEST([NUMERIC '1', NUMERIC '3']) x", &json!({})).unwrap();
    assert_eq!(out.rows[0]["t"], "NUMERIC");
}
