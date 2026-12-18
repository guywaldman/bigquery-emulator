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
    let v = run(move || a.engine.list_datasets(&p)).await?;
    let (v, next) = page(&v, &q);
    Ok(Json(
        json!({"kind":"bigquery#datasetList", "datasets":v, "nextPageToken":next}),
    ))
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
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.create_table(&p, &d, v)).await?))
}
pub(super) async fn table(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || {
            let mut table = a.engine.get_table(&p, &d, &t)?;
            if table["type"] == "TABLE" {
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
pub(super) async fn patch_dataset(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || a.engine.update_dataset(&p, &d, v, false)).await?,
    ))
}
pub(super) async fn update_dataset(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || a.engine.update_dataset(&p, &d, v, true)).await?,
    ))
}
pub(super) async fn patch_table(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || a.engine.update_table(&p, &d, &t, v, false)).await?,
    ))
}
pub(super) async fn update_table(
    State(a): State<App>,
    Path((p, d, t)): Path<(String, String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        run(move || a.engine.update_table(&p, &d, &t, v, true)).await?,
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
pub(super) async fn create_routine(
    State(a): State<App>,
    Path((p, d)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(run(move || a.engine.create_routine(&p, &d, v)).await?))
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
        run(move || a.engine.update_routine(&p, &d, &r, v)).await?,
    ))
}
pub(super) async fn delete_routine(
    State(a): State<App>,
    Path((p, d, r)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    run(move || a.engine.delete_routine(&p, &d, &r)).await?;
    Ok(StatusCode::NO_CONTENT)
}
