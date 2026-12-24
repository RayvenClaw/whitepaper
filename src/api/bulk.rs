use super::{documents, util::*};
use crate::{
    auth::AuthUser,
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    Json,
    body::Body,
    extract::{Query, State},
    http::header,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

fn ints(v: &Value) -> Vec<i64> {
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_i64()).collect(),
        Value::Number(n) => n.as_i64().into_iter().collect(),
        _ => vec![],
    }
}

/// Resolve the document selection of a bulk request: explicit `documents`, or `all` (+ `filters`) minus
/// `excluded_documents` (paperless-ngx 3.x `DocumentSelectionSerializer`).
pub async fn resolve_selection(st: &AppState, u: &AuthUser, b: &Value) -> ApiResult<Vec<i64>> {
    if b["all"].as_bool().unwrap_or(false) {
        let mut params: Params = vec![];
        if let Some(f) = b["filters"].as_object() {
            for (k, v) in f {
                let val = match v {
                    Value::Array(a) => a
                        .iter()
                        .map(|x| {
                            x.as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| x.to_string())
                        })
                        .collect::<Vec<_>>()
                        .join(","),
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                params.push((k.clone(), val));
            }
        }
        let dq = super::docs_query::build(u, &params);
        let mut qb = dq.qb;
        if let Some(q) = &dq.fts {
            qb.push(
                "d.id IN (SELECT rowid FROM documents_fts WHERE documents_fts MATCH ?)",
                vec![Bind::Text(q.clone())],
            );
        }
        let excluded: Vec<i64> = ints(&b["excluded_documents"]);
        if !excluded.is_empty() {
            qb.in_list("d.id", &excluded, true);
        }
        let ids: Vec<i64> = bind_scalar(
            crate::sql::scalar(format!("SELECT d.id FROM documents d{}", qb.where_sql())),
            &qb.binds,
        )
        .fetch_all(&st.pool)
        .await?;
        return Ok(ids);
    }
    if !b["excluded_documents"]
        .as_array()
        .map(|a| a.is_empty())
        .unwrap_or(true)
    {
        return Err(ApiError::Fields(
            json!({"non_field_errors": ["excluded_documents is only supported when all is true."]}),
        ));
    }
    let docs = ints(&b["documents"]);
    if b.get("documents").is_none() {
        return Err(ApiError::Fields(
            json!({"non_field_errors": ["documents is required unless all is true."]}),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for id in &docs {
        let n: i64 = crate::sql::scalar(format!(
            "SELECT count(*) FROM documents d WHERE d.id = ? AND {}",
            u.visible("document", "d")
        ))
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
        if n == 0 || !seen.insert(*id) {
            return Err(ApiError::Fields(
                json!({"documents": ["Some documents in documents don't exist or were specified twice."]}),
            ));
        }
    }
    Ok(docs)
}

/// Wrap a finished operation in a task so clients can poll `/api/tasks/?task_id=`.
async fn finish(
    st: &AppState,
    u: &AuthUser,
    mut result: Value,
    task_type: &str,
    operation: &str,
    from_webui: bool,
) -> ApiResult<Json<Value>> {
    let affected: Vec<i64> = result["affected_documents"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
        .unwrap_or_default();
    let tid = crate::ingest::record_done_task(
        st,
        task_type,
        Some(u.id),
        if from_webui { "web_ui" } else { "api_upload" },
        json!({"operation": operation, "document_count": affected.len()}),
        affected.first().copied(),
    )
    .await?;
    result["task_id"] = tid.into();
    Ok(Json(result))
}

pub async fn bulk_edit(
    State(st): State<AppState>,
    u: AuthUser,
    phone: Option<axum::Extension<crate::phone::PhoneKey>>,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let method = b["method"]
        .as_str()
        .ok_or_else(|| ApiError::Fields(json!({"method": ["This field is required."]})))?;
    // the app changes labels this way; permissions, merging and the like are not for the phone port
    crate::phone::only_inside(&phone, method != "modify_tags")?;
    let docs = resolve_selection(&st, &u, &b).await?;
    let params = b.get("parameters").cloned().unwrap_or_else(|| json!({}));
    let r = execute(&st, &u, method, docs, params).await?;
    finish(
        &st,
        &u,
        r,
        "bulk_update",
        method,
        b["from_webui"].as_bool().unwrap_or(false),
    )
    .await
}

/// Individual document-operation endpoints (API v10): `POST /api/documents/{delete,reprocess,rotate,merge,edit_pdf,remove_password}/`.
pub async fn operation(
    st: AppState,
    u: AuthUser,
    method: &'static str,
    b: Value,
) -> ApiResult<Json<Value>> {
    let docs = resolve_selection(&st, &u, &b).await?;
    let mut params = b.clone();
    if let Some(o) = params.as_object_mut() {
        for k in [
            "documents",
            "all",
            "filters",
            "excluded_documents",
            "from_webui",
        ] {
            o.remove(k);
        }
    }
    let r = execute(&st, &u, method, docs, params).await?;
    finish(
        &st,
        &u,
        r,
        if method == "delete" {
            "bulk_delete"
        } else if method == "reprocess" {
            "reprocess_document"
        } else {
            "bulk_update"
        },
        method,
        b["from_webui"].as_bool().unwrap_or(false),
    )
    .await
}
macro_rules! op {
    ($name:ident, $method:literal) => {
        pub async fn $name(
            State(st): State<AppState>,
            u: AuthUser,
            Json(b): Json<Value>,
        ) -> ApiResult<Json<Value>> {
            operation(st, u, $method, b).await
        }
    };
}
op!(op_delete, "delete");
op!(op_reprocess, "reprocess");
op!(op_rotate, "rotate");
op!(op_merge, "merge");
op!(op_edit_pdf, "edit_pdf");
op!(op_remove_password, "remove_password");
pub async fn op_unsupported(_u: AuthUser) -> ApiError {
    ApiError::bad(
        "This operation is not supported by whitepaper (document versions and zone OCR are out of scope).",
    )
}

pub async fn execute(
    st: &AppState,
    u: &AuthUser,
    method: &str,
    docs: Vec<i64>,
    params: Value,
) -> ApiResult<Value> {
    let st = st.clone();
    let u = u.clone();
    if docs.is_empty() && method != "delete" {
        return Ok(json!({"result": "OK", "affected_documents": []}));
    }
    // permission: user must be able to change every selected doc (delete: delete perm)
    u.require(if method == "delete" {
        "delete_document"
    } else {
        "change_document"
    })?;
    // merging, splitting and the like can also move the originals to the trash
    if ["delete_originals", "delete_original"]
        .iter()
        .any(|k| params[*k].as_bool() == Some(true))
    {
        u.require("delete_document")?;
    }
    // who else sees a document is up to its owner
    let allowed = if method == "set_permissions" {
        u.owned("d")
    } else {
        u.changeable("document", "d")
    };
    for id in &docs {
        let can: i64 = crate::sql::scalar(format!(
            "SELECT count(*) FROM documents d WHERE d.id = ? AND d.deleted_at IS NULL AND {allowed}"
        ))
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
        if can == 0 {
            return Err(ApiError::forbidden());
        }
    }
    let now = chrono::Utc::now().to_rfc3339();
    let mut touched = docs.clone();
    match method {
        "set_correspondent" | "set_document_type" | "set_storage_path" => {
            let (key, col) = match method {
                "set_correspondent" => ("correspondent", "correspondent_id"),
                "set_document_type" => ("document_type", "document_type_id"),
                _ => ("storage_path", "storage_path_id"),
            };
            let val = params.get(key).and_then(|v| v.as_i64());
            for id in &docs {
                crate::sql::query(format!(
                    "UPDATE documents SET {col} = ?, modified = ? WHERE id = ?"
                ))
                .bind(val)
                .bind(&now)
                .bind(id)
                .execute(&st.pool)
                .await?;
            }
        }
        "add_tag" | "remove_tag" | "modify_tags" => {
            let (add, rem) = match method {
                "add_tag" => (ints(&params["tag"]), vec![]),
                "remove_tag" => (vec![], ints(&params["tag"])),
                _ => (ints(&params["add_tags"]), ints(&params["remove_tags"])),
            };
            let mut tx = st.pool.begin().await?;
            for id in &docs {
                for t in &add {
                    crate::sql::query(
                        "INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?,?)",
                    )
                    .bind(id)
                    .bind(t)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| ApiError::bad("Tag does not exist"))?;
                }
                for t in &rem {
                    crate::sql::query(
                        "DELETE FROM document_tags WHERE document_id = ? AND tag_id = ?",
                    )
                    .bind(id)
                    .bind(t)
                    .execute(&mut *tx)
                    .await?;
                }
                crate::sql::query("UPDATE documents SET modified = ? WHERE id = ?")
                    .bind(&now)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
        }
        "modify_custom_fields" => {
            let add: Vec<(i64, Value)> = match &params["add_custom_fields"] {
                Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_i64().map(|i| (i, Value::Null)))
                    .collect(),
                Value::Object(o) => o
                    .iter()
                    .filter_map(|(k, v)| k.parse::<i64>().ok().map(|i| (i, v.clone())))
                    .collect(),
                _ => vec![],
            };
            for id in &docs {
                for (f, v) in &add {
                    let ft: Option<String> =
                        crate::sql::scalar("SELECT data_type FROM custom_fields WHERE id = ?")
                            .bind(f)
                            .fetch_optional(&st.pool)
                            .await?;
                    let ft = ft.ok_or_else(|| ApiError::bad("Custom field does not exist"))?;
                    documents::validate_cf(&ft, v)?;
                    crate::sql::query("INSERT INTO custom_field_instances (document_id, field_id, value) VALUES (?,?,?) ON CONFLICT(document_id, field_id) DO UPDATE SET value = excluded.value")
                        .bind(id).bind(f).bind(serde_json::to_string(v)?).execute(&st.pool).await?;
                }
                for f in ints(&params["remove_custom_fields"]) {
                    crate::sql::query(
                        "DELETE FROM custom_field_instances WHERE document_id = ? AND field_id = ?",
                    )
                    .bind(id)
                    .bind(f)
                    .execute(&st.pool)
                    .await?;
                }
            }
        }
        "delete" => {
            documents::soft_delete(&st, &docs).await?;
            touched.clear();
        }
        "reprocess" => {
            for id in &docs {
                crate::ingest::enqueue_reprocess(&st, *id, Some(u.id)).await?;
            }
            touched.clear();
        }
        "set_permissions" => {
            for id in &docs {
                if let Some(o) = params.get("owner") {
                    crate::sql::query("UPDATE documents SET owner_id = ? WHERE id = ?")
                        .bind(o.as_i64())
                        .bind(id)
                        .execute(&st.pool)
                        .await?;
                }
                if let Some(sp) = params.get("set_permissions") {
                    if params["merge"].as_bool().unwrap_or(false) {
                        let mut cur = perms_json(&st.pool, "document", *id).await?;
                        for p in ["view", "change"] {
                            for k in ["users", "groups"] {
                                let arr = cur[p][k].as_array_mut().unwrap();
                                for x in sp[p][k].as_array().cloned().unwrap_or_default() {
                                    if !arr.contains(&x) {
                                        arr.push(x);
                                    }
                                }
                            }
                        }
                        set_perms(&st.pool, "document", *id, &cur).await?;
                    } else {
                        set_perms(&st.pool, "document", *id, sp).await?;
                    }
                }
            }
        }
        // not in paperless-ngx: scanned pages in white, gray or black and white (src/looks.rs)
        "clean_up" => {
            let look = crate::looks::wanted(&params["look"])?;
            let (mut changed, mut scans) = (vec![], 0);
            for id in &docs {
                // what has no picture, such as a text file, needs none of this
                if let Some(task) = crate::looks::set(&st, &u, *id, look, None).await? {
                    scans += 1;
                    changed.extend(task.map(|_| *id));
                }
            }
            if scans == 0 {
                return Err(ApiError::bad(
                    "None of these documents has scanned pages, so there is nothing to clean up.",
                ));
            }
            return Ok(json!({"result": "OK", "affected_documents": changed}));
        }
        "rotate" | "delete_pages" | "merge" | "split" | "edit_pdf" | "remove_password" => {
            return crate::pdfops::run(&st, &u, method, &docs, &params).await;
        }
        _ => {
            return Err(ApiError::Fields(
                json!({"method": [format!("\"{method}\" is not a valid choice.")]}),
            ));
        }
    }
    for id in touched {
        crate::search::reindex_document(&st.pool, id).await?;
        crate::files::refresh_filename(&st, id).await.ok();
    }
    Ok(json!({"result": "OK", "affected_documents": docs}))
}

pub async fn bulk_download(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    u.require("view_document")?;
    let docs = ints(&b["documents"]);
    let content = b["content"].as_str().unwrap_or("archive").to_string();
    let compression = b["compression"].as_str().unwrap_or("none").to_string();
    let follow = b["follow_formatting"].as_bool().unwrap_or(false);
    let mut files: Vec<(String, std::path::PathBuf)> = vec![];
    for id in docs {
        let r = documents::load_row(&st, &u, id, false).await?;
        let orig_name: String = r
            .get::<Option<String>, _>("original_filename")
            .unwrap_or_else(|| format!("{id:07}"));
        let arch: Option<String> = r.get("archive_filename");
        let (want_arch, want_orig) = match content.as_str() {
            "originals" => (false, true),
            "both" => (true, true),
            _ => (true, false),
        };
        if want_arch {
            if let Some(a) = &arch {
                files.push((
                    (if follow {
                        a.clone()
                    } else {
                        documents::archive_name(&orig_name)
                    })
                    .to_string(),
                    st.cfg.archive_dir().join(a),
                ));
            } else if !want_orig {
                files.push((
                    orig_name.clone(),
                    st.cfg.originals_dir().join(r.get::<String, _>("filename")),
                ));
            }
        }
        if want_orig {
            let n = if want_arch && arch.is_some() {
                format!("originals/{orig_name}")
            } else {
                orig_name.clone()
            };
            files.push((
                n,
                st.cfg.originals_dir().join(r.get::<String, _>("filename")),
            ));
        }
    }
    let data = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        let deflate = compression == "deflated";
        let mut zip = crate::zipw::ZipWriter::new(Vec::new());
        let mut used = std::collections::HashSet::new();
        for (name, path) in files {
            // entries must stay inside the archive: keep only the last path component(s) without `..`
            let mut name: String = name
                .split(['/', '\\'])
                .filter(|c| !c.is_empty() && *c != ".." && *c != ".")
                .collect::<Vec<_>>()
                .join("/");
            if name.is_empty() {
                name = "document".into();
            }
            let mut n = 1;
            while !used.insert(name.clone()) {
                n += 1;
                name = format!("{n}_{name}");
            }
            zip.add_file(&name, &std::fs::read(path)?, deflate)?;
        }
        zip.finish()
    })
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))??;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"documents.zip\"",
            ),
        ],
        Body::from(data),
    )
        .into_response())
}

#[allow(dead_code)]
pub async fn _unused(_q: Query<Params>) {}
