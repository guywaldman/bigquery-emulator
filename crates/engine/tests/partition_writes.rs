use bq_engine::Engine;
use serde_json::json;

#[test]
fn field_partition_truncate_is_atomic() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"day","type":"DATE"},{"name":"n","type":"INTEGER"}]});
    e.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":schema,"timePartitioning":{"type":"DAY","field":"day"}})).unwrap();
    for (day, n) in [("2024-01-01", 1), ("2024-01-02", 2)] {
        e.write_job_rows(
            "p",
            "d",
            "t",
            &schema,
            &[json!({"day":day,"n":n})],
            &json!({"writeDisposition":"WRITE_APPEND"}),
        )
        .unwrap();
    }
    let truncate = json!({"writeDisposition":"WRITE_TRUNCATE"});
    assert!(
        e.write_job_rows(
            "p",
            "d",
            "t$20240101",
            &schema,
            &[json!({"day":"2024-01-02","n":9})],
            &truncate
        )
        .is_err()
    );
    assert!(
        e.write_job_rows("p", "d", "t$20240230", &schema, &[], &truncate)
            .is_err()
    );
    e.write_job_rows(
        "p",
        "d",
        "t$20240101",
        &schema,
        &[json!({"day":"2024-01-01","n":3})],
        &truncate,
    )
    .unwrap();
    let result = e
        .query("p", "SELECT n FROM `p.d.t` ORDER BY n", &json!({}))
        .unwrap();
    assert_eq!(result.rows, vec![json!({"n":2}), json!({"n":3})]);
    e.create_table("p","d",json!({"tableReference":{"tableId":"copy"},"schema":schema,"timePartitioning":{"type":"DAY","field":"day"}})).unwrap();
    e.write_job_rows(
        "p",
        "d",
        "copy",
        &schema,
        &[
            json!({"day":"2024-01-01","n":8}),
            json!({"day":"2024-01-02","n":9}),
        ],
        &json!({"writeDisposition":"WRITE_APPEND"}),
    )
    .unwrap();
    e.copy_job_table(
        ("p", "d", "t$20240101"),
        ("p", "d", "copy$20240101"),
        &truncate,
    )
    .unwrap();
    let result = e
        .query("p", "SELECT n FROM `p.d.copy` ORDER BY n", &json!({}))
        .unwrap();
    assert_eq!(result.rows, vec![json!({"n":3}), json!({"n":9})]);
    assert!(
        e.copy_job_table(
            ("p", "d", "t$20240101"),
            ("p", "d", "copy$20240102"),
            &truncate
        )
        .is_err()
    );
}

#[test]
fn range_partition_truncate_and_validation() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    e.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":schema,"rangePartitioning":{"field":"n","range":{"start":"0","end":"100","interval":"10"}}})).unwrap();
    e.write_job_rows(
        "p",
        "d",
        "t",
        &schema,
        &[json!({"n":1}), json!({"n":12})],
        &json!({"writeDisposition":"WRITE_APPEND"}),
    )
    .unwrap();
    let truncate = json!({"writeDisposition":"WRITE_TRUNCATE"});
    assert!(
        e.write_job_rows("p", "d", "t$10", &schema, &[json!({"n":20})], &truncate)
            .is_err()
    );
    assert!(
        e.write_job_rows("p", "d", "t$11", &schema, &[], &truncate)
            .is_err()
    );
    e.write_job_rows("p", "d", "t$10", &schema, &[json!({"n":19})], &truncate)
        .unwrap();
    let result = e
        .query("p", "SELECT n FROM `p.d.t` ORDER BY n", &json!({}))
        .unwrap();
    assert_eq!(result.rows, vec![json!({"n":1}), json!({"n":19})]);
}
