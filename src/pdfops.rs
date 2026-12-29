//! PDF page operations on stored files: rotate, delete_pages, merge, split (pure Rust, lopdf).
use crate::{
    api::util::{id_in, ids_in},
    auth::AuthUser,
    error::{ApiError, ApiResult},
    pdfgen,
    state::AppState,
};
use lopdf::{Dictionary, Document, Object, ObjectId, dictionary};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Highest page number accepted in a range, which is written out page by page.
const MAX_PAGE: u32 = 100_000;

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

fn page_list(v: &Value) -> ApiResult<Vec<u32>> {
    let wrong = || ApiError::field("pages", "Pages are numbers from 1.");
    ids_in("pages", v)?
        .into_iter()
        .map(|n| u32::try_from(n).ok().filter(|n| *n > 0).ok_or_else(wrong))
        .collect()
}

/// Runs work that takes a processor for a while where it holds up nobody else.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(anyhow::Error::from)?
}

fn open(path: &Path) -> ApiResult<Document> {
    let doc = Document::load(path).map_err(anyhow::Error::from)?;
    match doc.get_pages().is_empty() {
        true if doc.is_encrypted() => Err(ApiError::bad(
            "The PDF is protected by a password. Remove it first.",
        )),
        true => Err(ApiError::bad("The PDF has no pages.")),
        false => Ok(doc),
    }
}

/// The pages in their order, each with what it may have from the nodes above it in the file: its size, how it is turned,
/// its fonts and pictures. Then it can stand in another place, or in another file.
fn loose_pages(doc: &mut Document) -> Vec<ObjectId> {
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for page in &pages {
        for key in [&b"Resources"[..], b"MediaBox", b"CropBox", b"Rotate"] {
            let (mut at, mut found) = (*page, None);
            // a file may be damaged so that this goes round in circles
            for _ in 0..64 {
                let Ok(d) = doc.get_dictionary(at) else { break };
                if let Ok(v) = d.get(key) {
                    found = Some(v.clone());
                    break;
                }
                match d.get(b"Parent").and_then(Object::as_reference) {
                    Ok(p) => at = p,
                    Err(_) => break,
                }
            }
            if let (Some(v), Ok(d)) = (found, doc.get_dictionary_mut(*page)) {
                d.set(key, v);
            }
        }
    }
    pages
}

/// Makes these the pages of the file, in this order. Of any others nothing stays in it, whatever else refers to them.
fn set_pages(doc: &mut Document, pages: &[ObjectId]) -> ApiResult<()> {
    for gone in doc.get_pages().into_values() {
        if !pages.contains(&gone) {
            doc.objects.insert(gone, Object::Null);
        }
    }
    let kids: Vec<Object> = pages.iter().map(|p| (*p).into()).collect();
    let root = doc.add_object(
        dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids },
    );
    for p in pages {
        doc.get_dictionary_mut(*p)
            .map_err(anyhow::Error::from)?
            .set("Parent", root);
    }
    doc.catalog_mut()
        .map_err(anyhow::Error::from)?
        .set("Pages", root);
    Ok(())
}

fn rotated(path: &Path, degrees: i64) -> ApiResult<Vec<u8>> {
    let mut doc = open(path)?;
    for (_, pid) in doc.get_pages() {
        let cur = crate::ingest::pdf_turns(&doc, pid) as i64 * 90;
        if let Ok(d) = doc.get_dictionary_mut(pid) {
            d.set("Rotate", Object::Integer((cur + degrees).rem_euclid(360)));
        }
    }
    Ok(pdfgen::packed(doc)?)
}

/// The file with these pages (counted from 1) in this order, each turned by so many degrees. A page can come twice.
fn with_pages(path: &Path, wanted: &[(u32, i64)]) -> ApiResult<Vec<u8>> {
    let mut doc = open(path)?;
    let mut all = vec![];
    for page in loose_pages(&mut doc) {
        let d = doc.get_dictionary(page).map_err(anyhow::Error::from)?;
        all.push((page, d.clone()));
    }
    let mut order: Vec<ObjectId> = vec![];
    for (n, turn) in wanted {
        let page = (*n as usize).checked_sub(1).and_then(|i| all.get(i));
        let (page, d) = page.ok_or_else(|| ApiError::bad(format!("Page {n} is out of bounds")))?;
        let mut d = d.clone();
        let before = d.get(b"Rotate").and_then(Object::as_i64).unwrap_or(0);
        d.set("Rotate", (before + turn).rem_euclid(360));
        order.push(match order.contains(page) {
            true => doc.add_object(d),
            false => {
                doc.objects.insert(*page, d.into());
                *page
            }
        });
    }
    set_pages(&mut doc, &order)?;
    Ok(pdfgen::packed(doc)?)
}

