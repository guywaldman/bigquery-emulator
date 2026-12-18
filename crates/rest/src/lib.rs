use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

struct ApiError {
    status: StatusCode,
    reason: &'static str,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            reason,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = json!({"error": {"code": self.status.as_u16(), "message": self.message,
            "errors": [{"message": self.message, "domain": "global", "reason": self.reason}]}});
        (self.status, Json(body)).into_response()
    }
}

use axum::{
    Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

struct Job {
    resource: Value,
    result: Value,
}

#[derive(Clone)]
struct App {
    engine: bq_engine::Engine,
    exports: bq_export::Destinations,
    jobs: Arc<Mutex<HashMap<String, Job>>>,
}

fn retain_job(jobs: &mut HashMap<String, Job>) {
    if jobs.len() >= 1024
        && let Some(key) = jobs
            .iter()
            .find(|(_, job)| job.resource["status"]["state"] == "DONE")
            .map(|(key, _)| key.clone())
    {
        jobs.remove(&key);
    }
}

pub fn router(engine: bq_engine::Engine, exports: bq_export::Destinations) -> Router {
    let app = App {
        engine,
        exports,
        jobs: Default::default(),
    };
    Router::new()
        .route(
            &route_path("bigquery.datasets.list"),
            get(datasets).post(create_dataset),
        )
        .route(
            &route_path("bigquery.datasets.get"),
            get(dataset).delete(delete_dataset),
        )
        .route(
            &route_path("bigquery.tables.list"),
            get(tables).post(create_table),
        )
        .route(
            &route_path("bigquery.tables.get"),
            get(table).delete(delete_table),
        )
        .route(&route_path("bigquery.tabledata.insertAll"), post(insert))
        .route(&route_path("bigquery.tabledata.list"), get(table_data))
        .route(&route_path("bigquery.jobs.query"), post(query))
        .route(
            &route_path("bigquery.jobs.getQueryResults"),
            get(query_results),
        )
        .route(&route_path("bigquery.jobs.insert"), post(create_job))
        .route(&route_path("bigquery.jobs.get"), get(get_job))
        .with_state(app)
}

fn route_path(id: &str) -> String {
    let path = bq_api::rest::ROUTES
        .iter()
        .find(|r| r.id == id)
        .expect("missing discovery route")
        .path;
    format!("/bigquery/v2/{}", path.replace("{+", "{"))
}

impl From<bq_engine::Error> for ApiError {
    fn from(e: bq_engine::Error) -> Self {
        let (status, reason) = match &e {
            bq_engine::Error::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid"),
            bq_engine::Error::NotFound(_) => (StatusCode::NOT_FOUND, "notFound"),
            bq_engine::Error::Conflict(_) => (StatusCode::CONFLICT, "duplicate"),
            bq_engine::Error::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internalError"),
        };
        Self::new(status, reason, e.to_string())
    }
}
async fn run<T: Send + 'static>(
    f: impl FnOnce() -> bq_engine::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internalError",
                e.to_string(),
            )
        })?
        .map_err(Into::into)
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Params {
    max_results: Option<usize>,
    page_token: Option<String>,
    start_index: Option<u64>,
    delete_contents: Option<bool>,
    #[serde(
        default,
        rename = "formatOptions.useInt64Timestamp",
        deserialize_with = "query_bool"
    )]
    use_int64_timestamp: bool,
}
fn query_bool<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    String::deserialize(d)?
        .to_ascii_lowercase()
        .parse()
        .map_err(serde::de::Error::custom)
}

