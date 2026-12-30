//! paperless-ngx compatible REST API.
pub mod account;
pub mod backup;
pub mod bulk;
pub mod compose;
pub mod docs_query;
pub mod documents;
pub mod entities;
pub mod extract;
pub mod import;
pub mod misc;
pub mod util;

use crate::{
    auth::AuthUser,
    client::Client,
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    Router,
    extract::{DefaultBodyLimit, Multipart, Request, State, multipart::MultipartRejection},
    http::{HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::Response,
    routing::{any, delete, get, post, put},
};
use extract::{Json, Path};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
pub struct ApiVersion(pub u32);
pub const MAX_API_VERSION: u32 = 10;
/// Version served when the client does not send `Accept: ...; version=N` (as upstream).
pub const DEFAULT_API_VERSION: u32 = 10;

/// Negotiates `Accept: application/json; version=N` and stamps X-Api-Version / X-Version.
async fn version_layer(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let requested = req
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .and_then(|a| {
            a.split(';').skip(1).find_map(|p| {
                p.trim()
                    .strip_prefix("version=")
                    .and_then(|v| v.trim().parse::<u32>().ok())
            })
        });
    let ver = requested.unwrap_or(DEFAULT_API_VERSION);
    if ver == 0 || ver > MAX_API_VERSION {
        let mut r = Response::new(axum::body::Body::from(
            json!({"detail": "Invalid version in \"Accept\" header."}).to_string(),
        ));
        *r.status_mut() = StatusCode::NOT_ACCEPTABLE;
        r.headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        return r;
    }
    req.extensions_mut().insert(ApiVersion(ver));
    let from = Client::of(req.extensions(), req.headers());
    req.extensions_mut().insert(from);
    let asked = (req.method().clone(), req.uri().clone());
    let started = std::time::Instant::now();
    let mut resp = to_the_end(req, next).await;
    log_slow(&asked.0, &asked.1, started.elapsed());
    let h = resp.headers_mut();
    h.insert("x-api-version", HeaderValue::from(ver));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // answers are about somebody's documents and change at any time: neither the browser nor anything in between keeps them.
    // Files say themselves for how long they are good.
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    if let Ok(v) = HeaderValue::from_str(&st.cfg.compat_version) {
        h.insert("x-version", v);
    }
    if let Ok(v) = HeaderValue::from_str(st.cfg.version) {
        h.insert("x-whitepaper-version", v);
    }
    resp
}

/// Runs a request that changes something to its end, also when whoever asked is gone meanwhile (a closed tab, a phone that lost
/// its connection). What waits for a request is dropped along with its connection, and a change would stop halfway: written, but
/// not in the search index, or under its old file name.
async fn to_the_end(req: Request, next: Next) -> Response {
    use tracing::Instrument;
    if req.method().is_safe() {
        return next.run(req).await;
    }
    let work = async move { next.run(req).await }.in_current_span();
    match tokio::spawn(work).await {
        Ok(resp) => resp,
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        // the server is stopping
        Err(_) => {
            let mut r = Response::default();
            *r.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
            r
        }
    }
}

/// Requests that take longer are worth a look.
const SLOW: std::time::Duration = std::time::Duration::from_millis(500);
/// Names what was slow by the names of its parameters: what somebody searched for is nothing for a log.
fn log_slow(method: &Method, uri: &Uri, took: std::time::Duration) {
    // how long these take is up to the connection
    let upload = ["/post_document/", "/import/upload/"];
    if took < SLOW || upload.iter().any(|p| uri.path().ends_with(p)) {
        return;
    }
    let names: Vec<String> = util::url_pairs(uri.query().unwrap_or(""))
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    tracing::warn!(target: "whitepaper::slow", "{method} {} ({}) took {} ms", uri.path(), names.join(", "), took.as_millis());
}

/// An uploaded file that is removed again unless it was handed over: an upload can break off at any point.
struct Upload(Option<std::path::PathBuf>);
impl Drop for Upload {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

async fn post_document(
    State(st): State<AppState>,
    u: AuthUser,
    mp: Result<Multipart, MultipartRejection>,
) -> ApiResult<Json<Value>> {
    u.require("add_document")?;
    let mut mp = mp.map_err(|e| ApiError::Detail(e.status(), e.body_text()))?;
    let dir = st.cfg.data_dir.join("tmp");
    tokio::fs::create_dir_all(&dir).await?;
    let mut file: Option<(std::path::PathBuf, String, Upload)> = None;
    let mut ov = json!({});
    let mut tags: Vec<i64> = vec![];
    let mut from_webui = false;
    let mut cfs: Vec<Value> = vec![];
    while let Some(mut field) = mp
        .next_field()
        .await
        .map_err(|e| ApiError::bad(e.to_string()))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == "document" {
            let fname = field.file_name().unwrap_or("document").to_string();
            let path = dir.join(uuid::Uuid::new_v4().to_string());
            let guard = Upload(Some(path.clone()));
            let mut f = tokio::fs::File::create(&path).await?;
            while let Some(chunk) = field
                .chunk()
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?
            {
                tokio::io::AsyncWriteExt::write_all(&mut f, &chunk).await?;
            }
            tokio::io::AsyncWriteExt::flush(&mut f).await?;
            file = Some((path, fname, guard));
            continue;
        }
        let text = field
            .text()
            .await
            .map_err(|e| ApiError::bad(e.to_string()))?;
        match name.as_str() {
            "tags" => tags.extend(text.split(',').filter_map(|x| x.trim().parse::<i64>().ok())),
            "custom_fields" => {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    cfs.push(v)
                } else if let Ok(i) = text.trim().parse::<i64>() {
                    cfs.push(json!(i))
                }
            }
            "from_webui" => from_webui = matches!(text.as_str(), "true" | "True" | "1"),
            "title" | "created" => ov[&name] = Value::String(text),
            "correspondent" | "document_type" | "storage_path" | "archive_serial_number" => {
                if let Ok(i) = text.trim().parse::<i64>() {
                    ov[&name] = json!(i)
                } else if !text.trim().is_empty() {
                    return Err(ApiError::field(&name, "A valid integer is required."));
                }
            }
            _ => {}
        }
    }
    let (path, fname, mut guard) =
        file.ok_or_else(|| ApiError::field("document", "No file was submitted."))?;
    // unsupported types are refused up front, with upstream's message
    let head = {
        let mut buf = [0u8; 4096];
        let n = std::io::Read::read(&mut std::fs::File::open(&path)?, &mut buf).unwrap_or(0);
        buf[..n].to_vec()
    };
    if crate::ingest::sniff_mime(&head, &fname).is_none() {
        let guessed = crate::mime::from_path(&fname);
        return Err(ApiError::field(
            "document",
            &format!("File type {guessed} not supported"),
        ));
    }
    if !tags.is_empty() {
        ov["tags"] = json!(tags);
    }
    if !cfs.is_empty() {
        // either a list of ids, or a list of objects/an object of id -> value
        let mut obj = serde_json::Map::new();
        for c in cfs {
            match c {
                Value::Number(n) => {
                    obj.insert(n.to_string(), Value::Null);
                }
                Value::Object(o) => obj.extend(o),
                Value::Array(a) => {
                    for x in a {
                        if let Some(i) = x.as_i64() {
                            obj.insert(i.to_string(), Value::Null);
                        }
                    }
                }
                _ => {}
            }
        }
        for (id, v) in &obj {
            let kind: Option<String> =
                crate::sql::scalar("SELECT data_type FROM custom_fields WHERE id = ?")
                    .bind(id.parse::<i64>().unwrap_or(-1))
                    .fetch_optional(&st.pool)
                    .await?;
            if let Some(kind) = kind {
                documents::validate_cf(&kind, v)?;
            }
        }
        ov["custom_fields"] = Value::Object(obj);
    }
    let id = crate::ingest::enqueue_file(
        &st,
        &path,
        &fname,
        Some(u.id),
        ov,
        true,
        if from_webui { "web_ui" } else { "api_upload" },
    )
    .await?;
    guard.0 = None;
    Ok(Json(Value::String(id)))
}

async fn api_root(_u: AuthUser) -> Json<Value> {
    let b = "/api";
    Json(
        json!({"correspondents": format!("{b}/correspondents/"), "document_types": format!("{b}/document_types/"), "documents": format!("{b}/documents/"),
        "logs": format!("{b}/logs/"), "tags": format!("{b}/tags/"), "saved_views": format!("{b}/saved_views/"), "storage_paths": format!("{b}/storage_paths/"),
        "mail_accounts": format!("{b}/mail_accounts/"), "mail_rules": format!("{b}/mail_rules/"), "share_links": format!("{b}/share_links/"),
        "workflows": format!("{b}/workflows/"), "custom_fields": format!("{b}/custom_fields/"), "tasks": format!("{b}/tasks/")}),
    )
}

async fn doc_root(
    u: AuthUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    documents::load_row(&st, &u, id, false).await?;
    Ok(Json(json!({"root_id": id})))
}

macro_rules! entity {
    ($r:expr, $path:literal, $m:ident) => {
        $r = $r
            .route(
                concat!("/api/", $path, "/"),
                get(entities::$m::list).post(entities::$m::create),
            )
            .route(
                concat!("/api/", $path, "/{id}/"),
                get(entities::$m::get)
                    .put(entities::$m::put)
                    .patch(entities::$m::patch)
                    .delete(entities::$m::delete),
            );
    };
}
macro_rules! stub {
    ($r:expr, $path:literal, $m:ident) => {
        $r = $r
            .route(
                concat!("/api/", $path, "/"),
                get(misc::$m::list).post(misc::$m::create),
            )
            .route(
                concat!("/api/", $path, "/{id}/"),
                get(misc::$m::get)
                    .put(misc::$m::patch)
                    .patch(misc::$m::patch)
                    .delete(misc::$m::delete),
            );
    };
}

