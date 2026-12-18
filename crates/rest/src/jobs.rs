use super::*;

pub(super) async fn query(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let start_time = timestamp_millis();
    let limit = v["maxResults"].as_u64().map(|n| n as usize);
    let use_int64 = v["formatOptions"]["useInt64Timestamp"]
        .as_bool()
        .unwrap_or(false);
    let jobs = a.jobs.clone();
    let engine = a.engine.clone();
    let dry_run = v["dryRun"].as_bool().unwrap_or(false);
    let (out, batches, query_config, project, mut stats) = run(move || {
        let (mut out, stats, batches) =
            execute_query(&a.engine, &a.exports, &p, &v, dry_run, false).map_err(|error| {
                match error {
                    bq_engine::Error::NotFound(message)
                        if message.starts_with("Not found: Table ") =>
                    {
                        bq_engine::Error::InvalidQuery(message)
                    }
                    other => other,
                }
            })?;
        if dry_run {
            out["totalBytesProcessed"] = json!("0");
        }
        Ok((out, batches, v, p, stats))
    })
    .await?;
    let id = new_job_id();
    let reference = json!({"projectId":project,"jobId":id});
    record_times(&mut stats, start_time);
    let mut resource =
        json!({"kind":"bigquery#job", "jobReference":reference, "status":{"state":"DONE"}});
    resource["configuration"]["query"] = query_config;
    resource["statistics"] = stats;
    if !batches.is_empty() {
        resource["configuration"]["query"]["destinationTable"] =
            anonymous_destination(&project, &id);
    }
    let key = format!("{project}:{id}");
    let job = {
        let mut jobs = jobs.lock().unwrap();
        put_job(&mut jobs, key.clone(), resource, out, batches)?;
        register_anonymous(&engine, &jobs[&key])?;
        jobs[&key].clone()
    };
    let mut out = paged_result(
        &job,
        &Params {
            max_results: limit,
            ..Default::default()
        },
    )?;
    if use_int64 {
        use_int64_timestamps(&mut out);
    }
    out["jobReference"] = reference;
    out["statementType"] = job.resource["statistics"]["query"]["statementType"].clone();
    out["kind"] = json!("bigquery#queryResponse");
    Ok(Json(out))
}
fn record_times(stats: &mut Value, start_time: String) {
    stats["startTime"] = json!(start_time);
    stats["creationTime"] = Value::String(start_time);
    stats["endTime"] = Value::String(timestamp_millis());
}

fn timestamp_millis() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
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
fn anonymous_destination(project: &str, id: &str) -> Value {
    json!({"projectId":project,"datasetId":format!("_anon_{id}"),"tableId":"result"})
}

