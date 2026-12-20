#![cfg(feature = "geo")]
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn geography_inspection_null_and_wkb_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT ST_ISEMPTY(ST_GEOGFROMTEXT('POINT EMPTY')) e, ST_DIMENSION(ST_GEOGFROMTEXT('POINT EMPTY')) d, ST_NUMPOINTS(ST_GEOGFROMTEXT('LINESTRING(0 0,1 1)')) n, ST_NUMGEOMETRIES(ST_GEOGFROMTEXT('MULTIPOINT(0 0,1 1)')) m, ST_ASTEXT(ST_GEOGFROMWKB(ST_ASWKB(ST_GEOGPOINT(1,2)))) w, ST_DISTANCE(CAST(NULL AS GEOGRAPHY), ST_GEOGPOINT(0,0)) z";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false,"timeoutMs":200000}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jobComplete"], true, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"true"},{"v":"-1"},{"v":"2"},{"v":"2"},{"v":"POINT(1 2)"},{"v":null}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "BOOLEAN", "INTEGER", "INTEGER", "INTEGER", "STRING", "FLOAT"
        ]
    );
}

#[tokio::test]
async fn spherical_area_length_and_predicates() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT ST_LENGTH(ST_GEOGFROMTEXT('LINESTRING(0 0,90 0)')) l, ST_AREA(ST_GEOGFROMTEXT('POLYGON((0 0,90 0,0 90,0 0))')) a, ST_COVERS(ST_GEOGFROMTEXT('POLYGON((0 0,4 0,4 4,0 4,0 0))'),ST_GEOGPOINT(0,1)) c, ST_DISJOINT(ST_GEOGPOINT(1,2),ST_GEOGPOINT(2,2)) d";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false,"timeoutMs":200000}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jobComplete"], true, "{body}");
    let row = body["rows"][0]["f"].as_array().unwrap();
    let radius = 6_371_008.8_f64;
    assert!(
        (row[0]["v"].as_str().unwrap().parse::<f64>().unwrap()
            - std::f64::consts::FRAC_PI_2 * radius)
            .abs()
            < 0.01
    );
    assert!(
        (row[1]["v"].as_str().unwrap().parse::<f64>().unwrap()
            - std::f64::consts::FRAC_PI_2 * radius * radius)
            .abs()
            < 1.0
    );
    assert_eq!(row[2]["v"], "true");
    assert_eq!(row[3]["v"], "true");
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["FLOAT", "FLOAT", "BOOLEAN", "BOOLEAN"]);
}

#[tokio::test]
async fn geography_expression_and_null_keep_logical_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "WITH p AS (SELECT ST_GEOGPOINT(1,2) g) SELECT TYPEOF(g) t, g, IF(TRUE,g,CAST(NULL AS GEOGRAPHY)) h, CAST(NULL AS GEOGRAPHY) n FROM p";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false,"timeoutMs":200000}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jobComplete"], true, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"GEOGRAPHY"},{"v":"POINT(1 2)"},{"v":"POINT(1 2)"},{"v":null}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["STRING", "GEOGRAPHY", "GEOGRAPHY", "GEOGRAPHY"]);
}

#[tokio::test]
async fn point_aggregates_preserve_duplicates_for_centroid() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "WITH t AS (SELECT ST_GEOGPOINT(1,5) g UNION ALL SELECT ST_GEOGPOINT(1,2) UNION ALL SELECT ST_GEOGPOINT(1,-1) UNION ALL SELECT ST_GEOGPOINT(1,-1) UNION ALL SELECT CAST(NULL AS GEOGRAPHY)) SELECT ST_UNION_AGG(g) AS u, ST_Y(ST_CENTROID_AGG(g)) AS y FROM t";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false,"timeoutMs":200000}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jobComplete"], true, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "MULTIPOINT(1 -1, 1 2, 1 5)");
    assert!(
        (body["rows"][0]["f"][1]["v"]
            .as_str()
            .unwrap()
            .parse::<f64>()
            .unwrap()
            - 1.24961422620969)
            .abs()
            < 1e-10
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "GEOGRAPHY");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
}

#[tokio::test]
async fn composed_topology_and_centroid_distance() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "WITH q AS (SELECT ST_GEOGFROMTEXT('POLYGON((0 0,4 0,4 4,0 4,0 0))') p, ST_GEOGPOINT(0,1) edge, ST_GEOGPOINT(8,8) outside) SELECT ST_EQUALS(ST_INTERSECTION(p,edge),edge) eq, ST_COVERS(p,edge) covers, ST_INTERSECTS(p,edge) intersects, ST_INTERSECTS(p,outside) disjoint FROM q";
    let r = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":query,"useLegacySql":false,"timeoutMs":200000}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = r.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(r.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jobComplete"], true, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"true"},{"v":"true"},{"v":"true"},{"v":"false"}])
    );
    let query = "SELECT ST_DISTANCE(ST_CENTROID_AGG(g),ST_GEOGPOINT(180,0)) d, TYPEOF(ST_CENTROID_AGG(g)) typ FROM UNNEST([ST_GEOGPOINT(179,0),ST_GEOGPOINT(-179,0)]) g";
    let r = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":query,"useLegacySql":false,"timeoutMs":200000}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = r.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(r.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jobComplete"], true, "{body}");
    assert!(
        body["rows"][0]["f"][0]["v"]
            .as_str()
            .unwrap()
            .parse::<f64>()
            .unwrap()
            < 0.01
    );
    assert_eq!(body["rows"][0]["f"][1]["v"], "GEOGRAPHY");
}

#[tokio::test]
async fn line_topology_and_symmetric_centroid_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for q in [
        "SELECT IF(ST_EQUALS(ST_GEOGFROMTEXT(\"LINESTRING(0 0,1 0)\"),ST_GEOGFROMTEXT(\"LINESTRING(1 0,0 0)\")),1,0) v",
        "SELECT IF(ST_COVERS(ST_GEOGFROMTEXT(\"LINESTRING(0 0,1 0)\"),ST_GEOGPOINT(0,0)),1,0) v",
        "SELECT IF(ST_INTERSECTS(ST_GEOGFROMTEXT(\"LINESTRING(0 0,1 0)\"),ST_GEOGPOINT(0,0)),1,0) v",
        "SELECT IF(ST_EQUALS(ST_INTERSECTION(ST_GEOGFROMTEXT(\"LINESTRING(0 0,1 0)\"),ST_GEOGPOINT(0,0)),ST_GEOGPOINT(0,0)),1,0) v",
        "SELECT IF(ST_EQUALS(ST_CENTROID_AGG(ST_GEOGPOINT(x,0)),ST_GEOGPOINT(1,0)),1,0) v FROM UNNEST([0,2]) x",
    ] {
        let r = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":q,"useLegacySql":false,"timeoutMs":200000}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = r.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 1_000_000).await.unwrap()).unwrap();
        assert_eq!(status, StatusCode::OK, "{q}: {body}");
        assert_eq!(body["jobComplete"], true, "{q}: {body}");
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
        assert_eq!(body["rows"][0]["f"][0]["v"], "1");
    }
}
