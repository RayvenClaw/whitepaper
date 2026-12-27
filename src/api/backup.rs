//! Administrator API for backups (superuser only).
use crate::api::extract::{Json, Path};
use crate::{
    auth::AuthUser,
    backup,
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    body::Body,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

fn admin(u: &AuthUser) -> ApiResult<()> {
    if u.is_superuser {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}

async fn overview(st: &AppState) -> ApiResult<Value> {
    let s = backup::settings(st).await?;
    let runs = backup::runs(st, 1).await?;
    Ok(json!({
        "next_run": backup::next_run(&s.schedule),
        // in its own time zone, which is the one of the schedule
        "server_time": chrono::Local::now().to_rfc3339(),
        "settings": s,
        "secrets": {
            "pbs_password_set": backup::secret_is_set(&st.cfg, "PAPERLESS_BACKUP_PBS_PASSWORD", "pbs-password"),
            "pbs_key_password_set": backup::secret_is_set(&st.cfg, "PAPERLESS_BACKUP_PBS_KEY_PASSWORD", "pbs-key-password"),
            "local_passphrase_set": backup::local_passphrase(&st.cfg).is_some(),
            "pbs_master_key_set": backup::master_pub_path(&st.cfg).exists(),
        },
        "pbs_key": backup::key_status(&st.cfg)?,
        "pbs_client": backup::client_available(),
        "running": backup::is_running(),
        "last_run": runs.first(),
    }))
}

pub async fn get(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    admin(&u)?;
    Ok(Json(overview(&st).await?))
}

/// `{"settings": {...partial...}, "secrets": {"pbs_password": "..."|null, "local_passphrase": ..., "pbs_key_password": ...}}`
pub async fn patch(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    admin(&u)?;
    if let Some(s) = b.get("settings") {
        backup::save_settings(&st, s)
            .await
            .map_err(|e| ApiError::Fields(json!({"settings": [format!("{e:#}")]})))?;
    }
    if let Some(sec) = b.get("secrets").and_then(|s| s.as_object()) {
        for (key, file) in [
            ("pbs_password", "pbs-password"),
            ("local_passphrase", "local-passphrase"),
            ("pbs_key_password", "pbs-key-password"),
        ] {
            if let Some(v) = sec.get(key) {
                backup::set_secret(&st.cfg, file, v.as_str())?;
            }
        }
    }
    Ok(Json(overview(&st).await?))
}

pub async fn run(
    State(st): State<AppState>,
    u: AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Response> {
    admin(&u)?;
    if backup::is_running() {
        return Ok((
            StatusCode::CONFLICT,
            Json(json!({"detail": "A backup is already running."})),
        )
            .into_response());
    }
    let target = body.and_then(|b| b.0["target"].as_str().map(str::to_string));
    if let Some(t) = &target
        && t != "local"
        && t != "pbs"
    {
        return Err(ApiError::field("target", "must be \"local\" or \"pbs\""));
    }
    let st2 = st.clone();
    tokio::spawn(async move {
        if let Err(e) = backup::run_backup(&st2, "manual", target.as_deref()).await {
            tracing::error!("manual backup failed to start: {e:#}");
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))).into_response())
}

pub async fn runs(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    admin(&u)?;
    Ok(Json(Value::Array(backup::runs(&st, 50).await?)))
}

pub async fn local_list(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    admin(&u)?;
    let s = backup::settings(&st).await?;
    let list = backup::list_local(std::path::Path::new(&s.local.dir))?;
    Ok(Json(Value::Array(list.into_iter().map(|(n, size, t)| json!({"name": n, "size": size, "modified": t, "encrypted": n.ends_with(".age")})).collect())))
}

async fn local_file(st: &AppState, name: &str) -> ApiResult<std::path::PathBuf> {
    let s = backup::settings(st).await?;
    let dir = std::path::PathBuf::from(&s.local.dir);
    // only names that really are listed backups: no path traversal possible
    if !backup::list_local(&dir)?.iter().any(|(n, _, _)| n == name) {
        return Err(ApiError::not_found());
    }
    Ok(dir.join(name))
}

pub async fn local_download(
    State(st): State<AppState>,
    u: AuthUser,
    Path(name): Path<String>,
) -> ApiResult<Response> {
    admin(&u)?;
    let path = local_file(&st, &name).await?;
    let f = tokio::fs::File::open(&path).await?;
    let len = f.metadata().await?.len();
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        Body::from_stream(tokio_util::io::ReaderStream::new(f)),
    )
        .into_response())
}