fn register_anonymous(engine: &bq_engine::Engine, job: &Job) -> Result<(), ApiError> {
    if let Some(snapshot) = &job.anonymous {
        let dest = &job.resource["configuration"]["query"]["destinationTable"];
        engine.register_anonymous(
            dest["projectId"].as_str().unwrap(),
            dest["datasetId"].as_str().unwrap(),
            dest["tableId"].as_str().unwrap(),
            snapshot,
        )?;
    }
    Ok(())
}
fn missing_job() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "notFound", "Job not found")
}
pub(super) async fn get_job(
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
pub(super) fn paged_result(job: &Job, q: &Params) -> Result<Value, ApiError> {
    if let Some(snapshot) = &job.anonymous {
        return snapshot_page(snapshot, q, 100);
    }
    if q.page_token
        .as_ref()
        .is_some_and(|s| s.parse::<usize>().is_err())
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid",
            "Invalid page token",
        ));
    }
    let value = &job.result;
    let mut result = Value::Object(
        value
            .as_object()
            .unwrap()
            .iter()
            .filter(|(key, _)| key.as_str() != "rows")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    );
    if let Some(rows) = value["rows"].as_array() {
        let (rows, next) = page(rows, q);
        result["rows"] = Value::Array(rows);
        if let Some(next) = next {
            result["pageToken"] = json!(next);
        }
    }
    Ok(result)
}
pub(super) fn snapshot_page(
    snapshot: &bq_engine::AnonymousResult,
    q: &Params,
    default_limit: usize,
) -> Result<Value, ApiError> {
    let token = q
        .page_token
        .as_deref()
        .map(|s| {
            s.parse::<usize>().map_err(|_| {
                ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid page token")
            })
        })
        .transpose()?;
    let total = snapshot.total_rows;
    let start = token
        .or_else(|| q.start_index.and_then(|n| usize::try_from(n).ok()))
        .unwrap_or(0)
        .min(total);
    let end = start
        .saturating_add(q.max_results.unwrap_or(default_limit).min(10000))
        .min(total);
    let mut schema = snapshot.schema.clone();
    let mut indices = Vec::new();
    if let Some(selected) = &q.selected_fields {
        let mut names = selected
            .split(',')
            .map(str::trim)
            .collect::<std::collections::HashSet<_>>();
        let mut index = 0;
        if let Some(fields) = schema["fields"].as_array_mut() {
            fields.retain(|field| {
                let keep = field["name"]
                    .as_str()
                    .is_some_and(|name| names.remove(name));
                if keep {
                    indices.push(index);
                }
                index += 1;
                keep
            });
        }
        if !names.is_empty() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid",
                "unknown selected field",
            ));
        }
    }
    let mut rows = Vec::new();
    let mut offset = 0;
    for batch in &snapshot.batches {
        let batch_end = offset + batch.num_rows();
        if start < batch_end && end > offset {
            let slice = batch.slice(
                start.saturating_sub(offset),
                end.min(batch_end) - start.max(offset),
            );
            let slice = if q.selected_fields.is_some() {
                slice.project(&indices).map_err(|_| {
                    ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internalError",
                        "Internal error",
                    )
                })?
            } else {
                slice
            };
            let encoded = bq_engine::encode_json_rows(&slice)?;
            let batch_rows: Vec<Value> = serde_json::from_slice(&encoded).map_err(|_| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internalError",
                    "Internal error",
                )
            })?;
            rows.extend(encode_rows(&batch_rows, &schema));
        }
        offset = batch_end;
        if offset >= end {
            break;
        }
    }
    let mut result =
        json!({"schema":schema,"totalRows":total.to_string(),"jobComplete":true,"rows":rows});
    if end < total {
        result["pageToken"] = json!(end.to_string());
    }
    Ok(result)
}
pub(super) async fn query_results(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let v = a
        .jobs
        .lock()
        .unwrap()
        .get(&format!("{p}:{id}"))
        .cloned()
        .ok_or_else(missing_job)?;
    if v.result.is_null() {
        let mut result = json!({"jobComplete":v.resource["status"]["state"] == "DONE", "jobReference":v.resource["jobReference"]});
        if let Some(errors) = v.resource["status"].get("errors") {
            result["errors"] = errors.clone();
        }
        return Ok(Json(result));
    }
    let mut result = paged_result(&v, &q)?;
    if q.use_int64_timestamp {
        use_int64_timestamps(&mut result);
    }
    if let Some(errors) = v.resource["status"].get("errors") {
        result["errors"] = errors.clone();
    }
    result["jobReference"] = v.resource["jobReference"].clone();
    result["kind"] = json!("bigquery#getQueryResultsResponse");
    Ok(Json(result))
}
pub(super) async fn create_job(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    execute_job(a, p, v, None).await
}

fn validate_dry_run(
    engine: &bq_engine::Engine,
    project: &str,
    sql: &str,
    config: &Value,
) -> bq_engine::Result<()> {
    let trimmed = sql.trim_start();
    let first = bq_sql::first_keyword(trimmed);
    if !(first.eq_ignore_ascii_case("SELECT") || first.eq_ignore_ascii_case("WITH"))
        || trimmed.contains(';')
    {
        return Err(bq_engine::Error::Invalid(
            "dry run supports a single SELECT or WITH statement".into(),
        ));
    }
    engine.query(project, &format!("EXPLAIN {trimmed}"), config)?;
    Ok(())
}

fn statement_type(sql: &str) -> &'static str {
    let (keyword, rest) = bq_sql::split_keyword(sql);
    match keyword.to_ascii_uppercase().as_str() {
        "SELECT" | "WITH" => "SELECT",
        "INSERT" => "INSERT",
        "UPDATE" => "UPDATE",
        "DELETE" => "DELETE",
        "MERGE" => "MERGE",
        "CREATE" | "DROP" => match (
            keyword.eq_ignore_ascii_case("CREATE"),
            bq_sql::first_keyword(rest).to_ascii_uppercase().as_str(),
        ) {
            (true, "SCHEMA") => "CREATE_SCHEMA",
            (false, "SCHEMA") => "DROP_SCHEMA",
            (true, "VIEW") => "CREATE_VIEW",
            (false, "VIEW") => "DROP_VIEW",
            (true, _) => "CREATE_TABLE",
            (false, _) => "DROP_TABLE",
        },
        "EXPORT" => "EXPORT_DATA",
        _ => "UNKNOWN",
    }
}

