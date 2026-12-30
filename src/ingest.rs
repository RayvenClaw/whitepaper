//! Ingestion: persistent task queue, extraction/OCR pipeline, matching, consume-directory watcher.
use crate::{
    classifier,
    clean::{self, Look},
    crops::{self, Chosen},
    ocr::{self, Engine},
    pdfgen::{self, PdfPage},
    sheet::{self, Corners},
    state::AppState,
    thumbs,
    tiffs::Pages,
};
use anyhow::{Context, Result, anyhow, bail};
use image::{DynamicImage, ImageDecoder};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

/// The OCR engine is a thin handle around Tesseract; availability and language packs are checked once
/// for each choice of languages.
fn engine(st: &AppState) -> Option<Arc<Engine>> {
    type Made = Option<(String, Option<Arc<Engine>>)>;
    static ENGINE: Mutex<Made> = Mutex::new(None);
    let languages = st.cfg.ocr_language();
    let mut made = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((of, engine)) = made.as_ref()
        && *of == languages
    {
        return engine.clone();
    }
    let engine = match Engine::new(&languages) {
        Ok(e) => Some(Arc::new(e)),
        Err(err) => {
            tracing::warn!("OCR unavailable: {err:#}");
            None
        }
    };
    *made = Some((languages, engine.clone()));
    engine
}

// ---- queue -------------------------------------------------------------------------------------------------
pub async fn enqueue_file(
    st: &AppState,
    path: &Path,
    original_name: &str,
    owner: Option<i64>,
    overrides: Value,
    delete_source: bool,
    trigger: &str,
) -> Result<String> {
    let task_id = uuid::Uuid::new_v4().to_string();
    let mime = std::fs::File::open(path)
        .ok()
        .and_then(|mut f| {
            let mut head = [0u8; 4096];
            std::io::Read::read(&mut f, &mut head)
                .ok()
                .map(|n| sniff_mime(&head[..n], original_name))
        })
        .flatten();
    let payload = json!({"source": path.display().to_string(), "name": original_name, "overrides": overrides, "delete_source": delete_source, "mime_type": mime});
    crate::sql::query("INSERT INTO tasks (task_id, task_file_name, task_name, date_created, type, status, owner_id, payload, source_path, trigger_source) VALUES (?,?,?,?, 'file', 'PENDING', ?, ?, ?, ?)")
        .bind(&task_id).bind(original_name).bind("consume_file").bind(crate::sql::now()).bind(owner).bind(payload.to_string()).bind(path.display().to_string()).bind(trigger)
        .execute(&st.pool).await?;
    st.wake.notify_one();
    Ok(task_id)
}

pub async fn enqueue_reprocess(st: &AppState, doc_id: i64, owner: Option<i64>) -> Result<String> {
    enqueue_again(st, doc_id, owner, json!({"reprocess": doc_id})).await
}

/// Reprocess after the cuts or the looks of the pages changed. Without any, a PDF with text needs no archive version.
pub async fn enqueue_recrop(st: &AppState, doc_id: i64, owner: Option<i64>) -> Result<String> {
    let payload = json!({"reprocess": doc_id, "recrop": true});
    enqueue_again(st, doc_id, owner, payload).await
}

async fn enqueue_again(
    st: &AppState,
    doc_id: i64,
    owner: Option<i64>,
    payload: Value,
) -> Result<String> {
    let task_id = uuid::Uuid::new_v4().to_string();
    let name: Option<String> =
        crate::sql::scalar("SELECT original_filename FROM documents WHERE id = ?")
            .bind(doc_id)
            .fetch_optional(&st.pool)
            .await?
            .flatten();
    crate::sql::query("INSERT INTO tasks (task_id, task_file_name, task_name, date_created, type, status, owner_id, payload, trigger_source) VALUES (?,?,?,?, 'reprocess', 'PENDING', ?, ?, 'manual')")
        .bind(&task_id).bind(name).bind("reprocess_document").bind(crate::sql::now()).bind(owner).bind(payload.to_string())
        .execute(&st.pool).await?;
    st.wake.notify_one();
    Ok(task_id)
}

/// Record an operation that already ran synchronously (bulk edits, manual runs) so clients that poll
/// `/api/tasks/?task_id=` find a finished task.
pub async fn record_done_task(
    st: &AppState,
    task_type: &str,
    owner: Option<i64>,
    trigger: &str,
    result_data: Value,
    related: Option<i64>,
) -> Result<String> {
    let task_id = uuid::Uuid::new_v4().to_string();
    let now = crate::sql::now();
    crate::sql::query("INSERT INTO tasks (task_id, task_name, date_created, date_started, date_done, type, status, owner_id, trigger_source, result_data, related_document, result, acknowledged) VALUES (?,?,?,?,?, 'bulk', 'SUCCESS', ?, ?, ?, ?, 'Success', 1)")
        .bind(&task_id).bind(task_type).bind(&now).bind(&now).bind(&now).bind(owner).bind(trigger).bind(result_data.to_string()).bind(related)
        .execute(&st.pool).await?;
    Ok(task_id)
}

pub fn spawn_background(st: AppState) {
    tokio::spawn(async move {
        // before any work: a task just begun would look like an interrupted one and be done twice
        if let Err(e) = recover(&st).await {
            tracing::error!("cannot tidy up after the last run: {e:#}");
        }
        let _ = classifier::load(&st.pool).await;
        for _ in 0..st.cfg.task_workers {
            tokio::spawn(worker(st.clone()));
        }
        tokio::spawn(consume_watcher(st.clone()));
        tokio::spawn(maintenance(st));
    });
}

/// What a crash left behind. Call it while no task is being done.
pub async fn recover(st: &AppState) -> Result<()> {
    // without a file name: its files were still being written. The task takes it in again.
    let half: Vec<i64> = crate::sql::scalar("SELECT id FROM documents WHERE filename = ''")
        .fetch_all(&st.pool)
        .await?;
    for id in half {
        tracing::warn!("document {id} was not taken in completely; it is taken in again");
        crate::files::purge_document(st, id).await?;
    }
    // others had taken in their document and only did not get to say so
    let ready = crate::sql::query("SELECT id, related_document, payload FROM tasks WHERE status = 'STARTED' AND task_name = 'consume_file' AND related_document IN (SELECT id FROM documents)")
        .fetch_all(&st.pool)
        .await?;
    for r in ready {
        let doc: i64 = r.get("related_document");
        let payload: Value = serde_json::from_str(r.get::<&str, _>("payload")).unwrap_or_default();
        crate::search::reindex_document(&st.pool, doc).await?;
        remove_source(st, &payload).await?;
        crate::sql::query("UPDATE tasks SET status = 'SUCCESS', result = ?, date_done = ?, result_data = ? WHERE id = ?")
            .bind(taken_in(doc))
            .bind(crate::sql::now())
            .bind(json!({"document_id": doc}).to_string())
            .bind(r.get::<i64, _>("id"))
            .execute(&st.pool)
            .await?;
        make_way(st, &payload["overrides"]["replaces"]).await?;
    }
    // interrupted tasks are retried, up to 3 attempts
    crate::sql::query(
        "UPDATE tasks SET status = 'PENDING' WHERE status = 'STARTED' AND attempts < 3",
    )
    .execute(&st.pool)
    .await?;
    crate::sql::query("UPDATE tasks SET status = 'FAILURE', result = 'Interrupted too many times', date_done = ? WHERE status = 'STARTED'")
        .bind(crate::sql::now())
        .execute(&st.pool)
        .await?;
    Ok(())
}

/// Does something that is needed one time after an update. If it fails it is tried again with the next start.
async fn once(st: &AppState, name: &str, what: impl Future<Output = Result<()>>) {
    let run = async {
        let done: Option<String> = crate::sql::scalar("SELECT value FROM meta WHERE key = ?")
            .bind(name)
            .fetch_optional(&st.pool)
            .await?;
        if done.is_some() {
            return Ok(());
        }
        what.await?;
        crate::sql::query("INSERT OR REPLACE INTO meta (key, value) VALUES (?, '1')")
            .bind(name)
            .execute(&st.pool)
            .await?;
        anyhow::Ok(())
    };
    if let Err(e) = run.await {
        tracing::warn!("{name}: {e:#}");
    }
}

/// Of TIFF files in black and white only the first page was read before. Has those read again that have more.
async fn read_missing_pages(st: &AppState) -> Result<()> {
    let rows: Vec<(i64, String)> = crate::sql::query_as(
        "SELECT id, filename FROM documents WHERE mime_type = 'image/tiff' AND page_count = 1 AND filename != '' AND deleted_at IS NULL",
    )
    .fetch_all(&st.pool)
    .await?;
    for (id, name) in rows {
        let path = st.cfg.originals_dir().join(name);
        let pages = tokio::task::spawn_blocking(move || -> Result<usize> {
            Ok(Pages::open(&std::fs::read(path)?, check_pixels)?.count_only())
        })
        .await?;
        if let Ok(n @ 2..) = pages {
            tracing::info!("document {id} has {n} pages, not one; it is read again");
            enqueue_reprocess(st, id, None).await?;
        }
    }
    Ok(())
}

