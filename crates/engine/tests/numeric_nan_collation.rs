use bq_engine::Engine;
use serde_json::json;

#[test]
fn numeric_arithmetic_preserves_precision_and_type() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT NUMERIC '1' / NUMERIC '3' AS a, NUMERIC '9007199254740993' / NUMERIC '3' AS b, NUMERIC '0.000000001' * NUMERIC '0.5' AS c, NUMERIC '-0.000000001' * NUMERIC '0.5' AS d, NUMERIC '2' * NUMERIC '3' AS e, SAFE_DIVIDE(NUMERIC '1', NUMERIC '3') AS f, SAFE_MULTIPLY(NUMERIC '99999999999999999999999999999.999999999', NUMERIC '2') AS g, TYPEOF(NUMERIC '1' / NUMERIC '3') AS t";
    let result = engine.query("p", sql, &json!({})).unwrap();
    let row = &result.rows[0];
    for (key, value) in [
        ("a", "0.333333333"),
        ("b", "3002399751580331.000000000"),
        ("c", "0.000000001"),
        ("d", "-0.000000001"),
        ("e", "6.000000000"),
        ("f", "0.333333333"),
    ] {
        assert_eq!(row[key], value, "{key}");
    }
    assert!(row["g"].is_null());
    assert_eq!(row["t"], "NUMERIC");
    for field in result.schema["fields"].as_array().unwrap().iter().take(7) {
        assert_eq!(field["type"], "NUMERIC");
    }
    assert!(
        engine
            .query(
                "p",
                "SELECT NUMERIC '99999999999999999999999999999.999999999' * NUMERIC '2'",
                &json!({})
            )
            .is_err()
    );
    let params = json!({"queryParameters":[{"name":"n", "parameterType":{"type":"NUMERIC"}, "parameterValue":{"value":"9007199254740993"}}]});
    let row = engine.query("p", "SELECT n / @n AS v, TYPEOF(n / @n) AS t FROM UNNEST([NUMERIC '9007199254740993']) AS n", &params).unwrap();
    assert_eq!(row.rows[0], json!({"v":"1.000000000", "t":"NUMERIC"}));
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"numeric_values"}, "schema":{"fields":[{"name":"n", "type":"NUMERIC"}]}})).unwrap();
    engine
        .query(
            "p",
            "INSERT INTO d.numeric_values VALUES (NUMERIC '9007199254740993')",
            &json!({}),
        )
        .unwrap();
    let row = engine
        .query(
            "p",
            "SELECT n / NUMERIC '3' AS v, TYPEOF(n / NUMERIC '3') AS t FROM d.numeric_values",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        row.rows[0],
        json!({"v":"3002399751580331.000000000", "t":"NUMERIC"})
    );
    engine
        .query("p", "CREATE TABLE d.numeric_ddl (n NUMERIC)", &json!({}))
        .unwrap();
    engine
        .query(
            "p",
            "INSERT INTO d.numeric_ddl VALUES (NUMERIC '9007199254740993')",
            &json!({}),
        )
        .unwrap();
    let row = engine
        .query(
            "p",
            "SELECT n / NUMERIC '3' AS v FROM d.numeric_ddl",
            &json!({}),
        )
        .unwrap();
    assert_eq!(row.rows[0]["v"], "3002399751580331.000000000");
}