fn execute_query(
    engine: &bq_engine::Engine,
    exports: &bq_export::Destinations,
    project: &str,
    q: &Value,
    dry_run: bool,
    write_destination: bool,
) -> bq_engine::Result<(Value, Value, Vec<arrow_array::RecordBatch>)> {
    let sql = q["query"]
        .as_str()
        .ok_or_else(|| bq_engine::Error::Invalid("query required".into()))?;
    let statement_type = statement_type(sql);
    if dry_run {
        validate_dry_run(engine, project, sql, q)?;
        return Ok((
            json!({"jobComplete":true}),
            json!({"query":{"totalBytesProcessed":"0","statementType":statement_type}}),
            vec![],
        ));
    }
    if statement_type == "EXPORT_DATA" {
        exports.export_query(engine, project, sql, q)?;
        return Ok((
            json!({"jobComplete":true}),
            json!({"query":{"statementType":statement_type}}),
            vec![],
        ));
    }
    if statement_type == "SELECT" && !(write_destination && q.get("destinationTable").is_some()) {
        let mut batches = Vec::new();
        let mut bytes = 0usize;
        engine.stream(project, sql, q, |batch| {
            bytes = bytes.saturating_add(batch.get_array_memory_size());
            if bytes > 64 * 1024 * 1024 {
                return Err(bq_engine::Error::Invalid("Response too large".into()));
            }
            batches.push(batch);
            Ok(())
        })?;
        let schema = batches
            .first()
            .map(|b| bq_engine::schema_from_arrow(&b.schema()))
            .unwrap_or_else(|| json!({"fields":[]}));
        let total: usize = batches.iter().map(|b| b.num_rows()).sum();
        return Ok((
            json!({"schema":schema,"totalRows":total.to_string(),"jobComplete":true}),
            json!({"query":{"totalBytesProcessed":"0","statementType":statement_type}}),
            batches,
        ));
    }
    let result = engine.query(project, sql, q)?;
    if write_destination && let Some(dest) = q.get("destinationTable") {
        let dp = dest["projectId"].as_str().unwrap_or(project);
        let dd = dest["datasetId"]
            .as_str()
            .ok_or_else(|| bq_engine::Error::Invalid("destination dataset required".into()))?;
        let dt = dest["tableId"]
            .as_str()
            .ok_or_else(|| bq_engine::Error::Invalid("destination table required".into()))?;
        engine.write_job_rows(dp, dd, dt, &result.schema, &result.rows, q)?;
    }
    let mut stats = json!({"query":{"totalBytesProcessed":"0","statementType":statement_type}});
    if let Some(count) = result.dml_affected_rows {
        stats["query"]["numDmlAffectedRows"] = json!(count.to_string());
    }
    Ok((result_json(result), stats, vec![]))
}

