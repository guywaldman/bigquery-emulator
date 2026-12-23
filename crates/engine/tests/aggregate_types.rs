use serde_json::json;
#[test]
fn aggregate_types() {
    let e = bq_engine::Engine::open(None).unwrap();
    for (sql, value, typ) in [
        ("SELECT SUM(x) v FROM UNNEST([1,2]) x", json!(3), "INTEGER"),
        (
            "SELECT SUM(SUM(x)) OVER () v FROM UNNEST([1,2]) x",
            json!(3),
            "INTEGER",
        ),
        ("SELECT COUNTIF(NULL) v", json!(0), "INTEGER"),
        (
            "SELECT COUNTIF(x > 2) v FROM UNNEST([1,2,3,4]) x",
            json!(2),
            "INTEGER",
        ),
        (
            "SELECT SUM(AVG(x)) OVER () v FROM UNNEST([1,2]) x",
            json!(1.5),
            "FLOAT",
        ),
        (
            "SELECT SUM(SUM(x)) OVER () v FROM UNNEST([NUMERIC '1.25', NUMERIC '2.50']) x",
            json!("3.750000000"),
            "NUMERIC",
        ),
        ("SELECT AVG(x) v FROM UNNEST([1,2]) x", json!(1.5), "FLOAT"),
        (
            "SELECT AVG(x) OVER () v FROM UNNEST([1,2]) x",
            json!(1.5),
            "FLOAT",
        ),
        (
            "SELECT TYPEOF(SUM(x)) v FROM UNNEST([1,2]) x",
            json!("INT64"),
            "STRING",
        ),
        (
            "SELECT TYPEOF(AVG(x)) v FROM UNNEST([NUMERIC '1']) x",
            json!("NUMERIC"),
            "STRING",
        ),
        (
            "SELECT AVG(x) v FROM UNNEST([NUMERIC '99999999999999999999999999999.999999999', NUMERIC '99999999999999999999999999999.999999999']) x",
            json!("99999999999999999999999999999.999999999"),
            "NUMERIC",
        ),
        (
            "SELECT AVG(x) OVER () v FROM UNNEST([NUMERIC '99999999999999999999999999999.999999999', NUMERIC '99999999999999999999999999999.999999999']) x",
            json!("99999999999999999999999999999.999999999"),
            "NUMERIC",
        ),
        (
            "SELECT SUM(DISTINCT x) v FROM UNNEST([1,1,2]) x",
            json!(3),
            "INTEGER",
        ),
        (
            "SELECT SUM(x) v FROM UNNEST(ARRAY<INT64>[]) x",
            json!(null),
            "INTEGER",
        ),
        (
            "SELECT SUM(x) OVER () v FROM UNNEST([1,2]) x",
            json!(3),
            "INTEGER",
        ),
        (
            "SELECT SUM(DISTINCT x) OVER () v FROM UNNEST([1,1,2]) x",
            json!(3),
            "INTEGER",
        ),
        (
            "SELECT COUNTIF(DISTINCT x) v FROM UNNEST([TRUE, TRUE, FALSE]) x",
            json!(1),
            "INTEGER",
        ),
        (
            "SELECT COUNTIF(x) v FROM UNNEST(ARRAY<BOOL>[]) x",
            json!(0),
            "INTEGER",
        ),
        (
            "SELECT COUNTIF(x) OVER () v FROM UNNEST([FALSE,NULL]) x",
            json!(0),
            "INTEGER",
        ),
        (
            "SELECT AVG(x) v FROM UNNEST([NUMERIC '1.000000001', NUMERIC '1.000000003']) x",
            json!("1.000000002"),
            "NUMERIC",
        ),
        (
            "SELECT AVG(x) OVER () v FROM UNNEST([NUMERIC '1.000000001', NUMERIC '1.000000003']) x",
            json!("1.000000002"),
            "NUMERIC",
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
        assert_eq!(r.rows[0]["v"], value, "{sql}");
        assert_eq!(r.schema["fields"][0]["type"], typ, "{sql}");
    }
    for sql in [
        "SELECT COUNTIF(1)",
        "SELECT COUNTIF('true')",
        "SELECT COUNTIF(DISTINCT 1)",
        "SELECT COUNTIF(1) OVER ()",
        "SELECT SUM(SUM(x)) OVER () FROM UNNEST([9223372036854775807, 1]) x GROUP BY x",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    assert!(
        e.query(
            "p",
            "SELECT SUM(x) OVER () FROM UNNEST([9223372036854775807,1]) x",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT SUM(x) FROM UNNEST([9223372036854775807,1]) x",
            &json!({})
        )
        .is_err()
    );
}
