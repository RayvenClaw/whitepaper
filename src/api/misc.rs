//! Auth, status, statistics, ui settings, profile, users/groups, custom fields, saved views, share links, tasks, trash, stubs.
use super::{ApiVersion, documents, util::*};
use crate::api::extract::{Fields, Json, Path};
use crate::{
    auth::{self, AuthUser},
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    Extension,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value, json};

// ---- token / profile --------------------------------------------------------------------
pub async fn token(
    State(st): State<AppState>,
    inside: Option<Extension<crate::phone::PhoneKey>>,
    Extension(from): Extension<crate::client::Client>,
    Fields(b): Fields,
) -> ApiResult<Json<Value>> {
    // The app signs in over mutual TLS where it can (src/phone.rs), and its token is then good for its key alone.
    // Otherwise it sends its public key along, which is of use if there is a phone port. Everyone else, and
    // apps that know nothing of this, get an ordinary token.
    let door = st.cfg.phone.as_ref();
    let phone = match (inside, door) {
        (Some(Extension(p)), _) => Some(p.key),
        (None, Some(_)) if !b["phone"].is_null() => Some(
            b["phone"]["key"]
                .as_str()
                .and_then(crate::enc::b64_decode)
                .and_then(|k| crate::phone::fingerprint(&k))
                .ok_or_else(|| ApiError::field("phone", "Not a P-256 public key."))?,
        ),
        _ => None,
    };
    let uid = super::account::check_credentials(&st, &from, &b).await?;
    if let Some(key) = phone {
        let server = crate::phone::server_fingerprint(&st.cfg)?;
        let name = b["phone"]["name"].as_str().unwrap_or("Phone");
        // with a phone port, that is where phones go, once they are approved
        let token = crate::phone::pair(&st.pool, uid, &key, name, door.is_none()).await?;
        let address = door.map(|d| &d.url);
        return Ok(Json(
            json!({"token": token, "phone": {"address": address, "key": server}}),
        ));
    }
    let key = issue_token(&st, uid).await?;
    Ok(Json(json!({"token": key})))
}

pub async fn phones_list(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let phones: Vec<Value> = crate::phone::list(&st.pool, Some(u.id))
        .await?
        .into_iter()
        .map(|p| json!({"id": p.id, "name": p.name, "key": p.key, "created": p.created, "last_used": p.last_used, "approved": p.approved}))
        .collect();
    let address = st.cfg.phone.as_ref().map(|d| &d.url);
    let key = crate::phone::server_fingerprint(&st.cfg)?;
    let code = crate::phone::code_of(&key);
    Ok(Json(
        json!({"address": address, "key": key, "code": code, "phones": phones}),
    ))
}

pub async fn phone_remove(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    match crate::phone::remove(&st.pool, Some(u.id), Some(&id)).await? {
        0 => Err(ApiError::not_found()),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

pub async fn issue_token(st: &AppState, uid: i64) -> ApiResult<String> {
    let key = auth::new_token();
    crate::sql::query("INSERT INTO tokens (key_hash, user_id, created) VALUES (?,?,?)")
        .bind(auth::token_hash(&key))
        .bind(uid)
        .bind(crate::sql::now())
        .execute(&st.pool)
        .await?;
    // Scripts may fetch a new one for every run; that must not sign out a phone that uses its own.
    let old = (chrono::Utc::now() - chrono::Duration::days(90)).to_rfc3339();
    crate::sql::query("DELETE FROM tokens WHERE user_id = ? AND max(created, last_used) < ? AND key_hash NOT IN (SELECT key_hash FROM tokens WHERE user_id = ? AND phone_key IS NULL ORDER BY max(created, last_used) DESC LIMIT 20)")
        .bind(uid)
        .bind(old)
        .bind(uid)
        .execute(&st.pool)
        .await?;
    Ok(key)
}

pub async fn profile(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let r = crate::sql::query("SELECT email, first_name, last_name FROM users WHERE id = ?")
        .bind(u.id)
        .fetch_one(&st.pool)
        .await?;
    Ok(Json(
        json!({"email": r.get::<String,_>("email"), "password": "**********", "first_name": r.get::<String,_>("first_name"), "last_name": r.get::<String,_>("last_name"),
        "auth_token": Value::Null, "social_accounts": [], "has_usable_password": true, "is_mfa_enabled": super::account::is_mfa_enabled(&st, u.id).await}),
    ))
}
pub async fn profile_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let b = person(b)?;
    for f in ["email", "first_name", "last_name"] {
        if let Some(v) = b[f].as_str() {
            crate::sql::query(format!("UPDATE users SET {f} = ? WHERE id = ?"))
                .bind(v)
                .bind(u.id)
                .execute(&st.pool)
                .await?;
        }
    }
    if let Some(pw) = new_password(&b) {
        let name: String = crate::sql::scalar("SELECT username FROM users WHERE id = ?")
            .bind(u.id)
            .fetch_one(&st.pool)
            .await?;
        super::account::validate_new_password(pw, &name)?;
        // The browser and our own app confirm the current password. Other API clients keep paperless-ngx behaviour:
        // they do not send one, but one that is sent must be right.
        if u.via_session || !b["current_password"].is_null() {
            let pw = b["current_password"].as_str().unwrap_or("");
            let wrong = ApiError::field("current_password", "Current password is incorrect.");
            super::account::confirm_password(&st, u.id, pw, wrong).await?;
        }
        crate::sql::query("UPDATE users SET password_hash = ? WHERE id = ?")
            .bind(auth::hash_password(pw)?)
            .bind(u.id)
            .execute(&st.pool)
            .await?;
        // a password change signs out every other browser session
        crate::sql::query("DELETE FROM sessions WHERE user_id = ? AND key_hash != ?")
            .bind(u.id)
            .bind(u.session_hash.clone().unwrap_or_default())
            .execute(&st.pool)
            .await?;
    }
    profile(State(st), u).await
}
pub async fn generate_token(
    State(st): State<AppState>,
    u: AuthUser,
    phone: Option<Extension<crate::phone::PhoneKey>>,
) -> ApiResult<Json<Value>> {
    // a phone that asks for this from its own settings stays signed in: its token works with its key only
    crate::sql::query("DELETE FROM tokens WHERE user_id = ? AND phone_key IS NOT ?")
        .bind(u.id)
        .bind(phone.map(|p| p.key.clone()).unwrap_or_default())
        .execute(&st.pool)
        .await?;
    Ok(Json(json!(issue_token(&st, u.id).await?)))
}

// ---- status / statistics / ui settings -----------------------------------------------------
pub async fn status(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    // where things are on the server is nothing for everybody
    if !u.is_staff && !u.is_superuser {
        return Err(ApiError::forbidden());
    }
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
        "pngx_version": st.cfg.compat_version, "whitepaper_version": st.cfg.version, "server_os": std::env::consts::OS, "install_type": "docker",
        "storage": {"total": total, "available": avail},
        "database": {"type": "sqlite", "url": st.cfg.db_path().display().to_string(), "status": "OK", "error": null,
            "migration_status": {"latest_migration": migs.map(|m| m.to_string()).unwrap_or_default(), "unapplied_migrations": []}},
        "tasks": {"redis_url": "internal://", "redis_status": "OK", "redis_error": null, "celery_status": "OK", "celery_url": "internal://",
            "celery_error": null, "index_status": "OK", "index_last_modified": crate::sql::now(), "index_error": null,
            "classifier_status": if classifier.is_some() { "OK" } else { "WARNING" }, "classifier_last_trained": classifier,
            "classifier_error": if classifier.is_some() { Value::Null } else { json!("No classifier training tasks found") }, "sanity_check_status": "WARNING", "sanity_check_last_run": null, "sanity_check_error": "No sanity check tasks found",
            "llmindex_status": "DISABLED", "llmindex_last_modified": null, "llmindex_error": null,
            "summary": {"days": 30, "total_count": 0, "pending_count": 0, "success_count": 0, "failure_count": 0}},
    })))
}

/// Bytes in total, and those still free for us.
fn disk_space(p: &std::path::Path) -> (u64, u64) {
    match rustix::fs::statvfs(p) {
        Ok(s) => (s.f_blocks * s.f_frsize, s.f_bavail * s.f_frsize),
        Err(_) => (0, 0),
    }
}

pub async fn statistics(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let vis = u.visible("document", "d");
    // all from one index, see migrations/0013
    let kinds = crate::sql::query(format!("SELECT mime_type, count(*) AS n, sum(length(content)) AS chars FROM documents d WHERE d.deleted_at IS NULL AND {vis} GROUP BY mime_type ORDER BY n DESC"))
        .fetch_all(&st.pool)
        .await?;
    let sum = |col: &str| kinds.iter().map(|r| r.get::<i64, _>(col)).sum::<i64>();
    let (total, chars) = (sum("n"), sum("chars"));
    let inbox_tags: Vec<i64> = crate::sql::scalar(format!(
        "SELECT id FROM tags t WHERE is_inbox_tag = 1 AND {}",
        u.visible("tag", "t")
    ))
    .fetch_all(&st.pool)
    .await?;
    let inbox: i64 = crate::sql::scalar(format!("SELECT count(*) FROM documents d WHERE d.deleted_at IS NULL AND {vis} AND d.id IN (SELECT document_id FROM document_tags WHERE tag_id IN (SELECT id FROM tags WHERE is_inbox_tag = 1))")).fetch_one(&st.pool).await?;
    let types: Vec<Value> = kinds
        .iter()
        .map(|r| json!({"mime_type": r.get::<String,_>("mime_type"), "mime_type_count": r.get::<i64,_>("n")}))
        .collect();
    let cnt = async |table: &str, kind: &str| {
        crate::sql::scalar::<i64>(format!(
            "SELECT count(*) FROM {table} t WHERE {}",
            u.visible(kind, "t")
        ))
        .fetch_one(&st.pool)
        .await
    };
    let asn: Option<i64> = crate::sql::scalar("SELECT max(archive_serial_number) FROM documents")
        .fetch_one(&st.pool)
        .await?;
    Ok(Json(
        json!({"documents_total": total, "documents_inbox": if inbox_tags.is_empty() { Value::Null } else { inbox.into() },
        "inbox_tag": inbox_tags.first(), "inbox_tags": if inbox_tags.is_empty() { Value::Null } else { json!(inbox_tags) }, "document_file_type_counts": types, "character_count": chars,
        "tag_count": cnt("tags", "tag").await?, "correspondent_count": cnt("correspondents", "correspondent").await?, "document_type_count": cnt("document_types", "documenttype").await?,
        "storage_path_count": cnt("storage_paths", "storagepath").await?, "current_asn": asn.unwrap_or(0)}),
    ))
}

