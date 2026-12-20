use bq_engine::Engine;
use serde_json::json;

#[test]
fn approximate_top_count_limits_are_validated() {
    let e = Engine::open(None).unwrap();
    for (n, reason) in [
        ("0", "must be positive"),
        ("-1", "must be positive"),
        ("CAST(NULL AS INT64)", "must not be NULL"),
        ("100001", "cannot be greater than 100000"),
    ] {
        for (name, function) in [
            ("APPROX_TOP_COUNT", format!("APPROX_TOP_COUNT(x, {n})")),
            ("APPROX_TOP_SUM", format!("APPROX_TOP_SUM(x, x, {n})")),
        ] {
            let sql = format!("SELECT {function} FROM UNNEST([1, 2]) x");
            let err = e.query("p", &sql, &json!({})).err().unwrap();
            if name == "APPROX_TOP_COUNT" {
                assert_eq!(
                    err.to_string(),
                    format!("The second argument to {name} function {reason}"),
                    "{sql}"
                );
            }
        }
    }
    for (value, reason) in [
        (json!("0"), "must be positive"),
        (json!("-1"), "must be positive"),
        (serde_json::Value::Null, "must not be NULL"),
        (json!("100001"), "cannot be greater than 100000"),
    ] {
        let cfg = json!({"queryParameters":[{"name":"n","parameterType":{"type":"INT64"},"parameterValue":{"value":value}}]});
        for (name, function) in [
            ("APPROX_TOP_COUNT", "APPROX_TOP_COUNT(x, @n)"),
            ("APPROX_TOP_SUM", "APPROX_TOP_SUM(x, x, @n)"),
        ] {
            let sql = format!("SELECT {function} FROM UNNEST([1]) x");
            let err = e.query("p", &sql, &cfg).err().unwrap();
            if name == "APPROX_TOP_COUNT" {
                assert_eq!(
                    err.to_string(),
                    format!("The second argument to {name} function {reason}"),
                    "{sql}"
                );
            }
        }
    }
    let sql = "SELECT APPROX_TOP_COUNT(x, @n)[OFFSET(0)].count AS c FROM UNNEST([1,1,2]) x";
    let config = json!({"queryParameters":[{"name":"n","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"c":2})]
    );
}

#[test]
fn approximate_top_count() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT APPROX_TOP_COUNT(x,1)[OFFSET(0)].value AS x FROM UNNEST(['a','a','b']) x";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|err| panic!("{sql}: {err}"));
    assert_eq!(r.rows[0]["x"], "a");
}

#[test]
fn approximate_quantiles_and_top_sum() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT APPROX_QUANTILES(x, 2)[OFFSET(1)] AS x FROM UNNEST(GENERATE_ARRAY(1,100)) x",
        "SELECT APPROX_TOP_SUM(x,w,1)[OFFSET(0)].value AS result FROM (SELECT 'a' AS x,10 AS w UNION ALL SELECT 'b',1)",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert!(
            !r.rows[0]
                .as_object()
                .unwrap()
                .values()
                .next()
                .unwrap()
                .is_null(),
            "{sql}"
        );
    }
}

