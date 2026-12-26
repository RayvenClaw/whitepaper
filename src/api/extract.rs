//! What requests bring along, with errors in the shape every other error of the API has: `{"detail": …}`.
use super::util::url_pairs;
use crate::error::ApiError;
use axum::{
    body::Bytes,
    extract::{
        FromRequest, FromRequestParts, Multipart, OptionalFromRequest, Request,
        rejection::JsonRejection,
    },
    http::{StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

pub struct Json<T>(pub T);

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

fn refused(r: JsonRejection) -> ApiError {
    let status = r.status();
    ApiError::Detail(
        status,
        match status {
            StatusCode::UNSUPPORTED_MEDIA_TYPE => {
                "Unsupported media type in request: send \"application/json\".".into()
            }
            StatusCode::PAYLOAD_TOO_LARGE => "The request is too large.".into(),
            _ => format!("JSON parse error - {}", r.body_text()),
        },
    )
}

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Json<T> {
    type Rejection = ApiError;
    async fn from_request(req: Request, st: &S) -> Result<Self, ApiError> {
        let r = <axum::Json<T> as FromRequest<S>>::from_request(req, st).await;
        r.map(|j| Json(j.0)).map_err(refused)
    }
}
impl<S: Send + Sync, T: DeserializeOwned> OptionalFromRequest<S> for Json<T> {
    type Rejection = ApiError;
    async fn from_request(req: Request, st: &S) -> Result<Option<Self>, ApiError> {
        let r = <axum::Json<T> as OptionalFromRequest<S>>::from_request(req, st).await;
        r.map(|j| j.map(|j| Json(j.0))).map_err(refused)
    }
}

/// Parts of the address. One that is no number where a number belongs is an address with nothing behind it.
pub struct Path<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned + Send> FromRequestParts<S> for Path<T> {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, st: &S) -> Result<Self, ApiError> {
        let r = axum::extract::Path::<T>::from_request_parts(parts, st).await;
        r.map(|p| Path(p.0)).map_err(|_| ApiError::not_found())
    }
}

/// The fields of a sign-in. paperless-ngx documents `POST /api/token/` with a form as well as with JSON, and scripts use both.
pub struct Fields(pub Value);

impl<S: Send + Sync> FromRequest<S> for Fields {
    type Rejection = ApiError;
    async fn from_request(req: Request, st: &S) -> Result<Self, ApiError> {
        let kind = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let pairs: Vec<(String, String)> = if kind.starts_with("application/x-www-form-urlencoded")
        {
            let b = Bytes::from_request(req, st)
                .await
                .map_err(|e| ApiError::Detail(e.status(), e.body_text()))?;
            url_pairs(&String::from_utf8_lossy(&b))
        } else if kind.starts_with("multipart/form-data") {
            let bad = |e: String| ApiError::bad(format!("Multipart form parse error - {e}"));
            let mut m = <Multipart as FromRequest<S>>::from_request(req, st)
                .await
                .map_err(|e| bad(e.body_text()))?;
            let mut l = vec![];
            while let Some(f) = m.next_field().await.map_err(|e| bad(e.body_text()))? {
                let name = f.name().unwrap_or_default().to_string();
                l.push((name, f.text().await.map_err(|e| bad(e.body_text()))?));
            }
            l
        } else {
            let b = <Json<Value> as OptionalFromRequest<S>>::from_request(req, st).await?;
            return Ok(Fields(b.map_or(Value::Null, |j| j.0)));
        };
        Ok(Fields(Value::Object(
            pairs
                .into_iter()
                .map(|(k, v)| (k, Value::String(v)))
                .collect::<Map<_, _>>(),
        )))
    }
}