pub async fn ui_settings(
    State(st): State<AppState>,
    u: AuthUser,
    h: HeaderMap,
) -> ApiResult<Response> {
    u.require("view_uisettings")?;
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
    let mut settings: Value = stored
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    // server-provided keys that clients read from `settings` (paperless-ngx UiSettingsView)
    settings["update_checking"]["backend_setting"] = "default".into();
    settings["trash_delay"] = st.cfg.empty_trash_delay_days().into();
    settings["version"] = st.cfg.compat_version.clone().into();
    // the archive's name is the server's, not the account's
    settings["app_title"] = app_config(&st).await?["app_title"].take();
    settings["app_logo"] = settings.get("app_logo").cloned().unwrap_or(Value::Null);
    settings["auditlog_enabled"] = true.into();
    settings["remote_ocr"] = json!({"configured": false, "mode": "always"});
    settings["email_enabled"] = false.into();
    settings["ai_enabled"] = false.into();
    // API v10 keeps dashboard/sidebar visibility of saved views in the UI settings
    if settings.get("saved_views").is_none() {
        let ids = |col: &'static str| {
            let st = st.clone();
            let vis = u.visible("savedview", "s");
            async move {
                crate::sql::scalar::<i64>(format!(
                    "SELECT id FROM saved_views s WHERE {col} = 1 AND {vis} ORDER BY id"
                ))
                .fetch_all(&st.pool)
                .await
            }
        };
        settings["saved_views"] = json!({"dashboard_views_visible_ids": ids("show_on_dashboard").await?, "sidebar_views_visible_ids": ids("show_in_sidebar").await?});
    }
    let groups: Vec<i64> = u.groups.clone();
    let mut user = json!({"id": u.id, "username": r.get::<String,_>("username"), "is_staff": u.is_staff, "is_superuser": u.is_superuser, "groups": groups});
    for (k, v) in [
        ("first_name", r.get::<String, _>("first_name")),
        ("last_name", r.get::<String, _>("last_name")),
    ] {
        if !v.is_empty() {
            user[k] = v.into();
        }
    }
    let mut resp = Json(
        json!({"user": user, "settings": settings, "permissions": perms, "about": {"version": st.cfg.version, "source": crate::version::SOURCE}}),
    )
    .into_response();
    // the web UI asks for this each time it is opened
    if let Some(c) = super::account::renewed_cookie(&u, &h) {
        resp.headers_mut().insert(header::SET_COOKIE, c);
    }
    Ok(resp)
}
pub async fn ui_settings_post(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("add_uisettings")?;
    let s = b.get("settings").cloned().unwrap_or(b);
    // anything else would take the place of all settings of the account
    if !s.is_object() {
        return Err(ApiError::field(
            "settings",
            "Expected a dictionary of items.",
        ));
    }
    crate::sql::query("INSERT INTO ui_settings (user_id, settings) VALUES (?,?) ON CONFLICT(user_id) DO UPDATE SET settings = excluded.settings")
        .bind(u.id).bind(s.to_string()).execute(&st.pool).await?;
    Ok(Json(json!({"success": true})))
}

pub const MODELS: &[&str] = &[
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

pub fn all_permissions() -> Vec<String> {
    MODELS
        .iter()
        .flat_map(|m| ["add", "change", "delete", "view"].map(|a| format!("{a}_{m}")))
        .collect()
}

/// The part of paperless-ngx a kind of object belongs to.
pub fn app_of(model: &str) -> &'static str {
    match model {
        "user" | "group" => "auth",
        "mailaccount" | "mailrule" => "paperless_mail",
        "applicationconfiguration" => "paperless",
        _ => "documents",
    }
}

/// `view_tag` as `documents.view_tag`, as permissions of groups are given.
fn with_app(permission: &str) -> String {
    let model = permission.split_once('_').map_or("", |p| p.1);
    format!("{}.{permission}", app_of(model))
}

// ---- users / groups ------------------------------------------------------------------------
fn user_row_json(
    r: &crate::sql::Row,
    groups: Vec<i64>,
    inherited: Vec<String>,
    mfa: bool,
) -> Value {
    json!({"id": r.get::<i64,_>("id"), "username": r.get::<String,_>("username"), "email": r.get::<String,_>("email"), "password": "**********",
        "first_name": r.get::<String,_>("first_name"), "last_name": r.get::<String,_>("last_name"), "date_joined": r.get::<String,_>("date_joined"),
        "is_staff": r.get::<i64,_>("is_staff") != 0, "is_active": r.get::<i64,_>("is_active") != 0, "is_superuser": r.get::<i64,_>("is_superuser") != 0,
        "groups": groups, "user_permissions": serde_json::from_str::<Value>(r.get::<&str,_>("permissions")).unwrap_or(json!([])),
        "inherited_permissions": inherited.iter().map(|p| with_app(p)).collect::<Vec<_>>(), "is_mfa_enabled": mfa})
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
    // permissions the user has only through its groups
    let mut inherited: Vec<String> = vec![];
    for gp in crate::sql::scalar::<String>("SELECT g.permissions FROM groups g JOIN user_groups ug ON ug.group_id = g.id WHERE ug.user_id = ?").bind(id).fetch_all(&st.pool).await? {
        inherited.extend(serde_json::from_str::<Vec<String>>(&gp).unwrap_or_default());
    }
    inherited.sort();
    inherited.dedup();
    let mfa = super::account::is_mfa_enabled(st, id).await;
    Ok(user_row_json(&r, g, inherited, mfa))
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
        crate::sql::scalar(format!(
            "SELECT id FROM users{w} ORDER BY username COLLATE names"
        )),
        &qb.binds,
    )
    .fetch_all(&st.pool)
    .await?;
    let mut out = vec![];
    for id in ids.iter().skip(pg.skip() as usize).take(pg.size as usize) {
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
/// The permissions in a JSON list (`["view_document", …]`); anything else counts as none.
fn perm_list(v: &Value) -> Vec<&str> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
        .unwrap_or_default()
}
/// Refuses permissions there are none of, except what an account or a group has already: a slip would grant nothing, and
/// nobody would notice.
fn known_perms(field: &str, wanted: &Value, current: &Value) -> ApiResult<()> {
    let list = wanted.as_array();
    if !wanted.is_null() && !list.is_some_and(|a| a.iter().all(Value::is_string)) {
        return Err(ApiError::field(field, "Expected a list of items."));
    }
    let (had, all) = (perm_list(current), all_permissions());
    match perm_list(wanted)
        .into_iter()
        .find(|p| !had.contains(p) && !all.iter().any(|a| a == p))
    {
        Some(p) => Err(ApiError::field(
            field,
            &format!("Object with codename={p} does not exist."),
        )),
        None => Ok(()),
    }
}
/// Refuses permissions in `wanted` that are new (not in `current`) and that `u` does not hold.
fn guard_grant(u: &AuthUser, wanted: &Value, current: &Value) -> ApiResult<()> {
    let had = perm_list(current);
    let missing: Vec<&str> = perm_list(wanted)
        .into_iter()
        .filter(|p| !had.contains(p) && !u.can(p))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(ApiError::Detail(
        StatusCode::FORBIDDEN,
        format!(
            "You can only grant permissions you have yourself (missing: {})",
            missing.join(", ")
        ),
    ))
}
/// Managing users must not be a way to gain anything: whoever is not a superuser cannot touch a
/// superuser, cannot give an account more than they have themselves, and cannot set the password of
/// an account that may do more than they may. `target` is `None` for a new account. What a client
/// sends back unchanged is always fine.
async fn guard_escalation(
    st: &AppState,
    u: &AuthUser,
    target: Option<i64>,
    b: &Value,
) -> ApiResult<()> {
    let refuse = |msg: &str| Err(ApiError::Detail(StatusCode::FORBIDDEN, msg.into()));
    let cur = match target {
        Some(id) => user_by_id(st, id).await?,
        None => Value::Null,
    };
    known_perms(
        "user_permissions",
        &b["user_permissions"],
        &cur["user_permissions"],
    )?;
    if u.is_superuser {
        return Ok(());
    }
    if cur["is_superuser"] == true {
        return refuse("Superusers can only be modified by other superusers");
    }
    if b["is_superuser"] == true {
        return refuse("Superuser status can only be granted by a superuser");
    }
    if b["is_staff"] == true && cur["is_staff"] != true && !u.is_staff {
        return refuse("Staff status can only be granted by staff");
    }
    guard_grant(u, &b["user_permissions"], &cur["user_permissions"])?;
    // A group carries permissions and the documents shared with it, so its members decide who joins.
    let in_groups = |v: &Value| -> Vec<i64> {
        v.as_array()
            .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
            .unwrap_or_default()
    };
    let had = in_groups(&cur["groups"]);
    if in_groups(&b["groups"])
        .iter()
        .any(|g| !had.contains(g) && !u.groups.contains(g))
    {
        return refuse("You can only add users to groups you belong to");
    }
    if target.is_some_and(|id| id != u.id) && new_password(b).is_some() {
        let more = perm_list(&cur["user_permissions"])
            .into_iter()
            .chain(
                perm_list(&cur["inherited_permissions"])
                    .into_iter()
                    .map(|p| p.rsplit('.').next().unwrap_or(p)),
            )
            .any(|p| !u.can(p));
        if more || (cur["is_staff"] == true && !u.is_staff) {
            return refuse(
                "You cannot set the password of a user who has permissions you do not have",
            );
        }
    }
    Ok(())
}
/// The password a request sets, if any: clients send an empty or masked one to keep it.
fn new_password(b: &Value) -> Option<&str> {
    b["password"]
        .as_str()
        .filter(|p| !p.is_empty() && !p.starts_with("***"))
}
/// The rule of Django, and so of paperless-ngx.
fn check_username(name: &str) -> ApiResult<()> {
    let ok = |c: char| c.is_alphanumeric() || "@.+-_".contains(c);
    if name.chars().count() > 150 {
        return Err(ApiError::field(
            "username",
            "Ensure this field has no more than 150 characters.",
        ));
    }
    if name.is_empty() || !name.chars().all(ok) {
        return Err(ApiError::field(
            "username",
            "Enter a valid username. This value may contain only letters, numbers, and @/./+/-/_ characters.",
        ));
    }
    Ok(())
}

