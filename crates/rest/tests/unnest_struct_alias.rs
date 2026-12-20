use serde_json::json;

#[tokio::test]
async fn aliased_struct_elements_expose_fields() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let query = "WITH t AS (SELECT * FROM UNNEST([STRUCT(1 AS a, 'x' AS b), STRUCT(2, 'y')]) AS r) SELECT * FROM t ORDER BY a";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert!(status.is_success(), "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"x"}]},{"f":[{"v":"2"},{"v":"y"}]}])
    );
}

#[tokio::test]
async fn struct_array_paths_and_quantified_values_remain_scalars() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    for (query, fields, rows) in [
        (
            "SELECT v FROM UNNEST([STRUCT(1 AS x),STRUCT(2),STRUCT(3)].x) AS v ORDER BY v",
            vec!["INTEGER"],
            json!([{"f":[{"v":"1"}]},{"f":[{"v":"2"}]},{"f":[{"v":"3"}]}]),
        ),
        (
            "SELECT STRUCT(1, 'a') = ALL UNNEST([STRUCT(1, 'a'),STRUCT(2, 'b')]) AS a, STRUCT(1) = ANY (STRUCT(1),STRUCT(2)) AS b",
            vec!["BOOLEAN", "BOOLEAN"],
            json!([{"f":[{"v":"false"},{"v":"true"}]}]),
        ),
    ] {
        let (status, body) = super::common::query_sql(&app, &query).await;
        assert!(status.is_success(), "{body}");
        assert_eq!(body["rows"], rows);
        assert_eq!(
            body["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            fields
        );
    }
}