fn without_pages(path: &Path, gone: &[u32]) -> ApiResult<Vec<u8>> {
    let count = open(path)?.get_pages().len() as u32;
    let left: Vec<(u32, i64)> = (1..=count)
        .filter(|n| !gone.contains(n))
        .map(|n| (n, 0))
        .collect();
    if left.is_empty() {
        return Err(ApiError::bad("Cannot delete all pages"));
    }
    with_pages(path, &left)
}

fn merge_docs(paths: &[PathBuf]) -> ApiResult<Vec<u8>> {
    let mut out = Document::with_version("1.7");
    let mut pages = vec![];
    // the fields of all forms, or a reader would not show what was filled in
    let (mut form, mut fields) = (Dictionary::new(), vec![]);
    for path in paths {
        let mut doc = open(path)?;
        doc.renumber_objects_with(out.max_id + 1);
        out.max_id = doc.max_id;
        pages.extend(loose_pages(&mut doc));
        let read = |o: &Object| doc.dereference(o).ok().map(|o| o.1.clone());
        let theirs = doc
            .catalog()
            .ok()
            .and_then(|c| read(c.get(b"AcroForm").ok()?));
        for (key, value) in theirs.iter().filter_map(|f| f.as_dict().ok()).flatten() {
            match key.as_slice() {
                b"Fields" => {
                    if let Some(Object::Array(f)) = read(value) {
                        fields.extend(f);
                    }
                }
                // a form in another language, which stands in the place of the fields where it is known
                b"XFA" => {}
                _ if form.has(key) => {}
                _ => form.set(key.clone(), value.clone()),
            }
        }
        out.objects.extend(doc.objects);
    }
    let mut catalog = dictionary! { "Type" => "Catalog" };
    if !fields.is_empty() {
        form.set("Fields", fields);
        catalog.set("AcroForm", form);
    }
    let catalog = out.add_object(catalog);
    out.trailer.set("Root", catalog);
    set_pages(&mut out, &pages)?;
    Ok(pdfgen::packed(out)?)
}

/// Documents that make way for `of` new ones once all of those are there: `None` if they are to stay. The new ones have the
/// same `batch`, by which the last of them is known (`ingest::make_way`).
fn replaced(params: &Value, key: &str, ids: &[i64], of: usize) -> Option<Value> {
    let batch = uuid::Uuid::new_v4().to_string();
    (params[key] == true).then(|| json!({"batch": batch, "of": of, "documents": ids}))
}