/// Somebody has to be left who can manage users: without, only the server's console would help.
async fn guard_last_superuser(st: &AppState, id: i64) -> ApiResult<()> {
    let left: i64 = crate::sql::scalar(
        "SELECT count(*) FROM users WHERE is_superuser = 1 AND is_active = 1 AND id != ?",
    )
    .bind(id)
    .fetch_one(&st.pool)
    .await?;
    let own: i64 = crate::sql::scalar(
        "SELECT count(*) FROM users WHERE is_superuser = 1 AND is_active = 1 AND id = ?",
    )
    .bind(id)
    .fetch_one(&st.pool)
    .await?;
    if own > 0 && left == 0 {
        return Err(ApiError::bad(
            "This is the only active superuser. Make another account superuser first.",
        ));
    }
    Ok(())
}

/// What a request says about an account, in the form everything after this expects: names are texts, groups are numbers, and
/// what is yes or no is that. It has to come before the rights are looked at, or `"true"` would not be seen for what it is.
fn person(mut b: Value) -> ApiResult<Value> {
    obj(&b)?;
    for f in ["email", "first_name", "last_name"] {
        match &b[f] {
            Value::Null if b.get(f).is_none() => {}
            Value::Null => b[f] = "".into(),
            v => b[f] = text_in(f, v)?.into(),
        }
    }
    for f in ["username", "password"] {
        if !b[f].is_null() && !b[f].is_string() {
            return Err(ApiError::field(f, "Not a valid string."));
        }
    }
    for f in ["is_staff", "is_active", "is_superuser"] {
        if let Some(on) = flag_in(f, &b[f])? {
            b[f] = on.into();
        }
    }
    if b.get("groups").is_some() {
        b["groups"] = ids_in("groups", &b["groups"])?.into();
    }
    Ok(b)
}
async fn apply_user(st: &AppState, id: i64, b: &Value) -> ApiResult<()> {
    let now: String = crate::sql::scalar("SELECT username FROM users WHERE id = ?")
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
    let name = b["username"].as_str().filter(|n| *n != now);
    if let Some(n) = name {
        check_username(n)?;
    }
    if b["is_active"] == false || b["is_superuser"] == false {
        guard_last_superuser(st, id).await?;
    }
    let password = match new_password(b) {
        Some(pw) => {
            super::account::validate_new_password(pw, name.unwrap_or(&now))?;
            Some(auth::hash_password(pw)?)
        }
        None => None,
    };
    // all or nothing
    let mut tx = st.pool.begin().await?;
    for f in ["email", "first_name", "last_name"] {
        if let Some(v) = b[f].as_str() {
            crate::sql::query(format!("UPDATE users SET {f} = ? WHERE id = ?"))
                .bind(v)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    for f in ["is_staff", "is_active", "is_superuser"] {
        if let Some(v) = b[f].as_bool() {
            crate::sql::query(format!("UPDATE users SET {f} = ? WHERE id = ?"))
                .bind(v as i64)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    if let Some(n) = name {
        crate::sql::query("UPDATE users SET username = ? WHERE id = ?")
            .bind(n)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|_| {
                ApiError::field("username", "A user with that username already exists.")
            })?;
    }
    if let Some(hash) = password {
        crate::sql::query("UPDATE users SET password_hash = ? WHERE id = ?")
            .bind(hash)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        // an administrator resetting a password signs the user out everywhere
        crate::sql::query("DELETE FROM sessions WHERE user_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(p) = b["user_permissions"].as_array() {
        crate::sql::query("UPDATE users SET permissions = ? WHERE id = ?")
            .bind(Value::Array(p.clone()).to_string())
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(g) = b["groups"].as_array() {
        crate::sql::query("DELETE FROM user_groups WHERE user_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for gid in g.iter().filter_map(|x| x.as_i64()) {
            crate::sql::query("INSERT OR IGNORE INTO user_groups (user_id, group_id) VALUES (?,?)")
                .bind(id)
                .bind(gid)
                .execute(&mut *tx)
                .await
                .map_err(|_| {
                    ApiError::field(
                        "groups",
                        &format!("Invalid pk \"{gid}\" - object does not exist."),
                    )
                })?;
        }
    }
    tx.commit().await?;
    Ok(())
}
pub async fn users_create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    u.require("add_user")?;
    let b = person(b)?;
    guard_escalation(&st, &u, None, &b).await?;
    let un = b["username"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::field("username", "This field is required."))?;
    let pw = b["password"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::field("password", "This field is required."))?;
    check_username(un)?;
    super::account::validate_new_password(pw, un)?;
    let id = auth::create_user(&st.pool, un, pw, false)
        .await
        .map_err(|_| ApiError::field("username", "A user with that username already exists."))?;
    if let Err(e) = apply_user(&st, id, &b).await {
        // an account that lacks half of what was wanted would only be in the way of the next try
        crate::sql::query("DELETE FROM users WHERE id = ?")
            .bind(id)
            .execute(&st.pool)
            .await?;
        return Err(e);
    }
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
    let b = person(b)?;
    guard_escalation(&st, &u, Some(id), &b).await?;
    apply_user(&st, id, &b).await?;
    // apps included, unless it is the own password: that would end the client that is asking
    if id != u.id && new_password(&b).is_some() {
        crate::sql::query("DELETE FROM tokens WHERE user_id = ?")
            .bind(id)
            .execute(&st.pool)
            .await?;
    }
    Ok(Json(user_by_id(&st, id).await?))
}
pub async fn users_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_user")?;
    guard_escalation(&st, &u, Some(id), &Value::Null).await?;
    guard_last_superuser(&st, id).await?;
    crate::sql::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&st.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
fn group_json(r: &crate::sql::Row) -> Value {
    json!({"id": r.get::<i64,_>("id"), "name": r.get::<String,_>("name"), "permissions": serde_json::from_str::<Value>(r.get::<&str,_>("permissions")).unwrap_or(json!([]))})
}
pub async fn groups_list(
    State(st): State<AppState>,
    _u: AuthUser,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    let rows = crate::sql::query("SELECT * FROM groups ORDER BY name COLLATE names")
        .fetch_all(&st.pool)
        .await?;
    let pg = page_params(&p);
    let all: Vec<i64> = rows.iter().map(|r| r.get("id")).collect();
    let res = rows
        .iter()
        .skip(pg.skip() as usize)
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
    known_perms("permissions", &perms, &Value::Null)?;
    guard_grant(&u, &perms, &Value::Null)?;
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
    let Json(cur) = groups_get(State(st.clone()), u.clone(), Path(id)).await?;
    known_perms("permissions", &b["permissions"], &cur["permissions"])?;
    guard_grant(&u, &b["permissions"], &cur["permissions"])?;
    let name = b.get("name").map(name_in).transpose()?;
    let mut tx = st.pool.begin().await?;
    if let Some(n) = name {
        crate::sql::query("UPDATE groups SET name = ? WHERE id = ?")
            .bind(n)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|_| ApiError::field("name", "group with this name already exists."))?;
    }
    if let Some(p) = b.get("permissions").filter(|p| p.is_array()) {
        crate::sql::query("UPDATE groups SET permissions = ? WHERE id = ?")
            .bind(p.to_string())
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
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
/// Select options are `{id, label}` objects (API v7+); options sent without an id get a generated one.
fn normalize_extra(data_type: &str, extra: &Value) -> ApiResult<Option<Value>> {
    if data_type != "select" {
        return match extra {
            Value::Null => Ok(None),
            Value::Object(_) => Ok(Some(extra.clone())),
            _ => Err(ApiError::field(
                "extra_data",
                "Invalid data. Expected a dictionary.",
            )),
        };
    }
    let wrong = || {
        ApiError::field(
            "extra_data",
            "extra_data.select_options must be a valid list",
        )
    };
    let mut e = extra.clone();
    let options = e.get_mut("select_options").and_then(|o| o.as_array_mut());
    let options = options.filter(|o| !o.is_empty()).ok_or_else(wrong)?;
    for o in options {
        if let Value::String(label) = o {
            *o = json!({"label": label.clone()});
        }
        if o["label"].as_str().is_none_or(|l| l.trim().is_empty()) {
            return Err(wrong());
        }
        // another one would be another choice, and documents that have it would have none
        if !o["id"].is_string() && !o["id"].is_null() {
            return Err(wrong());
        }
        if o["id"].as_str().is_none_or(str::is_empty) {
            o["id"] = uuid::Uuid::new_v4().simple().to_string()[..22].into();
        }
    }
    Ok(Some(e))
}

/// Documents that have a value of this field: what they are found by changes with it.
async fn cf_documents(st: &AppState, id: i64) -> ApiResult<Vec<i64>> {
    Ok(
        crate::sql::scalar("SELECT document_id FROM custom_field_instances WHERE field_id = ?")
            .bind(id)
            .fetch_all(&st.pool)
            .await?,
    )
}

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
async fn cf_json(st: &AppState, r: &crate::sql::Row) -> ApiResult<Value> {
    let id: i64 = r.get("id");
    let n: i64 = crate::sql::scalar("SELECT count(*) FROM custom_field_instances i JOIN documents d ON d.id = i.document_id WHERE i.field_id = ? AND d.deleted_at IS NULL").bind(id).fetch_one(&st.pool).await?;
    let extra: Option<String> = r.get("extra_data");
    Ok(
        json!({"id": id, "name": r.get::<String,_>("name"), "data_type": r.get::<String,_>("data_type"),
        "extra_data": extra.and_then(|e| serde_json::from_str::<Value>(&e).ok()).unwrap_or(Value::Null), "document_count": n}),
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
        crate::sql::query(format!(
            "SELECT * FROM custom_fields{w} ORDER BY name COLLATE names"
        )),
        &qb.binds,
    )
    .fetch_all(&st.pool)
    .await?;
    let pg = page_params(&p);
    let mut res = vec![];
    for r in rows.iter().skip(pg.skip() as usize).take(pg.size as usize) {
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
    let extra = normalize_extra(dt, &b["extra_data"])?.map(|e| e.to_string());
    let id = crate::sql::query(
        "INSERT INTO custom_fields (name, data_type, extra_data, created) VALUES (?,?,?,?)",
    )
    .bind(name)
    .bind(dt)
    .bind(extra)
    .bind(crate::sql::now())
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
    let dt: Option<String> = crate::sql::scalar("SELECT data_type FROM custom_fields WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.pool)
        .await?;
    let dt = dt.ok_or_else(ApiError::not_found)?;
    let name = b.get("name").map(name_in).transpose()?;
    let extra = match b.get("extra_data") {
        Some(e) => Some(normalize_extra(&dt, e)?),
        None => None,
    };
    let mut tx = st.pool.begin().await?;
    if let Some(n) = name {
        crate::sql::query("UPDATE custom_fields SET name = ? WHERE id = ?")
            .bind(n)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|_| {
                ApiError::Fields(json!({"name": ["custom field with this name already exists."]}))
            })?;
    }
    if let Some(extra) = extra {
        crate::sql::query("UPDATE custom_fields SET extra_data = ? WHERE id = ?")
            .bind(extra.map(|e| e.to_string()))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if dt == "select" {
            // documents with an option that is gone have none
            crate::sql::query("UPDATE custom_field_instances SET value = 'null' WHERE field_id = ?1 AND json_valid(value) AND json_extract(value, '$') NOT IN (SELECT json_extract(o.value, '$.id') FROM custom_fields f, json_each(f.extra_data, '$.select_options') o WHERE f.id = ?1)")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    if dt == "select" && b.get("extra_data").is_some() {
        crate::search::reindex(&st.pool, &cf_documents(&st, id).await?).await?;
    }
    cf_get(State(st), u, Path(id)).await
}
pub async fn cf_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_customfield")?;
    let had = cf_documents(&st, id).await?;
    crate::sql::query("DELETE FROM custom_fields WHERE id = ?")
        .bind(id)
        .execute(&st.pool)
        .await?;
    crate::search::reindex(&st.pool, &had).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- saved views -------------------------------------------------------------------------------
fn sv_json(r: &crate::sql::Row, u: &AuthUser, ver: u32) -> Value {
    let owner: Option<i64> = r.get("owner_id");
    let mut v = json!({"id": r.get::<i64,_>("id"), "name": r.get::<String,_>("name"), "icon": r.get::<Option<String>,_>("icon").unwrap_or_else(|| "funnel".into()), "sort_field": r.get::<Option<String>,_>("sort_field"), "sort_reverse": r.get::<i64,_>("sort_reverse") != 0,
        "filter_rules": serde_json::from_str::<Value>(r.get::<&str,_>("filter_rules")).unwrap_or(json!([])), "page_size": r.get::<Option<i64>,_>("page_size"),
        "display_mode": r.get::<Option<String>,_>("display_mode"), "display_fields": r.get::<Option<String>,_>("display_fields").and_then(|s| serde_json::from_str::<Value>(&s).ok()),
        "owner": owner, "user_can_change": u.is_superuser || owner == Some(u.id)});
    // API v10 moved dashboard/sidebar visibility into the UI settings
    if ver < 10 {
        v["show_on_dashboard"] = (r.get::<i64, _>("show_on_dashboard") != 0).into();
        v["show_in_sidebar"] = (r.get::<i64, _>("show_in_sidebar") != 0).into();
    }
    v
}
pub async fn sv_list(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_savedview")?;
    let rows = crate::sql::query(format!(
        "SELECT * FROM saved_views s WHERE {} ORDER BY name COLLATE names",
        u.visible("savedview", "s")
    ))
    .fetch_all(&st.pool)
    .await?;
    let pg = page_params(&p);
    let mut res = vec![];
    for r in rows.iter().skip(pg.skip() as usize).take(pg.size as usize) {
        let mut v = sv_json(r, &u, ver.0);
        if p.flag("full_perms") {
            v["permissions"] = perms_json(&st.pool, "savedview", r.get("id")).await?;
        }
        res.push(v);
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
pub async fn sv_get(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    Path(id): Path<i64>,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    let mut v = sv_read(&st, &u, ver, id).await?;
    if p.flag("full_perms") {
        v["permissions"] = perms_json(&st.pool, "savedview", id).await?;
    }
    Ok(Json(v))
}
async fn sv_read(st: &AppState, u: &AuthUser, ver: ApiVersion, id: i64) -> ApiResult<Value> {
    u.require("view_savedview")?;
    let r = crate::sql::query(format!(
        "SELECT * FROM saved_views s WHERE id = ? AND {}",
        u.visible("savedview", "s")
    ))
    .bind(id)
    .fetch_optional(&st.pool)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok(sv_json(&r, u, ver.0))
}
/// The columns a request sets, all of them checked before one is written.
fn sv_columns(b: &Value) -> ApiResult<Map<String, Value>> {
    let mut out = Map::new();
    let wrong = |field: &str, what: &str| Err(ApiError::field(field, what));
    for (field, v) in obj(b)? {
        let v = match (field.as_str(), v) {
            ("name", v) => match text_in("name", v)?.trim() {
                "" => return wrong("name", "This field may not be blank."),
                n => json!(n),
            },
            ("display_mode", Value::String(m))
                if !["table", "smallCards", "largeCards"].contains(&m.as_str()) =>
            {
                return wrong("display_mode", &format!("\"{m}\" is not a valid choice."));
            }
            ("icon" | "sort_field" | "display_mode", Value::Null) => Value::Null,
            ("icon" | "sort_field" | "display_mode", v) => text_in(field, v)?.into(),
            ("show_on_dashboard" | "show_in_sidebar" | "sort_reverse", v) => match v.as_bool() {
                Some(on) => json!(i64::from(on)),
                None => return wrong(field, "Must be a valid boolean."),
            },
            ("page_size", Value::Null) => Value::Null,
            ("page_size", v) => match v.as_i64() {
                Some(n) if n >= 1 => json!(n),
                Some(_) => {
                    return wrong(field, "Ensure this value is greater than or equal to 1.");
                }
                None => return wrong(field, "A valid integer is required."),
            },
            ("display_fields", Value::Null) => Value::Null,
            ("display_fields", Value::Array(a)) if a.iter().all(Value::is_string) => {
                v.to_string().into()
            }
            ("display_fields", _) => return wrong(field, "Expected a list of items."),
            ("filter_rules", Value::Array(rules)) => {
                let mut kept = vec![];
                for r in rules {
                    let Some(kind) = r["rule_type"].as_i64().filter(|k| *k >= 0) else {
                        return wrong(field, "rule_type: A valid integer is required.");
                    };
                    let value = match &r["value"] {
                        Value::Null => Value::Null,
                        v => text_in(field, v)?.into(),
                    };
                    kept.push(json!({"rule_type": kind, "value": value}));
                }
                Value::Array(kept).to_string().into()
            }
            ("filter_rules", _) => return wrong(field, "Expected a list of items."),
            _ => continue,
        };
        out.insert(field.clone(), v);
    }
    Ok(out)
}
/// Writes what a request sets, of a view that is there. `owner` if it is to be changed.
async fn sv_write(
    tx: &mut crate::sql::Conn,
    id: i64,
    columns: Map<String, Value>,
    owner: Option<Option<i64>>,
    b: &Value,
) -> ApiResult<()> {
    if !columns.is_empty() {
        let sets: Vec<String> = columns
            .keys()
            .map(|c| format!("{c} = json_extract(?1, '$.{c}')"))
            .collect();
        crate::sql::query(format!(
            "UPDATE saved_views SET {} WHERE id = ?2",
            sets.join(", ")
        ))
        .bind(Value::Object(columns).to_string())
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(owner) = owner {
        crate::sql::query("UPDATE saved_views SET owner_id = ? WHERE id = ?")
            .bind(owner)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(sp) = b.get("set_permissions") {
        share(&mut *tx, "savedview", &[id], sp, false).await?;
    }
    Ok(())
}
pub async fn sv_create(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    Json(b): Json<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    u.require("add_savedview")?;
    let columns = sv_columns(&b)?;
    let Some(name) = columns.get("name").and_then(|n| n.as_str()) else {
        return Err(ApiError::field("name", "This field is required."));
    };
    let owner = match b.get("owner") {
        Some(o) => owner_in(&st.pool, o).await?,
        None => Some(u.id),
    };
    check_perms(&st.pool, b.get("set_permissions")).await?;
    let mut tx = st.pool.begin().await?;
    let id = crate::sql::query("INSERT INTO saved_views (name) VALUES (?)")
        .bind(name)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
    sv_write(&mut tx, id, columns, Some(owner), &b).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(sv_read(&st, &u, ver, id).await?)))
}
pub async fn sv_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    Path(id): Path<i64>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_savedview")?;
    sv_read(&st, &u, ver, id).await?;
    let can: i64 = crate::sql::scalar(format!(
        "SELECT count(*) FROM saved_views s WHERE id = ? AND {}",
        u.changeable("savedview", "s")
    ))
    .bind(id)
    .fetch_one(&st.pool)
    .await?;
    if can == 0 {
        return Err(ApiError::forbidden());
    }
    guard_sharing(&st.pool, &u, "savedview", "saved_views", id, &b).await?;
    let columns = sv_columns(&b)?;
    let owner = match b.get("owner") {
        Some(o) => Some(owner_in(&st.pool, o).await?),
        None => None,
    };
    check_perms(&st.pool, b.get("set_permissions")).await?;
    let mut tx = st.pool.begin().await?;
    sv_write(&mut tx, id, columns, owner, &b).await?;
    tx.commit().await?;
    Ok(Json(sv_read(&st, &u, ver, id).await?))
}
pub async fn sv_delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    u.require("delete_savedview")?;
    let n = crate::sql::query("DELETE FROM saved_views WHERE id = ? AND (owner_id = ? OR ?)")
        .bind(id)
        .bind(u.id)
        .bind(u.is_superuser as i64)
        .execute(&st.pool)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- share links ----------------------------------------------------------------------------------
fn sl_json(r: &crate::sql::Row) -> Value {
    json!({"id": r.get::<i64,_>("id"), "created": r.get::<String,_>("created"), "expiration": r.get::<Option<String>,_>("expiration"),
        "slug": r.get::<String,_>("slug"), "document": r.get::<i64,_>("document_id"), "document_title": r.get::<Option<String>,_>("document_title"), "file_version": r.get::<String,_>("file_version")})
}
/// When a link ends: RFC 3339, or as Django also takes it a date, or date and time, in UTC.
fn parse_expiration(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.to_utc());
    }
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, f) {
            return Some(t.and_utc());
        }
    }
    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    Some(d.and_time(chrono::NaiveTime::MIN).and_utc())
}
/// Refuses an end that could not be read later: such a link would have none.
fn checked_expiration(v: &Value) -> ApiResult<Option<&str>> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) if parse_expiration(s).is_some() => Ok(Some(s)),
        _ => Err(ApiError::field("expiration", "Datetime has wrong format.")),
    }
}
fn check_file_version(ver: &str) -> ApiResult<()> {
    if ["archive", "original"].contains(&ver) {
        return Ok(());
    }
    Err(ApiError::field(
        "file_version",
        &format!("\"{ver}\" is not a valid choice."),
    ))
}
pub async fn sl_list(
    State(st): State<AppState>,
    u: AuthUser,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_sharelink")?;
    let mut sql = "SELECT s.*, (SELECT title FROM documents d WHERE d.id = s.document_id) AS document_title FROM share_links s WHERE (owner_id = ? OR ?)".to_string();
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
    // a link gives the file to anyone, the one who makes it included
    u.require("view_document")?;
    let doc = id_in("document", &b["document"])?
        .ok_or_else(|| ApiError::field("document", "This field is required."))?;
    documents::load_row(&st, &u, doc, false).await?;
    let ver = match &b["file_version"] {
        Value::Null => "archive".into(),
        v => text_in("file_version", v)?,
    };
    check_file_version(&ver)?;
    let expiration = checked_expiration(&b["expiration"])?;
    let slug = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )[..50]
        .to_string();
    let id = crate::sql::query("INSERT INTO share_links (slug, document_id, created, expiration, file_version, owner_id) VALUES (?,?,?,?,?,?)")
        .bind(&slug).bind(doc).bind(crate::sql::now()).bind(expiration).bind(ver).bind(u.id).execute(&st.pool).await?.last_insert_rowid();
    let r = crate::sql::query("SELECT s.*, (SELECT title FROM documents d WHERE d.id = s.document_id) AS document_title FROM share_links s WHERE id = ?")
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
    let r = crate::sql::query("SELECT s.*, (SELECT title FROM documents d WHERE d.id = s.document_id) AS document_title FROM share_links s WHERE id = ? AND (owner_id = ? OR ?)")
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
    // answers 404 for a link of someone else, before anything is changed
    let _ = sl_get(State(st.clone()), u.clone(), Path(id)).await?;
    if let Some(v) = b["file_version"].as_str() {
        check_file_version(v)?;
    }
    if let Some(e) = b.get("expiration") {
        crate::sql::query("UPDATE share_links SET expiration = ? WHERE id = ?")
            .bind(checked_expiration(e)?)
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
    u.require("view_sharelink")?;
    documents::load_row(&st, &u, id, false).await?;
    // the links of others only for those who may change the document: a link outlives the permission to see it
    let rows = crate::sql::query(format!("SELECT s.*, (SELECT title FROM documents d WHERE d.id = s.document_id) AS document_title FROM share_links s WHERE document_id = ? AND (s.owner_id = ? OR EXISTS (SELECT 1 FROM documents d WHERE d.id = s.document_id AND {}))", u.changeable("document", "d")))
        .bind(id)
        .bind(u.id)
        .fetch_all(&st.pool)
        .await?;
    Ok(Json(Value::Array(rows.iter().map(sl_json).collect())))
}
pub async fn share_public(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    req: axum::extract::Request,
) -> ApiResult<Response> {
    let r = crate::sql::query("SELECT s.*, (SELECT title FROM documents d WHERE d.id = s.document_id) AS document_title FROM share_links s WHERE slug = ?")
        .bind(&slug)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if let Some(exp) = r.get::<Option<String>, _>("expiration")
        && parse_expiration(&exp).is_none_or(|e| e < chrono::Utc::now())
    {
        return Err(ApiError::not_found());
    }
    let admin = AuthUser {
        id: 0,
        is_superuser: true,
        is_staff: false,
        perms: Default::default(),
        groups: vec![],
        via_session: false,
        session_hash: None,
    };
    let f = documents::select_file(
        &st,
        &admin,
        r.get("document_id"),
        r.get::<String, _>("file_version") == "original",
        false,
    )
    .await?;
    let disposition = documents::disposition("attachment", &f.name);
    let r = crate::serve::file(
        req.method(),
        req.headers(),
        &f.path,
        &f.mime,
        &disposition,
        Some(&f.etag),
        false,
    )
    .await;
    let mut r = match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ApiError::not_found()),
        other => other?,
    };
    // meant for whoever has the link: a search engine that comes across it must not keep it
    let h = r.headers_mut();
    h.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    Ok(r)
}