pub fn router(st: AppState) -> Router {
    let mut r: Router<AppState> = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/", get(api_root))
        .route("/api/token/", post(misc::token))
        .route("/api/status/", get(misc::status))
        .route("/api/statistics/", get(misc::statistics))
        .route(
            "/api/ui_settings/",
            get(misc::ui_settings).post(misc::ui_settings_post),
        )
        .route(
            "/api/profile/",
            get(misc::profile)
                .patch(misc::profile_patch)
                .put(misc::profile_patch),
        )
        .route(
            "/api/profile/generate_auth_token/",
            post(misc::generate_token),
        )
        .route("/api/remote_version/", get(misc::remote_version))
        .route("/api/release_notes/", get(misc::release_notes))
        .route("/api/storage_paths/test/", post(misc::storage_path_test))
        .route(
            "/api/processed_mail/bulk_delete/",
            post(misc::processed_mail_bulk_delete),
        )
        .route("/api/processed_mail/{id}/", get(misc::processed_mail_get))
        // routes of features whitepaper does not have answer 400 with an explanation instead of 404
        .route(
            "/api/documents/{id}/ai_suggestions/",
            any(bulk::op_unsupported),
        )
        .route(
            "/api/documents/{id}/run-zone-ocr/",
            any(bulk::op_unsupported),
        )
        .route(
            "/api/documents/{id}/versions/{version_id}/",
            any(bulk::op_unsupported),
        )
        .route("/api/documents/chat/", any(bulk::op_unsupported))
        .route("/api/documents/email/", any(bulk::op_unsupported))
        .route(
            "/api/mail_accounts/{id}/process/",
            any(bulk::op_unsupported),
        )
        .route("/api/oauth/callback/", any(bulk::op_unsupported))
        .route(
            "/api/ocr_templates/document-page-image/{doc_id}/{page}/",
            any(bulk::op_unsupported),
        )
        .route("/api/ocr_templates/test-zone/", any(bulk::op_unsupported))
        .route(
            "/api/profile/disconnect_social_account/",
            any(bulk::op_unsupported),
        )
        .route(
            "/api/share_link_bundles/{id}/rebuild/",
            any(bulk::op_unsupported),
        )
        .route(
            "/api/profile/social_account_providers/",
            get(misc::social_providers),
        )
        .route(
            "/api/profile/totp/",
            get(account::totp_get)
                .post(account::totp_post)
                .delete(account::totp_delete),
        )
        .route("/api/backup/", get(backup::get).patch(backup::patch))
        .route("/api/backup/run/", post(backup::run))
        .route("/api/backup/runs/", get(backup::runs))
        .route("/api/backup/local/", get(backup::local_list))
        .route("/api/backup/local/{name}/", delete(backup::local_delete))
        .route(
            "/api/backup/local/{name}/download/",
            get(backup::local_download),
        )
        .route(
            "/api/backup/local/{name}/verify/",
            post(backup::local_verify),
        )
        .route("/api/backup/pbs/snapshots/", get(backup::pbs_snapshots))
        .route("/api/backup/pbs/test/", post(backup::pbs_test))
        .route("/api/backup/pbs/key/", post(backup::key_action))
        .route("/api/backup/pbs/key/download/", get(backup::key_download))
        .route("/api/backup/pbs/master-key/", post(backup::master_key))
        .route("/api/import/", get(import::get).delete(import::discard))
        .route("/api/import/upload/", put(import::upload))
        .route("/api/import/run/", post(import::run))
        .route("/api/compose/memo/", post(compose::memo))
        .route("/api/compose/letter/", post(compose::letter))
        .route("/api/compose/lost/", post(compose::lost))
        .route("/api/auth/login/", post(account::login))
        .route("/api/auth/logout/", post(account::logout))
        .route(
            "/api/profile/sessions/",
            get(account::sessions_list).delete(account::sessions_revoke_others),
        )
        .route("/api/profile/phones/", get(misc::phones_list))
        .route("/api/profile/phones/{id}/", delete(misc::phone_remove))
        .route(
            "/api/profile/sessions/{id}/",
            delete(account::session_revoke),
        )
        .route(
            "/api/users/{id}/deactivate_totp/",
            post(account::user_deactivate_totp),
        )
        .route(
            "/api/documents/{id}/update_version/",
            post(bulk::op_unsupported),
        )
        .route("/api/documents/{id}/email/", post(bulk::op_unsupported))
        .route("/api/logs/", get(misc::logs_list))
        .route("/api/logs/{name}/", get(misc::logs_get))
        .route("/api/schema/", get(misc::schema))
        .route("/api/search/", get(misc::global_search))
        .route("/api/search/autocomplete/", get(misc::autocomplete))
        .route("/api/bulk_edit_objects/", post(misc::bulk_edit_objects))
        .route("/api/config/", get(misc::config_list))
        .route(
            "/api/config/{id}/",
            get(misc::config_get)
                .patch(misc::config_patch)
                .put(misc::config_patch)
                .delete(misc::config_reset),
        )
        .route(
            "/api/users/",
            get(misc::users_list).post(misc::users_create),
        )
        .route(
            "/api/users/{id}/",
            get(misc::users_get)
                .patch(misc::users_patch)
                .put(misc::users_patch)
                .delete(misc::users_delete),
        )
        .route(
            "/api/groups/",
            get(misc::groups_list).post(misc::groups_create),
        )
        .route(
            "/api/groups/{id}/",
            get(misc::groups_get)
                .patch(misc::groups_patch)
                .put(misc::groups_patch)
                .delete(misc::groups_delete),
        )
        .route(
            "/api/custom_fields/",
            get(misc::cf_list).post(misc::cf_create),
        )
        .route(
            "/api/custom_fields/{id}/",
            get(misc::cf_get)
                .patch(misc::cf_patch)
                .put(misc::cf_patch)
                .delete(misc::cf_delete),
        )
        .route(
            "/api/saved_views/",
            get(misc::sv_list).post(misc::sv_create),
        )
        .route(
            "/api/saved_views/{id}/",
            get(misc::sv_get)
                .patch(misc::sv_patch)
                .put(misc::sv_patch)
                .delete(misc::sv_delete),
        )
        .route(
            "/api/share_links/",
            get(misc::sl_list).post(misc::sl_create),
        )
        .route(
            "/api/share_links/{id}/",
            get(misc::sl_get)
                .patch(misc::sl_patch)
                .put(misc::sl_patch)
                .delete(misc::sl_delete),
        )
        .route("/share/{slug}", get(misc::share_public))
        .route("/api/tasks/", get(misc::tasks_list))
        .route("/api/tasks/acknowledge/", post(misc::tasks_ack))
        // pre-v6 location, still used by older clients
        .route("/api/acknowledge_tasks/", post(misc::tasks_ack))
        .route("/api/tasks/summary/", get(misc::tasks_summary))
        .route("/api/tasks/status_counts/", get(misc::tasks_status_counts))
        .route("/api/tasks/active/", get(misc::tasks_active))
        .route("/api/tasks/run/", post(misc::tasks_run))
        .route("/api/tasks/{id}/", get(misc::tasks_get))
        .route(
            "/api/trash/",
            get(misc::trash_list).post(misc::trash_action),
        )
        .route("/api/processed_mail/", get(misc::processed_mail))
        .route("/api/mail_accounts/test/", post(misc::mail_test))
        .route("/api/documents/", get(documents::list))
        .route(
            "/api/documents/post_document/",
            post(post_document).layer(DefaultBodyLimit::max(4 << 30)),
        )
        .route("/api/documents/bulk_edit/", post(bulk::bulk_edit))
        .route("/api/documents/bulk_download/", post(bulk::bulk_download))
        .route("/api/documents/delete/", post(bulk::op_delete))
        .route("/api/documents/reprocess/", post(bulk::op_reprocess))
        .route("/api/documents/rotate/", post(bulk::op_rotate))
        .route("/api/documents/merge/", post(bulk::op_merge))
        .route("/api/documents/edit_pdf/", post(bulk::op_edit_pdf))
        .route(
            "/api/documents/remove_password/",
            post(bulk::op_remove_password),
        )
        .route(
            "/api/documents/merge_as_versions/",
            post(bulk::op_unsupported),
        )
        .route("/api/documents/run_zone_ocr/", post(bulk::op_unsupported))
        .route(
            "/api/documents/selection_data/",
            post(documents::selection_data),
        )
        .route("/api/documents/next_asn/", get(documents::next_asn))
        .route(
            "/api/documents/{id}/",
            get(documents::get)
                .put(documents::put)
                .patch(documents::patch)
                .delete(documents::delete),
        )
        .route("/api/documents/{id}/download/", get(documents::download))
        .route("/api/documents/{id}/preview/", get(documents::preview))
        .route("/api/documents/{id}/page/{n}/", get(documents::page))
        .route("/api/documents/{id}/thumb/", get(documents::thumb))
        .route("/api/documents/{id}/metadata/", get(documents::metadata))
        .route(
            "/api/documents/{id}/suggestions/",
            get(documents::suggestions),
        )
        .route(
            "/api/documents/{id}/crops/",
            get(crate::crops::get).post(crate::crops::post),
        )
        .route(
            "/api/documents/{id}/crops/{page}/image/",
            get(crate::crops::image),
        )
        .route(
            "/api/documents/{id}/looks/",
            get(crate::looks::get).post(crate::looks::post),
        )
        .route("/api/documents/{id}/history/", get(documents::history))
        .route("/api/documents/{id}/root/", get(doc_root))
        .route(
            "/api/documents/{id}/share_links/",
            get(misc::doc_share_links),
        )
        .route(
            "/api/documents/{id}/notes/",
            get(documents::notes_list)
                .post(documents::notes_add)
                .delete(documents::notes_delete),
        );
    entity!(r, "tags", tags);
    entity!(r, "correspondents", correspondents);
    entity!(r, "document_types", document_types);
    entity!(r, "storage_paths", storage_paths);
    stub!(r, "mail_accounts", mail_accounts);
    stub!(r, "mail_rules", mail_rules);
    stub!(r, "workflows", workflows);
    stub!(r, "share_link_bundles", share_link_bundles);
    stub!(r, "ocr_templates", ocr_templates);
    stub!(r, "workflow_triggers", workflow_triggers);
    stub!(r, "workflow_actions", workflow_actions);
    r.method_not_allowed_fallback(async |m: Method| {
        ApiError::Detail(
            StatusCode::METHOD_NOT_ALLOWED,
            format!("Method \"{m}\" not allowed."),
        )
    })
    .layer(middleware::from_fn_with_state(st.clone(), version_layer))
    .with_state(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, mfa, state::AppState};
    use axum::{
        body::Body,
        http::{HeaderMap, Request},
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    async fn app() -> (Router, AppState, tempfile_dir::Dir) {
        let dir = tempfile_dir::Dir::new();
        // SAFETY-free config: build it by hand instead of touching process-wide env vars
        let mut cfg = Config::from_env().unwrap();
        cfg.data_dir = dir.path().join("data");
        cfg.media_root = dir.path().join("media");
        cfg.consumption_dir = dir.path().join("consume");
        for d in [
            cfg.originals_dir(),
            cfg.archive_dir(),
            cfg.thumbs_dir(),
            cfg.data_dir.join("tmp"),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        let pool = crate::db::connect(&cfg.db_path()).await.unwrap();
        crate::auth::create_user(&pool, "admin", "pw", true)
            .await
            .unwrap();
        let st = AppState {
            pool,
            cfg: Arc::new(cfg),
            wake: Arc::new(tokio::sync::Notify::new()),
            import: Default::default(),
        };
        (router(st.clone()), st, dir)
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: Option<serde_json::Value>,
        accept: Option<&str>,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            b = b.header("authorization", format!("Token {t}"));
        }
        if let Some(a) = accept {
            b = b.header("accept", a);
        }
        let req = match body {
            Some(j) => b
                .header("content-type", "application/json")
                .body(Body::from(j.to_string()))
                .unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let resp = app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (resp.status(), resp.headers().clone());
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 24)
            .await
            .unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn login(app: &Router) -> String {
        let (s, _, j) = call(
            app,
            "POST",
            "/api/token/",
            None,
            Some(json!({"username": "admin", "password": "pw"})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        j["token"].as_str().unwrap().to_string()
    }

    /// Minimal temp dir (no extra dev-dependency).
    mod tempfile_dir {
        pub struct Dir(std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                let p = std::env::temp_dir().join(format!("wp-test-{}", uuid::Uuid::new_v4()));
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
            pub fn path(&self) -> &std::path::Path {
                &self.0
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[tokio::test]
    async fn a_script_that_signs_in_all_the_time_signs_nobody_else_out() {
        let (app, st, _d) = app().await;
        let creds = json!({"username": "admin", "password": "pw"});
        let sign_in = async || {
            let (s, _, j) =
                call(&app, "POST", "/api/token/", None, Some(creds.clone()), None).await;
            assert_eq!(s, StatusCode::OK, "{j}");
            j["token"].as_str().unwrap().to_string()
        };
        let works = async |t: &str| {
            let (s, _, _) = call(&app, "GET", "/api/profile/", Some(t), None, None).await;
            s == StatusCode::OK
        };
        let (phone, forgotten) = (sign_in().await, sign_in().await);
        // both a year old; only the phone's is still in use
        crate::sql::query("UPDATE tokens SET created = '2020-01-01T00:00:00+00:00'")
            .execute(&st.pool)
            .await
            .unwrap();
        assert!(works(&phone).await);
        for _ in 0..25 {
            sign_in().await;
        }
        assert!(works(&phone).await);
        assert!(!works(&forgotten).await);
    }

    #[tokio::test]
    async fn auth_versions_and_errors() {
        let (app, _st, _d) = app().await;
        assert_eq!(
            call(&app, "GET", "/api/tags/", None, None, None).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (s, _, j) = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(json!({"username": "admin", "password": "bad"})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(j["non_field_errors"].is_array());
        let t = login(&app).await;
        let (_, h, _) = call(&app, "GET", "/api/status/", Some(&t), None, None).await;
        assert_eq!(h["x-api-version"], "10");
        let (_, h, _) = call(
            &app,
            "GET",
            "/api/status/",
            Some(&t),
            None,
            Some("application/json; version=9"),
        )
        .await;
        assert_eq!(h["x-api-version"], "9");
        assert_eq!(
            call(
                &app,
                "GET",
                "/api/status/",
                Some(&t),
                None,
                Some("application/json; version=99")
            )
            .await
            .0,
            StatusCode::NOT_ACCEPTABLE
        );
    }

    #[tokio::test]
    async fn tags_crud_pagination_and_validation() {
        let (app, _st, _d) = app().await;
        let t = login(&app).await;
        let (s, _, j) = call(&app, "POST", "/api/tags/", Some(&t), Some(json!({})), None).await;
        assert_eq!(
            (s, j["name"][0].as_str()),
            (StatusCode::BAD_REQUEST, Some("This field is required."))
        );
        for n in ["alpha", "beta", "gamma"] {
            assert_eq!(
                call(
                    &app,
                    "POST",
                    "/api/tags/",
                    Some(&t),
                    Some(json!({"name": n, "color": "#102030"})),
                    None
                )
                .await
                .0,
                StatusCode::CREATED
            );
        }
        let (s, _, dup) = call(
            &app,
            "POST",
            "/api/tags/",
            Some(&t),
            Some(json!({"name": "alpha"})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(dup["non_field_errors"].is_array());
        let (_, _, p1) = call(
            &app,
            "GET",
            "/api/tags/?page_size=2&ordering=-name",
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(p1["count"], 3);
        assert_eq!(p1["results"][0]["name"], "gamma");
        assert!(p1["next"].as_str().unwrap().contains("page=2"));
        assert_eq!(p1["results"][0]["text_color"], "#ffffff");
        let (s, _, _) = call(&app, "GET", "/api/tags/?page=9", Some(&t), None, None).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        let (_, _, f) = call(
            &app,
            "GET",
            "/api/tags/?name__istartswith=be",
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(f["count"], 1);
    }

    #[tokio::test]
    async fn names_are_sorted_the_way_people_do() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let names = ["Zoo", "Österreich", "rent 10", "Rent 2", "orange"];
        let want = ["orange", "Österreich", "Rent 2", "rent 10", "Zoo"];
        for n in names {
            for kind in ["tags", "correspondents", "custom_fields", "saved_views"] {
                let b = json!({"name": n, "data_type": "string", "filter_rules": [], "sort_field": "created",
                    "sort_reverse": true, "show_on_dashboard": false, "show_in_sidebar": false});
                let (s, _, j) = call(
                    &app,
                    "POST",
                    &format!("/api/{kind}/"),
                    Some(&t),
                    Some(b),
                    None,
                )
                .await;
                assert_eq!(s, StatusCode::CREATED, "{kind} {j}");
            }
            crate::sql::query("INSERT INTO documents (title, content, mime_type, checksum, created, modified, added, filename, correspondent_id) VALUES (?1,'','x',?1,'2024-01-01','','','x',(SELECT id FROM correspondents WHERE name = ?1))")
                .bind(n).execute(&st.pool).await.unwrap();
        }
        let get = async |uri: &str, key: &str| -> Vec<String> {
            let (s, _, j) = call(&app, "GET", uri, Some(&t), None, None).await;
            assert_eq!(s, StatusCode::OK, "{uri} {j}");
            let list = j["results"].as_array().unwrap().iter();
            list.map(|e| e[key].as_str().unwrap().to_string()).collect()
        };
        for kind in ["tags", "correspondents", "custom_fields", "saved_views"] {
            assert_eq!(get(&format!("/api/{kind}/"), "name").await, want, "{kind}");
        }
        let mut back = want;
        back.reverse();
        for (by, want) in [
            ("title", want),
            ("-title", back),
            ("correspondent__name", want),
            ("-correspondent__name", back),
        ] {
            let uri = format!("/api/documents/?ordering={by}");
            assert_eq!(get(&uri, "title").await, want, "{by}");
        }
        // page by page it is the same order
        let uri = "/api/documents/?ordering=title&page_size=2&page=2";
        assert_eq!(get(uri, "title").await, want[2..4]);
    }

    /// More documents than SQLite takes `?` in one statement, and than `all` is given for.
    #[tokio::test]
    async fn a_large_archive_can_be_listed() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        crate::sql::query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 33000) INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename) SELECT i, 'Page ' || i, '', 'x', i, '2024-01-01', '', '', 'x' FROM n")
            .execute(&st.pool).await.unwrap();
        let get = async |q: &str, version: Option<&str>| {
            let uri = format!("/api/documents/?ordering=title&fields=id&{q}");
            let (s, _, j) = call(&app, "GET", &uri, Some(&t), None, version).await;
            assert_eq!(s, StatusCode::OK, "{uri} {j}");
            j
        };
        let ids = |j: &Value| -> Vec<i64> {
            let list = j["results"].as_array().unwrap().iter();
            list.map(|d| d["id"].as_i64().unwrap()).collect()
        };
        let whole = get("page_size=100000&include_selection_data=true", None).await;
        assert_eq!(ids(&whole), (1..=33000).collect::<Vec<_>>());
        let late = get("page=1320&page_size=25", None).await;
        assert_eq!(ids(&late), (32976..=33000).collect::<Vec<_>>());
        assert_eq!(late["all"], json!([]));
        // older clients get all ids with every page
        let old = get("page=2&page_size=10", Some("application/json; version=9")).await;
        assert_eq!(ids(&old), (11..=20).collect::<Vec<_>>());
        assert_eq!(old["all"].as_array().unwrap().len(), 33000);
        // no page beyond the last one, however far
        for page in ["1321", "9223372036854775807"] {
            let uri = format!("/api/documents/?page={page}");
            let (s, _, _) = call(&app, "GET", &uri, Some(&t), None, None).await;
            assert_eq!(s, StatusCode::NOT_FOUND, "{page}");
        }
        crate::sql::query("UPDATE documents SET deleted_at = printf('2026-01-01T%06d', id)")
            .execute(&st.pool)
            .await
            .unwrap();
        let uri = "/api/trash/?page=2&page_size=10";
        let (_, _, trash) = call(&app, "GET", uri, Some(&t), None, None).await;
        assert_eq!(trash["count"], 33000);
        assert_eq!(ids(&trash), (32981..=32990).rev().collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn tasks_can_be_listed_by_several_statuses() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        for s in ["PENDING", "STARTED", "SUCCESS", "FAILURE", "REVOKED"] {
            crate::sql::query("INSERT INTO tasks (task_id, task_name, trigger_source, status, date_created) VALUES (?1, 'consume_file', 'web_ui', ?1, '2026-01-01')")
                .bind(s).execute(&st.pool).await.unwrap();
        }
        for (q, n) in [
            ("", 5),
            ("status=failure", 1),
            ("status=failure&status=revoked", 2),
            ("task_id=PENDING&task_id=SUCCESS&task_id=none", 2),
            ("task_id=PENDING&task_id=SUCCESS&status=success", 1),
            ("is_complete=false", 2),
        ] {
            let uri = format!("/api/tasks/?{q}");
            let (_, _, j) = call(&app, "GET", &uri, Some(&t), None, None).await;
            assert_eq!(j["count"], n, "{q}");
        }
    }

    #[tokio::test]
    async fn documents_filters_search_and_permissions() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let now = "2026-01-01T00:00:00+00:00";
        for (id, title, content, date) in [
            (1, "Invoice March", "three widgets ordered", "2024-03-15"),
            (2, "Contract", "lease agreement for office", "2023-01-02"),
        ] {
            crate::sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename, owner_id) VALUES (?,?,?,?,?,?,?,?,?,1)")
                .bind(id).bind(title).bind(content).bind("application/pdf").bind(format!("c{id}")).bind(date).bind(now).bind(now).bind(format!("{id:07}.pdf"))
                .execute(&st.pool).await.unwrap();
            crate::search::reindex_document(&st.pool, id).await.unwrap();
        }
        let (_, _, all) = call(
            &app,
            "GET",
            "/api/documents/?ordering=created",
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(all["results"][0]["id"], 2);
        assert_eq!(all["results"][0]["created"], "2023-01-02");
        let (_, _, v) = call(
            &app,
            "GET",
            "/api/documents/?ordering=created",
            Some(&t),
            None,
            Some("application/json; version=8"),
        )
        .await;
        assert_eq!(v["results"][0]["created"], "2023-01-02T00:00:00Z");
        let (_, _, q) = call(
            &app,
            "GET",
            "/api/documents/?query=widget*&fields=id",
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(
            (q["count"].as_i64(), q["results"][0]["id"].as_i64()),
            (Some(1), Some(1))
        );
        let (_, _, d) = call(
            &app,
            "GET",
            "/api/documents/?created__date__gt=2024-01-01&fields=id",
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(d["count"], 1);
        let (_, _, tc) = call(
            &app,
            "GET",
            "/api/documents/?title_content=lease&fields=id",
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(tc["results"][0]["id"], 2);
        // queries as sent by Paperless Mobile
        let (_, _, r1) = call(
            &app,
            "GET",
            "/api/documents/?query=created%3A%5B2024-01-01%20to%202024-12-31%5D&fields=id",
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(r1["count"], 1);
        let (_, _, r2) = call(
            &app,
            "GET",
            "/api/documents/?query=created%3A%5B-1%20week%20to%20now%5D&fields=id",
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(r2["count"], 0);
        let (_, _, r3) = call(&app, "GET", "/api/documents/?is_tagged=0&document_type__isnull=1&correspondent__isnull=1&title__icontains=inv&fields=id", Some(&t), None, None).await;
        assert_eq!(r3["count"], 1);
        // a second user only sees documents shared with them
        crate::auth::create_user(&st.pool, "bob", "pw2", false)
            .await
            .unwrap();
        crate::sql::query(
            "UPDATE users SET permissions = '[\"view_document\"]' WHERE username = 'bob'",
        )
        .execute(&st.pool)
        .await
        .unwrap();
        let (_, _, bt) = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(json!({"username": "bob", "password": "pw2"})),
            None,
        )
        .await;
        let bob = bt["token"].as_str().unwrap().to_string();
        assert_eq!(
            call(
                &app,
                "GET",
                "/api/documents/?fields=id",
                Some(&bob),
                None,
                None
            )
            .await
            .2["count"],
            0
        );
        assert_eq!(
            call(&app, "GET", "/api/documents/1/", Some(&bob), None, None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        let (s, _, _) = call(&app, "POST", "/api/documents/bulk_edit/", Some(&t), Some(json!({"documents": [1], "method": "set_permissions", "parameters": {"set_permissions": {"view": {"users": [2], "groups": []}, "change": {"users": [], "groups": []}}}})), None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(
            call(&app, "GET", "/api/documents/1/", Some(&bob), None, None)
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            call(
                &app,
                "PATCH",
                "/api/documents/1/",
                Some(&bob),
                Some(json!({"title": "x"})),
                None
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn tasks_have_v9_and_v10_shapes_and_bulk_returns_task_id() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        crate::ingest::record_done_task(
            &st,
            "consume_file",
            Some(1),
            "api_upload",
            json!({"document_id": 5}),
            Some(5),
        )
        .await
        .unwrap();
        let (_, _, v10) = call(&app, "GET", "/api/tasks/", Some(&t), None, None).await;
        assert_eq!(v10["results"][0]["task_type"], "consume_file");
        assert_eq!(v10["results"][0]["status"], "success");
        let (_, _, v9) = call(
            &app,
            "GET",
            "/api/tasks/",
            Some(&t),
            None,
            Some("application/json; version=9"),
        )
        .await;
        assert_eq!(v9[0]["task_name"], "consume_file");
        assert_eq!(v9[0]["status"], "SUCCESS");
        let (s, _, b) = call(
            &app,
            "POST",
            "/api/documents/bulk_edit/",
            Some(&t),
            Some(json!({"documents": [], "method": "add_tag", "parameters": {"tag": 1}})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert!(b["task_id"].is_string());
    }

    async fn raw(
        app: &Router,
        method: &str,
        uri: &str,
        headers: &[(&str, &str)],
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut b = Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let req = match body {
            Some(j) => b
                .header("content-type", "application/json")
                .body(Body::from(j.to_string()))
                .unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let resp = app.clone().oneshot(req).await.unwrap();
        let (s, h) = (resp.status(), resp.headers().clone());
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 24)
            .await
            .unwrap();
        (s, h, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    fn cookie_of(h: &HeaderMap) -> String {
        h[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn browser_sessions_csrf_and_logout() {
        let (app, _st, _d) = app().await;
        let (s, h, _) = raw(
            &app,
            "POST",
            "/api/auth/login/",
            &[],
            Some(json!({"username": "admin", "password": "pw"})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let set = h[header::SET_COOKIE].to_str().unwrap().to_string();
        assert!(
            set.contains("HttpOnly") && set.contains("SameSite=Lax"),
            "{set}"
        );
        let ck = cookie_of(&h);
        // whoever comes back often stays signed in: opening the web UI prolongs the cookie as well
        let (_, again, _) = raw(&app, "GET", "/api/ui_settings/", &[("cookie", &ck)], None).await;
        assert_eq!(again[header::SET_COOKIE].to_str().unwrap(), set);
        // reads work with the cookie alone
        assert_eq!(
            raw(&app, "GET", "/api/tags/", &[("cookie", &ck)], None)
                .await
                .0,
            StatusCode::OK
        );
        // writes need the same-origin marker header; a foreign Origin is refused even with it
        assert_eq!(
            raw(
                &app,
                "POST",
                "/api/tags/",
                &[("cookie", &ck)],
                Some(json!({"name": "x"}))
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            raw(
                &app,
                "POST",
                "/api/tags/",
                &[
                    ("cookie", &ck),
                    ("x-requested-with", "wp"),
                    ("origin", "https://evil.example"),
                    ("host", "wp.local")
                ],
                Some(json!({"name": "x"}))
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            raw(
                &app,
                "POST",
                "/api/tags/",
                &[
                    ("cookie", &ck),
                    ("x-requested-with", "wp"),
                    ("origin", "https://wp.local"),
                    ("host", "wp.local")
                ],
                Some(json!({"name": "x"}))
            )
            .await
            .0,
            StatusCode::CREATED
        );
        // sessions list shows this browser as current; logout invalidates it
        let (_, _, l) = raw(
            &app,
            "GET",
            "/api/profile/sessions/",
            &[("cookie", &ck)],
            None,
        )
        .await;
        assert_eq!(l[0]["current"], true);
        let (s, lh, _) = raw(
            &app,
            "POST",
            "/api/auth/logout/",
            &[("cookie", &ck), ("x-requested-with", "wp")],
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert!(
            lh[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("Max-Age=0")
        );
        assert_eq!(
            raw(&app, "GET", "/api/tags/", &[("cookie", &ck)], None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn totp_enrolment_login_recovery_and_password_rules() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        // enrol: new secret, wrong code fails, right code activates and yields recovery codes
        let (_, _, g) = call(&app, "GET", "/api/profile/totp/", Some(&t), None, None).await;
        let secret = g["secret"].as_str().unwrap().to_string();
        assert!(
            g["qr_svg"].as_str().unwrap().contains("<svg")
                && g["url"].as_str().unwrap().starts_with("otpauth://")
        );
        let (_, _, bad) = call(
            &app,
            "POST",
            "/api/profile/totp/",
            Some(&t),
            Some(json!({"secret": secret, "code": "000000"})),
            None,
        )
        .await;
        assert_eq!(bad["success"], false);
        let now = mfa::now_step();
        let code = |step: i64| {
            format!("{:06}", {
                let key = data_encoding::BASE32_NOPAD
                    .decode(secret.as_bytes())
                    .unwrap();
                let mut mac =
                    <hmac::Hmac<sha1::Sha1> as hmac::KeyInit>::new_from_slice(&key).unwrap();
                hmac::Mac::update(&mut mac, &(step as u64).to_be_bytes());
                let h = hmac::Mac::finalize(mac).into_bytes();
                let o = (h[19] & 15) as usize;
                u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]) % 1_000_000
            })
        };
        let (_, _, ok) = call(
            &app,
            "POST",
            "/api/profile/totp/",
            Some(&t),
            Some(json!({"secret": secret, "code": code(now)})),
            None,
        )
        .await;
        assert_eq!(ok["success"], true);
        let recovery = ok["recovery_codes"][0].as_str().unwrap().to_string();
        assert_eq!(ok["recovery_codes"].as_array().unwrap().len(), 10);
        assert_eq!(
            call(&app, "GET", "/api/profile/", Some(&t), None, None)
                .await
                .2["is_mfa_enabled"],
            true
        );

        // token + session login now need the code; the code just used for enrolment cannot be replayed
        let creds = |c: Option<&str>| match c {
            Some(c) => json!({"username": "admin", "password": "pw", "code": c}),
            None => json!({"username": "admin", "password": "pw"}),
        };
        let (s, _, e) = call(&app, "POST", "/api/token/", None, Some(creds(None)), None).await;
        assert_eq!(
            (s, e["non_field_errors"][0].as_str()),
            (StatusCode::BAD_REQUEST, Some("MFA code is required"))
        );
        let (_, _, e) = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(creds(Some(&code(now)))),
            None,
        )
        .await;
        assert_eq!(e["non_field_errors"][0], "Invalid MFA code");
        let (s, _, tok) = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(creds(Some(&code(now + 1)))),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{tok}");
        assert_eq!(
            raw(
                &app,
                "POST",
                "/api/auth/login/",
                &[],
                Some(creds(Some(&code(now + 1))))
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        ); // replay
        // a recovery code works once
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/token/",
                None,
                Some(creds(Some(&recovery))),
                None
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/token/",
                None,
                Some(creds(Some(&recovery))),
                None
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        // basic auth cannot carry a second factor
        let basic = format!("Basic {}", crate::enc::b64("admin:pw"));
        assert_eq!(
            raw(
                &app,
                "GET",
                "/api/tags/",
                &[("authorization", &basic)],
                None
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );

        // password rules: too short / numeric / same as username are refused
        let (s, _, e) = call(
            &app,
            "PATCH",
            "/api/profile/",
            Some(&t),
            Some(json!({"password": "short"})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(e["password"][0].as_str().unwrap().contains("too short"));
        assert_eq!(
            call(
                &app,
                "PATCH",
                "/api/profile/",
                Some(&t),
                Some(json!({"password": "123456789"})),
                None
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        // admin can switch another account's 2FA off
        crate::sql::query(
            "INSERT OR REPLACE INTO mfa_totp (user_id, secret, created) VALUES (9, 'X', 'now')",
        )
        .execute(&st.pool)
        .await
        .ok();
        // disable own 2FA via token (no password re-prompt for API clients)
        assert_eq!(
            call(&app, "DELETE", "/api/profile/totp/", Some(&t), None, None)
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, "GET", "/api/profile/", Some(&t), None, None)
                .await
                .2["is_mfa_enabled"],
            false
        );
    }

    #[tokio::test]
    async fn behaviours_verified_against_paperless_ngx_3_6() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        // names are unique per owner but case sensitive; invalid colours are reported next to a missing name
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/tags/",
                Some(&t),
                Some(json!({"name": "Rechnung"})),
                None
            )
            .await
            .0,
            StatusCode::CREATED
        );
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/tags/",
                Some(&t),
                Some(json!({"name": "rechnung"})),
                None
            )
            .await
            .0,
            StatusCode::CREATED
        );
        let (s, _, e) = call(
            &app,
            "POST",
            "/api/tags/",
            Some(&t),
            Some(json!({"color": "#fff"})),
            None,
        )
        .await;
        assert_eq!(
            (s, e["color"][0].as_str(), e["name"][0].as_str()),
            (
                StatusCode::BAD_REQUEST,
                Some("Invalid color."),
                Some("This field is required.")
            )
        );
        assert_eq!(
            call(&app, "GET", "/api/tags/", Some(&t), None, None)
                .await
                .2["display_count"],
            2
        );
        // custom field without extra data reports null
        let (_, _, cf) = call(
            &app,
            "POST",
            "/api/custom_fields/",
            Some(&t),
            Some(json!({"name": "n", "data_type": "string"})),
            None,
        )
        .await;
        assert!(cf["extra_data"].is_null());
        let now = "2026-01-01T00:00:00+00:00";
        crate::sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename, owner_id) VALUES (1,'a','','application/pdf','c','2024-01-01',?,?,'0000001.pdf',1)").bind(now).bind(now).execute(&st.pool).await.unwrap();
        // validation errors keyed by field
        let (_, _, e) = call(
            &app,
            "POST",
            "/api/documents/bulk_edit/",
            Some(&t),
            Some(json!({"documents": [1], "method": "frobnicate", "parameters": {}})),
            None,
        )
        .await;
        assert!(
            e["method"][0]
                .as_str()
                .unwrap()
                .contains("not a valid choice")
        );
        let (_, _, e) = call(
            &app,
            "POST",
            "/api/bulk_edit_objects/",
            Some(&t),
            Some(json!({"objects": [1], "object_type": "nope", "operation": "delete"})),
            None,
        )
        .await;
        assert!(e["object_type"].is_array());
        // trash: both problems are reported together, restore answers with the ids
        let (s, _, e) = call(
            &app,
            "POST",
            "/api/trash/",
            Some(&t),
            Some(json!({"documents": [1], "action": "nope"})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(e["action"].is_array() && e["documents"].is_array());
        assert_eq!(
            call(&app, "DELETE", "/api/documents/1/", Some(&t), None, None)
                .await
                .0,
            StatusCode::NO_CONTENT
        );
        let (_, _, r) = call(
            &app,
            "POST",
            "/api/trash/",
            Some(&t),
            Some(json!({"documents": [1], "action": "restore"})),
            None,
        )
        .await;
        assert_eq!(
            (r["result"].as_str(), r["doc_ids"][0].as_i64()),
            (Some("OK"), Some(1))
        );
        // global search needs three characters and answers plain text
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/search/?query=ab")
                    .header("authorization", format!("Token {t}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        // routes of features we do not have answer 400, never 404
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/documents/chat/",
                Some(&t),
                Some(json!({})),
                None
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/storage_paths/test/",
                Some(&t),
                Some(json!({"path": "{{ title }}", "document": 1})),
                None
            )
            .await
            .2,
            json!("a")
        );
        // unsupported upload types are rejected before a task exists
        let boundary = "xyz";
        let body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"document\"; filename=\"x.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n\u{1}\u{2}garbage\r\n--{boundary}--\r\n"
        );
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/documents/post_document/")
                    .header("authorization", format!("Token {t}"))
                    .header(
                        "content-type",
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let b = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        assert!(
            String::from_utf8_lossy(&b)
                .contains("File type application/octet-stream not supported")
        );
    }

    #[tokio::test]
    async fn a_new_account_is_there_as_wanted_or_not_at_all() {
        let (app, _st, _d) = app().await;
        let t = login(&app).await;
        let new = |groups: Value| json!({"username": "eva", "password": "long-enough-1", "groups": groups});
        let (s, _, j) = call(
            &app,
            "POST",
            "/api/users/",
            Some(&t),
            Some(new(json!([77]))),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{j}");
        // the name is still free
        let (s, _, j) = call(
            &app,
            "POST",
            "/api/users/",
            Some(&t),
            Some(new(json!([]))),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{j}");
    }

    #[tokio::test]
    async fn stubs_accept_writes() {
        let (app, _st, _d) = app().await;
        let t = login(&app).await;
        let (s, _, w) = call(
            &app,
            "POST",
            "/api/workflows/",
            Some(&t),
            Some(json!({"name": "wf", "order": 1})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        let (_, _, l) = call(&app, "GET", "/api/workflows/", Some(&t), None, None).await;
        assert_eq!(l["results"][0]["name"], "wf");
        assert_eq!(l["results"][0]["id"], w["id"]);
    }

    /// Managing users must never be a way to become superuser.
    #[tokio::test]
    async fn only_superusers_touch_superusers() {
        let (app, st, _d) = app().await;
        let admin = login(&app).await;
        let perms = json!(["view_user", "add_user", "change_user", "delete_user"]);
        let (s, _, helper) = call(
            &app,
            "POST",
            "/api/users/",
            Some(&admin),
            Some(json!({"username": "helper", "password": "Helper-pass-1", "user_permissions": perms})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        let (_, _, j) = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(json!({"username": "helper", "password": "Helper-pass-1"})),
            None,
        )
        .await;
        let t = j["token"].as_str().unwrap().to_string();
        let me = format!("/api/users/{}/", helper["id"]);
        let boss: i64 = crate::sql::scalar("SELECT id FROM users WHERE username = 'admin'")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        let boss = format!("/api/users/{boss}/");

        // no promotion, no new superusers, no takeover or removal of an existing one
        for (method, uri, body) in [
            ("PATCH", me.as_str(), json!({"is_superuser": true})),
            ("PUT", me.as_str(), json!({"is_superuser": true})),
            (
                "POST",
                "/api/users/",
                json!({"username": "root2", "password": "Root2-pass-1", "is_superuser": true}),
            ),
            ("PATCH", boss.as_str(), json!({"password": "Stolen-pass-1"})),
            ("PATCH", boss.as_str(), json!({"is_superuser": false})),
            ("PATCH", boss.as_str(), json!({"is_active": false})),
            ("DELETE", boss.as_str(), json!({})),
        ] {
            let (s, _, j) = call(&app, method, uri, Some(&t), Some(body.clone()), None).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{method} {uri} {body}: {j}");
        }
        let supers: Vec<String> = crate::sql::scalar(
            "SELECT username FROM users WHERE is_superuser = 1 AND is_active = 1",
        )
        .fetch_all(&st.pool)
        .await
        .unwrap();
        assert_eq!(supers, ["admin"]);
        let n: i64 = crate::sql::scalar("SELECT count(*) FROM users")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert_eq!(n, 2, "the refused user was not created");
        login(&app).await; // the password still is the old one

        // ordinary user management keeps working, also when a client sends the whole object back
        let (s, _, mut user) = call(
            &app,
            "POST",
            "/api/users/",
            Some(&t),
            Some(json!({"username": "erika", "password": "Erika-pass-1", "is_superuser": false})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        let uri = format!("/api/users/{}/", user["id"]);
        user["first_name"] = "Erika".into();
        let (s, _, j) = call(&app, "PATCH", &uri, Some(&t), Some(user), None).await;
        assert_eq!((s, &j["first_name"]), (StatusCode::OK, &json!("Erika")));
        // a superuser may promote
        let (s, _, j) = call(
            &app,
            "PATCH",
            &uri,
            Some(&admin),
            Some(json!({"is_superuser": true})),
            None,
        )
        .await;
        assert_eq!((s, &j["is_superuser"]), (StatusCode::OK, &json!(true)));
    }

    /// How many documents a search finds.
    async fn found(app: &Router, t: &str, query: &str) -> i64 {
        let u = format!("/api/documents/?query={query}");
        let (s, _, j) = call(app, "GET", &u, Some(t), None, None).await;
        assert_eq!(s, StatusCode::OK, "{j}");
        j["count"].as_i64().unwrap()
    }

    #[tokio::test]
    async fn filters_take_small_and_capital_umlauts_for_the_same() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        document(&st, 1, None, "text/plain", "Die Übergabe").await;
        crate::sql::query("UPDATE documents SET title = 'Österreich 100%' WHERE id = 1")
            .execute(&st.pool)
            .await
            .unwrap();
        for (filter, count) in [
            ("title__icontains=%C3%B6sterr", 1),
            ("title__istartswith=%C3%B6sterr", 1),
            ("title__iexact=%C3%B6STERREICH%20100%25", 1),
            ("title__iexact=%C3%B6sterreich%20%25", 0),
            ("title_content=%C3%BCBERGABE", 1),
            ("content__icontains=ubergabe", 0),
        ] {
            let u = format!("/api/documents/?{filter}");
            let (_, _, j) = call(&app, "GET", &u, Some(&t), None, None).await;
            assert_eq!(j["count"], count, "{filter}");
        }
    }

    #[tokio::test]
    async fn words_are_found_by_their_beginning_and_when_split() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        for (id, text) in [
            (1, "Alle Rechnungen sind bezahlt"),
            (2, "Ihre Rechnung Nummer 20251"),
            (3, "Die Jahresab-\nrechnung und die Rech-\nnung"),
            (4, "Ein Vertrag"),
        ] {
            document(&st, id, None, "text/plain", text).await;
        }
        for (query, count) in [
            ("rechnung", 3),
            ("Jahresabrechnung", 1),
            ("%22rechnung%22", 2),
            ("ihre%20NOT%20rechnungen", 1),
            ("rechnung%20NOT%20rechnungen", 2),
            ("rechnung%20NOT%20rechnung", 1),
            // what is left out may stand first, or alone
            ("NOT%20rechnungen%20ihre", 1),
            ("NOT%20rechnung", 2),
            ("NOT%20rechnung%20NOT%20vertrag", 1),
            ("NOT%20nowhere", 4),
            ("2025", 0),
            ("2025*", 1),
        ] {
            assert_eq!(found(&app, &t, query).await, count, "{query}");
        }
        let u = "/api/search/?query=NOT%20rechnung";
        let (_, _, j) = call(&app, "GET", u, Some(&t), None, None).await;
        let ids: Vec<_> = j["documents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["id"].as_i64())
            .collect();
        assert_eq!(ids, [Some(4), Some(1)], "{j}");
        // a bulk edit of everything a search finds goes by the same rules
        let u = "/api/documents/bulk_edit/";
        let b = json!({"all": true, "filters": {"query": "NOT rechnung NOT vertrag"}, "method": "reprocess", "parameters": {}});
        let (_, _, j) = call(&app, "POST", u, Some(&t), Some(b), None).await;
        assert_eq!(j["affected_documents"], json!([1]), "{j}");
        let u = "/api/documents/?query=rechnung&fields=id";
        let (_, _, j) = call(&app, "GET", u, Some(&t), None, None).await;
        assert_eq!(j["results"][2]["id"], 1, "the very word comes first: {j}");
        for (what, count) in [("text=rechnung", 3), ("title_search=rechnung", 0)] {
            let u = format!("/api/documents/?{what}");
            let (_, _, j) = call(&app, "GET", &u, Some(&t), None, None).await;
            assert_eq!(j["count"], count, "{what}");
        }

        // an index of an older version has the parts only
        crate::sql::query("UPDATE documents_fts SET content = ? WHERE rowid = 3")
            .bind("Die Jahresab-\nrechnung und die Rech-\nnung")
            .execute(&st.pool)
            .await
            .unwrap();
        assert_eq!(found(&app, &t, "Jahresabrechnung").await, 0);
        crate::search::index_split_words(&st.pool).await.unwrap();
        assert_eq!(found(&app, &t, "Jahresabrechnung").await, 1);
    }

    #[tokio::test]
    async fn the_download_of_a_backup_can_go_on_where_it_broke_off() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let dir = st.cfg.data_dir.join("backups");
        std::fs::create_dir_all(&dir).unwrap();
        let name = "whitepaper-backup-20260101T000000Z.tar.zst";
        std::fs::write(dir.join(name), "0123456789").unwrap();
        let get = async |t: &str, range: Option<&str>| {
            let uri = format!("/api/backup/local/{name}/download/");
            let mut r = Request::get(uri).header("authorization", format!("Token {t}"));
            if let Some(range) = range {
                r = r.header("range", range);
            }
            let r = app
                .clone()
                .oneshot(r.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let (s, h) = (r.status(), r.headers().clone());
            let b = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
            (s, h, String::from_utf8_lossy(&b).to_string())
        };
        let (s, h, b) = get(&t, None).await;
        assert_eq!((s, b.as_str()), (StatusCode::OK, "0123456789"));
        assert!(h["content-disposition"].to_str().unwrap().contains(name));
        let (s, _, b) = get(&t, Some("bytes=7-")).await;
        assert_eq!((s, b.as_str()), (StatusCode::PARTIAL_CONTENT, "789"));
        let (_, other) = account(&app, &t, "eve", json!(["view_document"])).await;
        assert_eq!(get(&other, None).await.0, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn phones_get_pages_as_pictures() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let page = |w: f32| crate::pdfgen::PdfPage {
            img: image::DynamicImage::new_luma8(100, 140),
            jpeg: None,
            words: vec![],
            size_pt: Some((w, 842.0)),
            dpi: 72.0,
        };
        let pdf = crate::pdfgen::build(&[page(595.0), page(421.0)], "t").unwrap();
        let id = ingest(&st, "two.pdf", &pdf).await;
        let get = async |token: &str, uri: String, known: Option<&str>| {
            let mut r = Request::get(uri).header("authorization", format!("Token {token}"));
            if let Some(k) = known {
                r = r.header("if-none-match", k);
            }
            let r = app
                .clone()
                .oneshot(r.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let (s, h) = (r.status(), r.headers().clone());
            (
                s,
                h,
                axum::body::to_bytes(r.into_body(), 1 << 24).await.unwrap(),
            )
        };
        let uri = |n: i32| format!("/api/documents/{id}/page/{n}/?v=1");
        let (s, h, b) = get(&t, uri(2), None).await;
        assert_eq!(
            (s, &h["content-type"]),
            (StatusCode::OK, &"image/webp".parse().unwrap())
        );
        assert!(h["cache-control"].to_str().unwrap().contains("immutable"));
        let img = image::load_from_memory(&b).unwrap();
        assert_eq!((img.width(), img.height()), (1240, 2480));
        let tag = h["etag"].to_str().unwrap();
        assert_eq!(get(&t, uri(2), Some(tag)).await.0, StatusCode::NOT_MODIFIED);
        for n in [-1, 0, 3] {
            assert_eq!(get(&t, uri(n), None).await.0, StatusCode::NOT_FOUND, "{n}");
        }
        let (_, eve) = account(&app, &t, "eve", json!(["view_document"])).await;
        crate::sql::query("UPDATE documents SET owner_id = 1")
            .execute(&st.pool)
            .await
            .unwrap();
        assert_eq!(get(&eve, uri(2), Some(tag)).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn downloads_have_names_that_say_what_they_are() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        document(&st, 5, None, "text/plain", "text").await;
        for q in [
            "INSERT INTO correspondents (id, name) VALUES (1, 'Bank Süd')",
            "UPDATE documents SET title = 'Fees: May', filename = '5.txt', original_filename = 'IMG_1.txt', correspondent_id = 1, archive_filename = '5.pdf'",
        ] {
            crate::sql::query(q).execute(&st.pool).await.unwrap();
        }
        std::fs::write(st.cfg.originals_dir().join("5.txt"), "text").unwrap();
        std::fs::write(st.cfg.archive_dir().join("5.pdf"), "pdf").unwrap();
        let (_, _, d) = call(&app, "GET", "/api/documents/5/", Some(&t), None, None).await;
        assert_eq!(
            (&d["original_file_name"], &d["archived_file_name"]),
            (
                &json!("IMG_1.txt"),
                &json!("2024-01-01 Bank Süd Fees_ May.pdf")
            )
        );
        for (what, ending) in [
            ("download/", "pdf"),
            ("preview/", "pdf"),
            ("download/?original=true", "txt"),
        ] {
            let u = format!("/api/documents/5/{what}");
            let (s, h, _) = call(&app, "GET", &u, Some(&t), None, None).await;
            let name = h["content-disposition"].to_str().unwrap();
            let expected = format!("''2024-01-01%20Bank%20S%C3%BCd%20Fees_%20May.{ending}");
            assert!(s == StatusCode::OK && name.ends_with(&expected), "{name}");
        }
    }

    #[tokio::test]
    async fn of_several_rules_that_match_the_first_by_name_counts() {
        let (_app, st, _d) = app().await;
        crate::sql::query("INSERT INTO correspondents (id, name, \"match\", matching_algorithm, is_insensitive) VALUES (1, 'Power', 'power', 1, 1), (2, 'Bank', 'bank', 1, 1), (3, 'Zoo', 'zoo', 1, 1), (4, 'Huber Bau GmbH', '', 1, 1), (5, 'Maier Bau', '', 0, 1)")
            .execute(&st.pool).await.unwrap();
        for (text, who) in [
            ("the power of the bank", Some(2)),
            ("power and zoo", Some(1)),
            ("something else", None),
            // without a rule by the name, unless that is not wanted
            ("HUBER BAU, your bill", Some(4)),
            ("Huber Bau has a bank", Some(2)),
            ("Maier Bau, your bill", None),
        ] {
            let a = crate::filing::assign(&st, text, None).await.unwrap();
            assert_eq!(a.correspondent, who, "{text}");
        }
    }

    #[tokio::test]
    async fn what_is_missing_is_filled_in_and_what_was_chosen_stays() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let run = async |sql: &str| {
            crate::sql::query(sql).execute(&st.pool).await.unwrap();
        };
        run("INSERT INTO correspondents (id, name) VALUES (1, 'Huber Bau GmbH'), (2, 'Somebody else')").await;
        run("INSERT INTO document_types (id, name, \"match\") VALUES (1, 'Bill', 'invoice')").await;
        run("INSERT INTO tags (id, name, \"match\", owner_id, is_inbox_tag) VALUES (1, 'Roof', 'roof', NULL, 0), (2, 'Hidden', 'roof', 1, 0), (3, 'Inbox', '', NULL, 1)").await;
        for (id, text) in [
            (1, "HUBER BAU\nInvoice for a roof"),
            (2, "Huber Bau\nInvoice"),
            (3, "Patient geb. 24.12.1985\n05.02.2024"),
            (4, "Maier Dach GmbH\nLinz"),
        ] {
            document(&st, id, None, "text/plain", text).await;
        }
        run("UPDATE documents SET correspondent_id = 2 WHERE id = 2").await;
        run("UPDATE documents SET created = '1985-12-24' WHERE id = 3").await;
        let (_, ann) = account(
            &app,
            &t,
            "ann",
            json!([
                "view_document",
                "change_document",
                "view_tag",
                "view_correspondent",
                "view_documenttype"
            ]),
        )
        .await;
        let fill = async |who: &str| {
            let b = json!({"documents": [1, 2, 3], "method": "fill_in", "parameters": {}});
            let u = "/api/documents/bulk_edit/";
            let (s, _, j) = call(&app, "POST", u, Some(who), Some(b), None).await;
            assert_eq!(s, StatusCode::OK, "{j}");
            j["affected_documents"].clone()
        };
        assert_eq!(fill(&ann).await, json!([1, 2, 3]));
        let get = async |u: &str, who: &str| call(&app, "GET", u, Some(who), None, None).await.2;
        let d = get("/api/documents/1/", &t).await;
        assert_eq!(
            (&d["correspondent"], &d["document_type"], &d["tags"]),
            (&json!(1), &json!(1), &json!([1])),
            "neither a tag one does not see, nor the inbox"
        );
        let d = get("/api/documents/3/", &t).await;
        assert_eq!(d["created"], "2024-02-05", "that was a birthday");
        let d = get("/api/documents/2/", &t).await;
        assert_eq!(
            (&d["correspondent"], &d["document_type"]),
            (&json!(2), &json!(1))
        );
        assert_eq!(fill(&ann).await, json!([]), "nothing is left to do");

        // somebody new
        let u = "/api/documents/4/suggestions/";
        assert_eq!(get(u, &t).await["new_correspondent"], "Maier Dach GmbH");
        assert_eq!(get(u, &ann).await["new_correspondent"], Value::Null);
        run("INSERT INTO correspondents (id, name) VALUES (5, 'maier dach gmbh')").await;
        let j = get(u, &t).await;
        assert_eq!(
            (&j["new_correspondent"], &j["correspondents"]),
            (&Value::Null, &json!([5]))
        );
        run("UPDATE correspondents SET matching_algorithm = 0 WHERE id = 5").await;
        let j = get(u, &t).await;
        assert_eq!(
            (&j["new_correspondent"], &j["correspondents"]),
            (&Value::Null, &json!([])),
            "it is there, and not to be found by itself"
        );
    }

    #[tokio::test]
    async fn somebody_is_always_left_who_manages_users() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let patch = async |id: i64, b: Value| {
            let u = format!("/api/users/{id}/");
            call(&app, "PATCH", &u, Some(&t), Some(b), None).await
        };
        for b in [
            json!({"is_active": false}),
            json!({"is_superuser": false, "email": "a@example.org"}),
        ] {
            let (s, _, j) = patch(1, b).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{j}");
        }
        let (s, _, _) = call(&app, "DELETE", "/api/users/1/", Some(&t), None, None).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        let (_, _, me) = call(&app, "GET", "/api/users/1/", Some(&t), None, None).await;
        assert_eq!(
            (&me["email"], &me["is_superuser"]),
            (&json!(""), &json!(true)),
            "nothing was changed"
        );

        let (meg, mine) = account(&app, &t, "meg", json!(["view_document"])).await;
        for name in [" ", "", "a b", "x\ny", &"n".repeat(151)] {
            let (s, _, j) = patch(meg, json!({"username": name, "first_name": "X"})).await;
            assert_eq!(
                (s, j["username"].is_array()),
                (StatusCode::BAD_REQUEST, true),
                "{name:?}: {j}"
            );
        }
        let (s, _, j) = patch(meg, json!({"username": "Jürgen.m+1@home", "groups": [99]})).await;
        assert_eq!(
            (s, j["groups"].is_array()),
            (StatusCode::BAD_REQUEST, true),
            "{j}"
        );
        let (_, _, j) = call(
            &app,
            "GET",
            &format!("/api/users/{meg}/"),
            Some(&t),
            None,
            None,
        )
        .await;
        assert_eq!(
            (&j["username"], &j["first_name"]),
            (&json!("meg"), &json!("")),
            "all or nothing"
        );
        let (s, _, _) = patch(
            meg,
            json!({"username": "Jürgen.m+1@home", "is_superuser": true}),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        // now there are two
        assert_eq!(
            patch(1, json!({"is_superuser": false})).await.0,
            StatusCode::OK
        );

        // where things are on the server, and labels one may not see, are not for everybody
        let status = async |t: &str| call(&app, "GET", "/api/status/", Some(t), None, None).await;
        let (s, _, j) = status(&mine).await;
        assert_eq!(s, StatusCode::OK);
        assert!(
            j["storage"]["total"].as_u64().unwrap() > j["storage"]["available"].as_u64().unwrap()
        );
        let (_, theirs) = account(&app, &mine, "ann", json!(["view_document", "view_tag"])).await;
        assert_eq!(status(&theirs).await.0, StatusCode::FORBIDDEN);
        crate::sql::query("INSERT INTO tags (id, name, \"match\", matching_algorithm, owner_id) VALUES (71, 'open', 'garden', 1, NULL), (72, 'secret', 'garden', 1, 1)")
            .execute(&st.pool).await.unwrap();
        document(&st, 7, None, "text/plain", "in the garden").await;
        let (_, _, j) = call(
            &app,
            "GET",
            "/api/documents/7/suggestions/",
            Some(&theirs),
            None,
            None,
        )
        .await;
        assert_eq!(j["tags"], json!([71]));
    }

    #[tokio::test]
    async fn every_error_is_json_and_a_form_signs_in() {
        let (app, _st, _d) = app().await;
        let t = login(&app).await;
        let send = async |method: &str, uri: &str, kind: &str, body: &str| {
            let req = Request::builder()
                .method(method)
                .uri(uri)
                .header("authorization", format!("Token {t}"))
                .header("content-type", kind)
                .body(Body::from(body.to_string()))
                .unwrap();
            let r = app.clone().oneshot(req).await.unwrap();
            let (s, h) = (r.status(), r.headers().clone());
            let b = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
            let j: Value = serde_json::from_slice(&b)
                .unwrap_or_else(|_| panic!("{method} {uri}: {}", String::from_utf8_lossy(&b)));
            (s, h, j)
        };
        // as `curl -d` and `curl -F` send it, see the documentation of paperless-ngx
        let form = "application/x-www-form-urlencoded";
        let (s, h, j) = send("POST", "/api/token/", form, "username=admin&password=p%77").await;
        assert_eq!((s, j["token"].is_string()), (StatusCode::OK, true));
        assert_eq!(h["cache-control"], "no-store");
        let parts = "--x\r\nContent-Disposition: form-data; name=\"username\"\r\n\r\nadmin\r\n--x\r\nContent-Disposition: form-data; name=\"password\"\r\n\r\npw\r\n--x--\r\n";
        let (s, _, j) = send(
            "POST",
            "/api/token/",
            "multipart/form-data; boundary=x",
            parts,
        )
        .await;
        assert_eq!((s, j["token"].is_string()), (StatusCode::OK, true));
        let (s, _, j) = send("POST", "/api/token/", form, "username=admin").await;
        assert_eq!(
            (s, j["password"].is_array()),
            (StatusCode::BAD_REQUEST, true)
        );
        // a browser's form on another page must not be able to sign in here
        let (s, _, _) = send(
            "POST",
            "/api/auth/login/",
            form,
            "username=admin&password=pw",
        )
        .await;
        assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);

        let json = "application/json";
        for (method, uri, kind, body, status) in [
            (
                "POST",
                "/api/tags/",
                json,
                "{broken",
                StatusCode::BAD_REQUEST,
            ),
            (
                "POST",
                "/api/tags/",
                "text/plain",
                "x",
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ),
            (
                "DELETE",
                "/api/tags/",
                json,
                "",
                StatusCode::METHOD_NOT_ALLOWED,
            ),
            ("GET", "/api/tags/abc/", json, "", StatusCode::NOT_FOUND),
            (
                "POST",
                "/api/documents/post_document/",
                json,
                "{}",
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let (s, _, j) = send(method, uri, kind, body).await;
            assert_eq!(
                (s, j["detail"].is_string()),
                (status, true),
                "{method} {uri}: {j}"
            );
        }
        // these answered strangers
        for uri in ["/api/processed_mail/", "/api/mail_accounts/test/"] {
            let method = if uri.ends_with("test/") {
                "POST"
            } else {
                "GET"
            };
            let (s, _, _) = call(&app, method, uri, None, None, None).await;
            assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri}");
        }
    }

    #[tokio::test]
    async fn files_are_kept_by_version_and_download_together() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        for (id, name, text) in [(1, "Bill", "one"), (2, "bill", "two"), (3, "gone", "three")] {
            document(&st, id, None, "text/plain", text).await;
            std::fs::write(st.cfg.originals_dir().join(format!("{id}.txt")), text).unwrap();
            crate::sql::query("UPDATE documents SET filename = ?, title = ? WHERE id = ?")
                .bind(format!("{id}.txt"))
                .bind(name)
                .bind(id)
                .execute(&st.pool)
                .await
                .unwrap();
        }
        let file = async |uri: &str| {
            call(&app, "GET", uri, Some(&t), None, None).await.1["cache-control"].clone()
        };
        assert_eq!(
            file("/api/documents/1/preview/").await,
            "private, max-age=0, must-revalidate"
        );
        assert_eq!(
            file("/api/documents/1/preview/?v=2026").await,
            "private, max-age=31536000, immutable"
        );

        let zip = async |b: Value| {
            let req = Request::post("/api/documents/bulk_download/")
                .header("authorization", format!("Token {t}"))
                .header("content-type", "application/json")
                .body(Body::from(b.to_string()))
                .unwrap();
            let r = app.clone().oneshot(req).await.unwrap();
            (
                r.status(),
                axum::body::to_bytes(r.into_body(), 1 << 20).await,
            )
        };
        let (s, b) = zip(json!({"documents": [1, 2], "compression": "deflated"})).await;
        assert_eq!(s, StatusCode::OK);
        let (f, out) = (st.cfg.data_dir.join("a.zip"), st.cfg.data_dir.join("out"));
        std::fs::write(&f, b.unwrap()).unwrap();
        crate::unzip::extract(&f, &out, &|_, _| {}).unwrap();
        let read = |n: &str| std::fs::read_to_string(out.join(n)).unwrap();
        // names that differ in upper and lower case only would be one file on Windows
        assert_eq!(
            (read("2024-01-01 Bill.txt"), read("2024-01-01 bill (2).txt")),
            ("one".into(), "two".into())
        );
        std::fs::remove_file(st.cfg.originals_dir().join("3.txt")).unwrap();
        let (s, b) = zip(json!({"documents": [1, 3]})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(String::from_utf8_lossy(&b.unwrap()).contains("gone.txt"));
    }

    #[tokio::test]
    async fn documents_are_changed_together_or_not_at_all() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let post =
            async |uri: &str, b: Value| call(&app, "POST", uri, Some(&t), Some(b), None).await;
        let make = async |kind: &str, b: Value| -> i64 {
            let (s, _, j) = post(&format!("/api/{kind}/"), b).await;
            assert_eq!(s, StatusCode::CREATED, "{j}");
            j["id"].as_i64().unwrap()
        };
        let docs: Vec<i64> = (1..=300).collect();
        for id in &docs {
            document(&st, *id, None, "text/plain", "same words").await;
        }
        let company = make("correspondents", json!({"name": "Bergwerk"})).await;
        let tag = make("tags", json!({"name": "Winter"})).await;
        let state = make("custom_fields", json!({"name": "State", "data_type": "select", "extra_data": {"select_options": ["Open", "Settled"]}})).await;
        let memo = make(
            "custom_fields",
            json!({"name": "Memo", "data_type": "longtext"}),
        )
        .await;
        let (_, _, f) = call(
            &app,
            "GET",
            &format!("/api/custom_fields/{state}/"),
            Some(&t),
            None,
            None,
        )
        .await;
        let settled = f["extra_data"]["select_options"][1]["id"].clone();
        let bulk = async |method: &str, parameters: Value| {
            let b = json!({"documents": docs, "method": method, "parameters": parameters});
            post("/api/documents/bulk_edit/", b).await
        };
        for (method, p, words) in [
            (
                "set_correspondent",
                json!({"correspondent": company}),
                "Bergwerk",
            ),
            ("add_tag", json!({"tag": tag}), "Winter"),
            (
                "modify_custom_fields",
                json!({"add_custom_fields": {(state.to_string()): settled}, "remove_custom_fields": []}),
                "settled",
            ),
            // words on two lines are two words
            (
                "modify_custom_fields",
                json!({"add_custom_fields": {(memo.to_string()): "first\nsecond"}, "remove_custom_fields": []}),
                "second",
            ),
            // either way of writing it finds the other
            (
                "modify_custom_fields",
                json!({"add_custom_fields": {(memo.to_string()): "Hauptstraße"}, "remove_custom_fields": []}),
                "HAUPTSTRASSE",
            ),
            (
                "modify_custom_fields",
                json!({"add_custom_fields": {(memo.to_string()): "Fussweg second"}, "remove_custom_fields": []}),
                "fu%C3%9Fweg",
            ),
        ] {
            assert_eq!(found(&app, &t, words).await, 0);
            let (s, _, j) = bulk(method, p).await;
            assert_eq!(
                (s, j["affected_documents"].as_array().map(Vec::len)),
                (StatusCode::OK, Some(300)),
                "{j}"
            );
            assert_eq!(found(&app, &t, words).await, 300, "{words}");
        }
        // what is not there cannot be set, and one document of somebody else keeps all as they are
        for (method, p) in [
            ("set_correspondent", json!({"correspondent": 999})),
            ("set_document_type", json!({"document_type": 999})),
            ("add_tag", json!({"tag": 999})),
            (
                "modify_tags",
                json!({"add_tags": [tag, 999], "remove_tags": []}),
            ),
            (
                "modify_custom_fields",
                json!({"add_custom_fields": {(memo.to_string()): "x", "999": "x"}, "remove_custom_fields": [state]}),
            ),
        ] {
            let (s, _, j) = bulk(method, p).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{method}: {j}");
        }
        assert_eq!(found(&app, &t, "second+Bergwerk+Winter+settled").await, 300);
        let (_, mine) = account(&app, &t, "meg", json!(["view_document", "change_document"])).await;
        crate::sql::query("UPDATE documents SET owner_id = 1 WHERE id = 300")
            .execute(&st.pool)
            .await
            .unwrap();
        share(&st, "document", 300, 2, &["view"]).await;
        let b = json!({"documents": docs, "method": "remove_tag", "parameters": {"tag": tag}});
        let (s, _, _) = call(
            &app,
            "POST",
            "/api/documents/bulk_edit/",
            Some(&mine),
            Some(b),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        assert_eq!(found(&app, &t, "Winter").await, 300);

        // a label with a new name, and one that is gone
        let u = format!("/api/correspondents/{company}/");
        let (s, _, _) = call(
            &app,
            "PATCH",
            &u,
            Some(&t),
            Some(json!({"name": "Steinbruch"})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(
            (
                found(&app, &t, "Steinbruch").await,
                found(&app, &t, "Bergwerk").await
            ),
            (300, 0)
        );
        let (s, _, _) = call(&app, "DELETE", &u, Some(&t), None, None).await;
        assert_eq!(s, StatusCode::NO_CONTENT);
        assert_eq!(found(&app, &t, "Steinbruch").await, 0);

        // the way to the trash, back, and for good
        assert_eq!(bulk("delete", json!({})).await.0, StatusCode::OK);
        assert_eq!(found(&app, &t, "same").await, 0);
        let (s, _, _) = post(
            "/api/trash/",
            json!({"action": "restore", "documents": docs}),
        )
        .await;
        assert_eq!((s, found(&app, &t, "same").await), (StatusCode::OK, 300));
        let (s, _, _) = post("/api/trash/", json!({"action": "empty", "documents": docs})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "they are not in the trash");
        bulk("delete", json!({})).await;
        // nothing chosen is not everything
        let (s, _, j) = post("/api/trash/", json!({"action": "empty", "documents": []})).await;
        assert_eq!((s, &j["doc_ids"]), (StatusCode::OK, &json!([])));
        let (s, _, _) = post("/api/trash/", json!({"action": "restore"})).await;
        assert_eq!((s, found(&app, &t, "same").await), (StatusCode::OK, 300));
        bulk("delete", json!({})).await;
        let (s, _, _) = post("/api/trash/", json!({"action": "empty"})).await;
        let left: i64 = crate::sql::scalar(
            "SELECT (SELECT count(*) FROM documents) + (SELECT count(*) FROM object_perms)",
        )
        .fetch_one(&st.pool)
        .await
        .unwrap();
        assert_eq!((s, left), (StatusCode::OK, 0));
    }

    #[tokio::test]
    async fn views_are_taken_whole_or_not_at_all() {
        let (app, _st, _d) = app().await;
        let t = login(&app).await;
        let (ann, anns) = account(&app, &t, "ann", json!(["view_savedview"])).await;
        let send = async |method: &str, uri: &str, b: Value| {
            let (s, _, j) = call(&app, method, uri, Some(&t), Some(b), None).await;
            (s, j)
        };
        let all = json!({
            "name": " Bills ", "sort_field": "created", "sort_reverse": true, "page_size": 50, "display_mode": "table", "display_fields": ["title"],
            "filter_rules": [{"rule_type": 6, "value": 3}, {"rule_type": 7}], "set_permissions": {"view": {"users": [ann]}},
        });
        let (s, v) = send("POST", "/api/saved_views/", all).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        assert_eq!(
            (
                &v["name"],
                &v["filter_rules"],
                &v["page_size"],
                &v["display_fields"]
            ),
            (
                &json!("Bills"),
                &json!([{"rule_type": 6, "value": "3"}, {"rule_type": 7, "value": null}]),
                &json!(50),
                &json!(["title"])
            )
        );
        let uri = format!("/api/saved_views/{}/", v["id"]);
        let (s, _, _) = call(&app, "GET", &uri, Some(&anns), None, None).await;
        assert_eq!(s, StatusCode::OK, "shared with her");
        for (field, bad) in [
            ("name", json!(null)),
            ("name", json!(" ")),
            ("filter_rules", json!("x")),
            ("filter_rules", json!([{"value": "1"}])),
            ("filter_rules", json!([{"rule_type": 6, "value": [1]}])),
            ("page_size", json!(0)),
            ("page_size", json!("x")),
            ("display_mode", json!("x")),
            ("display_fields", json!([1])),
            ("sort_reverse", json!("yes")),
            ("owner", json!([1])),
            ("set_permissions", json!({"view": {"users": [999]}})),
        ] {
            // the good part of it comes first
            let mut b = json!({"icon": "bank", "sort_field": "title"});
            b[field] = bad;
            let (s, j) = send("PATCH", &uri, b.clone()).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{b}: {j}");
            assert!(j[field].is_array(), "{b}: {j}");
        }
        assert_eq!(
            send("PATCH", &uri, json!({})).await.1,
            v,
            "nothing was changed"
        );
        let (s, v) = send(
            "PATCH",
            &uri,
            json!({"page_size": null, "sort_field": null}),
        )
        .await;
        assert_eq!(
            (s, &v["page_size"], &v["sort_field"]),
            (StatusCode::OK, &json!(null), &json!(null))
        );
    }

    /// Deleting a view that belongs to someone else is an error, not a silent success.
    #[tokio::test]
    async fn saved_view_delete_reports_what_it_did() {
        let (app, _st, _d) = app().await;
        let admin = login(&app).await;
        call(
            &app,
            "POST",
            "/api/users/",
            Some(&admin),
            Some(json!({"username": "erika", "password": "Erika-pass-1", "user_permissions": ["view_savedview", "delete_savedview"]})),
            None,
        )
        .await;
        let (_, _, j) = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(json!({"username": "erika", "password": "Erika-pass-1"})),
            None,
        )
        .await;
        let erika = j["token"].as_str().unwrap().to_string();
        let (s, _, v) = call(
            &app,
            "POST",
            "/api/saved_views/",
            Some(&admin),
            Some(json!({"name": "v", "filter_rules": []})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        let uri = format!("/api/saved_views/{}/", v["id"]);
        for (token, want) in [
            (&erika, StatusCode::NOT_FOUND),
            (&admin, StatusCode::NO_CONTENT),
            (&admin, StatusCode::NOT_FOUND),
        ] {
            assert_eq!(
                call(&app, "DELETE", &uri, Some(token), None, None).await.0,
                want
            );
        }
    }

    /// Whoever manages users or groups cannot gain or hand out what they do not have.
    #[tokio::test]
    async fn user_managers_cannot_exceed_their_own_permissions() {
        let (app, _st, _d) = app().await;
        let admin = login(&app).await;
        let post = async |uri: &str, t: &str, b: Value| {
            call(&app, "POST", uri, Some(t), Some(b), None).await
        };
        let patch = async |uri: &str, t: &str, b: Value| {
            call(&app, "PATCH", uri, Some(t), Some(b), None).await
        };
        let (_, _, own) = post(
            "/api/groups/",
            &admin,
            json!({"name": "own", "permissions": ["view_tag"]}),
        )
        .await;
        let (_, _, other) = post(
            "/api/groups/",
            &admin,
            json!({"name": "other", "permissions": []}),
        )
        .await;
        let mine = json!([
            "view_user",
            "add_user",
            "change_user",
            "add_group",
            "change_group",
            "view_document"
        ]);
        let (_, _, helper) = post("/api/users/", &admin, json!({"username": "helper", "password": "Helper-pass-1", "user_permissions": mine, "groups": [own["id"]]})).await;
        let (_, _, strong) = post("/api/users/", &admin, json!({"username": "strong", "password": "Strong-pass-1", "user_permissions": ["delete_document"]})).await;
        let (_, _, weak) = post("/api/users/", &admin, json!({"username": "weak", "password": "Weak-pass-11", "user_permissions": ["view_document"]})).await;
        let (_, _, staff) = post(
            "/api/users/",
            &admin,
            json!({"username": "staff", "password": "Staff-pass-1", "is_staff": true}),
        )
        .await;
        // more only through a group, and disabled: still not to be taken over
        let (_, _, big) = post(
            "/api/groups/",
            &admin,
            json!({"name": "big", "permissions": ["delete_document"]}),
        )
        .await;
        let (_, _, member) = post("/api/users/", &admin, json!({"username": "member", "password": "Member-pass-1", "groups": [big["id"]], "is_active": false})).await;
        let (_, _, j) = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(json!({"username": "helper", "password": "Helper-pass-1"})),
            None,
        )
        .await;
        let t = j["token"].as_str().unwrap().to_string();
        let user = |u: &Value| format!("/api/users/{}/", u["id"]);
        let group = |g: &Value| format!("/api/groups/{}/", g["id"]);

        for (uri, b) in [
            (
                user(&helper),
                json!({"user_permissions": ["change_user", "delete_document"]}),
            ),
            (user(&helper), json!({"groups": [own["id"], other["id"]]})),
            (user(&helper), json!({"is_staff": true})),
            (
                user(&weak),
                json!({"user_permissions": ["delete_document"]}),
            ),
            (user(&strong), json!({"password": "Stolen-pass-1"})),
            (
                user(&member),
                json!({"password": "Stolen-pass-1", "is_active": true}),
            ),
            (user(&staff), json!({"password": "Stolen-pass-1"})),
            (
                group(&own),
                json!({"permissions": ["view_tag", "delete_document"]}),
            ),
        ] {
            let (s, _, j) = patch(&uri, &t, b.clone()).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "PATCH {uri} {b}: {j}");
        }
        for (uri, b) in [
            (
                "/api/users/",
                json!({"username": "x", "password": "Xxxx-pass-1", "user_permissions": ["delete_document"]}),
            ),
            (
                "/api/users/",
                json!({"username": "x", "password": "Xxxx-pass-1", "groups": [other["id"]]}),
            ),
            (
                "/api/groups/",
                json!({"name": "x", "permissions": ["delete_document"]}),
            ),
        ] {
            let (s, _, j) = post(uri, &t, b.clone()).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "POST {uri} {b}: {j}");
        }

        // within their own permissions they work as before
        for (uri, b) in [
            (
                user(&weak),
                json!({"password": "Fresh-pass-1", "user_permissions": ["view_document", "view_user"], "groups": [own["id"]]}),
            ),
            // the whole object sent back, password masked, permissions the helper lacks unchanged
            (user(&strong), {
                let mut s = strong.clone();
                s["first_name"] = "S".into();
                s
            }),
            (user(&strong), json!({"user_permissions": []})),
            (user(&helper), json!({"password": "Helper-pass-2"})),
            (
                group(&big),
                json!({"name": "bigger", "permissions": ["delete_document", "view_tag"]}),
            ),
        ] {
            let (s, _, j) = patch(&uri, &t, b.clone()).await;
            assert_eq!(s, StatusCode::OK, "PATCH {uri} {b}: {j}");
        }
        let (s, _, _) = post("/api/users/", &t, json!({"username": "new", "password": "Newx-pass-1", "user_permissions": ["view_document"]})).await;
        assert_eq!(s, StatusCode::CREATED);
        let (s, _, _) = patch(&user(&weak), &admin, json!({"user_permissions": ["delete_document"], "groups": [other["id"]], "is_staff": true})).await;
        assert_eq!(s, StatusCode::OK, "a superuser may grant anything");
    }

    /// Checks behind the web UI's share link, custom field and merge dialogs.
    #[tokio::test]
    async fn share_links_custom_fields_and_originals_are_guarded() {
        let (app, st, _d) = app().await;
        let admin = login(&app).await;
        let now = "2026-01-01T00:00:00Z";
        for id in [1, 2] {
            // without an owner: everyone may change them
            crate::sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename) VALUES (?,'a','','application/pdf','c','2024-01-01',?,?,?)")
                .bind(id).bind(now).bind(now).bind(format!("{id:07}.pdf")).execute(&st.pool).await.unwrap();
        }
        let post = async |uri: &str, t: &str, b: Value| {
            call(&app, "POST", uri, Some(t), Some(b), None).await
        };
        let patch = async |uri: &str, t: &str, b: Value| {
            call(&app, "PATCH", uri, Some(t), Some(b), None).await
        };
        post("/api/users/", &admin, json!({"username": "eve", "password": "Eve-pass-111", "user_permissions": ["view_document", "change_document", "change_sharelink"]})).await;
        let body = json!({"username": "eve", "password": "Eve-pass-111"});
        let (_, _, j) = call(&app, "POST", "/api/token/", None, Some(body), None).await;
        let eve = j["token"].as_str().unwrap().to_string();

        let end = "2030-01-01T00:00:00Z";
        let body = json!({"document": 1, "expiration": end});
        let (s, _, link) = post("/api/share_links/", &admin, body).await;
        assert_eq!(s, StatusCode::CREATED);
        let uri = format!("/api/share_links/{}/", link["id"]);
        let (s, _, _) = patch(&uri, &eve, json!({"expiration": null})).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        let (_, _, j) = call(&app, "GET", &uri, Some(&admin), None, None).await;
        assert_eq!(j["expiration"], end, "someone else's link is unchanged");

        for (uri, b) in [
            (
                "/api/documents/merge/",
                json!({"documents": [1, 2], "delete_originals": true}),
            ),
            (
                "/api/documents/bulk_edit/",
                json!({"documents": [1], "method": "split", "parameters": {"pages": [[1]], "delete_originals": true}}),
            ),
        ] {
            let (s, _, j) = post(uri, &eve, b).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{uri}: {j}");
        }

        let field = |n: &str| json!({"name": n, "data_type": "string"});
        post("/api/custom_fields/", &admin, field("one")).await;
        let (_, _, two) = post("/api/custom_fields/", &admin, field("two")).await;
        let uri = format!("/api/custom_fields/{}/", two["id"]);
        // conditions name the field by id or by name
        let set = json!({"custom_fields": [{"field": two["id"], "value": "blue sky"}]});
        patch("/api/documents/1/", &admin, set).await;
        for (field, op, hits) in [
            (two["id"].clone(), "icontains", 1),
            ("two".into(), "icontains", 1),
            ("one".into(), "icontains", 0),
        ] {
            let q = json!([field, op, "sky"]).to_string();
            let q = q.replace('"', "%22").replace(' ', "%20");
            let uri = format!("/api/documents/?custom_field_query={q}");
            let (_, _, j) = call(&app, "GET", &uri, Some(&admin), None, None).await;
            assert_eq!(j["count"], hits, "{uri}");
        }
        let (s, _, j) = patch(&uri, &admin, json!({"name": "one"})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(j["name"][0].as_str().unwrap().contains("already exists"));
    }

    /// An account with the given permissions, and a token for it.
    async fn account(app: &Router, admin: &str, name: &str, perms: Value) -> (i64, String) {
        let b = json!({"username": name, "password": "Some-pass-111", "user_permissions": perms});
        let (s, _, u) = call(app, "POST", "/api/users/", Some(admin), Some(b), None).await;
        assert_eq!(s, StatusCode::CREATED, "{u}");
        let b = json!({"username": name, "password": "Some-pass-111"});
        let (_, _, j) = call(app, "POST", "/api/token/", None, Some(b), None).await;
        (
            u["id"].as_i64().unwrap(),
            j["token"].as_str().unwrap().to_string(),
        )
    }

    async fn document(st: &AppState, id: i64, owner: Option<i64>, mime: &str, content: &str) {
        let now = "2026-01-01T00:00:00Z";
        crate::sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename, owner_id) VALUES (?,'t',?,?,?,'2024-01-01',?,?,?,?)")
            .bind(id).bind(content).bind(mime).bind(format!("c{id}")).bind(now).bind(now).bind(format!("{id:07}")).bind(owner)
            .execute(&st.pool).await.unwrap();
        crate::search::reindex_document(&st.pool, id).await.unwrap();
    }

    async fn share(st: &AppState, kind: &str, id: i64, user: i64, perms: &[&str]) {
        for p in perms {
            crate::sql::query("INSERT INTO object_perms (object_type, object_id, subject_type, subject_id, perm) VALUES (?,?,'user',?,?)")
                .bind(kind).bind(id).bind(user).bind(*p).execute(&st.pool).await.unwrap();
        }
    }

    /// What cannot be understood is refused. Before, an owner that was no number made something visible to everybody.
    #[tokio::test]
    async fn owners_and_permissions_have_to_exist() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let (ann, _) = account(&app, &t, "ann", json!([])).await;
        document(&st, 1, Some(1), "text/plain", "text").await;
        let send = async |method: &str, uri: &str, b: Value| {
            call(&app, method, uri, Some(&t), Some(b), None).await
        };
        let (s, _, tag) = send("POST", "/api/tags/", json!({"name": "a"})).await;
        assert_eq!((s, &tag["owner"]), (StatusCode::CREATED, &json!(1)));
        let tag = format!("/api/tags/{}/", tag["id"]);
        let bulk =
            |p: Value| json!({"documents": [1], "method": "set_permissions", "parameters": p});
        let objects = |k: &str, v: &Value| json!({"objects": [1], "object_type": "tags", "operation": "set_permissions", k: v});
        let users = |v: Value| json!({"view": {"users": v}});
        for owner in [
            json!("x"),
            json!([ann]),
            json!(1.5),
            json!(999),
            json!(true),
        ] {
            for (m, uri, b) in [
                ("PATCH", "/api/documents/1/", json!({"owner": owner})),
                ("PATCH", &tag, json!({"owner": owner})),
                ("POST", "/api/tags/", json!({"name": "b", "owner": owner})),
                (
                    "POST",
                    "/api/documents/bulk_edit/",
                    bulk(json!({"owner": owner})),
                ),
                ("POST", "/api/bulk_edit_objects/", objects("owner", &owner)),
            ] {
                let (s, _, j) = send(m, uri, b).await;
                assert_eq!(s, StatusCode::BAD_REQUEST, "{uri} {owner}: {j}");
            }
        }
        for sp in [
            json!(5),
            json!({"view": [ann]}),
            users(json!(ann)),
            users(json!(["x"])),
            users(json!([999])),
        ] {
            for (m, uri, b) in [
                (
                    "PATCH",
                    "/api/documents/1/",
                    json!({"title": "new", "set_permissions": sp}),
                ),
                ("PATCH", &tag, json!({"name": "new", "set_permissions": sp})),
                (
                    "POST",
                    "/api/tags/",
                    json!({"name": "b", "set_permissions": sp}),
                ),
                (
                    "POST",
                    "/api/documents/bulk_edit/",
                    bulk(json!({"owner": null, "set_permissions": sp})),
                ),
                (
                    "POST",
                    "/api/bulk_edit_objects/",
                    objects("permissions", &sp),
                ),
            ] {
                let (s, _, j) = send(m, uri, b).await;
                assert_eq!(s, StatusCode::BAD_REQUEST, "{uri} {sp}: {j}");
            }
        }
        for b in [
            json!({"title": null}),
            json!({"content": null}),
            json!({"content": ["x"]}),
        ] {
            let (s, _, _) = send("PATCH", "/api/documents/1/", b).await;
            assert_eq!(s, StatusCode::BAD_REQUEST);
        }
        let (s, _, _) = send("POST", "/api/tags/", json!({"name": "b", "parent": 1})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        let get = async |u: &str| call(&app, "GET", u, Some(&t), None, None).await.2;
        let d = get("/api/documents/1/?full_perms=true").await;
        assert_eq!(
            (
                &d["owner"],
                &d["title"],
                &d["content"],
                &d["permissions"]["view"]["users"]
            ),
            (&json!(1), &json!("t"), &json!("text"), &json!([])),
            "nothing was changed"
        );
        assert_eq!(get("/api/tags/").await["count"], 1);
        assert_eq!(get(&tag).await["name"], "a");

        let b = json!({"owner": ann.to_string(), "title": 5, "set_permissions": users(json!([1]))});
        let (s, _, d) = send("PATCH", "/api/documents/1/", b).await;
        assert_eq!(
            (s, &d["owner"], &d["title"]),
            (StatusCode::OK, &json!(ann), &json!("5"))
        );
        let (_, _, d) = send("PATCH", "/api/documents/1/", json!({"owner": null})).await;
        assert!(d["owner"].is_null());
    }

    /// A value of the wrong kind was taken for none, and none takes away what is there.
    #[tokio::test]
    async fn values_of_the_wrong_kind_take_nothing_away() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        document(&st, 1, None, "text/plain", "text").await;
        document(&st, 2, None, "text/plain", "text").await;
        for q in [
            "INSERT INTO correspondents (id, name) VALUES (1, 'A'), (2, 'B')",
            "INSERT INTO tags (id, name, is_inbox_tag) VALUES (1, 'a', 0), (2, 'b', 0), (3, 'Inbox', 1), (4, 'Later', 1)",
            "UPDATE documents SET correspondent_id = 1",
            "INSERT INTO document_tags (document_id, tag_id) VALUES (1, 1), (1, 3)",
        ] {
            crate::sql::query(q).execute(&st.pool).await.unwrap();
        }
        let send = async |method: &str, uri: &str, b: Value| {
            let (s, _, j) = call(&app, method, uri, Some(&t), Some(b), None).await;
            (s, j)
        };
        let bulk = async |docs: Value, method: &str, p: Value| {
            let b = json!({"documents": docs, "method": method, "parameters": p});
            send("POST", "/api/documents/bulk_edit/", b).await
        };
        for (docs, method, p) in [
            (
                json!([1]),
                "set_correspondent",
                json!({"correspondent": "x"}),
            ),
            (
                json!([1]),
                "set_correspondent",
                json!({"correspondent": [2]}),
            ),
            (json!([1]), "set_correspondent", json!({})),
            (json!([1]), "set_correspondent", json!("x")),
            (json!([1]), "add_tag", json!({"tag": "x"})),
            (
                json!([1]),
                "modify_tags",
                json!({"add_tags": [2, null], "remove_tags": [1]}),
            ),
            (json!([1]), "modify_tags", json!({"add_tags": 2})),
            (
                json!([1]),
                "modify_custom_fields",
                json!({"add_custom_fields": {"x": 1}}),
            ),
            (json!(["x"]), "delete", json!({})),
            (json!(true), "delete", json!({})),
            (json!([1]), "delete_pages", json!({"pages": [1, "x"]})),
            (json!([1, 2]), "merge", json!({"delete_originals": "maybe"})),
        ] {
            let (s, j) = bulk(docs.clone(), method, p.clone()).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{method} {docs} {p}: {j}");
        }
        for b in [
            json!({"tags": [2, "x"]}),
            json!({"tags": [null]}),
            json!({"created": 20250102}),
            json!({"archive_serial_number": -1}),
            json!({"remove_inbox_tags": "maybe"}),
        ] {
            let (s, j) = send("PATCH", "/api/documents/1/", b.clone()).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{b}: {j}");
        }
        let trash = async |b: Value| send("POST", "/api/trash/", b).await.0;
        bulk(json!([2]), "delete", json!({})).await;
        for docs in [json!(null), json!("x"), json!([null])] {
            let b = json!({"action": "empty", "documents": docs});
            assert_eq!(trash(b).await, StatusCode::BAD_REQUEST);
        }
        assert_eq!(
            trash(json!({"action": "restore", "documents": ["2"]})).await,
            StatusCode::OK
        );
        send("POST", "/api/ui_settings/", json!({"settings": {"a": 1}})).await;
        let (s, _) = send("POST", "/api/ui_settings/", json!({"settings": 5})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        let get = async |u: &str| call(&app, "GET", u, Some(&t), None, None).await.2;
        assert_eq!(get("/api/ui_settings/").await["settings"]["a"], 1);
        let d = get("/api/documents/1/").await;
        assert_eq!(
            (&d["correspondent"], &d["tags"]),
            (&json!(1), &json!([1, 3]))
        );

        // numbers as text are numbers, as with paperless-ngx
        let (s, _) = bulk(
            json!(["1"]),
            "set_correspondent",
            json!({"correspondent": "2"}),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        // checked: inbox tags go, except one that is just added
        let b = json!({"tags": ["2", 3, 4], "remove_inbox_tags": true});
        let (_, d) = send("PATCH", "/api/documents/1/", b).await;
        assert_eq!(
            (&d["correspondent"], &d["tags"]),
            (&json!(2), &json!([2, 4]))
        );

        // whoever cannot make superusers cannot do so in another way of writing either
        let all = json!(["view_user", "change_user", "add_user"]);
        let (_, meg) = account(&app, &t, "meg", all).await;
        let (ann, _) = account(&app, &t, "ann", json!([])).await;
        let uri = format!("/api/users/{ann}/");
        for on in [json!(true), json!("true"), json!(1)] {
            let b = Some(json!({"is_superuser": on}));
            let (s, _, _) = call(&app, "PATCH", &uri, Some(&meg), b, None).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{on}");
        }
        let (s, j) = send("PATCH", &uri, json!({"is_active": "false", "email": null})).await;
        assert_eq!((s, &j["is_active"]), (StatusCode::OK, &json!(false)));
        for b in [
            json!({"is_active": "no"}),
            json!({"groups": "x"}),
            json!({"username": 5}),
            json!({"first_name": [1]}),
        ] {
            assert_eq!(send("PATCH", &uri, b).await.0, StatusCode::BAD_REQUEST);
        }
    }

    #[tokio::test]
    async fn slips_in_options_permissions_and_templates_are_said() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let send = async |method: &str, uri: &str, b: Value| {
            let (s, _, j) = call(&app, method, uri, Some(&t), Some(b), None).await;
            (s, j)
        };
        let options = |l: Value| json!({"select_options": l});
        for (uri, field, b) in [
            (
                "/api/custom_fields/",
                "extra_data",
                json!({"name": "a", "data_type": "select"}),
            ),
            (
                "/api/custom_fields/",
                "extra_data",
                json!({"name": "a", "data_type": "select", "extra_data": options(json!([]))}),
            ),
            (
                "/api/custom_fields/",
                "extra_data",
                json!({"name": "a", "data_type": "select", "extra_data": options(json!([{"label": " "}]))}),
            ),
            (
                "/api/custom_fields/",
                "extra_data",
                json!({"name": "a", "data_type": "string", "extra_data": "x"}),
            ),
            (
                "/api/groups/",
                "permissions",
                json!({"name": "a", "permissions": ["view_documents"]}),
            ),
            (
                "/api/groups/",
                "permissions",
                json!({"name": "a", "permissions": "view_document"}),
            ),
            (
                "/api/users/",
                "user_permissions",
                json!({"username": "a", "password": "long-enough-1", "user_permissions": ["nope"]}),
            ),
            ("/api/storage_paths/", "path", json!({"name": "a"})),
            (
                "/api/storage_paths/",
                "path",
                json!({"name": "a", "path": " "}),
            ),
            (
                "/api/storage_paths/",
                "path",
                json!({"name": "a", "path": "{{ tittle }}"}),
            ),
        ] {
            let (s, j) = send("POST", uri, b.clone()).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{b}: {j}");
            assert!(j[field].is_array(), "{b}: {j}");
        }

        // what documents are found by follows the options of a field, and goes with it
        document(&st, 1, None, "text/plain", "text").await;
        let b = json!({"name": "Kind", "data_type": "select", "extra_data": options(json!(["Red", "Blue"]))});
        let (s, f) = send("POST", "/api/custom_fields/", b).await;
        assert_eq!(s, StatusCode::CREATED, "{f}");
        let (red, blue) = (
            &f["extra_data"]["select_options"][0]["id"],
            &f["extra_data"]["select_options"][1]["id"],
        );
        let uri = format!("/api/custom_fields/{}/", f["id"]);
        send(
            "PATCH",
            "/api/documents/1/",
            json!({"custom_fields": [{"field": f["id"], "value": red}]}),
        )
        .await;
        assert_eq!(found(&app, &t, "red").await, 1);
        let renamed = json!([{"id": red, "label": "Crimson"}, {"id": blue, "label": "Blue"}]);
        send("PATCH", &uri, json!({"extra_data": options(renamed)})).await;
        assert_eq!(
            (
                found(&app, &t, "red").await,
                found(&app, &t, "crimson").await
            ),
            (0, 1)
        );
        send(
            "PATCH",
            &uri,
            json!({"extra_data": options(json!([{"id": blue, "label": "Blue"}]))}),
        )
        .await;
        let (_, d) = send("PATCH", "/api/documents/1/", json!({})).await;
        assert!(d["custom_fields"][0]["value"].is_null(), "{d}");
        send(
            "PATCH",
            "/api/documents/1/",
            json!({"custom_fields": [{"field": f["id"], "value": blue}]}),
        )
        .await;
        assert_eq!(found(&app, &t, "blue").await, 1);
        let (s, _, _) = call(&app, "DELETE", &uri, Some(&t), None, None).await;
        assert_eq!(
            (s, found(&app, &t, "blue").await),
            (StatusCode::NO_CONTENT, 0)
        );

        // a template from elsewhere can stay, but not be made
        crate::sql::query("INSERT INTO storage_paths (id, name, path, owner_id) VALUES (5, 'old', '{{ title|upper }}', 1)")
            .execute(&st.pool).await.unwrap();
        let (s, j) = send(
            "PATCH",
            "/api/storage_paths/5/",
            json!({"name": "new", "path": "{{ title|upper }}"}),
        )
        .await;
        assert_eq!((s, &j["name"]), (StatusCode::OK, &json!("new")), "{j}");
        let (s, _) = send(
            "PATCH",
            "/api/storage_paths/5/",
            json!({"path": "{{ title|lower }}"}),
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        let vars = crate::files::template_vars(&st, 1).await.unwrap().unwrap();
        for v in vars.keys() {
            assert_eq!(crate::files::check_template(&format!("{{{v}}}")), Ok(()));
        }
        assert_eq!(vars.len(), 22);
    }

    /// Something shared with a user can be changed as far as allowed, but not taken over or destroyed.
    #[tokio::test]
    async fn sharing_is_not_ownership() {
        let (app, st, _d) = app().await;
        let admin = login(&app).await;
        let all = json!([
            "view_document",
            "change_document",
            "delete_document",
            "view_tag",
            "change_tag",
            "delete_tag"
        ]);
        let (eve_id, eve) = account(&app, &admin, "eve", all).await;
        let (_, mal) = account(
            &app,
            &admin,
            "mal",
            json!(["view_document", "change_document"]),
        )
        .await;
        document(&st, 1, Some(1), "application/pdf", "x").await; // shared with eve to change
        document(&st, 2, Some(1), "application/pdf", "x").await; // shared to view
        document(&st, 3, Some(eve_id), "application/pdf", "x").await;
        document(&st, 4, Some(1), "application/pdf", "x").await; // not shared
        document(&st, 5, None, "application/pdf", "x").await;
        share(&st, "document", 1, eve_id, &["view", "change"]).await;
        share(&st, "document", 2, eve_id, &["view"]).await;
        let post = async |uri: &str, t: &str, b: Value| {
            call(&app, "POST", uri, Some(t), Some(b), None).await
        };
        let patch = async |uri: &str, t: &str, b: Value| {
            call(&app, "PATCH", uri, Some(t), Some(b), None).await
        };
        let mine = json!({"view": {"users": [eve_id], "groups": []}, "change": {"users": [eve_id], "groups": []}});

        for b in [
            json!({"owner": eve_id}),
            json!({"owner": null}),
            json!({"set_permissions": {}}),
        ] {
            let (s, _, j) = patch("/api/documents/1/", &eve, b.clone()).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{b}: {j}");
        }
        let same = json!({"title": "new", "owner": 1, "set_permissions": mine});
        let (s, _, j) = patch("/api/documents/1/", &eve, same).await;
        assert_eq!((s, &j["title"]), (StatusCode::OK, &json!("new")));
        let own = json!({"set_permissions": {"view": {"users": [1]}}});
        assert_eq!(
            patch("/api/documents/3/", &eve, own).await.0,
            StatusCode::OK
        );
        let b =
            json!({"documents": [1], "method": "set_permissions", "parameters": {"owner": eve_id}});
        let (s, _, _) = post("/api/documents/bulk_edit/", &eve, b).await;
        assert_eq!(s, StatusCode::FORBIDDEN);

        // one that is not shared looks like one that does not exist
        for id in [4, 999] {
            let b = json!({"documents": [id]});
            let (s, _, _) = post("/api/documents/selection_data/", &eve, b).await;
            assert_eq!(s, StatusCode::BAD_REQUEST);
        }
        let b = json!({"documents": [3, 5], "metadata_document_id": 4});
        let (s, _, j) = post("/api/documents/merge/", &eve, b).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(j["metadata_document_id"].is_array(), "{j}");

        // trash: restoring needs change permission, emptying ownership, both delete_document
        crate::sql::query("UPDATE documents SET deleted_at = '2026-01-02T00:00:00Z'")
            .execute(&st.pool)
            .await
            .unwrap();
        for (t, id, action, want) in [
            (&mal, 5, "empty", StatusCode::FORBIDDEN),
            (&mal, 5, "restore", StatusCode::FORBIDDEN),
            (&eve, 2, "restore", StatusCode::FORBIDDEN),
            (&eve, 2, "empty", StatusCode::FORBIDDEN),
            (&eve, 1, "empty", StatusCode::FORBIDDEN),
            (&eve, 4, "empty", StatusCode::BAD_REQUEST),
            (&eve, 1, "restore", StatusCode::OK),
        ] {
            let b = json!({"documents": [id], "action": action});
            let (s, _, j) = post("/api/trash/", t, b).await;
            assert_eq!(s, want, "{action} {id}: {j}");
        }
        // "empty all" leaves what belongs to others
        let (s, _, _) = post("/api/trash/", &eve, json!({"action": "empty"})).await;
        assert_eq!(s, StatusCode::OK);
        let left: Vec<i64> = crate::sql::scalar("SELECT id FROM documents ORDER BY id")
            .fetch_all(&st.pool)
            .await
            .unwrap();
        assert_eq!(left, [1, 2, 4]);

        // labels in bulk
        let (_, _, tag) = post("/api/tags/", &admin, json!({"name": "private"})).await;
        let id = tag["id"].as_i64().unwrap();
        share(&st, "tag", id, eve_id, &["view"]).await;
        let bulk = |op: &str| json!({"objects": [id], "object_type": "tags", "operation": op, "owner": eve_id});
        for op in ["delete", "set_permissions"] {
            let (s, _, _) = post("/api/bulk_edit_objects/", &eve, bulk(op)).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{op}");
        }
        let (s, _, _) = post("/api/bulk_edit_objects/", &admin, bulk("delete")).await;
        assert_eq!(s, StatusCode::OK);
        let uri = format!("/api/tags/{id}/");
        let (s, _, _) = call(&app, "GET", &uri, Some(&admin), None, None).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }

    /// Words of documents a user may not see are not given away by the search helpers.
    #[tokio::test]
    async fn search_helpers_keep_other_documents_private() {
        let (app, st, _d) = app().await;
        let admin = login(&app).await;
        let (_, eve) = account(&app, &admin, "eve", json!(["view_document"])).await;
        let (_, nobody) = account(&app, &admin, "nobody", json!([])).await;
        document(&st, 1, Some(1), "text/plain", "kontokorrent geheimnis").await;
        document(&st, 2, None, "text/plain", "kontoauszug geheimnis").await;
        let get = async |uri: &str, t: &str| call(&app, "GET", uri, Some(t), None, None).await;
        let auto = "/api/search/autocomplete/?term=konto";
        assert_eq!(get(auto, &admin).await.2.as_array().unwrap().len(), 2);
        assert_eq!(get(auto, &eve).await.2, json!(["kontoauszug"]));
        assert_eq!(get(auto, &nobody).await.0, StatusCode::FORBIDDEN);
        let like = "/api/documents/?more_like_id=";
        assert_eq!(get(&format!("{like}1"), &eve).await.2["count"], 0);
        assert_eq!(get(&format!("{like}2"), &admin).await.2["count"], 1);
        let (_, _, j) = get("/api/search/?query=geheimnis", &nobody).await;
        assert_eq!(j["total"], 0, "{j}");
    }

    #[tokio::test]
    async fn stored_secrets_are_not_given_out() {
        let (app, st, _d) = app().await;
        let admin = login(&app).await;
        let (_, eve) = account(&app, &admin, "eve", json!(["view_document"])).await;
        let b = json!({"name": "m", "password": "imap-secret"});
        let (s, _, m) = call(
            &app,
            "POST",
            "/api/mail_accounts/",
            Some(&admin),
            Some(b),
            None,
        )
        .await;
        assert_eq!(
            (s, &m["password"]),
            (StatusCode::CREATED, &json!("**********"))
        );
        let uri = format!("/api/mail_accounts/{}/", m["id"]);
        for (method, uri, body) in [
            ("GET", "/api/mail_accounts/", None),
            ("GET", uri.as_str(), None),
            ("PATCH", uri.as_str(), Some(json!({"name": "x"}))),
            ("DELETE", uri.as_str(), None),
            ("POST", "/api/workflows/", Some(json!({"name": "x"}))),
        ] {
            let (s, _, _) = call(&app, method, uri, Some(&eve), body, None).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{method} {uri}");
        }
        // sending the mask back keeps the value
        let (_, _, j) = call(&app, "PATCH", &uri, Some(&admin), Some(m), None).await;
        assert_eq!(j["password"], "**********");
        let stored: String = crate::sql::scalar("SELECT body FROM stub_objects")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert!(stored.contains("imap-secret"), "{stored}");

        let b = json!({"llm_api_key": "sk-secret", "app_title": "Archive"});
        for b in [b, json!({"llm_api_key": "**********"})] {
            call(&app, "PATCH", "/api/config/1/", Some(&admin), Some(b), None).await;
        }
        let (_, _, j) = call(&app, "GET", "/api/config/1/", Some(&eve), None, None).await;
        assert_eq!(
            (&j["llm_api_key"], &j["app_title"]),
            (&json!("**********"), &json!("Archive"))
        );
        let stored: String = crate::sql::scalar("SELECT value FROM meta WHERE key = 'app_config'")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert!(stored.contains("sk-secret"), "{stored}");
    }

    #[tokio::test]
    async fn settings_from_the_web_ui_take_effect_at_once() {
        let (app, st, _d) = app().await;
        let admin = login(&app).await;
        let (_, eve) = account(&app, &admin, "eve", json!(["view_uisettings"])).await;
        let patch = |t: String, b: Value| {
            let app = app.clone();
            async move { call(&app, "PATCH", "/api/config/1/", Some(&t), Some(b), None).await }
        };

        assert_eq!(st.cfg.filename_format(), None);
        let b = json!({"filename_format": "{title}", "empty_trash_delay": 7, "app_title": "Archive", "mode": "off"});
        let (s, _, j) = patch(admin.clone(), b).await;
        assert_eq!(s, StatusCode::OK, "{j}");
        assert_eq!(j["environment"]["empty_trash_delay"], 30);
        assert_eq!(st.cfg.empty_trash_delay_days(), 7);
        let id = ingest(&st, "note.txt", b"hello").await;
        let name: String = crate::sql::scalar("SELECT filename FROM documents WHERE id = ?")
            .bind(id)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert_eq!(name, "note.txt");
        // everyone is told the archive's name and how long the trash is kept, but not the rest
        let (_, _, j) = call(&app, "GET", "/api/ui_settings/", Some(&eve), None, None).await;
        assert_eq!(
            (&j["settings"]["app_title"], &j["settings"]["trash_delay"]),
            (&json!("Archive"), &json!(7))
        );
        let (_, _, j) = call(&app, "GET", "/api/config/", Some(&eve), None, None).await;
        assert!(j[0].get("environment").is_none(), "{j}");

        // a value that cannot be used changes nothing, and only administrators change anything
        for b in [
            json!({"empty_trash_delay": 0, "app_title": "x"}),
            json!({"mode": "sometimes"}),
        ] {
            let (s, _, j) = patch(admin.clone(), b).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{j}");
        }
        let (s, _, _) = patch(eve, json!({"empty_trash_delay": 1})).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        assert_eq!(st.cfg.empty_trash_delay_days(), 7);

        // sending back all of an answer is fine, and stores no facts about the server
        let (_, _, all) = call(&app, "GET", "/api/config/1/", Some(&admin), None, None).await;
        let (s, _, _) = patch(admin.clone(), all).await;
        assert_eq!(s, StatusCode::OK);
        let stored: String = crate::sql::scalar("SELECT value FROM meta WHERE key = 'app_config'")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert!(!stored.contains("environment"), "{stored}");

        // null: back to the environment; the rest survives a restart
        patch(admin.clone(), json!({"filename_format": null})).await;
        assert_eq!(st.cfg.filename_format(), None);
        st.cfg.choose(&Value::Null);
        crate::api::misc::load_config(&st).await.unwrap();
        assert_eq!(st.cfg.empty_trash_delay_days(), 7);
        call(&app, "DELETE", "/api/config/1/", Some(&admin), None, None).await;
        assert_eq!(st.cfg.empty_trash_delay_days(), 30);
    }

    #[tokio::test]
    async fn share_links_end_and_previews_run_no_scripts() {
        let (app, st, _d) = app().await;
        let admin = login(&app).await;
        let (_, eve) = account(
            &app,
            &admin,
            "eve",
            json!(["view_document", "view_sharelink"]),
        )
        .await;
        let (_, sly) = account(&app, &admin, "sly", json!(["add_sharelink"])).await;
        document(&st, 1, None, "text/html", "x").await;
        document(&st, 2, None, "image/svg+xml", "x").await;
        document(&st, 3, None, "application/pdf", "x").await;
        for id in 1..=3 {
            std::fs::write(st.cfg.originals_dir().join(format!("{id:07}")), "<script>").unwrap();
        }
        for (id, want) in [
            (1, "text/plain; charset=utf-8"),
            (2, "application/octet-stream"),
            (3, "application/pdf"),
        ] {
            let uri = format!("/api/documents/{id}/preview/");
            let (s, h, _) = call(&app, "GET", &uri, Some(&admin), None, None).await;
            assert_eq!(
                (s, h[header::CONTENT_TYPE].to_str().unwrap()),
                (StatusCode::OK, want)
            );
        }

        let post = async |t: &str, exp: Value| {
            let b = json!({"document": 1, "file_version": "original", "expiration": exp});
            call(&app, "POST", "/api/share_links/", Some(t), Some(b), None).await
        };
        assert_eq!(post(&sly, Value::Null).await.0, StatusCode::FORBIDDEN);
        for bad in [json!("soon"), json!(5), json!("")] {
            assert_eq!(post(&admin, bad).await.0, StatusCode::BAD_REQUEST);
        }
        for (exp, want) in [
            (json!(null), StatusCode::OK),
            (json!("2199-01-01"), StatusCode::OK),
            (json!("2020-01-01"), StatusCode::NOT_FOUND),
            (json!("2020-01-01T10:00:00"), StatusCode::NOT_FOUND),
        ] {
            let (s, _, l) = post(&admin, exp.clone()).await;
            assert_eq!(s, StatusCode::CREATED, "{l}");
            let uri = format!("/share/{}", l["slug"].as_str().unwrap());
            assert_eq!(
                call(&app, "GET", &uri, None, None, None).await.0,
                want,
                "{exp}"
            );
        }
        // stored by an earlier version or an import, and unreadable: no longer valid instead of forever
        crate::sql::query("UPDATE share_links SET expiration = 'soon', slug = 'abc' WHERE id = 1")
            .execute(&st.pool)
            .await
            .unwrap();
        let (s, _, _) = call(&app, "GET", "/share/abc", None, None, None).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        // who may only see the document does not get the links others made
        crate::sql::query("UPDATE documents SET owner_id = 1")
            .execute(&st.pool)
            .await
            .unwrap();
        let eve_id: i64 = crate::sql::scalar("SELECT id FROM users WHERE username = 'eve'")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        share(&st, "document", 1, eve_id, &["view"]).await;
        let uri = "/api/documents/1/share_links/";
        let n = async |t: &str| {
            let (_, _, j) = call(&app, "GET", uri, Some(t), None, None).await;
            j.as_array().unwrap().len()
        };
        assert_eq!((n(&admin).await, n(&eve).await), (4, 0));
    }

    /// Knowing the password is no way around the throttling of the second factor, and a session none around the password.
    #[tokio::test]
    async fn second_factor_cannot_be_guessed_or_replaced() {
        let (app, st, _d) = app().await;
        let admin = login(&app).await;
        let (id, token) = account(&app, &admin, "otto2fa", json!(["view_tag"])).await;
        let hash = crate::enc::hex(<sha2::Sha256 as sha2::Digest>::digest(b"aaaaa-bbbbb"));
        crate::sql::query("INSERT INTO mfa_totp (user_id, secret, recovery_codes, created) VALUES (?, ?, ?, 'now')")
            .bind(id).bind(mfa::new_secret()).bind(json!([hash]).to_string()).execute(&st.pool).await.unwrap();
        let b = json!({"secret": mfa::new_secret(), "code": "123456"});
        let (s, _, j) = call(
            &app,
            "POST",
            "/api/profile/totp/",
            Some(&token),
            Some(b),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{j}");

        // one recovery code used twice at the same moment works once
        let (a, b) = tokio::join!(
            mfa::verify_login(&st.pool, id, "aaaaa-bbbbb"),
            mfa::verify_login(&st.pool, id, "aaaaa-bbbbb")
        );
        assert!(a.unwrap() != b.unwrap());

        let basic = format!("Basic {}", crate::enc::b64("otto2fa:Some-pass-111"));
        let mut last = StatusCode::OK;
        for _ in 0..9 {
            let b = json!({"username": "otto2fa", "password": "Some-pass-111", "code": "wrong"});
            last = call(&app, "POST", "/api/token/", None, Some(b), None)
                .await
                .0;
            raw(
                &app,
                "GET",
                "/api/tags/",
                &[("authorization", &basic)],
                None,
            )
            .await;
        }
        assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);

        // an administrator's reset also ends what signed in before
        let uri = format!("/api/users/{id}/");
        let b = json!({"password": "Other-pass-222"});
        call(&app, "PATCH", &uri, Some(&admin), Some(b), None).await;
        let (s, _, _) = call(&app, "GET", "/api/profile/", Some(&token), None, None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn imports_an_uploaded_export_in_parts() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let manifest = json!([
            {"model": "auth.user", "pk": 9, "fields": {"username": "eve", "password": "x"}},
            {"model": "documents.document", "pk": 40, "fields": {"title": "Imported", "content": "", "mime_type": "text/plain", "checksum": "", "created": "2023-05-04"}, "__exported_file_name__": "a.txt"},
        ]);
        let mut z = crate::zipw::ZipWriter::new(Vec::new());
        z.add_file("manifest.json", manifest.to_string().as_bytes(), true)
            .unwrap();
        z.add_file("a.txt", b"hello", false).unwrap();
        let zip = z.finish().unwrap();
        let put = async |token: &str, offset: usize, part: &[u8]| {
            let req = Request::builder()
                .method("PUT")
                .uri(format!(
                    "/api/import/upload/?name=e.zip&size={}&offset={offset}",
                    zip.len()
                ))
                .header("authorization", format!("Token {token}"))
                .body(Body::from(part.to_vec()))
                .unwrap();
            app.clone().oneshot(req).await.unwrap().status()
        };
        let wait = async |state: &str| {
            for _ in 0..2400 {
                let j = call(&app, "GET", "/api/import/", Some(&t), None, None)
                    .await
                    .2;
                if j["state"] == state {
                    return j;
                }
                assert_ne!(j["state"], "failed", "{j}");
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            panic!("never {state}");
        };
        let run = async || {
            call(
                &app,
                "POST",
                "/api/import/run/",
                Some(&t),
                Some(json!({})),
                None,
            )
            .await
            .0
        };
        // administrators only
        crate::auth::create_user(&st.pool, "carl", "pw", false)
            .await
            .unwrap();
        let carl = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(json!({"username": "carl", "password": "pw"})),
            None,
        )
        .await
        .2;
        let carl = carl["token"].as_str().unwrap();
        assert_eq!(put(carl, 0, &zip).await, StatusCode::FORBIDDEN);
        for (m, p) in [("GET", ""), ("DELETE", ""), ("POST", "run/")] {
            let s = call(&app, m, &format!("/api/import/{p}"), Some(carl), None, None)
                .await
                .0;
            assert_eq!(s, StatusCode::FORBIDDEN);
        }

        assert_eq!(run().await, StatusCode::CONFLICT);
        assert_eq!(put(&t, 0, &zip[..100]).await, StatusCode::OK);
        assert_eq!(put(&t, 50, &zip[50..]).await, StatusCode::CONFLICT);
        assert_eq!(put(&t, 100, &zip[100..]).await, StatusCode::OK);
        let j = wait("ready").await;
        assert_eq!(j["summary"]["documents"], 1);
        assert_eq!(j["summary"]["new_users"], json!(["eve"]));
        let n = async || {
            crate::sql::scalar::<i64>("SELECT count(*) FROM documents WHERE id = 40")
                .fetch_one(&st.pool)
                .await
                .unwrap()
        };
        assert_eq!(n().await, 0, "nothing is imported before it is confirmed");
        assert_eq!(run().await, StatusCode::ACCEPTED);
        let j = wait("done").await;
        assert_eq!(j["report"]["imported"], 1, "{j}");
        assert_eq!(n().await, 1);
        assert!(!st.cfg.media_root.join("import-upload").exists());

        // a file that is no export says so and can be replaced
        let s = call(&app, "DELETE", "/api/import/", Some(&t), None, None)
            .await
            .0;
        assert_eq!(s, StatusCode::NO_CONTENT);
        let junk = vec![b'x'; zip.len()];
        assert_eq!(put(&t, 0, &junk).await, StatusCode::OK);
        for _ in 0..2400 {
            if call(&app, "GET", "/api/import/", Some(&t), None, None)
                .await
                .2["state"]
                == "failed"
            {
                assert_eq!(put(&t, 0, &zip).await, StatusCode::OK);
                wait("ready").await;
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("never failed");
    }

    /// Work through the queue once, as the workers do.
    async fn work(st: &AppState) {
        while crate::ingest::work_once(st).await.unwrap() {}
    }

    async fn ingest(st: &AppState, name: &str, bytes: &[u8]) -> i64 {
        let p = st.cfg.data_dir.join("tmp").join(name);
        std::fs::write(&p, bytes).unwrap();
        crate::ingest::enqueue_file(st, &p, name, None, json!({}), true, "api_upload")
            .await
            .unwrap();
        work(st).await;
        crate::sql::scalar("SELECT max(id) FROM documents")
            .fetch_one(&st.pool)
            .await
            .unwrap()
    }

    /// The task that was made last.
    async fn task_id(st: &AppState) -> String {
        crate::sql::scalar("SELECT task_id FROM tasks ORDER BY id DESC LIMIT 1")
            .fetch_one(&st.pool)
            .await
            .unwrap()
    }

    fn jpeg(img: image::RgbImage) -> Vec<u8> {
        let mut b = vec![];
        image::DynamicImage::ImageRgb8(img)
            .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut b, 92,
            ))
            .unwrap();
        b
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn documents_of_one_name_never_share_a_file() {
        let (_app, st, _d) = app().await;
        let sp =
            crate::sql::query("INSERT INTO storage_paths (name, path) VALUES ('s', 'all/{title}')")
                .execute(&st.pool)
                .await
                .unwrap()
                .last_insert_rowid();
        for i in 0..200 {
            let n = format!("{i}.txt");
            let p = st.cfg.data_dir.join("tmp").join(&n);
            std::fs::write(&p, format!("number {i}")).unwrap();
            let o = json!({"title": "Same", "storage_path": sp});
            crate::ingest::enqueue_file(&st, &p, &n, None, o, true, "api_upload")
                .await
                .unwrap();
        }
        let workers = (0..8).map(|_| {
            let st = st.clone();
            tokio::spawn(async move { work(&st).await })
        });
        for w in workers.collect::<Vec<_>>() {
            w.await.unwrap();
        }
        let rows = crate::sql::query("SELECT filename, content FROM documents")
            .fetch_all(&st.pool)
            .await
            .unwrap();
        assert_eq!(rows.len(), 200);
        for r in rows {
            let (f, text): (String, String) = (r.get("filename"), r.get("content"));
            let on_disk = std::fs::read_to_string(st.cfg.originals_dir().join(&f)).unwrap();
            assert_eq!(on_disk.trim(), text.trim(), "{f}");
        }
    }

    #[tokio::test]
    async fn a_crash_leaves_no_half_documents() {
        let (_app, st, _d) = app().await;
        let p = st.cfg.data_dir.join("tmp/a.txt");
        std::fs::write(&p, "whole").unwrap();
        crate::ingest::enqueue_file(&st, &p, "a.txt", None, json!({}), true, "api_upload")
            .await
            .unwrap();
        // as if the server had been stopped after the entry was made, before the files were there
        crate::sql::query("UPDATE tasks SET status = 'STARTED', attempts = 1")
            .execute(&st.pool)
            .await
            .unwrap();
        crate::sql::query("INSERT INTO documents (title, content, mime_type, checksum, created, modified, added, filename) VALUES ('a', 'whole', 'text/plain', 'x', '2026-01-01', '', '', '')")
            .execute(&st.pool)
            .await
            .unwrap();
        crate::ingest::recover(&st).await.unwrap();
        work(&st).await;
        let names: Vec<String> = crate::sql::scalar("SELECT filename FROM documents")
            .fetch_all(&st.pool)
            .await
            .unwrap();
        assert_eq!(names.len(), 1);
        let kept = std::fs::read(st.cfg.originals_dir().join(&names[0])).unwrap();
        assert_eq!(kept, b"whole");
        assert!(!p.exists(), "only now is the upload gone");
    }

    #[tokio::test]
    async fn a_document_that_was_taken_in_is_not_taken_in_again_after_a_crash() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let id = ingest(&st, "a.txt", b"whole").await;
        // as if the server had been stopped before the task was marked as done
        let source = st.cfg.data_dir.join("tmp/a.txt");
        std::fs::write(&source, "whole").unwrap();
        for sql in [
            "UPDATE tasks SET status = 'STARTED', result = NULL, result_data = NULL, date_done = NULL",
            "DELETE FROM documents_fts",
        ] {
            crate::sql::query(sql).execute(&st.pool).await.unwrap();
        }
        crate::ingest::recover(&st).await.unwrap();
        work(&st).await;
        let ids: Vec<i64> = crate::sql::scalar("SELECT id FROM documents")
            .fetch_all(&st.pool)
            .await
            .unwrap();
        assert_eq!(ids, [id]);
        assert!(!source.exists());
        assert_eq!(found(&app, &t, "whole").await, 1);
        let (_, _, j) = call(&app, "GET", "/api/tasks/", Some(&t), None, None).await;
        assert_eq!(j["results"][0]["status"], "success", "{j}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn many_changes_at_once_all_take_place() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        for id in 1..=40 {
            document(&st, id, None, "text/plain", "x").await;
        }
        let new = |kind: &str| format!("/api/{kind}/");
        let name = Some(json!({"name": "Zebra"}));
        let (_, _, c) = call(
            &app,
            "POST",
            &new("correspondents"),
            Some(&t),
            name.clone(),
            None,
        )
        .await;
        let (_, _, tag) = call(&app, "POST", &new("tags"), Some(&t), name, None).await;
        let body = json!({"correspondent": c["id"], "tags": [tag["id"]]});
        let started = std::time::Instant::now();
        let all = (1..=40).map(|id| {
            let (app, t, body) = (app.clone(), t.clone(), body.clone());
            tokio::spawn(async move {
                let uri = format!("/api/documents/{id}/");
                call(&app, "PATCH", &uri, Some(&t), Some(body), None)
                    .await
                    .0
            })
        });
        for one in all.collect::<Vec<_>>() {
            assert_eq!(one.await.unwrap(), StatusCode::OK);
        }
        assert!(started.elapsed().as_secs() < 10);
    }

    #[tokio::test]
    async fn a_change_is_finished_when_nobody_waits_for_it_any_more() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        document(&st, 1, None, "text/plain", "x").await;
        // the request comes as far as the database, which is busy, and then the connection is gone
        let busy = st.pool.begin().await.unwrap();
        let change = Some(json!({"title": "Quagga"}));
        let request = call(&app, "PATCH", "/api/documents/1/", Some(&t), change, None);
        let wait = std::time::Duration::from_millis(300);
        assert!(tokio::time::timeout(wait, request).await.is_err());
        busy.commit().await.unwrap();
        for _ in 0..100 {
            if found(&app, &t, "Quagga").await == 1 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the change got lost");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn pages_turned_twice_at_once_are_turned_twice() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let page = crate::pdfgen::PdfPage {
            img: image::DynamicImage::new_luma8(10, 10),
            dpi: 72.0,
            jpeg: None,
            words: vec![],
            size_pt: Some((200.0, 100.0)),
        };
        let mut pdf = crate::pdfgen::Pdf::new();
        pdf.add(&page).unwrap();
        let id = ingest(&st, "a.pdf", &pdf.finish("a").unwrap()).await;
        let body = json!({"documents": [id], "method": "rotate", "parameters": {"degrees": 90}});
        let turn = || {
            call(
                &app,
                "POST",
                "/api/documents/bulk_edit/",
                Some(&t),
                Some(body.clone()),
                None,
            )
        };
        let (a, b) = tokio::join!(turn(), turn());
        assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
        let file: String = crate::sql::scalar("SELECT filename FROM documents")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        let doc = lopdf::Document::load(st.cfg.originals_dir().join(file)).unwrap();
        let page = *doc.get_pages().values().next().unwrap();
        assert_eq!(crate::ingest::pdf_turns(&doc, page), 2);
    }

    #[tokio::test]
    async fn a_new_time_of_change_comes_with_the_new_file() {
        use crate::sheet::tests::{TILTED, photo};
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let id = ingest(&st, "photo.jpg", &jpeg(photo(TILTED, 80, false))).await;
        let state = async || -> (String, String, Option<String>, Option<String>) {
            let r = crate::sql::query("SELECT modified, checksum, archive_checksum, archive_filename FROM documents WHERE id = ?")
                .bind(id).fetch_one(&st.pool).await.unwrap();
            (
                r.get("modified"),
                r.get("checksum"),
                r.get("archive_checksum"),
                r.get("archive_filename"),
            )
        };
        let uri = format!("/api/documents/{id}/crops/");
        let (_, _, j) = call(&app, "GET", &uri, Some(&t), None, None).await;
        let corners = j["pages"][0]["corners"].clone();
        for (c, want) in [(corners, 0.728), (Value::Null, 0.75)] {
            let before = state().await;
            let b = json!({"pages": [{"page": 1, "corners": c}]});
            call(&app, "POST", &uri, Some(&t), Some(b), None).await;
            // as a phone does that looks at the wrong moment
            let watch = async {
                loop {
                    let now = state().await;
                    if now.0 != before.0 {
                        let w = shapes(&st, id).await[0];
                        assert!((w - want).abs() < 0.004, "{w} instead of {want}");
                        let a = st.cfg.archive_dir().join(now.3.unwrap());
                        let sum = crate::enc::hex(<sha2::Sha256 as sha2::Digest>::digest(
                            std::fs::read(a).unwrap(),
                        ));
                        assert_eq!(now.2.as_ref(), Some(&sum));
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_micros(200)).await;
                }
            };
            tokio::join!(work(&st), watch);
        }
        let left = std::fs::read_dir(st.cfg.archive_dir()).unwrap().count();
        assert_eq!(left, 1, "no temporary files stay");
    }

    /// Width divided by height of every page of the archive version; empty if there is none.
    async fn shapes(st: &AppState, id: i64) -> Vec<f32> {
        let a: Option<String> =
            crate::sql::scalar("SELECT archive_filename FROM documents WHERE id = ?")
                .bind(id)
                .fetch_one(&st.pool)
                .await
                .unwrap();
        let Some(a) = a else { return vec![] };
        let d = lopdf::Document::load(st.cfg.archive_dir().join(a)).unwrap();
        d.get_pages()
            .values()
            .map(|p| {
                let (w, h) = crate::ingest::pdf_page_size(&d, *p).unwrap();
                w / h
            })
            .collect()
    }

    #[tokio::test]
    async fn an_upload_that_does_not_fit_is_cut_on_request_and_can_be_undone() {
        use crate::sheet::tests::{TILTED, page, photo};
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let get = async |uri: String| call(&app, "GET", &uri, Some(&t), None, None).await;
        let post = async |id: i64, body: Value| {
            let uri = format!("/api/documents/{id}/crops/");
            call(&app, "POST", &uri, Some(&t), Some(body), None).await
        };
        let cut = |s: f32| (s - 0.74).abs() < 0.05;
        let whole = |s: f32| (s - 0.75).abs() < 0.001;

        // a photo, and a page that fits
        let good = ingest(&st, "good.jpg", &jpeg(page(0.0))).await;
        let (_, _, j) = get(format!("/api/documents/{good}/crops/")).await;
        assert_eq!(j, json!({"page_count": 1, "pages": []}));
        let sent = jpeg(photo(TILTED, 80, false));
        let id = ingest(&st, "photo.jpg", &sent).await;
        let (_, _, j) = get(format!("/api/documents/{id}/crops/")).await;
        let p = j["pages"][0].clone();
        assert_eq!((&p["page"], &p["state"]), (&json!(1), &json!("suggested")));
        assert!(whole(shapes(&st, id).await[0]), "nothing is cut unasked");

        // looking at it
        let flat: Vec<String> = p["corners"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| [c[0].to_string(), c[1].to_string()])
            .collect();
        for (q, ok) in [
            (String::new(), true),
            (format!("?side=300&corners={}", flat.join(",")), true),
            ("?corners=0,0,1".into(), false),
        ] {
            let (s, h, _) = get(format!("/api/documents/{id}/crops/1/image/{q}")).await;
            assert_eq!(s == StatusCode::OK, ok, "{q}");
            assert_eq!(h["content-type"] == "image/jpeg", ok);
        }
        let (s, _, _) = get(format!("/api/documents/{id}/crops/2/image/")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);

        // nonsense is refused
        for bad in [
            json!({}),
            json!({"pages": []}),
            json!({"pages": [{"page": 2, "corners": p["corners"]}]}),
            json!({"pages": [{"page": 1, "corners": [[0, 0], [1, 1]]}]}),
            json!({"pages": [{"page": 1, "corners": [[0, 0], [0, 1], [1, 1], [1, 0]]}]}),
        ] {
            assert_eq!(
                post(id, bad.clone()).await.0,
                StatusCode::BAD_REQUEST,
                "{bad}"
            );
        }

        // accept, read again, undo
        let accept = json!({"pages": [{"page": 1, "corners": p["corners"]}]});
        let undo = json!({"pages": [{"page": 1, "corners": null}]});
        let (s, _, j) = post(id, accept.clone()).await;
        assert!(s == StatusCode::OK && j["task_id"].is_string(), "{j}");
        work(&st).await;
        assert!(cut(shapes(&st, id).await[0]), "{:?}", shapes(&st, id).await);
        // the same once more changes nothing
        assert_eq!(post(id, accept).await.2["task_id"], Value::Null);
        crate::ingest::enqueue_reprocess(&st, id, None)
            .await
            .unwrap();
        work(&st).await;
        assert!(
            cut(shapes(&st, id).await[0]),
            "reading the text again keeps the cut"
        );
        let uri = format!("/api/documents/{id}/download/?original=true");
        let req = Request::get(uri).header("authorization", format!("Token {t}"));
        let r = app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let b = axum::body::to_bytes(r.into_body(), 1 << 24).await.unwrap();
        assert_eq!(b, sent, "the original is as it was sent");
        assert!(post(id, undo.clone()).await.2["task_id"].is_string());
        work(&st).await;
        assert!(whole(shapes(&st, id).await[0]));
        let (_, _, j) = get(format!("/api/documents/{id}/crops/")).await;
        assert_eq!(
            j["pages"][0]["state"], "dismissed",
            "and it is not proposed again"
        );

        // a PDF: page 1 fits, page 2 does not
        let pages: Vec<_> = [page(0.0), photo(TILTED, 80, false)]
            .into_iter()
            .map(|img| crate::pdfgen::PdfPage {
                size_pt: Some((595.0, 595.0 * img.height() as f32 / img.width() as f32)),
                img: image::DynamicImage::ImageRgb8(img),
                jpeg: None,
                words: vec![],
                dpi: 72.0,
            })
            .collect();
        let pdf = crate::pdfgen::build(&pages, "t").unwrap();
        let id = ingest(&st, "scan.pdf", &pdf).await;
        let (_, _, j) = get(format!("/api/documents/{id}/crops/")).await;
        assert_eq!(j["pages"].as_array().unwrap().len(), 1);
        let p = j["pages"][0].clone();
        assert_eq!((&p["page"], &p["state"]), (&json!(2), &json!("suggested")));
        let accept = json!({"pages": [{"page": 2, "corners": p["corners"]}]});
        assert_eq!(post(id, accept).await.0, StatusCode::OK);
        work(&st).await;
        let s = shapes(&st, id).await;
        assert!(
            s.len() == 2 && (s[0] - 0.707).abs() < 0.01 && cut(s[1]),
            "{s:?}"
        );
        // the cut goes with its page when the ones before it are deleted, and turns with it
        let edit = async |method: &str, parameters: Value| {
            let b = json!({"documents": [id], "method": method, "parameters": parameters});
            let uri = "/api/documents/bulk_edit/";
            let (s, _, j) = call(&app, "POST", uri, Some(&t), Some(b), None).await;
            assert_eq!(s, StatusCode::OK, "{j}");
        };
        edit("delete_pages", json!({"pages": [1]})).await;
        work(&st).await;
        let s = shapes(&st, id).await;
        assert!(s.len() == 1 && cut(s[0]), "{s:?}");
        edit("rotate", json!({"degrees": 90})).await;
        let turned = 1.0 / shapes(&st, id).await[0];
        assert!(cut(turned));
        let (_, _, j) = get(format!("/api/documents/{id}/crops/")).await;
        assert_eq!(
            (&j["pages"][0]["page"], &j["pages"][0]["state"]),
            (&json!(1), &json!("applied"))
        );

        // somebody who may only look
        crate::auth::create_user(&st.pool, "guest", "pw", false)
            .await
            .unwrap();
        let (_, _, g) = call(
            &app,
            "POST",
            "/api/token/",
            None,
            Some(json!({"username": "guest", "password": "pw"})),
            None,
        )
        .await;
        let uri = format!("/api/documents/{id}/crops/");
        let (s, _, _) = call(&app, "POST", &uri, g["token"].as_str(), Some(undo), None).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
    }

    /// The first page of the archive version: how its picture is stored, and the document's text.
    async fn stored(st: &AppState, id: i64) -> (String, String) {
        let r = crate::sql::query("SELECT archive_filename, content FROM documents WHERE id = ?")
            .bind(id)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        let Some(a) = r.get::<Option<String>, _>("archive_filename") else {
            return (String::new(), r.get("content"));
        };
        let d = lopdf::Document::load(st.cfg.archive_dir().join(a)).unwrap();
        let page = d.get_pages()[&1];
        let imgs = d.get_page_images(page).unwrap();
        let how = format!(
            "{} {}",
            imgs[0].filters.clone().unwrap_or_default().join(","),
            imgs[0].color_space.clone().unwrap_or_default()
        );
        (how, r.get("content"))
    }

    #[tokio::test]
    async fn scans_are_cleaned_up_on_request_only() {
        use crate::sheet::tests::{TILTED, page, photo};
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let send = async |uri: String, body: Value| {
            call(&app, "POST", &uri, Some(&t), Some(body), None).await
        };
        let get = async |uri: String| call(&app, "GET", &uri, Some(&t), None, None).await;
        let sent = jpeg(photo(TILTED, 80, true));
        let id = ingest(&st, "photo.jpg", &sent).await;
        let looks = format!("/api/documents/{id}/looks/");
        let (_, _, j) = get(looks.clone()).await;
        assert_eq!(j, json!({"page_count": 1, "pictures": [1], "pages": []}));
        let before = stored(&st, id).await.0;
        assert_eq!(before, "DCTDecode DeviceRGB", "nothing is changed unasked");

        // looking at it changes nothing
        for (q, ok) in [("bw", true), ("original", true), ("sepia", false)] {
            let uri = format!("/api/documents/{id}/crops/1/image/?side=200&look={q}");
            let (s, h, _) = get(uri).await;
            assert_eq!(s == StatusCode::OK, ok, "{q}");
            assert_eq!(h["content-type"] == "image/jpeg", ok);
        }
        for bad in [
            json!({}),
            json!({"look": "sepia"}),
            json!({"look": "bw", "pages": []}),
            json!({"look": "bw", "pages": [2]}),
            json!({"look": "bw", "pages": ["1"]}),
            json!({"look": "bw", "smooth": "yes"}),
            json!({"look": "original", "smooth": true}),
        ] {
            let (s, _, _) = send(looks.clone(), bad.clone()).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}");
        }

        // together with a cut, which stays when the look changes and the other way round
        let (_, _, j) = get(format!("/api/documents/{id}/crops/")).await;
        let cut = json!({"pages": [{"page": 1, "corners": j["pages"][0]["corners"]}]});
        send(format!("/api/documents/{id}/crops/"), cut).await;
        for (look, how) in [
            ("color", "DCTDecode DeviceRGB"),
            ("gray", "DCTDecode DeviceGray"),
            ("bw", "CCITTFaxDecode DeviceGray"),
        ] {
            let (s, _, j) = send(looks.clone(), json!({"look": look})).await;
            assert!(s == StatusCode::OK && j["task_id"].is_string(), "{j}");
            work(&st).await;
            assert_eq!(stored(&st, id).await.0, how);
            let w = shapes(&st, id).await[0];
            assert!((w - 0.74).abs() < 0.05, "still cut: {w}");
        }
        let (_, _, j) = send(looks.clone(), json!({"look": "bw", "smooth": false})).await;
        assert_eq!(j["task_id"], Value::Null, "it looks like that already");
        // without its creases: another look, and taken from the photo with the same cut
        let uri = format!("/api/documents/{id}/crops/1/image/?side=200&look=bw&smooth=1");
        assert_eq!(get(uri).await.0, StatusCode::OK);
        let (_, _, j) = send(looks.clone(), json!({"look": "bw", "smooth": true})).await;
        assert!(j["task_id"].is_string(), "{j}");
        work(&st).await;
        assert_eq!(stored(&st, id).await.0, "CCITTFaxDecode DeviceGray");
        let w = shapes(&st, id).await[0];
        assert!((w - 0.74).abs() < 0.05, "still cut: {w}");
        assert_eq!(
            get(looks.clone()).await.2["pages"],
            json!([{"page": 1, "look": "bw", "smooth": true}])
        );
        // the thumbnail shows it, and the original is as it was sent
        let thumb = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
        let thumb = image::open(thumb).unwrap().to_luma8();
        let white = thumb.iter().filter(|v| **v > 250).count();
        assert!(white * 2 > thumb.len(), "{white} of {}", thumb.len());
        let f: String = crate::sql::scalar("SELECT filename FROM documents WHERE id = ?")
            .bind(id)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert_eq!(std::fs::read(st.cfg.originals_dir().join(f)).unwrap(), sent);
        // undone
        send(looks.clone(), json!({"look": "original"})).await;
        work(&st).await;
        assert_eq!(stored(&st, id).await.0, "DCTDecode DeviceRGB");
        assert_eq!(get(looks.clone()).await.2["pages"], json!([]));

        // a PDF: text, a scan that brought its text, and a scan
        let scan = |img| crate::pdfgen::PdfPage {
            size_pt: Some((595.0, 842.0)),
            img: image::DynamicImage::ImageRgb8(img),
            jpeg: None,
            words: vec![crate::ocr::Word {
                text: "Schichtwort-das-lang-genug-ist".into(),
                x: 300.0,
                y: 300.0,
                w: 400.0,
                h: 20.0,
                conf: 0.9,
                line: 0,
            }],
            dpi: 72.0,
        };
        let pages = [scan(page(0.0)), scan(page(0.0)), scan(page(0.0))];
        let mut pdf =
            lopdf::Document::load_mem(&crate::pdfgen::build(&pages, "t").unwrap()).unwrap();
        let first = pdf.get_pages()[&1];
        let text = "Diese Seite besteht aus echtem Text und bleibt.";
        crate::pdfgen::tests::write_text(&mut pdf, first, text);
        let mut b = vec![];
        pdf.save_to(&mut b).unwrap();
        let pid = ingest(&st, "mixed.pdf", &b).await;
        let looks = format!("/api/documents/{pid}/looks/");
        assert_eq!(get(looks.clone()).await.2["pictures"], json!([2, 3]));
        assert!(shapes(&st, pid).await.is_empty(), "no archive version yet");
        let (s, _, e) = send(looks.clone(), json!({"look": "gray", "pages": [1]})).await;
        assert!(s == StatusCode::BAD_REQUEST && e.to_string().contains("not a picture"));
        send(looks.clone(), json!({"look": "gray", "smooth": true})).await;
        work(&st).await;
        assert_eq!(
            get(looks.clone()).await.2["pages"],
            json!([
                {"page": 2, "look": "gray", "smooth": true},
                {"page": 3, "look": "gray", "smooth": true}
            ])
        );
        let a: String = crate::sql::scalar("SELECT archive_filename FROM documents WHERE id = ?")
            .bind(pid)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        let a = st.cfg.archive_dir().join(a);
        let d = lopdf::Document::load(&a).unwrap();
        assert!(d.extract_text(&[1]).unwrap().contains("echtem Text"));
        let color = |d: &lopdf::Document, n: u32| {
            let i = d.get_page_images(d.get_pages()[&n]).unwrap();
            i[0].color_space.clone().unwrap()
        };
        assert_eq!(
            (color(&d, 2), color(&d, 3)),
            ("DeviceGray".into(), "DeviceGray".into())
        );
        // a look goes with its page when one before it is deleted
        send(looks.clone(), json!({"look": "original", "pages": [2]})).await;
        let edit =
            json!({"documents": [pid], "method": "delete_pages", "parameters": {"pages": [1]}});
        send("/api/documents/bulk_edit/".into(), edit).await;
        work(&st).await;
        assert_eq!(
            get(looks.clone()).await.2["pages"],
            json!([{"page": 2, "look": "gray", "smooth": true}])
        );

        // several at once: what has no scans is left out, and what looks like that already
        document(&st, 90, None, "text/plain", "x").await;
        let bulk = |docs: Value, look: &str| json!({"documents": docs, "method": "clean_up", "parameters": {"look": look}});
        let uri = || "/api/documents/bulk_edit/".to_string();
        let (s, _, j) = send(uri(), bulk(json!([id, pid, 90]), "color")).await;
        assert!(s == StatusCode::OK, "{j}");
        assert_eq!(j["affected_documents"], json!([id, pid]));
        let (_, _, j) = send(uri(), bulk(json!([id, pid]), "color")).await;
        assert_eq!(j["affected_documents"], json!([]));
        let (s, _, _) = send(uri(), bulk(json!([90]), "color")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);

        // somebody who may only look
        crate::auth::create_user(&st.pool, "guest", "pw", false)
            .await
            .unwrap();
        let who = json!({"username": "guest", "password": "pw"});
        let (_, _, g) = call(&app, "POST", "/api/token/", None, Some(who), None).await;
        let b = Some(json!({"look": "bw"}));
        let (s, _, _) = call(&app, "POST", &looks, g["token"].as_str(), b, None).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_document_is_read_by_one_worker_at_a_time() {
        let (_app, st, _d) = app().await;
        document(&st, 1, None, "text/plain", "x").await;
        document(&st, 2, None, "text/plain", "x").await;
        crate::ingest::enqueue_recrop(&st, 1, None).await.unwrap();
        crate::sql::query("UPDATE tasks SET status = 'STARTED'")
            .execute(&st.pool)
            .await
            .unwrap();
        crate::ingest::enqueue_reprocess(&st, 1, None)
            .await
            .unwrap();
        crate::ingest::enqueue_reprocess(&st, 2, None)
            .await
            .unwrap();
        let waiting = "SELECT count(*) FROM tasks WHERE status = 'PENDING'";
        work(&st).await;
        let n: i64 = crate::sql::scalar(waiting)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert_eq!(n, 1, "document 2 does not wait, document 1 does");
        crate::sql::query("UPDATE tasks SET status = 'SUCCESS' WHERE status = 'STARTED'")
            .execute(&st.pool)
            .await
            .unwrap();
        work(&st).await;
        let n: i64 = crate::sql::scalar(waiting)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn who_sends_a_pdf_with_a_password_is_told_why_it_has_no_text() {
        use lopdf::{EncryptionState, EncryptionVersion, Permissions};
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let page = crate::pdfgen::PdfPage {
            img: image::DynamicImage::new_luma8(100, 140),
            jpeg: None,
            words: vec![],
            size_pt: Some((595.0, 842.0)),
            dpi: 72.0,
        };
        let made = crate::pdfgen::build(&[page], "t").unwrap();
        for (password, locked) in [("", false), ("secret", true)] {
            let mut pdf = lopdf::Document::load_mem(&made).unwrap();
            let first = pdf.get_pages()[&1];
            let text = format!("A statement that can be read, password {password:?}");
            crate::pdfgen::tests::write_text(&mut pdf, first, &text);
            let id = lopdf::Object::string_literal("0123456789abcdef");
            pdf.trailer.set("ID", vec![id.clone(), id]);
            let how = EncryptionVersion::V2 {
                document: &pdf,
                owner_password: "owner",
                user_password: password,
                key_length: 128,
                permissions: Permissions::PRINTABLE,
            };
            let how = EncryptionState::try_from(how).unwrap();
            pdf.encrypt(&how).unwrap();
            let mut b = vec![];
            pdf.save_to(&mut b).unwrap();
            let id = ingest(&st, &format!("statement{locked}.pdf"), &b).await;
            let get = async |uri: String, version: u8| {
                let accept = format!("application/json; version={version}");
                call(&app, "GET", &uri, Some(&t), None, Some(&accept))
                    .await
                    .2
            };
            let d = get(format!("/api/documents/{id}/"), 10).await;
            let task = format!("/api/tasks/?task_id={}", task_id(&st).await);
            let new = get(task.clone(), 10).await;
            let notes = &new["results"][0]["result_data"]["notes"];
            assert_eq!(
                notes.to_string().contains("protected by a password"),
                locked,
                "{new}"
            );
            // the app reads this version: the message, and one line for each note
            let old = get(task, 9).await;
            let result = old[0]["result"].as_str().unwrap();
            let lines: Vec<&str> = result.lines().collect();
            assert_eq!(lines[0], format!("Success. New document id {id} created"));
            assert_eq!(lines.len(), 1 + usize::from(locked), "{result}");
            assert_eq!(d["content"] == text, !locked, "{d}");
            assert_eq!(d["page_count"].is_null(), locked, "{d}");
        }
    }

    #[tokio::test]
    async fn originals_stay_until_all_that_is_made_of_them_is_there() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let page = crate::pdfgen::PdfPage {
            img: image::DynamicImage::new_luma8(100, 140),
            jpeg: None,
            words: vec![],
            size_pt: Some((595.0, 842.0)),
            dpi: 72.0,
        };
        let mut pdf =
            lopdf::Document::load_mem(&crate::pdfgen::build(&[page.clone(), page], "t").unwrap())
                .unwrap();
        for (n, page) in pdf.get_pages() {
            let text = format!("Page number {n} of the contract");
            crate::pdfgen::tests::write_text(&mut pdf, page, &text);
        }
        let mut b = vec![];
        pdf.save_to(&mut b).unwrap();
        let id = ingest(&st, "contract.pdf", &b).await;
        let split = async |delete: bool| {
            let b = json!({"documents": [id], "method": "split", "parameters": {"pages": "1,2", "delete_originals": delete}});
            let uri = "/api/documents/bulk_edit/";
            let (s, _, j) = call(&app, "POST", uri, Some(&t), Some(b), None).await;
            assert_eq!(s, StatusCode::OK, "{j}");
        };
        let left = async || -> Vec<i64> {
            crate::sql::scalar("SELECT id FROM documents WHERE deleted_at IS NULL ORDER BY id")
                .fetch_all(&st.pool)
                .await
                .unwrap()
        };
        split(false).await;
        work(&st).await;
        assert_eq!(left().await, [id, id + 1, id + 2]);
        // one of the two cannot be taken in
        split(true).await;
        let parts = std::fs::read_dir(st.cfg.data_dir.join("tmp")).unwrap();
        let part = parts
            .flatten()
            .find(|f| f.path().extension().is_some_and(|e| e == "pdf"));
        std::fs::remove_file(part.unwrap().path()).unwrap();
        work(&st).await;
        assert_eq!(left().await, [id, id + 1, id + 2, id + 3]);
        split(true).await;
        assert!(left().await.contains(&id), "nothing was made of it yet");
        work(&st).await;
        assert_eq!(left().await, [id + 1, id + 2, id + 3, id + 4, id + 5]);
        let kept: Option<String> =
            crate::sql::scalar("SELECT deleted_at FROM documents WHERE id = ?")
                .bind(id)
                .fetch_one(&st.pool)
                .await
                .unwrap();
        assert!(kept.is_some(), "in the trash");

        // a photo stays one
        let png = include_bytes!("../../tests/fixtures/german_invoice.png");
        let photo = ingest(&st, "photo.png", png).await;
        let b = json!({"documents": [photo], "method": "edit_pdf", "parameters": {"update_document": true, "operations": [{"page": 1, "rotate": 90}]}});
        let uri = "/api/documents/bulk_edit/";
        let (s, _, _) = call(&app, "POST", uri, Some(&t), Some(b), None).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
    }

    /// A letter with scans behind it, as people send them by mail.
    #[tokio::test]
    async fn scans_behind_a_page_of_text_are_read_too() {
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let png = include_bytes!("../../tests/fixtures/german_invoice.png");
        let scan = |img| crate::pdfgen::PdfPage {
            img,
            jpeg: None,
            words: vec![],
            size_pt: Some((595.0, 842.0)),
            dpi: 72.0,
        };
        let invoice = image::load_from_memory(png).unwrap();
        let empty = image::DynamicImage::new_luma8(100, 140);
        let pages = [scan(empty.clone()), scan(invoice.clone()), scan(empty)];
        let mut pdf =
            lopdf::Document::load_mem(&crate::pdfgen::build(&pages, "t").unwrap()).unwrap();
        let first = pdf.get_pages()[&1];
        let text = "Diese Seite besteht aus echtem Text und bleibt.";
        crate::pdfgen::tests::write_text(&mut pdf, first, text);
        let mut b = vec![];
        pdf.save_to(&mut b).unwrap();
        let id = ingest(&st, "letter.pdf", &b).await;
        let (_, _, d) = call(
            &app,
            "GET",
            &format!("/api/documents/{id}/"),
            Some(&t),
            None,
            None,
        )
        .await;
        let content = d["content"].as_str().unwrap();
        assert!(content.starts_with(text), "{content}");
        assert!(content.contains("Rechnung"), "{content}");

        // what readers get has the same text, and the pages are as they were
        let a: String = crate::sql::scalar("SELECT archive_filename FROM documents WHERE id = ?")
            .bind(id)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        let a = std::fs::read(st.cfg.archive_dir().join(a)).unwrap();
        let doc = lopdf::Document::load_mem(&a).unwrap();
        let texts = crate::render::page_texts(&a, &doc, doc.get_pages().iter());
        let texts: Vec<String> = texts.into_iter().map(|t| t.all).collect();
        let words = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(words(&texts.join(" ")), words(content));
        let s = crate::ingest::pdf_page_image(&doc, doc.get_pages()[&2], None).unwrap();
        assert!(s.img.to_luma8() == invoice.to_luma8(), "another picture");

        // older versions read the first page only; that is made up for, unless somebody wrote something else
        let put = async |id: i64, content: &str| {
            crate::sql::query(
                "UPDATE documents SET content = ?, archive_filename = NULL WHERE id = ?",
            )
            .bind(content)
            .bind(id)
            .execute(&st.pool)
            .await
            .unwrap();
        };
        let now = async |id: i64| -> String {
            crate::sql::scalar("SELECT content FROM documents WHERE id = ?")
                .bind(id)
                .fetch_one(&st.pool)
                .await
                .unwrap()
        };
        for (before, after) in [(text, content), ("Corrected by hand", "Corrected by hand")] {
            put(id, before).await;
            crate::ingest::read_texts_again(&st).await.unwrap();
            work(&st).await;
            assert_eq!(now(id).await, after);
        }
        put(id, text).await;
        crate::ingest::read_texts_again(&st).await.unwrap();
        work(&st).await;

        // taken out of it, the scan still has its words
        let (s, _, _) = call(
            &app,
            "POST",
            "/api/documents/bulk_edit/",
            Some(&t),
            Some(json!({"documents": [id], "method": "split", "parameters": {"pages": "1,2"}})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        work(&st).await;
        let c: String = crate::sql::scalar("SELECT content FROM documents ORDER BY id DESC")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert_eq!(words(&c), words(&texts[1]));
    }

    /// A scan with a text layer, as scanner apps make them, between pages of real text.
    #[tokio::test]
    async fn a_scan_that_brings_its_text_is_cut_without_touching_the_other_pages() {
        use crate::sheet::tests::{TILTED, photo};
        let (app, st, _d) = app().await;
        let t = login(&app).await;
        let word = |i: usize| crate::ocr::Word {
            text: format!("Schichtwort{i}"),
            x: 300.0,
            y: 300.0 + 40.0 * i as f32,
            w: 200.0,
            h: 20.0,
            conf: 0.9,
            line: i as u32,
        };
        let scan = crate::pdfgen::PdfPage {
            img: image::DynamicImage::ImageRgb8(photo(TILTED, 80, false)),
            jpeg: None,
            words: (0..6).map(word).collect(),
            size_pt: Some((600.0, 800.0)),
            dpi: 72.0,
        };
        let mut pdf =
            lopdf::Document::load_mem(&crate::pdfgen::build(&[scan.clone(), scan], "t").unwrap())
                .unwrap();
        let first = pdf.get_pages()[&1];
        let text = "Diese Seite besteht aus echtem Text und bleibt.";
        crate::pdfgen::tests::write_text(&mut pdf, first, text);
        let mut b = vec![];
        pdf.save_to(&mut b).unwrap();
        let id = ingest(&st, "app.pdf", &b).await;
        assert!(
            shapes(&st, id).await.is_empty(),
            "no archive version needed"
        );
        let uri = format!("/api/documents/{id}/crops/");
        let (_, _, j) = call(&app, "GET", &uri, Some(&t), None, None).await;
        assert_eq!(j["pages"].as_array().unwrap().len(), 1, "{j}");
        assert_eq!(j["pages"][0]["page"], 2);
        let post = async |body: Value| call(&app, "POST", &uri, Some(&t), Some(body), None).await;
        let corners = j["pages"][0]["corners"].clone();
        let (s, _, e) = post(json!({"pages": [{"page": 1, "corners": corners}]})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(e["detail"].as_str().unwrap().contains("is text"), "{e}");
        let (s, _, _) = post(json!({"pages": [{"page": 2, "corners": corners}]})).await;
        assert_eq!(s, StatusCode::OK);
        work(&st).await;
        let s = shapes(&st, id).await;
        assert!(s.len() == 2 && s[0] == 0.75 && s[1] != 0.75, "{s:?}");
        let a: String = crate::sql::scalar("SELECT archive_filename FROM documents WHERE id = ?")
            .bind(id)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        let a = st.cfg.archive_dir().join(a);
        let d = lopdf::Document::load(&a).unwrap();
        assert!(d.extract_text(&[1]).unwrap().contains("echtem Text"));
        // undone: the original is served again
        post(json!({"pages": [{"page": 2, "corners": null}]})).await;
        work(&st).await;
        assert!(shapes(&st, id).await.is_empty() && !a.exists());
        let c: String = crate::sql::scalar("SELECT content FROM documents WHERE id = ?")
            .bind(id)
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert!(c.contains("Schichtwort3"), "{c}");
    }

    #[tokio::test]
    async fn memos_and_letters_become_pdfs() {
        let (app, _st, _d) = app().await;
        let t = login(&app).await;
        let memo = json!({"title": "Größe", "text": "- [ ] **milk**", "look": {"font": "serif"}});
        let (s, _, _) = call(
            &app,
            "POST",
            "/api/compose/memo/",
            None,
            Some(memo.clone()),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
        let (s, h, _) = call(
            &app,
            "POST",
            "/api/compose/memo/",
            Some(&t),
            Some(memo),
            None,
        )
        .await;
        assert_eq!(
            (s, h["content-type"].to_str().unwrap()),
            (StatusCode::OK, "application/pdf")
        );
        let letter = json!({"text": "Hello"});
        let (s, _, j) = call(
            &app,
            "POST",
            "/api/compose/letter/",
            Some(&t),
            Some(letter),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(j["detail"].as_str().unwrap().contains("recipient"));
        let (_, _, j) = call(
            &app,
            "POST",
            "/api/compose/lost/",
            Some(&t),
            Some(json!("a Ł 😀")),
            None,
        )
        .await;
        assert_eq!(j["lost"], "Ł😀");
    }
}
