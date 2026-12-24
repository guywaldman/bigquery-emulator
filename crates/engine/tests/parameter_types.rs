use proptest::prelude::*;
use serde_json::json;

#[test]
fn empty_array_query_parameters() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for value in [json!({"arrayValues": []}), json!({})] {
        let config = json!({"queryParameters": [{
            "name": "ids", "parameterType": {"type": "ARRAY", "arrayType": {"type": "INT64"}},
            "parameterValue": value
        }]});
        let result = engine
            .query(
                "p",
                "SELECT @ids AS ids, ARRAY_LENGTH(@ids) AS n, 1 IN UNNEST(@ids) AS found",
                &config,
            )
            .unwrap();
        assert_eq!(result.rows[0]["ids"], json!([]));
        assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
        assert_eq!(result.schema["fields"][0]["mode"], "REPEATED");
        assert_eq!(result.rows[0]["n"], 0);
        assert_eq!(result.rows[0]["found"], false);
    }
    let config = json!({"parameterMode": "POSITIONAL", "queryParameters": [{
        "parameterType": {"type": "ARRAY", "arrayType": {"type": "STRUCT", "structTypes": [
            {"name": "id", "type": {"type": "INT64"}},
            {"name": "label", "type": {"type": "STRING"}}
        ]}}, "parameterValue": {}
    }]});
    let result = engine.query("p", "SELECT ? AS records", &config).unwrap();
    assert_eq!(result.rows[0]["records"], json!([]));
    assert_eq!(result.schema["fields"][0]["type"], "RECORD");
    assert_eq!(result.schema["fields"][0]["mode"], "REPEATED");
    assert_eq!(result.schema["fields"][0]["fields"][0]["type"], "INTEGER");
    assert_eq!(result.schema["fields"][0]["fields"][1]["type"], "STRING");

    let config = json!({"queryParameters": [{
        "name": "ids", "parameterType": {"type": "ARRAY", "arrayType": {"type": "INT64"}},
        "parameterValue": {"value": null}
    }]});
    let result = engine
        .query(
            "p",
            "SELECT @ids IS NULL AS is_null, ARRAY_LENGTH(@ids) AS n",
            &config,
        )
        .unwrap();
    assert_eq!(result.rows[0]["is_null"], true);
    assert_eq!(result.rows[0]["n"], json!(null));
}

#[test]
fn range_and_interval() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[
        {"name":"r","parameterType":{"type":"RANGE","rangeElementType":{"type":"DATE"}},"parameterValue":{"rangeValue":{"start":{"value":"2020-01-01"},"end":{"value":"2021-01-01"}}}},
        {"name":"i","parameterType":{"type":"INTERVAL"},"parameterValue":{"value":"1-2 3 4:5:6"}}
    ]});
    let result = engine.query("p", "SELECT RANGE_START(@r) AS s, RANGE_END(@r) AS e, RANGE_CONTAINS(@r, DATE '2020-02-01') AS c, @i AS i", &config).unwrap();
    assert_eq!(result.rows[0]["s"], "2020-01-01");
    assert_eq!(result.rows[0]["e"], "2021-01-01");
    assert_eq!(result.rows[0]["c"], true);
    assert_eq!(result.rows[0]["i"], "1-2 3 4:5:6");
}

