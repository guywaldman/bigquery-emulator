use bq_engine::Engine;
use serde_json::json;
#[test]
fn aggregate_expression_in_having() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT k,SUM(v) AS total FROM UNNEST([STRUCT('a' AS k,10 AS v),('b',1),('b',2)]) GROUP BY k HAVING SUM(v)+COUNT(*)=5";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"k":"b","total":3})]
    );
    let sql = "SELECT SUM(x) AS v FROM UNNEST([1,2,3]) x HAVING SUM(x)+COUNT(*)=9";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":6})]
    );
    for order in [
        "SUM(v)+COUNT(*)",
        "total",
        "SUM(v)+COUNT(*) DESC",
        "total DESC",
    ] {
        let sql = format!(
            "SELECT k,SUM(v) AS total FROM UNNEST([STRUCT('a' AS k,10 AS v),('b',1),('b',2),('c',5)]) GROUP BY k HAVING SUM(v)+COUNT(*)>4 ORDER BY {order}"
        );
        let mut expected = vec![
            json!({"k":"b","total":3}),
            json!({"k":"c","total":5}),
            json!({"k":"a","total":10}),
        ];
        if order.ends_with("DESC") {
            expected.reverse();
        }
        assert_eq!(e.query("p", &sql, &json!({})).unwrap().rows, expected);
    }
}

#[test]
fn aggregate_having_with_cte_in_long_query() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT * FROM UNNEST([STRUCT('a' AS k,1 AS x),('a',2),('b',3),('b',4)])) SELECT k, COUNTIF(x>1)+SUM(x) AS s FROM t GROUP BY k HAVING COUNTIF(x>1)+SUM(x)>4 ORDER BY k";
    for query in [sql.to_string(), format!("{sql} /*{}*/", "x".repeat(17000))] {
        assert_eq!(
            e.query("p", &query, &json!({})).unwrap().rows,
            vec![json!({"k":"b","s":9})]
        );
    }
}

#[test]
fn aggregate_order_with_cte_in_long_query() {
    let e = Engine::open(None).unwrap();
    let cte = "WITH t AS (SELECT * FROM UNNEST([STRUCT('a' AS k,1 AS x),('a',2),('b',3),('b',4)]))";
    for having in ["", "HAVING COUNTIF(x>1)+SUM(x)>4"] {
        let sql = format!(
            "{cte} SELECT k, COUNTIF(x>1)+SUM(x) AS s FROM t GROUP BY k {having} ORDER BY SUM(x)-COUNT(*) DESC"
        );
        let expected = if having.is_empty() {
            vec![json!({"k":"b","s":9}), json!({"k":"a","s":4})]
        } else {
            vec![json!({"k":"b","s":9})]
        };
        for query in [sql.clone(), format!("{sql} /*{}*/", "x".repeat(17000))] {
            assert_eq!(e.query("p", &query, &json!({})).unwrap().rows, expected);
        }
    }
}

#[test]
fn aggregate_having_and_order_in_large_cte_chain() {
    let e = Engine::open(None).unwrap();
    let mut ctes = vec![
        "stage_000 AS (SELECT * FROM UNNEST([STRUCT('a' AS k,1 AS x),('a',2),('b',3),('b',4)]))"
            .to_string(),
    ];
    for i in 1..460 {
        ctes.push(format!(
            "stage_{i:03} AS (SELECT k,x FROM stage_{:03})",
            i - 1
        ));
    }
    let sql = format!(
        "WITH {} SELECT k,COUNTIF(x>1)+SUM(x) AS s FROM stage_459 GROUP BY k HAVING COUNTIF(x>1)+SUM(x)>4 ORDER BY SUM(x)-COUNT(*) DESC",
        ctes.join(", ")
    );
    assert!(sql.len() > 16384);
    assert_eq!(
        e.query("p", &sql, &json!({})).unwrap().rows,
        vec![json!({"k":"b","s":9})]
    );
}

