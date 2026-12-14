//! PDF page operations on stored files: rotate, delete_pages, merge, split (pure Rust, lopdf).
use crate::{
    auth::AuthUser,
    error::{ApiError, ApiResult},
    state::AppState,
};
use lopdf::{Document, Object};
use serde_json::{Value, json};
use sqlx::Row;
use std::collections::BTreeMap;

struct DocFiles {
    id: i64,
    orig: std::path::PathBuf,
    archive: Option<std::path::PathBuf>,
    is_pdf: bool,
    name: String,
}

async fn files(st: &AppState, id: i64) -> ApiResult<DocFiles> {
    let r = crate::sql::query("SELECT filename, archive_filename, mime_type, original_filename FROM documents WHERE id = ? AND deleted_at IS NULL").bind(id).fetch_optional(&st.pool).await?.ok_or_else(ApiError::not_found)?;
    Ok(DocFiles {
        id,
        orig: st.cfg.originals_dir().join(r.get::<String, _>("filename")),
        archive: r
            .get::<Option<String>, _>("archive_filename")
            .map(|a| st.cfg.archive_dir().join(a)),
        is_pdf: r.get::<String, _>("mime_type") == "application/pdf",
        name: r
            .get::<Option<String>, _>("original_filename")
            .unwrap_or_default(),
    })
}

/// The PDF to read pages from: the archive version if present, else a PDF original.
fn source_pdf(f: &DocFiles) -> ApiResult<std::path::PathBuf> {
    match (&f.archive, f.is_pdf) {
        (Some(a), _) => Ok(a.clone()),
        (None, true) => Ok(f.orig.clone()),
        _ => Err(ApiError::bad(format!(
            "Document {} has no PDF version",
            f.id
        ))),
    }
}

fn page_list(v: &Value) -> Vec<u32> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_u64().map(|n| n as u32))
                .collect()
        })
        .unwrap_or_default()
}

