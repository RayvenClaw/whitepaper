//! Auth, status, statistics, ui settings, profile, users/groups, custom fields, saved views, share links, tasks, trash, stubs.
use super::{ApiVersion, documents, util::*};
use crate::{
    auth::{self, AuthUser},
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    Extension, Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use sqlx::Row;

// ---- token / profile --------------------------------------------------------------------
pub async fn token(
    State(st): State<AppState>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let b = body.map(|j| j.0).unwrap_or(Value::Null);
    let (Some(un), Some(pw)) = (b["username"].as_str(), b["password"].as_str()) else {
        let mut m = serde_json::Map::new();
        if b["username"].is_null() {
            m.insert("username".into(), json!(["This field is required."]));
        }
        if b["password"].is_null() {
            m.insert("password".into(), json!(["This field is required."]));
        }
        return Err(ApiError::Fields(Value::Object(m)));
    };
    let Some(uid) = auth::authenticate_password(&st.pool, un, pw).await? else {
        return Err(ApiError::Fields(
            json!({"non_field_errors": ["Unable to log in with provided credentials."]}),
        ));
    };
    let key = issue_token(&st, uid).await?;
    Ok(Json(json!({"token": key})))
}

pub async fn issue_token(st: &AppState, uid: i64) -> ApiResult<String> {
    let key = auth::new_token();
    crate::sql::query("INSERT INTO tokens (key_hash, user_id, created) VALUES (?,?,?)")
        .bind(auth::token_hash(&key))
        .bind(uid)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&st.pool)
        .await?;
    crate::sql::query("DELETE FROM tokens WHERE user_id = ? AND key_hash NOT IN (SELECT key_hash FROM tokens WHERE user_id = ? ORDER BY created DESC LIMIT 20)").bind(uid).bind(uid).execute(&st.pool).await?;
    Ok(key)
}

pub async fn profile(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let r = crate::sql::query("SELECT email, first_name, last_name FROM users WHERE id = ?")
        .bind(u.id)
        .fetch_one(&st.pool)
        .await?;
    Ok(Json(
        json!({"email": r.get::<String,_>("email"), "password": "**********", "first_name": r.get::<String,_>("first_name"), "last_name": r.get::<String,_>("last_name"),
        "auth_token": Value::Null, "social_accounts": [], "has_usable_password": true, "is_mfa_enabled": false}),
    ))
}
pub async fn profile_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    for f in ["email", "first_name", "last_name"] {
        if let Some(v) = b[f].as_str() {
            crate::sql::query(format!("UPDATE users SET {f} = ? WHERE id = ?"))
                .bind(v)
                .bind(u.id)
                .execute(&st.pool)
                .await?;
        }
    }
    if let Some(pw) = b["password"]
        .as_str()
        .filter(|p| !p.is_empty() && !p.starts_with("***"))
    {
        crate::sql::query("UPDATE users SET password_hash = ? WHERE id = ?")
            .bind(auth::hash_password(pw)?)
            .bind(u.id)
            .execute(&st.pool)
            .await?;
    }
    profile(State(st), u).await
}
pub async fn generate_token(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    crate::sql::query("DELETE FROM tokens WHERE user_id = ?")
        .bind(u.id)
        .execute(&st.pool)
        .await?;
    Ok(Json(json!(issue_token(&st, u.id).await?)))
}

// ---- status / statistics / ui settings -----------------------------------------------------
pub async fn status(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let _ = u;
    let classifier: Option<String> =
        crate::sql::scalar("SELECT trained FROM classifier_model WHERE id = 1")
            .fetch_optional(&st.pool)
            .await?;
    let migs: Option<i64> = crate::sql::scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&st.pool)
        .await
        .ok();
    let (total, avail) = disk_space(&st.cfg.media_root);
    Ok(Json(json!({
        "pngx_version": st.cfg.version, "server_os": std::env::consts::OS, "install_type": "docker",
        "storage": {"total": total, "available": avail},
        "database": {"type": "sqlite", "url": st.cfg.db_path().display().to_string(), "status": "OK", "error": null,
            "migration_status": {"latest_migration": migs.map(|m| m.to_string()).unwrap_or_default(), "unapplied_migrations": []}},
        "tasks": {"redis_url": "internal://", "redis_status": "OK", "redis_error": null, "celery_status": "OK", "celery_url": "internal://",
            "celery_error": null, "index_status": "OK", "index_last_modified": chrono::Utc::now().to_rfc3339(), "index_error": null,
            "classifier_status": if classifier.is_some() { "OK" } else { "WARNING" }, "classifier_last_trained": classifier,
            "classifier_error": null, "sanity_check_status": "OK", "sanity_check_last_run": null, "sanity_check_error": null,
            "llmindex_status": "DISABLED", "llmindex_last_modified": null, "llmindex_error": null},
    })))
}

fn disk_space(p: &std::path::Path) -> (u64, u64) {
    let out = std::process::Command::new("df")
        .arg("-Pk")
        .arg(if p.exists() {
            p
        } else {
            std::path::Path::new(".")
        })
        .output()
        .ok();
    out.and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| {
            let l = s
                .lines()
                .nth(1)?
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>();
            Some((
                l.get(1)?.parse::<u64>().ok()? * 1024,
                l.get(3)?.parse::<u64>().ok()? * 1024,
            ))
        })
        .unwrap_or((0, 0))
}