/// Up to version 0.11.1 the words of PDFs were strung together without a look at where they are, and pages without text were
/// left out if another page had some. Reads those files again, but leaves alone what somebody has corrected since.
pub async fn read_texts_again(st: &AppState) -> Result<()> {
    let can_ocr = st.cfg.ocr_mode() == crate::config::OcrMode::Skip && engine(st).is_some();
    let (mut last, mut better, mut again) = (0, 0, 0);
    let all: i64 = crate::sql::scalar("SELECT count(*) FROM documents WHERE mime_type = 'application/pdf' AND archive_filename IS NULL AND deleted_at IS NULL")
        .fetch_one(&st.pool)
        .await?;
    if all > 100 {
        tracing::info!(
            "reading the texts of {all} PDFs again in the background, once after this update"
        );
    }
    loop {
        let rows: Vec<(i64, String, String)> = crate::sql::query_as(
            "SELECT id, filename, content FROM documents WHERE id > ? AND mime_type = 'application/pdf' AND archive_filename IS NULL AND filename != '' AND deleted_at IS NULL ORDER BY id LIMIT 20",
        )
        .bind(last)
        .fetch_all(&st.pool)
        .await?;
        let Some(end) = rows.last().map(|r| r.0) else {
            break;
        };
        last = end;
        for (id, name, content) in rows {
            let path = st.cfg.originals_dir().join(name);
            let old = content.clone();
            let read = tokio::task::spawn_blocking(move || {
                anyhow::Ok((pdf_thumb_again(&path), pdf_text_again(&path, &old)?))
            })
            .await?;
            if let Ok((Some(t), _)) = &read {
                let file = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
                crate::files::replace(file, thumbs::file(t)?).await?;
                // that is how others learn of the new picture
                crate::sql::query("UPDATE documents SET modified = ? WHERE id = ?")
                    .bind(crate::sql::now())
                    .bind(id)
                    .execute(&st.pool)
                    .await?;
            }
            match read.map(|r| r.1) {
                // the file may be damaged, or gone; the next one need not be
                Err(e) => tracing::debug!("document {id} not read again: {e:#}"),
                Ok(None) => {}
                Ok(Some((_, true))) if can_ocr => {
                    enqueue_reprocess(st, id, None).await?;
                    again += 1;
                }
                Ok(Some((text, _))) if text != content && !text.is_empty() => {
                    // where only lines and spaces differ, the apps need not fetch it again
                    let same = text.split_whitespace().eq(content.split_whitespace());
                    let modified = (!same).then(crate::sql::now);
                    // unless somebody changed it in the meantime
                    crate::sql::query("UPDATE documents SET content = ?, modified = coalesce(?, modified) WHERE id = ? AND content = ?")
                        .bind(text).bind(modified).bind(id).bind(content).execute(&st.pool).await?;
                    if !same {
                        crate::search::reindex_document(&st.pool, id).await?;
                    }
                    better += 1;
                }
                Ok(Some(_)) => {}
            }
        }
    }
    if better + again > 0 {
        tracing::info!("texts of PDFs read again: {better} improved, {again} with scans to read");
    }
    Ok(())
}

/// Older versions took the first picture on a page of text for the page, which often is a logo.
fn pdf_thumb_again(path: &Path) -> Option<DynamicImage> {
    let bytes = std::fs::read(path).ok()?;
    let doc = lopdf::Document::load_mem(&bytes).ok()?;
    let first = *doc.get_pages().values().next()?;
    if crops::is_scan(&doc, first) || pdf_page_image(&doc, first, None).is_err() {
        return None;
    }
    crate::render::render_page(&bytes, 0, 500).ok()
}

/// The text of a PDF, and whether it has scans nobody has read. `None` if `old` is not what an older version read in it.
fn pdf_text_again(path: &Path, old: &str) -> Result<Option<(String, bool)>> {
    let bytes = std::fs::read(path)?;
    let doc = lopdf::Document::load_mem(&bytes)?;
    let pages = doc.get_pages();
    let before: Vec<String> = pages
        .keys()
        .map(|n| crate::render::simple_text(&doc, *n))
        .collect();
    if before.join("\n").trim() != old {
        return Ok(None);
    }
    let texts = crate::render::page_texts(&bytes, &doc, pages.iter());
    let scans = texts
        .iter()
        .zip(pages.values())
        .any(|(t, p)| !is_text(&t.printed) && crops::is_scan(&doc, *p));
    let all: Vec<String> = texts.into_iter().map(|t| t.all).collect();
    Ok(Some((all.join("\n").trim().to_string(), scans)))
}

async fn maintenance(st: AppState) {
    once(&st, "thumbs_shrunk", thumbs::shrink(&st)).await;
    once(&st, "tiff_pages_read", read_missing_pages(&st)).await;
    once(&st, "pdf_texts_read", read_texts_again(&st)).await;
    let split = crate::search::index_split_words(&st.pool);
    once(&st, "split_words_indexed", split).await;
    tokio::spawn(learning(st.clone()));
    loop {
        if let Err(e) = crate::files::purge_expired_trash(&st).await {
            tracing::warn!("cannot empty the trash: {e:#}");
        }
        // lets SQLite learn how the data is spread, where that has changed much; mostly there is nothing to do
        let _ = crate::sql::query("PRAGMA optimize").execute(&st.pool).await;
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

/// Learns soon after something was filed. A large archive takes longer to learn from, and is given more time in between: at
/// most a fiftieth of it goes into learning.
async fn learning(st: AppState) {
    loop {
        let start = std::time::Instant::now();
        if let Err(e) = classifier::maybe_train(&st.pool).await {
            tracing::warn!("learning from the archive failed: {e:#}");
        }
        tokio::time::sleep((start.elapsed() * 50).max(Duration::from_secs(60))).await;
    }
}

async fn worker(st: AppState) {
    loop {
        match work_once(&st).await {
            Ok(true) => {}
            Ok(false) => {
                tokio::select! { _ = st.wake.notified() => {}, _ = tokio::time::sleep(Duration::from_secs(5)) => {} }
            }
            Err(e) => {
                tracing::error!("task queue error: {e:#}");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

/// What a task did.
struct Done {
    id: i64,
    text: String,
    /// What did not work, for the person who sent the document.
    notes: Vec<String>,
}

/// Take the next task and do it. `false` if none is waiting.
pub async fn work_once(st: &AppState) -> Result<bool> {
    let Some((id, payload, task_name)) = claim(st).await? else {
        return Ok(false);
    };
    // on its own: if it goes wrong in a way nobody thought of, this document fails, and the next one is still taken in
    let work = {
        let (st, payload) = (st.clone(), payload.clone());
        async move {
            if task_name == "reprocess_document" {
                reprocess(&st, &payload).await
            } else {
                consume(&st, &payload).await
            }
        }
    };
    let res = tokio::spawn(work)
        .await
        .unwrap_or_else(|e| Err(anyhow::anyhow!("this document could not be read: {e}")));
    let (status, result, doc, data) = match res {
        Ok(done) => {
            let mut data = json!({"document_id": done.id});
            let mut text = done.text;
            if !done.notes.is_empty() {
                text += &format!("\n{}", done.notes.join("\n"));
                data["notes"] = json!(done.notes);
            }
            ("SUCCESS", text, Some(done.id), Some(data))
        }
        Err(e) => {
            tracing::warn!("task {id} failed: {e:#}");
            let data = json!({"error_message": format!("{e:#}")});
            ("FAILURE", format!("{e:#}"), None, Some(data))
        }
    };
    // uploaded temp files are ours to clean up (consume-dir files stay put on failure)
    if payload["delete_source"].as_bool().unwrap_or(false)
        && let Some(src) = payload["source"].as_str()
    {
        let _ = tokio::fs::remove_file(src).await;
    }
    let _ = crate::sql::query("UPDATE tasks SET status = ?, result = ?, related_document = ?, date_done = ?, result_data = ? WHERE id = ?")
                    .bind(status).bind(result).bind(doc).bind(crate::sql::now()).bind(data.map(|d| d.to_string())).bind(id).execute(&st.pool).await;
    if status == "SUCCESS" {
        make_way(st, &payload["overrides"]["replaces"]).await?;
    }
    Ok(true)
}

/// Documents that were merged, split or the like go to the trash once all that was made of them is there. If something of it
/// cannot be taken in they stay.
async fn make_way(st: &AppState, replaces: &Value) -> Result<()> {
    let (Some(batch), Some(of)) = (replaces["batch"].as_str(), replaces["of"].as_i64()) else {
        return Ok(());
    };
    let there: i64 = crate::sql::scalar("SELECT count(*) FROM tasks WHERE status = 'SUCCESS' AND json_extract(payload, '$.overrides.replaces.batch') = ?")
        .bind(batch)
        .fetch_one(&st.pool)
        .await?;
    if there >= of {
        let old: Vec<i64> = replaces["documents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect();
        crate::api::documents::soft_delete(st, &old)
            .await
            .map_err(|e| anyhow!("{e:?}"))?;
    }
    Ok(())
}

/// The next task. Two that work on the same document do not run side by side: the older one could finish last.
async fn claim(st: &AppState) -> Result<Option<(i64, Value, String)>> {
    let r = crate::sql::query("UPDATE tasks SET status = 'STARTED', date_started = ?, attempts = attempts + 1 WHERE id = (SELECT id FROM tasks WHERE status = 'PENDING' AND NOT EXISTS (SELECT 1 FROM tasks r WHERE r.status = 'STARTED' AND r.task_name = 'reprocess_document' AND tasks.task_name = 'reprocess_document' AND json_extract(r.payload, '$.reprocess') = json_extract(tasks.payload, '$.reprocess')) ORDER BY id LIMIT 1) RETURNING id, payload, task_name, owner_id")
        .bind(crate::sql::now()).fetch_optional(&st.pool).await?;
    Ok(r.map(|r| {
        let mut p: Value = serde_json::from_str(r.get::<&str, _>("payload")).unwrap_or(Value::Null);
        p["owner"] = r.get::<Option<i64>, _>("owner_id").into();
        p["task"] = r.get::<i64, _>("id").into();
        (
            r.get("id"),
            p,
            r.get::<Option<String>, _>("task_name").unwrap_or_default(),
        )
    }))
}

// ---- format sniffing -------------------------------------------------------------------------------------------
pub fn sniff_mime(b: &[u8], name: &str) -> Option<&'static str> {
    if b.starts_with(b"%PDF") {
        return Some("application/pdf");
    }
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some("image/png");
    }
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if b.starts_with(b"GIF8") {
        return Some("image/gif");
    }
    if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        return Some("image/tiff");
    }
    if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if b.starts_with(b"BM") {
        return Some("image/bmp");
    }
    let lower = name.to_lowercase();
    if lower.ends_with(".txt") {
        return Some("text/plain");
    }
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        return Some("text/plain");
    }
    if lower.ends_with(".csv") {
        return Some("text/csv");
    }
    None
}

fn ext_for(mime: &str, name: &str) -> String {
    match mime {
        "application/pdf" => ".pdf".into(),
        "image/png" => ".png".into(),
        "image/jpeg" => ".jpg".into(),
        "image/gif" => ".gif".into(),
        "image/tiff" => ".tiff".into(),
        "image/webp" => ".webp".into(),
        "image/bmp" => ".bmp".into(),
        "text/csv" => ".csv".into(),
        _ => Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .map(|e| format!(".{}", e.to_lowercase()))
            .unwrap_or_else(|| ".txt".into()),
    }
}

// ---- extraction -----------------------------------------------------------------------------------------------------
pub struct Extracted {
    pub content: String,
    pub pages: i64,
    pub archive: Option<Vec<u8>>,
    pub thumb: Option<DynamicImage>,
    pub confidence: Option<f32>,
    pub notes: Vec<String>,
    /// Pages that do not fit, and how to cut them.
    pub crops: Vec<(u32, Corners)>,
}

/// The archive version while it is made: a page is put away as soon as it is read, and only its text stays at hand.
struct Archive {
    pdf: pdfgen::Pdf,
    content: String,
    confidence: f32,
    pages: usize,
    thumb: Option<DynamicImage>,
}

impl Archive {
    fn new() -> Self {
        Archive {
            pdf: pdfgen::Pdf::new(),
            content: String::new(),
            confidence: 0.0,
            pages: 0,
            thumb: None,
        }
    }
    fn add(
        &mut self,
        o: ocr::PageOcr,
        img: DynamicImage,
        jpeg: Option<Vec<u8>>,
        size_pt: Option<(f32, f32)>,
    ) -> Result<()> {
        if self.pages == 0 {
            self.thumb = Some(make_thumb(&img));
        }
        self.pages += 1;
        self.content.push_str(&o.text);
        self.content.push('\n');
        self.confidence += o.confidence;
        self.pdf.add(&PdfPage {
            dpi: dpi_for(&img),
            img,
            jpeg,
            words: o.words,
            size_pt,
        })
    }
    /// The file, its text, and how sure Tesseract is of it on average.
    fn finish(self, title: &str) -> Result<(Vec<u8>, String, f32)> {
        let n = self.pages.max(1) as f32;
        Ok((
            self.pdf.finish(title)?,
            self.content.trim().to_string(),
            self.confidence / n,
        ))
    }
}

pub struct Src {
    pub img: DynamicImage,
    pub jpeg: Option<Vec<u8>>,
    pub size_pt: Option<(f32, f32)>,
}

/// A few kilobytes can unpack to an image that fills the memory. This is far beyond any scan (A0 at 300 dpi has
/// 140 million pixels).
const MAX_PIXELS: u64 = 200_000_000;

fn check_pixels(w: u64, h: u64) -> Result<()> {
    if w.saturating_mul(h) > MAX_PIXELS {
        bail!("the image is too large ({w} x {h} pixels)");
    }
    Ok(())
}

fn dpi_for(img: &DynamicImage) -> f32 {
    (img.width().max(img.height()) as f32 / 11.69).max(72.0)
}

fn decode_image(bytes: &[u8]) -> Result<Src> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let is_jpeg = reader.format() == Some(image::ImageFormat::Jpeg);
    let mut dec = reader.into_decoder()?;
    let (w, h) = dec.dimensions();
    check_pixels(w as u64, h as u64)?;
    let orientation = dec
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec)?;
    let untouched = orientation == image::metadata::Orientation::NoTransforms;
    img.apply_orientation(orientation);
    let color_ok = matches!(img.color(), image::ColorType::Rgb8 | image::ColorType::L8);
    Ok(Src {
        jpeg: (is_jpeg && untouched && color_ok).then(|| bytes.to_vec()),
        img,
        size_pt: None,
    })
}

/// The pages of an image file, one by one.
pub fn decode_pages<'a>(
    bytes: &'a [u8],
    mime: &str,
) -> Result<Box<dyn Iterator<Item = Result<Src>> + 'a>> {
    let one = || Box::new(std::iter::once(decode_image(bytes)));
    if mime != "image/tiff" {
        return Ok(one());
    }
    let Ok(pages) = Pages::open(bytes, check_pixels) else {
        return Ok(one());
    };
    Ok(Box::new(pages.enumerate().map(move |(n, p)| match p {
        Ok(img) => Ok(Src {
            img,
            jpeg: None,
            size_pt: None,
        }),
        // the other decoder knows more kinds of pictures, but sees only the first page
        Err(e) if n == 0 => decode_image(bytes).map_err(|_| e),
        Err(e) => Err(e),
    })))
}

