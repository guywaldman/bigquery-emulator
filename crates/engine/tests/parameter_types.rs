use serde_json::json;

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
        let engine = bq_engine::Engine::open(None).unwrap();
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