pub(super) async fn execute_job(
    a: App,
    p: String,
    v: Value,
    upload: Option<Vec<u8>>,
) -> Result<Json<Value>, ApiError> {
    if !v.is_object() || !v["configuration"].is_object() {
        return Err(invalid_upload("job configuration must be an object"));
    }
    let kinds = ["query", "load", "copy", "extract"]
        .into_iter()
        .filter(|kind| v["configuration"].get(*kind).is_some())
        .collect::<Vec<_>>();
    if kinds.len() != 1 || !v["configuration"][kinds[0]].is_object() {
        return Err(invalid_upload(
            "exactly one job configuration object is required",
        ));
    }
    if v["configuration"]["dryRun"].as_bool().unwrap_or(false)
        && !v["configuration"]["query"].is_object()
    {
        return Err(invalid_upload("dryRun requires a query job"));
    }
    let id = v["jobReference"]["jobId"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(new_job_id);
    let key = format!("{p}:{id}");
    let start_time = timestamp_millis();
    {
        let mut jobs = a.jobs.lock().unwrap();
        if jobs.contains_key(&key) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "duplicate",
                "Job already exists",
            ));
        }
        put_job(
            &mut jobs,
            key.clone(),
            json!({"jobReference":{"projectId":p,"jobId":id},"status":{"state":"RUNNING"}}),
            Value::Null,
            vec![],
        )?;
    }
    let config = v["configuration"].clone();
    let engine = a.engine.clone();
    let registry_engine = a.engine.clone();
    let exports = a.exports.clone();
    let project = p.clone();
    let result = run(move || {
        if let Some(extract) = config.get("extract") {
            let count = exports.extract(&engine, &project, extract)?;
            Ok((
                json!({"jobComplete":true}),
                json!({"extract":{"destinationUriFileCounts":[count.to_string()]}}),
                vec![],
            ))
        } else if let Some(load_config) = config.get("load") {
            let stats = crate::load::load(&engine, &exports, &project, load_config, upload)?;
            Ok((json!({"jobComplete":true}), json!({"load":stats}), vec![]))
        } else if let Some(copy) = config.get("copy") {
            let sources: Vec<&Value> = if let Some(source) = copy.get("sourceTable") {
                vec![source]
            } else {
                copy["sourceTables"]
                    .as_array()
                    .ok_or_else(|| bq_engine::Error::Invalid("source tables required".into()))?
                    .iter()
                    .collect()
            };
            let dest = &copy["destinationTable"];
            let dp = dest["projectId"].as_str().unwrap_or(&project);
            let dd = dest["datasetId"]
                .as_str()
                .ok_or_else(|| bq_engine::Error::Invalid("destination dataset required".into()))?;
            let dt = dest["tableId"]
                .as_str()
                .ok_or_else(|| bq_engine::Error::Invalid("destination table required".into()))?;
            let sources = sources
                .iter()
                .map(|source| {
                    Ok((
                        source["projectId"].as_str().unwrap_or(&project),
                        source["datasetId"].as_str().ok_or_else(|| {
                            bq_engine::Error::Invalid("source dataset required".into())
                        })?,
                        source["tableId"].as_str().ok_or_else(|| {
                            bq_engine::Error::Invalid("source table required".into())
                        })?,
                    ))
                })
                .collect::<bq_engine::Result<Vec<_>>>()?;
            engine.copy_job_tables(&sources, (dp, dd, dt), copy)?;
            Ok((json!({"jobComplete":true}), json!({"copy":{}}), vec![]))
        } else {
            execute_query(
                &engine,
                &exports,
                &project,
                &config["query"],
                config["dryRun"].as_bool().unwrap_or(false),
                true,
            )
        }
    })
    .await;
    let (result, mut statistics, batches, error) = match result {
        Ok((value, stats, batches)) => (value, stats, batches, None),
        Err(error) => {
            let mut detail = json!({"reason":error.reason,"message":error.message});
            if let Some(location) = error.location {
                detail["location"] = json!(location);
            }
            (json!({"jobComplete":true}), json!({}), vec![], Some(detail))
        }
    };
    let mut job = v;
    job["kind"] = json!("bigquery#job");
    job["jobReference"] = json!({"projectId":p,"jobId":id});
    if !batches.is_empty() {
        job["configuration"]["query"]["destinationTable"] = anonymous_destination(&p, &id);
    }
    job["status"] = json!({"state":"DONE"});
    if let Some(error) = error {
        job["status"]["errorResult"] = error.clone();
        job["status"]["errors"] = json!([error]);
    }
    record_times(&mut statistics, start_time);
    job["statistics"] = statistics;

    let mut jobs = a.jobs.lock().unwrap();
    if let Err(error) = put_job(&mut jobs, key.clone(), job.clone(), result, batches) {
        job["status"]["errorResult"] = json!({"reason":error.reason,"message":error.message});
        job["status"]["errors"] = json!([job["status"]["errorResult"].clone()]);
        put_job(&mut jobs, key, job.clone(), Value::Null, vec![])?;
    } else {
        register_anonymous(&registry_engine, &jobs[&key])?;
    }
    Ok(Json(job))
}

