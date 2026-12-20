use serde_json::json;

#[test]
fn fixed_patterns() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (stage, expected) in [
        (
            "",
            vec![
                json!({"start":1,"finish":2,"cnt":2}),
                json!({"start":3,"finish":4,"cnt":2}),
            ],
        ),
        (
            "AFTER MATCH SKIP TO NEXT ROW",
            vec![
                json!({"start":1,"finish":2,"cnt":2}),
                json!({"start":2,"finish":3,"cnt":2}),
                json!({"start":3,"finish":4,"cnt":2}),
            ],
        ),
    ] {
        let spec = format!(
            "ORDER BY x MEASURES MIN(x) AS start, MAX(x) AS finish, COUNT(*) AS cnt {stage} PATTERN (a b) DEFINE a AS x > 0, b AS x > 0"
        );
        let sql = format!(
            "WITH t AS (SELECT x FROM UNNEST([1,2,3,4]) x) SELECT * FROM t MATCH_RECOGNIZE({spec}) ORDER BY start"
        );
        let result = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(result.rows, expected, "{sql}");
        let sql = format!(
            "FROM (SELECT x FROM UNNEST([1,2,3,4]) x) |> MATCH_RECOGNIZE({spec}) |> ORDER BY start"
        );
        let result = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(result.rows, expected, "{sql}");
    }
}

#[test]
fn partition_single_and_rejection() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS k, 1 AS x UNION ALL SELECT 1, 2 UNION ALL SELECT 2, 1 UNION ALL SELECT 2, 3) SELECT * FROM t MATCH_RECOGNIZE(PARTITION BY k ORDER BY x MEASURES SUM(x) AS total PATTERN (a) DEFINE a AS x > 1) ORDER BY k";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"k":1,"total":2}), json!({"k":2,"total":3})]
    );
    let sql = "WITH t AS (SELECT 1 AS x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES COUNT(*) AS n PATTERN (a{2}) DEFINE a AS TRUE)";
    assert!(engine.query("p", sql, &json!({})).is_err());
    assert_eq!(
        engine
            .query("p", "SELECT 1 AS match_recognize", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"match_recognize":1})]
    );
    assert_eq!(
        engine
            .query("p", "SELECT 'MATCH_RECOGNIZE(foo)' AS s", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"s":"MATCH_RECOGNIZE(foo)"})]
    );
}

#[test]
fn gaps_restart_greedy_selection() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT x FROM UNNEST([1,2,3,4,5,6,7]) x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES MIN(x) AS start, SUM(x) AS total PATTERN (a b) DEFINE a AS x != 3, b AS x != 3) ORDER BY start";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"start":1,"total":3}),
            json!({"start":4,"total":9}),
            json!({"start":6,"total":13})
        ]
    );
    let sql = "WITH t AS (SELECT 1 AS x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES COUNT(*) AS n PATTERN (a) DEFINE a AS FALSE)";
    assert!(engine.query("p", sql, &json!({})).unwrap().rows.is_empty());
}

#[test]
fn pinned_fixed_pattern() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let input = "SELECT 1 AS rowid, 100 AS y, 1000 AS z UNION ALL SELECT 2,100,1000 UNION ALL SELECT 3,100,1001 UNION ALL SELECT 4,100,1002 UNION ALL SELECT 5,100,1003 UNION ALL SELECT 6,100,1004 UNION ALL SELECT 7,101,1000 UNION ALL SELECT 8,101,1001 UNION ALL SELECT 9,101,1002 UNION ALL SELECT 10,100,1000 UNION ALL SELECT 11,101,1001 UNION ALL SELECT 12,102,1002";
    let spec = "ORDER BY rowid + rowid MEASURES max(z+z) AS m PATTERN ( a b ) DEFINE a AS y = 100, b AS y = 101";
    for sql in [
        format!("WITH t1 AS ({input}) SELECT * FROM t1 MATCH_RECOGNIZE({spec}) ORDER BY m"),
        format!("WITH t1 AS ({input}) FROM t1 |> MATCH_RECOGNIZE({spec}) |> ORDER BY m"),
    ] {
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
                .rows,
            vec![json!({"m":2002}), json!({"m":2008})]
        );
    }
}