/// Clockwise quarter turns a PDF page is shown with (`/Rotate`, which pages inherit).
pub fn pdf_turns(doc: &lopdf::Document, page: lopdf::ObjectId) -> u8 {
    let mut cur = page;
    for _ in 0..16 {
        let Ok(d) = doc.get_dictionary(cur) else {
            break;
        };
        if let Ok(r) = d.get(b"Rotate").and_then(|o| o.as_i64()) {
            return (r.rem_euclid(360) / 90) as u8;
        }
        match d.get(b"Parent").and_then(|p| p.as_reference()) {
            Ok(p) => cur = p,
            Err(_) => break,
        }
    }
    0
}

fn turned(img: &DynamicImage, turns: u8) -> DynamicImage {
    match turns {
        1 => img.rotate90(),
        2 => img.rotate180(),
        3 => img.rotate270(),
        _ => img.clone(),
    }
}

/// Size of the page as it is shown, in points.
pub fn pdf_page_size(doc: &lopdf::Document, page: lopdf::ObjectId) -> Option<(f32, f32)> {
    let (w, h) = pdf_mediabox(doc, page)?;
    Some(if pdf_turns(doc, page) % 2 == 1 {
        (h, w)
    } else {
        (w, h)
    })
}

pub fn pdf_mediabox(doc: &lopdf::Document, page: lopdf::ObjectId) -> Option<(f32, f32)> {
    let mut cur = page;
    for _ in 0..16 {
        let d = doc.get_dictionary(cur).ok()?;
        if let Ok(mb) = d.get(b"MediaBox").and_then(|o| o.as_array()) {
            let v: Vec<f32> = mb
                .iter()
                .filter_map(|o| {
                    o.as_float()
                        .ok()
                        .or_else(|| o.as_i64().ok().map(|i| i as f32))
                })
                .collect();
            if v.len() == 4 {
                return Some(((v[2] - v[0]).abs(), (v[3] - v[1]).abs()));
            }
        }
        cur = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// The scan a page consists of, the way round the page shows it: the image `id`, or else the largest one.
pub fn pdf_page_image(
    doc: &lopdf::Document,
    page: lopdf::ObjectId,
    id: Option<lopdf::ObjectId>,
) -> Result<Src> {
    let mut s = embedded_image(doc, page, id)?;
    let turns = pdf_turns(doc, page);
    if turns != 0 {
        s.img = turned(&s.img, turns);
        s.jpeg = None;
    }
    s.size_pt = pdf_page_size(doc, page);
    Ok(s)
}

fn embedded_image(
    doc: &lopdf::Document,
    page: lopdf::ObjectId,
    id: Option<lopdf::ObjectId>,
) -> Result<Src> {
    let imgs = doc.get_page_images(page)?;
    let best = imgs
        .iter()
        .filter(|i| id.is_none_or(|id| i.id == id))
        .max_by_key(|i| i.width.saturating_mul(i.height))
        .ok_or_else(|| anyhow!("page has no embedded image"))?;
    let filters = best.filters.clone().unwrap_or_default();
    if filters.last().map(String::as_str) == Some("DCTDecode") && filters.len() == 1 {
        return decode_image(best.content);
    }
    let stream = doc.get_object(best.id)?.as_stream()?;
    let side = |n: i64| u32::try_from(n).map_err(|_| anyhow!("invalid image size"));
    let (w, h) = (side(best.width)?, side(best.height)?);
    check_pixels(w as u64, h as u64)?;
    if filters == ["CCITTFaxDecode"] {
        return Ok(Src {
            img: DynamicImage::ImageLuma8(pdfgen::read_fax(doc, stream, w, h)?),
            jpeg: None,
            size_pt: None,
        });
    }
    let raw = stream
        // at most three bytes per pixel are used below, plus one per row for PNG predictors
        .decompressed_content_with_limit((w as usize * 3 + 1) * h as usize + 1024)
        .map_err(|e| anyhow!("unsupported image encoding {filters:?}: {e}"))?;
    if best.bits_per_component.unwrap_or(8) != 8 {
        bail!("unsupported bit depth in scanned PDF page");
    }
    let img = match best.color_space.as_deref() {
        Some("DeviceGray") => image::GrayImage::from_raw(w, h, raw).map(DynamicImage::ImageLuma8),
        Some("DeviceRGB") => image::RgbImage::from_raw(w, h, raw).map(DynamicImage::ImageRgb8),
        other => bail!("unsupported colour space {other:?} in scanned PDF page"),
    }
    .ok_or_else(|| anyhow!("image data does not match its dimensions"))?;
    Ok(Src {
        img,
        jpeg: None,
        size_pt: None,
    })
}

fn make_thumb(img: &DynamicImage) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let tw = 500u32.min(w);
    let th = ((h as f32) * tw as f32 / w as f32).round().max(1.0) as u32;
    DynamicImage::ImageRgb8(image::imageops::resize(
        &img.to_rgb8(),
        tw,
        th.min(1400),
        image::imageops::FilterType::Triangle,
    ))
}

/// A page without anything on it, as is often the last one: all of it has the same colour.
fn is_empty(img: &DynamicImage) -> bool {
    let bytes = img.as_bytes();
    let pixel = img.color().bytes_per_pixel() as usize;
    bytes.len() > pixel && bytes[pixel..] == bytes[..bytes.len() - pixel]
}

/// Whether this is the text of a page, and not just its number, or letters nobody can read because the file does not say
/// which they are.
fn is_text(text: &str) -> bool {
    let (mut good, mut bad) = (0, 0);
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        match c {
            '\u{E000}'..='\u{F8FF}' | '\u{FFFD}' => bad += 1,
            c if c.is_control() => bad += 1,
            _ => good += 1,
        }
    }
    good >= 20 && good > 2 * bad
}

