use bq_engine::Engine;
use serde_json::json;

#[test]
fn extract_all_supports_binary_and_existing_strings() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT REGEXP_EXTRACT_ALL(b'banana', b'a(n)a') AS b, REGEXP_EXTRACT_ALL(b'abc', b'') AS empty, REGEXP_EXTRACT_ALL(b'\\xffx\\xff', b'\\xff') AS non_utf8, REGEXP_EXTRACT_ALL('banana', 'a(n)a') AS s, REGEXP_EXTRACT_ALL(NULL, b'a') IS NULL AS n", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"b":["bg=="],"empty":["","",""],"non_utf8":["/w==","/w=="],"s":["n"],"n":true})
        ]
    );
    let optional = e.query("p", "SELECT REGEXP_EXTRACT_ALL(b'', b'(abc)?') AS v, REGEXP_EXTRACT_ALL(b'aabca', b'a*') AS repeat", &json!({})).unwrap();
    assert_eq!(
        optional.rows,
        vec![json!({"v":[""], "repeat":["YWE=", "", "", "YQ=="]})]
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT REGEXP_EXTRACT_ALL(NULL, NULL) IS NULL AS n",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"n":true})]
    );
    assert!(
        e.query("p", "SELECT REGEXP_EXTRACT_ALL(b'abc', 'a')", &json!({}))
            .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT REGEXP_EXTRACT_ALL(b'abc', b'(a)(b)')",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn regexp_array_works_in_correlated_like_quantifiers() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT x, x LIKE ANY UNNEST(REGEXP_EXTRACT_ALL('Value1','l')) AS a, x LIKE ALL UNNEST(REGEXP_EXTRACT_ALL('Value1','l')) AS b FROM UNNEST(['l','x']) x ORDER BY x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"x":"l","a":true,"b":true}),
            json!({"x":"x","a":false,"b":false})
        ]
    );
}
