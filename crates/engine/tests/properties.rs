use bq_engine::Engine;
use proptest::prelude::*;
use serde_json::json;

#[test]
fn interval_division_retains_interval_type() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT INTERVAL 1 DAY / 1 = INTERVAL 1 DAY AS equal",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["equal"], true);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    #[test]
    fn integer_operators(a in -10000i64..10000, b in 1i64..10000) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT {a} + {b} AS add, {a} - {b} AS sub, {a} * {b} AS mul, {a} < {b} AS lt, {a} = {b} AS eq, \
            {a} & {b} AS bit_and, {a} | {b} AS bit_or, {a} ^ {b} AS bit_xor");
        let result = engine.query("p", &sql, &json!({})).unwrap();
        let row = &result.rows[0];
        prop_assert_eq!(&row["add"], &json!(a + b));
        prop_assert_eq!(&row["sub"], &json!(a - b));
        prop_assert_eq!(&row["mul"], &json!(a * b));
        prop_assert_eq!(&row["lt"], &json!(a < b));
        prop_assert_eq!(&row["eq"], &json!(a == b));
        prop_assert_eq!(&row["bit_and"], &json!(a & b));
        prop_assert_eq!(&row["bit_or"], &json!(a | b));
        prop_assert_eq!(&row["bit_xor"], &json!(a ^ b));
    }

    #[test]
    fn parameter_arithmetic(a in -10000i64..10000, b in -10000i64..10000) {
        let engine = Engine::open(None).unwrap();
        let options = json!({"queryParameters":[
            {"name":"a", "parameterType":{"type":"INT64"}, "parameterValue":{"value":a.to_string()}},
            {"name":"b", "parameterType":{"type":"INT64"}, "parameterValue":{"value":b.to_string()}}
        ]});
        let result = engine.query("p", "SELECT @a + @b AS sum, @a * @b AS product", &options).unwrap();
        prop_assert_eq!(&result.rows[0]["sum"], &json!(a + b));
        prop_assert_eq!(&result.rows[0]["product"], &json!(a * b));
    }

    #[test]
    fn parameter_shapes(n in 1..28u32, s in "[a-zé]{1,8}", flag in any::<bool>()) {
        let engine = Engine::open(None).unwrap();
        let date = format!("2024-02-{n:02}");
        let scalars = [
            ("STRING", s), ("BOOL", flag.to_string()), ("INT64", n.to_string()),
            ("FLOAT64", format!("{n}.25")), ("NUMERIC", format!("{n}.123456789")),
            ("BIGNUMERIC", format!("{n}.{:038}", n)), ("BYTES", "AP8=".to_string()),
            ("JSON", format!(r#"{{"n":{n}}}"#)), ("DATE", date.clone()),
            ("TIME", format!("10:11:{n:02}.123456")), ("DATETIME", format!("{date}T12:34:56")),
            ("TIMESTAMP", format!("{date}T12:34:56+02:00")), ("INTERVAL", format!("0-0 {n} 1:2:3")),
            #[cfg(feature="geo")]
            ("GEOGRAPHY", format!("POINT ({n} {n})")),
        ].into_iter().map(|(kind, value)| (json!({"type":kind}), json!({"value":value})));
        let ranges = [
            ("DATE", date.clone()),
            ("DATETIME", format!("{date}T12:34:56.123456")),
            ("TIMESTAMP", format!("{date}T12:34:56+02:00")),
        ].into_iter().map(|(kind, value)| (
            json!({"type":"RANGE","rangeElementType":{"type":kind}}),
            json!({"rangeValue":{"start":{"value":value}}}),
        ));
        for (t, v) in scalars.chain(ranges) {
            let kind = &t["type"];
            let arr = json!({"type":"ARRAY","arrayType":t});
            let record = json!({"type":"STRUCT","structTypes":[{"name":"items","type":arr}]});
            let nested = json!({"structValues":{"items":{"arrayValues":[{"value":null},v]}}});
            let mut params = json!([
                {"parameterType":t,"parameterValue":v},
                {"parameterType":arr,"parameterValue":{"arrayValues":[v]}},
                {"parameterType":record,"parameterValue":nested},
                {"parameterType":{"type":"ARRAY","arrayType":record},"parameterValue":{"arrayValues":[nested]}},
                {"parameterType":t,"parameterValue":{"value":null}}
            ]);
            for named in [false, true] {
                let sql = if named {
                    for (i, param) in params.as_array_mut().unwrap().iter_mut().enumerate() {
                        param["name"] = json!(format!("p{i}"));
                    }
                    "SELECT @p0 AS a, @p1[0] AS b, @p2.items[1] AS c, @p3[0].items[1] AS d, @p4 AS nil"
                } else {
                    "SELECT ? AS a, ?[0] AS b, (?).items[1] AS c, ?[0].items[1] AS d, ? AS nil"
                };
                let config = json!({"queryParameters":params});
                let result = engine.query("p", sql, &config).unwrap_or_else(|e| panic!("{kind}: {e}"));
                let row = &result.rows[0];
                prop_assert!(!row["a"].is_null(), "{kind}");
                prop_assert!(row["nil"].is_null(), "{kind}");
                for name in ["b","c","d"] {
                    prop_assert_eq!(&row[name], &row["a"], "{} {}", kind, name);
                }
            }
        }
    }

    #[test]
    fn null_logic_and_comparisons(a in any::<bool>(), b in any::<bool>(), n in -100i64..100) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT {a} AND NULL AS x, {a} OR NULL AS y, NOT {b} AS z, {n} BETWEEN -10 AND 10 AS inside, {n} IN (1, \
            2, 3) AS member, NULL = {n} AS unknown");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let row = &rows[0];
        prop_assert_eq!(&row["x"], &if a { json!(null) } else { json!(false) });
        prop_assert_eq!(&row["y"], &if a { json!(true) } else { json!(null) });
        prop_assert_eq!(&row["z"], &json!(!b));
        prop_assert_eq!(&row["inside"], &json!((-10..=10).contains(&n)));
        prop_assert_eq!(&row["member"], &json!([1, 2, 3].contains(&n)));
        prop_assert_eq!(&row["unknown"], &json!(null));
    }

    #[test]
    fn aggregate_cte_window_and_sets(a in -100i64..100, b in -100i64..100, c in -100i64..100) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("WITH t AS (SELECT {a} AS x UNION ALL SELECT {b} UNION ALL SELECT {c}) SELECT COUNT(*) AS n, \
            SUM(x) AS total, MIN(x) AS lo, MAX(x) AS hi FROM t");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["n"], &json!(3));
        prop_assert_eq!(&rows[0]["total"], &json!(a + b + c));
        prop_assert_eq!(&rows[0]["lo"], &json!(a.min(b).min(c)));
        prop_assert_eq!(&rows[0]["hi"], &json!(a.max(b).max(c)));
        let sql = format!("WITH t AS (SELECT {a} AS x UNION ALL SELECT {b} UNION ALL SELECT {c}) SELECT x, \
            ROW_NUMBER() OVER (ORDER BY x) AS rn FROM t ORDER BY x");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let mut sorted = [a,b,c];
        sorted.sort();
        for (i, row) in rows.iter().enumerate() {
            prop_assert_eq!(&row["x"], &json!(sorted[i]));
            prop_assert_eq!(&row["rn"], &json!(i + 1));
        }
    }

    #[test]
    fn numeric_average_and_window_sum(a in 0i64..1000, b in 0i64..1000) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT AVG(x) AS v FROM UNNEST([NUMERIC '0.{a:09}', NUMERIC '0.{b:09}']) x");
        let result = engine.query("p", &sql, &json!({})).unwrap();
        prop_assert_eq!(&result.rows[0]["v"], &json!(format!("0.{:09}", (a + b + 1) / 2)));
        prop_assert_eq!(&result.schema["fields"][0]["type"], &json!("NUMERIC"));
        let sql = format!("SELECT SUM(x) OVER () AS v FROM UNNEST([{a},{b}]) x");
        let result = engine.query("p", &sql, &json!({})).unwrap();
        for row in &result.rows { prop_assert_eq!(&row["v"], &json!(a + b)); }
        prop_assert_eq!(&result.schema["fields"][0]["type"], &json!("INTEGER"));
    }

    #[test]
    fn joins_and_subqueries(a in -10i64..10, b in -10i64..10) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("WITH l AS (SELECT {a} AS x UNION ALL SELECT {b}), \
            r AS (SELECT {a} AS x) SELECT COUNT(*) AS n FROM l JOIN r ON l.x = r.x WHERE l.x IN (SELECT x FROM r)");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["n"], &json!(1 + i64::from(a == b)));
    }

    #[test]
    fn json_and_string_functions(n in -1000i64..1000, s in "[a-z]{0,12}") {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT JSON_VALUE(JSON '{{\"n\":{n}}}', '$.n') AS n, LENGTH('{s}') AS len, UPPER('{s}') AS upper, \
            CONCAT('{s}', '{s}') AS doubled");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["n"], &json!(n.to_string()));
        prop_assert_eq!(&rows[0]["len"], &json!(s.len()));
        prop_assert_eq!(&rows[0]["upper"], &json!(s.to_uppercase()));
        prop_assert_eq!(&rows[0]["doubled"], &json!(format!("{s}{s}")));
    }

    #[test]
    fn date_arithmetic(days in -300i64..300) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT DATE_DIFF(DATE_ADD(DATE '2020-01-01', INTERVAL {days} DAY), DATE '2020-01-01', DAY) AS days");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["days"], &json!(days));
    }

    #[test]
    fn arrays_and_structs(a in 0i64..100, b in 0i64..100) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT ARRAY_LENGTH([{a}, {b}]) AS len, [{a}, {b}][OFFSET(1)] AS element, STRUCT({a} AS x, {b} AS y).x AS field");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["len"], &json!(2));
        prop_assert_eq!(&rows[0]["element"], &json!(b));
        prop_assert_eq!(&rows[0]["field"], &json!(a));
    }

    #[test]
    fn mutations(a in -100i64..100, b in -100i64..100) {
        let engine = Engine::open(None).unwrap();
        engine.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}})).unwrap();
        engine.query("p", "CREATE TABLE `p.d.t` (x INT64)", &json!({})).unwrap();
        engine.query("p", &format!("INSERT INTO `p.d.t` VALUES ({a}), ({b})"), &json!({})).unwrap();
        engine.query("p", "UPDATE `p.d.t` SET x = x + 1 WHERE TRUE", &json!({})).unwrap();
        let rows = engine.query("p", "SELECT x FROM `p.d.t` ORDER BY x", &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["x"], &json!(a.min(b) + 1));
        prop_assert_eq!(&rows[1]["x"], &json!(a.max(b) + 1));
        engine.query("p", "DELETE FROM `p.d.t` WHERE TRUE", &json!({})).unwrap();
        let rows = engine.query("p", "SELECT COUNT(*) AS n FROM `p.d.t`", &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["n"], &json!(0));
    }

    #[test]
    fn quantified_like(s in "[ab]{1,8}") {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT '{s}' LIKE ANY ('a%', '%a') AS any_match, '{s}' LIKE ALL ('a%', '%a') AS all_match, \
            BYTE_LENGTH(b'{s}') AS bytes, BIT_LENGTH(b'{s}') AS bits");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["any_match"], &json!(s.starts_with('a') || s.ends_with('a')));
        prop_assert_eq!(&rows[0]["all_match"], &json!(s.starts_with('a') && s.ends_with('a')));
        prop_assert_eq!(&rows[0]["bytes"], &json!(s.len()));
        prop_assert_eq!(&rows[0]["bits"], &json!(s.len() * 8));
    }

    #[test]
    fn set_distinct(a in -10i64..10, b in -10i64..10) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT {a} AS x UNION DISTINCT SELECT {b} ORDER BY x");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let mut expected = vec![a, b];
        expected.sort();
        expected.dedup();
        prop_assert_eq!(rows.iter().map(|r| r["x"].as_i64().unwrap()).collect::<Vec<_>>(), expected);
    }

    #[cfg(feature = "geo")]
    #[test]
    fn geography_point_roundtrip(lon in -180i32..180, lat in -90i32..91) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT ST_X(ST_GEOGPOINT({lon}, {lat})) AS x, ST_Y(ST_GEOGPOINT({lon}, {lat})) AS y, \
            ST_DISTANCE(ST_GEOGPOINT({lon}, {lat}), ST_GEOGPOINT({lon}, {lat})) AS distance");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(rows[0]["x"].as_f64().unwrap(), f64::from(lon));
        prop_assert_eq!(rows[0]["y"].as_f64().unwrap(), f64::from(lat));
        prop_assert_eq!(rows[0]["distance"].as_f64().unwrap(), 0.0);
    }
}

