use super::*;

fn job_timeout(value: &Value) -> Result<Option<std::time::Duration>, ApiError> {
    if value.is_null() {
        return Ok(None);
    }
    let millis = value
        .as_u64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid jobTimeoutMs"))?;
    let duration = std::time::Duration::from_millis(millis);
    if millis > 48 * 60 * 60 * 1000 || tokio::time::Instant::now().checked_add(duration).is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid",
            "Invalid jobTimeoutMs",
        ));
    }
    Ok(Some(duration))
}

fn cache_key(project: &str, query: &Value, dry_run: bool) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    if dry_run
        || query["useQueryCache"] == false
        || query["createSession"] == true
        || query["connectionProperties"]
            .as_array()
            .is_some_and(|properties| !properties.is_empty())
        || !query["destinationTable"].is_null()
        || !bq_engine::cacheable_query(query["query"].as_str()?)
    {
        return None;
    }
    let mut query = query.as_object()?.clone();
    for field in [
        "requestId",
        "maxResults",
        "timeoutMs",
        "useQueryCache",
        "formatOptions",
        "queryResultsFormat",
        "arrowSerializationOptions",
    ] {
        query.remove(field);
    }
    let mut hash = Sha256::new();
    hash.update(project.as_bytes());
    hash.update([0]);
    hash.update(serde_json::to_vec(&query).ok()?);
    Some(hash.finalize().into())
}

impl JobStore {
    fn cached_query(
        &self,
        key: &[u8; 32],
    ) -> Option<(Value, Value, Vec<arrow_array::RecordBatch>)> {
        let job = self.cache.lock().ok()?.get(key)?.upgrade()?;
        let snapshot = job.anonymous.as_ref()?;
        let mut statistics = job.resource["statistics"].clone();
        statistics["query"]["cacheHit"] = json!(true);
        Some((job.result.clone(), statistics, snapshot.batches.clone()))
    }

    fn remember_query(&self, key: [u8; 32], job: &Arc<Job>) {
        if job.anonymous.is_none() {
            return;
        }
        let mut cache = self.cache.lock().unwrap();
        if cache.len() >= 1024 {
            cache.retain(|_, job| job.strong_count() > 0);
        }
        if cache.len() < 1024 {
            cache.insert(key, Arc::downgrade(job));
        }
    }
}

fn register_script_jobs(
    jobs: &mut JobState,
    project: &str,
    parent: &str,
    location: &str,
    events: Value,
) {
    for event in events.as_array().into_iter().flatten() {
        let id = new_job_id();
        let mut resource = json!({"kind":"bigquery#job", "jobReference":{"projectId":project,"jobId":id,"location":location}, "status":{"state":"DONE"}, "statistics":{"parentJobId":parent,"creationTime":event["startTime"],"startTime":event["startTime"],"endTime":event["endTime"],"query":{"statementType":event["statementType"]}}});
        if let Some(transaction) = event["transactionId"].as_str() {
            resource["statistics"]["transactionInfo"] = json!({"transactionId":transaction});
        }
        if let Some(sql) = event["query"].as_str() {
            resource["configuration"]["query"]["query"] = json!(sql);
        }
        if jobs
            .put(format!("{project}:{id}"), resource, Value::Null, vec![])
            .is_err()
        {
            tracing::warn!(
                operation = "script_child_job",
                "Unable to retain script child job"
            );
            break;
        }
    }
}

