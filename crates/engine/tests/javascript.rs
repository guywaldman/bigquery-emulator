#![cfg(feature = "js")]
use serde_json::{Value, json};

fn routine(name: &str, body: &str) -> Value {
    json!({"routineReference":{"routineId":name},"routineType":"SCALAR_FUNCTION","language":"JAVASCRIPT","arguments":[{"name":"x","dataType":{"typeKind":"ARRAY","arrayElementType":{"typeKind":"FLOAT64"}}}],"returnType":{"typeKind":"FLOAT64"},"definitionBody":body})
}

#[test]
fn javascript_is_bounded_and_isolated() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_routine_with_libraries(
        "p",
        "d",
        routine("jsmax", "return maxValue(x)"),
        "function maxValue(a) { return Math.max(...a); }",
    )
    .unwrap();
    let result = e
        .query("p", "SELECT d.jsmax([1.0, 3.0, 2.0])", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["f0_"], json!(3.0));
    e.create_routine("p", "d", routine("forever", "while(true) {}"))
        .unwrap();
    let start = std::time::Instant::now();
    assert!(e.query("p", "SELECT d.forever([1.0])", &json!({})).is_err());
    assert!(start.elapsed() < std::time::Duration::from_secs(3));
    let result = e.query("p", "SELECT 42", &json!({})).unwrap();
    assert_eq!(result.rows[0]["f0_"], json!(42));
    e.create_routine(
        "p",
        "d",
        routine(
            "isolation",
            "globalThis.counter=(globalThis.counter||0)+1; return globalThis.counter",
        ),
    )
    .unwrap();
    let rows = e
        .query(
            "p",
            "SELECT d.isolation([x]) AS v FROM UNNEST([1.0,2.0]) AS x",
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(rows, vec![json!({"v":1.0}), json!({"v":1.0})]);
    e.create_routine("p", "d", routine("null_result", "return null"))
        .unwrap();
    let row = e
        .query("p", "SELECT d.null_result([1.0]) AS v", &json!({}))
        .unwrap()
        .rows;
    assert_eq!(row, vec![json!({"v":null})]);
    let bad = routine("jsmax", "return )");
    assert!(e.update_routine("p", "d", "jsmax", bad).is_err());
    assert_eq!(
        e.query("p", "SELECT d.jsmax([2.0,3.0]) AS v", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":3.0})]
    );
    let mut invalid = routine("invalid", "return x");
    invalid["arguments"][0]["dataType"] = json!({"typeKind":"INT64"});
    assert!(e.create_routine("p", "d", invalid).is_err());
    let mut nested = routine("nested", "return 1");
    nested["arguments"][0]["dataType"] = json!({"typeKind":"ARRAY","arrayElementType":{"typeKind":"ARRAY","arrayElementType":{"typeKind":"FLOAT64"}}});
    assert!(e.create_routine("p", "d", nested).is_err());
    let mut missing = routine("missing", "return x");
    missing["importedLibraries"] = json!(["gs://bucket/test.js"]);
    assert!(e.create_routine("p", "d", missing).is_err());
}