// ---- tasks (API v10 shape; v9 keeps the legacy field names and an unpaginated list) ----------------
fn v9_status(s: &str) -> String {
    s.to_uppercase()
}

fn secs(a: Option<&str>, b: Option<&str>) -> Value {
    match (
        a.and_then(|x| chrono::DateTime::parse_from_rfc3339(x).ok()),
        b.and_then(|x| chrono::DateTime::parse_from_rfc3339(x).ok()),
    ) {
        (Some(a), Some(b)) => json!((b - a).num_milliseconds() as f64 / 1000.0),
        _ => Value::Null,
    }
}

fn task_json(r: &crate::sql::Row, ver: u32) -> Value {
    let status: String = r.get("status");
    let trigger: String = r.get("trigger_source");
    let task_type: String = r
        .get::<Option<String>, _>("task_name")
        .unwrap_or_else(|| "consume_file".into());
    let created: String = r.get("date_created");
    let started: Option<String> = r.get("date_started");
    let done: Option<String> = r.get("date_done");
    let related: Option<i64> = r.get("related_document");
    let result_data: Option<Value> = r
        .get::<Option<String>, _>("result_data")
        .and_then(|d| serde_json::from_str(&d).ok());
    if ver < 10 {
        let dup: Vec<Value> = result_data
            .as_ref()
            .and_then(|d| d.get("duplicate_of"))
            .cloned()
            .into_iter()
            .collect();
        let v9_type = match trigger.as_str() {
            "folder_consume" | "email_consume" | "system" => "auto_task",
            "scheduled" => "scheduled_task",
            _ => "manual_task",
        };
        return json!({"id": r.get::<i64,_>("id"), "task_id": r.get::<String,_>("task_id"), "task_name": task_type, "task_file_name": r.get::<Option<String>,_>("task_file_name"),
            "type": v9_type, "status": v9_status(&status), "date_created": created, "date_done": done, "result": r.get::<Option<String>,_>("result"),
            "acknowledged": r.get::<i64,_>("acknowledged") != 0, "related_document": related, "duplicate_documents": dup, "owner": r.get::<Option<i64>,_>("owner_id")});
    }
    let title = |s: &str| match s {
        "api_upload" => "API Upload".to_string(),
        "web_ui" => "Web UI".to_string(),
        "llm_index" => "LLM Index".to_string(),
        _ => s
            .split('_')
            .map(|w| {
                let mut c = w.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" "),
    };
    let st_lower = status.to_lowercase();
    // input mirrors what upstream records: file tasks carry filename, mime type and the upload overrides;
    // operations carry the operation name and document count
    let input = if r.get::<String, _>("type") == "bulk" {
        result_data.clone().unwrap_or_else(|| json!({}))
    } else {
        let payload: Value =
            serde_json::from_str(r.get::<&str, _>("payload")).unwrap_or(Value::Null);
        let mut input = json!({});
        if let Some(f) = r.get::<Option<String>, _>("task_file_name") {
            input["filename"] = f.clone().into();
            let ov = &payload["overrides"];
            let mut o = json!({"filename": f});
            if let Some(t) = ov["title"].as_str() {
                o["title"] = t.into();
            }
            if let Some(t) = ov["tags"].as_array() {
                o["tag_ids"] = t.clone().into();
            }
            if let Some(a) = ov["archive_serial_number"].as_i64() {
                o["asn"] = a.into();
            }
            for (k, name) in [
                ("correspondent", "correspondent_id"),
                ("document_type", "document_type_id"),
                ("storage_path", "storage_path_id"),
            ] {
                if let Some(v) = ov[k].as_i64() {
                    o[name] = v.into();
                }
            }
            if let Some(c) = ov["created"].as_str() {
                o["created"] = c.into();
            }
            if let Some(owner) = r.get::<Option<i64>, _>("owner_id") {
                o["owner_id"] = owner.into();
            }
            o["skip_asn_if_exists"] = false.into();
            o["remote_ocr"] = false.into();
            input["overrides"] = o;
        }
        if let Some(m) = payload["mime_type"].as_str() {
            input["mime_type"] = m.into();
        }
        input
    };
    json!({"id": r.get::<i64,_>("id"), "task_id": r.get::<String,_>("task_id"), "task_type": task_type, "task_type_display": title(&task_type),
        "trigger_source": trigger, "trigger_source_display": title(&trigger), "status": st_lower, "status_display": title(&st_lower),
        "date_created": created, "date_started": started, "date_done": done,
        "duration_seconds": secs(started.as_deref(), done.as_deref()), "wait_time_seconds": secs(Some(&created), started.as_deref()),
        "input_data": input, "result_data": result_data, "related_document_ids": related.into_iter().collect::<Vec<_>>(),
        "acknowledged": r.get::<i64,_>("acknowledged") != 0, "owner": r.get::<Option<i64>,_>("owner_id")})
}

fn task_filters(u: &AuthUser, p: &Params, ver: u32) -> Qb {
    let mut qb = Qb::default();
    if !u.is_staff && !u.is_superuser {
        qb.push("(owner_id IS NULL OR owner_id = ?)", vec![Bind::Int(u.id)]);
    }
    // given more than once: any of them
    for key in ["task_id", "status"] {
        let any: Vec<String> = p
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| match key {
                "status" => v.to_uppercase(),
                _ => v.clone(),
            })
            .collect();
        if !any.is_empty() {
            qb.push(
                format!("{key} {IN_IDS}"),
                vec![Bind::Text(json!(any).to_string())],
            );
        }
    }
    if let Some(v) = p.get1("is_complete") {
        qb.push(
            format!(
                "status {} ('SUCCESS','FAILURE','REVOKED')",
                if matches!(v, "true" | "1" | "True") {
                    "IN"
                } else {
                    "NOT IN"
                }
            ),
            vec![],
        );
    }
    if let Some(v) = p.get1("acknowledged") {
        qb.push(
            "acknowledged = ?",
            vec![Bind::Int(matches!(v, "true" | "1" | "True") as i64)],
        );
    }
    if ver >= 10 {
        if let Some(v) = p.get1("task_type") {
            qb.push("task_name = ?", vec![Bind::Text(v.into())]);
        }
        if let Some(v) = p.get1("trigger_source") {
            qb.push("trigger_source = ?", vec![Bind::Text(v.into())]);
        }
    } else {
        if let Some(v) = p.get1("task_name") {
            qb.push("task_name = ?", vec![Bind::Text(v.into())]);
        }
        if let Some(v) = p.get1("type") {
            let srcs: &[&str] = match v {
                "auto_task" => &["system", "email_consume", "folder_consume"],
                "scheduled_task" => &["scheduled"],
                "manual_task" => &["manual", "web_ui", "api_upload"],
                _ => &[],
            };
            if !srcs.is_empty() {
                qb.push(
                    format!(
                        "trigger_source IN ({})",
                        srcs.iter()
                            .map(|s| format!("'{s}'"))
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                    vec![],
                );
            }
        }
    }
    qb
}

pub async fn tasks_list(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    h: HeaderMap,
    uri: Uri,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_paperlesstask")?;
    let qb = task_filters(&u, &p, ver.0);
    let order = match p.get1("ordering") {
        Some("date_created") => "date_created ASC",
        Some("-date_done") => "date_done DESC",
        Some("date_done") => "date_done ASC",
        _ => "date_created DESC",
    };
    let w = qb.where_sql();
    if ver.0 < 10 {
        let rows = bind_all(
            crate::sql::query(format!("SELECT * FROM tasks{w} ORDER BY {order} LIMIT 500")),
            &qb.binds,
        )
        .fetch_all(&st.pool)
        .await?;
        return Ok(Json(Value::Array(
            rows.iter().map(|r| task_json(r, ver.0)).collect(),
        )));
    }
    let pg = page_params(&p);
    let all: Vec<i64> = bind_scalar(
        crate::sql::scalar(format!("SELECT id FROM tasks{w} ORDER BY {order}")),
        &qb.binds,
    )
    .fetch_all(&st.pool)
    .await?;
    let rows = bind_all(
        crate::sql::query(format!(
            "SELECT * FROM tasks{w} ORDER BY {order} LIMIT {} OFFSET {}",
            pg.size,
            pg.skip()
        )),
        &qb.binds,
    )
    .fetch_all(&st.pool)
    .await?;
    Ok(Json(envelope(
        &h,
        &uri,
        &pg,
        all.len() as i64,
        all,
        rows.iter().map(|r| task_json(r, ver.0)).collect(),
    )?))
}
pub async fn tasks_get(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    u.require("view_paperlesstask")?;
    let qb = task_filters(&u, &vec![], ver.0);
    let sql = format!(
        "SELECT * FROM tasks{}{}id = ?",
        qb.where_sql(),
        if qb.wheres.is_empty() {
            " WHERE "
        } else {
            " AND "
        }
    );
    let r = bind_all(crate::sql::query(sql), &qb.binds)
        .bind(id)
        .fetch_optional(&st.pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(task_json(&r, ver.0)))
}
pub async fn tasks_ack(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    u.require("change_paperlesstask")?;
    let qb = task_filters(&u, &vec![], 10);
    let all = flag_in("all", &b["all"])? == Some(true);
    let mut w = qb.wheres.clone();
    let mut binds = qb.binds.clone();
    if !all {
        let ids = ids_in("tasks", &b["tasks"])?;
        if ids.is_empty() {
            return Ok(Json(json!({"result": 0})));
        }
        w.push(format!("id {IN_IDS}"));
        binds.push(Bind::Text(id_list(&ids)));
    } else {
        w.push("acknowledged = 0".into());
    }
    let sql = format!(
        "UPDATE tasks SET acknowledged = 1 WHERE {}",
        if w.is_empty() {
            "1=1".to_string()
        } else {
            w.join(" AND ")
        }
    );
    let n = bind_all(crate::sql::query(sql), &binds)
        .execute(&st.pool)
        .await?
        .rows_affected();
    Ok(Json(json!({"result": n})))
}
pub async fn tasks_summary(
    State(st): State<AppState>,
    u: AuthUser,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_paperlesstask")?;
    let days: i64 = match p.get1("days") {
        Some(d) => d
            .parse()
            .ok()
            .filter(|d| *d > 0)
            .ok_or_else(|| ApiError::Fields(json!({"days": "Must be a positive integer."})))?,
        None => 30,
    }
    .min(365);
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
    let qb = task_filters(&u, &vec![], 10);
    let mut w = qb.wheres.clone();
    w.push("date_created >= ?".into());
    let mut binds = qb.binds.clone();
    binds.push(Bind::Text(cutoff));
    let sql = format!("SELECT * FROM tasks WHERE {}", w.join(" AND "));
    let rows = bind_all(crate::sql::query(sql), &binds)
        .fetch_all(&st.pool)
        .await?;
    let mut groups: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
    for r in &rows {
        let j = task_json(r, 10);
        groups
            .entry(j["task_type"].as_str().unwrap_or("").to_string())
            .or_default()
            .push(j);
    }
    let out: Vec<Value> = groups.into_iter().map(|(t, v)| {
        let cnt = |s: &str| v.iter().filter(|x| x["status"] == s).count();
        let avg = |k: &str| { let xs: Vec<f64> = v.iter().filter_map(|x| x[k].as_f64()).collect(); if xs.is_empty() { Value::Null } else { json!(xs.iter().sum::<f64>() / xs.len() as f64) } };
        let last = |k: &str, st: Option<&str>| v.iter().filter(|x| st.is_none_or(|s| x["status"] == s)).filter_map(|x| x[k].as_str()).max().map(|s| s.to_string());
        json!({"task_type": t, "total_count": v.len(), "pending_count": cnt("pending"), "success_count": cnt("success"), "failure_count": cnt("failure"),
            "avg_duration_seconds": avg("duration_seconds"), "avg_wait_time_seconds": avg("wait_time_seconds"), "last_run": last("date_created", None),
            "last_success": last("date_done", Some("success")), "last_failure": last("date_done", Some("failure"))})
    }).collect();
    Ok(Json(Value::Array(out)))
}
pub async fn tasks_status_counts(
    State(st): State<AppState>,
    u: AuthUser,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_paperlesstask")?;
    let mut p2 = p.clone();
    p2.retain(|(k, _)| k != "status" && k != "is_complete");
    let qb = task_filters(&u, &p2, 10);
    let w = qb.where_sql();
    let cnt = |cond: &'static str| {
        let sql = format!(
            "SELECT count(*) FROM tasks{}{}",
            if w.is_empty() && !cond.is_empty() {
                " WHERE "
            } else {
                &w
            },
            if cond.is_empty() {
                "".to_string()
            } else if w.is_empty() {
                cond.to_string()
            } else {
                format!(" AND {cond}")
            }
        );
        let binds = qb.binds.clone();
        let pool = st.pool.clone();
        async move {
            bind_scalar(crate::sql::scalar::<i64>(sql), &binds)
                .fetch_one(&pool)
                .await
        }
    };
    Ok(Json(
        json!({"all": cnt("").await?, "needs_attention": cnt("status IN ('FAILURE','REVOKED')").await?,
        "in_progress": cnt("status IN ('PENDING','STARTED')").await?, "completed": cnt("status = 'SUCCESS'").await?}),
    ))
}
pub async fn tasks_active(
    State(st): State<AppState>,
    u: AuthUser,
    Extension(ver): Extension<ApiVersion>,
) -> ApiResult<Json<Value>> {
    u.require("view_paperlesstask")?;
    let qb = task_filters(&u, &vec![], ver.0);
    let mut w = qb.wheres.clone();
    w.push("status IN ('PENDING','STARTED')".into());
    let rows = bind_all(
        crate::sql::query(format!(
            "SELECT * FROM tasks WHERE {} ORDER BY date_created DESC LIMIT 50",
            w.join(" AND ")
        )),
        &qb.binds,
    )
    .fetch_all(&st.pool)
    .await?;
    Ok(Json(Value::Array(
        rows.iter().map(|r| task_json(r, ver.0)).collect(),
    )))
}
pub async fn tasks_run(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    if !u.is_superuser {
        return Ok((StatusCode::FORBIDDEN, "Insufficient permissions").into_response());
    }
    let t = b["task_type"]
        .as_str()
        .ok_or_else(|| ApiError::Fields(json!({"task_type": ["This field is required."]})))?;
    match t {
        "train_classifier" => {
            let _ = crate::classifier::maybe_train(&st.pool).await;
        }
        "sanity_check" | "llm_index" => {}
        other => {
            return Ok((
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("Task type '{other}' cannot be manually triggered")})),
            )
                .into_response());
        }
    }
    let id = crate::ingest::record_done_task(&st, t, Some(u.id), "manual", json!({}), None).await?;
    Ok(Json(json!({"task_id": id})).into_response())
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
    let page = all.iter().skip(pg.skip() as usize).take(pg.size as usize);
    let page: Vec<i64> = page.copied().collect();
    let text = match p.flag("truncate_content") {
        true => documents::Text::Start,
        false => documents::Text::All,
    };
    let page_rows = documents::rows_in_order(&st, &page, text).await?;
    let res = documents::docs_to_json(
        &st,
        &u,
        &page_rows,
        ver.0,
        false,
        &Default::default(),
        false,
    )
    .await?;
    Ok(Json(envelope(&h, &uri, &pg, all.len() as i64, all, res)?))
}
pub async fn trash_action(
    State(st): State<AppState>,
    u: AuthUser,
    phone: Option<Extension<crate::phone::PhoneKey>>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    crate::phone::only_inside(&phone, b["action"] != "restore")?;
    u.require("delete_document")?;
    let action = b["action"].as_str().unwrap_or("");
    // whoever may delete a document may also take that back; deleting for good is up to the owner
    let allowed = if action == "empty" {
        u.owned("d")
    } else {
        u.changeable("document", "d")
    };
    let mut errors = serde_json::Map::new();
    if action != "restore" && action != "empty" {
        errors.insert(
            "action".into(),
            json!([format!("\"{action}\" is not a valid choice.")]),
        );
    }
    // without a list it is all of the trash, but a list with nothing in it is nothing, and one that is none is a mistake: a
    // lost selection must not end in deleting everything
    let ids = match b.get("documents") {
        Some(d) => ids_in("documents", d)?,
        None => {
            crate::sql::scalar(format!(
                "SELECT d.id FROM documents d WHERE d.deleted_at IS NOT NULL AND {allowed}"
            ))
            .fetch_all(&st.pool)
            .await?
        }
    };
    // every given document must be in the trash, and one the user may do this to
    let without = async |cond: &str| -> ApiResult<bool> {
        Ok(crate::sql::scalar::<i64>(format!(
            "SELECT count(*) FROM json_each(?) j WHERE NOT EXISTS (SELECT 1 FROM documents d WHERE d.id = j.value AND d.deleted_at IS NOT NULL AND {cond})"
        ))
        .bind(id_list(&ids))
        .fetch_one(&st.pool)
        .await?
            > 0)
    };
    if without(&u.visible("document", "d")).await? {
        errors.insert(
            "documents".into(),
            json!(["Some documents in the list have not yet been deleted."]),
        );
    }
    if !errors.is_empty() {
        return Err(ApiError::Fields(Value::Object(errors)));
    }
    if without(&allowed).await? {
        return Err(ApiError::forbidden());
    }
    if action == "restore" {
        crate::sql::query(format!(
            "UPDATE documents SET deleted_at = NULL WHERE id {IN_IDS}"
        ))
        .bind(id_list(&ids))
        .execute(&st.pool)
        .await?;
        crate::search::reindex(&st.pool, &ids).await?;
    } else {
        crate::files::purge_documents(&st, &ids).await?;
    }
    Ok(Json(json!({"result": "OK", "doc_ids": ids})))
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
/// Never answered, only replaced: what gives access to other services.
const SECRET_KEYS: &[&str] = &[
    "password",
    "refresh_token",
    "llm_embedding_api_key",
    "llm_api_key",
    "remote_ocr_api_key",
];
const MASK: &str = "**********";
fn mask_secrets(v: &mut Value) {
    for k in SECRET_KEYS {
        if let Some(s) = v.get_mut(*k)
            && s.as_str().is_some_and(|s| !s.is_empty())
        {
            *s = MASK.into();
        }
    }
}
/// A client that sends back what it was given does not mean the mask as the new value.
fn is_masked(key: &str, v: &Value) -> bool {
    SECRET_KEYS.contains(&key) && v.as_str().is_some_and(|s| s.starts_with("***"))
}
fn stub_body(id: i64, body: &str) -> Value {
    let mut v: Value = serde_json::from_str(body).unwrap_or(json!({}));
    if !v.is_object() {
        v = json!({});
    }
    v["id"] = id.into();
    mask_secrets(&mut v);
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
    let stored: Option<String> =
        crate::sql::scalar("SELECT body FROM stub_objects WHERE kind = ? AND id = ?")
            .bind(kind)
            .bind(id)
            .fetch_optional(&st.pool)
            .await?;
    let mut cur: Value = serde_json::from_str(&stored.ok_or_else(ApiError::not_found)?)?;
    if let (Some(c), Some(n)) = (cur.as_object_mut(), b.as_object()) {
        for (k, v) in n.iter().filter(|(k, v)| !is_masked(k, v)) {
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
    ($m:ident, $kind:expr, $perm:literal) => {
        pub mod $m {
            use super::*;
            pub async fn list(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
                u.require(concat!("view_", $perm))?;
                stub_list(&st, $kind).await
            }
            pub async fn create(
                State(st): State<AppState>,
                u: AuthUser,
                Json(b): Json<Value>,
            ) -> ApiResult<(StatusCode, Json<Value>)> {
                u.require(concat!("add_", $perm))?;
                stub_create(&st, $kind, b).await
            }
            pub async fn get(
                State(st): State<AppState>,
                u: AuthUser,
                Path(id): Path<i64>,
            ) -> ApiResult<Json<Value>> {
                u.require(concat!("view_", $perm))?;
                stub_get(&st, $kind, id).await
            }
            pub async fn patch(
                State(st): State<AppState>,
                u: AuthUser,
                Path(id): Path<i64>,
                Json(b): Json<Value>,
            ) -> ApiResult<Json<Value>> {
                u.require(concat!("change_", $perm))?;
                stub_patch(&st, $kind, id, b).await
            }
            pub async fn delete(
                State(st): State<AppState>,
                u: AuthUser,
                Path(id): Path<i64>,
            ) -> ApiResult<StatusCode> {
                u.require(concat!("delete_", $perm))?;
                stub_delete(&st, $kind, id).await
            }
        }
    };
}
stub_routes!(mail_accounts, "mail_account", "mailaccount");
stub_routes!(mail_rules, "mail_rule", "mailrule");
stub_routes!(workflows, "workflow", "workflow");
stub_routes!(workflow_triggers, "workflow_trigger", "workflow");
stub_routes!(workflow_actions, "workflow_action", "workflow");
stub_routes!(share_link_bundles, "share_link_bundle", "sharelink");
stub_routes!(ocr_templates, "ocr_template", "applicationconfiguration");

/// Render a storage-path template against a document (`POST /api/storage_paths/test/`).
pub async fn storage_path_test(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let path = b["path"]
        .as_str()
        .ok_or_else(|| ApiError::field("path", "This field is required."))?;
    let doc = b["document"]
        .as_i64()
        .ok_or_else(|| ApiError::field("document", "This field is required."))?;
    u.require("view_document")?;
    documents::load_row(&st, &u, doc, false).await?;
    let vars = crate::files::template_vars(&st, doc)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(json!(crate::files::render_template(path, &vars))))
}

pub async fn processed_mail_bulk_delete(_u: AuthUser) -> Json<Value> {
    Json(json!({"result": "OK", "deleted_mail_ids": []}))
}
pub async fn processed_mail_get(_u: AuthUser, Path(_id): Path<i64>) -> ApiError {
    ApiError::not_found()
}

/// `DELETE /api/config/{id}/`: back to the default configuration.
pub async fn config_reset(State(st): State<AppState>, u: AuthUser) -> ApiResult<StatusCode> {
    if !u.is_superuser {
        return Err(ApiError::forbidden());
    }
    crate::sql::query("DELETE FROM meta WHERE key = 'app_config'")
        .execute(&st.pool)
        .await?;
    st.cfg.choose(&Value::Null);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn release_notes(_u: AuthUser) -> Json<Value> {
    Json(json!([]))
}
pub async fn social_providers(_u: AuthUser) -> Json<Value> {
    Json(json!([]))
}

pub async fn processed_mail(_u: AuthUser) -> Json<Value> {
    Json(simple_envelope(vec![]))
}
pub async fn mail_test(_u: AuthUser) -> Json<Value> {
    Json(json!({"success": false}))
}

/// Every setting is null until an administrator sets it, as in paperless-ngx.
const CONFIG_KEYS: &[&str] = &[
    // environment variables in paperless-ngx, settings here
    "filename_format",
    "empty_trash_delay",
    "consumer_recursive",
    "consumer_subdirs_as_tags",
    // from here on as in paperless-ngx
    "user_args",
    "barcode_tag_mapping",
    "llm_embedding_api_key",
    "llm_api_key",
    "remote_ocr_api_key",
    "output_type",
    "pages",
    "language",
    "mode",
    "archive_file_generation",
    "image_dpi",
    "unpaper_clean",
    "deskew",
    "rotate_pages",
    "rotate_pages_threshold",
    "max_image_pixels",
    "color_conversion_strategy",
    "app_title",
    "app_logo",
    "barcodes_enabled",
    "barcode_enable_tiff_support",
    "barcode_string",
    "barcode_retain_split_pages",
    "barcode_enable_asn",
    "barcode_asn_prefix",
    "barcode_upscale",
    "barcode_dpi",
    "barcode_max_pages",
    "barcode_enable_tag",
    "barcode_tag_split",
    "barcode_store_values",
    "remote_ocr_engine",
    "remote_ocr_endpoint",
    "remote_ocr_mode",
    "ai_enabled",
    "llm_embedding_backend",
    "llm_embedding_model",
    "llm_embedding_endpoint",
    "llm_embedding_chunk_size",
    "llm_context_size",
    "llm_backend",
    "llm_model",
    "llm_endpoint",
    "llm_output_language",
    "llm_request_timeout",
];

/// Facts for the settings page, answered to administrators and never stored.
const CONFIG_FACTS: &[&str] = &["environment", "ocr_languages"];

async fn installed_languages() -> Option<Vec<String>> {
    static KNOWN: tokio::sync::OnceCell<Vec<String>> = tokio::sync::OnceCell::const_new();
    let found = KNOWN.get_or_try_init(|| async {
        let mut l = tokio::task::spawn_blocking(crate::ocr::installed_languages).await??;
        // finds out which way up a page is, reads nothing
        l.retain(|l| l != "osd");
        anyhow::Ok(l)
    });
    found.await.ok().cloned()
}
async fn config_answer(st: &AppState, u: &AuthUser, mut c: Value) -> Value {
    mask_secrets(&mut c);
    if u.is_superuser {
        c["environment"] = st.cfg.environment();
        c["ocr_languages"] = json!(installed_languages().await);
    }
    c
}
pub async fn config_list(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let c = app_config(&st).await?;
    Ok(Json(json!([config_answer(&st, &u, c).await])))
}
/// Lets the stored configuration take effect; call it once the database is open.
pub async fn load_config(st: &AppState) -> anyhow::Result<()> {
    let stored = stored_config(st).await?;
    st.cfg.choose(&stored.unwrap_or_default());
    Ok(())
}
async fn stored_config(st: &AppState) -> anyhow::Result<Option<Value>> {
    let stored: Option<String> =
        crate::sql::scalar("SELECT value FROM meta WHERE key = 'app_config'")
            .fetch_optional(&st.pool)
            .await?;
    Ok(stored.and_then(|s| serde_json::from_str(&s).ok()))
}
/// The configuration with its secrets.
async fn app_config(st: &AppState) -> ApiResult<Value> {
    let stored = stored_config(st).await?;
    // every setting is null until an administrator sets it (values then override the environment/defaults), as in paperless-ngx
    let mut base = json!({"id": 1, "externally_configured_variables": ["PAPERLESS_OCR_LANGUAGE", "PAPERLESS_OCR_MODE", "PAPERLESS_DATA_DIR", "PAPERLESS_MEDIA_ROOT", "PAPERLESS_CONSUMPTION_DIR"]});
    for k in CONFIG_KEYS {
        base[*k] = Value::Null;
    }
    if let (Some(s), Some(o)) = (stored, base.as_object_mut())
        && let Some(m) = s.as_object()
    {
        for (k, v) in m {
            o.insert(k.clone(), v.clone());
        }
    }
    Ok(base)
}
pub async fn config_patch(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    if !u.is_superuser {
        return Err(ApiError::forbidden());
    }
    // read, changed and written back as one step: the settings page sends each choice by itself
    static CHANGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = CHANGING.lock().await;
    let mut c = app_config(&st).await?;
    if let (Some(co), Some(bo)) = (c.as_object_mut(), b.as_object()) {
        let languages = installed_languages().await;
        for (k, v) in bo {
            if k == "id" || CONFIG_FACTS.contains(&k.as_str()) || is_masked(k, v) {
                continue;
            }
            // what is there already may stay: a client sends back everything it was given
            if co.get(k) != Some(v) {
                crate::config::check_choice(k, v, languages.as_deref())
                    .map_err(|e| ApiError::field(k, &e))?;
            }
            co.insert(k.clone(), v.clone());
        }
    }
    crate::sql::query("INSERT INTO meta (key, value) VALUES ('app_config', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value").bind(c.to_string()).execute(&st.pool).await?;
    st.cfg.choose(&c);
    Ok(Json(config_answer(&st, &u, c).await))
}
pub async fn config_get(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let Json(v) = config_list(State(st), u).await?;
    Ok(Json(v[0].clone()))
}
pub async fn remote_version(_u: AuthUser) -> Json<Value> {
    Json(json!({"version": "v3.6.0", "update_available": false}))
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
) -> ApiResult<Response> {
    let q = p.get1("query").unwrap_or("");
    let like = format!("%{}%", like_escape(q));
    let mut out = json!({"total": 0, "documents": [], "saved_views": [], "correspondents": [], "document_types": [], "storage_paths": [], "tags": [], "users": [], "groups": [], "custom_fields": [], "mail_accounts": [], "mail_rules": [], "workflows": []});
    if q.chars().count() < 3 {
        return Ok((
            StatusCode::BAD_REQUEST,
            "Query must be at least 3 characters",
        )
            .into_response());
    }
    use crate::search::{Search, WITHOUT};
    let mut total = 0;
    if u.can("view_document")
        && let Some(search) = crate::search::to_fts_query(q)
    {
        let (from, fts) = match search {
            Search::For(e) => ("JOIN (SELECT rowid AS rid, bm25(documents_fts) AS s FROM documents_fts WHERE documents_fts MATCH ?) x ON x.rid = d.id WHERE d.deleted_at IS NULL".to_string(), e),
            // nothing found says how well it fits: the latest ones
            Search::Without(e) => (format!("JOIN (SELECT 0 AS s) x WHERE {WITHOUT} AND d.deleted_at IS NULL"), e),
        };
        let rows = crate::sql::query(format!(
            "SELECT d.* FROM documents d {from} AND {} ORDER BY x.s, d.created DESC, d.id DESC LIMIT 5",
            u.visible("document", "d")
        ))
        .bind(fts)
        .fetch_all(&st.pool)
        .await?;
        let docs =
            documents::docs_to_json(&st, &u, &rows, ver.0, false, &Default::default(), false)
                .await?;
        total += docs.len();
        out["documents"] = Value::Array(docs);
    }
    for (key, table, kind) in [
        ("correspondents", "correspondents", "correspondent"),
        ("document_types", "document_types", "documenttype"),
        ("storage_paths", "storage_paths", "storagepath"),
        ("tags", "tags", "tag"),
    ] {
        if !u.can(&format!("view_{kind}")) {
            continue;
        }
        let rows = crate::sql::query(format!(
            "SELECT t.id, t.name, t.\"match\" AS m, t.matching_algorithm, t.is_insensitive, t.owner_id FROM {table} t WHERE t.name LIKE ? ESCAPE '\\' AND {} LIMIT 5",
            u.visible(kind, "t")
        ))
        .bind(&like)
        .fetch_all(&st.pool)
        .await?;
        total += rows.len();
        out[key] = Value::Array(
            rows.iter()
                .map(|r| {
                    let (owner, name): (Option<i64>, String) = (r.get("owner_id"), r.get("name"));
                    json!({"id": r.get::<i64,_>("id"), "slug": slugify(&name), "name": name, "match": r.get::<String,_>("m"), "matching_algorithm": r.get::<i64,_>("matching_algorithm"),
                           "is_insensitive": r.get::<i64,_>("is_insensitive") != 0, "owner": owner, "user_can_change": u.is_superuser || owner == Some(u.id)})
                })
                .collect(),
        );
    }
    out["total"] = total.into();
    Ok(Json(out).into_response())
}
pub async fn autocomplete(
    State(st): State<AppState>,
    u: AuthUser,
    Query(p): Query<Params>,
) -> ApiResult<Json<Value>> {
    u.require("view_document")?;
    let limit = p.get1("limit").and_then(|v| v.parse().ok()).unwrap_or(10);
    Ok(Json(json!(
        crate::search::autocomplete(&st.pool, &u, p.get1("term").unwrap_or(""), limit).await?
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
    let entity = match ot {
        "tags" => super::entities::TAGS,
        "correspondents" => super::entities::CORRESPONDENTS,
        "document_types" => super::entities::DOCUMENT_TYPES,
        "storage_paths" => super::entities::STORAGE_PATHS,
        _ => {
            return Err(ApiError::field(
                "object_type",
                &format!("\"{ot}\" is not a valid choice."),
            ));
        }
    };
    let (table, kind) = (entity.table, entity.kind);
    // all or nothing: every existing object must be one the user may do this to
    let (allowed, perm) = match b["operation"].as_str() {
        Some("delete") => (u.changeable(kind, "t"), format!("delete_{kind}")),
        Some("set_permissions") => (u.owned("t"), format!("change_{kind}")),
        _ => return Err(ApiError::bad("invalid operation")),
    };
    u.require(&perm)?;
    let mut ids: Vec<i64> = vec![];
    for id in ids_in("objects", &b["objects"])? {
        let ok: Option<i64> =
            crate::sql::scalar(format!("SELECT {allowed} FROM {table} t WHERE t.id = ?"))
                .bind(id)
                .fetch_optional(&st.pool)
                .await?;
        match ok {
            Some(0) => return Err(ApiError::forbidden()),
            Some(_) if !ids.contains(&id) => ids.push(id),
            _ => {}
        }
    }
    match b["operation"].as_str() {
        Some("delete") => {
            for id in ids {
                entity.delete(&st, &u, id).await?;
            }
        }
        _ => {
            check_perms(&st.pool, b.get("permissions")).await?;
            let owner = match b.get("owner") {
                Some(o) => Some(owner_in(&st.pool, o).await?),
                None => None,
            };
            for id in ids {
                if let Some(o) = owner {
                    crate::sql::query(format!("UPDATE {table} SET owner_id = ? WHERE id = ?"))
                        .bind(o)
                        .bind(id)
                        .execute(&st.pool)
                        .await?;
                }
                if let Some(sp) = b.get("permissions") {
                    set_perms(&st.pool, kind, id, sp).await?;
                }
            }
        }
    }
    Ok(Json(json!({"result": "OK"})))
}

pub async fn schema() -> Json<Value> {
    Json(
        json!({"openapi": "3.0.3", "info": {"title": "Paperless-ngx REST API (whitepaper)", "version": "9.0.0", "description": "whitepaper implements the paperless-ngx REST API."}, "paths": {}}),
    )
}