async fn queue_new(
    st: &AppState,
    u: &AuthUser,
    bytes: Vec<u8>,
    name: &str,
    overrides: Value,
    replaces: Option<&Value>,
) -> ApiResult<()> {
    let dir = st.cfg.data_dir.join("tmp");
    tokio::fs::create_dir_all(&dir).await?;
    let p = dir.join(format!("{}.pdf", uuid::Uuid::new_v4()));
    crate::files::replace(p.clone(), bytes).await?;
    let mut overrides = overrides;
    if let Some(r) = replaces {
        overrides["replaces"] = r.clone();
    }
    crate::ingest::enqueue_file(st, &p, name, Some(u.id), overrides, true, "manual").await?;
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
                .ok_or_else(|| ApiError::field("degrees", "degrees must be a multiple of 90"))?;
            for id in docs {
                // nobody else changes the file between here and there, and it keeps its name
                let _names = crate::files::names().await;
                let f = files(st, *id).await?;
                if !f.is_pdf {
                    return Err(ApiError::bad("rotate is only supported for PDF documents"));
                }
                let (orig, archive, thumb) = (
                    f.orig.clone(),
                    f.archive.clone(),
                    st.cfg.thumbs_dir().join(format!("{id:07}.webp")),
                );
                // The text layer turns with its page, so nothing has to be read again. (Doing so would
                // also turn a page back that Tesseract finds upright the other way.)
                let (new_orig, new_archive, new_thumb) = blocking(move || {
                    Ok((
                        rotated(&orig, deg)?,
                        archive.map(|a| rotated(&a, deg)).transpose()?,
                        turned_thumb(&thumb, deg),
                    ))
                })
                .await?;
                // both or none: from here on only the disk can fail
                let sum = |b: &[u8]| crate::enc::hex(Sha256::digest(b));
                let (orig_sum, archive_sum) = (sum(&new_orig), new_archive.as_deref().map(sum));
                crate::files::replace(f.orig.clone(), new_orig).await?;
                if let (Some(a), Some(b)) = (&f.archive, new_archive) {
                    crate::files::replace(a.clone(), b).await?;
                }
                crate::crops::pages_turned(&st.pool, *id, deg / 90).await?;
                if let Some(t) = new_thumb {
                    let file = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
                    crate::files::replace(file, t).await?;
                }
                crate::sql::query("UPDATE documents SET checksum = ?, archive_checksum = ?, modified = ? WHERE id = ?")
                    .bind(orig_sum).bind(archive_sum).bind(crate::sql::now()).bind(id)
                    .execute(&st.pool).await?;
            }
        }
        "delete_pages" => {
            let pages = page_list(&params["pages"])?;
            if pages.is_empty() {
                return Err(ApiError::bad("pages required"));
            }
            for id in docs {
                // nobody else changes the file between here and there, and it keeps its name
                let _names = crate::files::names().await;
                let f = files(st, *id).await?;
                if !f.is_pdf {
                    return Err(ApiError::bad(
                        "delete_pages is only supported for PDF documents",
                    ));
                }
                let (orig, gone) = (f.orig.clone(), pages.clone());
                let left = blocking(move || without_pages(&orig, &gone)).await?;
                crate::files::replace(f.orig.clone(), left).await?;
                crate::crops::pages_deleted(&st.pool, *id, &pages).await?;
                crate::looks::pages_deleted(&st.pool, *id, &pages).await?;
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
            // only the merged documents were checked for permission
            let meta_id =
                id_in("metadata_document_id", &params["metadata_document_id"])?.unwrap_or(docs[0]);
            if !docs.contains(&meta_id) {
                return Err(ApiError::field(
                    "metadata_document_id",
                    "must be one of the merged documents",
                ));
            }
            let mut paths = vec![];
            for id in docs {
                paths.push(source_pdf(&files(st, *id).await?)?);
            }
            let merged = blocking(move || merge_docs(&paths)).await?;
            let gone = replaced(params, "delete_originals", docs, 1);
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
                gone.as_ref(),
            )
            .await?;
        }
        "split" => {
            let id = *docs
                .first()
                .ok_or_else(|| ApiError::bad("document required"))?;
            let f = files(st, id).await?;
            let src = source_pdf(&f)?;
            // upstream's legacy format is a string like "1-2,3"; arrays of page lists are accepted too
            let groups: Vec<Vec<u32>> = match &params["pages"] {
                Value::String(spec) => {
                    let mut out = vec![];
                    for g in spec.split(',') {
                        let (a, dash, b) = g.trim().partition_point_dash();
                        let (first, last) = (
                            a.parse::<u32>().ok(),
                            if dash {
                                b.parse::<u32>().ok()
                            } else {
                                a.parse::<u32>().ok()
                            },
                        );
                        match (first, last) {
                            (Some(f), Some(l)) if f >= 1 && f <= l && l <= MAX_PAGE => {
                                out.push((f..=l).collect())
                            }
                            _ => {
                                return Err(ApiError::Fields(
                                    json!({"non_field_errors": ["invalid pages specified"]}),
                                ));
                            }
                        }
                    }
                    out
                }
                Value::Array(a) => a
                    .iter()
                    .map(|g| match g {
                        Value::Array(_) => page_list(g),
                        n => page_list(&json!([n])),
                    })
                    .collect::<ApiResult<_>>()?,
                _ => {
                    return Err(ApiError::Fields(
                        json!({"non_field_errors": ["pages not specified"]}),
                    ));
                }
            };
            if groups.iter().any(Vec::is_empty) {
                return Err(ApiError::bad("page selection is empty or out of range"));
            }
            let gone = replaced(params, "delete_originals", &[id], groups.len());
            let ov = metadata_overrides(st, id).await?;
            for (i, g) in groups.iter().enumerate() {
                let (s, g2) = (src.clone(), g.iter().map(|n| (*n, 0)).collect::<Vec<_>>());
                let bytes = blocking(move || with_pages(&s, &g2)).await?;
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
                    gone.as_ref(),
                )
                .await?;
            }
        }
        "edit_pdf" => {
            let id = *docs
                .first()
                .ok_or_else(|| ApiError::bad("document required"))?;
            if docs.len() > 1 {
                return Err(ApiError::bad("Edit PDF method only supports one document"));
            }
            // nobody else changes the file between here and there, and it keeps its name
            let _names = crate::files::names().await;
            let f = files(st, id).await?;
            let src = source_pdf(&f)?;
            let ops = params["operations"]
                .as_array()
                .filter(|o| !o.is_empty())
                .ok_or_else(|| {
                    ApiError::Fields(json!({"operations": ["This field is required."]}))
                })?
                .clone();
            let mut groups: BTreeMap<u64, Vec<(u32, i64)>> = BTreeMap::new();
            for op in &ops {
                let wrong = |what: &str| ApiError::field("operations", what);
                let page = op["page"].as_u64().and_then(|n| u32::try_from(n).ok());
                let page = page.ok_or_else(|| wrong("page is required"))?;
                let turn = match &op["rotate"] {
                    Value::Null => 0,
                    r => r
                        .as_i64()
                        .filter(|r| r % 90 == 0)
                        .ok_or_else(|| wrong("rotate must be a multiple of 90"))?,
                };
                let part = match &op["doc"] {
                    Value::Null => 0,
                    d => d.as_u64().ok_or_else(|| wrong("doc must be an integer"))?,
                };
                groups.entry(part).or_default().push((page, turn));
            }
            let update = params["update_document"].as_bool().unwrap_or(false);
            if update && !f.is_pdf {
                return Err(ApiError::bad(
                    "update_document is only supported for PDF documents",
                ));
            }
            if update && groups.len() > 1 {
                return Err(ApiError::bad(
                    "update_document only allowed with a single output document",
                ));
            }
            let ov = if params["include_metadata"].as_bool().unwrap_or(true) {
                metadata_overrides(st, id).await?
            } else {
                json!({})
            };
            let gone = replaced(params, "delete_original", &[id], groups.len()).filter(|_| !update);
            for (n, pages) in groups.iter() {
                let (s, p2) = (src.clone(), pages.clone());
                let bytes = blocking(move || with_pages(&s, &p2)).await?;
                if update {
                    crate::files::replace(f.orig.clone(), bytes).await?;
                    // made from the archive version, which is cut and cleaned up already
                    crate::crops::forget(&st.pool, id).await?;
                    crate::looks::forget(&st.pool, id).await?;
                    if let Some(a) = &f.archive {
                        let _ = std::fs::remove_file(a);
                        crate::sql::query("UPDATE documents SET archive_filename = NULL, archive_checksum = NULL WHERE id = ?").bind(id).execute(&st.pool).await?;
                    }
                    crate::ingest::enqueue_reprocess(st, id, Some(u.id)).await?;
                } else {
                    let mut o = ov.clone();
                    o["title"] = Value::String(format!(
                        "{} (edited {})",
                        f.name.trim_end_matches(".pdf"),
                        n + 1
                    ));
                    queue_new(
                        st,
                        u,
                        bytes,
                        &format!("{}_edited_{}.pdf", f.name.trim_end_matches(".pdf"), n + 1),
                        o,
                        gone.as_ref(),
                    )
                    .await?;
                }
            }
        }
        "remove_password" => {
            let pw = params["password"]
                .as_str()
                .ok_or_else(|| ApiError::Fields(json!({"password": ["This field is required."]})))?
                .to_string();
            for id in docs {
                // nobody else changes the file between here and there, and it keeps its name
                let _names = crate::files::names().await;
                let f = files(st, *id).await?;
                if !f.is_pdf {
                    return Err(ApiError::bad(
                        "remove_password is only supported for PDF documents",
                    ));
                }
                let (path, pw2) = (f.orig.clone(), pw.clone());
                let bytes = blocking(move || {
                    let doc = Document::load_with_password(&path, &pw2).map_err(|_| {
                        ApiError::bad("Could not open the PDF with the given password")
                    })?;
                    Ok(pdfgen::packed(doc)?)
                })
                .await?;
                if params["update_document"].as_bool().unwrap_or(false) {
                    crate::files::replace(f.orig.clone(), bytes).await?;
                    crate::ingest::enqueue_reprocess(st, *id, Some(u.id)).await?;
                } else {
                    let ov = if params["include_metadata"].as_bool().unwrap_or(true) {
                        metadata_overrides(st, *id).await?
                    } else {
                        json!({})
                    };
                    queue_new(
                        st,
                        u,
                        bytes,
                        &format!("{}_unlocked.pdf", f.name.trim_end_matches(".pdf")),
                        ov,
                        replaced(params, "delete_original", &[*id], 1).as_ref(),
                    )
                    .await?;
                }
            }
        }
        _ => return Err(ApiError::bad("unsupported method")),
    }
    Ok(json!({"result": "OK", "affected_documents": docs}))
}