#[test]
fn aggregate_order_cte_controls() {
    let e = Engine::open(None).unwrap();
    let cte = "WITH t AS (SELECT * FROM UNNEST([STRUCT('a' AS k,1 AS x),('a',2),('b',3),('b',4)]))";
    for order in [
        "SUM(x)-COUNT(*) DESC LIMIT 1",
        "SUM(x)-COUNT(*) DESC /* inline */ LIMIT 1",
        "SUM(x)-COUNT(*) DESC, k ASC LIMIT 1",
    ] {
        let sql = format!(
            "{cte} SELECT k,SUM(x) AS s FROM t GROUP BY k ORDER BY {order} /*{}*/",
            "x".repeat(17000)
        );
        assert_eq!(
            e.query("p", &sql, &json!({}))
                .unwrap_or_else(|err| panic!("{order}: {err:?}"))
                .rows,
            vec![json!({"k":"b","s":7})]
        );
    }
    let sql = format!(
        "{cte} SELECT k,SUM(x) AS s FROM t GROUP BY k HAVING SUM(x)+COUNT(*)>5 ORDER BY k /*{}*/",
        "x".repeat(17000)
    );
    assert_eq!(
        e.query("p", &sql, &json!({})).unwrap().rows,
        vec![json!({"k":"b","s":7})]
    );
}

#[test]
fn aggregate_order_ties_keep_secondary_order_and_schema() {
    let e = Engine::open(None).unwrap();
    let sql = format!(
        "WITH t AS (SELECT * FROM UNNEST([STRUCT('a' AS k,1 AS x),('a',2),('b',1),('b',2),('c',4)])) SELECT k,SUM(x) AS s FROM t GROUP BY k ORDER BY SUM(x)-COUNT(*) DESC, k DESC /*{}*/",
        "x".repeat(17000)
    );
    let result = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"k":"c","s":4}),
            json!({"k":"b","s":3}),
            json!({"k":"a","s":3})
        ]
    );
    assert_eq!(result.schema["fields"].as_array().unwrap().len(), 2);
}

#[test]
fn unprojected_having_and_aggregate_order_do_not_leak_columns() {
    let e = Engine::open(None).unwrap();
    let sql = format!(
        "WITH t AS (SELECT * FROM UNNEST([STRUCT('a' AS k,1 AS x),('a',2),('b',3),('b',4),('c',5)])) SELECT k,SUM(x) AS s FROM t GROUP BY k HAVING SUM(x)+COUNT(*)>4 ORDER BY SUM(x)-COUNT(*) DESC, k ASC /*{}*/",
        "x".repeat(17000)
    );
    let result = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"k":"b","s":7}),
            json!({"k":"c","s":5}),
            json!({"k":"a","s":3})
        ]
    );
    assert_eq!(result.schema["fields"].as_array().unwrap().len(), 2);
}

#[test]
fn aggregate_order_qualified_and_unprojected_keys() {
    let e = Engine::open(None).unwrap();
    for projection in [
        "t.k AS k,SUM(t.x) AS s",
        "t.k,SUM(t.x) AS s",
        "SUM(t.x) AS s",
    ] {
        let sql = format!(
            "WITH t AS (SELECT * FROM UNNEST([STRUCT('a' AS k,2 AS x),('b',2),(NULL,2),('c',4)])) SELECT {projection} FROM t GROUP BY t.k ORDER BY SUM(t.x)-COUNT(*) DESC, t.k DESC NULLS LAST LIMIT 4 /*{}*/",
            "x".repeat(17000)
        );
        let expected = if projection.starts_with("t.k") {
            vec![
                json!({"k":"c","s":4}),
                json!({"k":"b","s":2}),
                json!({"k":"a","s":2}),
                json!({"k":null,"s":2}),
            ]
        } else {
            vec![
                json!({"s":4}),
                json!({"s":2}),
                json!({"s":2}),
                json!({"s":2}),
            ]
        };
        let result = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{projection}: {e:?}"));
        assert_eq!(result.rows, expected);
        assert_eq!(
            result.schema["fields"].as_array().unwrap().len(),
            if projection.starts_with("t.k") { 2 } else { 1 }
        );
    }
}
