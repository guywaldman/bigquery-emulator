use bq_engine::Engine;
use serde_json::json;
#[test]
fn constant_projection_in_grouping_sets() {
    let e = Engine::open(None).unwrap();
    let query = "WITH KeyValue AS (SELECT 1 AS key, 'a' AS value) SELECT key, 1 AS constant, GROUPING(key) AS grp_key FROM KeyValue GROUP BY GROUPING SETS(key, 2, 1) ORDER BY key";
    let result = e.query("p", query, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"key":null,"constant":1,"grp_key":1}),
            json!({"key":1,"constant":null,"grp_key":0}),
            json!({"key":1,"constant":null,"grp_key":0})
        ]
    );
    let query = "WITH KeyValue AS (SELECT 1 AS key) SELECT key, CAST(TRUE AS INT64) AS constant, GROUPING(key) AS grp_key FROM KeyValue GROUP BY GROUPING SETS(key, 2, 1) ORDER BY key";
    let result = e.query("p", query, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"key":null,"constant":1,"grp_key":1}),
            json!({"key":1,"constant":null,"grp_key":0}),
            json!({"key":1,"constant":null,"grp_key":0})
        ]
    );
}

#[test]
fn nan_sorting_of_grouping_set_results() {
    let e = Engine::open(None).unwrap();
    let query = "WITH t AS (SELECT x FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), 2.0]) x) SELECT x, COUNT(*) AS n FROM t GROUP BY GROUPING SETS(x, ()) ORDER BY 1";
    let result = e.query("p", query, &json!({})).unwrap();
    assert_eq!(result.rows[0]["n"], 3);
    assert_eq!(result.rows[1]["x"], "NaN");
    assert_eq!(result.rows[2]["x"], 1.0);
    assert_eq!(result.rows[3]["x"], 2.0);
}

#[test]
fn nan_sorting_uses_grouped_expression_and_respects_null_order() {
    let e = Engine::open(None).unwrap();
    let source = "WITH t AS (SELECT 1 AS a, CAST('NaN' AS FLOAT64) AS d UNION ALL SELECT 2, CAST(0 AS FLOAT64) UNION ALL SELECT 3, CAST(0 AS FLOAT64))";
    for (order, expected) in [
        ("ASC NULLS LAST", vec!["NaN", "2.0", "3.0", "null"]),
        ("DESC NULLS FIRST", vec!["null", "3.0", "2.0", "NaN"]),
    ] {
        let sql = format!(
            "{source} SELECT a+d AS x, COUNT(*) n FROM t GROUP BY GROUPING SETS(x, ()) ORDER BY x {order}"
        );
        let result = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
        let actual: Vec<_> = result
            .rows
            .iter()
            .map(|row| {
                if row["x"].is_null() {
                    "null".to_owned()
                } else if let Some(s) = row["x"].as_str() {
                    s.to_owned()
                } else {
                    row["x"].to_string()
                }
            })
            .collect();
        assert_eq!(actual, expected, "{sql}");
    }
}

#[test]
fn nan_order_keeps_projection_alias_precedence() {
    let e = Engine::open(None).unwrap();
    let query = "WITH t AS (SELECT 1 AS a, CAST('NaN' AS FLOAT64) AS d, 100 AS x UNION ALL SELECT 2, CAST(0 AS FLOAT64), -100) SELECT a+d AS x, COUNT(*) AS n FROM t GROUP BY GROUPING SETS(x, ()) ORDER BY x";
    let result = e.query("p", query, &json!({})).unwrap();
    assert_eq!(
        result
            .rows
            .iter()
            .map(|row| row["x"].clone())
            .collect::<Vec<_>>(),
        vec![json!(null), json!("NaN"), json!(2.0)]
    );
}

#[test]
fn nan_sorting_with_rollup_and_cube() {
    let e = Engine::open(None).unwrap();
    for kind in ["ROLLUP", "CUBE"] {
        let sql = format!(
            "WITH t AS (SELECT x FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), 2.0]) x) SELECT x, COUNT(*) AS n FROM t GROUP BY {kind}(x) ORDER BY x"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        assert_eq!(
            result
                .rows
                .iter()
                .map(|row| row["x"].clone())
                .collect::<Vec<_>>(),
            vec![json!(null), json!("NaN"), json!(1.0), json!(2.0)],
            "{kind}"
        );
    }
}

#[test]
fn grouping_expression_in_recursive_cte_uses_grouped_column() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH RECURSIVE cte AS ((SELECT iteration AS it, iteration+1 AS it1 FROM UNNEST([1,2,3,4]) AS iteration GROUP BY GROUPING SETS(iteration, iteration+1)) UNION ALL (SELECT it+1 AS it, it1+1 AS it1 FROM cte WHERE it<3)) SELECT it,it1 FROM cte ORDER BY 1,2";
    let result = e.query("p", sql, &json!({})).unwrap();
    let expected = vec![json!({"it":null,"it1":null}); 4]
        .into_iter()
        .chain([
            json!({"it":1,"it1":2}),
            json!({"it":2,"it1":3}),
            json!({"it":2,"it1":3}),
            json!({"it":3,"it1":4}),
            json!({"it":3,"it1":4}),
            json!({"it":3,"it1":4}),
            json!({"it":4,"it1":5}),
        ])
        .collect::<Vec<_>>();
    assert_eq!(result.rows, expected);
}
