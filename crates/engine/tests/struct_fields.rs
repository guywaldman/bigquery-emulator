use serde_json::json;

#[test]
fn quoted_struct_fields() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT STRUCT(1 AS `foo bar`).`foo bar` AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["v"], 1);
    let result = engine.query("p", "WITH t AS (SELECT STRUCT(STRUCT(2 AS `inner field`) AS `outer field`) AS s) SELECT s.`outer field`.`inner field` AS v FROM t", &json!({})).unwrap();
    assert_eq!(result.rows[0]["v"], 2);
}

#[test]
fn typed_struct_arrays() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT ARRAY<STRUCT<x INT64>>[STRUCT(1 AS x)][OFFSET(0)].x AS v",
            json!(1),
        ),
        (
            "SELECT ARRAY_LENGTH(ARRAY<STRUCT<x INT64>>[]) AS v",
            json!(0),
        ),
        (
            "SELECT ARRAY<STRUCT<x STRUCT<y INT64>>>[STRUCT(STRUCT(3 AS y) AS x)][OFFSET(0)].x.y AS v",
            json!(3),
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
}
