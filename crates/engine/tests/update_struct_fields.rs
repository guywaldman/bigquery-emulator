use bq_engine::Engine;
use serde_json::json;

#[test]
fn insert_struct_fields_use_ordinal_positions() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.t` (id INT64, s STRUCT<a INT64,b INT64>)",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "INSERT INTO `p.d.t` VALUES (1,STRUCT(10 AS b,20 AS a)), (2,STRUCT(30,40))",
        &json!({}),
    )
    .unwrap();
    let result = e
        .query("p", "SELECT id,s FROM `p.d.t` ORDER BY id", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"id":1,"s":{"a":10,"b":20}}),
            json!({"id":2,"s":{"a":30,"b":40}})
        ]
    );
    assert!(
        e.query(
            "p",
            "INSERT INTO `p.d.t` VALUES (3,STRUCT(1 AS a,2 AS b,3 AS c))",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT COUNT(*) AS n FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":2})]
    );
    e.query(
        "p",
        "INSERT INTO `p.d.t` SELECT 3,STRUCT(50 AS b,60 AS a)",
        &json!({}),
    )
    .unwrap();
    assert_eq!(
        e.query("p", "SELECT s FROM `p.d.t` WHERE id=3", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"s":{"a":50,"b":60}})]
    );
}

#[test]
fn many_struct_value_rows_preserve_positions_and_reject_trailing_syntax() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.t` (id INT64, s STRUCT<a INT64,b INT64>)",
        &json!({}),
    )
    .unwrap();
    let rows = (0..1200)
        .map(|i| {
            if i % 2 == 0 {
                format!("({i},STRUCT({i} AS b,{} AS a))", i + 1)
            } else {
                format!("({i},STRUCT({i},{}))", i + 1)
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    e.query(
        "p",
        &format!("INSERT INTO `p.d.t` VALUES {rows}"),
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT COUNT(*) AS n, SUM(s.a) AS a, SUM(s.b) AS b FROM `p.d.t`",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"n":1200,"a":719400,"b":720600})]);
    assert!(e.query("p", "INSERT INTO `p.d.t` VALUES (1200,STRUCT(1 AS a,2 AS b)), (1201,STRUCT(3 AS a,4 AS b)) nonsense", &json!({})).is_err());
    assert_eq!(
        e.query("p", "SELECT COUNT(*) AS n FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":1200})]
    );
    let rows = (0..129)
        .map(|i| {
            if i == 0 || i == 128 {
                format!("({},STRUCT(? AS a,NULL AS b))", i + 1200)
            } else {
                format!("({},STRUCT({i} AS b,{i} AS a))", i + 1200)
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let config = json!({"queryParameters":[
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"7"}},
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"9"}}
    ]});
    e.query("p", &format!("INSERT INTO `p.d.t` VALUES {rows}"), &config)
        .unwrap();
    let r = e
        .query(
            "p",
            "SELECT id,s.a,s.b FROM `p.d.t` WHERE id IN (1200,1328) ORDER BY id",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"id":1200,"a":7,"b":null}),
            json!({"id":1328,"a":9,"b":null})
        ]
    );
    let mut bad = (0..128)
        .map(|i| format!("({},STRUCT(1 AS a,2 AS b))", i + 2000))
        .collect::<Vec<_>>();
    bad.push("(3000,STRUCT(1 AS a,2 AS b,3 AS c))".into());
    assert!(
        e.query(
            "p",
            &format!("INSERT INTO `p.d.t` VALUES {}", bad.join(",")),
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT COUNT(*) AS n FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":1329})]
    );
}