/// The thumbnail, turned the same way.
fn turned_thumb(path: &Path, degrees: i64) -> Option<Vec<u8>> {
    let img = image::open(path).ok()?;
    let img = match degrees.rem_euclid(360) {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img,
    };
    crate::thumbs::file(&img).ok()
}

trait SplitDash {
    fn partition_point_dash(&self) -> (&str, bool, &str);
}
impl SplitDash for str {
    fn partition_point_dash(&self) -> (&str, bool, &str) {
        match self.split_once('-') {
            Some((a, b)) => (a.trim(), true, b.trim()),
            None => (self.trim(), false, ""),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        pdfgen::{PdfPage, tests::write_text},
        render::page_texts,
    };

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    impl Dir {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!("wp-ops-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        /// A file with pages of text that have everything from the node above them, as some programs write it.
        fn pdf(&self, name: &str, size: (i64, i64), turned: i64, texts: &[&str]) -> PathBuf {
            let page = PdfPage {
                img: image::DynamicImage::new_luma8(10, 10),
                jpeg: None,
                words: vec![],
                size_pt: Some((100.0, 100.0)),
                dpi: 72.0,
            };
            let pages = vec![page; texts.len()];
            let mut doc = Document::load_mem(&pdfgen::build(&pages, "t").unwrap()).unwrap();
            let mut resources = None;
            let mut field = None;
            for (page, text) in doc.get_pages().into_values().zip(texts) {
                write_text(&mut doc, page, text);
                let value = lopdf::text_string(&format!("field of {text}"));
                let f = doc.add_object(dictionary! { "Subtype" => "Widget", "FT" => "Tx", "T" => value.clone(), "V" => value, "Rect" => vec![1.into(), 1.into(), 9.into(), 9.into()] });
                field = Some(f);
                let d = doc.get_dictionary_mut(page).unwrap();
                d.set("Annots", vec![f.into()]);
                resources = d.remove(b"Resources");
                d.remove(b"MediaBox");
            }
            let above = doc.catalog().unwrap().get(b"Pages").unwrap();
            let above = doc
                .get_dictionary_mut(above.as_reference().unwrap())
                .unwrap();
            above.set("Resources", resources.unwrap());
            above.set(
                "MediaBox",
                vec![0.into(), 0.into(), size.0.into(), size.1.into()],
            );
            above.set("Rotate", turned);
            let form = dictionary! { "Fields" => vec![field.unwrap().into()], "DA" => Object::string_literal(name) };
            let form = doc.add_object(form);
            doc.catalog_mut().unwrap().set("AcroForm", form);
            let path = self.0.join(name);
            doc.save(&path).unwrap();
            path
        }
    }

    /// Size, turn and text of every page.
    fn pages(pdf: &[u8]) -> Vec<((i64, i64), i64, String)> {
        let doc = Document::load_mem(pdf).unwrap();
        // nothing is left that nobody refers to, and the file says how much is in it
        let is_table =
            |id: &ObjectId| doc.get_object(*id).and_then(Object::type_name).ok() == Some(b"XRef");
        let mut idle = doc.clone().prune_objects();
        idle.retain(|id| !is_table(id));
        assert_eq!(idle, []);
        let last = doc.objects.keys().map(|k| i64::from(k.0)).max().unwrap();
        let size = doc.trailer.get(b"Size").and_then(Object::as_i64);
        assert_eq!(size.ok(), Some(last + 1));
        let texts = page_texts(pdf, &doc, doc.get_pages().iter());
        doc.get_pages()
            .into_values()
            .zip(texts)
            .map(|(p, t)| {
                let d = doc.get_dictionary(p).unwrap();
                let b = d.get(b"MediaBox").unwrap().as_array().unwrap();
                let turned = d.get(b"Rotate").and_then(Object::as_i64).unwrap_or(0);
                let size = (b[2].as_i64().unwrap(), b[3].as_i64().unwrap());
                (size, turned, t.printed)
            })
            .collect()
    }

    #[test]
    fn merged_pages_keep_their_size_their_turn_and_their_fonts() {
        let dir = Dir::new();
        let a = dir.pdf("a.pdf", (595, 842), 90, &["First", "Second"]);
        let b = dir.pdf("b.pdf", (420, 595), 0, &["Third"]);
        let merged = merge_docs(&[a.clone(), b, a]).unwrap();
        let large = (595, 842);
        let expected = [
            (large, 90, "First".to_string()),
            (large, 90, "Second".into()),
            ((420, 595), 0, "Third".into()),
            (large, 90, "First".into()),
            (large, 90, "Second".into()),
        ];
        assert_eq!(pages(&merged), expected);
        let doc = Document::load_mem(&merged).unwrap();
        let form = doc.catalog().unwrap().get(b"AcroForm").unwrap();
        let form = form.as_dict().unwrap();
        assert_eq!(form.get(b"Fields").unwrap().as_array().unwrap().len(), 3);
        assert_eq!(form.get(b"DA").unwrap().as_str().unwrap(), b"a.pdf");
    }

    #[test]
    fn pages_are_put_in_order_turned_and_really_gone() {
        let dir = Dir::new();
        let path = dir.pdf("a.pdf", (595, 842), 90, &["One", "Two", "Three"]);
        // a bookmark to the page that goes
        let mut doc = Document::load(&path).unwrap();
        let second = doc.get_pages()[&2];
        let mark = doc.add_object(dictionary! { "Title" => Object::string_literal("x"), "Dest" => vec![second.into(), "Fit".into()] });
        let marks = doc.add_object(dictionary! { "Type" => "Outlines", "First" => mark });
        doc.catalog_mut().unwrap().set("Outlines", marks);
        doc.save(&path).unwrap();

        let large = (595, 842);
        let out = with_pages(&path, &[(3, 0), (1, 90), (1, 270)]).unwrap();
        let expected = [
            (large, 90, "Three".to_string()),
            (large, 180, "One".into()),
            (large, 0, "One".into()),
        ];
        assert_eq!(pages(&out), expected);
        let out = without_pages(&path, &[2]).unwrap();
        assert_eq!(pages(&out).len(), 2);
        assert!(
            out == without_pages(&path, &[2]).unwrap(),
            "the same file each time, or it would not be known again"
        );
        let doc = Document::load_mem(&out).unwrap();
        for o in doc.objects.values() {
            let text = match o {
                Object::Stream(s) => s.get_plain_content().unwrap_or_default(),
                o => format!("{o:?}").into_bytes(),
            };
            assert!(!text.windows(3).any(|w| w == b"Two"), "{o:?}");
        }
        assert!(without_pages(&path, &[1, 2, 3]).is_err());
        assert!(with_pages(&path, &[(0, 0)]).is_err());
        assert!(with_pages(&path, &[(4, 0)]).is_err());
        let turned = Document::load_mem(&rotated(&path, 270).unwrap()).unwrap();
        for page in turned.get_pages().into_values() {
            assert_eq!(crate::ingest::pdf_turns(&turned, page), 0);
        }
    }
}
