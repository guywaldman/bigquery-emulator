use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn fixed_pattern_results_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for query in [
        "WITH t AS (SELECT x FROM UNNEST([1,2,3,4]) x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES MIN(x) AS start, SUM(x) AS total PATTERN (a b) DEFINE a AS x > 0, b AS x > 0) ORDER BY start",
        "FROM (SELECT x FROM UNNEST([1,2,3,4]) x) |> MATCH_RECOGNIZE(ORDER BY x MEASURES MIN(x) AS start, SUM(x) AS total PATTERN (a b) DEFINE a AS x > 0, b AS x > 0) |> ORDER BY start",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":query,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert!(status.is_success(), "{body}");
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
        assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
        assert_eq!(
            body["rows"],
            json!([{"f":[{"v":"1"},{"v":"3"}]},{"f":[{"v":"3"},{"v":"7"}]}])
        );
    }
    let query = "WITH t AS (SELECT x FROM UNNEST([4,1,3,2]) x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES MATCH_NUMBER() AS n, ARRAY_AGG(x) AS xs PATTERN (a b) DEFINE a AS TRUE, b AS TRUE) ORDER BY n";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":query,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(status.is_success(), "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["mode"], "REPEATED");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":[{"v":"1"},{"v":"2"}]}]},{"f":[{"v":"2"},{"v":[{"v":"3"},{"v":"4"}]}]}])
    );
}

#[tokio::test]
async fn nullable_matches_have_correct_values_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for query in [
        "WITH t AS (SELECT x FROM UNNEST([1,2,3,4]) x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES MATCH_NUMBER() AS n, COUNT(*) AS cnt, SUM(x) AS total PATTERN (a*) DEFINE a AS x != 3) ORDER BY n",
        "FROM (SELECT x FROM UNNEST([1,2,3,4]) x) |> MATCH_RECOGNIZE(ORDER BY x MEASURES MATCH_NUMBER() AS n, COUNT(*) AS cnt, SUM(x) AS total PATTERN (a*) DEFINE a AS x != 3) |> ORDER BY n",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":query,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert!(status.is_success(), "{body}");
        assert_eq!(body["schema"]["fields"][2]["type"], "INTEGER");
        assert_eq!(
            body["rows"],
            json!([{"f":[{"v":"1"},{"v":"2"},{"v":"3"}]},{"f":[{"v":"2"},{"v":"0"},{"v":null}]},{"f":[{"v":"3"},{"v":"1"},{"v":"4"}]}])
        );
    }
}

#[tokio::test]
async fn greedy_pair_results() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "WITH t AS (SELECT x FROM UNNEST([1,2,3,4,5,6]) x) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES MATCH_NUMBER() AS n, SUM(x) AS total PATTERN (a+ b+) DEFINE a AS x IN (1,2,5), b AS x IN (3,4,6)) ORDER BY n";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":query,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(status.is_success(), "{body}");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"10"}]},{"f":[{"v":"2"},{"v":"11"}]}])
    );
}

#[tokio::test]
async fn scalar_and_explicitly_ordered_measures() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "WITH t AS (SELECT 1 AS x, CAST(NULL AS INT64) AS v UNION ALL SELECT 2, 3 UNION ALL SELECT 3, 5 UNION ALL SELECT 4, 4) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY x MEASURES 1 AS one, ARRAY_AGG(v IGNORE NULLS ORDER BY v DESC LIMIT 1) AS vals PATTERN (a b) DEFINE a AS TRUE, b AS TRUE) ORDER BY vals";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":query,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(status.is_success(), "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["mode"], "REPEATED");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":[{"v":"3"}]}]},{"f":[{"v":"1"},{"v":[{"v":"5"}]}]}])
    );
}

#[tokio::test]
async fn star_sequence_measures_keep_order_values_and_types() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "WITH t AS (SELECT v,i FROM UNNEST([1,1,2,2]) v WITH OFFSET i) SELECT * FROM t MATCH_RECOGNIZE(ORDER BY i MEASURES MATCH_NUMBER() AS n, ARRAY_AGG(DISTINCT MATCH_ROW_NUMBER()) AS positions, STRING_AGG(CLASSIFIER()) AS labels, COUNT(DISTINCT a.v) AS distinct_a PATTERN(a* b*) DEFINE a AS v=1, b AS v=2)";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":query}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(status.is_success(), "{body}");
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["INTEGER", "INTEGER", "STRING", "INTEGER"]
    );
    assert_eq!(body["schema"]["fields"][1]["mode"], "REPEATED");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":[{"v":"1"},{"v":"2"},{"v":"3"},{"v":"4"}]},{"v":"a,a,b,b"},{"v":"1"}]}])
    );
}