#[test]
fn approximate_aggregate_groups_and_nulls() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT APPROX_QUANTILES(DISTINCT x,2) AS q FROM (SELECT 1 AS x UNION ALL SELECT 1 UNION ALL SELECT 3)",
        "SELECT APPROX_QUANTILES(x,2 RESPECT NULLS) AS q FROM (SELECT NULL AS x UNION ALL SELECT 3)",
        "SELECT k, APPROX_TOP_SUM(x,w,1) AS t FROM (SELECT 1 AS k, 'a' AS x, 2 AS w UNION ALL SELECT 2, 'b', 3) GROUP BY k",
        "SELECT APPROX_TOP_COUNT(x,2) AS t FROM (SELECT NULL AS x UNION ALL SELECT 'a')",
    ] {
        e.query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
    }
    assert!(
        e.query(
            "p",
            "SELECT APPROX_TOP_SUM(x, w, 1) FROM (SELECT 'a' AS x, -1 AS w)",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn top_count_keeps_null() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT APPROX_TOP_COUNT(x, 1)[OFFSET(0)].count AS n FROM (SELECT NULL AS x UNION ALL SELECT NULL UNION ALL SELECT 'a')", &json!({})).unwrap();
    assert_eq!(r.rows[0]["n"], 2);
}

#[test]
fn approximate_nested_types() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT APPROX_TOP_COUNT(x, 2) AS c, APPROX_TOP_SUM(x, w, 2) AS s FROM (SELECT 'a' AS x, 2 AS w UNION ALL SELECT 'b', 1)", &json!({})).unwrap();
    let f = r.schema["fields"].as_array().unwrap();
    assert_eq!(f[0]["fields"][1]["type"], "INTEGER", "{}", r.schema);
    assert_eq!(f[1]["fields"][1]["type"], "INTEGER", "{}", r.schema);
}