pub(super) async fn query(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let timeout = job_timeout(&v["jobTimeoutMs"])?;
    let wait = if v["timeoutMs"].is_null() {
        10_000
    } else {
        v["timeoutMs"]
            .as_u64()
            .filter(|n| *n <= u32::MAX as u64)
            .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid timeoutMs"))?
    }
    .min(200_000);
    if v["dryRun"] == true {
        return query_complete(a, p, v, new_job_id(), None).await;
    }
    let id = new_job_id();
    let key = format!("{p}:{id}");
    let location = if let Some(location) = v["location"].as_str() {
        location.to_owned()
    } else if let Some(sql) = v["query"].as_str() {
        let engine = a.engine.clone();
        let project = p.clone();
        let sql = sql.to_owned();
        let config = json!({"defaultDataset": v["defaultDataset"]});
        run(move || Ok(engine.infer_query_location(&project, &sql, &config)))
            .await?
            .unwrap_or_else(|| "US".into())
    } else {
        "US".into()
    };
    let reference = json!({"projectId":p,"jobId":id,"location":location});
    let control = Arc::new(bq_engine::QueryCancellation::default());
    {
        let mut jobs = a.jobs.state.lock().unwrap();
        jobs.put(
            key.clone(),
            json!({"jobReference":reference,"status":{"state":"RUNNING"},"statistics":{"creationTime":timestamp_millis()}}),
            Value::Null,
            vec![],
        )?;
        jobs.set_cancellation(&key, control.clone());
    }
    let timer = timeout.map(|duration| {
        let control = control.clone();
        tokio::spawn(async move {
            tokio::time::sleep(duration).await;
            control.cancel();
        })
    });
    let mut query_app = a.clone();
    query_app.engine = a.engine.with_cancellation(control.clone());
    let task = tokio::spawn(async move {
        let result = query_complete(query_app, p, v, id, Some(location)).await;
        if let Some(timer) = timer {
            timer.abort();
        }
        let result = if result.is_err() && control.is_cancelled() {
            Err(ApiError::new(
                StatusCode::from_u16(499).unwrap(),
                "stopped",
                "Job execution was cancelled",
            ))
        } else {
            result
        };
        if let Err(error) = &result {
            let detail = json!({"reason":error.reason,"message":error.message});
            let mut jobs = a.jobs.state.lock().unwrap();
            if let Some(existing) = jobs.entries.get(&key) {
                let mut resource = existing.resource.clone();
                resource["status"] = json!({"state":"DONE","errorResult":detail,"errors":[detail]});
                let _ = jobs.put(key, resource, Value::Null, vec![]);
            }
        }
        result
    });
    match tokio::time::timeout(std::time::Duration::from_millis(wait), task).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internalError",
            "Internal error",
        )),
        Err(_) => Ok(Json(
            json!({"kind":"bigquery#queryResponse","jobComplete":false,"jobReference":reference}),
        )),
    }
}