pub(super) async fn list_jobs(
    State(a): State<App>,
    Path(p): Path<String>,
    Query(q): Query<Params>,
) -> Json<Value> {
    let jobs = a.jobs.lock().unwrap();
    let mut values = jobs
        .values()
        .filter(|j| j.resource["jobReference"]["projectId"] == p)
        .collect::<Vec<_>>();
    values.sort_by(|a, b| {
        a.resource["jobReference"]["jobId"]
            .as_str()
            .cmp(&b.resource["jobReference"]["jobId"].as_str())
    });
    let start = q
        .page_token
        .as_deref()
        .and_then(|token| token.parse::<usize>().ok())
        .unwrap_or(0)
        .min(values.len());
    let end = start
        .saturating_add(q.max_results.unwrap_or(100).clamp(1, 10000))
        .min(values.len());
    let next = (end < values.len()).then(|| end.to_string());
    let values = values[start..end]
        .iter()
        .map(|job| job.resource.clone())
        .collect::<Vec<_>>();
    Json(json!({"kind":"bigquery#jobList","jobs":values,"nextPageToken":next}))
}
pub(super) async fn cancel_job(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let jobs = a.jobs.lock().unwrap();
    let job = jobs.get(&format!("{p}:{id}")).ok_or_else(missing_job)?;
    if job.resource["status"]["state"] != "DONE" {
        return Err(ApiError::new(
            StatusCode::NOT_IMPLEMENTED,
            "notImplemented",
            "cancelling running jobs is not supported",
        ));
    }
    Ok(Json(
        json!({"kind":"bigquery#jobCancelResponse","job":job.resource}),
    ))
}
pub(super) async fn delete_job(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    a.jobs
        .lock()
        .unwrap()
        .remove(&format!("{p}:{id}"))
        .ok_or_else(missing_job)?;
    Ok(StatusCode::NO_CONTENT)
}

type UploadResult = Result<Value, ApiError>;
#[derive(Clone)]
struct FinalChunk {
    range: Option<String>,
    total: usize,
    digest: [u8; 32],
}
impl FinalChunk {
    fn validate(&self, range: Option<&str>, body: &[u8]) -> Result<(), ApiError> {
        use sha2::Digest;
        if let Some(total) = range.and_then(|v| v.strip_prefix("bytes */")) {
            if !body.is_empty() || (total != "*" && total.parse::<usize>().ok() != Some(self.total))
            {
                return Err(invalid_upload("invalid upload status request"));
            }
            return Ok(());
        }
        let digest: [u8; 32] = sha2::Sha256::digest(body).into();
        if range != self.range.as_deref() || digest != self.digest {
            return Err(invalid_upload("conflicting upload retry"));
        }
        Ok(())
    }
}
enum UploadState {
    Receiving {
        job: Value,
        data: Vec<u8>,
        total: Option<usize>,
    },
    Running {
        final_chunk: FinalChunk,
    },
    Complete {
        result: Arc<UploadResult>,
        final_chunk: FinalChunk,
    },
}
pub(super) struct Upload {
    project: String,
    state: UploadState,
    created: std::time::Instant,
}
struct Finalizer {
    uploads: Arc<Mutex<HashMap<String, Upload>>>,
    id: String,
    done: bool,
}
impl Finalizer {
    fn finish(&mut self, result: UploadResult) -> Arc<UploadResult> {
        let result = Arc::new(result);
        if let Ok(mut uploads) = self.uploads.lock()
            && let Some(upload) = uploads.get_mut(&self.id)
            && let UploadState::Running { final_chunk } = &upload.state
        {
            upload.state = UploadState::Complete {
                result: result.clone(),
                final_chunk: final_chunk.clone(),
            };
            upload.created = std::time::Instant::now();
        }
        self.done = true;
        result
    }
}
impl Drop for Finalizer {
    fn drop(&mut self) {
        if !self.done {
            self.finish(Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internalError",
                "upload finalization stopped",
            )));
        }
    }
}
fn invalid_upload(message: &str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid", message)
}

