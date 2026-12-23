use bq_engine::Engine;
use serde_json::json;

#[test]
fn update_from_rejects_duplicate_matches_without_mutation() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT 1 AS id, 0 AS v UNION ALL SELECT 2, 0 UNION ALL SELECT 3, 0", &json!({})).unwrap();
    e.query("p", "CREATE TABLE `p.d.s` AS SELECT 1 AS id, 10 AS v UNION ALL SELECT 1, 10 UNION ALL SELECT 2, 20 UNION ALL SELECT CAST(NULL AS INT64), 30", &json!({})).unwrap();
    let sql = "UPDATE `p.d.t` AS t SET v = s.v FROM `p.d.s` AS s WHERE t.id = s.id";
    assert!(e.query("p", sql, &json!({})).is_err());
    assert_eq!(
        e.query("p", "SELECT v FROM `p.d.t` ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":0}), json!({"v":0}), json!({"v":0})]
    );
    e.query("p", "DELETE FROM `p.d.s` WHERE id = 1", &json!({}))
        .unwrap();
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.dml_affected_rows, Some(1));
    assert_eq!(
        e.query("p", "SELECT v FROM `p.d.t` ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":0}), json!({"v":20}), json!({"v":0})]
    );
}

#[test]
fn update_from_preserves_positional_parameters_and_null_matches() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.t` AS SELECT 1 AS id, 0 AS v UNION ALL SELECT 2, 0",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.s` AS SELECT 1 AS id, 4 AS v UNION ALL SELECT CAST(NULL AS INT64), 8",
        &json!({}),
    )
    .unwrap();
    let params = json!({"parameterMode":"POSITIONAL","queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"10"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    let result = e
        .query(
            "p",
            "UPDATE `p.d.t` t SET v=s.v+? -- set
 FROM `p.d.s` s -- source
 WHERE t.id=s.id AND t.id=? -- predicate
",
            &params,
        )
        .unwrap();
    assert_eq!(result.dml_affected_rows, Some(1));
    assert_eq!(
        e.query("p", "SELECT v FROM `p.d.t` ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":14}), json!({"v":0})]
    );
}

#[test]
fn update_from_distinct_operators_and_quoted_from() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.t` AS SELECT 1 AS id, 1 AS a, 2 AS b, FALSE AS flag",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.s` AS SELECT 1 AS id, 2 AS `from`",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "UPDATE `p.d.t` SET flag = a IS DISTINCT FROM b WHERE TRUE",
        &json!({}),
    )
    .unwrap();
    assert_eq!(
        e.query("p", "SELECT flag FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows[0]["flag"],
        true
    );
    e.query("p", "UPDATE `p.d.t` t SET flag = t.b IS NOT DISTINCT FROM s.`from` FROM `p.d.s` s WHERE t.id=s.id", &json!({})).unwrap();
    assert_eq!(
        e.query("p", "SELECT flag FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows[0]["flag"],
        true
    );
}

#[test]
fn derived_and_joined_sources_reject_duplicate_matches_atomically() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.t AS SELECT 1 id, 0 v UNION ALL SELECT 2, 0",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.s AS SELECT 1 id, 10 v UNION ALL SELECT 1, 11 UNION ALL SELECT 2, 20",
        &json!({}),
    )
    .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.x AS SELECT 1 id UNION ALL SELECT 2",
        &json!({}),
    )
    .unwrap();
    for q in [
        "UPDATE d.t t SET v=s.v FROM (SELECT id, v FROM d.s) s WHERE t.id=s.id",
        "UPDATE d.t t SET v=s.v FROM d.s s JOIN d.x x ON s.id=x.id WHERE t.id=s.id",
        "UPDATE d.t t SET v=s.v FROM d.s s, (SELECT * FROM d.x) x WHERE t.id=s.id AND s.id=x.id",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
        assert_eq!(
            e.query("p", "SELECT v FROM d.t ORDER BY id", &json!({}))
                .unwrap()
                .rows,
            vec![json!({"v":0}), json!({"v":0})]
        );
    }
    assert!(
        e.query(
            "p",
            "UPDATE d.t t SET v=s.v FROM d.s s, d.x x WHERE t.id=s.id AND s.id=x.id",
            &json!({})
        )
        .is_err()
    );
    e.query("p", "DELETE FROM d.s WHERE v=11", &json!({}))
        .unwrap();
    let result = e
        .query(
            "p",
            "UPDATE d.t t SET v=s.v FROM (SELECT id, v FROM d.s) s WHERE t.id=s.id",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.dml_affected_rows, Some(2));
    assert_eq!(
        e.query("p", "SELECT v FROM d.t ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":10}), json!({"v":20})]
    );
    let result = e.query("p", "UPDATE d.t t SET v=s.v+x.id FROM d.s s, (SELECT * FROM d.x) x WHERE t.id=s.id AND s.id=x.id", &json!({})).unwrap();
    assert_eq!(result.dml_affected_rows, Some(2));
    assert_eq!(
        e.query("p", "SELECT v FROM d.t ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":11}), json!({"v":22})]
    );
    assert!(
        e.query(
            "p",
            "UPDATE d.t t SET v=s.v+1 FROM d.s s, d.x x WHERE t.id=s.id AND x.id=s.id",
            &json!({})
        )
        .is_err()
    );
}