#[test]
fn bignumeric_exact_and_range_schema() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let v = "12345678901234567890123456789012345678.12345678901234567890123456789012345678";
    let config = json!({"queryParameters":[
        {"name":"n","parameterType":{"type":"BIGDECIMAL"},"parameterValue":{"value":v}},
        {"name":"r","parameterType":{"type":"RANGE","rangeElementType":{"type":"DATE"}},"parameterValue":{"rangeValue":{}}}
    ]});
    let result = engine
        .query("p", "SELECT @n AS n, @r AS r", &config)
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(result.rows[0]["n"]["__bq_bignumeric"], v);
    assert_eq!(result.schema["fields"][1]["type"], "RANGE");
    assert_eq!(
        result.schema["fields"][1]["rangeElementType"]["type"],
        "DATE"
    );
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(24))]
    #[test]
    fn interval_roundtrip(days in -1000i32..1000, hours in 0u32..24, minutes in 0u32..60, seconds in 0u32..60) {
        let engine = crate::read_only_engine();
        let value = format!("0-0 {days} {hours}:{minutes}:{seconds}");
        let config = json!({"queryParameters":[{"name":"i","parameterType":{"type":"INTERVAL"},"parameterValue":{"value":value}}]});
        let result = engine.query("p", "SELECT @i AS i", &config).unwrap();
        proptest::prop_assert_eq!(&result.rows[0]["i"], &json!(value));
    }
}

#[test]
fn nested_parameters_and_nulls() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[
        {"name":"a","parameterType":{"type":"ARRAY","arrayType":{"type":"BIGNUMERIC"}},"parameterValue":{"arrayValues":[{"value":null},{"value":"0.00000000000000000000000000000000000001"}]}},
        {"name":"r","parameterType":{"type":"RANGE","rangeElementType":{"type":"DATE"}},"parameterValue":{"value":null}}
    ]});
    let result = engine
        .query("p", "SELECT @a AS a, @r AS r", &config)
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(result.rows[0]["a"][0], json!(null));
    assert_eq!(
        result.rows[0]["a"][1]["__bq_bignumeric"],
        "0.00000000000000000000000000000000000001"
    );
    assert_eq!(result.rows[0]["r"], json!(null));
}

#[test]
fn range_bounds_and_types() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (typ, start, end, literal) in [
        ("DATE", "2020-01-01", "2021-01-01", "DATE '2020-06-01'"),
        (
            "DATETIME",
            "2020-01-01T00:00:00",
            "2021-01-01T00:00:00",
            "DATETIME '2020-06-01 00:00:00'",
        ),
        (
            "TIMESTAMP",
            "2020-01-01T00:00:00Z",
            "2021-01-01T00:00:00Z",
            "TIMESTAMP '2020-06-01 00:00:00+00'",
        ),
    ] {
        for (s, e) in [
            (Some(start), Some(end)),
            (None, Some(end)),
            (Some(start), None),
            (None, None),
        ] {
            let config = json!({"queryParameters":[{"name":"r","parameterType":{"type":"RANGE","rangeElementType":{"type":typ}},"parameterValue":{"rangeValue":{"start":{"value":s},"end":{"value":e}}}}]});
            let result = engine
                .query(
                    "p",
                    &format!("SELECT RANGE_CONTAINS(@r, {literal}) AS c"),
                    &config,
                )
                .unwrap();
            assert_eq!(result.rows[0]["c"], true);
        }
        let bad = json!({"queryParameters":[{"name":"r","parameterType":{"type":"RANGE","rangeElementType":{"type":typ}},"parameterValue":{"rangeValue":{"start":{"value":end},"end":{"value":start}}}}]});
        assert!(engine.query("p", "SELECT @r", &bad).is_err());
    }
}

#[test]
fn scientific_bignumeric_and_invalid_values() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = |typ, v| json!({"queryParameters":[{"name":"n","parameterType":{"type":typ},"parameterValue":{"value":v}}]});
    for (v, expected) in [
        ("1E-38", "0.00000000000000000000000000000000000001"),
        ("-1.20e+3", "-1200"),
        ("12e-1", "1.2"),
        (".5e1", "5"),
    ] {
        let result = engine
            .query("p", "SELECT @n AS n", &config("BIGDECIMAL", json!(v)))
            .unwrap();
        assert_eq!(result.rows[0]["n"]["__bq_bignumeric"], expected);
    }
    for v in ["--1", "+-1", "1e", "1e--1", "1e-39", "1e39", "1.2.3", "NaN"] {
        assert!(
            engine
                .query("p", "SELECT @n", &config("BIGNUMERIC", json!(v)))
                .is_err(),
            "{v}"
        );
    }
    for typ in ["BIGNUMERIC", "BIGDECIMAL", "INTERVAL", "INT64"] {
        assert!(
            engine
                .query("p", "SELECT @n", &config(typ, json!(123)))
                .is_err(),
            "{typ}"
        );
        assert_eq!(
            engine
                .query("p", "SELECT @n AS n", &config(typ, json!(null)))
                .unwrap()
                .rows[0]["n"],
            json!(null)
        );
    }
}