pub(super) async fn upload_start(
    State(a): State<App>,
    Path(p): Path<String>,
    Query(params): Query<HashMap<String, String>>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    match params.get("uploadType").map(String::as_str) {
        Some("resumable") => {
            if body.len() > 1024 * 1024 {
                return Err(invalid_upload("upload metadata exceeds 1 MiB"));
            }
            let job: Value = serde_json::from_slice(&body)
                .map_err(|_| invalid_upload("Invalid JSON in upload metadata"))?;
            if !job.is_object() || !job["configuration"]["load"].is_object() {
                return Err(invalid_upload("load job configuration required"));
            }
            let id = new_job_id();
            let base = super::origin(&uri, &headers)?;
            let location = format!("{base}upload/bigquery/v2/projects/{p}/jobs/{id}");
            let mut uploads = a.uploads.lock().unwrap();
            uploads.retain(|_, upload| {
                upload.created.elapsed() < std::time::Duration::from_secs(3600)
            });
            if uploads.len() >= 16
                && let Some(oldest) = uploads
                    .iter()
                    .filter(|(_, upload)| matches!(upload.state, UploadState::Complete { .. }))
                    .min_by_key(|(_, upload)| upload.created)
                    .map(|(id, _)| id.clone())
            {
                uploads.remove(&oldest);
            }
            if uploads.len() >= 16 {
                return Err(ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "rateLimitExceeded",
                    "too many active uploads",
                ));
            }
            uploads.insert(
                id,
                Upload {
                    project: p,
                    state: UploadState::Receiving {
                        job,
                        data: Vec::new(),
                        total: None,
                    },
                    created: std::time::Instant::now(),
                },
            );
            Ok((StatusCode::OK, [(axum::http::header::LOCATION, location)]).into_response())
        }
        Some("multipart") => {
            let content_type = headers
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| invalid_upload("content type required"))?;
            let boundary = content_type
                .split(';')
                .find_map(|s| s.trim().strip_prefix("boundary="))
                .map(|s| s.trim_matches('"'))
                .ok_or_else(|| invalid_upload("multipart boundary required"))?;
            if boundary.is_empty() || boundary.len() > 200 {
                return Err(invalid_upload("invalid multipart boundary"));
            }
            let marker = format!("--{boundary}").into_bytes();
            let find =
                |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
            if !body.starts_with(&marker) || !body[marker.len()..].starts_with(b"\r\n") {
                return Err(invalid_upload("invalid multipart body"));
            }
            let first = marker.len() + 2;
            let sep = find(&body[first..], b"\r\n\r\n")
                .ok_or_else(|| invalid_upload("invalid multipart metadata"))?
                + first
                + 4;
            let mut delimiter = b"\r\n".to_vec();
            delimiter.extend_from_slice(&marker);
            let boundary_pos = |hay: &[u8]| {
                hay.windows(delimiter.len())
                    .enumerate()
                    .find(|(i, w)| {
                        *w == delimiter
                            && (hay.get(i + delimiter.len()..i + delimiter.len() + 2)
                                == Some(&b"\r\n"[..])
                                || hay.get(i + delimiter.len()..i + delimiter.len() + 2)
                                    == Some(&b"--"[..]))
                    })
                    .map(|(i, _)| i)
            };
            let end = boundary_pos(&body[sep..])
                .ok_or_else(|| invalid_upload("invalid multipart body"))?
                + sep;
            let job: Value = serde_json::from_slice(&body[sep..end])
                .map_err(|_| invalid_upload("Invalid JSON in upload metadata"))?;
            let second = end + delimiter.len();
            if !body[second..].starts_with(b"\r\n") {
                return Err(invalid_upload("missing multipart media"));
            }
            let data_start = find(&body[second + 2..], b"\r\n\r\n")
                .ok_or_else(|| invalid_upload("invalid multipart media"))?
                + second
                + 2
                + 4;
            let data_end = boundary_pos(&body[data_start..])
                .ok_or_else(|| invalid_upload("invalid multipart media"))?
                + data_start;
            if !body[data_end + delimiter.len()..].starts_with(b"--") {
                return Err(invalid_upload("unexpected multipart part"));
            }
            let data = body[data_start..data_end].to_vec();
            Ok(execute_job(a, p, job, Some(data)).await?.into_response())
        }
        _ => Err(invalid_upload("unsupported uploadType")),
    }
}

fn resume_response(size: usize) -> Response {
    let mut response = StatusCode::PERMANENT_REDIRECT.into_response();
    if size > 0 {
        response.headers_mut().insert(
            axum::http::header::RANGE,
            format!("bytes=0-{}", size - 1).parse().unwrap(),
        );
    }
    response
}

