use bq_engine::Engine;
use serde_json::json;

#[test]
fn ip_values_types_and_dynamic_inputs() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            r#"
        SELECT ip, TO_HEX(NET.IP_FROM_STRING(ip)) AS bytes,
          NET.IP_TO_STRING(NET.IP_FROM_STRING(ip)) AS roundtrip,
          TYPEOF(NET.IP_FROM_STRING(ip)) AS bytes_type,
          TYPEOF(NET.IP_TO_STRING(NET.IP_FROM_STRING(ip))) AS string_type
        FROM UNNEST(['48.49.50.51', '::1', '::ffff:192.0.2.128', '::192.0.2.128']) AS ip WITH OFFSET AS ord
        ORDER BY ord
    "#,
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows.len(), 4);
    for (row, (hex, address)) in result.rows.iter().zip([
        ("30313233", "48.49.50.51"),
        ("00000000000000000000000000000001", "::1"),
        ("00000000000000000000ffffc0000280", "::ffff:192.0.2.128"),
        ("000000000000000000000000c0000280", "::192.0.2.128"),
    ]) {
        assert_eq!(row["bytes"], hex);
        assert_eq!(row["roundtrip"], address);
        assert_eq!(row["bytes_type"], "BYTES");
        assert_eq!(row["string_type"], "STRING");
    }
    let result = engine
        .query(
            "p",
            r#"
        SELECT TO_HEX(NET.IPV4_FROM_INT64(-2147483648)) AS min,
          TO_HEX(NET.IPV4_FROM_INT64(-1)) AS neg,
          NET.IPV4_TO_INT64(NET.IPV4_FROM_INT64(4294967295)) AS max,
          TO_HEX(NET.IP_NET_MASK(4, 0)) AS mask0,
          TO_HEX(NET.IP_NET_MASK(4, 20)) AS mask20,
          TO_HEX(NET.IP_NET_MASK(16, 128)) AS mask128,
          TO_HEX(NET.IP_TRUNC(NET.IP_FROM_STRING('170.187.204.221'), 11)) AS trunc,
          NET.IP_TO_STRING(NET.IP_TRUNC(NET.IP_FROM_STRING('2001:db8::1'), 32)) AS trunc6,
          NET.SAFE_IP_FROM_STRING('1.2.3.4/32') AS invalid,
          TO_HEX(NET.SAFE_IP_FROM_STRING('48.49.50.51')) AS safe_valid,
          IF(FALSE, NET.IP_FROM_STRING('bad'), NET.IP_FROM_STRING('48.49.50.51')) AS guarded,
          NET.IP_FROM_STRING(CAST(NULL AS STRING)) AS nil,
          NET.IP_NET_MASK(4, CAST(NULL AS INT64)) AS nil_mask,
          TYPEOF(NET.IPV4_TO_INT64(b'0123')) AS int_type
    "#,
            &json!({}),
        )
        .unwrap();
    let row = &result.rows[0];
    for (key, value) in [
        ("min", "80000000"),
        ("neg", "ffffffff"),
        ("mask0", "00000000"),
        ("mask20", "fffff000"),
        ("mask128", "ffffffffffffffffffffffffffffffff"),
        ("trunc", "aaa00000"),
        ("trunc6", "2001:db8::"),
        ("int_type", "INT64"),
    ] {
        assert_eq!(row[key], value, "{key}");
    }
    assert_eq!(row["max"], json!(4294967295_i64));
    assert_eq!(row["safe_valid"], "30313233");
    assert_eq!(row["guarded"], "MDEyMw==");
    for key in ["invalid", "nil", "nil_mask"] {
        assert!(row[key].is_null(), "{key}");
    }
}

