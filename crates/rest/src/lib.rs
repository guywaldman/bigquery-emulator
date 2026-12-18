mod catalog;
mod jobs;
mod load;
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
    size: usize,
    sequence: u64,
}

#[derive(Clone)]
struct App {
    engine: bq_engine::Engine,
    exports: bq_export::Destinations,
    jobs: Arc<Mutex<HashMap<String, Job>>>,
    uploads: Arc<Mutex<HashMap<String, jobs::Upload>>>,
}

fn value_size(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Bool(_) => 5,
        Value::Number(_) => 32,
        Value::String(s) => s.len().saturating_add(16),
        Value::Array(a) => a
            .iter()
            .fold(24usize, |n, v| n.saturating_add(value_size(v))),
        Value::Object(o) => o.iter().fold(24usize, |n, (k, v)| {
            n.saturating_add(k.len()).saturating_add(value_size(v))
        }),
    }
}
fn put_job(
    jobs: &mut HashMap<String, Job>,
    key: String,
    resource: Value,
    result: Value,
) -> Result<(), ApiError> {
    const MAX_BYTES: usize = 64 * 1024 * 1024;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let size = value_size(&resource).saturating_add(value_size(&result));
    if size > MAX_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "responseTooLarge",
            "job result exceeds cache limit",
        ));
    }
    let previous = jobs.remove(&key);
    let sequence = previous
        .as_ref()
        .map(|j| j.sequence)
        .unwrap_or_else(|| NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    while jobs.len() >= 1024
        || jobs
            .values()
            .map(|j| j.size)
            .sum::<usize>()
            .saturating_add(size)
            > MAX_BYTES
    {
        let oldest = jobs
            .iter()
            .filter(|(_, j)| j.resource["status"]["state"] == "DONE")
            .min_by_key(|(_, j)| j.sequence)
            .map(|(k, _)| k.clone());
        if let Some(oldest) = oldest {
            jobs.remove(&oldest);
        } else {
            if let Some(previous) = previous {
                jobs.insert(key, previous);
            }
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "rateLimitExceeded",
                "job cache is full",
            ));
        }
    }
    jobs.insert(
        key,
        Job {
            resource,
            result,
            size,
            sequence,
        },
    );
    Ok(())
}

