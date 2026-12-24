mod catalog;
mod jobs;
mod load;
mod policy;
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

#[derive(Clone, Debug)]
struct ApiError {
    status: StatusCode,
    reason: &'static str,
    message: String,
    location: Option<&'static str>,
}

impl ApiError {
    fn new(status: StatusCode, reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            reason,
            message: message.into(),
            location: None,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut detail =
            json!({"message": self.message, "domain": "global", "reason": self.reason});
        if let Some(location) = self.location {
            detail["location"] = json!(location);
            detail["locationType"] = json!("parameter");
        }
        let body = json!({"error": {"code": self.status.as_u16(), "message": self.message, "errors": [detail]}});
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
    anonymous: Option<Arc<bq_engine::AnonymousResult>>,
    size: usize,
    sequence: u64,
    cancellation: Option<Arc<bq_engine::QueryCancellation>>,
}

#[derive(Clone)]
struct App {
    engine: bq_engine::Engine,
    exports: bq_export::Destinations,
    googlesql_results: bool,
    jobs: Arc<JobStore>,
    uploads: Arc<Mutex<HashMap<String, jobs::Upload>>>,
}

#[derive(Default)]
struct JobStore {
    state: Mutex<JobState>,
    cache: Mutex<HashMap<[u8; 32], std::sync::Weak<Job>>>,
}

#[derive(Default)]
struct JobState {
    entries: HashMap<String, Arc<Job>>,
    next_sequence: u64,
}

impl JobState {
    fn value_size(value: &Value) -> usize {
        match value {
            Value::Null => 4,
            Value::Bool(_) => 5,
            Value::Number(_) => 32,
            Value::String(s) => s.len().saturating_add(16),
            Value::Array(a) => a
                .iter()
                .fold(24usize, |n, v| n.saturating_add(Self::value_size(v))),
            Value::Object(o) => o.iter().fold(24usize, |n, (k, v)| {
                n.saturating_add(k.len())
                    .saturating_add(Self::value_size(v))
            }),
        }
    }
    fn set_cancellation(&mut self, key: &str, control: Arc<bq_engine::QueryCancellation>) {
        Arc::get_mut(self.entries.get_mut(key).unwrap())
            .unwrap()
            .cancellation = Some(control);
    }

    fn remove(&mut self, key: &str) {
        self.entries.remove(key);
    }

    fn put(
        &mut self,
        key: String,
        resource: Value,
        result: Value,
        batches: Vec<arrow_array::RecordBatch>,
    ) -> Result<(), ApiError> {
        const MAX_BYTES: usize = 64 * 1024 * 1024;
        let size = batches.iter().fold(
            Self::value_size(&resource).saturating_add(Self::value_size(&result)),
            |n, b| n.saturating_add(b.get_array_memory_size()),
        );
        if size > MAX_BYTES {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "responseTooLarge",
                "Response too large",
            ));
        }
        let previous = self.entries.remove(&key);
        let sequence = previous.as_ref().map(|j| j.sequence).unwrap_or_else(|| {
            let sequence = self.next_sequence;
            self.next_sequence = self.next_sequence.wrapping_add(1);
            sequence
        });
        while self.entries.len() >= 1024
            || self
                .entries
                .values()
                .map(|j| j.size)
                .sum::<usize>()
                .saturating_add(size)
                > MAX_BYTES
        {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, j)| j.resource["status"]["state"] == "DONE")
                .min_by_key(|(_, j)| j.sequence)
                .map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            } else {
                if let Some(previous) = previous {
                    self.entries.insert(key, previous);
                }
                return Err(ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "rateLimitExceeded",
                    "job cache is full",
                ));
            }
        }
        let anonymous = (!batches.is_empty()).then(|| {
            Arc::new(bq_engine::AnonymousResult {
                schema: result["schema"].clone(),
                total_rows: batches.iter().map(|b| b.num_rows()).sum(),
                batches,
            })
        });
        self.entries.insert(
            key,
            Arc::new(Job {
                resource,
                result,
                anonymous,
                size,
                sequence,
                cancellation: None,
            }),
        );
        Ok(())
    }
}