pub(super) async fn upload_chunk(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let range = headers
        .get(axum::http::header::CONTENT_RANGE)
        .map(|v| {
            v.to_str()
                .map_err(|_| invalid_upload("invalid Content-Range"))
        })
        .transpose()?;
    let (job, data) = {
        let mut uploads = a.uploads.lock().unwrap();
        uploads.retain(|_, upload| upload.created.elapsed() < std::time::Duration::from_secs(3600));
        let session = uploads
            .get_mut(&id)
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "notFound", "upload not found"))?;
        if session.project != p {
            return Err(invalid_upload("upload project mismatch"));
        }
        match &mut session.state {
            UploadState::Complete {
                result,
                final_chunk,
            } => {
                final_chunk.validate(range, &body)?;
                return result.as_ref().clone().map(|v| Json(v).into_response());
            }
            UploadState::Running { final_chunk } => {
                final_chunk.validate(range, &body)?;
                return Ok(resume_response(final_chunk.total));
            }
            UploadState::Receiving {
                job,
                data,
                total: session_total,
            } => {
                let mut complete = true;
                if let Some(range) = range {
                    let spec = range
                        .strip_prefix("bytes ")
                        .ok_or_else(|| invalid_upload("invalid Content-Range"))?;
                    let (span, total) = spec
                        .split_once('/')
                        .ok_or_else(|| invalid_upload("invalid Content-Range"))?;
                    let total = if total == "*" {
                        None
                    } else {
                        Some(
                            total
                                .parse::<usize>()
                                .map_err(|_| invalid_upload("invalid Content-Range"))?,
                        )
                    };
                    if let (Some(existing), Some(total)) = (*session_total, total)
                        && existing != total
                    {
                        return Err(invalid_upload("upload total changed"));
                    }
                    if let Some(total) = total
                        && (total > 64 * 1024 * 1024 || total < data.len())
                    {
                        return Err(invalid_upload("invalid upload total"));
                    }
                    if span == "*" {
                        if !body.is_empty() {
                            return Err(invalid_upload("status request must be empty"));
                        }
                        return Ok(resume_response(data.len()));
                    }
                    let (start, end) = span
                        .split_once('-')
                        .ok_or_else(|| invalid_upload("invalid Content-Range"))?;
                    let start: usize = start
                        .parse()
                        .map_err(|_| invalid_upload("invalid Content-Range"))?;
                    let end: usize = end
                        .parse()
                        .map_err(|_| invalid_upload("invalid Content-Range"))?;
                    if end.checked_sub(start).and_then(|n| n.checked_add(1)) != Some(body.len())
                        || total.is_some_and(|total| end >= total)
                    {
                        return Err(invalid_upload("invalid Content-Range"));
                    }
                    if start < data.len() {
                        if end >= data.len() || data[start..=end] != body[..] {
                            return Err(invalid_upload("conflicting upload retry"));
                        }
                        return Ok(resume_response(data.len()));
                    }
                    if start != data.len() {
                        return Err(invalid_upload("unexpected upload range"));
                    }
                    *session_total = total.or(*session_total);
                    complete = total.is_some_and(|total| end + 1 == total);
                }
                if data.len().saturating_add(body.len()) > 64 * 1024 * 1024 {
                    return Err(invalid_upload("upload exceeds 64 MiB"));
                }
                data.extend_from_slice(&body);
                if !complete {
                    return Ok(resume_response(data.len()));
                }
                use sha2::Digest;
                let final_chunk = FinalChunk {
                    range: range.map(str::to_owned),
                    total: data.len(),
                    digest: sha2::Sha256::digest(&body).into(),
                };
                let job = std::mem::take(job);
                let data = std::mem::take(data);
                session.state = UploadState::Running { final_chunk };
                (job, data)
            }
        }
    };
    let worker_app = a.clone();
    let result = tokio::spawn(async move {
        let mut finalizer = Finalizer {
            uploads: worker_app.uploads.clone(),
            id,
            done: false,
        };
        let outcome = execute_job(worker_app, p, job, Some(data))
            .await
            .map(|Json(value)| value);
        finalizer.finish(outcome)
    })
    .await
    .map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internalError",
            "Internal error",
        )
    })?;
    result
        .as_ref()
        .clone()
        .map(|value| Json(value).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_finalizer_records_a_replayable_failure() {
        let uploads = Arc::new(Mutex::new(HashMap::new()));
        uploads.lock().unwrap().insert(
            "id".into(),
            Upload {
                project: "p".into(),
                created: std::time::Instant::now(),
                state: UploadState::Running {
                    final_chunk: FinalChunk {
                        range: None,
                        total: 0,
                        digest: [0; 32],
                    },
                },
            },
        );
        drop(Finalizer {
            uploads: uploads.clone(),
            id: "id".into(),
            done: false,
        });
        let uploads = uploads.lock().unwrap();
        match &uploads["id"].state {
            UploadState::Complete { result, .. } => assert_eq!(
                result.as_ref().as_ref().unwrap_err().status,
                StatusCode::INTERNAL_SERVER_ERROR
            ),
            _ => panic!("dropped finalizer must record an error"),
        }
    }
}