#[test]
fn negative_intervals_and_byte_lengths() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT DATE_ADD(DATE '2020-01-01', interval -1 day) AS previous, \
        DATE_SUB(DATE '2020-01-01', INTERVAL -1 DAY) AS next, \
        BYTE_LENGTH(b'a') AS bytes, BIT_LENGTH(b'a') AS bits";
    let rows = engine.query("p", sql, &json!({})).unwrap().rows;
    assert_eq!(rows[0]["previous"], "2019-12-31");
    assert_eq!(rows[0]["next"], "2020-01-02");
    assert_eq!(rows[0]["bytes"], 1);
    assert_eq!(rows[0]["bits"], 8);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn shifts_unary_and_conditionals(a in 0i64..10000, shift in 0u32..8, flag in any::<bool>()) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT {a} << {shift} AS l, {a} >> {shift} AS r, -{a} AS neg, ~{a} AS inverted, IF({flag}, {a}, \
            0) AS chosen, COALESCE(NULL, {a}) AS present");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let row = &rows[0];
        prop_assert_eq!(&row["l"], &json!(a << shift));
        prop_assert_eq!(&row["r"], &json!(a >> shift));
        prop_assert_eq!(&row["neg"], &json!(-a));
        prop_assert_eq!(&row["inverted"], &json!(!a));
        prop_assert_eq!(&row["chosen"], &json!(if flag {a} else {0}));
        prop_assert_eq!(&row["present"], &json!(a));
    }

    #[test]
    fn qualify_selects_smallest(a in -50i64..50, b in -50i64..50) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("WITH t AS (SELECT {a} AS x UNION ALL SELECT {b}) SELECT x FROM t QUALIFY ROW_NUMBER() OVER (ORDER BY x) = 1");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(rows.len(), 1);
        prop_assert_eq!(&rows[0]["x"], &json!(a.min(b)));
    }
}