/// Builds the BigQuery REST API router.
pub fn router(engine: bq_engine::Engine, exports: bq_export::Destinations) -> Router {
    router_with_results(engine, exports, false)
}

/// Builds a router for testing general GoogleSQL result semantics.
pub fn googlesql_router(engine: bq_engine::Engine, exports: bq_export::Destinations) -> Router {
    router_with_results(engine, exports, true)
}

fn router_with_results(
    engine: bq_engine::Engine,
    exports: bq_export::Destinations,
    googlesql_results: bool,
) -> Router {
    let source_engine = engine.clone();
    let sources = exports.clone();
    let engine = engine.with_external_loader(move |resource| {
        let mut config = resource["externalDataConfiguration"].clone();
        if let Some(csv) = config["csvOptions"].as_object().cloned() {
            for (key, value) in csv {
                config[key] = value;
            }
        }
        config["schema"] = resource["schema"].clone();
        config["destinationTable"] = resource["tableReference"].clone();
        let project = resource["tableReference"]["projectId"]
            .as_str()
            .ok_or_else(|| bq_engine::Error::Invalid("external table project required".into()))?;
        let (_, rows, _, _) = load::read(&source_engine, &sources, project, &config, None)?;
        Ok(rows)
    });
    let app = App {
        engine,
        exports,
        googlesql_results,
        jobs: Default::default(),
        uploads: Default::default(),
    };
    let api = Router::new()
        .route("/$discovery/rest", get(discovery))
        .route(
            &route_path("bigquery.datasets.list"),
            get(catalog::datasets).post(catalog::create_dataset),
        )
        .route(
            &route_path("bigquery.datasets.get"),
            get(catalog::dataset)
                .delete(catalog::delete_dataset)
                .patch(catalog::update_dataset)
                .put(catalog::update_dataset)
                .post(catalog::dataset_post),
        )
        .route(
            &route_path("bigquery.tables.list"),
            get(catalog::tables).post(catalog::create_table),
        )
        .route(
            &route_path("bigquery.tables.get"),
            get(catalog::table)
                .delete(catalog::delete_table)
                .patch(catalog::update_table)
                .put(catalog::update_table)
                .post(catalog::table_post),
        )
        .route(
            &route_path("bigquery.projects.list"),
            get(catalog::projects),
        )
        .route(
            &route_path("bigquery.projects.getServiceAccount"),
            get(catalog::service_account),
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
        .route(
            &route_path("bigquery.rowAccessPolicies.list"),
            get(policy::list).post(policy::create),
        )
        .route(
            &route_path("bigquery.rowAccessPolicies.get"),
            get(policy::get)
                .put(policy::update)
                .delete(policy::delete)
                .post(policy::iam),
        )
        .route(
            &route_path("bigquery.rowAccessPolicies.batchDelete"),
            post(policy::batch_delete),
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
        );
    Router::new()
        .merge(api.clone())
        .nest("/bigquery/v2", api)
        .route("/discovery/v1/apis/bigquery/v2/rest", get(discovery))
        .route(
            "/upload/bigquery/v2/projects/{projectId}/jobs",
            post(jobs::upload_start),
        )
        .route(
            "/resumable/upload/bigquery/v2/projects/{projectId}/jobs",
            post(jobs::upload_start),
        )
        .route(
            "/upload/bigquery/v2/projects/{projectId}/jobs/{uploadId}",
            axum::routing::put(jobs::upload_chunk),
        )
        .fallback(async || ApiError::new(StatusCode::NOT_FOUND, "notFound", "Not found"))
        .method_not_allowed_fallback(async || {
            ApiError::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "httpMethodNotAllowed",
                "Method not allowed",
            )
        })
        .layer(axum::extract::DefaultBodyLimit::max(65 * 1024 * 1024))
        .layer(axum::middleware::from_fn(normalize_rejection))
        .layer(axum::middleware::from_fn(log_request))
        .with_state(app)
}