/// Size of a page after recognition: turned upright by a quarter, it turns with its image.
fn turned_size(src: &Src, turns: u8) -> Option<(f32, f32)> {
    src.size_pt
        .map(|(w, h)| if turns % 2 == 1 { (h, w) } else { (w, h) })
}

/// How to cut a page that was just recognised, if it does not fit. `size` is that of the page as recognised, which
/// may be turned; the corners are those of `src`.
fn look_for_paper(
    src: &Src,
    o: &ocr::PageOcr,
    size: (u32, u32),
    eng: Option<&Engine>,
) -> Option<Corners> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let marks: Vec<sheet::Mark> = o
        .words
        .iter()
        .map(|m| sheet::Mark {
            text: &m.text,
            conf: m.conf,
            at: sheet::unturn(((m.x + m.w / 2.0) / w, (m.y + m.h / 2.0) / h), o.turns),
        })
        .collect();
    let c = sheet::propose(&src.img, eng.map(|_| marks.as_slice()))?;
    // large type on a coloured ground is easily missed next to a page full of text: look there alone
    if let Some(e) = eng {
        let rest = sheet::around(&turned(&src.img, o.turns), &sheet::turn(&c, o.turns as i64));
        let words = e.glance(&rest).unwrap_or_default();
        if sheet::has_text(words.iter().map(|w| (w.text.as_str(), w.conf))) {
            return None;
        }
    }
    Some(c)
}

/// The characters that Windows-1252 has from 0x80 on, where Latin-1 has none. Five are not in use.
const WINDOWS_1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// The text in a text file. Mostly it is UTF-8, but the exports of banks and older Windows programs are often in the
/// encoding of Western Europe, and Excel also writes UTF-16.
fn read_text(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks().0.iter().map(|c| unit(*c)).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => return utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => return utf16(rest, u16::from_be_bytes),
        _ => {}
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let (mut good, mut bad) = (0, 0);
    for c in bytes.utf8_chunks() {
        good += c.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += usize::from(!c.invalid().is_empty());
    }
    // a damaged place or two in what is UTF-8 otherwise
    if good >= bad {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    bytes
        .iter()
        .map(|b| match b {
            0x80..=0x9f => WINDOWS_1252[*b as usize - 0x80],
            b => char::from(*b),
        })
        .collect()
}

/// Placeholder thumbnail for documents we cannot rasterise: a page with grey "text lines".
fn placeholder_thumb(text: &str) -> DynamicImage {
    let (w, h) = (500u32, 700u32);
    let mut img = image::RgbImage::from_pixel(w, h, image::Rgb([255, 255, 255]));
    let mut y = 40u32;
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(36) {
        let len = (line.trim().chars().count() as u32 * 6).clamp(20, w - 80);
        for yy in y..(y + 7).min(h) {
            let row = ((yy * w + 40) * 3) as usize;
            let all: &mut [u8] = &mut img;
            for p in all[row..row + len as usize * 3].as_chunks_mut::<3>().0 {
                *p = [185, 190, 198];
            }
        }
        y += 18;
        if y + 10 > h {
            break;
        }
    }
    for x in 0..w {
        img.put_pixel(x, 0, image::Rgb([220, 220, 220]));
        img.put_pixel(x, h - 1, image::Rgb([220, 220, 220]));
    }
    DynamicImage::ImageRgb8(img)
}

/// How many pages of a document are read at the same time: one for each core, as long as there is memory for them.
fn lanes(cfg: &crate::config::Config) -> usize {
    cfg.pages_at_once.unwrap_or_else(|| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        lanes_for(cores / cfg.task_workers, memory() / cfg.task_workers as u64)
    })
}
fn lanes_for(cores: usize, memory: u64) -> usize {
    // the pixels of a page in colour and Tesseract take up to 150 MB; the rest stays free for others
    const PAGE: u64 = 400 << 20;
    cores.min((memory / PAGE) as usize).clamp(1, 4)
}
/// Bytes of memory that can be used now; where that is not known, as many as there could be.
fn memory() -> u64 {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let free = read("/proc/meminfo")
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))
        .and_then(|v| v.trim().trim_end_matches(" kB").parse::<u64>().ok())
        .map_or(u64::MAX, |kb| kb << 10);
    // a container may be allowed less than the computer has; part of that is in use already
    let limit = read("/sys/fs/cgroup/memory.max").trim().parse::<u64>();
    free.min(limit.map_or(u64::MAX, |l| l / 2))
}

