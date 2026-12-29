//! Browser sessions, two-factor authentication (TOTP), password rules.
use crate::api::extract::{Json, Path};
use crate::{
    auth::{self, AuthUser},
    client::Client,
    error::{ApiError, ApiResult},
    mfa,
    state::AppState,
};
use axum::{
    Extension,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

pub const MIN_PASSWORD_LEN: usize = 8;

pub fn validate_new_password(pw: &str, username: &str) -> Result<(), ApiError> {
    if pw.chars().count() < MIN_PASSWORD_LEN {
        return Err(ApiError::field(
            "password",
            &format!(
                "This password is too short. It must contain at least {MIN_PASSWORD_LEN} characters."
            ),
        ));
    }
    if pw.eq_ignore_ascii_case(username) {
        return Err(ApiError::field(
            "password",
            "The password is too similar to the username.",
        ));
    }
    if pw.chars().all(|c| c.is_ascii_digit()) {
        return Err(ApiError::field(
            "password",
            "This password is entirely numeric.",
        ));
    }
    Ok(())
}

fn cookie_header(key: &str, max_age: i64, headers: &HeaderMap) -> HeaderValue {
    let secure = headers
        .get("x-forwarded-proto")
        .is_some_and(|v| v == "https");
    HeaderValue::from_str(&format!(
        "wp_session={key}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}{}",
        if secure { "; Secure" } else { "" }
    ))
    .unwrap()
}

/// The cookie of the session a request came with, good for the full time from now on: the server prolongs a session that is in
/// use, and the browser has to do the same or it forgets it.
pub fn renewed_cookie(u: &AuthUser, headers: &HeaderMap) -> Option<HeaderValue> {
    let key = auth::cookie_in(headers, "wp_session").filter(|_| u.via_session)?;
    Some(cookie_header(&key, auth::SESSION_DAYS * 86400, headers))
}

/// Shared credential check for `/api/token/` and `/api/auth/login/`: password, throttling and second factor.
pub async fn check_credentials(st: &AppState, from: &Client, b: &Value) -> ApiResult<i64> {
    let (Some(un), Some(pw)) = (b["username"].as_str(), b["password"].as_str()) else {
        let mut m = serde_json::Map::new();
        for f in ["username", "password"] {
            if b[f].is_null() {
                m.insert(f.into(), json!(["This field is required."]));
            }
        }
        return Err(ApiError::Fields(Value::Object(m)));
    };
    if auth::throttled(un) {
        return Err(ApiError::Detail(
            StatusCode::TOO_MANY_REQUESTS,
            "Request was throttled. Try again in a minute.".into(),
        ));
    }
    let uid = auth::authenticate_password(&st.pool, un, pw).await?;
    let Some(uid) = uid else {
        // one parseable line per failure, for fail2ban-style tooling
        tracing::warn!(target: "whitepaper::auth", "failed login for user {un:?} from {}", from.0);
        return Err(ApiError::Fields(
            json!({"non_field_errors": ["Unable to log in with provided credentials."]}),
        ));
    };
    if mfa::is_enabled(&st.pool, uid).await? {
        let Some(code) = b["code"].as_str().filter(|c| !c.trim().is_empty()) else {
            return Err(ApiError::Fields(
                json!({"non_field_errors": ["MFA code is required"]}),
            ));
        };
        if !mfa::verify_login(&st.pool, uid, code).await? {
            auth::record_login(un, false);
            tracing::warn!(target: "whitepaper::auth", "failed second factor for user {un:?} from {}", from.0);
            return Err(ApiError::Fields(
                json!({"non_field_errors": ["Invalid MFA code"]}),
            ));
        }
    }
    auth::record_login(un, true);
    Ok(uid)
}

/// The signed-in user types their password again before something sensitive. Throttled like a sign-in, so that a
/// session left open is no way to guess the password.
pub async fn confirm_password(
    st: &AppState,
    uid: i64,
    pw: &str,
    wrong: ApiError,
) -> Result<(), ApiError> {
    let name: String = crate::sql::scalar("SELECT username FROM users WHERE id = ?")
        .bind(uid)
        .fetch_one(&st.pool)
        .await?;
    if auth::throttled(&name) {
        return Err(ApiError::Detail(
            StatusCode::TOO_MANY_REQUESTS,
            "Request was throttled. Try again in a minute.".into(),
        ));
    }
    match auth::authenticate_password(&st.pool, &name, pw).await? {
        Some(_) => Ok(()),
        None => Err(wrong),
    }
}

pub async fn login(
    State(st): State<AppState>,
    Extension(from): Extension<Client>,
    headers: HeaderMap,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    let uid = check_credentials(&st, &from, &b).await?;
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let key = auth::create_session(&st.pool, uid, ua, &from.0).await?;
    let mut resp = Json(json!({"success": true, "user_id": uid})).into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        cookie_header(&key, auth::SESSION_DAYS * 86400, &headers),
    );
    Ok(resp)
}