async fn query_complete(
    a: App,
    p: String,
    v: Value,
    id: String,
    known_location: Option<String>,
) -> Result<Json<Value>, ApiError> {
    let start_time = timestamp_millis();
    let limit = v["maxResults"].as_u64().map(|n| n as usize);
    let use_int64 = v["formatOptions"]["useInt64Timestamp"]
        .as_bool()
        .unwrap_or(false);
    let googlesql_results = a.googlesql_results;
    let jobs = a.jobs.clone();
    let engine = a.engine.clone();
    let dry_run = v["dryRun"].as_bool().unwrap_or(false);
    let query_cache = a.jobs.clone();
    let cache_id = cache_key(&p, &v, dry_run);
    let (out, batches, query_config, project, mut stats, location) = run(move || {
        let (out, mut stats, batches) =
            if let Some(cached) = cache_id.as_ref().and_then(|key| a.jobs.cached_query(key)) {
                cached
            } else {
                execute_session_query(
                    &a.engine,
                    &a.exports,
                    &p,
                    &v,
                    dry_run,
                    false,
                    a.googlesql_results,
                )?
            };
        if cache_id.is_some() && stats["query"]["cacheHit"].is_null() {
            stats["query"]["cacheHit"] = json!(false);
        }
        let location = known_location
            .or_else(|| {
                v["location"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| a.engine.infer_query_location(&p, v["query"].as_str()?, &v))
            })
            .unwrap_or_else(|| "US".into());
        Ok((out, batches, v, p, stats, location))
    })
    .await?;
    if dry_run {
        let mut result = json!({"kind":"bigquery#queryResponse","jobComplete":true,
            "totalBytesProcessed":stats["query"]["totalBytesProcessed"],
            "statementType":stats["query"]["statementType"]});
        if stats["query"]["statementType"] == "SELECT" {
            result["jobReference"] =
                json!({"projectId":project,"jobId":new_job_id(),"location":location});
            result["schema"] = stats["query"]["schema"].clone();
        }
        return Ok(Json(result));
    }
    let reference = json!({"projectId":project,"jobId":id,"location":location});
    let children = stats
        .as_object_mut()
        .and_then(|stats| stats.remove("__scriptJobs"))
        .unwrap_or(Value::Null);
    record_times(&mut stats, start_time);
    let mut resource =
        json!({"kind":"bigquery#job", "jobReference":reference, "status":{"state":"DONE"}});
    resource["configuration"]["query"] = query_config;
    if resource["configuration"]["query"]["priority"].is_null() {
        resource["configuration"]["query"]["priority"] = json!("INTERACTIVE");
    }
    resource["statistics"] = stats;
    if !batches.is_empty() {
        resource["configuration"]["query"]["destinationTable"] =
            anonymous_destination(&project, &id);
    }
    let created_session = (resource["configuration"]["query"]["createSession"] == true)
        .then(|| {
            resource["statistics"]["sessionInfo"]["sessionId"]
                .as_str()
                .map(str::to_owned)
        })
        .flatten();
    let key = format!("{project}:{id}");
    let job = {
        let mut jobs = jobs.state.lock().unwrap();
        register_script_jobs(&mut jobs, &project, &id, &location, children);
        if let Err(error) = jobs.put(key.clone(), resource, out, batches) {
            if let Some(id) = &created_session {
                engine.delete_session(&project, id)?;
            }
            return Err(error);
        }
        if let Err(error) = register_anonymous(&engine, &jobs.entries[&key]) {
            if let Some(id) = &created_session {
                engine.delete_session(&project, id)?;
            }
            return Err(error);
        }
        jobs.entries[&key].clone()
    };
    if let Some(cache_id) = cache_id {
        query_cache.remember_query(cache_id, &job);
    }
    let arrow = job.resource["configuration"]["query"]["queryResultsFormat"] == "ARROW";
    let mut out = if arrow {
        if let Some(snapshot) = &job.anonymous {
            if let Some(batch) = snapshot.batches.first() {
                use base64::{Engine as _, engine::general_purpose::STANDARD};
                let count = batch.num_rows().min(limit.unwrap_or(100).min(10000));
                let batch = bq_engine::external_arrow_batch_with_precision(&batch.slice(0, count), job.resource["configuration"]["query"]["arrowSerializationOptions"]["picosTimestampPrecision"] == "TIMESTAMP_PRECISION_PICOS")?;
                let mut out = json!({"schema":snapshot.schema,"totalRows":snapshot.total_rows.to_string(),"jobComplete":true});
                out["arrowSchema"] =
                    json!({"serializedSchema":STANDARD.encode(bq_engine::ipc::schema(&batch)?)});
                out["arrowRecordBatch"] = json!({"serializedRecordBatch":STANDARD.encode(bq_engine::ipc::batch(&batch, None)?),"rowCount":count.to_string()});
                if count < snapshot.total_rows {
                    out["pageToken"] = json!(count.to_string());
                }
                Some(out)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    }.map_or_else(|| paged_result(&job, &Params { max_results: limit, timestamp_output_format: job.resource["configuration"]["query"]["formatOptions"]["timestampOutputFormat"].as_str().map(str::to_owned), ..Default::default() }, googlesql_results), Ok)?;
    if use_int64 && !arrow {
        use_int64_timestamps(&mut out);
    }
    out["location"] = reference["location"].clone();
    out["queryId"] = json!(id);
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
fn normalize_parameter_values(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(value @ Value::Number(_)) = object.get_mut("value") {
                *value = Value::String(value.to_string());
            }
            for value in object.values_mut() {
                normalize_parameter_values(value);
            }
        }
        Value::Array(values) => values.iter_mut().for_each(normalize_parameter_values),
        _ => {}
    }
}

fn timestamp_millis() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
}
fn new_job_id() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "job_{}_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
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
fn find_job<'a>(
    jobs: &'a JobState,
    project: &str,
    id: &str,
    q: &Params,
) -> Result<&'a Arc<Job>, ApiError> {
    jobs.entries
        .get(&format!("{project}:{id}"))
        .filter(|job| {
            q.location.as_deref().is_none_or(|location| {
                job.resource["jobReference"]["location"]
                    .as_str()
                    .is_some_and(|v| v.eq_ignore_ascii_case(location))
            })
        })
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "notFound",
                format!("Not found: Job {project}:{id}"),
            )
        })
}
pub(super) async fn get_job(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let jobs = a.jobs.state.lock().unwrap();
    Ok(Json(find_job(&jobs, &p, &id, &q)?.resource.clone()))
}
pub(super) fn paged_result(
    job: &Job,
    q: &Params,
    googlesql_results: bool,
) -> Result<Value, ApiError> {
    if let Some(snapshot) = &job.anonymous {
        return snapshot_page(snapshot, q, 100, googlesql_results);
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
    googlesql_results: bool,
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
            rows.extend(
                ResultEncoder {
                    picoseconds: q.timestamp_output_format.as_deref() == Some("ISO8601_STRING"),
                    googlesql_results,
                }
                .encode_rows(&batch_rows, &schema),
            );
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
    let v = find_job(&a.jobs.state.lock().unwrap(), &p, &id, &q)?.clone();
    if v.result.is_null() {
        let mut result = json!({"jobComplete":v.resource["status"]["state"] == "DONE", "jobReference":v.resource["jobReference"]});
        if let Some(errors) = v.resource["status"].get("errors") {
            result["errors"] = errors.clone();
        }
        return Ok(Json(result));
    }
    let mut result = paged_result(&v, &q, a.googlesql_results)?;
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
    tokio::spawn(execute_job(a, p, v, None))
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internalError",
                "Internal error",
            )
        })?
}