#[test]
fn updates_struct_fields_atomically() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.t` (id INT64, s STRUCT<a INT64, b INT64, n STRUCT<x INT64, y INT64>>)",
        &json!({}),
    )
    .unwrap();
    e.query("p", "INSERT INTO `p.d.t` VALUES (1, STRUCT(1 AS a, 2 AS b, STRUCT(3 AS x, 4 AS y) AS n)), (2, NULL)", &json!({})).unwrap();
    e.query(
        "p",
        "UPDATE `p.d.t` SET s.a = s.b, s.b = s.a, s.n.x = 8 WHERE id = 1",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT s.a, s.b, s.n.x, s.n.y FROM `p.d.t` WHERE id = 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0], json!({"a":2,"b":1,"x":8,"y":4}));
    assert!(
        e.query("p", "UPDATE `p.d.t` SET s.a = 9 WHERE TRUE", &json!({}))
            .is_err()
    );
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET s.missing = 9 WHERE id = 1",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET s.n = NULL, s.n.x = 9 WHERE id = 1",
            &json!({})
        )
        .is_err()
    );
    let r = e
        .query("p", "SELECT s.a FROM `p.d.t` WHERE id = 1", &json!({}))
        .unwrap();
    assert_eq!(r.rows[0], json!({"a":2}));
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET s.a = '123' WHERE id = 1",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET s.n = STRUCT(100 AS x, 200 AS other) WHERE id = 1",
            &json!({})
        )
        .is_err()
    );
    e.query(
        "p",
        "UPDATE `p.d.t` SET s.a = NULL WHERE id = 1",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query("p", "SELECT s.a FROM `p.d.t` WHERE id = 1", &json!({}))
        .unwrap();
    assert_eq!(r.rows[0], json!({"a":null}));
    let params = json!({"queryParameters":[
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"11"}},
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"12"}},
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"13"}}
    ]});
    e.query(
        "p",
        "UPDATE `p.d.t` SET s.b = ?, id = ?, s.a = ? WHERE id = 1",
        &params,
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT id, s.a, s.b FROM `p.d.t` WHERE id = 12",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0], json!({"id":12,"a":13,"b":11}));
    e.query(
        "p",
        "UPDATE `p.d.t` SET s.n = NULL WHERE id = 12",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query("p", "SELECT s FROM `p.d.t` WHERE id = 12", &json!({}))
        .unwrap();
    assert_eq!(r.rows[0], json!({"s":{"a":13,"b":11,"n":null}}));
}

#[test]
fn updates_json_fields_and_rejects_incompatible_paths() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.j` (id INT64, j JSON)", &json!({}))
        .unwrap();
    e.query(
        "p",
        "INSERT INTO `p.d.j` VALUES (1, JSON '{}'), (2, JSON '{\"a\":1}'), (3, NULL)",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "UPDATE `p.d.j` SET j.a.b = 7, j.x = JSON 'true' WHERE id = 1",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id = 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0], json!({"v":"{\"a\":{\"b\":7},\"x\":true}"}));
    let error = e
        .query(
            "p",
            "UPDATE `p.d.j` SET j.a.b = 8 WHERE id IN (1,2)",
            &json!({}),
        )
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "Cannot SET field of non-object JSON value"
    );
    let error = e
        .query("p", "UPDATE `p.d.j` SET j[0] = 8 WHERE id = 1", &json!({}))
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "Cannot SET array offset of non-array JSON value"
    );
    for (sql, expected) in [
        (
            "UPDATE `p.d.j` SET j[NULL] = 8 WHERE id = 1",
            "Cannot SET a NULL offset of JSON",
        ),
        (
            "UPDATE `p.d.j` SET j[-1] = 8 WHERE id = 1",
            "Cannot SET negative offset of JSON array: -1",
        ),
    ] {
        assert_eq!(
            e.query("p", sql, &json!({})).err().unwrap().to_string(),
            expected
        );
    }
    e.query("p", "UPDATE `p.d.j` SET j[-1] = 8 WHERE FALSE", &json!({}))
        .unwrap();
    for (value, expected) in [
        (json!(null), "Cannot SET a NULL offset of JSON"),
        (json!("-2"), "Cannot SET negative offset of JSON array: -2"),
    ] {
        let config = json!({"queryParameters":[{"name":"offset", "parameterType":{"type":"INT64"}, "parameterValue":{"value":value}}]});
        let error = e
            .query(
                "p",
                "UPDATE `p.d.j` SET j[@offset] = 8 WHERE id = 1",
                &config,
            )
            .err()
            .unwrap();
        assert_eq!(error.to_string(), expected);
    }
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id = 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0], json!({"v":"{\"a\":{\"b\":7},\"x\":true}"}));
    e.query(
        "p",
        "UPDATE `p.d.j` SET j.A = 1, j.a.c = 2 WHERE id = 1",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id = 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows[0],
        json!({"v":"{\"A\":1,\"a\":{\"b\":7,\"c\":2},\"x\":true}"})
    );
    e.query("p", "INSERT INTO `p.d.j` VALUES (4, JSON '{\"large\":9007199254740993,\"fraction\":1.234567890123456789}')", &json!({})).unwrap();
    e.query(
        "p",
        "UPDATE `p.d.j` SET j.flag = TRUE WHERE id = 4",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT CAST(j AS STRING) AS v FROM `p.d.j` WHERE id = 4",
            &json!({}),
        )
        .unwrap();
    assert!(
        r.rows[0]["v"]
            .as_str()
            .unwrap()
            .contains("9007199254740993")
    );
    assert!(
        r.rows[0]["v"]
            .as_str()
            .unwrap()
            .contains("1.234567890123456789")
    );
    e.query(
        "p",
        "UPDATE `p.d.j` SET j.a.b = NULL WHERE id = 1",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id = 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows[0],
        json!({"v":"{\"A\":1,\"a\":{\"c\":2},\"x\":true}"})
    );
    e.query(
        "p",
        "UPDATE `p.d.j` SET j.a.b = JSON 'null' WHERE id = 1",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id = 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows[0],
        json!({"v":"{\"A\":1,\"a\":{\"b\":null,\"c\":2},\"x\":true}"})
    );
    e.query(
        "p",
        "UPDATE `p.d.j` SET j.absent = NULL WHERE id = 3",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT j IS NULL AS is_null FROM `p.d.j` WHERE id = 3",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0], json!({"is_null":true}));
    e.query("p", "UPDATE `p.d.j` SET j.a = 9 WHERE id = 3", &json!({}))
        .unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id = 3",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0], json!({"v":"{\"a\":9}"}));
}

