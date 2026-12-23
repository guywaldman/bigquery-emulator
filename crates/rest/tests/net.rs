use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn network_values_and_schemas() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(
        &app,
        r#"
        SELECT NET.IP_FROM_STRING('48.49.50.51') AS ip,
          NET.IP_TO_STRING(NET.IP_FROM_STRING('::ffff:192.0.2.128')) AS text,
          NET.IPV4_TO_INT64(NET.IPV4_FROM_INT64(-1)) AS n,
          NET.IP_NET_MASK(4, 20) AS mask,
          NET.IP_TRUNC(NET.IP_FROM_STRING('170.187.204.221'), 11) AS subnet,
          NET.SAFE_IP_FROM_STRING('invalid') AS invalid,
          NET.HOST('//u:p@www.Example.Co.UK:80/x') AS host,
          NET.PUBLIC_SUFFIX('www.Example.Co.UK') AS suffix,
          NET.REG_DOMAIN('www.Example.Co.UK') AS domain
    "#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fields = body["schema"]["fields"].as_array().unwrap();
    let values = body["rows"][0]["f"].as_array().unwrap();
    for (i, (name, ty, value)) in [
        ("ip", "BYTES", json!("MDEyMw==")),
        ("text", "STRING", json!("::ffff:192.0.2.128")),
        ("n", "INTEGER", json!("4294967295")),
        ("mask", "BYTES", json!("///wAA==")),
        ("subnet", "BYTES", json!("qqAAAA==")),
        ("invalid", "BYTES", json!(null)),
        ("host", "STRING", json!("www.Example.Co.UK")),
        ("suffix", "STRING", json!("Co.UK")),
        ("domain", "STRING", json!("Example.Co.UK")),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(fields[i]["name"], name);
        assert_eq!(fields[i]["type"], ty, "{name}");
        assert_eq!(values[i]["v"], value, "{name}");
    }
    for sql in [
        "SELECT NET.IP_FROM_STRING('bad')",
        "SELECT NET.IP_NET_MASK(4, 33)",
    ] {
        let (status, body) = super::common::query_sql(&app, sql).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sql}: {body}");
    }
}

#[tokio::test]
async fn network_named_parameters() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_json(app, json!({
        "query": "SELECT NET.IP_TO_STRING(NET.IP_TRUNC(@ip, @prefix)) AS subnet",
        "useLegacySql": false,
        "parameterMode": "NAMED",
        "queryParameters": [
            {"name": "ip", "parameterType": {"type": "BYTES"}, "parameterValue": {"value": "qrvM3Q=="}},
            {"name": "prefix", "parameterType": {"type": "INT64"}, "parameterValue": {"value": "11"}}
        ]
    })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(body["rows"][0]["f"][0]["v"], "170.160.0.0");
}

#[tokio::test]
async fn network_positional_parameters() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_json(app, json!({
        "query": "SELECT NET.IP_TO_STRING(NET.IP_TRUNC(?, ?)) AS subnet, NET.HOST(NET.HOST(?)) AS host",
        "useLegacySql": false,
        "parameterMode": "POSITIONAL",
        "queryParameters": [
            {"parameterType": {"type": "BYTES"}, "parameterValue": {"value": "qrvM3Q=="}},
            {"parameterType": {"type": "INT64"}, "parameterValue": {"value": "11"}},
            {"parameterType": {"type": "STRING"}, "parameterValue": {"value": "https://www.Example.com/path"}}
        ]
    })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "170.160.0.0");
    assert_eq!(body["rows"][0]["f"][1]["v"], "www.Example.com");
}