fn statement_type(sql: &str) -> &'static str {
    let (keyword, rest) = googlesql::split_keyword(sql);
    match keyword.to_ascii_uppercase().as_str() {
        "SELECT" | "WITH" => "SELECT",
        "INSERT" => "INSERT",
        "UPDATE" => "UPDATE",
        "DELETE" => "DELETE",
        "MERGE" => "MERGE",
        "CREATE" | "DROP" => match (
            keyword.eq_ignore_ascii_case("CREATE"),
            googlesql::first_keyword(rest).to_ascii_uppercase().as_str(),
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

fn validate_dataset_location(
    engine: &bq_engine::Engine,
    project: &str,
    dataset: &str,
    location: &str,
) -> bq_engine::Result<()> {
    if engine.get_dataset(project, dataset)?["location"]
        .as_str()
        .is_some_and(|actual| !actual.eq_ignore_ascii_case(location))
    {
        return Err(bq_engine::Error::NotFound(format!(
            "Dataset not found in location {location}"
        )));
    }
    Ok(())
}

fn execute_session_query(
    engine: &bq_engine::Engine,
    exports: &bq_export::Destinations,
    project: &str,
    q: &Value,
    dry_run: bool,
    write_destination: bool,
    googlesql_results: bool,
) -> bq_engine::Result<(Value, Value, Vec<arrow_array::RecordBatch>)> {
    if q.get("__sessionId").is_some() {
        return Err(bq_engine::Error::Invalid(
            "invalid query configuration".into(),
        ));
    }
    let supplied: Vec<_> = q["connectionProperties"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|property| property["key"] == "session_id")
        .map(|property| {
            property["value"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| bq_engine::Error::Invalid("invalid session ID".into()))
        })
        .collect::<bq_engine::Result<_>>()?;
    if supplied.len() > 1 {
        return Err(bq_engine::Error::Invalid("duplicate session ID".into()));
    }
    let create = q["createSession"] == true;
    if create && (dry_run || !supplied.is_empty()) {
        return Err(bq_engine::Error::Invalid(
            "invalid session configuration".into(),
        ));
    }
    let id = if create {
        Some(new_job_id())
    } else {
        supplied.first().map(|id| (*id).to_owned())
    };
    if create {
        engine.create_session(project, id.as_deref().unwrap())?;
    } else if let Some(id) = &id {
        engine.validate_session(project, id)?;
    } else {
        return execute_query(
            engine,
            exports,
            project,
            q,
            dry_run,
            write_destination,
            googlesql_results,
        );
    }
    let mut config = q.clone();
    if let Some(id) = &id {
        config["__sessionId"] = json!(id);
    }
    let result = execute_query(
        engine,
        exports,
        project,
        &config,
        dry_run,
        write_destination,
        googlesql_results,
    );
    if result.is_err() && create {
        engine.delete_session(project, id.as_deref().unwrap())?;
    }
    result.map(|(out, mut stats, batches)| {
        if let Some(id) = id {
            stats["sessionInfo"] = json!({"sessionId":id});
        }
        (out, stats, batches)
    })
}

fn execute_query(
    engine: &bq_engine::Engine,
    exports: &bq_export::Destinations,
    project: &str,
    q: &Value,
    dry_run: bool,
    write_destination: bool,
    googlesql_results: bool,
) -> bq_engine::Result<(Value, Value, Vec<arrow_array::RecordBatch>)> {
    fn adapter_parameter(typ: &Value, depth: usize) -> bool {
        if depth > 32 {
            return false;
        }
        typ["type"]
            .as_str()
            .is_some_and(|t| t.eq_ignore_ascii_case("UINT64") || t.eq_ignore_ascii_case("FLOAT32"))
            || typ
                .get("arrayType")
                .is_some_and(|child| adapter_parameter(child, depth + 1))
            || typ["structTypes"].as_array().is_some_and(|fields| {
                fields
                    .iter()
                    .any(|field| adapter_parameter(&field["type"], depth + 1))
            })
    }
    if !googlesql_results
        && q["queryParameters"].as_array().is_some_and(|params| {
            params
                .iter()
                .any(|param| adapter_parameter(&param["parameterType"], 0))
        })
    {
        return Err(bq_engine::Error::InvalidQuery(
            "unsupported parameter type".into(),
        ));
    }
    let sql = q["query"]
        .as_str()
        .ok_or_else(|| bq_engine::Error::Invalid("query required".into()))?;
    if let Some(location) = q["location"].as_str() {
        engine.validate_query_location(project, sql, q, location)?;
    }
    let statement_type =
        bq_engine::script_statement_type(sql).unwrap_or_else(|| statement_type(sql));
    if dry_run {
        engine.validate_query(project, sql, q)?;
        let (schema, bytes) = if statement_type == "SELECT" {
            engine.describe_query(project, sql, q)?
        } else {
            (Value::Null, 0)
        };
        return Ok((
            json!({"jobComplete":true}),
            json!({"query":{"totalBytesProcessed":bytes.to_string(),"statementType":statement_type,"schema":schema}}),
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
        let timing = (q["useQueryCache"] == false).then(|| {
            let start = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            (start, std::time::Instant::now())
        });
        let mut consume = |batch| {
            if !googlesql_results {
                crate::result_arrays::validate(&batch)?;
            }
            bytes = bytes.saturating_add(batch.get_array_memory_size());
            if bytes > 64 * 1024 * 1024 {
                return Err(bq_engine::Error::Invalid("Response too large".into()));
            }
            batches.push(batch);
            Ok(())
        };
        let plan = if let Some((start, elapsed)) = timing {
            engine.stream_with_plan(project, sql, q, start, elapsed, &mut consume)?
        } else {
            engine.stream(project, sql, q, &mut consume)?;
            None
        };
        let schema = batches
            .first()
            .map(|b| bq_engine::schema_from_arrow(&b.schema()))
            .unwrap_or_else(|| json!({"fields":[]}));
        let total: usize = batches.iter().map(|b| b.num_rows()).sum();
        let mut stats = json!({"query":{"totalBytesProcessed":"0","statementType":statement_type}});
        if let Some(plan) = plan {
            stats["query"]["totalBytesProcessed"] = plan["bytes"].clone();
            stats["query"]["totalBytesBilled"] = plan["bytes"].clone();
            stats["query"]["totalSlotMs"] = plan["elapsedMs"].clone();
            stats["query"]["queryPlan"] = plan["queryPlan"].clone();
        }
        return Ok((
            json!({"schema":schema,"totalRows":total.to_string(),"jobComplete":true}),
            stats,
            batches,
        ));
    }
    let mut result = engine.query(project, sql, q)?;
    if !googlesql_results {
        crate::result_arrays::validate_rows(&result.schema, &result.rows)?;
    }
    let script_jobs = std::mem::take(&mut result.script_jobs);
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
    if !script_jobs.is_empty() {
        stats["__scriptJobs"] = Value::Array(script_jobs);
    }
    if let Some(count) = result.dml_affected_rows {
        stats["query"]["numDmlAffectedRows"] = json!(count.to_string());
        if matches!(statement_type, "INSERT" | "UPDATE" | "DELETE") {
            stats["query"]["dmlStats"] = json!({
                "insertedRowCount": if statement_type == "INSERT" { count } else { 0 }.to_string(),
                "updatedRowCount": if statement_type == "UPDATE" { count } else { 0 }.to_string(),
                "deletedRowCount": if statement_type == "DELETE" { count } else { 0 }.to_string(),
            });
        }
    }
    Ok((
        ResultEncoder {
            picoseconds: false,
            googlesql_results,
        }
        .result_json(result),
        stats,
        vec![],
    ))
}

pub(super) async fn execute_job(
    a: App,
    p: String,
    v: Value,
    upload: Option<Vec<u8>>,
) -> Result<Json<Value>, ApiError> {
    let timeout = job_timeout(&v["configuration"]["jobTimeoutMs"])?;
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
    let dry_run = v["configuration"]["dryRun"].as_bool().unwrap_or(false);
    if dry_run && !v["configuration"]["query"].is_object() {
        return Err(invalid_upload("dryRun requires a query job"));
    }
    let reference = &v["jobReference"];
    if (!reference.is_null() && !reference.is_object())
        || reference
            .get("projectId")
            .is_some_and(|project| project != &p)
    {
        return Err(invalid_upload("Invalid job reference for project"));
    }
    let id = match reference.get("jobId") {
        None => new_job_id(),
        Some(Value::String(id))
            if (1..=1024).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) =>
        {
            id.clone()
        }
        _ => return Err(invalid_upload("Invalid job ID")),
    };
    let location = if let Some(location) = reference["location"].as_str() {
        location.to_owned()
    } else if let Some(sql) = v["configuration"]["query"]["query"].as_str() {
        let engine = a.engine.clone();
        let project = p.clone();
        let sql = sql.to_owned();
        let config = v["configuration"]["query"].clone();
        run(move || Ok(engine.infer_query_location(&project, &sql, &config)))
            .await?
            .unwrap_or_else(|| "US".into())
    } else {
        let table = v["configuration"]["load"]["destinationTable"]
            .as_object()
            .map(|_| &v["configuration"]["load"]["destinationTable"])
            .or_else(|| {
                v["configuration"]["copy"]["destinationTable"]
                    .as_object()
                    .map(|_| &v["configuration"]["copy"]["destinationTable"])
            })
            .or_else(|| {
                v["configuration"]["extract"]["sourceTable"]
                    .as_object()
                    .map(|_| &v["configuration"]["extract"]["sourceTable"])
            });
        if let Some(dataset) = table.and_then(|table| table["datasetId"].as_str()) {
            let dataset = dataset.to_owned();
            let project = table
                .and_then(|table| table["projectId"].as_str())
                .unwrap_or(&p)
                .to_owned();
            let engine = a.engine.clone();
            run(move || {
                Ok(engine
                    .get_dataset(&project, &dataset)
                    .ok()
                    .and_then(|dataset| dataset["location"].as_str().map(str::to_owned)))
            })
            .await?
            .unwrap_or_else(|| "US".into())
        } else {
            "US".into()
        }
    };
    let job_location = location.clone();
    let reference = json!({"projectId":p,"jobId":id,"location":location});
    let key = format!("{p}:{id}");
    let start_time = timestamp_millis();
    let control = Arc::new(bq_engine::QueryCancellation::default());
    if !dry_run {
        let mut jobs = a.jobs.state.lock().unwrap();
        if jobs.entries.contains_key(&key) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "duplicate",
                "Job already exists",
            ));
        }
        jobs.put(
            key.clone(),
            json!({"jobReference":reference,"status":{"state":"RUNNING"},"statistics":{"creationTime":start_time}}),
            Value::Null,
            vec![],
        )?;
        if kinds[0] == "query" {
            jobs.set_cancellation(&key, control.clone());
        }
    }
    let timer = timeout.filter(|_| kinds[0] == "query").map(|duration| {
        let control = control.clone();
        tokio::spawn(async move {
            tokio::time::sleep(duration).await;
            control.cancel();
        })
    });
    let mut config = v["configuration"].clone();
    let cache_id = cache_key(&p, &config["query"], dry_run);
    let query_cache = a.jobs.clone();
    let cache_lookup = query_cache.clone();
    if let Some(query) = config.get_mut("query") {
        query["location"] = reference["location"].clone();
    }
    let engine = a.engine.with_cancellation(control.clone());
    let registry_engine = a.engine.clone();
    let exports = a.exports.clone();
    let googlesql_results = a.googlesql_results;
    let project = p.clone();
    let result = run(move || {
        if let Some(extract) = config.get("extract") {
            let table = &extract["sourceTable"];
            if let Some(dataset) = table["datasetId"].as_str() {
                let source_project = table["projectId"].as_str().unwrap_or(&project);
                validate_dataset_location(&engine, source_project, dataset, &job_location)?;
            }
            let count = exports.extract(&engine, &project, extract)?;
            Ok((
                json!({"jobComplete":true}),
                json!({"extract":{"destinationUriFileCounts":[count.to_string()]}}),
                vec![],
            ))
        } else if let Some(load_config) = config.get("load") {
            let table = &load_config["destinationTable"];
            if let Some(dataset) = table["datasetId"].as_str() {
                let destination_project = table["projectId"].as_str().unwrap_or(&project);
                validate_dataset_location(&engine, destination_project, dataset, &job_location)?;
            }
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
            for &(source_project, dataset, _) in &sources {
                validate_dataset_location(&engine, source_project, dataset, &job_location)?;
            }
            validate_dataset_location(&engine, dp, dd, &job_location)?;
            engine.copy_job_tables(&sources, (dp, dd, dt), copy)?;
            Ok((json!({"jobComplete":true}), json!({"copy":{}}), vec![]))
        } else {
            if let Some(cached) = cache_id
                .as_ref()
                .and_then(|key| cache_lookup.cached_query(key))
            {
                Ok(cached)
            } else {
                let (result, mut stats, batches) = execute_session_query(
                    &engine,
                    &exports,
                    &project,
                    &config["query"],
                    dry_run,
                    true,
                    googlesql_results,
                )?;
                if cache_id.is_some() {
                    stats["query"]["cacheHit"] = json!(false);
                }
                Ok((result, stats, batches))
            }
        }
    })
    .await;
    if let Some(timer) = timer {
        timer.abort();
    }
    let result = if result.is_err() && control.is_cancelled() {
        Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "stopped",
            "Job execution was cancelled",
        ))
    } else {
        result
    };
    let (result, mut statistics, batches, error) = match result {
        Ok((value, stats, batches)) => (value, stats, batches, None),
        Err(error) if dry_run => return Err(error),
        Err(error) => {
            let mut detail = json!({"reason":error.reason,"message":error.message});
            if let Some(location) = error.location {
                detail["location"] = json!(location);
            }
            (json!({"jobComplete":true}), json!({}), vec![], Some(detail))
        }
    };
    let children = statistics
        .as_object_mut()
        .and_then(|statistics| statistics.remove("__scriptJobs"))
        .unwrap_or(Value::Null);
    let mut job = v;
    if job["configuration"]["query"].is_object()
        && job["configuration"]["query"]["priority"].is_null()
    {
        job["configuration"]["query"]["priority"] = json!("INTERACTIVE");
    }
    normalize_parameter_values(&mut job["configuration"]["query"]["queryParameters"]);
    job["kind"] = json!("bigquery#job");
    job["jobReference"] = reference;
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

    if dry_run {
        return Ok(Json(job));
    }
    let mut jobs = a.jobs.state.lock().unwrap();
    register_script_jobs(&mut jobs, &p, &id, &location, children);
    let created_session = (job["configuration"]["query"]["createSession"] == true)
        .then(|| {
            job["statistics"]["sessionInfo"]["sessionId"]
                .as_str()
                .map(str::to_owned)
        })
        .flatten();
    if let Err(error) = jobs.put(key.clone(), job.clone(), result, batches) {
        if let Some(id) = &created_session {
            registry_engine.delete_session(&p, id)?;
        }
        job["status"]["errorResult"] = json!({"reason":error.reason,"message":error.message});
        job["status"]["errors"] = json!([job["status"]["errorResult"].clone()]);
        jobs.put(key, job.clone(), Value::Null, vec![])?;
    } else {
        if let Err(error) = register_anonymous(&registry_engine, &jobs.entries[&key]) {
            if let Some(id) = &created_session {
                registry_engine.delete_session(&p, id)?;
            }
            return Err(error);
        }
        if let Some(cache_id) = cache_id {
            query_cache.remember_query(cache_id, &jobs.entries[&key]);
        }
    }
    Ok(Json(job))
}