#[test]
fn mixed_scalar_default_and_struct_assignment() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.t` (id INT64 DEFAULT 7, s STRUCT<a INT64>)",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "INSERT INTO `p.d.t` VALUES (1, STRUCT(1 AS a))",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "UPDATE `p.d.t` SET id = DEFAULT, s.a = 2 WHERE id = 1",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query("p", "SELECT id, s.a FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(r.rows[0], json!({"id":7,"a":2}));
}

#[test]
fn updates_json_subscripts_atomically() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.j` (id INT64, j JSON)", &json!({}))
        .unwrap();
    e.query(
        "p",
        "INSERT INTO `p.d.j` VALUES (1, JSON '{}'), (2, JSON '[1,2,3]'), (3, JSON '1')",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "UPDATE `p.d.j` SET j['a'][2].v = 7 WHERE id = 1",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id=1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["v"], "{\"a\":[null,null,{\"v\":7}]}");
    e.query(
        "p",
        "UPDATE `p.d.j` SET j[0] = NULL, j[1] = NULL WHERE id = 2",
        &json!({}),
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id=2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["v"], "[3]");
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.j` SET j[0] = 9 WHERE id IN (2,3)",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j` WHERE id=2",
            &json!({})
        )
        .unwrap()
        .rows[0]["v"],
        "[3]"
    );
}

#[test]
fn json_subscript_updates_keep_positional_parameter_order() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.j` (id INT64, j JSON)", &json!({}))
        .unwrap();
    e.query("p", "INSERT INTO `p.d.j` VALUES (1, JSON '{}')", &json!({}))
        .unwrap();
    let params = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"11"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"22"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    e.query(
        "p",
        "UPDATE `p.d.j` SET j['a'] = ?, j['b'] = ? WHERE id = ?",
        &params,
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j`",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["v"], "{\"a\":11,\"b\":22}");
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.j` SET j[1000001] = 1 WHERE id=1",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j`",
            &json!({})
        )
        .unwrap()
        .rows[0]["v"],
        "{\"a\":11,\"b\":22}"
    );
}