pub async fn statistics(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let vis = u.visible("document", "d");
    let total: i64 = crate::sql::scalar(format!(
        "SELECT count(*) FROM documents d WHERE d.deleted_at IS NULL AND {vis}"
    ))
    .fetch_one(&st.pool)
    .await?;
    let inbox_tags: Vec<i64> = crate::sql::scalar("SELECT id FROM tags WHERE is_inbox_tag = 1")
        .fetch_all(&st.pool)
        .await?;
    let inbox: i64 = crate::sql::scalar(format!("SELECT count(*) FROM documents d WHERE d.deleted_at IS NULL AND {vis} AND EXISTS (SELECT 1 FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id AND t.is_inbox_tag = 1)")).fetch_one(&st.pool).await?;
    let chars: i64 = crate::sql::scalar(format!("SELECT coalesce(sum(length(d.content)),0) FROM documents d WHERE d.deleted_at IS NULL AND {vis}")).fetch_one(&st.pool).await?;
    let types: Vec<Value> = crate::sql::query(format!("SELECT mime_type, count(*) AS n FROM documents d WHERE d.deleted_at IS NULL AND {vis} GROUP BY mime_type ORDER BY n DESC")).fetch_all(&st.pool).await?
        .iter().map(|r| json!({"mime_type": r.get::<String,_>("mime_type"), "mime_type_count": r.get::<i64,_>("n")})).collect();
    let cnt = |t: &'static str| {
        let st = st.clone();
        async move {
            crate::sql::scalar::<i64>(&format!("SELECT count(*) FROM {t}"))
                .fetch_one(&st.pool)
                .await
        }
    };
    let asn: Option<i64> = crate::sql::scalar("SELECT max(archive_serial_number) FROM documents")
        .fetch_one(&st.pool)
        .await?;
    Ok(Json(
        json!({"documents_total": total, "documents_inbox": if inbox_tags.is_empty() { Value::Null } else { inbox.into() },
        "inbox_tag": inbox_tags.first(), "inbox_tags": inbox_tags, "document_file_type_counts": types, "character_count": chars,
        "tag_count": cnt("tags").await?, "correspondent_count": cnt("correspondents").await?, "document_type_count": cnt("document_types").await?,
        "storage_path_count": cnt("storage_paths").await?, "current_asn": asn.unwrap_or(0)}),
    ))
}

pub async fn ui_settings(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let r = crate::sql::query("SELECT username, first_name, last_name FROM users WHERE id = ?")
        .bind(u.id)
        .fetch_one(&st.pool)
        .await?;
    let stored: Option<String> =
        crate::sql::scalar("SELECT settings FROM ui_settings WHERE user_id = ?")
            .bind(u.id)
            .fetch_optional(&st.pool)
            .await?;
    let mut perms: Vec<String> = if u.is_superuser {
        all_permissions()
    } else {
        u.perms.iter().cloned().collect()
    };
    perms.sort();
    Ok(Json(json!({
        "user": {"id": u.id, "username": r.get::<String,_>("username"), "is_staff": u.is_staff, "is_superuser": u.is_superuser,
                 "first_name": r.get::<String,_>("first_name"), "last_name": r.get::<String,_>("last_name")},
        "settings": stored.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or_else(|| json!({})),
        "permissions": perms,
    })))
}
pub async fn ui_settings_post(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let s = b.get("settings").cloned().unwrap_or(b);
    crate::sql::query("INSERT INTO ui_settings (user_id, settings) VALUES (?,?) ON CONFLICT(user_id) DO UPDATE SET settings = excluded.settings")
        .bind(u.id).bind(s.to_string()).execute(&st.pool).await?;
    Ok(Json(json!({"success": true})))
}

pub fn all_permissions() -> Vec<String> {
    let models = [
        "document",
        "tag",
        "correspondent",
        "documenttype",
        "storagepath",
        "savedview",
        "paperlesstask",
        "uisettings",
        "note",
        "mailaccount",
        "mailrule",
        "customfield",
        "workflow",
        "sharelink",
        "user",
        "group",
        "applicationconfiguration",
    ];
    models
        .iter()
        .flat_map(|m| ["add", "change", "delete", "view"].map(|a| format!("{a}_{m}")))
        .collect()
}

