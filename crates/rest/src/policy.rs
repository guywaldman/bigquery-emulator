use super::{ApiError, App, run};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::Deserialize;
use serde_json::{Value, json};

type Table = (String, String, String);
type Policy = (String, String, String, String);
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Options {
    page_size: Option<usize>,
    page_token: Option<String>,
    force: Option<bool>,
}

pub(super) async fn list(
    State(a): State<App>,
    Path((p, d, t)): Path<Table>,
    Query(q): Query<Options>,
) -> Result<Json<Value>, ApiError> {
    let all = run(move || a.engine.list_row_policies(&p, &d, &t)).await?;
    let start = match q.page_token {
        Some(token) => token
            .parse::<usize>()
            .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid page token"))?,
        None => 0,
    }
    .min(all.len());
    let end = start
        .saturating_add(q.page_size.unwrap_or(100).clamp(1, 1000))
        .min(all.len());
    let mut response = json!({"rowAccessPolicies": &all[start..end]});
    if end < all.len() {
        response["nextPageToken"] = json!(end.to_string());
    }
    Ok(Json(response))
}
pub(super) async fn create(
    State(a): State<App>,
    Path((p, d, t)): Path<Table>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let id = v
        .pointer("/rowAccessPolicyReference/policyId")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "policyId is required"))?
        .to_owned();
    Ok(Json(
        run(move || a.engine.put_row_policy(&p, &d, &t, &id, v, false)).await?,
    ))
}
pub(super) async fn get(
    State(a): State<App>,
    Path((p, d, t, id)): Path<Policy>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || a.engine.get_row_policy(&p, &d, &t, &id)).await?,
    ))
}
pub(super) async fn update(
    State(a): State<App>,
    Path((p, d, t, id)): Path<Policy>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || a.engine.put_row_policy(&p, &d, &t, &id, v, true)).await?,
    ))
}
pub(super) async fn delete(
    State(a): State<App>,
    Path((p, d, t, id)): Path<Policy>,
    Query(q): Query<Options>,
) -> Result<Json<Value>, ApiError> {
    run(move || {
        a.engine
            .delete_row_policies(&p, &d, &t, &[id], q.force.unwrap_or(false))
    })
    .await?;
    Ok(Json(json!({})))
}
pub(super) async fn batch_delete(
    State(a): State<App>,
    Path((p, d, t)): Path<Table>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let ids = v["policyIds"]
        .as_array()
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid", "policyIds is required"))?
        .iter()
        .map(|id| {
            id.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| {
                    ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid policy ID")
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let force = v["force"].as_bool().unwrap_or(false);
    run(move || a.engine.delete_row_policies(&p, &d, &t, &ids, force)).await?;
    Ok(Json(json!({})))
}
pub(super) async fn iam(
    State(a): State<App>,
    Path((p, d, t, action)): Path<Policy>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    if let Some(id) = action.strip_suffix(":getIamPolicy") {
        let id = id.to_owned();
        return Ok(Json(
            run(move || a.engine.row_policy_iam(&p, &d, &t, &id)).await?,
        ));
    }
    if let Some(id) = action.strip_suffix(":testIamPermissions") {
        let body: Value = serde_json::from_slice(&body).map_err(|_| {
            ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid request body")
        })?;
        let permissions = body["permissions"]
            .as_array()
            .filter(|v| {
                v.iter().all(|s| {
                    s.as_str()
                        .is_some_and(|s| !s.is_empty() && !s.contains('*'))
                })
            })
            .ok_or_else(|| {
                ApiError::new(StatusCode::BAD_REQUEST, "invalid", "Invalid permissions")
            })?
            .clone();
        let id = id.to_owned();
        let exists = run(move || match a.engine.get_row_policy(&p, &d, &t, &id) {
            Ok(_) => Ok(true),
            Err(bq_engine::Error::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        })
        .await?;
        return Ok(Json(
            json!({"permissions": if exists { permissions } else { vec![] }}),
        ));
    }
    Err(ApiError::new(
        StatusCode::NOT_FOUND,
        "notFound",
        "Unknown action",
    ))
}
