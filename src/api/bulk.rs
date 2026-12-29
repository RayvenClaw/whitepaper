use super::{documents, util::*};
use crate::api::extract::Json;
use crate::{
    auth::AuthUser,
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    body::{Body, Bytes, HttpBody},
    extract::State,
    http::header,
    response::{IntoResponse, Response},
};
use hyper::body::Frame;
use serde_json::{Value, json};
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::sync::mpsc;

/// Numbers that may be left out.
fn some_ids(field: &str, v: &Value) -> ApiResult<Vec<i64>> {
    match v {
        Value::Null => Ok(vec![]),
        v => ids_in(field, v),
    }
}

/// What one parameter of a bulk operation says, which cannot be left out: it would mean "none" for all documents.
fn param<'a>(params: &'a Value, key: &str) -> ApiResult<&'a Value> {
    params
        .get(key)
        .ok_or_else(|| ApiError::bad(format!("{key} not specified")))
}

/// Resolve the document selection of a bulk request: explicit `documents`, or `all` (+ `filters`) minus
/// `excluded_documents` (paperless-ngx 3.x `DocumentSelectionSerializer`).
pub async fn resolve_selection(st: &AppState, u: &AuthUser, b: &Value) -> ApiResult<Vec<i64>> {
    if flag_in("all", &b["all"])? == Some(true) {
        if !b["filters"].is_object() && !b["filters"].is_null() {
            return Err(ApiError::field(
                "filters",
                "Expected a dictionary of items.",
            ));
        }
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
        let excluded: Vec<i64> = some_ids("excluded_documents", &b["excluded_documents"])?;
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
    let docs = match b.get("documents") {
        Some(d) => ids_in("documents", d)?,
        None => {
            return Err(ApiError::Fields(
                json!({"non_field_errors": ["documents is required unless all is true."]}),
            ));
        }
    };
    let known: i64 = crate::sql::scalar(format!(
        "SELECT count(*) FROM documents d WHERE d.id {IN_IDS} AND {}",
        u.visible("document", "d")
    ))
    .bind(id_list(&docs))
    .fetch_one(&st.pool)
    .await?;
    if known != docs.len() as i64 {
        return Err(ApiError::Fields(
            json!({"documents": ["Some documents in documents don't exist or were specified twice."]}),
        ));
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
    let params = match &b["parameters"] {
        Value::Null => json!({}),
        p if p.is_object() => p.clone(),
        _ => {
            return Err(ApiError::field(
                "parameters",
                "Expected a dictionary of items.",
            ));
        }
    };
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
    mut params: Value,
) -> ApiResult<Value> {
    // from here on these are yes or no
    for key in [
        "delete_originals",
        "delete_original",
        "update_document",
        "include_metadata",
        "merge",
    ] {
        if let Some(v) = params.get(key) {
            params[key] = flag_in(key, v)?.into();
        }
    }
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
    let list = id_list(&docs);
    let refused: i64 = crate::sql::scalar(format!(
        "SELECT count(*) FROM json_each(?) j WHERE NOT EXISTS (SELECT 1 FROM documents d WHERE d.id = j.value AND d.deleted_at IS NULL AND {allowed})"
    ))
    .bind(&list)
    .fetch_one(&st.pool)
    .await?;
    if refused > 0 {
        return Err(ApiError::forbidden());
    }
    // all or nothing
    let mut tx = st.pool.begin().await?;
    let touch = crate::sql::query(format!(
        "UPDATE documents SET modified = ? WHERE id {IN_IDS}"
    ))
    .bind(crate::sql::now())
    .bind(&list);
    match method {
        "set_correspondent" | "set_document_type" | "set_storage_path" => {
            let (key, table) = match method {
                "set_correspondent" => ("correspondent", "correspondents"),
                "set_document_type" => ("document_type", "document_types"),
                _ => ("storage_path", "storage_paths"),
            };
            let val = id_in(key, param(&params, key)?)?;
            if let Some(v) = val {
                exist(&mut tx, table, &[v]).await?;
            }
            crate::sql::query(format!(
                "UPDATE documents SET {key}_id = ? WHERE id {IN_IDS}"
            ))
            .bind(val)
            .bind(&list)
            .execute(&mut *tx)
            .await?;
        }
        "add_tag" | "remove_tag" | "modify_tags" => {
            let (add, rem) = match method {
                "modify_tags" => (
                    some_ids("add_tags", &params["add_tags"])?,
                    some_ids("remove_tags", &params["remove_tags"])?,
                ),
                _ => {
                    let tag = id_in("tag", param(&params, "tag")?)?
                        .ok_or_else(|| ApiError::field("tag", "This field may not be null."))?;
                    match method {
                        "add_tag" => (vec![tag], vec![]),
                        _ => (vec![], vec![tag]),
                    }
                }
            };
            exist(&mut tx, "tags", &add).await?;
            crate::sql::query("INSERT OR IGNORE INTO document_tags (document_id, tag_id) SELECT d.value, t.value FROM json_each(?) d, json_each(?) t")
                .bind(&list)
                .bind(id_list(&add))
                .execute(&mut *tx)
                .await?;
            crate::sql::query(format!(
                "DELETE FROM document_tags WHERE document_id {IN_IDS} AND tag_id {IN_IDS}"
            ))
            .bind(&list)
            .bind(id_list(&rem))
            .execute(&mut *tx)
            .await?;
        }
        "modify_custom_fields" => {
            let add: Vec<(i64, Value)> = match &params["add_custom_fields"] {
                Value::Object(o) => o
                    .iter()
                    .map(|(k, v)| Ok((ids_in("add_custom_fields", &json!([k]))?[0], v.clone())))
                    .collect::<ApiResult<_>>()?,
                ids => some_ids("add_custom_fields", ids)?
                    .into_iter()
                    .map(|i| (i, Value::Null))
                    .collect(),
            };
            for (f, v) in &add {
                let ft: Option<String> =
                    crate::sql::scalar("SELECT data_type FROM custom_fields WHERE id = ?")
                        .bind(f)
                        .fetch_optional(&mut *tx)
                        .await?;
                let ft = ft.ok_or_else(|| ApiError::bad("Custom field does not exist"))?;
                documents::validate_cf(&ft, v)?;
                crate::sql::query("INSERT INTO custom_field_instances (document_id, field_id, value) SELECT value, ?, ? FROM json_each(?) WHERE true ON CONFLICT(document_id, field_id) DO UPDATE SET value = excluded.value")
                    .bind(f).bind(serde_json::to_string(v)?).bind(&list).execute(&mut *tx).await?;
            }
            crate::sql::query(format!(
                "DELETE FROM custom_field_instances WHERE document_id {IN_IDS} AND field_id {IN_IDS}"
            ))
            .bind(&list)
            .bind(id_list(&some_ids(
                "remove_custom_fields",
                &params["remove_custom_fields"],
            )?))
            .execute(&mut *tx)
            .await?;
        }
        // what follows does not work inside of a transaction, or has its own
        "delete" => {
            drop(tx);
            documents::soft_delete(&st, &docs).await?;
            return done(&docs);
        }
        "reprocess" => {
            drop(tx);
            for id in &docs {
                crate::ingest::enqueue_reprocess(&st, *id, Some(u.id)).await?;
            }
            return done(&docs);
        }
        "set_permissions" => {
            check_perms(&st.pool, params.get("set_permissions")).await?;
            if let Some(o) = params.get("owner") {
                crate::sql::query(format!(
                    "UPDATE documents SET owner_id = ? WHERE id {IN_IDS}"
                ))
                .bind(owner_in(&st.pool, o).await?)
                .bind(&list)
                .execute(&mut *tx)
                .await?;
            }
            if let Some(sp) = params.get("set_permissions") {
                let merge = params["merge"].as_bool().unwrap_or(false);
                share(&mut tx, "document", &docs, sp, merge).await?;
            }
            tx.commit().await?;
            return done(&docs);
        }
        // not in paperless-ngx: scanned pages in white, gray or black and white (src/looks.rs)
        "clean_up" => {
            drop(tx);
            let how = crate::looks::wanted(&params)?;
            let (mut changed, mut scans) = (vec![], 0);
            for id in &docs {
                // what has no picture, such as a text file, needs none of this
                if let Some(task) = crate::looks::set(&st, &u, *id, how, None).await? {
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
        // not in paperless-ngx: what the rules and the archive say about them, where nothing was chosen yet
        "fill_in" => {
            drop(tx);
            let changed = crate::filing::fill_in(&st, &u, &docs).await?;
            crate::search::reindex(&st.pool, &changed).await?;
            crate::files::refresh_filenames(&st, changed.clone()).await?;
            return done(&changed);
        }
        "rotate" | "delete_pages" | "merge" | "split" | "edit_pdf" | "remove_password" => {
            drop(tx);
            return crate::pdfops::run(&st, &u, method, &docs, &params).await;
        }
        _ => {
            return Err(ApiError::Fields(
                json!({"method": [format!("\"{method}\" is not a valid choice.")]}),
            ));
        }
    }
    touch.execute(&mut *tx).await?;
    tx.commit().await?;
    crate::search::reindex(&st.pool, &docs).await?;
    crate::files::refresh_filenames(&st, docs.clone()).await?;
    done(&docs)
}

fn done(docs: &[i64]) -> ApiResult<Value> {
    Ok(json!({"result": "OK", "affected_documents": docs}))
}

/// Refuses labels that are not there.
async fn exist(tx: &mut crate::sql::Conn, table: &str, ids: &[i64]) -> ApiResult<()> {
    let missing: Option<i64> = crate::sql::scalar(format!(
        "SELECT value FROM json_each(?) WHERE value NOT IN (SELECT id FROM {table})"
    ))
    .bind(id_list(ids))
    .fetch_optional(tx)
    .await?;
    match missing {
        Some(id) => Err(ApiError::bad(format!(
            "Invalid pk \"{id}\" - object does not exist."
        ))),
        None => Ok(()),
    }
}

/// Hands on what is written to it as the body of an answer. It waits for whoever downloads, so that only little is in memory.
struct ToClient(mpsc::Sender<std::io::Result<Bytes>>);
impl std::io::Write for ToClient {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(b)))
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
struct FromWriter(mpsc::Receiver<std::io::Result<Bytes>>);
impl HttpBody for FromWriter {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::io::Result<Frame<Bytes>>>> {
        self.0.poll_recv(cx).map(|b| b.map(|b| b.map(Frame::data)))
    }
}

pub async fn bulk_download(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    u.require("view_document")?;
    let docs = ids_in("documents", &b["documents"])?;
    let content = match &b["content"] {
        Value::Null => "archive",
        c => c
            .as_str()
            .filter(|c| ["archive", "originals", "both"].contains(c))
            .ok_or_else(|| ApiError::field("content", &format!("{c} is not a valid choice.")))?,
    };
    let deflate = b["compression"] == "deflated";
    let follow = flag_in("follow_formatting", &b["follow_formatting"])? == Some(true);
    let (want_arch, want_orig) = match content {
        "originals" => (false, true),
        "both" => (true, true),
        _ => (true, false),
    };
    let mut files: Vec<(String, std::path::PathBuf)> = vec![];
    for id in docs {
        let r = documents::load_row(&st, &u, id, false).await?;
        let stored: String = r.get("filename");
        let orig_name = documents::public_name(&st, &r, &crate::files::ending(&stored)).await?;
        let arch: Option<String> = r.get("archive_filename");
        let original = || {
            let name = if follow { &stored } else { &orig_name };
            (name.clone(), st.cfg.originals_dir().join(&stored))
        };
        match &arch {
            Some(a) if want_arch => {
                let name = match follow {
                    true => a.clone(),
                    false => documents::public_name(&st, &r, ".pdf").await?,
                };
                files.push((name, st.cfg.archive_dir().join(a)));
                if want_orig {
                    let (name, path) = original();
                    files.push((format!("originals/{name}"), path));
                }
            }
            _ => files.push(original()),
        }
    }
    // once it has begun, a failure could only break the download off
    if let Some((name, _)) = files.iter().find(|(_, p)| !p.is_file()) {
        return Err(ApiError::bad(format!("The file of {name:?} is missing.")));
    }
    let (tx, rx) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let failed = tx.clone();
        if let Err(e) = write_zip(files, deflate, ToClient(tx)) {
            tracing::warn!("a ZIP download ended early: {e:#}");
            // so that it does not look complete
            let _ = failed.blocking_send(Err(std::io::Error::other("the ZIP file is incomplete")));
        }
    });
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"documents.zip\"",
            ),
        ],
        Body::new(FromWriter(rx)),
    )
        .into_response())
}

fn write_zip(
    files: Vec<(String, std::path::PathBuf)>,
    deflate: bool,
    out: ToClient,
) -> anyhow::Result<()> {
    let mut zip = crate::zipw::ZipWriter::new(std::io::BufWriter::with_capacity(1 << 17, out));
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
        let (dir, file) = match name.rsplit_once('/') {
            Some((d, f)) => (format!("{d}/"), f.to_string()),
            None => (String::new(), name.clone()),
        };
        let mut n = 1;
        while !used.insert(name.to_lowercase()) {
            n += 1;
            let ending = crate::files::ending(&file);
            let stem = &file[..file.len() - ending.len()];
            name = format!("{dir}{stem} ({n}){ending}");
        }
        // PDF files and pictures are compressed already
        let mime = crate::mime::from_path(&name);
        if deflate && !mime.starts_with("image/") && mime != "application/pdf" {
            zip.add_file(&name, &std::fs::read(path)?, true)?;
        } else {
            zip.add_path(&name, &path)?;
        }
    }
    zip.finish()?;
    Ok(())
}
