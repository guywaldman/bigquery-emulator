use serde_json::json;

#[test]
fn positional_struct_equality() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT STRUCT(1 AS a, 'x' AS b) = STRUCT(1 AS c, 'x' AS d) AS v",
            json!(true),
        ),
        (
            "SELECT STRUCT(NULL AS a, 1 AS b) = STRUCT(NULL AS c, 2 AS d) AS v",
            json!(false),
        ),
        (
            "SELECT STRUCT(NULL AS a, 1 AS b) = STRUCT(NULL AS c, 1 AS d) AS v",
            json!(null),
        ),
        (
            "SELECT STRUCT(STRUCT(1 AS a) AS x) = STRUCT(STRUCT(1 AS b) AS y) AS v",
            json!(true),
        ),
        (
            "SELECT STRUCT(CAST('1.000' AS BIGNUMERIC) AS a) = STRUCT(1 AS b) AS v",
            json!(true),
        ),
        (
            "SELECT STRUCT(CAST('1.00000000000000000001' AS BIGNUMERIC) AS a) = STRUCT(CAST('1' AS BIGNUMERIC) AS b) AS v",
            json!(false),
        ),
        (
            "SELECT STRUCT(CAST('1.00' AS DECIMAL(4,2)) AS a) = STRUCT(1 AS b) AS v",
            json!(true),
        ),
        (
            "SELECT STRUCT(CAST('2.00000' AS DECIMAL(9,5)) AS a) = STRUCT(CAST('2.0' AS DECIMAL(3,1)) AS b) AS v",
            json!(true),
        ),
        (
            "SELECT STRUCT(CAST('1234567890.0' AS DECIMAL(12,1)) AS a) = STRUCT(1234567890 AS b) AS v",
            json!(true),
        ),
        (
            "SELECT STRUCT(CAST('9007199254740992.000000001' AS DECIMAL(38,9)) AS a) = STRUCT(CAST('9007199254740992.000000002' AS DECIMAL(38,9)) AS b) AS v",
            json!(false),
        ),
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
    for sql in [
        "SELECT STRUCT(1 AS a) = STRUCT('1' AS b)",
        "SELECT STRUCT([1] AS a) = STRUCT([1] AS b)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn positional_access_resolves_nested_and_mixed_columns() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql =
        "WITH t AS (SELECT STRUCT(STRUCT(11 AS n, 'a' AS s) AS x, TRUE AS y) AS r, [7,8] AS a)
        SELECT 'é' AS label, r[OFFSET(0)][ORDINAL(1)] AS n, a[OFFSET(0)] AS i,
               r[1] AS flag, r[ORDINAL(1)][1] AS s FROM t";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"label":"é","n":11,"i":7,"flag":true,"s":"a"})
    );
}