#[test]
fn range_relations() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let parameter = |name, start, end| json!({"name":name,"parameterType":{"type":"RANGE","rangeElementType":{"type":"DATE"}},"parameterValue":{"rangeValue":{"start":{"value":start},"end":{"value":end}}}});
    let config = json!({"queryParameters":[parameter("a", Some("2020-01-01"), Some("2021-01-01")), parameter("b", Some("2020-06-01"), Some("2021-01-01")), parameter("c", Some("2021-01-01"), None::<&str>), parameter("d", None::<&str>, None::<&str>)]});
    let result = engine.query("p", "SELECT RANGE_CONTAINS(@a,@b) AS contains, RANGE_CONTAINS(@a,@d) AS unbounded, RANGE_OVERLAPS(@a,@b) AS overlaps, RANGE_OVERLAPS(@a,@c) AS adjacent", &config).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"contains":true,"unbounded":false,"overlaps":true,"adjacent":false})
    );
}

#[test]
fn bignumeric_arithmetic() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[
        {"name":"a","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"12345678901234567890123456789012345678.12345678901234567890123456789012345678"}},
        {"name":"b","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"0.00000000000000000000000000000000000001"}},
        {"name":"null","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":null}},
        {"name":"max","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"578960446186580977117854925043439539266.34992332820282019728792003956564819967"}},
        {"name":"min","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"-578960446186580977117854925043439539266.34992332820282019728792003956564819968"}}
    ]});
    let result = engine.query("p", "SELECT @a + @b AS sum, @a - @b AS diff, -@b AS neg, 1 + @b AS plus, 1 - @b AS minus, @null + @b AS n, 1 + 2 AS normal", &config).unwrap();
    for (field, value) in [
        (
            "sum",
            "12345678901234567890123456789012345678.12345678901234567890123456789012345679",
        ),
        (
            "diff",
            "12345678901234567890123456789012345678.12345678901234567890123456789012345677",
        ),
        ("neg", "-0.00000000000000000000000000000000000001"),
        ("plus", "1.00000000000000000000000000000000000001"),
        ("minus", "0.99999999999999999999999999999999999999"),
    ] {
        assert_eq!(result.rows[0][field]["__bq_bignumeric"], value, "{field}");
    }
    assert_eq!(result.rows[0]["n"], json!(null));
    assert_eq!(result.rows[0]["normal"], 3);
    let result = engine
        .query(
            "p",
            "SELECT @a > @b AS gt, @b = 1 AS eq, @min < 0 AS neg, @null = @b AS n",
            &config,
        )
        .unwrap();
    assert_eq!(
        result.rows[0],
        json!({"gt":true,"eq":false,"neg":true,"n":null})
    );
    assert!(engine.query("p", "SELECT @max + @b", &config).is_err());
    assert!(engine.query("p", "SELECT @min - @b", &config).is_err());
    assert!(engine.query("p", "SELECT -@min", &config).is_err());
    let result = engine
        .query("p", "SELECT DATE '2024-01-01' + 1 AS d", &config)
        .unwrap();
    assert_eq!(result.rows[0]["d"], "2024-01-02");
}