#[test]
fn unicode_byte_lengths() {
    let engine = Engine::open(None).unwrap();
    let rows = engine
        .query(
            "p",
            "SELECT BYTE_LENGTH('é🐝') AS n, BIT_LENGTH('é🐝') AS bits",
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(rows[0]["n"], 6);
    assert_eq!(rows[0]["bits"], 48);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn comparison_and_membership(a in -10i64..10, b in -10i64..10) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT {a}>{b} AS gt, {a}>={b} AS ge, {a}<={b} AS le, {a}!={b} AS ne, {a}<>{b} AS ne2, \
            {a} NOT BETWEEN -2 AND 2 AS outside, {a} NOT IN UNNEST([1,2,3]) AS absent, \
            {a} IS DISTINCT FROM {b} AS distinct_value, {a} IS NOT DISTINCT FROM {b} AS same");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let r = &rows[0];
        prop_assert_eq!(&r["gt"], &json!(a>b));
        prop_assert_eq!(&r["ge"], &json!(a>=b));
        prop_assert_eq!(&r["le"], &json!(a<=b));
        prop_assert_eq!(&r["ne"], &json!(a!=b));
        prop_assert_eq!(&r["ne2"], &json!(a!=b));
        prop_assert_eq!(&r["outside"], &json!(!(-2..=2).contains(&a)));
        prop_assert_eq!(&r["absent"], &json!(![1,2,3].contains(&a)));
        prop_assert_eq!(&r["distinct_value"], &json!(a!=b));
        prop_assert_eq!(&r["same"], &json!(a==b));
    }
    #[test]
    fn grouping_and_pagination(a in 0i64..10, b in 0i64..10) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("WITH t AS (SELECT {a} x UNION ALL SELECT {b} UNION ALL SELECT {a}) SELECT x, \
            COUNT(*) n FROM t GROUP BY x HAVING COUNT(*) >= 1 ORDER BY x LIMIT 1 OFFSET 0");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["x"], &json!(a.min(b)));
        prop_assert_eq!(&rows[0]["n"], &json!(if a==b {3} else if a<b {2} else {1}));
    }
    #[test]
    fn division_concat_and_predicates(a in 0i64..100, b in 1i64..100, flag in any::<bool>()) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT {a} / {b} AS quotient, 'a' || 'b' AS text, [1] || [2] AS arr, {flag} IS TRUE AS truth, \
            {flag} IS NOT FALSE AS not_false, NULL IS UNKNOWN AS unknown, NULL IS NOT NULL AS nonnull, '{a}' NOT LIKE 'x%' AS not_like");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let r = &rows[0];
        prop_assert!((r["quotient"].as_f64().unwrap() - a as f64 / b as f64).abs() < 1e-12);
        prop_assert_eq!(&r["text"], &json!("ab"));
        prop_assert_eq!(&r["arr"], &json!([1,2]));
        prop_assert_eq!(&r["truth"], &json!(flag));
        prop_assert_eq!(&r["not_false"], &json!(flag));
        prop_assert_eq!(&r["unknown"], &json!(true));
        prop_assert_eq!(&r["nonnull"], &json!(false));
        prop_assert_eq!(&r["not_like"], &json!(true));
    }
    #[test]
    fn intersect_and_except(a in 0i64..10, b in 0i64..10) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT {a} AS x INTERSECT DISTINCT SELECT {b}");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(rows.len(), usize::from(a==b));
        let sql = format!("SELECT {a} AS x EXCEPT DISTINCT SELECT {b}");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(rows.len(), usize::from(a!=b));
    }
    #[test]
    fn recursive_cte(n in 1i64..12) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("WITH RECURSIVE t AS (SELECT 1 AS x UNION ALL SELECT x + 1 FROM t WHERE x < {n}) SELECT MAX(x) AS m, COUNT(*) AS n FROM t");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["m"], &json!(n));
        prop_assert_eq!(&rows[0]["n"], &json!(n));
    }
    #[test]
    fn json_subscripts_and_array_bounds(n in 0i64..100) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT JSON_VALUE(JSON '{{\"x\":[{n}]}}'.x[0], '$') AS x, [1,2][SAFE_OFFSET(5)] AS missing");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["x"], &json!(n.to_string()));
        prop_assert_eq!(&rows[0]["missing"], &json!(null));
    }
    #[test]
    fn merge_updates_and_inserts(a in 0i64..50, b in 0i64..50) {
        let engine = Engine::open(None).unwrap();
        engine.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}})).unwrap();
        engine.query("p", "CREATE TABLE `p.d.t` (id INT64, v INT64)", &json!({})).unwrap();
        engine.query("p", &format!("INSERT INTO `p.d.t` VALUES (1, {a})"), &json!({})).unwrap();
        let sql = format!("MERGE `p.d.t` t USING (SELECT 1 AS id, {b} AS v UNION ALL SELECT 2, \
            {a}) s ON t.id = s.id WHEN MATCHED THEN UPDATE SET v = s.v WHEN NOT MATCHED THEN INSERT (id, v) VALUES (s.id, s.v)");
        engine.query("p", &sql, &json!({})).unwrap();
        let rows = engine.query("p", "SELECT v FROM `p.d.t` ORDER BY id", &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["v"], &json!(b));
        prop_assert_eq!(&rows[1]["v"], &json!(a));
    }
    #[test]
    fn pivot_values(a in 0i64..50, b in 0i64..50) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT * FROM (SELECT 'a' AS k, {a} AS v UNION ALL SELECT 'b', {b}) PIVOT (MAX(v) FOR k IN ('a', 'b'))");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["a"], &json!(a));
        prop_assert_eq!(&rows[0]["b"], &json!(b));
    }
}

