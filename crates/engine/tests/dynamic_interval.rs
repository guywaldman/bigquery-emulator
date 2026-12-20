use bq_engine::Engine;
use serde_json::json;

#[test]
fn timestamp_add_dynamic_interval() {
    let engine = Engine::open(None).unwrap();
    for part in ["DAY", "SECOND"] {
        let sql = format!(
            "SELECT TIMESTAMP_ADD(TIMESTAMP '2025-01-01 00:00:00.123456 UTC', INTERVAL x {part}) AS ts FROM UNNEST([0,1,2]) AS x ORDER BY x"
        );
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows.len(), 3);
        assert_ne!(result.rows[0]["ts"], result.rows[1]["ts"]);
        assert_ne!(result.rows[1]["ts"], result.rows[2]["ts"]);
    }
}

#[test]
fn time_from_timestamp() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            r#"SELECT TIME(TIMESTAMP "2016-12-05 12:41:09") AS value"#,
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["value"], "12:41:09");
}

#[test]
fn interval_expression_constructor() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT n, EXTRACT(DAY FROM INTERVAL 10 * n + 5 DAY) AS days, EXTRACT(YEAR FROM INTERVAL n YEAR) AS years FROM UNNEST([NULL, 0, 1, -2]) n ORDER BY n NULLS FIRST";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"n":null,"days":null,"years":null}),
            json!({"n":-2,"days":-15,"years":-2}),
            json!({"n":0,"days":5,"years":0}),
            json!({"n":1,"days":15,"years":1})
        ]
    );
    let params = json!({"queryParameters":[{"name":"n", "parameterType":{"type":"INT64"}, "parameterValue":{"value":"-2"}}]});
    let result = engine.query("p", "SELECT DATE_ADD(DATE '2024-01-20', INTERVAL MOD(@n, 10) * 2 + 1 DAY) AS d, EXTRACT(MONTH FROM INTERVAL (@n + 1) * 2 MONTH) AS m", &params).unwrap();
    assert_eq!(result.rows, vec![json!({"d":"2024-01-17", "m":-2})]);
    let result = engine
        .query(
            "p",
            "SELECT EXTRACT(DAY FROM INTERVAL -- keep comment\n @n + 1 DAY) AS d",
            &params,
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"d":-1})]);
    for sql in [
        "SELECT INTERVAL 1.5 * 2 DAY",
        "SELECT INTERVAL TRUE DAY",
        "SELECT INTERVAL v + 1 DAY FROM (SELECT 1.5 AS v) WHERE FALSE",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn interval_construction_enforces_component_bounds() {
    let engine = Engine::open(None).unwrap();
    for sql in [
        "SELECT INTERVAL 10000 YEAR",
        "SELECT INTERVAL -10000 YEAR",
        "SELECT INTERVAL 3660000 DAY",
        "SELECT INTERVAL -3660000 DAY",
        "SELECT INTERVAL 87840000 HOUR",
        "SELECT INTERVAL -87840000 HOUR",
        "SELECT MAKE_INTERVAL(year => 10000)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_ok(), "{sql}");
    }
    let error = engine
        .query(
            "p",
            "SELECT MAKE_INTERVAL(year => 10000, month => 1)",
            &json!({}),
        )
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains("Interval field months '120001' is out of range -120000 to 120000"),
        "{error}"
    );
    for sql in [
        "SELECT INTERVAL 10001 YEAR",
        "SELECT INTERVAL -10001 YEAR",
        "SELECT INTERVAL 3660001 DAY",
        "SELECT INTERVAL -3660001 DAY",
        "SELECT INTERVAL 87840001 HOUR",
        "SELECT INTERVAL -87840001 HOUR",
        "SELECT MAKE_INTERVAL(year => 10000, month => 1)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}