async fn log_request(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    use futures_util::FutureExt;
    use std::{
        panic::AssertUnwindSafe,
        sync::atomic::{AtomicU64, Ordering},
    };
    use tracing::Instrument;
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let method = match *request.method() {
        axum::http::Method::GET => "GET",
        axum::http::Method::POST => "POST",
        axum::http::Method::PUT => "PUT",
        axum::http::Method::PATCH => "PATCH",
        axum::http::Method::DELETE => "DELETE",
        _ => "OTHER",
    };
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .cloned();
    let span = tracing::error_span!("rest", request_id = %format_args!("rest-{id}"));
    async move {
        let start = std::time::Instant::now();
        let result = AssertUnwindSafe(next.run(request)).catch_unwind().await;
        let panicked = result.is_err();
        let mut response = result.unwrap_or_else(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internalError",
                "Internal error",
            )
            .into_response()
        });
        let status = response.status();
        let route = route.as_ref().map_or("unmatched", |p| p.as_str());
        let duration_ms = start.elapsed().as_millis() as u64;
        if status.is_server_error() {
            if let Ok(value) = format!("rest-{id}").parse() {
                response.headers_mut().insert("x-request-id", value);
            }
            if !panicked {
                if status == StatusCode::SERVICE_UNAVAILABLE {
                    tracing::warn!(
                        method,
                        route,
                        status = status.as_u16(),
                        duration_ms,
                        "request unavailable"
                    );
                } else {
                    tracing::error!(
                        method,
                        route,
                        status = status.as_u16(),
                        duration_ms,
                        "request failed internally"
                    );
                }
            }
        } else if status == StatusCode::TOO_MANY_REQUESTS {
            tracing::warn!(
                method,
                route,
                status = status.as_u16(),
                duration_ms,
                "request unavailable"
            );
        } else {
            tracing::debug!(
                method,
                route,
                status = status.as_u16(),
                duration_ms,
                "request completed"
            );
        }
        response
    }
    .instrument(span)
    .await
}

async fn normalize_rejection(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let response = next.run(request).await;
    let status = response.status();
    let plain = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/plain"));
    if plain && status == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::new(status, "invalid", "Request payload size exceeds the limit").into_response()
    } else if plain
        && matches!(
            status,
            StatusCode::BAD_REQUEST
                | StatusCode::UNPROCESSABLE_ENTITY
                | StatusCode::UNSUPPORTED_MEDIA_TYPE
        )
    {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid request").into_response()
    } else {
        response
    }
}

fn origin(uri: &axum::http::Uri, headers: &axum::http::HeaderMap) -> Result<String, ApiError> {
    use axum::http::{header, uri::Authority};
    let host = uri
        .authority()
        .cloned()
        .or_else(|| {
            headers
                .get(header::HOST)?
                .to_str()
                .ok()?
                .parse::<Authority>()
                .ok()
        })
        .filter(|host| !host.as_str().contains('@'))
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "invalid host"))?;
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .unwrap_or("http");
    if !matches!(scheme, "http" | "https") {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid",
            "invalid forwarded protocol",
        ));
    }
    Ok(format!("{scheme}://{host}/"))
}

async fn discovery(
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    use axum::http::header;
    if query.get("version").is_some_and(|v| v != "v2") {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "notFound",
            "unknown version",
        ));
    }
    let base = origin(&uri, &headers)?;
    let body = bq_api::rest::DISCOVERY
        .replace("https://bigquery.googleapis.com/", &base)
        .replace("https://bigquery.mtls.googleapis.com/", &base);
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

fn route_path(id: &str) -> String {
    let path = bq_api::rest::ROUTES
        .iter()
        .find(|r| r.id == id)
        .expect("missing discovery route")
        .path;
    format!("/{}", path.replace("{+", "{"))
}