#[test]
fn quantiles_boundaries_and_empty_input() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT APPROX_QUANTILES(DISTINCT x, 2) AS q FROM (SELECT 1 AS x UNION ALL SELECT 1 UNION ALL SELECT 3)",
            json!([1, 3, 3]),
        ),
        (
            "SELECT APPROX_QUANTILES(x, 2 RESPECT NULLS) AS q FROM (SELECT CAST(NULL AS INT64) AS x UNION ALL SELECT 3)",
            json!([null, 3, 3]),
        ),
        (
            "SELECT APPROX_QUANTILES(x, 2) AS q FROM (SELECT CAST(NULL AS INT64) AS x)",
            json!(null),
        ),
        (
            "SELECT APPROX_QUANTILES(x, 2) AS q FROM (SELECT 1 AS x WHERE FALSE)",
            json!(null),
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["q"], expected, "{sql}");
    }
    for n in [0, -1, 100001] {
        let sql = format!("SELECT APPROX_QUANTILES(x, {n}) FROM (SELECT 1 AS x)");
        assert!(e.query("p", &sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn top_sum_per_group_values_and_invalid_weights() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT k, APPROX_TOP_SUM(x,w,1) AS t FROM (SELECT 1 AS k, 'a' AS x, 2 AS w UNION ALL SELECT 1, 'a', 3 UNION ALL SELECT 2, 'b', 4) GROUP BY k ORDER BY k";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0]["t"][0]["value"], "a");
    assert_eq!(r.rows[0]["t"][0]["sum"], 5);
    assert_eq!(r.rows[1]["t"][0]["value"], "b");
    assert_eq!(r.rows[1]["t"][0]["sum"], 4);
    for weight in ["-1e0", "CAST('NaN' AS FLOAT64)"] {
        let sql = format!("SELECT APPROX_TOP_SUM(x,w,1) FROM (SELECT 'a' AS x, {weight} AS w)");
        assert!(e.query("p", &sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn approximate_median_arithmetic() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT IF(ABS(APPROX_QUANTILES(x,2)[OFFSET(1)]-50)<=5,1,0) AS v FROM UNNEST(GENERATE_ARRAY(1,100)) x";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|err| panic!("{sql}: {err}"));
    assert_eq!(r.rows[0]["v"], 1);
}

#[test]
fn quantile_arithmetic_in_projection() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT APPROX_QUANTILES(`vals`,2)[OFFSET(1)] - 1 AS v FROM (SELECT 1 AS vals UNION ALL SELECT 3)",
            2,
        ),
        (
            "SELECT 5 - APPROX_QUANTILES(`vals`,2)[ORDINAL(2)] AS v FROM (SELECT 1 AS vals UNION ALL SELECT 3)",
            2,
        ),
        (
            "SELECT APPROX_QUANTILES(`vals`,2)[SAFE_OFFSET(1)] - 1 AS v FROM (SELECT 1 AS vals UNION ALL SELECT 3)",
            2,
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
    }
    let sql = "SELECT ABS(APPROX_QUANTILES(x, @vals)[OFFSET(1)] - 2) AS v FROM (SELECT 1 AS x UNION ALL SELECT 3)";
    let config = json!({"parameterMode":"NAMED","queryParameters":[{"name":"vals","parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]});
    let r = e
        .query("p", sql, &config)
        .unwrap_or_else(|err| panic!("{sql}: {err}"));
    assert_eq!(r.rows[0]["v"], 1);
    let sql = "SELECT APPROX_QUANTILES(x + @vals, 2)[OFFSET(1)] - 1 AS v FROM (SELECT 1 AS x UNION ALL SELECT 3)";
    let r = e
        .query("p", sql, &config)
        .unwrap_or_else(|err| panic!("{sql}: {err}"));
    assert_eq!(r.rows[0]["v"], 4);
}

#[test]
fn top_sum_constant_keys_and_weights() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT APPROX_TOP_SUM('a', 2, 1)[OFFSET(0)].sum AS v",
            json!(2),
        ),
        (
            "SELECT APPROX_TOP_SUM('a', w, 1)[OFFSET(0)].sum AS v FROM (SELECT 2 AS w UNION ALL SELECT 3)",
            json!(5),
        ),
        (
            "SELECT APPROX_TOP_SUM(NULL, w, 1)[OFFSET(0)].sum AS v FROM (SELECT 2 AS w)",
            json!(2),
        ),
        (
            "SELECT APPROX_TOP_SUM('a', w, 1) AS v FROM (SELECT 2 AS w WHERE FALSE)",
            json!(null),
        ),
        (
            "SELECT APPROX_TOP_SUM('a', NUMERIC '0.2', 1)[OFFSET(0)].sum AS v",
            json!("0.200000000"),
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
    }
    for sql in [
        "SELECT APPROX_TOP_SUM(1, 2, 1)[OFFSET(0)].sum AS v",
        "SELECT APPROX_TOP_SUM(TRUE, 2, 1)[OFFSET(0)].sum AS v",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["v"], 2, "{sql}");
    }
    for sql in [
        "SELECT APPROX_TOP_SUM('a', -1, 1)",
        "SELECT APPROX_TOP_SUM('a', 1, 0)",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn top_sum_parameter_and_bignumeric_weights() {
    let e = Engine::open(None).unwrap();
    let config = json!({"parameterMode":"NAMED","queryParameters":[{"name":"key","parameterType":{"type":"STRING"},"parameterValue":{"value":"a"}}]});
    let sql = "SELECT APPROX_TOP_SUM(@key, w, 1)[OFFSET(0)].value AS v FROM (SELECT 2 AS w UNION ALL SELECT 3)";
    let r = e
        .query("p", sql, &config)
        .unwrap_or_else(|err| panic!("{sql}: {err}"));
    assert_eq!(r.rows[0]["v"], "a");
    for sql in [
        "SELECT APPROX_TOP_SUM(x, w, 1) AS v FROM (SELECT 'a' AS x, BIGNUMERIC '2' AS w UNION ALL SELECT 'a', BIGNUMERIC '3')",
        "SELECT APPROX_TOP_SUM('a', BIGNUMERIC '2', 1) AS v",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(
            r.rows[0]["v"][0]["sum"]["__bq_bignumeric"],
            if sql.contains("UNION") { "5" } else { "2" },
            "{sql}"
        );
    }
    let sql = "SELECT APPROX_TOP_SUM(x,w,1)[OFFSET(0)].value AS v FROM (SELECT 'a' AS x, BIGNUMERIC '9' AS w UNION ALL SELECT 'b', BIGNUMERIC '10')";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|err| panic!("{sql}: {err}"));
    assert_eq!(r.rows[0]["v"], "b");
    assert!(
        e.query(
            "p",
            "SELECT APPROX_TOP_SUM('a', BIGNUMERIC '-1', 1)",
            &json!({})
        )
        .is_err()
    );
}