fn save(doc: &mut Document, path: &std::path::Path) -> ApiResult<()> {
    doc.prune_objects();
    doc.compress();
    let tmp = path.with_extension("tmp");
    doc.save(&tmp).map_err(|e| anyhow::anyhow!("{e}"))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn rotate_doc(path: &std::path::Path, degrees: i64) -> ApiResult<()> {
    let mut doc = Document::load(path).map_err(|e| anyhow::anyhow!("{e}"))?;
    for (_, pid) in doc.get_pages() {
        let cur = doc
            .get_dictionary(pid)
            .ok()
            .and_then(|d| d.get(b"Rotate").ok())
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(0);
        if let Ok(d) = doc.get_dictionary_mut(pid) {
            d.set("Rotate", Object::Integer((cur + degrees).rem_euclid(360)));
        }
    }
    save(&mut doc, path)
}

fn delete_pages_doc(path: &std::path::Path, pages: &[u32]) -> ApiResult<()> {
    let mut doc = Document::load(path).map_err(|e| anyhow::anyhow!("{e}"))?;
    if pages.len() >= doc.get_pages().len() {
        return Err(ApiError::bad("Cannot delete all pages"));
    }
    doc.delete_pages(pages);
    save(&mut doc, path)
}

fn merge_docs(paths: &[std::path::PathBuf]) -> ApiResult<Vec<u8>> {
    let mut max_id = 1;
    let mut pages: BTreeMap<lopdf::ObjectId, Object> = BTreeMap::new();
    let mut objects: BTreeMap<lopdf::ObjectId, Object> = BTreeMap::new();
    let mut merged = Document::with_version("1.5");
    for p in paths {
        let mut doc = Document::load(p).map_err(|e| anyhow::anyhow!("{e}"))?;
        doc.renumber_objects_with(max_id);
        max_id = doc.max_id + 1;
        for (_, oid) in doc.get_pages() {
            pages.insert(
                oid,
                doc.get_object(oid)
                    .map_err(|e| anyhow::anyhow!("{e}"))?
                    .to_owned(),
            );
        }
        objects.extend(doc.objects);
    }
    let (mut catalog, mut pages_obj) = (None, None);
    for (oid, obj) in objects {
        match obj.type_name().unwrap_or(b"") {
            b"Catalog" => {
                catalog.get_or_insert((oid, obj));
            }
            b"Pages" => {
                if let Ok(d) = obj.as_dict() {
                    let mut d = d.clone();
                    if let Some((_, Object::Dictionary(old))) = &pages_obj {
                        d.extend(old);
                    }
                    pages_obj = Some((oid, Object::Dictionary(d)));
                }
            }
            b"Page" | b"Outlines" | b"Outline" => {}
            _ => {
                merged.objects.insert(oid, obj);
            }
        }
    }
    let (pages_id, pages_dict) = pages_obj.ok_or_else(|| ApiError::bad("no pages"))?;
    let (catalog_id, catalog_obj) = catalog.ok_or_else(|| ApiError::bad("no catalog"))?;
    for (oid, obj) in &pages {
        if let Ok(d) = obj.as_dict() {
            let mut d = d.clone();
            d.set("Parent", pages_id);
            merged.objects.insert(*oid, Object::Dictionary(d));
        }
    }
    let mut pd = pages_dict
        .as_dict()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .clone();
    pd.set("Count", pages.len() as u32);
    pd.set(
        "Kids",
        pages
            .keys()
            .map(|k| Object::Reference(*k))
            .collect::<Vec<_>>(),
    );
    merged.objects.insert(pages_id, Object::Dictionary(pd));
    let mut cd = catalog_obj
        .as_dict()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .clone();
    cd.set("Pages", pages_id);
    cd.remove(b"Outlines");
    merged.objects.insert(catalog_id, Object::Dictionary(cd));
    merged.trailer.set("Root", catalog_id);
    merged.max_id = merged.objects.keys().map(|k| k.0).max().unwrap_or(1);
    merged.renumber_objects();
    merged.compress();
    let mut out = vec![];
    merged
        .save_to(&mut out)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(out)
}

fn split_doc(path: &std::path::Path, keep: &[u32]) -> ApiResult<Vec<u8>> {
    let mut doc = Document::load(path).map_err(|e| anyhow::anyhow!("{e}"))?;
    let all: Vec<u32> = doc.get_pages().keys().cloned().collect();
    let remove: Vec<u32> = all.into_iter().filter(|p| !keep.contains(p)).collect();
    if remove.len() == doc.get_pages().len() {
        return Err(ApiError::bad("page selection is empty or out of range"));
    }
    doc.delete_pages(&remove);
    doc.prune_objects();
    doc.compress();
    let mut out = vec![];
    doc.save_to(&mut out).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(out)
}

async fn queue_new(
    st: &AppState,
    u: &AuthUser,
    bytes: Vec<u8>,
    name: &str,
    overrides: Value,
) -> ApiResult<()> {
    let dir = st.cfg.data_dir.join("tmp");
    tokio::fs::create_dir_all(&dir).await?;
    let p = dir.join(format!("{}.pdf", uuid::Uuid::new_v4()));
    tokio::fs::write(&p, bytes).await?;
    crate::ingest::enqueue_file(st, &p, name, Some(u.id), overrides, true).await?;
    Ok(())
}

async fn metadata_overrides(st: &AppState, id: i64) -> ApiResult<Value> {
    let r = crate::sql::query("SELECT correspondent_id, document_type_id, storage_path_id, created FROM documents WHERE id = ?").bind(id).fetch_optional(&st.pool).await?.ok_or_else(ApiError::not_found)?;
    let tags: Vec<i64> =
        crate::sql::scalar("SELECT tag_id FROM document_tags WHERE document_id = ?")
            .bind(id)
            .fetch_all(&st.pool)
            .await?;
    Ok(
        json!({"correspondent": r.get::<Option<i64>, _>("correspondent_id"), "document_type": r.get::<Option<i64>, _>("document_type_id"),
        "storage_path": r.get::<Option<i64>, _>("storage_path_id"), "created": r.get::<String, _>("created"), "tags": tags}),
    )
}

pub async fn run(
    st: &AppState,
    u: &AuthUser,
    method: &str,
    docs: &[i64],
    params: &Value,
) -> ApiResult<Value> {
    match method {
        "rotate" => {
            let deg = params["degrees"]
                .as_i64()
                .filter(|d| d % 90 == 0)
                .ok_or_else(|| ApiError::bad("degrees must be a multiple of 90"))?;
            for id in docs {
                let f = files(st, *id).await?;
                if !f.is_pdf {
                    return Err(ApiError::bad("rotate is only supported for PDF documents"));
                }
                rotate_doc(&f.orig, deg)?;
                if let Some(a) = &f.archive {
                    rotate_doc(a, deg)?;
                }
                rotate_thumb(st, *id, deg);
                crate::ingest::enqueue_reprocess(st, *id, Some(u.id)).await?;
            }
        }
        "delete_pages" => {
            let pages = page_list(&params["pages"]);
            if pages.is_empty() {
                return Err(ApiError::bad("pages required"));
            }
            for id in docs {
                let f = files(st, *id).await?;
                if !f.is_pdf {
                    return Err(ApiError::bad(
                        "delete_pages is only supported for PDF documents",
                    ));
                }
                delete_pages_doc(&f.orig, &pages)?;
                if let Some(a) = &f.archive {
                    let _ = std::fs::remove_file(a);
                    crate::sql::query("UPDATE documents SET archive_filename = NULL, archive_checksum = NULL WHERE id = ?").bind(id).execute(&st.pool).await?;
                }
                crate::ingest::enqueue_reprocess(st, *id, Some(u.id)).await?;
            }
        }
        "merge" => {
            if docs.len() < 2 {
                return Err(ApiError::bad("merge needs at least two documents"));
            }
            let mut paths = vec![];
            for id in docs {
                paths.push(source_pdf(&files(st, *id).await?)?);
            }
            let merged = tokio::task::spawn_blocking(move || merge_docs(&paths))
                .await
                .map_err(|e| anyhow::anyhow!("{e}"))??;
            let meta_id = params["metadata_document_id"].as_i64().unwrap_or(docs[0]);
            let mut ov = metadata_overrides(st, meta_id).await?;
            let first = files(st, docs[0]).await?;
            ov["title"] =
                Value::String(format!("{} (merged)", first.name.trim_end_matches(".pdf")));
            queue_new(
                st,
                u,
                merged,
                &format!("{}_merged.pdf", first.name.trim_end_matches(".pdf")),
                ov,
            )
            .await?;
            if params["delete_originals"].as_bool().unwrap_or(false) {
                crate::api::documents::soft_delete(st, docs).await?;
            }
        }
        "split" => {
            let id = *docs
                .first()
                .ok_or_else(|| ApiError::bad("document required"))?;
            let f = files(st, id).await?;
            let src = source_pdf(&f)?;
            let groups: Vec<Vec<u32>> = params["pages"]
                .as_array()
                .ok_or_else(|| ApiError::bad("pages required"))?
                .iter()
                .map(|g| match g {
                    Value::Array(_) => page_list(g),
                    Value::Number(n) => vec![n.as_u64().unwrap_or(0) as u32],
                    _ => vec![],
                })
                .collect();
            let ov = metadata_overrides(st, id).await?;
            for (i, g) in groups.iter().enumerate() {
                let (s, g2) = (src.clone(), g.clone());
                let bytes = tokio::task::spawn_blocking(move || split_doc(&s, &g2))
                    .await
                    .map_err(|e| anyhow::anyhow!("{e}"))??;
                let mut o = ov.clone();
                o["title"] = Value::String(format!(
                    "{} (part {})",
                    f.name.trim_end_matches(".pdf"),
                    i + 1
                ));
                queue_new(
                    st,
                    u,
                    bytes,
                    &format!("{}_{}.pdf", f.name.trim_end_matches(".pdf"), i + 1),
                    o,
                )
                .await?;
            }
            if params["delete_originals"].as_bool().unwrap_or(false) {
                crate::api::documents::soft_delete(st, &[id]).await?;
            }
        }
        _ => return Err(ApiError::bad("unsupported method")),
    }
    Ok(json!({"result": "OK", "affected_documents": docs}))
}

fn rotate_thumb(st: &AppState, id: i64, degrees: i64) {
    let p = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
    if let Ok(img) = image::open(&p) {
        let r = match degrees.rem_euclid(360) {
            90 => img.rotate90(),
            180 => img.rotate180(),
            270 => img.rotate270(),
            _ => img,
        };
        let rgb = r.to_rgb8();
        let mut buf = vec![];
        use image::ImageEncoder;
        if image::codecs::webp::WebPEncoder::new_lossless(&mut buf)
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .is_ok()
        {
            let _ = std::fs::write(p, buf);
        }
    }
}
