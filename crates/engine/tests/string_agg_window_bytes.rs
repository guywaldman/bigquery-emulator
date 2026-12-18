use serde_json::json;

#[test]
fn bytes_window_string_agg() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT TO_HEX(STRING_AGG(x) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)) AS v FROM UNNEST([STRUCT(1 AS i, b'\\xff' AS x), (2, b'\\x00'), (3, b'c')]) ORDER BY i",
            json!(["ff", "ff2c00", "002c63"]),
        ),
        (
            "SELECT TO_HEX(STRING_AGG(x, FROM_HEX('00FF')) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)) AS v FROM UNNEST([STRUCT(1 AS i, b'a' AS x), (2, b'b'), (3, b'c')]) ORDER BY i",
            json!(["61", "6100ff62", "6200ff63"]),
        ),
        (
            "SELECT TO_HEX(STRING_AGG(x, b'') OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)) AS v FROM UNNEST([STRUCT(1 AS i, b'a' AS x), (2, b'b')]) ORDER BY i",
            json!(["61", "6162"]),
        ),
        (
            "SELECT TO_HEX(STRING_AGG(x) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND 1 PRECEDING)) AS v FROM UNNEST([STRUCT(1 AS i, CAST(NULL AS BYTES) AS x), (2, b'a'), (3, b'b')]) ORDER BY i",
            json!([null, null, "61"]),
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(
            result.rows.iter().map(|row| &row["v"]).collect::<Vec<_>>(),
            expected.as_array().unwrap().iter().collect::<Vec<_>>(),
            "{sql}"
        );
    }
    let result = engine.query("p", "SELECT TO_HEX(STRING_AGG(IF(MOD(i,2)=1,b'a',b'b'), b'') OVER (ORDER BY i ROWS BETWEEN 2999 PRECEDING AND CURRENT ROW)) AS v FROM UNNEST(GENERATE_ARRAY(1,3000)) i QUALIFY i=3000", &json!({})).unwrap();
    assert_eq!(result.rows[0]["v"], "6162".repeat(1500));
    let result = engine.query("p", "SELECT SUM(n) AS n FROM (SELECT LENGTH(STRING_AGG(x) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)) AS n FROM (SELECT i, REPEAT(b'a',64) AS x FROM UNNEST(GENERATE_ARRAY(1,165000)) i))", &json!({})).unwrap();
    assert_eq!(result.rows[0]["n"], 21284935);
}