#[test]
fn filtered_pipe_source_fixed_pattern() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "FROM (SELECT x FROM UNNEST([1,2,3,4]) x WHERE x > 2) |> MATCH_RECOGNIZE(ORDER BY x MEASURES MAX(x+x) AS m PATTERN (a b) DEFINE a AS TRUE, b AS TRUE)";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"m":8})]
    );
}

#[test]
fn match_number_and_ordered_arrays() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT x FROM UNNEST([4,1,3,2]) x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES MATCH_NUMBER() AS n, ARRAY_AGG(x) AS xs PATTERN (a b) DEFINE a AS TRUE, b AS TRUE) ORDER BY n";
    assert_eq!(
        engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{e:?}"))
            .rows,
        vec![json!({"n":1,"xs":[1,2]}), json!({"n":2,"xs":[3,4]})]
    );
}

#[test]
fn rejects_reserved_source_column() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS x, 9 AS __bq_mr_i) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES SUM(x) AS total PATTERN (a) DEFINE a AS TRUE)";
    let error = engine
        .query("p", sql, &json!({}))
        .err()
        .expect("expected error");
    assert!(
        format!("{error:?}").contains("reserved MATCH_RECOGNIZE input column"),
        "{error:?}"
    );
}

#[test]
fn greedy_one_or_more() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let spec = "PARTITION BY k ORDER BY x MEASURES MATCH_NUMBER() AS n, ARRAY_AGG(x) AS xs, SUM(x) AS total PATTERN (a+) DEFINE a AS x != 3";
    let input = "SELECT 1 AS k, 1 AS x UNION ALL SELECT 1,2 UNION ALL SELECT 1,3 UNION ALL SELECT 1,4 UNION ALL SELECT 2,1 UNION ALL SELECT 2,2";
    for sql in [
        format!("WITH t AS ({input}) SELECT * FROM t MATCH_RECOGNIZE({spec}) ORDER BY k,n"),
        format!("WITH t AS ({input}) FROM t |> MATCH_RECOGNIZE({spec}) |> ORDER BY k,n"),
    ] {
        let result = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(
            result.rows,
            vec![
                json!({"k":1,"n":1,"xs":[1,2],"total":3}),
                json!({"k":1,"n":2,"xs":[4],"total":4}),
                json!({"k":2,"n":1,"xs":[1,2],"total":3})
            ]
        );
    }
    let unsupported = "WITH t AS (SELECT 1 AS x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES COUNT(*) AS n AFTER MATCH SKIP TO NEXT ROW PATTERN (a+) DEFINE a AS TRUE)";
    assert!(engine.query("p", unsupported, &json!({})).is_err());
}

#[test]
fn nullable_quantifiers() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (pattern, expected) in [
        (
            "a*",
            vec![
                json!({"n":1,"cnt":2,"total":3}),
                json!({"n":2,"cnt":0,"total":null}),
                json!({"n":3,"cnt":1,"total":4}),
            ],
        ),
        (
            "a?",
            vec![
                json!({"n":1,"cnt":1,"total":1}),
                json!({"n":2,"cnt":1,"total":2}),
                json!({"n":3,"cnt":0,"total":null}),
                json!({"n":4,"cnt":1,"total":4}),
            ],
        ),
    ] {
        let sql = format!(
            "WITH t AS (SELECT x FROM UNNEST([1,2,3,4]) x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES MATCH_NUMBER() AS n, COUNT(*) AS cnt, SUM(x) AS total PATTERN ({pattern}) DEFINE a AS x != 3) ORDER BY n"
        );
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
                .rows,
            expected
        );
    }
}

#[test]
fn nullable_array_measure() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT x FROM UNNEST([1,2]) x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES MATCH_NUMBER() AS n, ARRAY_AGG(x) AS xs AFTER MATCH SKIP TO NEXT ROW PATTERN (a?) DEFINE a AS x = 1) ORDER BY n";
    assert_eq!(
        engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{e:?}"))
            .rows,
        vec![json!({"n":1,"xs":[1]}), json!({"n":2,"xs":null})]
    );
}