#[test]
fn bignumeric_equality() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let params = [("a", "1.0000"), ("b", "1"), ("c", ".5"), ("d", "0.5"), ("e", "1.00000000000000000000000000000000000001")]
        .into_iter().map(|(name, value)| json!({"name":name,"parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":value}})).chain([json!({"name":"n","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":null}})]).collect::<Vec<_>>();
    let result = engine.query("p", "SELECT @a = @b AS same, @c = @d AS fraction, @a = 1 AS integer, 1 = @b AS reverse, @e = @b AS precision, @n = @b AS n", &json!({"queryParameters":params})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"same":true,"fraction":true,"integer":true,"reverse":true,"precision":false,"n":null})
    );
}

#[test]
fn invalid_interval_components() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for value in [
        "--1-0 0 0:0:0",
        "1-+2 0 0:0:0",
        "0-12 0 0:0:0",
        "0-0 0 --1:0:0",
        "0-0 0 1:+2:0",
        "0-0 0 1:0:+2",
        "0-0 0 0:60:0",
        "0-0 0 0:0:60",
        "0-0 0 0:0:0.1234567",
    ] {
        let cfg = json!({"queryParameters":[{"name":"i","parameterType":{"type":"INTERVAL"},"parameterValue":{"value":value}}]});
        assert!(engine.query("p", "SELECT @i", &cfg).is_err(), "{value}");
    }
}

#[test]
fn bignumeric_product_and_quotient() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[
        {"name":"a","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"1.5"}},
        {"name":"n","parameterType":{"type":"NUMERIC"},"parameterValue":{"value":"0.25"}},
        {"name":"b","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"0.00000000000000000000000000000000000001"}}
    ]});
    let r = engine
        .query(
            "p",
            "SELECT @a * @b AS p, @b / 2 AS q, @a / 2 AS h",
            &config,
        )
        .unwrap();
    assert_eq!(
        r.rows[0]["p"]["__bq_bignumeric"],
        "0.00000000000000000000000000000000000002"
    );
    assert_eq!(
        r.rows[0]["q"]["__bq_bignumeric"],
        "0.00000000000000000000000000000000000001"
    );
    assert_eq!(r.rows[0]["h"]["__bq_bignumeric"], "0.75");
    let r = engine
        .query("p", "SELECT DIV(@a, 2) AS d, MOD(@a, 1) AS m, SAFE_DIVIDE(@a, 0) AS s, SAFE_MULTIPLY(@a, @b) AS p, @a + @n AS n, @a / @n AS q, @a * 2e0 AS f", &config)
        .unwrap();
    assert_eq!(r.rows[0]["d"]["__bq_bignumeric"], "0");
    assert_eq!(r.rows[0]["m"]["__bq_bignumeric"], "0.5");
    assert_eq!(r.rows[0]["n"]["__bq_bignumeric"], "1.75");
    assert_eq!(r.rows[0]["q"]["__bq_bignumeric"], "6");
    assert_eq!(r.rows[0]["f"], json!(3.0));
    assert_eq!(r.rows[0]["s"], json!(null));
    assert_eq!(
        r.rows[0]["p"]["__bq_bignumeric"],
        "0.00000000000000000000000000000000000002"
    );
}

#[test]
fn bignumeric_literals_cast_and_parse() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT BIGNUMERIC '1.25' AS a, BIGNUMERIC \"1.25\" AS quoted, CAST('0.000000000000000000000000000000000000005' AS BIGNUMERIC) AS b, SAFE_CAST('bad' AS BIGNUMERIC) AS c, PARSE_BIGNUMERIC(' - 1,2.34 ') AS d, PARSE_NUMERIC(' 12.34e-1  +') AS n", &json!({})).unwrap();
    assert_eq!(result.rows[0]["a"]["__bq_bignumeric"], "1.25");
    assert_eq!(result.rows[0]["quoted"]["__bq_bignumeric"], "1.25");
    assert_eq!(
        result.rows[0]["b"]["__bq_bignumeric"],
        "0.00000000000000000000000000000000000001"
    );
    assert_eq!(result.rows[0]["c"], json!(null));
    assert_eq!(result.rows[0]["d"]["__bq_bignumeric"], "-12.34");
    assert_eq!(result.rows[0]["n"], "1.234000000");
}