#[test]
fn nan_comparisons_and_aggregates() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT n=n AS eq, n!=n AS ne, n>1 AS gt, n<=n AS le, 1<n AS reverse_gt, 1>=n AS reverse_le, n IS NOT DISTINCT FROM n AS distinct_eq, IS_NAN(LEAST(1.0,n)) AS least_nan, IS_NAN(GREATEST(n,1.0)) AS greatest_nan, LEAST(n,NULL) AS least_null, GREATEST(NULL,n) AS greatest_null FROM (SELECT CAST('NaN' AS FLOAT64) AS n)";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"eq":false,"ne":true,"gt":false,"le":false,"reverse_gt":false,"reverse_le":false,"distinct_eq":true,"least_nan":true,"greatest_nan":true,"least_null":null,"greatest_null":null})
    );
    let grouped = engine.query("p", "SELECT COUNT(DISTINCT n) AS c FROM UNNEST([CAST('NaN' AS FLOAT64), CAST('NaN' AS FLOAT64)]) AS n", &json!({})).unwrap();
    assert_eq!(grouped.rows[0]["c"], 1);
    let mixed = engine.query("p", "SELECT n = BIGNUMERIC '1' AS a, BIGNUMERIC '1' != n AS b, n < BIGNUMERIC '1' AS c, BIGNUMERIC '1' >= n AS d, n = CAST(NULL AS FLOAT64) AS e FROM (SELECT CAST('NaN' AS FLOAT64) n)", &json!({})).unwrap();
    assert_eq!(
        mixed.rows[0],
        json!({"a":false,"b":true,"c":false,"d":false,"e":null})
    );
    let nulls = engine.query("p", "SELECT CAST(NULL AS BIGNUMERIC) = CAST('NaN' AS FLOAT64) AS a, CAST('NaN' AS FLOAT64) < CAST(NULL AS BIGNUMERIC) AS b", &json!({})).unwrap();
    assert_eq!(nulls.rows[0], json!({"a":null,"b":null}));
    let groups = engine.query("p", "SELECT COUNT(*) AS c FROM UNNEST([CAST('NaN' AS FLOAT64), CAST('NaN' AS FLOAT64)]) AS n GROUP BY n", &json!({})).unwrap();
    assert_eq!(groups.rows[0]["c"], 2);
    let ordered = engine
        .query(
            "p",
            "SELECT IS_NAN(n) AS nan FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), -1.0]) n ORDER BY n",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        ordered.rows,
        vec![
            json!({"nan":true}),
            json!({"nan":false}),
            json!({"nan":false})
        ]
    );
    let projected = engine
        .query(
            "p",
            "/* α */ SELECT n FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), -1.0]) n ORDER BY n",
            &json!({}),
        )
        .unwrap();
    assert_eq!(projected.rows[0]["n"], "NaN");
}

#[test]
#[cfg(feature = "collation")]
fn unicode_collation_comparisons_and_distinct() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT COLLATE('ABC','und:ci') = 'abc' AS eq, COLLATE('É','und:ci') = 'é' AS canonical, COLLATE('ABC','und:ci') IN ('abc','d') AS member, COUNT(DISTINCT COLLATE(x,'und:ci')) AS n FROM UNNEST(['A','a']) AS x";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"eq":true,"canonical":true,"member":true,"n":1})
    );
    let grouped = engine.query("p", "SELECT COLLATE(x,'und:ci') AS value, COUNT(*) AS n FROM UNNEST(['A','a','É','é']) AS x GROUP BY COLLATE(x,'und:ci')", &json!({})).unwrap();
    assert_eq!(grouped.rows.len(), 2);
    assert!(grouped.rows.iter().all(|row| row["n"] == 2));
}

#[test]
fn untyped_routines_defer_numeric_operator_binding() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"r"}}))
        .unwrap();
    for (name, body) in [
        ("twice", "x * 2"),
        ("half", "x / 2"),
        ("safe_half", "SAFE_DIVIDE(x, 2)"),
    ] {
        engine.create_routine("p", "r", json!({"routineReference":{"routineId":name},"routineType":"SCALAR_FUNCTION","arguments":[{"name":"x"}],"definitionBody":body})).unwrap();
    }
    let result = engine.query("p", "SELECT r.twice(3) AS i, r.twice(NUMERIC '0.000000001') AS n, r.half(NUMERIC '1') AS d, r.safe_half(NUMERIC '1') AS s", &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"i":6,"n":"0.000000002","d":"0.500000000","s":"0.500000000"})
    );
}

#[test]
fn typed_routines_create_and_update() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"r"}}))
        .unwrap();
    for (name, kind, value, expected) in [
        ("int_fn", "INT64", "3", json!(6)),
        (
            "num_fn",
            "NUMERIC",
            "NUMERIC '0.000000001'",
            json!("0.000000002"),
        ),
    ] {
        let mut routine = json!({"routineReference":{"routineId":name},"routineType":"SCALAR_FUNCTION","arguments":[{"name":"x","dataType":{"typeKind":kind}}],"definitionBody":"x * 2"});
        engine.create_routine("p", "r", routine.clone()).unwrap();
        let result = engine
            .query("p", &format!("SELECT r.{name}({value}) AS v"), &json!({}))
            .unwrap();
        assert_eq!(result.rows[0]["v"], expected);
        routine["definitionBody"] = json!("x * 3");
        engine.update_routine("p", "r", name, routine).unwrap();
        let result = engine
            .query("p", &format!("SELECT r.{name}({value}) AS v"), &json!({}))
            .unwrap();
        assert_eq!(
            result.rows[0]["v"],
            if kind == "INT64" {
                json!(9)
            } else {
                json!("0.000000003")
            }
        );
    }
}