#[test]
fn greedy_two_disjoint_runs() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let spec = "ORDER BY x MEASURES MATCH_NUMBER() AS n, ARRAY_AGG(x) AS xs, SUM(x) AS total PATTERN (a+ b+) DEFINE a AS x IN (1,2,5), b AS x IN (3,4,6)";
    for sql in [
        format!(
            "WITH t AS (SELECT x FROM UNNEST([1,2,3,4,5,6]) x) SELECT * FROM t MATCH_RECOGNIZE({spec}) ORDER BY n"
        ),
        format!(
            "FROM (SELECT x FROM UNNEST([1,2,3,4,5,6]) x) |> MATCH_RECOGNIZE({spec}) |> ORDER BY n"
        ),
    ] {
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
                .rows,
            vec![
                json!({"n":1,"xs":[1,2,3,4],"total":10}),
                json!({"n":2,"xs":[5,6],"total":11})
            ]
        );
    }
    let sql = "WITH t AS (SELECT 1 AS x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES COUNT(*) AS n PATTERN (a+ b+) DEFINE a AS TRUE, b AS TRUE)";
    assert!(engine.query("p", sql, &json!({})).is_err());
}

#[test]
fn explicit_measure_order_and_scalar_constants() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let spec = "ORDER BY x MEASURES 1 AS one, ARRAY_AGG(v IGNORE NULLS ORDER BY v DESC LIMIT 1) AS values PATTERN (a b) DEFINE a AS TRUE, b AS TRUE";
    let source = "SELECT 1 AS x, CAST(NULL AS INT64) AS v UNION ALL SELECT 2, 3 UNION ALL SELECT 3, 5 UNION ALL SELECT 4, 4";
    for sql in [
        format!("WITH t AS ({source}) SELECT * FROM t MATCH_RECOGNIZE({spec}) ORDER BY values"),
        format!("FROM ({source}) |> MATCH_RECOGNIZE({spec}) |> ORDER BY values"),
    ] {
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|err| panic!("{sql}: {err:?}"))
                .rows,
            vec![json!({"one":1,"values":[3]}), json!({"one":1,"values":[5]})]
        );
    }
}

#[test]
fn greedy_star_sequences_and_symbol_measures() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let source =
        "WITH t AS (SELECT x AS v, pos + 1 AS i FROM UNNEST([1,1,2,2,3,1]) x WITH OFFSET pos)";
    for (skip, expected) in [
        (
            "",
            vec![
                json!({"m":1,"n":4,"a":1,"b":2}),
                json!({"m":2,"n":0,"a":null,"b":null}),
                json!({"m":3,"n":1,"a":1,"b":null}),
            ],
        ),
        (
            "AFTER MATCH SKIP TO NEXT ROW",
            vec![
                json!({"m":1,"n":4,"a":1,"b":2}),
                json!({"m":2,"n":3,"a":1,"b":2}),
                json!({"m":3,"n":2,"a":null,"b":2}),
                json!({"m":4,"n":1,"a":null,"b":2}),
                json!({"m":5,"n":0,"a":null,"b":null}),
                json!({"m":6,"n":1,"a":1,"b":null}),
            ],
        ),
    ] {
        let spec = format!(
            "ORDER BY i MEASURES MATCH_NUMBER() AS m, COUNT(*) AS n, MAX(a.v) AS a, MAX(b.v) AS b {skip} PATTERN (a* b*) DEFINE a AS v=1, b AS v=2"
        );
        for sql in [
            format!("{source} SELECT * FROM t MATCH_RECOGNIZE({spec}) ORDER BY m"),
            format!("{source} FROM t |> MATCH_RECOGNIZE({spec}) |> ORDER BY m"),
        ] {
            let result = engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
            assert_eq!(result.rows, expected, "{sql}");
        }
    }
}

#[test]
fn star_patterns_preserve_literals_and_reject_overlapping_predicates() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS x UNION ALL SELECT 2) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES STRING_AGG('CLASSIFIER()') AS s PATTERN(a* b*) DEFINE a AS x=1,b AS x=2)";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"s":"CLASSIFIER(),CLASSIFIER()"})]
    );
    let sql = "WITH t AS (SELECT 1 AS x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES COUNT(*) AS n PATTERN(a* b*) DEFINE a AS TRUE,b AS TRUE)";
    assert!(engine.query("p", sql, &json!({})).is_err());
}
