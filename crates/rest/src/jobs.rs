use super::*;

pub(super) async fn query(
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
    let dry_run = v["dryRun"].as_bool().unwrap_or(false);
    let mut out = run(move || {
        let a = execution;
        if dry_run {
            validate_dry_run(&a.engine, &p, &sql, &v)?;
            Ok(json!({"jobComplete":true,"totalBytesProcessed":"0"}))
        } else if sql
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
    put_job(&mut jobs, format!("{project}:{id}"), resource, out.clone())?;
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
pub(super) async fn query_results(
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
    let first = trimmed.split_whitespace().next().unwrap_or("");
    if !first.eq_ignore_ascii_case("SELECT") || trimmed.contains(';') {
        return Err(bq_engine::Error::Invalid(
            "dry run supports a single SELECT statement".into(),
        ));
    }
    engine.query(project, &format!("EXPLAIN {trimmed}"), config)?;
    Ok(())
}

fn statement_type(sql: &str) -> &'static str {
    match sql
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
        .as_str()
    {
        "SELECT" | "WITH" => "SELECT",
        "INSERT" => "INSERT",
        "UPDATE" => "UPDATE",
        "DELETE" => "DELETE",
        "MERGE" => "MERGE",
        "CREATE" => "CREATE_TABLE",
        "DROP" => "DROP_TABLE",
        "EXPORT" => "EXPORT_DATA",
        _ => "UNKNOWN",
    }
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
        )?;
    }
    let config = v["configuration"].clone();
    let engine = a.engine.clone();
    let exports = a.exports.clone();
    let project = p.clone();
    let result = run(move || {
        if let Some(extract) = config.get("extract") {
            let count = exports.extract(&engine, &project, extract)?;
            Ok((
                json!({"jobComplete":true}),
                json!({"extract":{"destinationUriFileCounts":[count.to_string()]}}),
            ))
        } else if let Some(load_config) = config.get("load") {
            let stats = crate::load::load(&engine, &exports, &project, load_config, upload)?;
            Ok((json!({"jobComplete":true}), json!({"load":stats})))
        } else if let Some(copy) = config.get("copy") {
            let source = copy
                .get("sourceTable")
                .or_else(|| {
                    copy["sourceTables"]
                        .as_array()
                        .and_then(|items| (items.len() == 1).then(|| &items[0]))
                })
                .ok_or_else(|| {
                    bq_engine::Error::Invalid("exactly one source table is required".into())
                })?;
            let dest = &copy["destinationTable"];
            let sp = source["projectId"].as_str().unwrap_or(&project);
            let sd = source["datasetId"]
                .as_str()
                .ok_or_else(|| bq_engine::Error::Invalid("source dataset required".into()))?;
            let st = source["tableId"]
                .as_str()
                .ok_or_else(|| bq_engine::Error::Invalid("source table required".into()))?;
            let dp = dest["projectId"].as_str().unwrap_or(&project);
            let dd = dest["datasetId"]
                .as_str()
                .ok_or_else(|| bq_engine::Error::Invalid("destination dataset required".into()))?;
            let dt = dest["tableId"]
                .as_str()
                .ok_or_else(|| bq_engine::Error::Invalid("destination table required".into()))?;
            engine.copy_job_table((sp, sd, st), (dp, dd, dt), copy)?;
            Ok((json!({"jobComplete":true}), json!({"copy":{}})))
        } else {
            let q = &config["query"];
            let sql = q["query"]
                .as_str()
                .ok_or_else(|| bq_engine::Error::Invalid("query required".into()))?;
            let statement_type = statement_type(sql);
            if config["dryRun"].as_bool().unwrap_or(false) {
                validate_dry_run(&engine, &project, sql, q)?;
                Ok((
                    json!({"jobComplete":true}),
                    json!({"query":{"totalBytesProcessed":"0","statementType":statement_type}}),
                ))
            } else if sql
                .trim_start()
                .to_ascii_uppercase()
                .starts_with("EXPORT DATA")
            {
                exports.export_query(&engine, &project, sql, q)?;
                Ok((
                    json!({"jobComplete":true}),
                    json!({"query":{"statementType":statement_type}}),
                ))
            } else {
                let result = engine.query(&project, sql, q)?;
                if let Some(dest) = q.get("destinationTable") {
                    let dp = dest["projectId"].as_str().unwrap_or(&project);
                    let dd = dest["datasetId"].as_str().ok_or_else(|| {
                        bq_engine::Error::Invalid("destination dataset required".into())
                    })?;
                    let dt = dest["tableId"].as_str().ok_or_else(|| {
                        bq_engine::Error::Invalid("destination table required".into())
                    })?;
                    engine.write_job_rows(dp, dd, dt, &result.schema, &result.rows, q)?;
                }
                let mut stats =
                    json!({"query":{"totalBytesProcessed":"0","statementType":statement_type}});
                if let Some(count) = result.dml_affected_rows {
                    stats["query"]["numDmlAffectedRows"] = json!(count.to_string());
                }
                Ok((result_json(result), stats))
            }
        }
    })
    .await;
    let (result, statistics, error) = match result {
        Ok((value, stats)) => (value, stats, None),
        Err(error) => (
            json!({"jobComplete":true}),
            json!({}),
            Some(json!({"reason":error.reason,"message":error.message})),
        ),
    };
    let mut job = v;
    job["kind"] = json!("bigquery#job");
    job["jobReference"] = json!({"projectId":p,"jobId":id});
    job["status"] = json!({"state":"DONE"});
    if let Some(error) = error {
        job["status"]["errorResult"] = error.clone();
        job["status"]["errors"] = json!([error]);
    }
    job["statistics"] = statistics;

    let mut jobs = a.jobs.lock().unwrap();
    if let Err(error) = put_job(&mut jobs, key.clone(), job.clone(), result) {
        job["status"]["errorResult"] = json!({"reason":error.reason,"message":error.message});
        job["status"]["errors"] = json!([job["status"]["errorResult"].clone()]);
        put_job(&mut jobs, key, job.clone(), Value::Null)?;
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
        .map(|j| j.resource.clone())
        .collect::<Vec<_>>();
    values.sort_by(|a, b| {
        a["jobReference"]["jobId"]
            .as_str()
            .cmp(&b["jobReference"]["jobId"].as_str())
    });
    let (values, next) = page(&values, &q);
    Json(json!({"kind":"bigquery#jobList","jobs":values,"nextPageToken":next}))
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

pub(super) struct Upload {
    project: String,
    job: Value,
    data: Vec<u8>,
}
fn invalid_upload(message: &str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid", message)
}

pub(super) async fn upload_start(
    State(a): State<App>,
    Path(p): Path<String>,
    Query(params): Query<HashMap<String, String>>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    match params.get("uploadType").map(String::as_str) {
        Some("resumable") => {
            let job: Value =
                serde_json::from_slice(&body).map_err(|e| invalid_upload(&e.to_string()))?;
            let id = new_job_id();
            let host = headers
                .get("host")
                .and_then(|h| h.to_str().ok())
                .ok_or_else(|| invalid_upload("Host header required"))?;
            let location = format!("http://{host}/upload/bigquery/v2/projects/{p}/jobs/{id}");
            let mut uploads = a.uploads.lock().unwrap();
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
                    job,
                    data: Vec::new(),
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
            let first = find(&body, &marker)
                .ok_or_else(|| invalid_upload("invalid multipart body"))?
                + marker.len();
            let sep = find(&body[first..], b"\r\n\r\n")
                .ok_or_else(|| invalid_upload("invalid multipart metadata"))?
                + first
                + 4;
            let end = find(&body[sep..], &marker)
                .ok_or_else(|| invalid_upload("invalid multipart body"))?
                + sep;
            if end < sep + 2 {
                return Err(invalid_upload("invalid multipart metadata"));
            }
            let metadata = &body[sep..end - 2];
            let job: Value =
                serde_json::from_slice(metadata).map_err(|e| invalid_upload(&e.to_string()))?;
            let second = end + marker.len();
            let data_start = find(&body[second..], b"\r\n\r\n")
                .ok_or_else(|| invalid_upload("invalid multipart media"))?
                + second
                + 4;
            let data_end = find(&body[data_start..], &marker)
                .ok_or_else(|| invalid_upload("invalid multipart media"))?
                + data_start;
            if data_end < data_start + 2 {
                return Err(invalid_upload("invalid multipart media"));
            }
            let data = body[data_start..data_end - 2].to_vec();
            Ok(execute_job(a, p, job, Some(data)).await?.into_response())
        }
        _ => Err(invalid_upload("unsupported uploadType")),
    }
}

pub(super) async fn upload_chunk(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let range = headers
        .get(axum::http::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let session = {
        let mut uploads = a.uploads.lock().unwrap();
        let session = uploads
            .get_mut(&id)
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "notFound", "upload not found"))?;
        if session.project != p {
            return Err(invalid_upload("upload project mismatch"));
        }
        let mut complete = true;
        if let Some(spec) = range.strip_prefix("bytes ") {
            let (span, total) = spec
                .split_once('/')
                .ok_or_else(|| invalid_upload("invalid Content-Range"))?;
            let (start, end) = span
                .split_once('-')
                .ok_or_else(|| invalid_upload("invalid Content-Range"))?;
            let start: usize = start
                .parse()
                .map_err(|_| invalid_upload("invalid Content-Range"))?;
            let end: usize = end
                .parse()
                .map_err(|_| invalid_upload("invalid Content-Range"))?;
            if start != session.data.len()
                || end.checked_sub(start).and_then(|n| n.checked_add(1)) != Some(body.len())
            {
                return Err(invalid_upload("unexpected upload range"));
            }
            if total != "*" {
                let total: usize = total
                    .parse()
                    .map_err(|_| invalid_upload("invalid Content-Range"))?;
                complete = end.checked_add(1) == Some(total);
            } else {
                complete = false;
            }
        }
        if session.data.len().saturating_add(body.len()) > 64 * 1024 * 1024 {
            return Err(invalid_upload("upload exceeds 64 MiB"));
        }
        session.data.extend_from_slice(&body);
        if !complete {
            let range = format!("bytes=0-{}", session.data.len().saturating_sub(1));
            return Ok((
                StatusCode::PERMANENT_REDIRECT,
                [(axum::http::header::RANGE, range)],
            )
                .into_response());
        }
        uploads.remove(&id).unwrap()
    };
    Ok(execute_job(a, p, session.job, Some(session.data))
        .await?
        .into_response())
}
