use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn pivot_multi_aggregate_aliases_and_duplicate_keys() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine.query("p","CREATE TABLE t AS SELECT 1 AS x, 100 AS y, 8 AS z UNION ALL SELECT 2, CAST(NULL AS INT64), 9",&json!({})).unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT * FROM (SELECT x,y,z FROM t) PIVOT(COUNT(z) AS n, ANY_VALUE(x) AS a FOR y IN (100, NULL AS missing, NULL AS also_missing))";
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1"},{"v":"1"},{"v":"1"},{"v":"2"},{"v":"1"},{"v":"2"}])
    );
    let fields = body["schema"]["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "n_100",
            "a_100",
            "n_missing",
            "a_missing",
            "n_also_missing",
            "a_also_missing"
        ]
    );
    assert!(fields.iter().all(|f| f["type"] == "INTEGER"));
}

#[tokio::test]
async fn pivot_string_and_bytes_aggregates() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine.query("p", "CREATE TABLE p AS SELECT 1 g, 'a' k, 2 n, 'b' v, b'bb' b UNION ALL SELECT 1, 'a', 1, 'a', b'aa'", &json!({})).unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT * FROM (SELECT g,k,n,v,b FROM p) PIVOT(STRING_AGG(v, '-' ORDER BY n) AS s, STRING_AGG(b, b'-' ORDER BY n) AS b FOR k IN ('a','b'))";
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1"},{"v":"a-b"},{"v":"YWEtYmI="},{"v":null},{"v":null}])
    );
    let fields = body["schema"]["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["g", "s_a", "b_a", "s_b", "b_b"]
    );
    assert_eq!(fields[1]["type"], "STRING");
    assert_eq!(fields[2]["type"], "BYTES");
}

#[tokio::test]
async fn integer_pivot_unpivot_keeps_type_and_json() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE p2 AS SELECT 'a' k, 5050000 v UNION ALL SELECT 'b', 7",
            &json!({}),
        )
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT k,v,TYPEOF(v) AS typ,TO_JSON_STRING(STRUCT(v AS v)) AS j FROM (SELECT * FROM (SELECT k,v FROM p2) PIVOT(SUM(v) AS total FOR k IN ('a','b'))) UNPIVOT(v FOR k IN (total_a,total_b)) ORDER BY k";
    let r = app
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
    let status = r.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(r.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"total_a"},{"v":"5050000"},{"v":"INT64"},{"v":"{\"v\":5050000}"}]},{"f":[{"v":"total_b"},{"v":"7"},{"v":"INT64"},{"v":"{\"v\":7}"}]}])
    );
}

#[tokio::test]
async fn pivot_literal_source_exposes_multiple_aggregate_aliases() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for query in [
        "SELECT total_a+n_a AS v FROM (SELECT \"a\" k,42 v) PIVOT(SUM(v) AS total,COUNT(*) AS n FOR k IN (\"a\"))",
        "SELECT TYPEOF(total_a) typ, total_a+n_a v FROM (SELECT 'a' k,42 v) PIVOT(SUM(v) AS total,COUNT(*) AS n FOR k IN ('a'))",
    ] {
        let r = app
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
        let status = r.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 1_000_000).await.unwrap()).unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        let index = usize::from(query.contains("TYPEOF"));
        assert_eq!(body["rows"][0]["f"][index]["v"], "43");
        assert_eq!(body["schema"]["fields"][index]["type"], "INTEGER");
        if index == 1 {
            assert_eq!(body["rows"][0]["f"][0]["v"], "INT64");
        }
    }
}

#[tokio::test]
async fn pivot_null_value_keeps_name_and_integer_type() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine.query("p", "CREATE TABLE tp AS SELECT 1 AS x, CAST(NULL AS INT64) AS y, 4 AS z UNION ALL SELECT 2,100,8", &json!({})).unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT * FROM (SELECT x,y,z FROM tp) PIVOT(SUM(z) FOR y IN (100,NULL)) ORDER BY x";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":null},{"v":"4"}]},{"f":[{"v":"2"},{"v":"8"},{"v":null}]}])
    );
    assert_eq!(body["schema"]["fields"][2]["name"], "NULL");
    assert_eq!(body["schema"]["fields"][2]["type"], "INTEGER");
}

#[tokio::test]
async fn pivot_single_unaliased_null_counts_matching_rows() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT * FROM (SELECT x,y FROM UNNEST([STRUCT(1 AS x, CAST(NULL AS INT64) AS y),STRUCT(2,NULL),STRUCT(3,1)])) PIVOT(COUNT(x) FOR y IN (NULL))";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "2");
    assert_eq!(body["schema"]["fields"][0]["name"], "NULL");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}

#[tokio::test]
async fn pivot_sum_with_union_and_constant_expressions_keeps_int64_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT * FROM (SELECT CAST('NaN' AS FLOAT64) AS x, 1 AS y UNION ALL SELECT CAST('NaN' AS FLOAT64), 2 UNION ALL SELECT 1.0, 11) PIVOT(SUM(y) FOR x IN (CAST('NaN' AS FLOAT64) AS nan, 1.0 AS one))";
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"], json!([{"v":"3"},{"v":"11"}]));
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["INTEGER", "INTEGER"]);
    let overflow = "SELECT * FROM (SELECT 'a' AS k, 9223372036854775807 AS v UNION ALL SELECT 'a', 1) PIVOT(SUM(v) FOR k IN ('a'))";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":overflow,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
