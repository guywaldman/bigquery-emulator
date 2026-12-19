use super::{ApiError, App, Params, page, run};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde_json::{Value, json};

pub(super) async fn datasets(
    State(a): State<App>,
    Path(p): Path<String>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let mut v = run(move || a.engine.list_datasets(&p)).await?;
    let show_all = match q.all.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None | Some("false") => false,
        Some("true") => true,
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid",
                "invalid all parameter",
            ));
        }
    };
    if !show_all {
        v.retain(|item| {
            !item["datasetReference"]["datasetId"]
                .as_str()
                .unwrap_or("")
                .starts_with('_')
        });
    }
    if let Some(filter) = &q.filter {
        for term in filter.split_whitespace() {
            let (key, value) = term
                .strip_prefix("labels.")
                .and_then(|s| s.split_once(':'))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid",
                        "invalid dataset label filter",
                    )
                })?;
            v.retain(|item| {
                item["labels"]
                    .get(key)
                    .is_some_and(|label| value == "*" || label.as_str() == Some(value))
            });
        }
    }
    let (v, next) = page(&v, &q);
    Ok(Json(
        json!({"kind":"bigquery#datasetList", "datasets":v, "nextPageToken":next}),
    ))
}
pub(super) async fn service_account(Path(p): Path<String>) -> Json<Value> {
    Json(
        json!({"kind":"bigquery#getServiceAccountResponse", "email":format!("bigquery-{p}@emulator.invalid")}),
    )
}
pub(super) async fn create_dataset(
    State(a): State<App>,
    Path(p): Path<String>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.create_dataset(&p, v)).await?))
}
pub(super) async fn dataset(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.get_dataset(&p, &d)).await?))
}
pub(super) async fn delete_dataset(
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
pub(super) async fn tables(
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
pub(super) async fn create_table(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Json(mut v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || {
            external_schema(&a.exports, &mut v, false)?;
            a.engine.create_table(&p, &d, v)
        })
        .await?,
    ))
}

