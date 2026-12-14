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
use sqlx::Row;
use std::io::Write;

fn ints(v: &Value) -> Vec<i64> {
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_i64()).collect(),
        Value::Number(n) => n.as_i64().into_iter().collect(),
        _ => vec![],
    }
}

pub async fn bulk_edit(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<Value>,
) -> ApiResult<Json<Value>> {
    let method = b["method"]
        .as_str()
        .ok_or_else(|| ApiError::Fields(json!({"method": ["This field is required."]})))?;
    let docs = ints(&b["documents"]);
    if docs.is_empty() {
        return Err(ApiError::Fields(
            json!({"documents": ["This field is required."]}),
        ));
    }
    let params = b.get("parameters").cloned().unwrap_or_else(|| json!({}));
    // permission: user must be able to change every selected doc (delete: delete perm)
    u.require(if method == "delete" {
        "delete_document"
    } else {
        "change_document"
    })?;
    for id in &docs {
        let can: i64 = crate::sql::scalar(format!(
            "SELECT count(*) FROM documents d WHERE d.id = ? AND d.deleted_at IS NULL AND {}",
            u.changeable("document", "d")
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
        "rotate" | "delete_pages" | "merge" | "split" => {
            return crate::pdfops::run(&st, &u, method, &docs, &params)
                .await
                .map(Json);
        }
        _ => {
            return Err(ApiError::Fields(
                json!({"non_field_errors": [format!("Unsupported method {method}")]}),
            ));
        }
    }
    for id in touched {
        crate::search::reindex_document(&st.pool, id).await?;
        crate::files::refresh_filename(&st, id).await.ok();
    }
    Ok(Json(json!({"result": "OK", "affected_documents": docs})))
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
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        let method = if compression == "deflated" {
            zip::CompressionMethod::Deflated
        } else {
            zip::CompressionMethod::Stored
        };
        let opts = zip::write::SimpleFileOptions::default().compression_method(method);
        let mut used = std::collections::HashSet::new();
        for (name, path) in files {
            let mut name = name;
            let mut n = 1;
            while !used.insert(name.clone()) {
                n += 1;
                name = format!("{n}_{name}");
            }
            zip.start_file(name, opts)?;
            zip.write_all(&std::fs::read(path)?)?;
        }
        zip.finish()?;
        Ok(buf.into_inner())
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