impl From<bq_engine::Error> for ApiError {
    fn from(e: bq_engine::Error) -> Self {
        if matches!(&e, bq_engine::Error::Invalid(message) if message == "Response too large") {
            return Self::new(
                StatusCode::FORBIDDEN,
                "responseTooLarge",
                "Response too large",
            );
        }
        let (status, reason) = match &e {
            bq_engine::Error::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid"),
            bq_engine::Error::InvalidQuery(_) => (StatusCode::BAD_REQUEST, "invalidQuery"),
            bq_engine::Error::NotFound(_) => (StatusCode::NOT_FOUND, "notFound"),
            bq_engine::Error::Conflict(_) => (StatusCode::CONFLICT, "duplicate"),
            bq_engine::Error::Precondition(_) => {
                (StatusCode::PRECONDITION_FAILED, "conditionNotMet")
            }
            bq_engine::Error::Internal(_) | bq_engine::Error::Initialization(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "internalError")
            }
        };
        let message = if matches!(e, bq_engine::Error::Internal(_)) {
            "Internal error".to_owned()
        } else {
            e.to_string()
        };
        let mut error = Self::new(status, reason, message);
        if reason == "invalidQuery" {
            error.location = Some("query");
        }
        error
    }
}
async fn run<T: Send + 'static>(
    f: impl FnOnce() -> bq_engine::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    let span = tracing::Span::current();
    tokio::task::spawn_blocking(move || span.in_scope(f))
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internalError",
                "Internal error",
            )
        })?
        .map_err(Into::into)
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Params {
    location: Option<String>,
    max_results: Option<usize>,
    page_token: Option<String>,
    start_index: Option<u64>,
    selected_fields: Option<String>,
    filter: Option<String>,
    all: Option<String>,
    delete_contents: Option<bool>,
    #[serde(default, alias = "autodetect_schema", deserialize_with = "query_bool")]
    autodetect_schema: bool,
    #[serde(
        default,
        rename = "formatOptions.useInt64Timestamp",
        deserialize_with = "query_bool"
    )]
    use_int64_timestamp: bool,
    #[serde(default, rename = "formatOptions.timestampOutputFormat")]
    timestamp_output_format: Option<String>,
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
            fn remove_unknown(row: &mut Value, fields: &[Value]) {
                if let Some(object) = row.as_object_mut() {
                    object.retain(|name, _| fields.iter().any(|field| field["name"] == *name));
                    for field in fields {
                        if let (Some(name), Some(children)) = (field["name"].as_str(), field["fields"].as_array())
                            && let Some(value) = object.get_mut(name) {
                            if let Some(items) = value.as_array_mut() {
                                for item in items { remove_unknown(item, children); }
                            } else { remove_unknown(value, children); }
                        }
                    }
                }
            }
            for row in &mut rows { remove_unknown(row, fields); }
        }
        let invalid = |index: usize, message: &str| {
            json!({"index": index, "errors": [{"reason":"invalid","message":message}]})
        };
        let mut errors = Vec::new();
        match a.engine.insert(&p, &d, &t, &rows) {
            Ok(()) => {}
            Err(bq_engine::Error::Invalid(_)) if !skip => {
                for (index, message) in a.engine.validate_insert_rows(&p, &d, &t, &rows)?.into_iter().enumerate() {
                    errors.push(match message {
                        Some(message) => invalid(index, &message),
                        None => json!({"index": index, "errors": [{"reason":"stopped","message":"Row not inserted due to errors in other rows"}]}),
                    });
                }
            }
            Err(bq_engine::Error::Invalid(_)) => {
                for (index, row) in rows.iter().enumerate() {
                    if let Err(e) = a.engine.insert(&p, &d, &t, std::slice::from_ref(row)) {
                        match e {
                            bq_engine::Error::Invalid(message) => errors.push(invalid(index, &message)),
                            other => return Err(other),
                        }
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
struct ResultEncoder {
    picoseconds: bool,
    googlesql_results: bool,
}

impl ResultEncoder {
    fn cell(&self, v: &Value, field: &Value) -> Value {
        if field["mode"] == "REPEATED" {
            if self.googlesql_results && v.is_null() {
                return Value::Null;
            }
            return Value::Array(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| json!({"v":self.cell_scalar(x,field)}))
                    .collect(),
            );
        }
        if v.is_null() {
            return Value::Null;
        }
        self.cell_scalar(v, field)
    }
    fn cell_scalar(&self, v: &Value, field: &Value) -> Value {
        if v.is_null() {
            return Value::Null;
        }
        if field["type"] == "BIGNUMERIC" && v.is_object() {
            return v["__bq_bignumeric"].clone();
        }
        if field["type"] == "TIMESTAMP"
            && let Some(value) = v["__bq_timestamp_picos"]
                .as_str()
                .and_then(|s| s.parse::<i128>().ok())
        {
            if self.picoseconds {
                return bq_engine::format_pico_timestamp(value)
                    .map(Value::String)
                    .unwrap_or(Value::Null);
            }
            let micros = value.div_euclid(1_000_000);
            let negative = micros < 0;
            let absolute = micros.unsigned_abs();
            return json!(format!(
                "{}{}.{:06}",
                if negative { "-" } else { "" },
                absolute / 1_000_000,
                absolute % 1_000_000
            ));
        }
        if field["type"] == "RANGE" {
            let bound = |key: &str, external: &str| {
                let value = self.cell_scalar(
                    v.get(key)
                        .or_else(|| v.get(external))
                        .unwrap_or(&Value::Null),
                    &field["rangeElementType"],
                );
                value.as_str().unwrap_or("UNBOUNDED").to_owned()
            };
            return Value::String(format!(
                "[{}, {})",
                bound("__bq_range_start", "start"),
                bound("__bq_range_end", "end")
            ));
        }
        if let Some(fields) = field["fields"].as_array() {
            return json!({"f": fields.iter().map(|f| json!({"v":self.cell(&v[f["name"].as_str().unwrap_or("")],f)})).collect::<Vec<_>>()});
        }
        if field["type"] == "TIMESTAMP"
            && let Some(value) = v.as_str()
            && value.contains('T')
            && let Some(micros) = timestamp_micros(value).and_then(|v| v.parse::<i128>().ok())
        {
            let absolute = micros.abs();
            return json!(format!(
                "{}{}.{:06}",
                if micros < 0 { "-" } else { "" },
                absolute / 1_000_000,
                absolute % 1_000_000
            ));
        }
        match v {
            Value::String(_) => v.clone(),
            Value::Bool(_) | Value::Number(_) => Value::String(v.to_string()),
            _ => v.clone(),
        }
    }
    fn result_json(&self, r: bq_engine::QueryResult) -> Value {
        let rows = self.encode_rows(&r.rows, &r.schema);
        let mut value = json!({"schema":r.schema,"rows":rows,"totalRows":r.total_rows.to_string(),"jobComplete":true});
        if let Some(count) = r.dml_affected_rows {
            value["numDmlAffectedRows"] = json!(count.to_string());
        }
        value
    }
    fn encode_rows(&self, rows: &[Value], schema: &Value) -> Vec<Value> {
        let fields = schema["fields"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        rows.iter().map(|row| json!({"f":fields.iter().map(|f|json!({"v":self.cell(&row[f["name"].as_str().unwrap_or("")],f)})).collect::<Vec<_>>()})).collect()
    }
}
fn timestamp_micros(value: &str) -> Option<String> {
    if value.contains('T') {
        return chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|time| time.timestamp_micros().to_string());
    }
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
            if let Some(cells) = row["f"].as_array_mut() {
                for (field, cell) in fields.iter().zip(cells) {
                    convert_timestamp_cell(&mut cell["v"], field);
                }
            }
        }
    }
}
fn convert_timestamp_cell(value: &mut Value, field: &Value) {
    if field["mode"] == "REPEATED" {
        if let Some(values) = value.as_array_mut() {
            for value in values {
                convert_timestamp_scalar(&mut value["v"], field);
            }
        }
    } else {
        convert_timestamp_scalar(value, field);
    }
}
fn convert_timestamp_scalar(value: &mut Value, field: &Value) {
    if field["type"] == "RANGE"
        && field["rangeElementType"]["type"] == "TIMESTAMP"
        && let Some((start, end)) = value
            .as_str()
            .and_then(|v| v.strip_prefix('[')?.strip_suffix(')')?.split_once(", "))
    {
        let micros = |s: &str| timestamp_micros(s).unwrap_or_else(|| s.to_owned());
        *value = Value::String(format!("[{}, {})", micros(start), micros(end)));
    }
    if field["type"] == "TIMESTAMP"
        && let Some(text) = value.as_str()
        && let Some(micros) = timestamp_micros(text)
    {
        *value = json!(micros);
    }
    if let Some(fields) = field.get("fields").and_then(Value::as_array)
        && let Some(cells) = value.get_mut("f").and_then(Value::as_array_mut)
    {
        for (field, cell) in fields.iter().zip(cells) {
            convert_timestamp_cell(&mut cell["v"], field);
        }
    }
}
async fn table_data(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    if let Some(snapshot) = a.engine.anonymous(&p, &d, &t)? {
        let mut result = jobs::snapshot_page(&snapshot, &q, 1000, a.googlesql_results)?;
        if q.use_int64_timestamp {
            use_int64_timestamps(&mut result);
        }
        result["kind"] = json!("bigquery#tableDataList");
        return Ok(Json(result));
    }
    let offset = q
        .page_token
        .as_deref()
        .and_then(|s| s.parse().ok())
        .or(q.start_index)
        .unwrap_or(0);
    let limit = q.max_results.unwrap_or(1000).min(10000);
    let googlesql_results = a.googlesql_results;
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
    let mut v = ResultEncoder {
        picoseconds: q.timestamp_output_format.as_deref() == Some("ISO8601_STRING"),
        googlesql_results,
    }
    .result_json(r);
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
    #[test]
    fn job_cache_evicts_completed_jobs_and_preserves_running_jobs() {
        let mut jobs = JobState::default();
        for i in 0..1024 {
            jobs.put(
                i.to_string(),
                json!({"status":{"state":"RUNNING"}}),
                Value::Null,
                vec![],
            )
            .unwrap();
        }
        assert_eq!(
            jobs.put("new".into(), json!({}), Value::Null, vec![])
                .unwrap_err()
                .status,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(jobs.entries.len(), 1024);
        jobs.put(
            "0".into(),
            json!({"status":{"state":"DONE"}}),
            Value::Null,
            vec![],
        )
        .unwrap();
        jobs.put("new".into(), json!({}), Value::Null, vec![])
            .unwrap();
        assert!(!jobs.entries.contains_key("0"));
        assert!(jobs.entries.contains_key("new"));
        assert_eq!(
            jobs.put(
                "large".into(),
                json!("x".repeat(64 * 1024 * 1024)),
                Value::Null,
                vec![]
            )
            .unwrap_err()
            .status,
            StatusCode::FORBIDDEN
        );
    }
}

#[cfg(test)]
mod request_logging_tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn panic_returns_sanitized_error_with_request_id() {
        let app = Router::new()
            .route("/panic", get(|| async { panic!("sensitive test payload") }))
            .layer(axum::middleware::from_fn(log_request));
        let response = app
            .oneshot(Request::get("/panic").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(
            response.headers()["x-request-id"]
                .to_str()
                .unwrap()
                .starts_with("rest-")
        );
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("Internal error"));
        assert!(!body.contains("sensitive test payload"));
    }
}
mod result_arrays;