#[test]
fn quoted_ctes_and_unnest_membership() {
    let engine = Engine::open(None).unwrap();
    let sql = "WITH `x`(a) AS (SELECT 2), y AS (SELECT a FROM `x`) SELECT a, a IN UNNEST([1,2]) AS found FROM y";
    let rows = engine.query("p", sql, &json!({})).unwrap().rows;
    assert_eq!(rows[0]["a"], 2);
    assert_eq!(rows[0]["found"], true);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn bytes_operators(a in 0u8..=255, b in 0u8..=255) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT TO_HEX(FROM_HEX('{a:02x}') & FROM_HEX('{b:02x}')) AS a, \
            TO_HEX(FROM_HEX('{a:02x}') | FROM_HEX('{b:02x}')) AS o, \
            TO_HEX(FROM_HEX('{a:02x}') ^ FROM_HEX('{b:02x}')) AS x, \
            TO_HEX(~FROM_HEX('{a:02x}')) AS n, \
            TO_HEX(FROM_HEX('{a:02x}') || FROM_HEX('{b:02x}')) AS c, \
            FROM_HEX('{a:02x}') & CAST(NULL AS BYTES) AS nil");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let r = &rows[0];
        prop_assert_eq!(&r["a"], &json!(format!("{:02x}", a & b)));
        prop_assert_eq!(&r["o"], &json!(format!("{:02x}", a | b)));
        prop_assert_eq!(&r["x"], &json!(format!("{:02x}", a ^ b)));
        prop_assert_eq!(&r["n"], &json!(format!("{:02x}", !a)));
        prop_assert_eq!(&r["c"], &json!(format!("{a:02x}{b:02x}")));
        prop_assert_eq!(&r["nil"], &json!(null));
        let invalid = engine.query("p", "SELECT b'a' & b'bc'", &json!({}));
        prop_assert!(invalid.is_err());
    }

    #[test]
    fn safe_array_indices(index in 0usize..6) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT [10,20][SAFE_OFFSET({index})] AS off, \
            [10,20][SAFE_ORDINAL({index})] AS ord");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let values = [10, 20];
        prop_assert_eq!(&rows[0]["off"], &json!(values.get(index)));
        prop_assert_eq!(&rows[0]["ord"], &json!(index.checked_sub(1).and_then(|i| values.get(i))));
    }

    #[test]
    fn correlated_subquery_and_precedence(a in 0i64..20, b in 0i64..20) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("WITH t AS (SELECT {a} AS x UNION ALL SELECT {b}) \
            SELECT x FROM t WHERE EXISTS (SELECT 1 FROM t AS u WHERE u.x = t.x AND u.x > 5) \
            ORDER BY x");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let mut expected = vec![a,b];
        expected.retain(|x| *x > 5);
        expected.sort();
        prop_assert_eq!(rows.iter().map(|r| r["x"].as_i64().unwrap()).collect::<Vec<_>>(), expected);
        let sql = format!("SELECT {a} + {b} * 2 AS n, TRUE OR FALSE AND FALSE AS p");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["n"], &json!(a + b * 2));
        prop_assert_eq!(&rows[0]["p"], &json!(true));
    }

    #[test]
    fn temporal_intervals(n in 0i64..100) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT DATETIME_DIFF(DATETIME '2020-01-01 00:00:00' + INTERVAL {n} DAY, \
            DATETIME '2020-01-01 00:00:00', DAY) AS days, \
            TIMESTAMP_DIFF(TIMESTAMP '2020-01-01 00:00:00+00' + INTERVAL {n} SECOND, \
            TIMESTAMP '2020-01-01 00:00:00+00', SECOND) AS seconds, \
            ((TIMESTAMP '2020-01-01 00:00:00+00' + INTERVAL {n} SECOND) - \
            TIMESTAMP '2020-01-01 00:00:00+00') = INTERVAL {n} SECOND AS difference");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["days"], &json!(n));
        prop_assert_eq!(&rows[0]["seconds"], &json!(n));
        prop_assert_eq!(&rows[0]["difference"], &json!(true));
    }
    #[test]
    fn quantified_not_like_and_unicode(s in "[ab]{1,8}", count in 0usize..8) {
        let engine = Engine::open(None).unwrap();
        let unicode = "é🐝".repeat(count);
        let sql = format!("SELECT '{s}' NOT LIKE ANY ('a%', '%a') AS any_match, \
            '{s}' NOT LIKE ALL ('a%', '%a') AS all_match, \
            NULL IS UNKNOWN AS unknown, NULL IS NOT UNKNOWN AS known, \
            BYTE_LENGTH('{unicode}') AS bytes, BIT_LENGTH('{unicode}') AS bits");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["any_match"], &json!(!s.starts_with('a') || !s.ends_with('a')));
        prop_assert_eq!(&rows[0]["all_match"], &json!(!s.starts_with('a') && !s.ends_with('a')));
        prop_assert_eq!(&rows[0]["unknown"], &json!(true));
        prop_assert_eq!(&rows[0]["known"], &json!(false));
        prop_assert_eq!(&rows[0]["bytes"], &json!(unicode.len()));
        prop_assert_eq!(&rows[0]["bits"], &json!(unicode.len() * 8));
    }
}

