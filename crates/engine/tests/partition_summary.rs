use bq_engine::Engine;
use serde_json::json;

#[test]
fn field_partition_summary_reads_actual_rows_and_pages() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"ts","type":"TIMESTAMP"}]},"timePartitioning":{"type":"DAY","field":"ts"}})).unwrap();
    e.insert(
        "p",
        "d",
        "t",
        &[
            json!({"ts":"2018-08-01T00:00:01Z"}),
            json!({"ts":"2018-08-01T23:00:00Z"}),
            json!({"ts":"2018-08-02T00:00:00Z"}),
        ],
    )
    .unwrap();
    let metadata = e.get_table("p", "d", "t$__PARTITIONS_SUMMARY__").unwrap();
    assert_eq!(metadata["schema"]["fields"][0]["name"], "partition_id");
    let a = e
        .read_table("p", "d", "t$__PARTITIONS_SUMMARY__", 0, 1)
        .unwrap();
    assert_eq!(a.total_rows, 2);
    assert_eq!(a.rows, vec![json!({"partition_id":"20180801"})]);
    let b = e
        .read_table("p", "d", "t$__PARTITIONS_SUMMARY__", 1, 1)
        .unwrap();
    assert_eq!(b.rows, vec![json!({"partition_id":"20180802"})]);
    assert_eq!(
        e.read_table("p", "d", "t$__PARTITIONS_SUMMARY__", 8, 1)
            .unwrap()
            .total_rows,
        2
    );
    let summary = "t$__PARTITIONS_SUMMARY__";
    assert!(
        e.get_table("p", "d", &format!("{summary}$__PARTITIONS_SUMMARY__"))
            .is_err()
    );
    assert!(
        e.read_table("p", "d", &format!("{summary}$__PARTITIONS_SUMMARY__"), 0, 1)
            .is_err()
    );
    assert!(
        e.create_table("p", "d", json!({"tableReference":{"tableId":summary}}))
            .is_err()
    );
    assert!(e.update_table("p", "d", summary, json!({}), false).is_err());
    assert!(e.delete_table("p", "d", summary).is_err());
    assert!(
        e.insert("p", "d", summary, &[json!({"partition_id":"x"})])
            .is_err()
    );
    assert_eq!(e.table_row_count("p", "d", "t").unwrap(), 3);
}

#[test]
fn summary_uses_utc_and_quoted_partition_field() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"when","type":"TIMESTAMP"}]},"timePartitioning":{"type":"DAY","field":"when"}})).unwrap();
    e.insert(
        "p",
        "d",
        "t",
        &[
            json!({"when":"2018-08-01T23:30:00-02:00"}),
            json!({"when":null}),
        ],
    )
    .unwrap();
    let result = e
        .read_table("p", "d", "t$__PARTITIONS_SUMMARY__", 0, 10)
        .unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"partition_id":"20180802"}),
            json!({"partition_id":"__NULL__"})
        ]
    );
}

#[test]
fn timestamp_insert_normalizes_offsets_and_preserves_datetime() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"ts","type":"TIMESTAMP"},{"name":"dt","type":"DATETIME"}]}})).unwrap();
    e.insert(
        "p",
        "d",
        "t",
        &[
            json!({"ts":"1970-01-01T00:30:00+02:00", "dt":"1970-01-01T00:30:00"}),
            json!({"ts":"1969-12-31T23:30:00-02:00", "dt":"1969-12-31T23:30:00"}),
        ],
    )
    .unwrap();
    let result = e
        .query(
            "p",
            "SELECT UNIX_MICROS(ts) AS us, CAST(dt AS STRING) AS dt FROM p.d.t ORDER BY ts",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"us":-5400000000_i64,"dt":"1970-01-01 00:30:00"}),
            json!({"us":5400000000_i64,"dt":"1969-12-31 23:30:00"})
        ]
    );
}

#[test]
fn nested_and_numeric_timestamp_inputs() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[
        {"name":"ts","type":"TIMESTAMP"},
        {"name":"items","type":"TIMESTAMP","mode":"REPEATED"},
        {"name":"record","type":"RECORD","fields":[{"name":"ts","type":"TIMESTAMP"},{"name":"pico","type":"TIMESTAMP","timestampPrecision":"12"}]}
    ]}})).unwrap();
    e.insert("p", "d", "t", &[
        json!({"ts":"-0.5","items":["1969-12-31T23:30:00-02:00",0.25,null],"record":{"ts":"1970-01-01T00:30:00+02:00","pico":"1970-01-01T01:00:00.000000000001+01:00"}}),
        json!({"ts":1.25,"items":[],"record":{"ts":null,"pico":null}}),
    ]).unwrap();
    let result = e.query("p", "SELECT UNIX_MICROS(ts) AS us, UNIX_MICROS(items[OFFSET(0)]) AS a, UNIX_MICROS(items[OFFSET(1)]) AS b, UNIX_MICROS(record.ts) AS nested FROM p.d.t WHERE ARRAY_LENGTH(items)>0", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"us":-500000,"a":5400000000_i64,"b":250000,"nested":-5400000000_i64})]
    );
}