#[test]
fn float_division_overflow() {
    let engine = bq_engine::Engine::open(None).unwrap();
    assert!(
        engine
            .query("p", "SELECT 1e300 / 1e-300", &json!({}))
            .is_err()
    );
    let result = engine
        .query("p", "SELECT SAFE_DIVIDE(1e300, 1e-300) AS n", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["n"], json!(null));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn bignumeric_integer_product_matches_i128(a in any::<i64>(), b in any::<i32>()) {
        let engine = crate::read_only_engine();
        let config = json!({"queryParameters":[
            {"name":"a","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":a.to_string()}},
            {"name":"b","parameterType":{"type":"INT64"},"parameterValue":{"value":b.to_string()}}
        ]});
        let result = engine.query("p", "SELECT @a * @b AS p, SAFE_MULTIPLY(@a, @b) AS s", &config).unwrap();
        let expected = (i128::from(a) * i128::from(b)).to_string();
        prop_assert_eq!(result.rows[0]["p"]["__bq_bignumeric"].as_str(), Some(expected.as_str()));
        prop_assert_eq!(result.rows[0]["s"]["__bq_bignumeric"].as_str(), Some(expected.as_str()));
    }
}

#[test]
fn bignumeric_safe_overflow_and_zero() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[
        {"name":"max","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"578960446186580977117854925043439539266.34992332820282019728792003956564819967"}},
        {"name":"min","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"-578960446186580977117854925043439539266.34992332820282019728792003956564819968"}},
        {"name":"ulp","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"0.00000000000000000000000000000000000001"}}
    ]});
    let r = engine.query("p", "SELECT SAFE_ADD(@max,@ulp) AS a, SAFE_SUBTRACT(@min,@ulp) AS b, SAFE_NEGATE(@min) AS c, SAFE_MULTIPLY(@max,2) AS d, SAFE_DIVIDE(@max,0) AS e", &config).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"a":null,"b":null,"c":null,"d":null,"e":null})
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn bignumeric_full_precision_identity(fraction in 1u128..10u128.pow(38), negative in any::<bool>()) {
        let engine = crate::read_only_engine();
        let input = format!("{}0.{fraction:038}", if negative { "-" } else { "" });
        let config = json!({"queryParameters":[{"name":"n","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":input}}]});
        let result = engine.query("p", "SELECT @n * 1 AS p, @n / 1 AS q", &config).unwrap();
        let expected = input.trim_end_matches('0').trim_end_matches('.');
        prop_assert_eq!(result.rows[0]["p"]["__bq_bignumeric"].as_str(), Some(expected));
        prop_assert_eq!(result.rows[0]["q"]["__bq_bignumeric"].as_str(), Some(expected));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn bignumeric_generated_overflow(ulp in 1u16..1000, negative in any::<bool>()) {
        let engine = crate::read_only_engine();
        let limit = if negative { "-578960446186580977117854925043439539266.34992332820282019728792003956564819968" } else { "578960446186580977117854925043439539266.34992332820282019728792003956564819967" };
        let step = format!("{}0.{ulp:038}", if negative { "-" } else { "" });
        let config = json!({"queryParameters":[
            {"name":"limit","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":limit}},
            {"name":"step","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":step}}
        ]});
        let result = engine.query("p", "SELECT SAFE_ADD(@limit,@step) AS v", &config).unwrap();
        prop_assert_eq!(&result.rows[0]["v"], &json!(null));
        prop_assert!(engine.query("p", "SELECT @limit + @step", &config).is_err());
    }
}

