use crate::{error::ApiError, state::AppState};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts},
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: i64,
    pub is_superuser: bool,
    pub is_staff: bool,
    pub perms: HashSet<String>,
    pub groups: Vec<i64>,
    /// Authenticated with a browser session cookie (vs. API token / basic auth).
    pub via_session: bool,
    /// Hash of the session cookie in use, to tell "this" session from others.
    pub session_hash: Option<String>,
}

pub fn hash_password(pw: &str) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(pw.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("hashing failed: {e}"))
}

/// Verify a password hash; also understands Django hashes imported from paperless-ngx
/// (`pbkdf2_sha256$...` and `argon2$...`), which are upgraded to argon2id on first login.
pub fn verify_password(pw: &str, hash: &str) -> bool {
    if let Some(rest) = hash.strip_prefix("pbkdf2_sha256$") {
        let mut it = rest.splitn(3, '$');
        let (Some(iter), Some(salt), Some(expected)) = (
            it.next().and_then(|i| i.parse::<u32>().ok()),
            it.next(),
            it.next(),
        ) else {
            return false;
        };
        let mut out = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(pw.as_bytes(), salt.as_bytes(), iter, &mut out);
        return crate::enc::b64(out) == expected;
    }
    let hash = hash
        .strip_prefix("argon2")
        .filter(|h| h.starts_with("$argon2"))
        .unwrap_or(hash);
    PasswordHash::new(hash)
        .map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
        .unwrap_or(false)
}

pub fn token_hash(key: &str) -> String {
    crate::enc::hex(Sha256::digest(key.as_bytes()))
}

pub fn new_token() -> String {
    let s = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    s[..40].to_string()
}

impl AuthUser {
    pub fn can(&self, perm: &str) -> bool {
        self.is_superuser || self.perms.contains(perm)
    }

    pub fn require(&self, perm: &str) -> Result<(), ApiError> {
        if self.can(perm) {
            Ok(())
        } else {
            Err(ApiError::forbidden())
        }
    }

