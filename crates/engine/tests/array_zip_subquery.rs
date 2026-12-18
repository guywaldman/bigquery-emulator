use bq_engine::Engine;
use serde_json::json;

#[test]
fn zip_array_subquery_preserves_values() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT ARRAY_ZIP(ARRAY(SELECT * FROM UNNEST([1, 2]) ORDER BY 1), [2, 3]) AS z",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"z":[{"_field_1":1,"_field_2":2},{"_field_1":2,"_field_2":3}]})]
    );
}