pub async fn local_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(name): Path<String>,
) -> ApiResult<StatusCode> {
    admin(&u)?;
    let path = local_file(&st, &name).await?;
    tokio::fs::remove_file(&path).await?;
    let _ = tokio::fs::remove_file(format!("{}.sha256", path.display())).await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn local_verify(
    State(st): State<AppState>,
    u: AuthUser,
    Path(name): Path<String>,
) -> ApiResult<Json<Value>> {
    admin(&u)?;
    let path = local_file(&st, &name).await?;
    let (pass, dir) = (
        backup::local_passphrase(&st.cfg),
        backup::check_dir(&st.cfg),
    );
    let rep =
        tokio::task::spawn_blocking(move || backup::verify_archive(&path, pass.as_deref(), &dir))
            .await?;
    match rep {
        Ok(r) => Ok(Json(serde_json::to_value(r)?)),
        Err(e) => Ok(Json(json!({"ok": false, "problems": [format!("{e:#}")]}))),
    }
}

pub async fn pbs_snapshots(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    admin(&u)?;
    let s = backup::settings(&st).await?;
    let cfg = st.cfg.clone();
    let r = tokio::task::spawn_blocking(move || backup::pbs_snapshots(&cfg, &s.pbs)).await?;
    r.map(|v| Json(Value::Array(v)))
        .map_err(|e| ApiError::bad(format!("{e:#}")))
}

/// Connection test with the *saved* settings, optionally overridden by a body (so the form can be tested before saving).
pub async fn pbs_test(
    State(st): State<AppState>,
    u: AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    admin(&u)?;
    let mut s = backup::settings(&st).await?;
    if let Some(Json(b)) = body
        && b.get("pbs").is_some()
    {
        let mut v = serde_json::to_value(&s)?;
        v["pbs"] = {
            let mut p = v["pbs"].clone();
            for (k, val) in b["pbs"].as_object().cloned().unwrap_or_default() {
                p[k] = val;
            }
            p
        };
        s = serde_json::from_value(v)?;
    }
    if !backup::valid_repository(&s.pbs.repository)
        || !backup::valid_fingerprint(&s.pbs.fingerprint)
    {
        return Ok(Json(
            json!({"ok": false, "error": "enter the repository (user@realm@host:datastore) and the certificate fingerprint first"}),
        ));
    }
    let cfg = st.cfg.clone();
    let r = tokio::task::spawn_blocking(move || backup::pbs_test(&cfg, &s.pbs)).await?;
    Ok(Json(match r {
        Ok(v) => json!({"ok": true, "details": v}),
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    }))
}

pub async fn key_action(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    admin(&u)?;
    match b["action"].as_str() {
        Some("create") => {
            let cfg = st.cfg.clone();
            let key = tokio::task::spawn_blocking(move || backup::key_create(&cfg))
                .await?
                .map_err(|e| ApiError::bad(format!("{e:#}")))?;
            Ok(Json(
                json!({"key": key, "status": backup::key_status(&st.cfg)?}),
            ))
        }
        Some("import") => {
            let k = b["key"]
                .as_str()
                .ok_or_else(|| ApiError::field("key", "This field is required."))?;
            backup::key_import(&st.cfg, k)
                .map_err(|e| ApiError::field("key", &format!("{e:#}")))?;
            Ok(Json(json!({"status": backup::key_status(&st.cfg)?})))
        }
        Some("delete") => {
            backup::key_delete(&st.cfg)?;
            Ok(Json(json!({"status": backup::key_status(&st.cfg)?})))
        }
        _ => Err(ApiError::field(
            "action",
            "must be create, import or delete",
        )),
    }
}

pub async fn key_download(State(st): State<AppState>, u: AuthUser) -> ApiResult<Response> {
    admin(&u)?;
    let p = backup::key_path(&st.cfg);
    let body = std::fs::read_to_string(&p).map_err(|_| ApiError::not_found())?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"whitepaper-pbs-encryption-key.json\"".to_string(),
            ),
        ],
        body,
    )
        .into_response())
}

/// Optional RSA master public key: a copy of the encryption key is stored (encrypted to it) with every snapshot.
pub async fn master_key(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    admin(&u)?;
    match b["pem"].as_str() {
        Some(p) if p.contains("BEGIN PUBLIC KEY") => {
            backup::set_secret(&st.cfg, "pbs-master-public.pem", Some(p))?
        }
        Some("") | None => backup::set_secret(&st.cfg, "pbs-master-public.pem", None)?,
        _ => {
            return Err(ApiError::field(
                "pem",
                "expected a PEM public key (-----BEGIN PUBLIC KEY-----)",
            ));
        }
    }
    Ok(Json(overview(&st).await?))
}