#[test]
fn bytes_cast_does_not_rewrite_alias() {
    let engine = Engine::open(None).unwrap();
    let rows = engine
        .query(
            "p",
            "SELECT 1 AS bytes, TO_HEX(CAST('ab' AS BYTES)) AS value, TO_HEX(CAST('é🐝' AS BYTES)) AS unicode, TO_HEX(CAST(b'ab' AS BYTES)) AS blob",
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(rows[0]["bytes"], 1);
    assert_eq!(rows[0]["value"], "6162");
    assert_eq!(rows[0]["unicode"], "c3a9f09f909d");
    assert_eq!(rows[0]["blob"], "6162");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn interval_scaling_and_null_shift(n in 1i64..20, factor in 1i64..5) {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT (INTERVAL {n} DAY * {factor}) = INTERVAL {} DAY AS product, \
            (INTERVAL {} DAY / {factor}) = INTERVAL {n} DAY AS quotient, \
            {n} << NULL AS nil", n * factor, n * factor);
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["product"], &json!(true));
        prop_assert_eq!(&rows[0]["quotient"], &json!(true));
        prop_assert_eq!(&rows[0]["nil"], &json!(null));
        let invalid = engine.query("p", &format!("SELECT {n} << -{factor}"), &json!({}));
        prop_assert!(invalid.is_err());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn remaining_scalar_operators(n in 0i64..100, flag in any::<bool>(), s in "[ab]{1,8}") {
        let engine = Engine::open(None).unwrap();
        let sql = format!("SELECT +{n} AS positive, '{s}' LIKE 'a%' AS matches, \
            NULL IS NULL AS nil, {flag} IS NOT TRUE AS not_true, {flag} IS FALSE AS is_false, \
            [{n}, {n} + 1][ORDINAL(1)] AS element, \
            STRUCT({n} AS x, {n} + 1 AS y)[OFFSET(1)] AS field, \
            '{s}' || '{s}' AS text, [{n}] || [{n} + 1] AS arr");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        let r = &rows[0];
        prop_assert_eq!(&r["positive"], &json!(n));
        prop_assert_eq!(&r["matches"], &json!(s.starts_with('a')));
        prop_assert_eq!(&r["nil"], &json!(true));
        prop_assert_eq!(&r["not_true"], &json!(!flag));
        prop_assert_eq!(&r["is_false"], &json!(!flag));
        prop_assert_eq!(&r["element"], &json!(n));
        prop_assert_eq!(&r["field"], &json!(n + 1));
        prop_assert_eq!(&r["text"], &json!(format!("{s}{s}")));
        prop_assert_eq!(&r["arr"], &json!([n, n + 1]));
    }

    #[test]
    fn bytes_shifts_and_json_key(n in 0u8..=255, shift in 0u32..8, key in "[a-z]{1,6}") {
        let engine = Engine::open(None).unwrap();
        let sql = format!("WITH t AS (SELECT '{key}' AS k) SELECT TO_HEX(FROM_HEX('{n:02x}') << {shift}) AS l, \
            TO_HEX(FROM_HEX('{n:02x}') >> {shift}) AS r, \
            JSON_VALUE(JSON '{{\"{key}\":{n}}}'[k], '$') AS field FROM t");
        let rows = engine.query("p", &sql, &json!({})).unwrap().rows;
        prop_assert_eq!(&rows[0]["l"], &json!(format!("{:02x}", n.wrapping_shl(shift))));
        prop_assert_eq!(&rows[0]["r"], &json!(format!("{:02x}", n >> shift)));
        prop_assert_eq!(&rows[0]["field"], &json!(n.to_string()));
    }
}