#[test]
fn ip_errors_and_safe_calls() {
    let engine = Engine::open(None).unwrap();
    for sql in [
        "SELECT NET.IP_FROM_STRING(' 1.2.3.4')",
        "SELECT NET.IP_FROM_STRING('1.2.3.4/32')",
        "SELECT NET.IP_TO_STRING(b'abc')",
        "SELECT NET.IPV4_TO_INT64(b'abc')",
        "SELECT NET.IPV4_FROM_INT64(-2147483649)",
        "SELECT NET.IPV4_FROM_INT64(4294967296)",
        "SELECT NET.IP_NET_MASK(5, 0)",
        "SELECT NET.IP_NET_MASK(4, -1)",
        "SELECT NET.IP_NET_MASK(16, 129)",
        "SELECT NET.IP_TRUNC(b'abc', 0)",
        "SELECT NET.IP_TRUNC(b'0123', 33)",
        "SELECT NET.DOES_NOT_EXIST('x')",
        "SELECT NET.IP_FROM_STRING(42)",
        "SELECT NET.IP_TO_STRING('0123')",
        "SELECT NET.IPV4_TO_INT64('1.2.3.4')",
        "SELECT NET.IPV4_TO_INT64('0123')",
        "SELECT NET.IP_NET_MASK(4.2, 2)",
        "SELECT NET.IP_NET_MASK(4)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let err = engine
        .query(
            "p",
            "SELECT SAFE.NET.IP_TO_STRING(ERROR('boom'))",
            &json!({}),
        )
        .err()
        .expect("expected argument error");
    assert!(format!("{err:?}").contains("boom"), "{err:?}");
    let result = engine
        .query(
            "p",
            r#"
        SELECT SAFE.NET.IP_FROM_STRING('bad') AS a,
          SAFE.NET.IP_TO_STRING(b'bad') AS b,
          NET . IP_TO_STRING(b'0123') AS c
    "#,
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["a"].is_null());
    assert!(result.rows[0]["b"].is_null());
    assert_eq!(result.rows[0]["c"], "48.49.50.51");
}

#[test]
fn untyped_nulls_and_nested_host() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            r#"
        SELECT NET.IP_FROM_STRING(NULL) AS a, NET.SAFE_IP_FROM_STRING(NULL) AS b,
          NET.IP_TO_STRING(NULL) AS c, NET.IP_NET_MASK(NULL,NULL) AS d,
          NET.IP_TRUNC(NULL,NULL) AS e, NET.IPV4_FROM_INT64(NULL) AS f,
          NET.IPV4_TO_INT64(NULL) AS g, NET.HOST(NULL) AS h,
          NET.PUBLIC_SUFFIX(NULL) AS i, NET.REG_DOMAIN(NULL) AS j,
          NET.HOST(NET.HOST('https://www.Example.com/path')) AS host
    "#,
            &json!({}),
        )
        .unwrap();
    for (i, ty) in [
        "BYTES", "BYTES", "STRING", "BYTES", "BYTES", "BYTES", "INTEGER", "STRING", "STRING",
        "STRING",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(result.schema["fields"][i]["type"], ty);
        assert!(result.rows[0][((b'a' + i as u8) as char).to_string()].is_null());
    }
    assert_eq!(result.rows[0]["host"], "www.Example.com");
}

#[test]
fn url_parts_preserve_original_spelling_and_icann_rules() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            r#"
        SELECT url, NET.HOST(url) AS host, NET.PUBLIC_SUFFIX(url) AS suffix,
          NET.REG_DOMAIN(url) AS domain
        FROM UNNEST(['//user:password@www.Example.Co.UK:80/path',
          'https://[::1]:80', 'http://例子.卷筒纸.中国',
          'http://compute.amazonaws.com', 'http://a.unknowninvalidtld',
          'http://Google..COM', '', 'http://foo.bar.sch.uk',
          'http://www.city.kawasaki.jp', 'http://例子。卷筒纸。中国',
          'http://www.example.ΕΛ']) AS url WITH OFFSET AS ord
        ORDER BY ord
    "#,
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows.len(), 11);
    let expected = [
        (
            json!("www.Example.Co.UK"),
            json!("Co.UK"),
            json!("Example.Co.UK"),
        ),
        (json!("[::1]"), json!(null), json!(null)),
        (
            json!("例子.卷筒纸.中国"),
            json!("中国"),
            json!("卷筒纸.中国"),
        ),
        (
            json!("compute.amazonaws.com"),
            json!("com"),
            json!("amazonaws.com"),
        ),
        (json!("a.unknowninvalidtld"), json!(null), json!(null)),
        (json!("Google..COM"), json!(null), json!(null)),
        (json!(null), json!(null), json!(null)),
        (
            json!("foo.bar.sch.uk"),
            json!("bar.sch.uk"),
            json!("foo.bar.sch.uk"),
        ),
        (
            json!("www.city.kawasaki.jp"),
            json!("kawasaki.jp"),
            json!("city.kawasaki.jp"),
        ),
        (
            json!("例子。卷筒纸。中国"),
            json!("中国"),
            json!("卷筒纸。中国"),
        ),
        (json!("www.example.ΕΛ"), json!("ΕΛ"), json!("example.ΕΛ")),
    ];
    for (row, (host, suffix, domain)) in result.rows.iter().zip(expected) {
        assert_eq!(row["host"], host, "{}", row["url"]);
        assert_eq!(row["suffix"], suffix, "{}", row["url"]);
        assert_eq!(row["domain"], domain, "{}", row["url"]);
    }
}