pub(super) async fn list_jobs(
    State(a): State<App>,
    Path(p): Path<String>,
    Query(params): Query<Vec<(String, String)>>,
) -> Result<Json<Value>, ApiError> {
    let invalid = || {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid",
            "Invalid job list parameter",
        )
    };
    let mut page_token = None;
    let mut max_results = 100usize;
    let mut min_time = None;
    let mut max_time = None;
    let mut parent = None;
    let mut states = Vec::new();
    let mut projection = "full";
    for (key, value) in &params {
        match key.as_str() {
            "pageToken" => page_token = Some(value.parse::<usize>().map_err(|_| invalid())?),
            "maxResults" => max_results = value.parse::<usize>().map_err(|_| invalid())?,
            "minCreationTime" => min_time = Some(value.parse::<u64>().map_err(|_| invalid())?),
            "maxCreationTime" => max_time = Some(value.parse::<u64>().map_err(|_| invalid())?),
            "parentJobId" => parent = Some(value.as_str()),
            "stateFilter" if ["done", "pending", "running"].contains(&value.as_str()) => {
                states.push(value.as_str())
            }
            "stateFilter" => return Err(invalid()),
            "projection" if ["full", "minimal"].contains(&value.as_str()) => projection = value,
            "projection" => return Err(invalid()),
            "allUsers" if value != "true" && value != "false" => return Err(invalid()),
            _ => {}
        }
    }
    let jobs = a.jobs.state.lock().unwrap();
    let mut values = jobs
        .entries
        .values()
        .filter_map(|job| {
            let resource = &job.resource;
            let time = resource["statistics"]["creationTime"]
                .as_str()?
                .parse::<u64>()
                .ok()?;
            let state = resource["status"]["state"].as_str()?;
            (resource["jobReference"]["projectId"] == p
                && resource["statistics"]["parentJobId"].as_str() == parent
                && min_time.is_none_or(|min| time >= min)
                && max_time.is_none_or(|max| time <= max)
                && (states.is_empty() || states.iter().any(|s| state.eq_ignore_ascii_case(s))))
            .then(|| (time, job.clone()))
        })
        .collect::<Vec<_>>();
    drop(jobs);
    values.sort_unstable_by_key(|(time, job)| std::cmp::Reverse((*time, job.sequence)));
    let start = page_token.unwrap_or(0);
    if start > values.len() {
        return Err(invalid());
    }
    let end = start
        .saturating_add(max_results.clamp(1, 10000))
        .min(values.len());
    let next = (end < values.len()).then(|| end.to_string());
    let values = values[start..end]
        .iter()
        .map(|(_, job)| {
            let mut resource = job.resource.clone();
            resource["state"] = resource["status"]["state"].clone();
            if let Some(error) = resource["status"].get("errorResult") {
                resource["errorResult"] = error.clone();
            }
            if projection == "minimal" {
                resource.as_object_mut().unwrap().remove("configuration");
            }
            resource
        })
        .collect::<Vec<_>>();
    Ok(Json(
        json!({"kind":"bigquery#jobList","jobs":values,"nextPageToken":next}),
    ))
}
pub(super) async fn cancel_job(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let jobs = a.jobs.state.lock().unwrap();
    let job = find_job(&jobs, &p, &id, &q)?;
    if job.resource["status"]["state"] != "DONE" {
        if let Some(control) = &job.cancellation {
            control.cancel();
        } else {
            return Err(ApiError::new(
                StatusCode::NOT_IMPLEMENTED,
                "notImplemented",
                "cancelling this job is not supported",
            ));
        }
    }
    Ok(Json(
        json!({"kind":"bigquery#jobCancelResponse","job":job.resource}),
    ))
}
pub(super) async fn delete_job(
    State(a): State<App>,
    Path((p, id)): Path<(String, String)>,
    Query(q): Query<Params>,
) -> Result<StatusCode, ApiError> {
    let mut jobs = a.jobs.state.lock().unwrap();
    if find_job(&jobs, &p, &id, &q)?.resource["status"]["state"] != "DONE" {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid",
            "Cannot delete a running job",
        ));
    }
    jobs.remove(&format!("{p}:{id}"));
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
    use tracing::Instrument;
    let result = tokio::spawn(
        async move {
            let mut finalizer = Finalizer {
                uploads: worker_app.uploads.clone(),
                id,
                done: false,
            };
            let outcome = execute_job(worker_app, p, job, Some(data))
                .await
                .map(|Json(value)| value);
            finalizer.finish(outcome)
        }
        .in_current_span(),
    )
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
