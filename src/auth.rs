use crate::{error::ApiError, state::AppState};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts},
};
use base64::Engine;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: i64,
    pub is_superuser: bool,
    pub is_staff: bool,
    pub perms: HashSet<String>,
    pub groups: Vec<i64>,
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
        return base64::engine::general_purpose::STANDARD.encode(out) == expected;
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
    hex::encode(Sha256::digest(key.as_bytes()))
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

async fn load_user(pool: &SqlitePool, id: i64) -> anyhow::Result<Option<AuthUser>> {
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
    }))
}

pub async fn authenticate_password(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> anyhow::Result<Option<i64>> {
    let Some(row) =
        crate::sql::query("SELECT id, password_hash, is_active FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(pool)
            .await?
    else {
        // spend the same time as a real verification so unknown users cannot be told apart by latency
        static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let dummy = DUMMY.get_or_init(|| hash_password("whitepaper-dummy").unwrap_or_default());
        let _ = verify_password(password, dummy);
        return Ok(None);
    };
    let stored: &str = row.get("password_hash");
    let ok = row.get::<i64, _>("is_active") != 0 && verify_password(password, stored);
    if ok {
        if !stored.starts_with("$argon2id$")
            && let Ok(h) = hash_password(password)
        {
            sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
                .bind(h)
                .bind(row.get::<i64, _>("id"))
                .execute(pool)
                .await?;
        }
        crate::sql::query("UPDATE users SET last_login = ? WHERE id = ?")
            .bind(chrono::Utc::now().to_rfc3339())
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
        let uid = if let Some(key) = header_val
            .strip_prefix("Token ")
            .or_else(|| header_val.strip_prefix("token "))
        {
            crate::sql::scalar::<i64>("SELECT user_id FROM tokens WHERE key_hash = ?")
                .bind(token_hash(key.trim()))
                .fetch_optional(&state.pool)
                .await?
        } else if let Some(b64) = header_val.strip_prefix("Basic ") {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .ok()
                .and_then(|b| String::from_utf8(b).ok());
            match decoded.as_deref().and_then(|s| s.split_once(':')) {
                Some((u, p)) => authenticate_password(&state.pool, u, p).await?,
                None => None,
            }
        } else if let Some(key) = cookie(parts, "wp_session") {
            crate::sql::scalar::<i64>("SELECT user_id FROM tokens WHERE key_hash = ?")
                .bind(token_hash(&key))
                .fetch_optional(&state.pool)
                .await?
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

fn cookie(parts: &Parts, name: &str) -> Option<String> {
    let raw = parts.headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

/// Create the initial admin when the database has no users.
pub async fn ensure_admin(pool: &SqlitePool, cfg: &crate::config::Config) -> anyhow::Result<()> {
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
    pool: &SqlitePool,
    username: &str,
    pw: &str,
    superuser: bool,
) -> anyhow::Result<i64> {
    let hash = hash_password(pw)?;
    let id = crate::sql::query("INSERT INTO users (username, password_hash, is_superuser, is_staff, date_joined) VALUES (?, ?, ?, ?, ?)")
        .bind(username).bind(hash).bind(superuser as i64).bind(superuser as i64)
        .bind(chrono::Utc::now().to_rfc3339()).execute(pool).await?.last_insert_rowid();
    Ok(id)
}

/// Login throttling: after 8 failed attempts for a username, further attempts are refused for 60 s.
static FAILURES: std::sync::Mutex<
    Option<std::collections::HashMap<String, (u32, std::time::Instant)>>,
> = std::sync::Mutex::new(None);

pub fn throttled(username: &str) -> bool {
    let mut g = FAILURES.lock().unwrap();
    let m = g.get_or_insert_with(Default::default);
    m.retain(|_, (_, t)| t.elapsed() < std::time::Duration::from_secs(60));
    m.get(&username.to_lowercase())
        .is_some_and(|(n, _)| *n >= 8)
}

pub fn record_login(username: &str, ok: bool) {
    let mut g = FAILURES.lock().unwrap();
    let m = g.get_or_insert_with(Default::default);
    if ok {
        m.remove(&username.to_lowercase());
    } else {
        let e = m
            .entry(username.to_lowercase())
            .or_insert((0, std::time::Instant::now()));
        e.0 += 1;
        e.1 = std::time::Instant::now();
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
        let django = format!(
            "pbkdf2_sha256$1000$abc${}",
            base64::engine::general_purpose::STANDARD.encode(out)
        );
        assert!(verify_password("pw", &django) && !verify_password("px", &django));
    }
}