fn page<T: Clone>(values: &[T], q: &Params) -> (Vec<T>, Option<String>) {
    let start = q
        .page_token
        .as_deref()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0)
        .min(values.len());
    let end = start
        .saturating_add(q.max_results.unwrap_or(100).min(10000))
        .min(values.len());
    (
        values[start..end].to_vec(),
        (end < values.len()).then(|| end.to_string()),
    )
}
async fn datasets(
    State(a): State<App>,
    Path(p): Path<String>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let v = run(move || a.engine.list_datasets(&p)).await?;
    let (v, next) = page(&v, &q);
    Ok(Json(
        json!({"kind":"bigquery#datasetList", "datasets":v, "nextPageToken":next}),
    ))
}
async fn create_dataset(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.create_dataset(&p, v)).await?))
}
async fn dataset(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.get_dataset(&p, &d)).await?))
}
async fn delete_dataset(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Query(q): Query<Params>,
) -> Result<StatusCode, ApiError> {
    run(move || {
        a.engine
            .delete_dataset(&p, &d, q.delete_contents.unwrap_or(false))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn tables(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let v = run(move || a.engine.list_tables(&p, &d)).await?;
    let (v, next) = page(&v, &q);
    Ok(Json(
        json!({"kind":"bigquery#tableList","tables":v,"nextPageToken":next}),
    ))
}
async fn create_table(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.create_table(&p, &d, v)).await?))
}
async fn table(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.get_table(&p, &d, &t)).await?))
}
async fn delete_table(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    run(move || a.engine.delete_table(&p, &d, &t)).await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn insert(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let rows = v["rows"]
        .as_array()
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "rows required"))?
        .iter()
        .map(|r| r["json"].clone())
        .collect::<Vec<_>>();
    run(move || a.engine.insert(&p, &d, &t, &rows)).await?;
    Ok(Json(json!({"kind":"bigquery#tableDataInsertAllResponse"})))
}
fn cell(v: &Value, field: &Value) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    if field["mode"] == "REPEATED" {
        return Value::Array(
            v.as_array()
                .into_iter()
                .flatten()
                .map(|x| json!({"v":cell_scalar(x,field)}))
                .collect(),
        );
    }
    cell_scalar(v, field)
}
fn cell_scalar(v: &Value, field: &Value) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    if let Some(fields) = field["fields"].as_array() {
        return json!({"f": fields.iter().map(|f| json!({"v":cell(&v[f["name"].as_str().unwrap_or("")],f)})).collect::<Vec<_>>()});
    }
    match v {
        Value::String(_) => v.clone(),
        Value::Bool(_) | Value::Number(_) => Value::String(v.to_string()),
        _ => v.clone(),
    }
}
fn result_json(r: bq_engine::QueryResult) -> Value {
    let fields = r.schema["fields"].as_array().cloned().unwrap_or_default();
    let rows = r.rows.iter().map(|row| json!({"f":fields.iter().map(|f|json!({"v":cell(&row[f["name"].as_str().unwrap_or("")],f)})).collect::<Vec<_>>()})).collect::<Vec<_>>();
    json!({"schema":r.schema,"rows":rows,"totalRows":r.total_rows.to_string(),"jobComplete":true})
}
fn timestamp_micros(value: &str) -> Option<String> {
    let negative = value.starts_with('-');
    let value = value.strip_prefix('-').unwrap_or(value);
    let (seconds, fraction) = value.split_once('.').unwrap_or((value, ""));
    if !fraction.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let seconds: i128 = seconds.parse().ok()?;
    let mut micros = fraction.chars().take(6).collect::<String>();
    while micros.len() < 6 {
        micros.push('0');
    }
    let total = seconds
        .checked_mul(1_000_000)?
        .checked_add(micros.parse::<i128>().ok()?)?;
    Some(if negative { -total } else { total }.to_string())
}
fn use_int64_timestamps(result: &mut Value) {
    let fields = result["schema"]["fields"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(rows) = result["rows"].as_array_mut() {
        for row in rows {
            for (field, cell) in fields
                .iter()
                .zip(row["f"].as_array_mut().into_iter().flatten())
            {
                if field["type"] == "TIMESTAMP"
                    && let Some(value) = cell["v"].as_str()
                    && let Some(micros) = timestamp_micros(value)
                {
                    cell["v"] = json!(micros);
                }
            }
        }
    }
}
async fn table_data(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let offset = q
        .page_token
        .as_deref()
        .and_then(|s| s.parse().ok())
        .or(q.start_index)
        .unwrap_or(0);
    let limit = q.max_results.unwrap_or(1000).min(10000);
    let r = run(move || a.engine.read_table(&p, &d, &t, offset, limit)).await?;
    let next = offset + r.rows.len() as u64;
    let more = next < r.total_rows;
    let mut v = result_json(r);
    if q.use_int64_timestamp {
        use_int64_timestamps(&mut v);
    }
    v["kind"] = json!("bigquery#tableDataList");
    if more {
        v["pageToken"] = json!(next.to_string());
    }
    Ok(Json(v))
}
async fn query(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let sql = v["query"]
        .as_str()
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "query required"))?
        .to_owned();
    let project = p.clone();
    let limit = v["maxResults"].as_u64().map(|n| n as usize);
    let use_int64 = v["formatOptions"]["useInt64Timestamp"]
        .as_bool()
        .unwrap_or(false);
    let execution = a.clone();
    let mut out = run(move || {
        let a = execution;
        if sql
            .trim_start()
            .to_ascii_uppercase()
            .starts_with("EXPORT DATA")
        {
            a.exports.export_query(&a.engine, &p, &sql, &v)?;
            Ok(json!({"jobComplete":true}))
        } else {
            Ok(result_json(a.engine.query(&p, &sql, &v)?))
        }
    })
    .await?;
    let id = new_job_id();
    let reference = json!({"projectId":project,"jobId":id});
    let resource =
        json!({"kind":"bigquery#job", "jobReference":reference, "status":{"state":"DONE"}});
    let mut jobs = a.jobs.lock().unwrap();
    retain_job(&mut jobs);
    jobs.insert(
        format!("{project}:{id}"),
        Job {
            resource,
            result: out.clone(),
        },
    );
    if let Some(rows) = out["rows"].as_array() {
        let (rows, next) = page(
            rows,
            &Params {
                max_results: limit,
                ..Default::default()
            },
        );
        out["rows"] = json!(rows);
        if let Some(next) = next {
            out["pageToken"] = json!(next);
        }
    }
    if use_int64 {
        use_int64_timestamps(&mut out);
    }
    out["jobReference"] = reference;
    out["kind"] = json!("bigquery#queryResponse");
    Ok(Json(out))
}
fn new_job_id() -> String {
    format!(
        "job_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
fn missing_job() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "notFound", "Job not found")
}
async fn get_job(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let jobs = a.jobs.lock().unwrap();
    Ok(Json(
        jobs.get(&format!("{p}:{id}"))
            .ok_or_else(missing_job)?
            .resource
            .clone(),
    ))
}
async fn query_results(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let jobs = a.jobs.lock().unwrap();
    let v = jobs.get(&format!("{p}:{id}")).ok_or_else(missing_job)?;
    if v.result.is_null() {
        return Ok(Json(
            json!({"jobComplete": false, "jobReference": v.resource["jobReference"]}),
        ));
    }
    let mut result = Value::Object(
        v.result
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| k.as_str() != "rows")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    if let Some(rows) = v.result["rows"].as_array() {
        let (rows, next) = page(rows, &q);
        result["rows"] = json!(rows);
        if let Some(next) = next {
            result["pageToken"] = json!(next);
        }
    }
    if q.use_int64_timestamp {
        use_int64_timestamps(&mut result);
    }
    result["jobReference"] = v.resource["jobReference"].clone();
    result["kind"] = json!("bigquery#getQueryResultsResponse");
    Ok(Json(result))
}
async fn create_job(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let id = v["jobReference"]["jobId"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(new_job_id);
    let key = format!("{p}:{id}");
    {
        let mut jobs = a.jobs.lock().unwrap();
        if jobs.contains_key(&key) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "duplicate",
                "Job already exists",
            ));
        }
        retain_job(&mut jobs);
        jobs.insert(key.clone(), Job { resource: json!({"jobReference":{"projectId":p,"jobId":id},"status":{"state":"RUNNING"}}), result: Value::Null });
    }
    let config = v["configuration"].clone();
    let engine = a.engine.clone();
    let exports = a.exports.clone();
    let project = p.clone();
    let result = run(move || {
        if config.get("extract").is_some() {
            exports.extract(&engine, &project, &config["extract"])?;
            Ok(json!({"jobComplete":true}))
        } else {
            let q = &config["query"];
            let sql = q["query"]
                .as_str()
                .ok_or_else(|| bq_engine::Error::Invalid("query required".into()))?;
            if sql
                .trim_start()
                .to_ascii_uppercase()
                .starts_with("EXPORT DATA")
            {
                exports.export_query(&engine, &project, sql, q)?;
                Ok(json!({"jobComplete":true}))
            } else {
                Ok(result_json(engine.query(&project, sql, q)?))
            }
        }
    })
    .await;
    let result = match result {
        Ok(value) => value,
        Err(error) => {
            a.jobs.lock().unwrap().remove(&key);
            return Err(error);
        }
    };
    let mut job = v;
    job["kind"] = json!("bigquery#job");
    job["jobReference"] = json!({"projectId":p,"jobId":id});
    job["status"] = json!({"state":"DONE"});

    let mut jobs = a.jobs.lock().unwrap();
    jobs.insert(
        key,
        Job {
            resource: job.clone(),
            result,
        },
    );
    Ok(Json(job))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;

    async fn call(app: &Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
    #[test]
    fn timestamp_conversion_is_exact() {
        assert_eq!(
            timestamp_micros("1704164645.123456000").as_deref(),
            Some("1704164645123456")
        );
        assert_eq!(timestamp_micros("-0.500000000").as_deref(), Some("-500000"));
    }
    #[tokio::test]
    async fn dataset_table_insert_and_query() {
        let root = tempfile::tempdir().unwrap();
        let app = router(
            bq_engine::Engine::open(None).unwrap(),
            bq_export::Destinations::new(root.path().to_owned(), None),
        );
        let base = "/bigquery/v2/projects/p/datasets";
        assert_eq!(
            call(
                &app,
                "POST",
                base,
                json!({"datasetReference":{"datasetId":"d"}})
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(call(&app, "POST", &format!("{base}/d/tables"), json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).await.0, StatusCode::OK);
        assert_eq!(
            call(
                &app,
                "POST",
                &format!("{base}/d/tables/t/insertAll"),
                json!({"rows":[{"json":{"n":42}}]})
            )
            .await
            .0,
            StatusCode::OK
        );
        let (status, result) =
            call(&app, "GET", &format!("{base}/d/tables/t/data"), Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["rows"][0]["f"][0]["v"], "42");
        let (status, first) = call(
            &app,
            "POST",
            "/bigquery/v2/projects/p/queries",
            json!({"query":"SELECT 1 AS n UNION ALL SELECT 2 AS n", "maxResults":1}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(first["rows"].as_array().unwrap().len(), 1);
        let id = first["jobReference"]["jobId"].as_str().unwrap();
        let token = first["pageToken"].as_str().unwrap();
        let (_, second) = call(
            &app,
            "GET",
            &format!("/bigquery/v2/projects/p/queries/{id}?maxResults=1&pageToken={token}"),
            Value::Null,
        )
        .await;
        assert_eq!(second["rows"][0]["f"][0]["v"], "2");
        let job = json!({"jobReference":{"jobId":"one"}, "configuration":{"query":{"query":"SELECT 42 AS n"}}});
        assert_eq!(
            call(&app, "POST", "/bigquery/v2/projects/p/jobs", job.clone())
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, "POST", "/bigquery/v2/projects/p/jobs", job)
                .await
                .0,
            StatusCode::CONFLICT
        );
        let (status, result) = call(&app, "GET", &format!("{base}/missing"), Value::Null).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(result["error"]["errors"][0]["reason"], "notFound");
    }
}