pub async fn logout(
    State(st): State<AppState>,
    headers: HeaderMap,
    u: Option<AuthUser>,
) -> ApiResult<Response> {
    if let Some(h) = u.and_then(|u| u.session_hash) {
        crate::sql::query("DELETE FROM sessions WHERE key_hash = ?")
            .bind(h)
            .execute(&st.pool)
            .await?;
    }
    let mut resp = Json(json!({"success": true})).into_response();
    resp.headers_mut()
        .insert(header::SET_COOKIE, cookie_header("", 0, &headers));
    Ok(resp)
}

// ---- sessions -----------------------------------------------------------------------------------
pub async fn sessions_list(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let rows = crate::sql::query("SELECT key_hash, created, last_used, user_agent, ip FROM sessions WHERE user_id = ? ORDER BY last_used DESC").bind(u.id).fetch_all(&st.pool).await?;
    Ok(Json(Value::Array(
        rows.iter()
            .map(|r| {
                let h: String = r.get("key_hash");
                json!({"id": &h[..16], "created": r.get::<String,_>("created"), "last_used": r.get::<String,_>("last_used"), "user_agent": r.get::<String,_>("user_agent"), "ip": r.get::<String,_>("ip"), "current": u.session_hash.as_deref() == Some(h.as_str())})
            })
            .collect(),
    )))
}

pub async fn session_revoke(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    crate::sql::query("DELETE FROM sessions WHERE user_id = ? AND substr(key_hash, 1, 16) = ?")
        .bind(u.id)
        .bind(id)
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sign out everywhere except the current session.
pub async fn sessions_revoke_others(
    State(st): State<AppState>,
    u: AuthUser,
) -> ApiResult<StatusCode> {
    crate::sql::query("DELETE FROM sessions WHERE user_id = ? AND key_hash != ?")
        .bind(u.id)
        .bind(u.session_hash.unwrap_or_default())
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- TOTP (same shapes as paperless-ngx: GET new secret, POST activate, DELETE deactivate) ----------------
pub async fn totp_get(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let name: String = crate::sql::scalar("SELECT username FROM users WHERE id = ?")
        .bind(u.id)
        .fetch_one(&st.pool)
        .await?;
    let secret = mfa::new_secret();
    let url = mfa::otpauth_url(&name, &secret, "whitepaper");
    Ok(Json(
        json!({"url": url, "qr_svg": mfa::qr_svg(&url)?, "secret": secret, "enabled": mfa::is_enabled(&st.pool, u.id).await?}),
    ))
}

pub async fn totp_post(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let (Some(secret), Some(code)) = (b["secret"].as_str(), b["code"].as_str()) else {
        return Err(ApiError::Fields(
            json!({"secret": ["This field is required."], "code": ["This field is required."]}),
        ));
    };
    // the secret must be a well-formed base32 key of the length we hand out
    if secret.len() != 32
        || data_encoding::BASE32_NOPAD
            .decode(secret.to_uppercase().as_bytes())
            .is_err()
    {
        return Err(ApiError::field("secret", "Invalid secret."));
    }
    // replacing the authenticator would get around the password that switching it off asks for
    if mfa::is_enabled(&st.pool, u.id).await? {
        return Err(ApiError::bad(
            "Two-factor authentication is already on. Switch it off first.",
        ));
    }
    let codes = mfa::activate(&st.pool, u.id, secret, code).await?;
    Ok(Json(
        json!({"success": codes.is_some(), "recovery_codes": codes}),
    ))
}

pub async fn totp_delete(
    State(st): State<AppState>,
    u: AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Response> {
    let b = body.map(|j| j.0);
    // The browser and our own app re-confirm the password before 2FA is switched off. Other API clients do not send
    // one, as with paperless-ngx, but one that is sent must be right.
    let sent = b.as_ref().and_then(|b| b["password"].as_str());
    if u.via_session || sent.is_some() {
        let pw = sent.unwrap_or("");
        let wrong = ApiError::field("password", "Password is incorrect.");
        confirm_password(&st, u.id, pw, wrong).await?;
    }
    if mfa::deactivate(&st.pool, u.id).await? {
        Ok(Json(json!(true)).into_response())
    } else {
        Ok((StatusCode::NOT_FOUND, "TOTP not found").into_response())
    }
}

/// Admin: switch off another user's 2FA (lost device).
pub async fn user_deactivate_totp(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    if !u.is_superuser {
        return Err(ApiError::forbidden());
    }
    if mfa::deactivate(&st.pool, id).await? {
        Ok(Json(json!(true)).into_response())
    } else {
        Ok((StatusCode::NOT_FOUND, "TOTP not found").into_response())
    }
}

pub async fn is_mfa_enabled(st: &AppState, user_id: i64) -> bool {
    mfa::is_enabled(&st.pool, user_id).await.unwrap_or(false)
}