    /// SQL predicate: rows of `kind` aliased `a` this user may view.
    pub fn visible(&self, kind: &str, a: &str) -> String {
        if self.is_superuser {
            return "1=1".into();
        }
        let uid = self.id;
        let groups = if self.groups.is_empty() {
            "-1".to_string()
        } else {
            self.groups
                .iter()
                .map(|g| g.to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        format!(
            "({a}.owner_id IS NULL OR {a}.owner_id = {uid} OR EXISTS (SELECT 1 FROM object_perms op WHERE op.object_type='{kind}' AND op.object_id={a}.id AND op.perm='view' AND ((op.subject_type='user' AND op.subject_id={uid}) OR (op.subject_type='group' AND op.subject_id IN ({groups})))))"
        )
    }

    /// SQL predicate: rows aliased `a` whose sharing and existence this user decides on: their own and those
    /// without an owner. Being allowed to change something someone else shared is less than this.
    pub fn owned(&self, a: &str) -> String {
        if self.is_superuser {
            return "1=1".into();
        }
        format!("({a}.owner_id IS NULL OR {a}.owner_id = {})", self.id)
    }

    pub fn changeable(&self, kind: &str, a: &str) -> String {
        if self.is_superuser {
            return "1=1".into();
        }
        let uid = self.id;
        let groups = if self.groups.is_empty() {
            "-1".to_string()
        } else {
            self.groups
                .iter()
                .map(|g| g.to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        format!(
            "({a}.owner_id IS NULL OR {a}.owner_id = {uid} OR EXISTS (SELECT 1 FROM object_perms op WHERE op.object_type='{kind}' AND op.object_id={a}.id AND op.perm='change' AND ((op.subject_type='user' AND op.subject_id={uid}) OR (op.subject_type='group' AND op.subject_id IN ({groups})))))"
        )
    }
}

async fn load_user(pool: &crate::sql::Pool, id: i64) -> anyhow::Result<Option<AuthUser>> {
    let Some(row) = crate::sql::query("SELECT id, username, is_superuser, is_staff, is_active, permissions FROM users WHERE id = ?")
        .bind(id).fetch_optional(pool).await? else { return Ok(None) };
    if row.get::<i64, _>("is_active") == 0 {
        return Ok(None);
    }
    let mut perms: HashSet<String> =
        serde_json::from_str::<Vec<String>>(row.get::<&str, _>("permissions"))
            .unwrap_or_default()
            .into_iter()
            .collect();
    let mut groups = vec![];
    for g in crate::sql::query("SELECT g.id, g.permissions FROM groups g JOIN user_groups ug ON ug.group_id = g.id WHERE ug.user_id = ?")
        .bind(id).fetch_all(pool).await? {
        groups.push(g.get::<i64, _>("id"));
        perms.extend(serde_json::from_str::<Vec<String>>(g.get::<&str, _>("permissions")).unwrap_or_default());
    }
    Ok(Some(AuthUser {
        id,
        is_superuser: row.get::<i64, _>("is_superuser") != 0,
        is_staff: row.get::<i64, _>("is_staff") != 0,
        perms,
        groups,
        via_session: false,
        session_hash: None,
    }))
}

/// Checking a password takes about 20 MB and much CPU time, and anyone may ask for it: few at once.
static CHECKING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

/// The user's id if the password is right. A wrong one counts towards the throttling; a right one does not reset
/// it (`record_login`), because a second factor may still be missing.
pub async fn authenticate_password(
    pool: &crate::sql::Pool,
    username: &str,
    password: &str,
) -> anyhow::Result<Option<i64>> {
    let _permit = CHECKING.acquire().await?;
    // again, for those who were waiting while others used up the attempts
    if throttled(username) {
        return Ok(None);
    }
    let row =
        crate::sql::query("SELECT id, password_hash, is_active FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(pool)
            .await?;
    let stored: Option<String> = row.as_ref().map(|r| r.get("password_hash"));
    let pw = password.to_string();
    let right = tokio::task::spawn_blocking(move || match stored {
        Some(stored) => verify_password(&pw, &stored),
        None => {
            // spend the same time as a real verification so unknown users cannot be told apart by latency
            static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            let dummy = DUMMY.get_or_init(|| hash_password("whitepaper-dummy").unwrap_or_default());
            let _ = verify_password(&pw, dummy);
            false
        }
    })
    .await?;
    let Some(row) = row else {
        record_login(username, false);
        return Ok(None);
    };
    let stored: &str = row.get("password_hash");
    let ok = row.get::<i64, _>("is_active") != 0 && right;
    if !ok {
        record_login(username, false);
    }
    if ok {
        if !stored.starts_with("$argon2id$")
            && let Ok(h) = hash_password(password)
        {
            crate::sql::query("UPDATE users SET password_hash = ? WHERE id = ?")
                .bind(h)
                .bind(row.get::<i64, _>("id"))
                .execute(pool)
                .await?;
        }
        crate::sql::query("UPDATE users SET last_login = ? WHERE id = ?")
            .bind(crate::sql::now())
            .bind(row.get::<i64, _>("id"))
            .execute(pool)
            .await?;
    }
    Ok(ok.then(|| row.get("id")))
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let header_val = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        // set for connections with mutual TLS only: the phone's key
        let phone = parts.extensions.get::<crate::phone::PhoneKey>().cloned();
        let uid = if let Some(key) = header_val
            .strip_prefix("Token ")
            .or_else(|| header_val.strip_prefix("token "))
        {
            let h = token_hash(key.trim());
            let row = match &phone {
                // a phone's token is worth nothing without the phone's key, and no other token works on
                // a connection made with one
                Some(p) => crate::phone::token(&state.pool, &h, p).await?,
                None => {
                    crate::sql::query(
                        "SELECT user_id, last_used FROM tokens WHERE key_hash = ? AND phone_key IS NULL",
                    )
                    .bind(&h)
                    .fetch_optional(&state.pool)
                    .await?
                }
            };
            match row {
                Some(r) => {
                    // to the day is enough to tell which ones are still in use; of phones the list
                    // shows it, where a use nobody expects should be noticed
                    let now = chrono::Utc::now();
                    let step = match phone {
                        Some(_) => chrono::Duration::minutes(5),
                        None => chrono::Duration::days(1),
                    };
                    if r.get::<String, _>("last_used") < (now - step).to_rfc3339() {
                        crate::sql::query("UPDATE tokens SET last_used = ? WHERE key_hash = ?")
                            .bind(now.to_rfc3339())
                            .bind(&h)
                            .execute(&state.pool)
                            .await?;
                    }
                    Some(r.get("user_id"))
                }
                None => None,
            }
        } else if phone.is_some() {
            None // neither passwords nor browser sessions
        } else if let Some(b64) = header_val.strip_prefix("Basic ") {
            let decoded =
                crate::enc::b64_decode(b64.trim()).and_then(|b| String::from_utf8(b).ok());
            match decoded.as_deref().and_then(|s| s.split_once(':')) {
                Some((u, p)) => {
                    if throttled(u) {
                        return Err(ApiError::Detail(
                            axum::http::StatusCode::TOO_MANY_REQUESTS,
                            "Request was throttled.".into(),
                        ));
                    }
                    let uid = authenticate_password(&state.pool, u, p).await?;
                    if uid.is_none() {
                        let from = parts.extensions.get::<crate::client::Client>();
                        let from = from.map_or("", |c| &c.0);
                        tracing::warn!(target: "whitepaper::auth", "failed login for user {u:?} from {from}");
                    }
                    // basic auth cannot carry a second factor: accounts with 2FA must use a token
                    match uid {
                        Some(id) if crate::mfa::is_enabled(&state.pool, id).await? => {
                            return Err(ApiError::Detail(axum::http::StatusCode::UNAUTHORIZED, "Two-factor authentication is enabled for this account; use an API token.".into()));
                        }
                        other => {
                            if other.is_some() {
                                record_login(u, true);
                            }
                            other
                        }
                    }
                }
                None => None,
            }
        } else if let Some(key) = cookie(parts, "wp_session") {
            let h = token_hash(&key);
            let now = chrono::Utc::now();
            let row = crate::sql::query(
                "SELECT user_id, last_used, expires FROM sessions WHERE key_hash = ?",
            )
            .bind(&h)
            .fetch_optional(&state.pool)
            .await?;
            match row {
                Some(r)
                    if chrono::DateTime::parse_from_rfc3339(r.get::<&str, _>("expires"))
                        .is_ok_and(|e| e > now) =>
                {
                    // browsers only: state-changing requests must prove they come from our own pages
                    if !matches!(
                        parts.method,
                        axum::http::Method::GET
                            | axum::http::Method::HEAD
                            | axum::http::Method::OPTIONS
                    ) && !same_origin_request(parts)
                    {
                        return Err(ApiError::Detail(
                            axum::http::StatusCode::FORBIDDEN,
                            "CSRF check failed.".into(),
                        ));
                    }
                    // sliding expiry, written at most every 5 minutes
                    let stale = chrono::DateTime::parse_from_rfc3339(r.get::<&str, _>("last_used"))
                        .map(|t| now - t.to_utc() > chrono::Duration::minutes(5))
                        .unwrap_or(true);
                    if stale {
                        crate::sql::query(
                            "UPDATE sessions SET last_used = ?, expires = ? WHERE key_hash = ?",
                        )
                        .bind(now.to_rfc3339())
                        .bind((now + chrono::Duration::days(SESSION_DAYS)).to_rfc3339())
                        .bind(&h)
                        .execute(&state.pool)
                        .await?;
                    }
                    let uid: i64 = r.get("user_id");
                    let Some(mut u) = load_user(&state.pool, uid).await? else {
                        return Err(ApiError::unauthorized());
                    };
                    u.via_session = true;
                    u.session_hash = Some(h);
                    return Ok(u);
                }
                _ => None,
            }
        } else {
            None
        };
        let Some(uid) = uid else {
            return Err(ApiError::Detail(
                axum::http::StatusCode::UNAUTHORIZED,
                "Authentication credentials were not provided.".into(),
            ));
        };
        load_user(&state.pool, uid)
            .await?
            .ok_or_else(ApiError::unauthorized)
    }
}

pub const SESSION_DAYS: i64 = 14;

/// CSRF defence for cookie-authenticated writes: a custom header (which cross-site pages cannot add
/// without a CORS preflight, and we send no CORS headers) and, when present, an `Origin` on our host.
fn same_origin_request(parts: &Parts) -> bool {
    if parts.headers.get("x-requested-with").is_none() {
        return false;
    }
    match (
        parts
            .headers
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok()),
        parts
            .headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok()),
    ) {
        (Some(origin), Some(host)) => origin.split("://").nth(1).is_some_and(|h| h == host),
        _ => true,
    }
}

pub async fn create_session(
    pool: &crate::sql::Pool,
    user_id: i64,
    user_agent: &str,
    ip: &str,
) -> anyhow::Result<String> {
    let key = new_token();
    let now = chrono::Utc::now();
    crate::sql::query("INSERT INTO sessions (key_hash, user_id, created, last_used, expires, user_agent, ip) VALUES (?,?,?,?,?,?,?)")
        .bind(token_hash(&key)).bind(user_id).bind(now.to_rfc3339()).bind(now.to_rfc3339()).bind((now + chrono::Duration::days(SESSION_DAYS)).to_rfc3339())
        .bind(user_agent.chars().take(200).collect::<String>()).bind(ip)
        .execute(pool).await?;
    // forget expired sessions opportunistically
    crate::sql::query("DELETE FROM sessions WHERE expires < ?")
        .bind(now.to_rfc3339())
        .execute(pool)
        .await?;
    Ok(key)
}

fn cookie(parts: &Parts, name: &str) -> Option<String> {
    cookie_in(&parts.headers, name)
}
pub fn cookie_in(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

/// Create the initial admin when the database has no users.
pub async fn ensure_admin(
    pool: &crate::sql::Pool,
    cfg: &crate::config::Config,
) -> anyhow::Result<()> {
    let n: i64 = crate::sql::scalar("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await?;
    if n > 0 {
        return Ok(());
    }
    let user = cfg.admin_user.clone().unwrap_or_else(|| "admin".into());
    let (pw, generated) = match &cfg.admin_password {
        Some(p) => (p.clone(), false),
        None => (new_token()[..16].to_string(), true),
    };
    create_user(pool, &user, &pw, true).await?;
    if generated {
        tracing::warn!(
            "created initial admin user '{user}' with generated password: {pw}  (shown once; change it)"
        );
    } else {
        tracing::info!("created initial admin user '{user}'");
    }
    Ok(())
}

pub async fn create_user(
    pool: &crate::sql::Pool,
    username: &str,
    pw: &str,
    superuser: bool,
) -> anyhow::Result<i64> {
    let hash = hash_password(pw)?;
    let id = crate::sql::query("INSERT INTO users (username, password_hash, is_superuser, is_staff, date_joined) VALUES (?, ?, ?, ?, ?)")
        .bind(username).bind(hash).bind(superuser as i64).bind(superuser as i64)
        .bind(crate::sql::now()).execute(pool).await?.last_insert_rowid();
    Ok(id)
}

/// Login throttling: after 8 failed attempts for a username, further attempts are refused for 60 s.
/// Keyed by a hash of the name, so that long made-up names do not fill the memory.
static FAILURES: std::sync::Mutex<
    Option<std::collections::HashMap<String, (u32, std::time::Instant)>>,
> = std::sync::Mutex::new(None);

fn throttle_key(username: &str) -> String {
    token_hash(&username.to_lowercase())
}

pub fn throttled(username: &str) -> bool {
    let mut g = FAILURES.lock().unwrap();
    let m = g.get_or_insert_with(Default::default);
    m.retain(|_, (_, t)| t.elapsed() < std::time::Duration::from_secs(60));
    m.get(&throttle_key(username)).is_some_and(|(n, _)| *n >= 8)
}

pub fn record_login(username: &str, ok: bool) {
    let mut g = FAILURES.lock().unwrap();
    let m = g.get_or_insert_with(Default::default);
    if ok {
        m.remove(&throttle_key(username));
    } else {
        let e = m
            .entry(throttle_key(username))
            .or_insert((0, std::time::Instant::now()));
        e.0 += 1;
        e.1 = std::time::Instant::now();
    }
}

impl axum::extract::OptionalFromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Option<Self>, ApiError> {
        match <AuthUser as FromRequestParts<AppState>>::from_request_parts(parts, state).await {
            Ok(u) => Ok(Some(u)),
            Err(ApiError::Internal(e)) => Err(ApiError::Internal(e)),
            Err(_) => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn argon2_roundtrip_and_django_pbkdf2() {
        let h = hash_password("s3cret").unwrap();
        assert!(
            h.starts_with("$argon2id$")
                && verify_password("s3cret", &h)
                && !verify_password("nope", &h)
        );
        // hash generated by Django: make_password("pw", salt="abc", hasher="pbkdf2_sha256") with 1000 iterations
        let mut out = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(b"pw", b"abc", 1000, &mut out);
        let django = format!("pbkdf2_sha256$1000$abc${}", crate::enc::b64(out));
        assert!(verify_password("pw", &django) && !verify_password("px", &django));
    }
}