#[test]
fn bignumeric_cast_to_scalar() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT CAST(BIGNUMERIC '1.5' AS INT64) AS i, CAST(BIGNUMERIC '1.5' AS STRING) AS s, CAST(BIGNUMERIC '1.5' AS FLOAT64) AS f, CAST(BIGNUMERIC '1.5' AS NUMERIC) AS n, SAFE_CAST(BIGNUMERIC '578960446186580977117854925043439539266' AS INT64) AS bad", &json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"i":2,"s":"1.5","f":1.5,"n":"1.500000000","bad":null})
    );
}

#[test]
fn bignumeric_sql_table_insert() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query("p", "CREATE TABLE `p.d.t` (n BIGNUMERIC)", &json!({}))
        .unwrap();
    engine
        .query(
            "p",
            "INSERT INTO `p.d.t` VALUES (BIGNUMERIC '1.1234567890123456789')",
            &json!({}),
        )
        .unwrap();
    let r = engine
        .query("p", "SELECT n FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(r.rows[0]["n"]["__bq_bignumeric"], "1.1234567890123456789");
}

#[test]
fn nested_bignumeric_arithmetic() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"name":"n","parameterType":{"type":"BIGNUMERIC"},"parameterValue":{"value":"1.25"}}]});
    let mut expr = "@n".to_string();
    for _ in 0..6 {
        expr = format!("({expr} * 2 + 1) / 3");
    }
    let result = engine
        .query("p", &format!("SELECT {expr}"), &config)
        .unwrap();
    let value = result.rows[0].as_object().unwrap().values().next().unwrap();
    assert_eq!(
        value["__bq_bignumeric"],
        "1.02194787379972565157750342935528120713"
    );
    let result = engine
        .query(
            "p",
            "SELECT (BIGNUMERIC '1.25' * 2 + 1) / 3 AS value",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows[0]["value"]["__bq_bignumeric"],
        "1.16666666666666666666666666666666666667"
    );
}

#[test]
fn scalar_parameter_formats_and_safe_errors() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = |typ: &str, value: &str| json!({"queryParameters":[{"name":"n","parameterType":{"type":typ},"parameterValue":{"value":value}}]});
    for value in ["TRUE", "True", "true"] {
        assert_eq!(
            engine
                .query("p", "SELECT @n AS n", &config("BOOL", value))
                .unwrap()
                .rows[0]["n"],
            true
        );
    }
    for value in [
        "2016-12-07 08:00:00",
        "2016-12-07 08:00:00 UTC",
        "2016-12-07T08:00:00Z",
        "2016-12-07 03:00:00-05:00",
        "2016-12-07 03:00:00 America/New_York",
    ] {
        let result = engine
            .query(
                "p",
                "SELECT @n = TIMESTAMP '2016-12-07 08:00:00+00' AS ok",
                &config("TIMESTAMP", value),
            )
            .unwrap_or_else(|e| panic!("{value}: {e}"));
        assert_eq!(result.rows[0]["ok"], true, "{value}");
    }
    for (typ, value) in [
        ("INT64", "bad"),
        ("FLOAT64", "bad"),
        ("BOOL", "maybe"),
        ("BYTES", "!"),
        ("DATE", "bad"),
        ("TIME", "bad"),
        ("TIMESTAMP", "bad"),
        ("DATETIME", "bad"),
        ("TIMESTAMP", "2020-01-01 00:00:00.1234567 UTC"),
    ] {
        let error = engine
            .query("p", "SELECT @n", &config(typ, value))
            .err()
            .unwrap();
        assert_eq!(error.to_string(), format!("Invalid {typ} parameter value"));
    }
}

#[test]
fn interval_parameters_enforce_component_bounds() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for value in [
        "10000-1 0 0:0:0",
        "0-0 3660001 0:0:0",
        "P10000Y1M",
        "P3660001D",
    ] {
        let config = json!({"queryParameters":[{"name":"i","parameterType":{"type":"INTERVAL"},"parameterValue":{"value":value}}]});
        assert!(engine.query("p", "SELECT @i", &config).is_err(), "{value}");
    }
}
