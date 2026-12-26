//! Memos and letters as PDF. Nothing is stored here: the web interface shows the file and uploads it like any other.
use crate::api::extract::Json;
use crate::{
    auth::AuthUser,
    compose::{self, Letter, Memo},
    error::{ApiError, ApiResult},
};
use axum::{
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

fn pdf(made: anyhow::Result<Vec<u8>>) -> ApiResult<Response> {
    let b = made.map_err(|e| ApiError::bad(e.to_string()))?;
    let t = HeaderValue::from_static("application/pdf");
    Ok(([(header::CONTENT_TYPE, t)], b).into_response())
}

pub async fn memo(u: AuthUser, Json(m): Json<Memo>) -> ApiResult<Response> {
    u.require("add_document")?;
    pdf(tokio::task::spawn_blocking(move || compose::memo(&m)).await?)
}

pub async fn letter(u: AuthUser, Json(l): Json<Letter>) -> ApiResult<Response> {
    u.require("add_document")?;
    pdf(tokio::task::spawn_blocking(move || compose::letter(&l)).await?)
}

/// The characters of a text that the PDF would lack.
pub async fn lost(u: AuthUser, Json(text): Json<String>) -> ApiResult<Response> {
    u.require("add_document")?;
    Ok(Json(json!({ "lost": compose::lost(&text) })).into_response())
}