/// Do `work` for each of `0..n`, up to `lanes` at a time. The results come in order.
fn side_by_side<T: Send>(lanes: usize, n: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let lane = || {
        let mut done = vec![];
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n {
                return done;
            }
            done.push((i, work(i)));
        }
    };
    let mut all = std::thread::scope(|s| {
        let others: Vec<_> = (1..lanes.min(n)).map(|_| s.spawn(lane)).collect();
        let mut all = lane();
        for t in others {
            all.extend(t.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        all
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

/// What reading a page of a PDF gave. The pixels are gone by then.
#[derive(Default)]
struct PageRead {
    notes: Vec<String>,
    crop: Option<Corners>,
    thumb: Option<DynamicImage>,
    text: Option<ocr::PageOcr>,
    put: Option<Put>,
}
/// What has to be done to the page.
enum Put {
    /// Another one takes its place.
    Instead(Vec<u8>),
    /// The text goes over the picture, which has this size and place.
    Over((u32, u32), crops::Rect),
}

/// `chosen` is what somebody decided for the pages; for the others a cut is looked for.
pub fn extract(
    st: &AppState,
    bytes: &[u8],
    mime: &str,
    name: &str,
    chosen: &Chosen,
) -> Result<Extracted> {
    let known = &chosen.cuts;
    let mut crops = vec![];
    let mode = st.cfg.ocr_mode();
    let mut notes = vec![];
    let eng = if mode == crate::config::OcrMode::Off {
        None
    } else {
        engine(st)
    };
    let shared = eng.as_ref().map(|e| e.side_by_side());
    // the engine for as many pages at the same time
    let engine_for = |n: usize| match n {
        0 | 1 => eng.as_deref(),
        _ => shared.as_ref(),
    };
    let lanes = lanes(&st.cfg);
    // the same trouble with every page is told once
    let tell = |notes: &mut Vec<String>, new: Vec<String>| {
        for n in new {
            if !notes.contains(&n) {
                notes.push(n);
            }
        }
    };
    let read = |eng: Option<&Engine>, img: &DynamicImage, notes: &mut Vec<String>| {
        match eng {
            Some(e) => match e.recognize(img, dpi_for(img) as u32) {
                Ok((o, turns)) => return ocr::PageOcr { turns, ..o },
                Err(err) => notes.push(format!("OCR failed: {err:#}")),
            },
            None if mode != crate::config::OcrMode::Off => {
                notes.push("OCR unavailable (Tesseract missing or language not installed): text not extracted".into());
            }
            None => {}
        }
        ocr::PageOcr::default()
    };
    // the text of a page, and the page as it is stored: upright, and cleaned up if somebody asked for that
    let ocr_page = |eng: Option<&Engine>,
                    s: &Src,
                    page: u32,
                    notes: &mut Vec<String>|
     -> (ocr::PageOcr, DynamicImage, Option<Vec<u8>>) {
        let Some(how) = chosen.looks.get(&page) else {
            let o = read(eng, &s.img, notes);
            return match o.turns {
                0 => (o, s.img.clone(), s.jpeg.clone()),
                t => (o, turned(&s.img, t), None),
            };
        };
        // evenly lit, bad photos are read better, too
        let gray = clean::clean(&s.img, Look::Gray);
        let mut o = read(eng, &gray, notes);
        let long = |i: &DynamicImage| i.width().max(i.height()) as f32;
        let before = long(&gray);
        let img = match how.look {
            Look::Gray => gray,
            l => clean::clean(&s.img, l),
        };
        let img = turned(&img, o.turns);
        // black and white pages are finer than what was read
        let k = long(&img) / before;
        for w in &mut o.words {
            (w.x, w.y, w.w, w.h) = (w.x * k, w.y * k, w.w * k, w.h * k);
        }
        let jpeg = match how.look {
            Look::BlackWhite => None,
            _ => crops::jpeg(&img, 85).ok(),
        };
        (o, img, jpeg)
    };
    match mime {
        "application/pdf" => {
            let mut doc = lopdf::Document::load_mem(bytes).context("reading PDF")?;
            let pages = doc.get_pages();
            if pages.is_empty() && doc.is_encrypted() {
                notes.push("The PDF is protected by a password, so its text cannot be read".into());
            }
            let mut texts = crate::render::page_texts(bytes, &doc, pages.iter());
            let mut glyphs = pdfgen::Glyphs::new(&mut doc);
            let (mut thumb, mut changed, mut sure) = (None, false, vec![]);
            let all: Vec<_> = pages.iter().collect();
            let eng = engine_for(lanes.min(all.len()));
            let read_page = |idx: usize| -> Result<PageRead> {
                use crate::config::OcrMode::*;
                let (num, pid) = all[idx];
                let mut out = PageRead::default();
                let had = !texts[idx].printed.is_empty();
                // each page for itself: a letter may come with scans behind it
                let to_read = match mode {
                    Off => false,
                    Skip => !is_text(&texts[idx].printed),
                    Redo => !is_text(&texts[idx].printed) || crops::only_hidden_text(&doc, *pid),
                    Force => true,
                };
                let to_change = chosen.changes(*num);
                if !to_read && !to_change {
                    if !known.contains_key(num)
                        && crops::is_scan(&doc, *pid)
                        && let Ok(s) = crops::page_picture(&doc, bytes, idx, *pid)
                    {
                        out.crop = sheet::propose(&s.img, None);
                    }
                    return Ok(out);
                }
                // the scan itself where there is one; other pages are drawn, to be read
                let picture = crops::page_picture_at(&doc, bytes, idx, *pid);
                let is_picture = picture.is_ok();
                let found = picture.or_else(|e| match to_read {
                    true => {
                        crops::drawn(&doc, bytes, idx, *pid).map_err(|d| anyhow!("{e:#}; {d:#}"))
                    }
                    false => Err(e),
                });
                let (src, at) = match found {
                    Ok(f) => f,
                    Err(e) => {
                        let what = if to_change { "changed" } else { "OCR'd" };
                        out.notes.push(format!("page {num} not {what}: {e:#}"));
                        return Ok(out);
                    }
                };
                let to_change = to_change && is_picture;
                if !to_change && is_empty(&src.img) {
                    return Ok(out);
                }
                // corners are those of the page as it was sent, so not without its creases
                let look = is_picture && !known.contains_key(num) && !chosen.smooth(*num);
                let paper = |src: &Src, o: &ocr::PageOcr, size| match look {
                    true => look_for_paper(src, o, size, eng),
                    false => None,
                };
                let o = if to_change || (had && matches!(mode, Redo | Force)) {
                    // another picture, or the same without the text it had
                    let src = if to_change {
                        chosen.sheet(*num, src)
                    } else {
                        src
                    };
                    let page = if to_change { *num } else { 0 };
                    let (o, img, jpeg) = ocr_page(eng, &src, page, &mut out.notes);
                    out.crop = paper(&src, &o, (img.width(), img.height()));
                    out.thumb = (idx == 0).then(|| make_thumb(&img));
                    let mut only = pdfgen::Pdf::new();
                    only.add(&PdfPage {
                        dpi: dpi_for(&img),
                        img,
                        jpeg,
                        words: o.words.clone(),
                        size_pt: turned_size(&src, o.turns),
                    })?;
                    out.put = Some(Put::Instead(only.finish(name)?));
                    o
                } else {
                    let o = read(eng, &src.img, &mut out.notes);
                    let (w, h) = (src.img.width(), src.img.height());
                    let size = if o.turns % 2 == 1 { (h, w) } else { (w, h) };
                    out.crop = paper(&src, &o, size);
                    out.thumb = (idx == 0).then(|| make_thumb(&turned(&src.img, o.turns)));
                    out.put = (!o.words.is_empty()).then_some(Put::Over(size, at));
                    o
                };
                out.text = Some(o);
                Ok(out)
            };
            let done = side_by_side(lanes, all.len(), read_page);
            for (idx, ((num, pid), page)) in pages.iter().zip(done).enumerate() {
                let page = page?;
                tell(&mut notes, page.notes);
                crops.extend(page.crop.map(|c| (*num, c)));
                thumb = thumb.or(page.thumb);
                let Some(o) = page.text else { continue };
                changed |= page.put.is_some();
                match page.put {
                    Some(Put::Instead(with)) => crops::replace_page(&mut doc, *pid, &with)?,
                    Some(Put::Over(size, at)) => {
                        crops::lay_over(&mut doc, *pid, &mut glyphs, &o.words, size, at, o.turns)?
                    }
                    None => {}
                }
                if !o.words.is_empty() {
                    sure.push(o.confidence);
                    texts[idx].all = crate::render::with_filled_in(&o.text, &texts[idx].filled_in);
                }
            }
            let content: Vec<String> = texts.into_iter().map(|t| t.all).collect();
            let content = content.join("\n").trim().to_string();
            let first = pages.values().next();
            let thumb = thumb
                .or_else(|| {
                    let first = first.filter(|p| crops::is_scan(&doc, **p))?;
                    Some(make_thumb(&pdf_page_image(&doc, *first, None).ok()?.img))
                })
                .or_else(|| crate::render::render_page(bytes, 0, 500).ok())
                .or_else(|| Some(make_thumb(&pdf_page_image(&doc, *first?, None).ok()?.img)))
                .unwrap_or_else(|| placeholder_thumb(&content));
            let archive = match changed {
                true => {
                    glyphs.finish(&mut doc)?;
                    Some(pdfgen::packed(doc)?)
                }
                false => None,
            };
            Ok(Extracted {
                content,
                pages: pages.len() as i64,
                archive,
                thumb: Some(thumb),
                confidence: (!sure.is_empty())
                    .then(|| sure.iter().sum::<f32>() / sure.len() as f32),
                notes,
                crops,
            })
        }
        m if m.starts_with("image/") => {
            let mut archive = Archive::new();
            let mut n = 0;
            let mut sheets = (1u32..).zip(decode_pages(bytes, m)?);
            loop {
                let taken: Vec<_> = sheets.by_ref().take(lanes).collect();
                if taken.is_empty() {
                    break;
                }
                let mut some = vec![];
                for (page, s) in taken {
                    n = page as i64;
                    match s {
                        Ok(s) => some.push((page, chosen.sheet(page, s))),
                        // one bad page is no reason to refuse the others
                        Err(e) if page > 1 => {
                            notes.push(format!("page {page} could not be read: {e:#}"));
                        }
                        Err(e) => return Err(e),
                    }
                }
                let eng = engine_for(some.len());
                let done = side_by_side(lanes, some.len(), |i| {
                    let (page, s) = &some[i];
                    let mut notes = vec![];
                    let (o, img, jpeg) = ocr_page(eng, s, *page, &mut notes);
                    let crop = (!known.contains_key(page) && !chosen.smooth(*page))
                        .then(|| look_for_paper(s, &o, (img.width(), img.height()), eng))
                        .flatten();
                    (o, img, jpeg, crop, notes)
                });
                for ((page, _), (o, img, jpeg, crop, new)) in some.iter().zip(done) {
                    tell(&mut notes, new);
                    crops.extend(crop.map(|c| (*page, c)));
                    archive.add(o, img, jpeg, None)?;
                }
            }
            let thumb = archive.thumb.take();
            let (archive, content, conf) = archive.finish(name)?;
            Ok(Extracted {
                content,
                pages: n,
                archive: Some(archive),
                thumb,
                confidence: eng.as_ref().map(|_| conf),
                notes,
                crops,
            })
        }
        _ => {
            let text = read_text(bytes);
            Ok(Extracted {
                thumb: Some(placeholder_thumb(&text)),
                content: text,
                pages: 1,
                archive: None,
                confidence: None,
                notes,
                crops,
            })
        }
    }
}

// ---- date detection ----------------------------------------------------------------------------------------------------
/// The month a name stands for, in English and German; Austrian ones ("Jänner", "Feber"), too. The beginning is enough.
fn month_of(name: &str) -> Option<u32> {
    let start: String = name
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ä' { 'a' } else { c })
        .take(3)
        .collect();
    Some(match start.as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" | "mai" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" | "okt" => 10,
        "nov" => 11,
        "dec" | "dez" => 12,
        _ => return None,
    })
}

/// Whether a number is part of a longer one, such as a version or an address in a network.
/// `between` is what stands between its parts.
fn goes_on(mut beside: impl Iterator<Item = char>, between: Option<char>) -> bool {
    let c = beside.next();
    (c == Some('.') || c == between && matches!(c, Some('-' | '/')))
        && beside.next().is_some_and(|c| c.is_ascii_digit())
}

/// The dates in a text, in the order they stand there. Those with only two digits for the year count if there are no others:
/// they are easily taken for something else.
pub fn find_dates(text: &str) -> Vec<chrono::NaiveDate> {
    dates_at(text).into_iter().map(|(_, d)| d).collect()
}

/// The same with where they stand.
fn dates_at(text: &str) -> Vec<(usize, chrono::NaiveDate)> {
    use chrono::{Datelike, NaiveDate};
    use regex::{Captures, Regex};
    static RES: OnceLock<[Regex; 6]> = OnceLock::new();
    let [iso, numbers, day_first, month_first, short, short_name] = RES.get_or_init(|| {
        [
            r"\b(\d{4})([-/])(\d{2})([-/])(\d{2})\b",
            r"\b(\d{1,2})([-./])(\d{1,2})([-./])(\d{4})\b",
            r"(?i)\b(\d{1,2})(?:\.?\s+|[-/])(j[aä]n|feb|m[aä]r|apr|may|mai|jun|jul|aug|sep|o[ck]t|nov|de[cz])[a-zä]*(?:\.?,?\s+|[-/])(\d{4})\b",
            r"(?i)\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2})(?:st|nd|rd|th)?,?\s+(\d{4})\b",
            r"\b(\d{2})([-./])(\d{2})([-./])(\d{2})\b",
            r"(?i)\b(\d{1,2})(?:\s+|[-/])(j[aä]n|feb|m[aä]r|apr|may|mai|jun|jul|aug|sep|o[ck]t|nov|de[cz])[a-zä]*(?:\s+|[-/])(\d{2})\b",
        ]
        .map(|r| Regex::new(r).unwrap())
    });
    let latest = chrono::Utc::now().date_naive() + chrono::Duration::days(366);
    // where they stand, and what they say
    let look =
        |re: &Regex, read: &dyn Fn(&Captures) -> Option<NaiveDate>| -> Vec<(usize, NaiveDate)> {
            re.captures_iter(text)
                .filter_map(|c| {
                    let at = c.get(0)?;
                    let between = at.as_str().chars().find(|c| !c.is_ascii_digit());
                    if goes_on(text[..at.start()].chars().rev(), between)
                        || goes_on(text[at.end()..].chars(), between)
                    {
                        return None;
                    }
                    let d = read(&c).filter(|d| d.year() >= 1970 && *d <= latest)?;
                    Some((at.start(), d))
                })
                .collect()
        };
    let n = |c: &Captures, i: usize| c[i].parse::<u32>().unwrap_or(0);
    let day = |y: u32, m: u32, d: u32| NaiveDate::from_ymd_opt(y as i32, m, d);
    // the same between all parts; the day comes first, unless that cannot be
    let parts = |c: &Captures, y: u32| {
        let (a, b) = (n(c, 1), n(c, 3));
        let turned = b > 12 && a <= 12 && &c[2] != ".";
        let (d, m) = if turned { (b, a) } else { (a, b) };
        (c[2] == c[4]).then(|| day(y, m, d))?
    };
    let century = |y: u32| {
        let late = (2000 + y) as i32 > latest.year();
        if late { 1900 + y } else { 2000 + y }
    };
    let mut found = look(iso, &|c| {
        (c[2] == c[4]).then(|| day(n(c, 1), n(c, 3), n(c, 5)))?
    });
    found.extend(look(numbers, &|c| parts(c, n(c, 5))));
    found.extend(look(day_first, &|c| {
        day(n(c, 3), month_of(&c[2])?, n(c, 1))
    }));
    found.extend(look(month_first, &|c| {
        day(n(c, 3), month_of(&c[1])?, n(c, 2))
    }));
    if found.is_empty() {
        found = look(short, &|c| parts(c, century(n(c, 5))));
        found.extend(look(short_name, &|c| {
            day(century(n(c, 3)), month_of(&c[2])?, n(c, 1))
        }));
    }
    found.sort_by_key(|(at, _)| *at);
    found
}

/// What is written in front of a date says what it is.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Said {
    /// Somebody was born then.
    Born,
    /// Something else happens then, such as a payment or a delivery.
    Other,
    Nothing,
    /// The date of the document.
    Date,
}

fn said(before: &str) -> Said {
    static RES: OnceLock<[regex::Regex; 3]> = OnceLock::new();
    let [born, other, date] = RES.get_or_init(|| {
        [
            r"\b(geb|geboren|geburtsdatum|geburtstag|born|birth|birthday|dob)\b",
            r"\b(bis|until|till|due|fällig|fälligkeit|fälligkeitsdatum|zahlbar|zahlungsziel|gültig|valid|expires|expiry|ab|seit|since|zeitraum|period|lieferdatum|liefertermin|leistungsdatum|lieferung|delivery|delivered|termin|appointment|beginn|start|ende|end|kündigung|bestelldatum|bestellt|ordered|order|eintritt|vertrag vom|bescheid vom|schreiben vom|ihr schreiben|letter of)\b",
            r"\b(datum|date|dated|rechnungsdatum|belegdatum|ausstellungsdatum|briefdatum|druckdatum|ausgestellt|issued|invoice date|date of issue|kontoauszug vom|rechnung vom|am|den)\b",
        ]
        .map(|r| regex::Regex::new(&format!("(?i){r}")).unwrap())
    });
    // the last word counts: "Datum" may be the head of the column beside it
    let last = |r: &regex::Regex| r.find_iter(before).last().map(|m| m.end());
    let (o, d) = (last(other), last(date));
    if born.is_match(before) {
        Said::Born
    } else if o.is_some() && o >= d {
        Said::Other
    } else if d.is_some() {
        Said::Date
    } else {
        Said::Nothing
    }
}

/// The date of a document from its text: the first that is called so, or else the first one there. Not one that is still to
/// come, as those are when something is due, and not a birthday.
pub fn date_of(text: &str) -> Option<chrono::NaiveDate> {
    // the server's clock says UTC, and in the east tomorrow has begun
    let tomorrow = chrono::Utc::now().date_naive() + chrono::Duration::days(1);
    let mut best: Option<(Said, chrono::NaiveDate)> = None;
    let mut end = 0;
    for (at, d) in dates_at(text) {
        // what is said on the same line, or on the one above if the date has its own, and not about the date before
        // two of them may stand together: "01.02.2024-29.02.2024"
        let mut lines = text.get(end..at).unwrap_or("").rsplit('\n');
        let same = lines.next().unwrap_or("").trim();
        let before = if same.is_empty() {
            lines.next().unwrap_or("")
        } else {
            same
        };
        let from = before.char_indices().rev().nth(39).map_or(0, |(i, _)| i);
        let what = said(&before[from..]);
        end = at + text[at..].find(char::is_whitespace).unwrap_or(0);
        if d <= tomorrow && what != Said::Born && best.is_none_or(|(b, _)| what > b) {
            best = Some((what, d));
        }
    }
    best.map(|(_, d)| d)
}

// ---- consume --------------------------------------------------------------------------------------------------------------------
async fn consume(st: &AppState, payload: &Value) -> Result<Done> {
    let source = PathBuf::from(
        payload["source"]
            .as_str()
            .ok_or_else(|| anyhow!("task has no source"))?,
    );
    let name = payload["name"].as_str().unwrap_or("document").to_string();
    let ov = payload["overrides"].clone();
    let bytes = tokio::fs::read(&source)
        .await
        .with_context(|| format!("reading {}", source.display()))?;
    if bytes.is_empty() {
        bail!("{name}: file is empty");
    }
    let checksum = crate::enc::hex(Sha256::digest(&bytes));
    let mime = sniff_mime(&bytes, &name).ok_or_else(|| {
        anyhow!("{name}: Unsupported mime type for this file (no converter installed)")
    })?;
    let bytes = axum::body::Bytes::from(bytes);
    let (st2, b2, n2) = (st.clone(), bytes.clone(), name.clone());
    let ex = tokio::task::spawn_blocking(move || extract(&st2, &b2, mime, &n2, &Chosen::default()))
        .await??;
    let notes = ex.notes.clone();
    let id = store_document(st, bytes, &checksum, mime, &name, ex, &ov, payload).await?;
    remove_source(st, payload).await?;
    Ok(Done {
        id,
        text: taken_in(id),
        notes,
    })
}

fn taken_in(id: i64) -> String {
    format!("Success. New document id {id} created")
}

/// The file a document was made from is no longer needed, if it was an upload or lay in the watched folder.
async fn remove_source(st: &AppState, payload: &Value) -> Result<()> {
    let Some(source) = payload["source"].as_str().map(Path::new) else {
        return Ok(());
    };
    if payload["delete_source"].as_bool().unwrap_or(false)
        || st.cfg.consumption_dir.as_path() != Path::new("")
            && source.starts_with(&st.cfg.consumption_dir)
    {
        // The last commits may still be in memory only. This puts them on the disk, as the files are
        // already: from here on the source is not needed even if the power fails.
        crate::sql::query("PRAGMA wal_checkpoint(PASSIVE)")
            .fetch_optional(&st.pool)
            .await?;
        let _ = tokio::fs::remove_file(source).await;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn store_document(
    st: &AppState,
    bytes: axum::body::Bytes,
    checksum: &str,
    mime: &str,
    name: &str,
    mut ex: Extracted,
    ov: &Value,
    payload: &Value,
) -> Result<i64> {
    let owner = payload["owner"].as_i64();
    let source = payload["source"].as_str();
    let known = ov["correspondent"].as_i64();
    let mut a = crate::filing::assign(st, &ex.content, known).await?;
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .to_string();
    let title: String = ov["title"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&stem)
        .chars()
        .take(128)
        .collect();
    let created = ov["created"]
        .as_str()
        .map(|s| s.chars().take(10).collect::<String>())
        .filter(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok())
        .or_else(|| date_of(&ex.content).map(|d| d.to_string()))
        .unwrap_or_else(|| chrono::Utc::now().date_naive().to_string());
    for (k, slot) in [
        ("correspondent", &mut a.correspondent),
        ("document_type", &mut a.document_type),
        ("storage_path", &mut a.storage_path),
    ] {
        if let Some(v) = ov.get(k).and_then(|v| v.as_i64()) {
            *slot = Some(v);
        }
    }
    if let Some(t) = ov["tags"].as_array() {
        // explicit tags replace the matched ones; inbox tags are still added (as paperless-ngx does)
        let inbox: Vec<i64> =
            crate::sql::scalar::<i64>("SELECT id FROM tags WHERE is_inbox_tag = 1")
                .fetch_all(&st.pool)
                .await?;
        a.tags = t.iter().filter_map(|x| x.as_i64()).chain(inbox).collect();
        a.tags.sort_unstable();
        a.tags.dedup();
    }
    if let Some(src) = source
        && st.cfg.consumer_subdirs_as_tags()
        && let Ok(rel) = Path::new(src).strip_prefix(&st.cfg.consumption_dir)
    {
        let comps: Vec<_> = rel
            .parent()
            .map(|p| {
                p.components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        for c in comps {
            let id: i64 =
                match crate::sql::scalar("SELECT id FROM tags WHERE name = ? COLLATE NOCASE")
                    .bind(&c)
                    .fetch_optional(&st.pool)
                    .await?
                {
                    Some(i) => i,
                    None => crate::sql::query("INSERT INTO tags (name, owner_id) VALUES (?, ?)")
                        .bind(&c)
                        .bind(owner)
                        .execute(&st.pool)
                        .await?
                        .last_insert_rowid(),
                };
            a.tags.push(id);
        }
    }
    let now = crate::sql::now();
    let has_archive = ex.archive.is_some();
    let archive_checksum = ex
        .archive
        .as_ref()
        .map(|a| crate::enc::hex(Sha256::digest(a)));
    let mut tx = st.pool.begin().await?;
    let asn = ov["archive_serial_number"].as_i64();
    let id = crate::sql::query("INSERT INTO documents (title, content, mime_type, checksum, archive_checksum, created, modified, added, filename, original_filename, archive_serial_number, correspondent_id, document_type_id, storage_path_id, owner_id, page_count, ocr_confidence) VALUES (?,?,?,?,?,?,?,?, '', ?,?,?,?,?,?,?,?)")
        .bind(&title).bind(&ex.content).bind(mime).bind(checksum).bind(&archive_checksum).bind(&created).bind(&now).bind(&now).bind(name)
        .bind(asn).bind(a.correspondent).bind(a.document_type).bind(a.storage_path).bind(owner).bind((ex.pages > 0).then_some(ex.pages)).bind(ex.confidence)
        .execute(&mut *tx).await.map_err(|e| anyhow!("could not store document (duplicate archive serial number?): {e}"))?.last_insert_rowid();
    for t in &a.tags {
        crate::sql::query("INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?,?)")
            .bind(id)
            .bind(t)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(cf) = ov.get("custom_fields") {
        let pairs: Vec<(i64, Value)> = match cf {
            Value::Array(l) => l
                .iter()
                .filter_map(|x| x.as_i64().map(|i| (i, Value::Null)))
                .collect(),
            Value::Object(o) => o
                .iter()
                .filter_map(|(k, v)| k.parse::<i64>().ok().map(|i| (i, v.clone())))
                .collect(),
            _ => vec![],
        };
        for (f, v) in pairs {
            crate::sql::query("INSERT OR IGNORE INTO custom_field_instances (document_id, field_id, value) VALUES (?,?,?)").bind(id).bind(f).bind(serde_json::to_string(&v)?).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    crops::suggest(&st.pool, id, &ex.crops).await?;
    // write files, then record names; undo on failure
    let ext = ext_for(mime, name);
    let write = async {
        let _names = crate::files::names().await;
        let (orig_name, arch_name) = crate::files::initial_names(st, id, &ext, has_archive).await?;
        let (op, ap) = (
            st.cfg.originals_dir().join(&orig_name),
            arch_name.as_ref().map(|a| st.cfg.archive_dir().join(a)),
        );
        if let Some(p) = op.parent() {
            tokio::fs::create_dir_all(p).await?;
        }
        crate::files::replace(op, bytes).await?;
        if let (Some(p), Some(data)) = (&ap, ex.archive.take()) {
            if let Some(d) = p.parent() {
                tokio::fs::create_dir_all(d).await?;
            }
            crate::files::replace(p.clone(), data).await?;
        }
        if let Some(t) = &ex.thumb {
            tokio::fs::create_dir_all(st.cfg.thumbs_dir()).await?;
            let tp = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
            crate::files::replace(tp, thumbs::file(t)?).await?;
        }
        // From here on the document is there. The task learns it with it: after a crash it is not taken in once more.
        let mut tx = st.pool.begin().await?;
        crate::sql::query("UPDATE documents SET filename = ?, archive_filename = ? WHERE id = ?")
            .bind(&orig_name)
            .bind(&arch_name)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        crate::sql::query("UPDATE tasks SET related_document = ? WHERE id = ?")
            .bind(id)
            .bind(payload["task"].as_i64())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        crate::search::reindex_document(&st.pool, id).await?;
        anyhow::Ok(())
    };
    if let Err(e) = write.await {
        let _ = crate::files::purge_document(st, id).await;
        return Err(e);
    }
    for n in &ex.notes {
        tracing::info!("document {id}: {n}");
    }
    Ok(id)
}

async fn reprocess(st: &AppState, payload: &Value) -> Result<Done> {
    let id = payload["reprocess"]
        .as_i64()
        .ok_or_else(|| anyhow!("no document"))?;
    let r = crate::sql::query(
        "SELECT filename, mime_type, original_filename FROM documents WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&st.pool)
    .await?
    .ok_or_else(|| anyhow!("document {id} not found"))?;
    let path = st.cfg.originals_dir().join(r.get::<String, _>("filename"));
    let bytes = tokio::fs::read(&path).await?;
    let mime: String = r.get("mime_type");
    let name: String = r
        .get::<Option<String>, _>("original_filename")
        .unwrap_or_default();
    let chosen = Chosen::of(&st.pool, id).await?;
    let bytes = axum::body::Bytes::from(bytes);
    let (st2, b2, n2, m2) = (st.clone(), bytes.clone(), name.clone(), mime.clone());
    let mut ex =
        tokio::task::spawn_blocking(move || extract(&st2, &b2, &m2, &n2, &chosen)).await??;
    crops::suggest(&st.pool, id, &ex.crops).await?;
    // Reading can take minutes: the document may have been renamed or deleted meanwhile.
    let names = crate::files::names().await;
    let old: Option<String> =
        crate::sql::scalar("SELECT archive_filename FROM documents WHERE id = ?")
            .bind(id)
            .fetch_optional(&st.pool)
            .await?
            .ok_or_else(|| anyhow!("document {id} was deleted meanwhile"))?;
    // Or its pages were turned or taken out: what was read is of no use then.
    let path: String = crate::sql::scalar("SELECT filename FROM documents WHERE id = ?")
        .bind(id)
        .fetch_one(&st.pool)
        .await?;
    if tokio::fs::read(st.cfg.originals_dir().join(path)).await? != bytes {
        drop(names);
        enqueue_again(
            st,
            id,
            payload["owner"].as_i64(),
            json!({"reprocess": id, "recrop": payload["recrop"]}),
        )
        .await?;
        return Ok(Done {
            id,
            text: format!("Document {id} was changed meanwhile and is read again"),
            notes: vec![],
        });
    }
    // The files come first and `modified` last: whoever sees the new time, like a phone that keeps
    // copies, must get the new files.
    let mut archive = old.clone();
    let sum = |b: &[u8]| crate::enc::hex(Sha256::digest(b));
    let archive_sum = ex.archive.as_deref().map(sum);
    if let Some(data) = ex.archive.take() {
        let an = match old.clone() {
            Some(a) => a,
            None => {
                let (_, a) = crate::files::initial_names(st, id, ".pdf", true).await?;
                a.unwrap()
            }
        };
        let ap = st.cfg.archive_dir().join(&an);
        if let Some(d) = ap.parent() {
            tokio::fs::create_dir_all(d).await?;
        }
        crate::files::replace(ap, data).await?;
        archive = Some(an);
    } else if payload["recrop"] == true {
        // the last change was undone: the original is all there is again
        archive = None;
    }
    if let Some(t) = &ex.thumb {
        tokio::fs::create_dir_all(st.cfg.thumbs_dir()).await?;
        let file = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
        crate::files::replace(file, thumbs::file(t)?).await?;
    }
    crate::sql::query("UPDATE documents SET content = ?, page_count = ?, ocr_confidence = ?, checksum = ?, archive_filename = ?, archive_checksum = CASE WHEN ? IS NULL THEN NULL ELSE coalesce(?, archive_checksum) END, modified = ? WHERE id = ?")
        .bind(&ex.content).bind((ex.pages > 0).then_some(ex.pages)).bind(ex.confidence).bind(sum(&bytes)).bind(&archive).bind(&archive).bind(archive_sum)
        .bind(crate::sql::now()).bind(id).execute(&st.pool).await?;
    if archive.is_none()
        && let Some(a) = old
    {
        let _ = tokio::fs::remove_file(st.cfg.archive_dir().join(a)).await;
    }
    drop(names);
    crate::search::reindex_document(&st.pool, id).await?;
    Ok(Done {
        id,
        text: format!("Success. Document {id} reprocessed"),
        notes: ex.notes,
    })
}

// ---- consume directory watcher ----------------------------------------------------------------------------------------------------------
fn glob_match(pat: &str, s: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    fn go(p: &[char], t: &[char]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some(('*', rest)) => (0..=t.len()).any(|i| go(rest, &t[i..])),
            Some((c, rest)) => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    go(&p, &t)
}

fn ignored(st: &AppState, rel: &Path) -> bool {
    let s = rel.to_string_lossy();
    let base = rel
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    st.cfg
        .consumer_ignore
        .iter()
        .any(|pat| glob_match(pat, &s) || glob_match(pat, &base))
}

fn scan(dir: &Path, recursive: bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if recursive {
                scan(&p, true, out);
            }
        } else {
            out.push(p);
        }
    }
}

async fn consume_watcher(st: AppState) {
    if let Err(e) = std::fs::create_dir_all(&st.cfg.consumption_dir) {
        let dir = st.cfg.consumption_dir.display();
        tracing::warn!("nothing is taken in from {dir}: {e}");
        return;
    }
    let mut seen: std::collections::HashMap<PathBuf, (u64, std::time::SystemTime)> =
        Default::default();
    let mut failed: HashSet<(PathBuf, std::time::SystemTime)> = HashSet::new();
    loop {
        let mut files = vec![];
        scan(
            &st.cfg.consumption_dir,
            st.cfg.consumer_recursive(),
            &mut files,
        );
        // what is gone may come again, with the same time: whoever copies a file often keeps it
        failed.retain(|(p, _)| p.exists());
        let mut present: HashSet<PathBuf> = HashSet::new();
        for p in files {
            let Ok(meta) = std::fs::metadata(&p) else {
                continue;
            };
            let Ok(mtime) = meta.modified() else { continue };
            let rel = p
                .strip_prefix(&st.cfg.consumption_dir)
                .unwrap_or(&p)
                .to_path_buf();
            if ignored(&st, &rel) || failed.contains(&(p.clone(), mtime)) {
                continue;
            }
            present.insert(p.clone());
            let cur = (meta.len(), mtime);
            let stable = seen.get(&p) == Some(&cur);
            seen.insert(p.clone(), cur);
            if !stable || meta.len() == 0 {
                continue;
            } // wait until size/mtime unchanged across two polls
            let active: i64 = crate::sql::scalar("SELECT count(*) FROM tasks WHERE source_path = ? AND status IN ('PENDING','STARTED')").bind(p.display().to_string()).fetch_one(&st.pool).await.unwrap_or(1);
            if active > 0 {
                continue;
            }
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            match enqueue_file(&st, &p, &name, None, json!({}), false, "folder_consume").await {
                Ok(_) => {
                    failed.insert((p.clone(), mtime));
                } // never re-enqueue the same version of a file
                Err(e) => tracing::warn!("could not enqueue {}: {e:#}", p.display()),
            }
        }
        seen.retain(|k, _| present.contains(k));
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_computers_read_one_page_at_a_time() {
        const GB: u64 = 1 << 30;
        assert_eq!(lanes_for(4, 8 * GB), 4);
        assert_eq!(lanes_for(16, 64 * GB), 4);
        assert_eq!(lanes_for(4, GB), 2);
        assert_eq!(lanes_for(4, GB / 4), 1);
        assert_eq!(lanes_for(0, u64::MAX), 1);
    }

    #[test]
    fn side_by_side_keeps_the_order() {
        let most = AtomicUsize::new(0);
        let now = AtomicUsize::new(0);
        let slow = |i: usize| {
            most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(if i == 0 { 60 } else { 10 }));
            now.fetch_sub(1, Ordering::SeqCst);
            i * 2
        };
        assert_eq!(
            side_by_side(3, 9, slow),
            (0..9).map(|i| i * 2).collect::<Vec<_>>()
        );
        assert!((2..=3).contains(&most.load(Ordering::SeqCst)));
        assert_eq!(side_by_side(4, 0, slow), Vec::<usize>::new());
        assert_eq!(side_by_side(1, 2, slow), [0, 2]);
    }

    #[test]
    fn empty_pages_are_told_from_others() {
        let mut img = image::RgbImage::from_pixel(300, 200, image::Rgb([250, 248, 240]));
        assert!(is_empty(&DynamicImage::ImageRgb8(img.clone())));
        img.put_pixel(299, 199, image::Rgb([250, 248, 241]));
        assert!(!is_empty(&DynamicImage::ImageRgb8(img)));
        assert!(is_empty(&DynamicImage::new_luma8(3, 3)));
    }

    #[test]
    fn dates() {
        let d =
            find_dates("Invoice date 15.03.2024, due 2024-04-01 and March 20, 2024; 31 Dez 2023");
        let s: Vec<String> = d.iter().map(|x| x.to_string()).collect();
        assert!(
            s.contains(&"2024-03-15".into())
                && s.contains(&"2024-04-01".into())
                && s.contains(&"2024-03-20".into())
                && s.contains(&"2023-12-31".into()),
            "{s:?}"
        );
        assert!(find_dates("on 99.99.2024 and 01.01.1900").is_empty());
        let dates =
            |t: &str| -> Vec<String> { find_dates(t).iter().map(|d| d.to_string()).collect() };
        assert_eq!(dates("Wien, am 3. März 2024"), ["2024-03-03"]);
        assert_eq!(
            dates("5. Jänner 2025, 28. Feber 2025, 1. Mai 2025, 31. JÄNNER 2024"),
            ["2025-01-05", "2025-02-28", "2025-05-01", "2024-01-31"]
        );
        // two digits for the year: only where there is nothing better, and not as a part of another number
        assert_eq!(dates("Datum 07.03.25, Seite 1"), ["2025-03-07"]);
        assert_eq!(dates("geboren 24.12.85"), ["1985-12-24"]);
        assert_eq!(dates("07.03.25 und 09.03.2025"), ["2025-03-09"]);
        // as on receipts
        assert_eq!(dates("DATE 23-06-2018 12:01"), ["2018-06-23"]);
        assert_eq!(dates("15-07-18 / 03/04/18"), ["2018-07-15", "2018-04-03"]);
        assert_eq!(
            dates("05-JAN-2017, 14/JUN/2017"),
            ["2017-01-05", "2017-06-14"]
        );
        assert_eq!(dates("15 JUN 18"), ["2018-06-15"]);
        assert_eq!(
            dates("2016/05/01, 12/31/2016"),
            ["2016-05-01", "2016-12-31"]
        );
        assert!(dates("Tel 03-12-11-10, 1/2-2018, 11-22-33-44, 34-56-78").is_empty());
        assert_eq!(dates("01.02.2024-05.02.2024").len(), 2);
        assert!(dates("Router 10.11.12.13, Version 2.10.11.12, Tel. 01.02.03.04.05").is_empty());
    }
    #[test]
    fn a_document_is_not_from_the_future() {
        let day =
            |n: i64| (chrono::Utc::now().date_naive() + chrono::Duration::days(n)).to_string();
        let text = format!("zahlbar bis {}, Rechnung vom {}", day(14), day(-2));
        assert_eq!(date_of(&text).map(|d| d.to_string()), Some(day(-2)));
        assert_eq!(date_of(&format!("zahlbar bis {}", day(14))), None);
        // it is still offered, for a field that says when something is due
        assert_eq!(find_dates(&text).len(), 2);
        for (text, date) in [
            (
                "Kunde geb. 24.12.1985\nWien, am 3. März 2024",
                Some("2024-03-03"),
            ),
            ("Patient, born 1985-12-24", None),
            (
                "Bestellt 01.02.2024\nRechnungsdatum: 05.02.2024",
                Some("2024-02-05"),
            ),
            (
                "Zeitraum 01.01.2024 - 31.01.2024\nDatum\n02.02.2024",
                Some("2024-02-02"),
            ),
            (
                "Ihr Schreiben vom 01.02.2024\nLinz, 09.02.2024",
                Some("2024-02-09"),
            ),
            (
                "Datum 01.02.2024 zahlbar bis 15.02.2024",
                Some("2024-02-01"),
            ),
            (
                "Zeitraum 01.02.2024-29.02.2024 Rechnung vom 05.03.2024",
                Some("2024-03-05"),
            ),
            ("fällig 15.02.2024", Some("2024-02-15")),
            ("Zahl 7\n03.02.2024\n04.02.2024", Some("2024-02-03")),
        ] {
            assert_eq!(
                date_of(text).map(|d| d.to_string()).as_deref(),
                date,
                "{text}"
            );
        }
    }
    #[test]
    fn texts_are_read_in_the_encoding_they_have() {
        assert_eq!(read_text("Grüße, 5 €".as_bytes()), "Grüße, 5 €");
        assert_eq!(read_text("\u{feff}Datum;Betrag".as_bytes()), "Datum;Betrag");
        assert_eq!(
            read_text(b"Gr\xfc\xdfe \x84M\xfcnchen\x93, 5 \x80"),
            "Grüße „München“, 5 €"
        );
        for (start, unit) in [
            ([0xff, 0xfe], u16::to_le_bytes as fn(u16) -> [u8; 2]),
            ([0xfe, 0xff], u16::to_be_bytes),
        ] {
            let mut b = start.to_vec();
            b.extend("Übergabe €".encode_utf16().flat_map(unit));
            assert_eq!(read_text(&b), "Übergabe €");
        }
        // damaged, but still UTF-8
        assert_eq!(read_text(b"\xc3\xbc \xc3\xb6 \xff"), "ü ö \u{fffd}");
        assert_eq!(read_text(b""), "");
    }
    #[test]
    fn sniff() {
        assert_eq!(sniff_mime(b"%PDF-1.7", "x"), Some("application/pdf"));
        assert_eq!(sniff_mime(b"hello", "notes.md"), Some("text/plain"));
        assert_eq!(sniff_mime(b"\x00\x01", "x.bin"), None);
    }
    #[test]
    fn huge_images_are_refused_before_they_are_unpacked() {
        // a BMP header that announces 60000 x 60000 pixels
        let mut b = b"BM".to_vec();
        for v in [
            54u32 + 3,
            0,
            54,
            40,
            60_000,
            60_000,
            1 | 24 << 16,
            0,
            0,
            0,
            0,
            0,
            0,
        ] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0; 3]);
        let err = decode_image(&b).err().unwrap().to_string();
        assert!(err.contains("too large"), "{err}");
    }
    #[test]
    fn globs() {
        assert!(glob_match("._*", "._foo"));
        assert!(glob_match("@eaDir/*", "@eaDir/x"));
        assert!(!glob_match("Thumbs.db", "a.pdf"));
    }
    /// A scan is read the way round its page is shown, also when the rotation is inherited.
    #[test]
    fn scans_follow_the_page_rotation() {
        let mut img = image::RgbImage::from_pixel(40, 20, image::Rgb([255, 255, 255]));
        img.put_pixel(0, 0, image::Rgb([0, 0, 0]));
        let page = PdfPage {
            img: DynamicImage::ImageRgb8(img),
            jpeg: None,
            words: vec![],
            size_pt: Some((400.0, 200.0)),
            dpi: 72.0,
        };
        let pdf = pdfgen::build(&[page], "t").unwrap();
        let mut doc = lopdf::Document::load_mem(&pdf).unwrap();
        let id = doc.get_pages()[&1];
        let s = pdf_page_image(&doc, id, None).unwrap();
        assert_eq!((s.img.width(), s.size_pt), (40, Some((400.0, 200.0))));
        let parent = doc.get_dictionary(id).unwrap().get(b"Parent").unwrap();
        let parent = parent.as_reference().unwrap();
        doc.get_dictionary_mut(parent).unwrap().set("Rotate", 90);
        let s = pdf_page_image(&doc, id, None).unwrap();
        assert_eq!((s.img.width(), s.size_pt), (20, Some((200.0, 400.0))));
        // clockwise: the top left corner is now at the top right
        assert_eq!(s.img.to_rgb8().get_pixel(19, 0).0, [0, 0, 0]);
    }
}
