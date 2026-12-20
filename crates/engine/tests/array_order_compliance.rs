use bq_engine::Engine;
use serde_json::json;

#[test]
fn array_order_respects_nulls_nan_and_prefixes() {
    let e = Engine::open(None).unwrap();
    let input = "FROM UNNEST([CAST(NULL AS ARRAY<INT64>), [], [NULL], [5], [4,7], [5,3], [6,1,8], [6,1]]) a";
    let asc = e
        .query(
            "p",
            &format!("SELECT a {input} ORDER BY a ASC;"),
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(
        asc,
        vec![
            json!({"a":null}),
            json!({"a":[]}),
            json!({"a":[null]}),
            json!({"a":[4,7]}),
            json!({"a":[5]}),
            json!({"a":[5,3]}),
            json!({"a":[6,1]}),
            json!({"a":[6,1,8]})
        ]
    );
    let desc = e
        .query(
            "p",
            &format!("SELECT a {input} ORDER BY a DESC NULLS FIRST"),
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(
        desc,
        vec![
            json!({"a":null}),
            json!({"a":[6,1,8]}),
            json!({"a":[6,1]}),
            json!({"a":[5,3]}),
            json!({"a":[5]}),
            json!({"a":[4,7]}),
            json!({"a":[null]}),
            json!({"a":[]})
        ]
    );
    let q = "SELECT a FROM UNNEST([CAST(NULL AS ARRAY<FLOAT64>), [], [NULL], [CAST('NaN' AS FLOAT64)], [4.0,7.0], [6.0,CAST('NaN' AS FLOAT64)], [6.0,1.0]]) a ORDER BY a";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"a":null}),
            json!({"a":[]}),
            json!({"a":[null]}),
            json!({"a":["NaN"]}),
            json!({"a":[4.0,7.0]}),
            json!({"a":[6.0,"NaN"]}),
            json!({"a":[6.0,1.0]})
        ]
    );
}

#[test]
fn qualified_array_order_with_explicit_nulls() {
    let e = Engine::open(None).unwrap();
    let input = "FROM UNNEST([STRUCT([1] AS field), STRUCT([NULL]), STRUCT(CAST(NULL AS ARRAY<INT64>)), STRUCT([2])]) AS elem";
    let rows = e
        .query(
            "p",
            &format!("SELECT elem.field {input} ORDER BY elem.field NULLS LAST;"),
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(
        rows,
        vec![
            json!({"field":[null]}),
            json!({"field":[1]}),
            json!({"field":[2]}),
            json!({"field":null})
        ]
    );
}