fn external_schema(
    exports: &bq_export::Destinations,
    table: &mut Value,
    autodetect: bool,
) -> bq_engine::Result<()> {
    let external = &table["externalDataConfiguration"];
    if external.is_null() {
        return Ok(());
    }
    bq_engine::validate_external_config(external)?;
    if !autodetect
        && external["schema"]["fields"]
            .as_array()
            .is_some_and(|fields| !fields.is_empty())
    {
        table["schema"] = external["schema"].clone();
        return Ok(());
    }
    if !autodetect
        && table["schema"]["fields"]
            .as_array()
            .is_some_and(|fields| !fields.is_empty())
    {
        return Ok(());
    }
    let uri = external["referenceFileSchemaUri"]
        .as_str()
        .or_else(|| {
            let uris = external["sourceUris"].as_array()?;
            if uris.len() != 1 {
                return None;
            }
            uris[0].as_str().filter(|uri| !uri.contains('*'))
        })
        .ok_or_else(|| {
            bq_engine::Error::Invalid("reference schema URI required for autodetection".into())
        })?;
    let format = external["sourceFormat"]
        .as_str()
        .ok_or_else(|| bq_engine::Error::Invalid("external source format required".into()))?;
    table["schema"] = super::load::reference_schema(exports, uri, format)?;
    Ok(())
}
pub(super) async fn table(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || {
            if let Some(snapshot) = a.engine.anonymous(&p, &d, &t)? {
                return Ok(json!({"kind":"bigquery#table", "id":format!("{p}:{d}.{t}"), "type":"TABLE", "tableReference":{"projectId":p,"datasetId":d,"tableId":t}, "schema":snapshot.schema, "numRows":snapshot.total_rows.to_string()}));
            }
            let mut table = a.engine.get_table(&p, &d, &t)?;
            if table["type"] == "TABLE" && !t.ends_with("$__PARTITIONS_SUMMARY__") {
                table["numRows"] = json!(a.engine.table_row_count(&p, &d, &t)?.to_string());
            }
            Ok(table)
        })
        .await?,
    ))
}
pub(super) async fn delete_table(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    run(move || a.engine.delete_table(&p, &d, &t)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn projects(
    State(a): State<App>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let projects = run(move || a.engine.list_projects()).await?;
    let (projects, next) = page(&projects, &q);
    Ok(Json(
        json!({"kind":"bigquery#projectList","projects":projects,"nextPageToken":next,"totalItems":projects.len()}),
    ))
}
pub(super) async fn update_dataset(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let expected = headers
        .get(axum::http::header::IF_MATCH)
        .map(|v| v.to_str().map(str::to_owned))
        .transpose()
        .map_err(|_| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid",
                "Invalid If-Match header",
            )
        })?;
    Ok(Json(
        run(move || {
            a.engine.update_dataset_conditional(
                &p,
                &d,
                v,
                method == axum::http::Method::PUT,
                expected.as_deref(),
            )
        })
        .await?,
    ))
}
pub(super) async fn update_table(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
    Query(q): Query<Params>,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    Json(mut v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let expected = headers
        .get(axum::http::header::IF_MATCH)
        .map(|v| v.to_str().map(str::to_owned))
        .transpose()
        .map_err(|_| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid",
                "Invalid If-Match header",
            )
        })?;
    Ok(Json(
        run(move || {
            if method == axum::http::Method::PATCH && v["externalDataConfiguration"].is_object() {
                let current = a.engine.get_table(&p, &d, &t)?;
                if let (Some(existing), Some(patch)) = (
                    current["externalDataConfiguration"].as_object(),
                    v["externalDataConfiguration"].as_object(),
                ) {
                    let mut merged = existing.clone();
                    for (key, value) in patch {
                        if value.is_null() {
                            merged.remove(key);
                        } else {
                            merged.insert(key.clone(), value.clone());
                        }
                    }
                    v["externalDataConfiguration"] = Value::Object(merged);
                }
            }
            external_schema(&a.exports, &mut v, q.autodetect_schema)?;
            a.engine.update_table_conditional(
                &p,
                &d,
                &t,
                v,
                method == axum::http::Method::PUT,
                expected.as_deref(),
            )
        })
        .await?,
    ))
}

pub(super) async fn routines(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let routines = run(move || a.engine.list_routines(&p, &d)).await?;
    let (routines, next) = page(&routines, &q);
    Ok(Json(json!({"routines":routines,"nextPageToken":next})))
}
#[cfg(feature = "js")]
fn routine_libraries(app: &App, value: &Value) -> bq_engine::Result<String> {
    use std::io::Read;
    if value["language"].as_str() != Some("JAVASCRIPT") || value["importedLibraries"].is_null() {
        return Ok(String::new());
    }
    let libraries = value["importedLibraries"]
        .as_array()
        .ok_or_else(|| bq_engine::Error::Invalid("Invalid JavaScript libraries".into()))?;
    if libraries.len() > 16 {
        return Err(bq_engine::Error::Invalid(
            "Too many JavaScript libraries".into(),
        ));
    }
    let mut source = Vec::new();
    for library in libraries {
        let uri = library
            .as_str()
            .ok_or_else(|| bq_engine::Error::Invalid("Invalid JavaScript library URI".into()))?;
        let reader = app.exports.open_source(uri)?;
        reader
            .take(16 * 1024 + 1)
            .read_to_end(&mut source)
            .map_err(|_| bq_engine::Error::Invalid("Unable to read JavaScript library".into()))?;
        if source.len() > 16 * 1024 {
            return Err(bq_engine::Error::Invalid(
                "JavaScript libraries exceed size limit".into(),
            ));
        }
        source.push(b'\n');
    }
    String::from_utf8(source)
        .map_err(|_| bq_engine::Error::Invalid("Invalid JavaScript library encoding".into()))
}