pub fn router(engine: bq_engine::Engine, exports: bq_export::Destinations) -> Router {
    let app = App {
        engine,
        exports,
        jobs: Default::default(),
        uploads: Default::default(),
    };
    Router::new()
        .route(
            &route_path("bigquery.datasets.list"),
            get(catalog::datasets).post(catalog::create_dataset),
        )
        .route(
            &route_path("bigquery.datasets.get"),
            get(catalog::dataset)
                .delete(catalog::delete_dataset)
                .patch(catalog::patch_dataset)
                .put(catalog::update_dataset),
        )
        .route(
            &route_path("bigquery.tables.list"),
            get(catalog::tables).post(catalog::create_table),
        )
        .route(
            &route_path("bigquery.tables.get"),
            get(catalog::table)
                .delete(catalog::delete_table)
                .patch(catalog::patch_table)
                .put(catalog::update_table)
                .post(catalog::table_iam),
        )
        .route(
            &route_path("bigquery.projects.list"),
            get(catalog::projects),
        )
        .route(
            &route_path("bigquery.routines.list"),
            get(catalog::routines).post(catalog::create_routine),
        )
        .route(
            &route_path("bigquery.routines.get"),
            get(catalog::routine)
                .put(catalog::update_routine)
                .delete(catalog::delete_routine)
                .post(catalog::routine_iam),
        )
        .route(&route_path("bigquery.tabledata.insertAll"), post(insert))
        .route(&route_path("bigquery.tabledata.list"), get(table_data))
        .route(&route_path("bigquery.jobs.query"), post(jobs::query))
        .route(
            &route_path("bigquery.jobs.getQueryResults"),
            get(jobs::query_results),
        )
        .route(
            &route_path("bigquery.jobs.insert"),
            get(jobs::list_jobs).post(jobs::create_job),
        )
        .route(&route_path("bigquery.jobs.get"), get(jobs::get_job))
        .route(&route_path("bigquery.jobs.cancel"), post(jobs::cancel_job))
        .route(
            &route_path("bigquery.jobs.delete"),
            axum::routing::delete(jobs::delete_job),
        )
        .route(
            "/upload/bigquery/v2/projects/{projectId}/jobs",
            post(jobs::upload_start),
        )
        .route(
            "/upload/bigquery/v2/projects/{projectId}/jobs/{uploadId}",
            axum::routing::put(jobs::upload_chunk),
        )
        .layer(axum::extract::DefaultBodyLimit::max(65 * 1024 * 1024))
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
    selected_fields: Option<String>,
    filter: Option<String>,
    all: Option<String>,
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
        .or_else(|| q.start_index.and_then(|n| usize::try_from(n).ok()))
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
async fn insert(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
    Json(mut v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let skip = v["skipInvalidRows"].as_bool().unwrap_or(false);
    let ignore = v["ignoreUnknownValues"].as_bool().unwrap_or(false);
    let Some(Value::Array(mut rows)) = v.get_mut("rows").map(Value::take) else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid",
            "rows required",
        ));
    };
    let errors = run(move || {
        for row in &mut rows {
            *row = row.get_mut("json").map(Value::take).unwrap_or_default();
        }
        if ignore {
            let table = a.engine.get_table(&p, &d, &t)?;
            let fields = table["schema"]["fields"].as_array().unwrap();
            for row in &mut rows {
                if let Some(object) = row.as_object_mut() {
                    object.retain(|name, _| fields.iter().any(|f| f["name"] == *name));
                }
            }
        }
        let invalid = |index: usize, message: &str| {
            json!({"index": index, "errors": [{"reason":"invalid","message":message}]})
        };
        let mut errors = Vec::new();
        match a.engine.insert(&p, &d, &t, &rows) {
            Ok(()) => {}
            Err(bq_engine::Error::Invalid(message)) if !skip => {
                errors.extend((0..rows.len()).map(|i| invalid(i, &message)));
            }
            Err(bq_engine::Error::Invalid(_)) => {
                for (index, row) in rows.iter().enumerate() {
                    if let Err(e) = a.engine.insert(&p, &d, &t, std::slice::from_ref(row)) {
                        errors.push(invalid(index, &e.to_string()));
                    }
                }
            }
            Err(error) => return Err(error),
        }
        Ok(errors)
    }).await?;
    let mut response = json!({"kind":"bigquery#tableDataInsertAllResponse"});
    if !errors.is_empty() {
        response["insertErrors"] = json!(errors);
    }
    Ok(Json(response))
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
    let mut value = json!({"schema":r.schema,"rows":rows,"totalRows":r.total_rows.to_string(),"jobComplete":true});
    if let Some(count) = r.dml_affected_rows {
        value["numDmlAffectedRows"] = json!(count.to_string());
    }
    value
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
    let mut r = run(move || a.engine.read_table(&p, &d, &t, offset, limit)).await?;
    if let Some(selected) = &q.selected_fields {
        let names = selected.split(',').map(str::trim).collect::<Vec<_>>();
        let fields = r.schema["fields"].as_array_mut().ok_or_else(|| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internalError",
                "missing table schema",
            )
        })?;
        if names
            .iter()
            .any(|name| !fields.iter().any(|field| field["name"] == *name))
        {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid",
                "unknown selected field",
            ));
        }
        fields.retain(|field| names.iter().any(|name| field["name"] == *name));
    }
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
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamp_conversion_is_exact() {
        assert_eq!(
            timestamp_micros("1704164645.123456000").as_deref(),
            Some("1704164645123456")
        );
        assert_eq!(timestamp_micros("-0.500000000").as_deref(), Some("-500000"));
    }
}
