//! paperless-ngx compatible REST API.
pub mod bulk;
pub mod docs_query;
pub mod documents;
pub mod entities;
pub mod misc;
pub mod util;

use crate::{
    auth::AuthUser,
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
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
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert("x-api-version", HeaderValue::from(ver));
    if let Ok(v) = HeaderValue::from_str(&st.cfg.compat_version) {
        h.insert("x-version", v);
    }
    if let Ok(v) = HeaderValue::from_str(st.cfg.version) {
        h.insert("x-whitepaper-version", v);
    }
    resp
}

async fn post_document(
    State(st): State<AppState>,
    u: AuthUser,
    mut mp: Multipart,
) -> ApiResult<Json<Value>> {
    u.require("add_document")?;
    let dir = st.cfg.data_dir.join("tmp");
    tokio::fs::create_dir_all(&dir).await?;
    let mut file: Option<(std::path::PathBuf, String)> = None;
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
            let mut f = tokio::fs::File::create(&path).await?;
            while let Some(chunk) = field
                .chunk()
                .await
                .map_err(|e| ApiError::bad(e.to_string()))?
            {
                tokio::io::AsyncWriteExt::write_all(&mut f, &chunk).await?;
            }
            tokio::io::AsyncWriteExt::flush(&mut f).await?;
            file = Some((path, fname));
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
    let (path, fname) =
        file.ok_or_else(|| ApiError::field("document", "No file was submitted."))?;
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
    axum::extract::Path(id): axum::extract::Path<i64>,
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
        .route(
            "/api/profile/social_account_providers/",
            get(misc::social_providers),
        )
        .route("/api/profile/totp/", get(misc::totp))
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
                .put(misc::config_patch),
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
        .route("/api/documents/{id}/thumb/", get(documents::thumb))
        .route("/api/documents/{id}/metadata/", get(documents::metadata))
        .route(
            "/api/documents/{id}/suggestions/",
            get(documents::suggestions),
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
    r.layer(middleware::from_fn_with_state(st.clone(), version_layer))
        .with_state(st)
}