#[test]
fn json_parameter_indices_preserve_bindings_and_reject_overlap() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.j` (id INT64, j JSON)", &json!({}))
        .unwrap();
    e.query("p", "INSERT INTO `p.d.j` VALUES (1, JSON '[]')", &json!({}))
        .unwrap();
    let named = json!({"queryParameters":[{"name":"a","parameterType":{"type":"INT64"},"parameterValue":{"value":"0"}},{"name":"b","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    e.query(
        "p",
        "UPDATE `p.d.j` SET j[@a].v = 11, j[@b].v = 22 WHERE id=1",
        &named,
    )
    .unwrap();
    assert_eq!(
        e.query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j`",
            &json!({})
        )
        .unwrap()
        .rows[0]["v"],
        "[{\"v\":11},{\"v\":22}]"
    );
    let overlap = json!({"queryParameters":[{"name":"a","parameterType":{"type":"INT64"},"parameterValue":{"value":"0"}},{"name":"b","parameterType":{"type":"INT64"},"parameterValue":{"value":"0"}}]});
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.j` SET j[@a].v = 1, j[@b].v = 2 WHERE id=1",
            &overlap
        )
        .is_err()
    );
    let positional = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"99"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    e.query(
        "p",
        "UPDATE `p.d.j` SET j[?].v = ? WHERE id = ?",
        &positional,
    )
    .unwrap();
    assert_eq!(
        e.query(
            "p",
            "SELECT TO_JSON_STRING(j) AS v FROM `p.d.j`",
            &json!({})
        )
        .unwrap()
        .rows[0]["v"],
        "[{\"v\":11},{\"v\":99}]"
    );
}

#[test]
fn nested_delete_filters_arrays_atomically() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT 1 AS id, [1,2,3] AS a UNION ALL SELECT 2, CAST(NULL AS ARRAY<INT64>)", &json!({})).unwrap();
    e.query(
        "p",
        "UPDATE `p.d.t` SET (DELETE a WHERE a=2) WHERE id=1",
        &json!({}),
    )
    .unwrap();
    assert_eq!(
        e.query("p", "SELECT a FROM `p.d.t` WHERE id=1", &json!({}))
            .unwrap()
            .rows[0]["a"],
        json!([1, 3])
    );
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET (DELETE a WHERE TRUE) WHERE id IN (1,2)",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT a FROM `p.d.t` WHERE id=1", &json!({}))
            .unwrap()
            .rows[0]["a"],
        json!([1, 3])
    );
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET (DELETE a WHERE 1) WHERE id=1",
            &json!({})
        )
        .is_err()
    );
    let params = json!({"queryParameters":[{"name":"a","parameterType":{"type":"INT64"},"parameterValue":{"value":"3"}},{"name":"id","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    let r = e
        .query(
            "p",
            "UPDATE `p.d.t` SET (DELETE a WHERE a=@a) WHERE id=@id",
            &params,
        )
        .unwrap();
    assert_eq!(r.dml_affected_rows, Some(1));
    assert_eq!(
        e.query("p", "SELECT a FROM `p.d.t` WHERE id=1", &json!({}))
            .unwrap()
            .rows[0]["a"],
        json!([1])
    );
    let r = e
        .query(
            "p",
            "UPDATE `p.d.t` SET (DELETE a WHERE NULL) WHERE id=1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.dml_affected_rows, Some(1));
    assert_eq!(
        e.query("p", "SELECT a FROM `p.d.t` WHERE id=1", &json!({}))
            .unwrap()
            .rows[0]["a"],
        json!([1])
    );
    e.query("p", "INSERT INTO `p.d.t` VALUES (3,[5,6,7])", &json!({}))
        .unwrap();
    e.query(
        "p",
        "UPDATE `p.d.t` SET (DELETE a WITH OFFSET AS ix WHERE ix=1) WHERE id=3",
        &json!({}),
    )
    .unwrap();
    assert_eq!(
        e.query("p", "SELECT a FROM `p.d.t` WHERE id=3", &json!({}))
            .unwrap()
            .rows[0]["a"],
        json!([5, 7])
    );
    assert!(
        e.query("p", "UPDATE `p.d.t` SET (DELETE", &json!({}))
            .is_err()
    );
}

#[test]
fn nested_scalar_update_is_atomic() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT 1 AS id, [1,2,3] AS a UNION ALL SELECT 2, CAST(NULL AS ARRAY<INT64>)", &json!({})).unwrap();
    let result = e
        .query(
            "p",
            "UPDATE `p.d.t` SET (UPDATE a SET a = a + 10 WHERE a > 1) WHERE id = 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.dml_affected_rows, Some(1));
    assert_eq!(
        e.query("p", "SELECT a FROM `p.d.t` WHERE id=1", &json!({}))
            .unwrap()
            .rows[0]["a"],
        json!([1, 12, 13])
    );
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET (UPDATE a SET a = 0 WHERE TRUE)",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT a FROM `p.d.t` WHERE id=1", &json!({}))
            .unwrap()
            .rows[0]["a"],
        json!([1, 12, 13])
    );
}

#[test]
fn nested_scalar_insert_appends_in_order_and_is_atomic() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT 1 AS id, [1,2] AS a UNION ALL SELECT 2, CAST([] AS ARRAY<INT64>) UNION ALL SELECT 3, CAST(NULL AS ARRAY<INT64>)", &json!({})).unwrap();
    let result = e
        .query(
            "p",
            "UPDATE `p.d.t` SET (INSERT a VALUES (10), (20)) WHERE id < 3",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.dml_affected_rows, Some(2));
    let rows = e
        .query(
            "p",
            "SELECT id,a FROM `p.d.t` WHERE id < 3 ORDER BY id",
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(
        rows,
        vec![json!({"id":1,"a":[1,2,10,20]}), json!({"id":2,"a":[10,20]})]
    );
    assert!(
        e.query("p", "UPDATE `p.d.t` SET (INSERT a VALUES (30))", &json!({}))
            .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT a FROM `p.d.t` WHERE id=1", &json!({}))
            .unwrap()
            .rows[0]["a"],
        json!([1, 2, 10, 20])
    );
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET (INSERT a VALUES (1,2)) WHERE id=1",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn updates_json_inside_struct_atomically() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.ctas` AS SELECT STRUCT(JSON '{\"x\":1}' AS j, 2 AS n) AS s",
        &json!({}),
    )
    .unwrap();
    assert_eq!(
        e.get_table("p", "d", "ctas").unwrap()["schema"]["fields"][0]["fields"][0]["type"],
        "JSON"
    );
    e.query("p", "UPDATE `p.d.ctas` SET s.j.x=3 WHERE TRUE", &json!({}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"id","type":"INTEGER"},{"name":"s","type":"RECORD","fields":[{"name":"j","type":"JSON"},{"name":"n","type":"INTEGER"}]}]}})).unwrap();
    e.insert(
        "p",
        "d",
        "t",
        &[
            json!({"id":1,"s":{"j":{"x":1,"keep":9007199254740993_i64},"n":2}}),
            json!({"id":2,"s":null}),
        ],
    )
    .unwrap();
    e.query(
        "p",
        "UPDATE `p.d.t` SET s.j.x=3, s.j.y=4, s.n=5 WHERE id=1",
        &json!({}),
    )
    .unwrap();
    let row = e
        .query(
            "p",
            "SELECT TO_JSON_STRING(s.j) AS j, s.n AS n FROM `p.d.t` WHERE id=1",
            &json!({}),
        )
        .unwrap()
        .rows
        .remove(0);
    assert_eq!(row["j"], "{\"keep\":9007199254740993,\"x\":3,\"y\":4}");
    assert_eq!(row["n"], 5);
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET s.j.x=9 WHERE id IN (1,2)",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT s.n AS n FROM `p.d.t` WHERE id=1", &json!({}))
            .unwrap()
            .rows[0]["n"],
        5
    );
}