pub(super) async fn create_routine(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || {
            #[cfg(feature = "js")]
            {
                let libraries = routine_libraries(&a, &v)?;
                a.engine
                    .create_routine_with_libraries(&p, &d, v, &libraries)
            }
            #[cfg(not(feature = "js"))]
            a.engine.create_routine(&p, &d, v)
        })
        .await?,
    ))
}
pub(super) async fn routine(
    State(a): State<App>,
    Path((p, d, r)): Path<(String, String, String)>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.get_routine(&p, &d, &r)).await?))
}
pub(super) async fn update_routine(
    State(a): State<App>,
    Path((p, d, r)): Path<(String, String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || {
            #[cfg(feature = "js")]
            {
                let libraries = routine_libraries(&a, &v)?;
                a.engine
                    .update_routine_with_libraries(&p, &d, &r, v, &libraries)
            }
            #[cfg(not(feature = "js"))]
            a.engine.update_routine(&p, &d, &r, v)
        })
        .await?,
    ))
}
pub(super) async fn delete_routine(
    State(a): State<App>,
    Path((p, d, r)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    run(move || a.engine.delete_routine(&p, &d, &r)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn iam(
    a: App,
    p: String,
    d: String,
    resource: String,
    body: Value,
    routine: bool,
) -> Result<Json<Value>, ApiError> {
    if let Some(name) = resource.strip_suffix(":testIamPermissions") {
        let permissions = body
            .get("permissions")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                ApiError::new(StatusCode::BAD_REQUEST, "invalid", "missing permissions")
            })?;
        // Some official SDK versions wrap the repeated field in one extra array.
        let permissions = match permissions.as_slice() {
            [Value::Array(inner)] if !inner.is_empty() => inner,
            _ => permissions,
        };
        if permissions
            .iter()
            .any(|v| v.as_str().is_none_or(|s| s.is_empty() || s.contains('*')))
        {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid",
                "invalid permissions",
            ));
        }
        let permissions = permissions.clone();
        let name = name.to_owned();
        let exists = run(move || {
            let result = if routine {
                a.engine.get_routine(&p, &d, &name)
            } else {
                a.engine.get_table(&p, &d, &name)
            };
            match result {
                Ok(_) => Ok(true),
                Err(bq_engine::Error::NotFound(_)) => Ok(false),
                Err(e) => Err(e),
            }
        })
        .await?;
        return Ok(Json(
            json!({"permissions": if exists { permissions } else { vec![] }}),
        ));
    }
    let (name, set) = if let Some(name) = resource.strip_suffix(":getIamPolicy") {
        (name.to_owned(), false)
    } else if let Some(name) = resource.strip_suffix(":setIamPolicy") {
        (name.to_owned(), true)
    } else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "notFound",
            "unknown action",
        ));
    };
    let policy =
        if set {
            Some(body.get("policy").cloned().ok_or_else(|| {
                ApiError::new(StatusCode::BAD_REQUEST, "invalid", "missing policy")
            })?)
        } else {
            None
        };
    Ok(Json(
        run(move || a.engine.iam_policy(&p, &d, &name, routine, policy)).await?,
    ))
}
pub(super) async fn routine_iam(
    State(a): State<App>,
    Path((p, d, name)): Path<(String, String, String)>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    let body = parse_body(&body)?;
    iam(a, p, d, name, body, true).await
}

fn parse_body(body: &[u8]) -> Result<Value, ApiError> {
    if body.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(body)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid JSON payload"))
}

fn is_patch_override(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("x-http-method-override")
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"PATCH"))
}
pub(super) async fn dataset_post(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    if !is_patch_override(&headers) {
        return Err(ApiError::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "invalid",
            "method not allowed",
        ));
    }
    update_dataset(
        State(a),
        Path((p, d)),
        axum::http::Method::PATCH,
        headers,
        Json(parse_body(&body)?),
    )
    .await
}
pub(super) async fn table_post(
    State(a): State<App>,
    Path((p, d, name)): Path<(String, String, String)>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    if is_patch_override(&headers) && !name.contains(':') {
        return update_table(
            State(a),
            Path((p, d, name)),
            Query(Params::default()),
            axum::http::Method::PATCH,
            headers,
            Json(parse_body(&body)?),
        )
        .await;
    }
    iam(a, p, d, name, parse_body(&body)?, false).await
}