// ---- users / groups ------------------------------------------------------------------------
fn user_row_json(r: &sqlx::sqlite::SqliteRow, groups: Vec<i64>) -> Value {
    json!({"id": r.get::<i64,_>("id"), "username": r.get::<String,_>("username"), "email": r.get::<String,_>("email"), "password": "**********",
        "first_name": r.get::<String,_>("first_name"), "last_name": r.get::<String,_>("last_name"), "date_joined": r.get::<String,_>("date_joined"),
        "is_staff": r.get::<i64,_>("is_staff") != 0, "is_active": r.get::<i64,_>("is_active") != 0, "is_superuser": r.get::<i64,_>("is_superuser") != 0,
        "groups": groups, "user_permissions": serde_json::from_str::<Value>(r.get::<&str,_>("permissions")).unwrap_or(json!([])),
        "inherited_permissions": [], "is_mfa_enabled": false})
}
async fn user_by_id(st: &AppState, id: i64) -> ApiResult<Value> {
    let r = crate::sql::query("SELECT * FROM users WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let g: Vec<i64> = crate::sql::scalar("SELECT group_id FROM user_groups WHERE user_id = ?")
        .bind(id)
        .fetch_all(&st.pool)
        .await?;
    Ok(user_row_json(&r, g))
}
pub async fn users_list(
    State(st): State<AppState>,
    u: AuthUser,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    if !u.can("view_user") && !u.is_staff {
        return Err(ApiError::forbidden());
    }
    let pg = page_params(&p);
    let mut qb = Qb::default();
    for (k, v) in &p {
        text_lookup(&mut qb, "username", "username", k, v);
    }
    let w = qb.where_sql();
    let ids: Vec<i64> = bind_scalar(
        crate::sql::scalar(format!("SELECT id FROM users{w} ORDER BY username")),
        &qb.binds,
    )
    .fetch_all(&st.pool)
    .await?;
    let mut out = vec![];
    for id in ids
        .iter()
        .skip(((pg.page - 1) * pg.size) as usize)
        .take(pg.size as usize)
    {
        out.push(user_by_id(&st, *id).await?);
    }
    Ok(Json(envelope(
        &h,
        &uri,
        &pg,
        ids.len() as i64,
        ids.clone(),
        out,
    )?))
}
pub async fn users_get(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    if !u.can("view_user") && !u.is_staff && u.id != id {
        return Err(ApiError::forbidden());
    }
    Ok(Json(user_by_id(&st, id).await?))
}
async fn apply_user(st: &AppState, id: i64, b: &Value) -> ApiResult<()> {
    for f in ["email", "first_name", "last_name"] {
        if let Some(v) = b[f].as_str() {
            crate::sql::query(format!("UPDATE users SET {f} = ? WHERE id = ?"))
                .bind(v)
                .bind(id)
                .execute(&st.pool)
                .await?;
        }
    }
    for f in ["is_staff", "is_active", "is_superuser"] {
        if let Some(v) = b[f].as_bool() {
            crate::sql::query(format!("UPDATE users SET {f} = ? WHERE id = ?"))
                .bind(v as i64)
                .bind(id)
                .execute(&st.pool)
                .await?;
        }
    }
    if let Some(v) = b["username"].as_str() {
        crate::sql::query("UPDATE users SET username = ? WHERE id = ?")
            .bind(v)
            .bind(id)
            .execute(&st.pool)
            .await
            .map_err(|_| {
                ApiError::field("username", "A user with that username already exists.")
            })?;
    }
    if let Some(pw) = b["password"]
        .as_str()
        .filter(|p| !p.is_empty() && !p.starts_with("***"))
    {
        crate::sql::query("UPDATE users SET password_hash = ? WHERE id = ?")
            .bind(auth::hash_password(pw)?)
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    if let Some(p) = b["user_permissions"].as_array() {
        crate::sql::query("UPDATE users SET permissions = ? WHERE id = ?")
            .bind(Value::Array(p.clone()).to_string())
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    if let Some(g) = b["groups"].as_array() {
        crate::sql::query("DELETE FROM user_groups WHERE user_id = ?")
            .bind(id)
            .execute(&st.pool)
            .await?;
        for gid in g.iter().filter_map(|x| x.as_i64()) {
            crate::sql::query("INSERT OR IGNORE INTO user_groups (user_id, group_id) VALUES (?,?)")
                .bind(id)
                .bind(gid)
                .execute(&st.pool)
                .await?;
        }
    }
    Ok(())
}
pub async fn users_create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    u.require("add_user")?;
    let un = b["username"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::field("username", "This field is required."))?;
    let pw = b["password"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::field("password", "This field is required."))?;
    let id = auth::create_user(&st.pool, un, pw, false)
        .await
        .map_err(|_| ApiError::field("username", "A user with that username already exists."))?;
    apply_user(&st, id, &b).await?;
    Ok((StatusCode::CREATED, Json(user_by_id(&st, id).await?)))
}
pub async fn users_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_user")?;
    user_by_id(&st, id).await?;
    apply_user(&st, id, &b).await?;
    Ok(Json(user_by_id(&st, id).await?))
}
pub async fn users_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_user")?;
    crate::sql::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
fn group_json(r: &sqlx::sqlite::SqliteRow) -> Value {
    json!({"id": r.get::<i64,_>("id"), "name": r.get::<String,_>("name"), "permissions": serde_json::from_str::<Value>(r.get::<&str,_>("permissions")).unwrap_or(json!([]))})
}
pub async fn groups_list(
    State(st): State<AppState>,
    _u: AuthUser,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    let rows = crate::sql::query("SELECT * FROM groups ORDER BY name")
        .fetch_all(&st.pool)
        .await?;
    let pg = page_params(&p);
    let all: Vec<i64> = rows.iter().map(|r| r.get("id")).collect();
    let res = rows
        .iter()
        .skip(((pg.page - 1) * pg.size) as usize)
        .take(pg.size as usize)
        .map(group_json)
        .collect();
    Ok(Json(envelope(&h, &uri, &pg, rows.len() as i64, all, res)?))
}
pub async fn groups_get(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let r = crate::sql::query("SELECT * FROM groups WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(group_json(&r)))
}
pub async fn groups_create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    u.require("add_group")?;
    let name = b["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::field("name", "This field is required."))?;
    let perms = b.get("permissions").cloned().unwrap_or(json!([]));
    let id = crate::sql::query("INSERT INTO groups (name, permissions) VALUES (?,?)")
        .bind(name)
        .bind(perms.to_string())
        .execute(&st.pool)
        .await
        .map_err(|_| ApiError::field("name", "group with this name already exists."))?
        .last_insert_rowid();
    Ok((
        StatusCode::CREATED,
        groups_get(State(st), u, Path(id)).await?,
    ))
}
pub async fn groups_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_group")?;
    if let Some(n) = b["name"].as_str() {
        crate::sql::query("UPDATE groups SET name = ? WHERE id = ?")
            .bind(n)
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    if let Some(p) = b.get("permissions").filter(|p| p.is_array()) {
        crate::sql::query("UPDATE groups SET permissions = ? WHERE id = ?")
            .bind(p.to_string())
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    groups_get(State(st), u, Path(id)).await
}
pub async fn groups_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_group")?;
    crate::sql::query("DELETE FROM groups WHERE id = ?")
        .bind(id)
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- custom fields ---------------------------------------------------------------------------
const CF_TYPES: &[&str] = &[
    "string",
    "url",
    "date",
    "boolean",
    "integer",
    "float",
    "monetary",
    "documentlink",
    "select",
    "longtext",
];
async fn cf_json(st: &AppState, r: &sqlx::sqlite::SqliteRow) -> ApiResult<Value> {
    let id: i64 = r.get("id");
    let n: i64 = crate::sql::scalar("SELECT count(*) FROM custom_field_instances i JOIN documents d ON d.id = i.document_id WHERE i.field_id = ? AND d.deleted_at IS NULL").bind(id).fetch_one(&st.pool).await?;
    let extra: Option<String> = r.get("extra_data");
    Ok(
        json!({"id": id, "name": r.get::<String,_>("name"), "data_type": r.get::<String,_>("data_type"),
        "extra_data": extra.and_then(|e| serde_json::from_str::<Value>(&e).ok()).unwrap_or(json!({"select_options": null, "default_currency": null})), "document_count": n}),
    )
}
pub async fn cf_list(
    State(st): State<AppState>,
    u: AuthUser,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_customfield")?;
    let mut qb = Qb::default();
    for (k, v) in &p {
        text_lookup(&mut qb, "name", "name", k, v);
        if k == "id__in" {
            let ids: Vec<i64> = v.split(',').filter_map(|x| x.parse().ok()).collect();
            qb.in_list("id", &ids, false);
        }
    }
    let w = qb.where_sql();
    let rows = bind_all(
        crate::sql::query(format!("SELECT * FROM custom_fields{w} ORDER BY name")),
        &qb.binds,
    )
    .fetch_all(&st.pool)
    .await?;
    let pg = page_params(&p);
    let mut res = vec![];
    for r in rows
        .iter()
        .skip(((pg.page - 1) * pg.size) as usize)
        .take(pg.size as usize)
    {
        res.push(cf_json(&st, r).await?);
    }
    Ok(Json(envelope(
        &h,
        &uri,
        &pg,
        rows.len() as i64,
        rows.iter().map(|r| r.get("id")).collect(),
        res,
    )?))
}
pub async fn cf_get(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    u.require("view_customfield")?;
    let r = crate::sql::query("SELECT * FROM custom_fields WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(cf_json(&st, &r).await?))
}
pub async fn cf_create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    u.require("add_customfield")?;
    let name = b["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::field("name", "This field is required."))?;
    let dt = b["data_type"]
        .as_str()
        .ok_or_else(|| ApiError::field("data_type", "This field is required."))?;
    if !CF_TYPES.contains(&dt) {
        return Err(ApiError::field(
            "data_type",
            &format!("\"{dt}\" is not a valid choice."),
        ));
    }
    let extra = b
        .get("extra_data")
        .filter(|e| !e.is_null())
        .map(|e| e.to_string());
    let id = crate::sql::query(
        "INSERT INTO custom_fields (name, data_type, extra_data, created) VALUES (?,?,?,?)",
    )
    .bind(name)
    .bind(dt)
    .bind(extra)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(&st.pool)
    .await
    .map_err(|_| {
        ApiError::Fields(json!({"name": ["custom field with this name already exists."]}))
    })?
    .last_insert_rowid();
    Ok((StatusCode::CREATED, cf_get(State(st), u, Path(id)).await?))
}
pub async fn cf_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_customfield")?;
    if let Some(n) = b["name"].as_str() {
        crate::sql::query("UPDATE custom_fields SET name = ? WHERE id = ?")
            .bind(n)
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    if let Some(e) = b.get("extra_data") {
        crate::sql::query("UPDATE custom_fields SET extra_data = ? WHERE id = ?")
            .bind(if e.is_null() {
                None
            } else {
                Some(e.to_string())
            })
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    cf_get(State(st), u, Path(id)).await
}
pub async fn cf_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_customfield")?;
    crate::sql::query("DELETE FROM custom_fields WHERE id = ?")
        .bind(id)
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- saved views -------------------------------------------------------------------------------
fn sv_json(r: &sqlx::sqlite::SqliteRow, u: &AuthUser) -> Value {
    let owner: Option<i64> = r.get("owner_id");
    json!({"id": r.get::<i64,_>("id"), "name": r.get::<String,_>("name"), "show_on_dashboard": r.get::<i64,_>("show_on_dashboard") != 0,
        "show_in_sidebar": r.get::<i64,_>("show_in_sidebar") != 0, "sort_field": r.get::<Option<String>,_>("sort_field"), "sort_reverse": r.get::<i64,_>("sort_reverse") != 0,
        "filter_rules": serde_json::from_str::<Value>(r.get::<&str,_>("filter_rules")).unwrap_or(json!([])), "page_size": r.get::<Option<i64>,_>("page_size"),
        "display_mode": r.get::<Option<String>,_>("display_mode"), "display_fields": r.get::<Option<String>,_>("display_fields").and_then(|s| serde_json::from_str::<Value>(&s).ok()),
        "owner": owner, "user_can_change": u.is_superuser || owner == Some(u.id)})
}
pub async fn sv_list(
    State(st): State<AppState>,
    u: AuthUser,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_savedview")?;
    let rows = crate::sql::query(format!(
        "SELECT * FROM saved_views s WHERE {} ORDER BY name",
        u.visible("savedview", "s")
    ))
    .fetch_all(&st.pool)
    .await?;
    let pg = page_params(&p);
    let res = rows
        .iter()
        .skip(((pg.page - 1) * pg.size) as usize)
        .take(pg.size as usize)
        .map(|r| sv_json(r, &u))
        .collect();
    Ok(Json(envelope(
        &h,
        &uri,
        &pg,
        rows.len() as i64,
        rows.iter().map(|r| r.get("id")).collect(),
        res,
    )?))
}
pub async fn sv_get(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    u.require("view_savedview")?;
    let r = crate::sql::query(format!(
        "SELECT * FROM saved_views s WHERE id = ? AND {}",
        u.visible("savedview", "s")
    ))
    .bind(id)
    .fetch_optional(&st.pool)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok(Json(sv_json(&r, &u)))
}
async fn sv_apply(st: &AppState, id: i64, b: &Value) -> ApiResult<()> {
    for (f, col) in [
        ("name", "name"),
        ("sort_field", "sort_field"),
        ("display_mode", "display_mode"),
    ] {
        if let Some(v) = b.get(f) {
            crate::sql::query(format!("UPDATE saved_views SET {col} = ? WHERE id = ?"))
                .bind(v.as_str())
                .bind(id)
                .execute(&st.pool)
                .await?;
        }
    }
    for f in ["show_on_dashboard", "show_in_sidebar", "sort_reverse"] {
        if let Some(v) = b[f].as_bool() {
            crate::sql::query(format!("UPDATE saved_views SET {f} = ? WHERE id = ?"))
                .bind(v as i64)
                .bind(id)
                .execute(&st.pool)
                .await?;
        }
    }
    if let Some(v) = b.get("filter_rules") {
        crate::sql::query("UPDATE saved_views SET filter_rules = ? WHERE id = ?")
            .bind(v.to_string())
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    if let Some(v) = b.get("page_size") {
        crate::sql::query("UPDATE saved_views SET page_size = ? WHERE id = ?")
            .bind(v.as_i64())
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    if let Some(v) = b.get("display_fields") {
        crate::sql::query("UPDATE saved_views SET display_fields = ? WHERE id = ?")
            .bind(if v.is_null() {
                None
            } else {
                Some(v.to_string())
            })
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    Ok(())
}
pub async fn sv_create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    u.require("add_savedview")?;
    let name = b["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::field("name", "This field is required."))?;
    let id = crate::sql::query("INSERT INTO saved_views (name, owner_id) VALUES (?,?)")
        .bind(name)
        .bind(u.id)
        .execute(&st.pool)
        .await?
        .last_insert_rowid();
    sv_apply(&st, id, &b).await?;
    Ok((StatusCode::CREATED, sv_get(State(st), u, Path(id)).await?))
}
pub async fn sv_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_savedview")?;
    let _ = sv_get(State(st.clone()), u.clone(), Path(id)).await?;
    sv_apply(&st, id, &b).await?;
    sv_get(State(st), u, Path(id)).await
}
pub async fn sv_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_savedview")?;
    crate::sql::query("DELETE FROM saved_views WHERE id = ? AND (owner_id = ? OR ?)")
        .bind(id)
        .bind(u.id)
        .bind(u.is_superuser as i64)
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- share links ----------------------------------------------------------------------------------
fn sl_json(r: &sqlx::sqlite::SqliteRow) -> Value {
    json!({"id": r.get::<i64,_>("id"), "created": r.get::<String,_>("created"), "expiration": r.get::<Option<String>,_>("expiration"),
        "slug": r.get::<String,_>("slug"), "document": r.get::<i64,_>("document_id"), "file_version": r.get::<String,_>("file_version")})
}
pub async fn sl_list(
    State(st): State<AppState>,
    u: AuthUser,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_sharelink")?;
    let mut sql = "SELECT * FROM share_links WHERE (owner_id = ? OR ?)".to_string();
    if let Some(d) = p.get1("document").and_then(|d| d.parse::<i64>().ok()) {
        sql.push_str(&format!(" AND document_id = {d}"));
    }
    let rows = crate::sql::query(&sql)
        .bind(u.id)
        .bind(u.is_superuser as i64)
        .fetch_all(&st.pool)
        .await?;
    Ok(Json(simple_envelope(rows.iter().map(sl_json).collect())))
}
pub async fn sl_create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    u.require("add_sharelink")?;
    let doc = b["document"]
        .as_i64()
        .ok_or_else(|| ApiError::field("document", "This field is required."))?;
    documents::load_row(&st, &u, doc, false).await?;
    let ver = b["file_version"].as_str().unwrap_or("archive");
    if !["archive", "original"].contains(&ver) {
        return Err(ApiError::field(
            "file_version",
            &format!("\"{ver}\" is not a valid choice."),
        ));
    }
    let slug = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )[..50]
        .to_string();
    let id = crate::sql::query("INSERT INTO share_links (slug, document_id, created, expiration, file_version, owner_id) VALUES (?,?,?,?,?,?)")
        .bind(&slug).bind(doc).bind(chrono::Utc::now().to_rfc3339()).bind(b["expiration"].as_str()).bind(ver).bind(u.id).execute(&st.pool).await?.last_insert_rowid();
    let r = crate::sql::query("SELECT * FROM share_links WHERE id = ?")
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
    Ok((StatusCode::CREATED, Json(sl_json(&r))))
}
pub async fn sl_get(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let r = crate::sql::query("SELECT * FROM share_links WHERE id = ? AND (owner_id = ? OR ?)")
        .bind(id)
        .bind(u.id)
        .bind(u.is_superuser as i64)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(sl_json(&r)))
}
pub async fn sl_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_sharelink")?;
    if let Some(e) = b.get("expiration") {
        crate::sql::query("UPDATE share_links SET expiration = ? WHERE id = ?")
            .bind(e.as_str())
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    if let Some(e) = b["file_version"].as_str() {
        crate::sql::query("UPDATE share_links SET file_version = ? WHERE id = ?")
            .bind(e)
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    sl_get(State(st), u, Path(id)).await
}
pub async fn sl_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_sharelink")?;
    crate::sql::query("DELETE FROM share_links WHERE id = ? AND (owner_id = ? OR ?)")
        .bind(id)
        .bind(u.id)
        .bind(u.is_superuser as i64)
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn doc_share_links(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    documents::load_row(&st, &u, id, false).await?;
    let rows = crate::sql::query("SELECT * FROM share_links WHERE document_id = ?")
        .bind(id)
        .fetch_all(&st.pool)
        .await?;
    Ok(Json(Value::Array(rows.iter().map(sl_json).collect())))
}
pub async fn share_public(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    req: axum::extract::Request,
) -> ApiResult<Response> {
    let r = crate::sql::query("SELECT * FROM share_links WHERE slug = ?")
        .bind(&slug)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if let Some(exp) = r.get::<Option<String>, _>("expiration")
        && chrono::DateTime::parse_from_rfc3339(&exp)
            .map(|e| e < chrono::Utc::now())
            .unwrap_or(false)
    {
        return Err(ApiError::not_found());
    }
    let admin = AuthUser {
        id: 0,
        is_superuser: true,
        is_staff: false,
        perms: Default::default(),
        groups: vec![],
    };
    let f = documents::select_file(
        &st,
        &admin,
        r.get("document_id"),
        r.get::<String, _>("file_version") == "original",
        false,
    )
    .await?;
    let mut resp = tower::ServiceExt::oneshot(tower_http::services::ServeFile::new(&f.path), req)
        .await
        .unwrap()
        .map(axum::body::Body::new)
        .into_response();
    resp.headers_mut()
        .insert(axum::http::header::CONTENT_TYPE, f.mime.parse().unwrap());
    resp.headers_mut().insert(
        axum::http::header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{}\"", f.name.replace('"', ""))
            .parse()
            .unwrap(),
    );
    Ok(resp)
}

// ---- tasks -------------------------------------------------------------------------------------------------
fn task_json(r: &sqlx::sqlite::SqliteRow) -> Value {
    json!({"id": r.get::<i64,_>("id"), "task_id": r.get::<String,_>("task_id"), "task_name": r.get::<Option<String>,_>("task_name"),
        "task_file_name": r.get::<Option<String>,_>("task_file_name"), "date_created": r.get::<String,_>("date_created"),
        "date_done": r.get::<Option<String>,_>("date_done"), "type": r.get::<String,_>("type"), "status": r.get::<String,_>("status"),
        "result": r.get::<Option<String>,_>("result"), "acknowledged": r.get::<i64,_>("acknowledged") != 0,
        "related_document": r.get::<Option<i64>,_>("related_document").map(|d| d.to_string()), "owner": r.get::<Option<i64>,_>("owner_id")})
}
pub async fn tasks_list(
    State(st): State<AppState>,
    u: AuthUser,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_paperlesstask")?;
    let mut qb = Qb::default();
    if !u.is_superuser {
        qb.push("(owner_id IS NULL OR owner_id = ?)", vec![Bind::Int(u.id)]);
    }
    if let Some(v) = p.get1("task_id") {
        qb.push("task_id = ?", vec![Bind::Text(v.into())]);
    }
    if let Some(v) = p.get1("status") {
        qb.push("status = ?", vec![Bind::Text(v.to_uppercase())]);
    }
    if let Some(v) = p.get1("type") {
        qb.push("type = ?", vec![Bind::Text(v.into())]);
    }
    if let Some(v) = p.get1("acknowledged") {
        qb.push(
            "acknowledged = ?",
            vec![Bind::Int(matches!(v, "true" | "1" | "True") as i64)],
        );
    }
    if let Some(v) = p.get1("task_name") {
        qb.push("task_name = ?", vec![Bind::Text(v.into())]);
    }
    let sql = format!(
        "SELECT * FROM tasks{} ORDER BY date_created DESC LIMIT 500",
        qb.where_sql()
    );
    let rows = bind_all(crate::sql::query(&sql), &qb.binds)
        .fetch_all(&st.pool)
        .await?;
    Ok(Json(Value::Array(rows.iter().map(task_json).collect())))
}
pub async fn tasks_get(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    u.require("view_paperlesstask")?;
    let r = crate::sql::query("SELECT * FROM tasks WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(task_json(&r)))
}
pub async fn tasks_ack(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_paperlesstask")?;
    let ids: Vec<i64> = b["tasks"]
        .as_array()
        .ok_or_else(|| ApiError::bad("tasks required"))?
        .iter()
        .filter_map(|x| x.as_i64())
        .collect();
    let mut n = 0;
    for id in ids {
        n += crate::sql::query("UPDATE tasks SET acknowledged = 1 WHERE id = ?")
            .bind(id)
            .execute(&st.pool)
            .await?
            .rows_affected();
    }
    Ok(Json(json!({"result": n})))
}

// ---- trash ----------------------------------------------------------------------------------------------------
pub async fn trash_list(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let vis = u.visible("document", "d");
    let pg = page_params(&p);
    let all: Vec<i64> = crate::sql::scalar(format!("SELECT d.id FROM documents d WHERE d.deleted_at IS NOT NULL AND {vis} ORDER BY d.deleted_at DESC")).fetch_all(&st.pool).await?;
    let page_rows = crate::sql::query(format!("SELECT d.* FROM documents d WHERE d.deleted_at IS NOT NULL AND {vis} ORDER BY d.deleted_at DESC LIMIT {} OFFSET {}", pg.size, (pg.page - 1) * pg.size)).fetch_all(&st.pool).await?;
    let res =
        documents::docs_to_json(&st, &u, &page_rows, ver.0, false, &Default::default()).await?;
    Ok(Json(envelope(&h, &uri, &pg, all.len() as i64, all, res)?))
}
pub async fn trash_action(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let action = b["action"]
        .as_str()
        .ok_or_else(|| ApiError::bad("action required"))?;
    let mut ids: Vec<i64> = b["documents"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
        .unwrap_or_default();
    if ids.is_empty() {
        ids = crate::sql::scalar(format!(
            "SELECT d.id FROM documents d WHERE d.deleted_at IS NOT NULL AND {}",
            u.visible("document", "d")
        ))
        .fetch_all(&st.pool)
        .await?;
    }
    for id in ids {
        let Ok(_) = documents::load_row(&st, &u, id, true).await else {
            continue;
        };
        match action {
            "restore" => {
                crate::sql::query("UPDATE documents SET deleted_at = NULL WHERE id = ?")
                    .bind(id)
                    .execute(&st.pool)
                    .await?;
                crate::search::reindex_document(&st.pool, id).await?;
            }
            "empty" => crate::files::purge_document(&st, id).await?,
            _ => return Err(ApiError::bad("invalid action")),
        }
    }
    Ok(Json(json!({"result": "OK"})))
}

// ---- stubs for dropped features ----------------------------------------------------------------------------
pub async fn stub_list(st: &AppState, kind: &str) -> ApiResult<Json<Value>> {
    let rows = crate::sql::query("SELECT id, body FROM stub_objects WHERE kind = ? ORDER BY id")
        .bind(kind)
        .fetch_all(&st.pool)
        .await?;
    Ok(Json(simple_envelope(
        rows.iter()
            .map(|r| stub_body(r.get("id"), r.get("body")))
            .collect(),
    )))
}
fn stub_body(id: i64, body: &str) -> Value {
    let mut v: Value = serde_json::from_str(body).unwrap_or(json!({}));
    v["id"] = id.into();
    v
}
pub async fn stub_create(
    st: &AppState,
    kind: &str,
    b: Value,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let id = crate::sql::query("INSERT INTO stub_objects (kind, body) VALUES (?,?)")
        .bind(kind)
        .bind(b.to_string())
        .execute(&st.pool)
        .await?
        .last_insert_rowid();
    Ok((StatusCode::CREATED, Json(stub_body(id, &b.to_string()))))
}
pub async fn stub_get(st: &AppState, kind: &str, id: i64) -> ApiResult<Json<Value>> {
    let r = crate::sql::query("SELECT id, body FROM stub_objects WHERE kind = ? AND id = ?")
        .bind(kind)
        .bind(id)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(stub_body(r.get("id"), r.get("body"))))
}
pub async fn stub_patch(st: &AppState, kind: &str, id: i64, b: Value) -> ApiResult<Json<Value>> {
    let Json(mut cur) = stub_get(st, kind, id).await?;
    if let (Some(c), Some(n)) = (cur.as_object_mut(), b.as_object()) {
        for (k, v) in n {
            c.insert(k.clone(), v.clone());
        }
    }
    crate::sql::query("UPDATE stub_objects SET body = ? WHERE id = ?")
        .bind(cur.to_string())
        .bind(id)
        .execute(&st.pool)
        .await?;
    stub_get(st, kind, id).await
}
pub async fn stub_delete(st: &AppState, kind: &str, id: i64) -> ApiResult<StatusCode> {
    crate::sql::query("DELETE FROM stub_objects WHERE kind = ? AND id = ?")
        .bind(kind)
        .bind(id)
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

macro_rules! stub_routes {
    ($m:ident, $kind:expr) => {
        pub mod $m {
            use super::*;
            pub async fn list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
                stub_list(&st, $kind).await
            }
            pub async fn create(
                State(st): State<AppState>,
                _u: AuthUser,
                Json(b): Json<Value>,
            ) -> ApiResult<(StatusCode, Json<Value>)> {
                stub_create(&st, $kind, b).await
            }
            pub async fn get(
                State(st): State<AppState>,
                _u: AuthUser,
                Path(id): Path<i64>,
            ) -> ApiResult<Json<Value>> {
                stub_get(&st, $kind, id).await
            }
            pub async fn patch(
                State(st): State<AppState>,
                _u: AuthUser,
                Path(id): Path<i64>,
                Json(b): Json<Value>,
            ) -> ApiResult<Json<Value>> {
                stub_patch(&st, $kind, id, b).await
            }
            pub async fn delete(
                State(st): State<AppState>,
                _u: AuthUser,
                Path(id): Path<i64>,
            ) -> ApiResult<StatusCode> {
                stub_delete(&st, $kind, id).await
            }
        }
    };
}
stub_routes!(mail_accounts, "mail_account");
stub_routes!(mail_rules, "mail_rule");
stub_routes!(workflows, "workflow");
stub_routes!(workflow_triggers, "workflow_trigger");
stub_routes!(workflow_actions, "workflow_action");

pub async fn processed_mail() -> Json<Value> {
    Json(simple_envelope(vec![]))
}
pub async fn mail_test() -> Json<Value> {
    Json(json!({"success": false}))
}

pub async fn config_list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let stored: Option<String> =
        crate::sql::scalar("SELECT value FROM meta WHERE key = 'app_config'")
            .fetch_optional(&st.pool)
            .await?;
    let mut base = json!({"id": 1, "user_args": null, "barcode_tag_mapping": null, "output_type": "pdf", "pages": null, "language": st.cfg.ocr_language,
        "mode": "skip", "skip_archive_file": null, "image_dpi": null, "unpaper_clean": null, "deskew": true, "rotate_pages": true, "rotate_pages_threshold": null,
        "max_image_pixels": null, "color_conversion_strategy": null, "app_title": null, "app_logo": null, "barcodes_enabled": false, "barcode_enable_tiff_support": null,
        "barcode_string": null, "barcode_retain_split_pages": null, "barcode_enable_asn": null, "barcode_asn_prefix": null, "barcode_upscale": null, "barcode_dpi": null,
        "barcode_max_pages": null, "barcode_enable_tag": null});
    if let (Some(s), Some(o)) = (
        stored.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
        base.as_object_mut(),
    ) && let Some(m) = s.as_object()
    {
        for (k, v) in m {
            o.insert(k.clone(), v.clone());
        }
    }
    Ok(Json(json!([base])))
}
pub async fn config_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    if !u.is_superuser {
        return Err(ApiError::forbidden());
    }
    let Json(cur) = config_list(State(st.clone()), u).await?;
    let mut c = cur[0].clone();
    if let (Some(co), Some(bo)) = (c.as_object_mut(), b.as_object()) {
        for (k, v) in bo {
            if k != "id" {
                co.insert(k.clone(), v.clone());
            }
        }
    }
    crate::sql::query("INSERT INTO meta (key, value) VALUES ('app_config', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value").bind(c.to_string()).execute(&st.pool).await?;
    Ok(Json(c))
}
pub async fn config_get(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let Json(v) = config_list(State(st), u).await?;
    Ok(Json(v[0].clone()))
}
pub async fn remote_version(_u: AuthUser) -> Json<Value> {
    Json(json!({"version": "0.0.0", "update_available": false}))
}
pub async fn logs_list(_u: AuthUser) -> Json<Value> {
    Json(json!(["whitepaper"]))
}
pub async fn logs_get(_u: AuthUser, Path(_n): Path<String>) -> Json<Value> {
    Json(json!([]))
}

pub async fn global_search(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    let q = p.get1("query").unwrap_or("");
    let like = format!("%{}%", like_escape(q));
    let mut out = json!({"total": 0, "documents": [], "saved_views": [], "correspondents": [], "document_types": [], "storage_paths": [], "tags": [], "users": [], "groups": [], "custom_fields": [], "mail_accounts": [], "mail_rules": [], "workflows": []});
    if q.is_empty() {
        return Ok(Json(out));
    }
    let mut total = 0;
    if let Some(fts) = crate::search::to_fts_query(q) {
        let rows = crate::sql::query(format!("SELECT d.* FROM documents d JOIN (SELECT rowid AS rid, bm25(documents_fts) AS s FROM documents_fts WHERE documents_fts MATCH ?) x ON x.rid = d.id WHERE d.deleted_at IS NULL AND {} ORDER BY x.s LIMIT 5", u.visible("document", "d")))
            .bind(fts).fetch_all(&st.pool).await?;
        let docs =
            documents::docs_to_json(&st, &u, &rows, ver.0, false, &Default::default()).await?;
        total += docs.len();
        out["documents"] = Value::Array(docs);
    }
    for (key, table, kind) in [
        ("correspondents", "correspondents", "correspondent"),
        ("document_types", "document_types", "documenttype"),
        ("storage_paths", "storage_paths", "storagepath"),
        ("tags", "tags", "tag"),
    ] {
        let rows = crate::sql::query(format!(
            "SELECT t.id, t.name FROM {table} t WHERE t.name LIKE ? ESCAPE '\\' AND {} LIMIT 5",
            u.visible(kind, "t")
        ))
        .bind(&like)
        .fetch_all(&st.pool)
        .await?;
        total += rows.len();
        out[key] = Value::Array(
            rows.iter()
                .map(|r| json!({"id": r.get::<i64,_>("id"), "name": r.get::<String,_>("name")}))
                .collect(),
        );
    }
    out["total"] = total.into();
    Ok(Json(out))
}
pub async fn autocomplete(
    State(st): State<AppState>,
    _u: AuthUser,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    let limit = p.get1("limit").and_then(|v| v.parse().ok()).unwrap_or(10);
    Ok(Json(json!(
        crate::search::autocomplete(&st.pool, p.get1("term").unwrap_or(""), limit).await?
    )))
}

pub async fn bulk_edit_objects(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let ot = b["object_type"]
        .as_str()
        .ok_or_else(|| ApiError::bad("object_type required"))?;
    let (table, kind) = match ot {
        "tags" => ("tags", "tag"),
        "correspondents" => ("correspondents", "correspondent"),
        "document_types" => ("document_types", "documenttype"),
        "storage_paths" => ("storage_paths", "storagepath"),
        _ => return Err(ApiError::bad("invalid object_type")),
    };
    let ids: Vec<i64> = b["objects"]
        .as_array()
        .ok_or_else(|| ApiError::bad("objects required"))?
        .iter()
        .filter_map(|x| x.as_i64())
        .collect();
    match b["operation"].as_str() {
        Some("delete") => {
            u.require(&format!("delete_{kind}"))?;
            for id in ids {
                crate::sql::query(format!("DELETE FROM {table} WHERE id = ?"))
                    .bind(id)
                    .execute(&st.pool)
                    .await?;
            }
        }
        Some("set_permissions") => {
            u.require(&format!("change_{kind}"))?;
            for id in ids {
                if let Some(o) = b.get("owner") {
                    crate::sql::query(format!("UPDATE {table} SET owner_id = ? WHERE id = ?"))
                        .bind(o.as_i64())
                        .bind(id)
                        .execute(&st.pool)
                        .await?;
                }
                if let Some(sp) = b.get("permissions") {
                    set_perms(&st.pool, kind, id, sp).await?;
                }
            }
        }
        _ => return Err(ApiError::bad("invalid operation")),
    }
    Ok(Json(json!({"result": "OK"})))
}

pub async fn schema() -> Json<Value> {
    Json(
        json!({"openapi": "3.0.3", "info": {"title": "Paperless-ngx REST API (whitepaper)", "version": "9.0.0", "description": "whitepaper implements the paperless-ngx REST API."}, "paths": {}}),
    )
}
