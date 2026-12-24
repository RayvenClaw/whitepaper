//! Backup files: everything the phone has, in one `tar.zst`, encrypted (age) with a passphrase.
//!
//! Inside is a paperless-ngx export (`manifest.json` and the files), which `whitepaper import` reads,
//! plus what only the app needs: `library.jsonl` (one document per line), the unsent uploads, and
//! `phone.json` with the checksum of every file, written last.
use crate::{
    store::{self, About, KINDS, Store, set_meta},
    util,
};
use age::secrecy::SecretString;
use anyhow::{Context, Result, anyhow, bail};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const FORMAT: u32 = 1;
const PREFIX: &str = "whitepaper-phone-";
const MAGIC: &[u8] = b"age-encryption.org/";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub documents: usize,
    /// Documents whose file was not on the phone: only their details and text are in the backup.
    pub without_file: usize,
    pub uploads: usize,
    /// Size of the backup file; not known while it is being written.
    #[serde(default)]
    pub size: u64,
}

#[derive(Serialize, Deserialize)]
struct Phone {
    format: u32,
    app: String,
    created: String,
    server: Option<String>,
    user: Option<String>,
    summary: Summary,
    uploads: Vec<QueuedFile>,
    entities: BTreeMap<String, Vec<Value>>,
    /// Path in the archive → SHA-256.
    files: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize)]
struct QueuedFile {
    path: String,
    name: String,
    mime: String,
    sha256: String,
    title: Option<String>,
    // `tags` alone in the first version's files
    #[serde(flatten)]
    about: About,
    queued: String,
}
#[derive(Serialize, Deserialize)]
struct Record {
    server: Value,
    content: String,
    content_rev: Option<String>,
    keep: bool,
    files: BTreeMap<String, RecordFile>,
}
#[derive(Serialize, Deserialize)]
struct RecordFile {
    path: String,
    etag: Option<String>,
    rev: String,
}

pub fn file_name(encrypted: bool) -> String {
    let t = jiff::Zoned::now().strftime("%Y-%m-%d-%H%M%S");
    format!("{PREFIX}{t}.tar.zst{}", if encrypted { ".age" } else { "" })
}

struct Counting<W> {
    inner: W,
    n: u64,
}
impl<W: Write> Write for Counting<W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let k = self.inner.write(b)?;
        self.n += k as u64;
        Ok(k)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

enum Sink<W: Write> {
    Plain(W),
    Age(age::stream::StreamWriter<W>),
}
impl<W: Write> Write for Sink<W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Sink::Plain(w) => w.write(b),
            Sink::Age(w) => w.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Sink::Plain(w) => w.flush(),
            Sink::Age(w) => w.flush(),
        }
    }
}

struct HashRead<R> {
    inner: R,
    sha: Sha256,
}
impl<R: Read> Read for HashRead<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(b)?;
        self.sha.update(&b[..n]);
        Ok(n)
    }
}

struct Archive<'a, W: Write> {
    tar: tar::Builder<zstd::stream::write::Encoder<'static, Sink<W>>>,
    files: BTreeMap<String, String>,
    cancel: &'a AtomicBool,
}
impl<W: Write> Archive<'_, W> {
    fn add(&mut self, path: &Path, name: &str) -> Result<String> {
        if self.cancel.load(Ordering::Relaxed) {
            bail!("the backup was stopped");
        }
        let f = File::open(path).with_context(|| format!("reading {name}"))?;
        let size = f.metadata()?.len();
        let mut r = HashRead {
            inner: BufReader::with_capacity(256 * 1024, f),
            sha: Sha256::new(),
        };
        let mut h = tar::Header::new_gnu();
        h.set_size(size);
        h.set_mode(0o600);
        self.tar.append_data(&mut h, name, &mut r)?;
        let sum = util::hex(r.sha.finalize());
        self.files.insert(name.to_string(), sum.clone());
        Ok(sum)
    }
}

/// Write a backup of `store` to `out`. `report(done, total)` counts documents.
pub fn write<W: Write>(
    store: &mut Store,
    out: W,
    passphrase: Option<&str>,
    cancel: &AtomicBool,
    report: &dyn Fn(usize, usize),
) -> Result<(Summary, W)> {
    let staging = store.dir.join("staging");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let res = write_inner(store, out, passphrase, cancel, report, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    res
}

fn write_inner<W: Write>(
    store: &mut Store,
    out: W,
    passphrase: Option<&str>,
    cancel: &AtomicBool,
    report: &dyn Fn(usize, usize),
    staging: &Path,
) -> Result<(Summary, W)> {
    let counting = Counting {
        inner: BufWriter::with_capacity(256 * 1024, out),
        n: 0,
    };
    let sink = match passphrase.filter(|p| !p.is_empty()) {
        Some(p) => Sink::Age(
            age::Encryptor::with_user_passphrase(SecretString::from(p.to_string()))
                .wrap_output(counting)?,
        ),
        None => Sink::Plain(counting),
    };
    let mut ar = Archive {
        tar: tar::Builder::new(zstd::stream::write::Encoder::new(sink, 3)?),
        files: BTreeMap::new(),
        cancel,
    };
    let (root, upload_dir) = (store.root(), store.upload_dir());
    let (server, user) = (
        store.get("server").or(store.get("last_server")),
        store.get("user"),
    );
    // one point in time for everything read below
    let tx = store.db.transaction()?;
    let mut sum = Summary::default();
    let mut entities: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for k in KINDS {
        let raw: Vec<String> = tx
            .prepare("SELECT raw FROM entities WHERE kind = ? ORDER BY id")?
            .query_map([k], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        entities.insert(
            k.into(),
            raw.iter()
                .map(|r| serde_json::from_str(r))
                .collect::<Result<_, _>>()?,
        );
    }

    let (man_path, lib_path) = (staging.join("manifest.json"), staging.join("library.jsonl"));
    let mut man = BufWriter::new(File::create(&man_path)?);
    let mut lib = BufWriter::new(File::create(&lib_path)?);
    man.write_all(b"[")?;
    let mut first = true;
    let mut put = |v: Value| -> Result<()> {
        if !std::mem::take(&mut first) {
            man.write_all(b",\n")?;
        }
        Ok(serde_json::to_writer(&mut man, &v)?)
    };
    for r in entity_records(&entities) {
        put(r)?;
    }

    let total = tx.query_row("SELECT count(*) FROM docs WHERE hidden = 0", [], |r| {
        r.get::<_, i64>(0)
    })? as usize;
    let ids: Vec<i64> = tx
        .prepare("SELECT id FROM docs WHERE hidden = 0 ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut note_id = 0;
    for id in ids {
        report(sum.documents, total);
        let mut rec = record(&tx, id)?;
        for (kind, f) in &mut rec.files {
            let ext = extension(&rec.server, kind);
            f.path = match kind.as_str() {
                "original" => format!("originals/{id:07}{ext}"),
                "thumb" => format!("thumbnails/{id:07}.webp"),
                _ => format!("documents/{id:07}{ext}"),
            };
        }
        let mut sums = BTreeMap::new();
        let mut lost = vec![];
        for (kind, f) in &rec.files {
            let path = root.join(format!("{id}.{kind}"));
            if !path.is_file() {
                lost.push(kind.clone());
                continue;
            }
            sums.insert(kind.clone(), ar.add(&path, &f.path)?);
        }
        for k in lost {
            rec.files.remove(&k);
        }
        if rec.files.contains_key("view") {
            for v in export_records(id, &rec, &sums, &entities, &mut note_id) {
                put(v)?;
            }
        } else {
            sum.without_file += 1;
        }
        serde_json::to_writer(&mut lib, &rec)?;
        lib.write_all(b"\n")?;
        sum.documents += 1;
    }
    man.write_all(b"]\n")?;
    man.flush()?;
    lib.flush()?;
    drop((man, lib));
    ar.add(&man_path, "manifest.json")?;
    ar.add(&lib_path, "library.jsonl")?;

    let queued: Vec<(QueuedFile, String)> = tx
        .prepare("SELECT path, name, mime, sha256, title, tags, queued, correspondent, document_type, created FROM uploads WHERE state != 'done' ORDER BY id")?
        .query_map([], |r| {
            Ok((
                QueuedFile {
                    path: String::new(),
                    name: r.get(1)?,
                    mime: r.get(2)?,
                    sha256: r.get(3)?,
                    title: r.get(4)?,
                    about: About {
                        tags: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
                        correspondent: r.get(7)?,
                        document_type: r.get(8)?,
                        created: r.get(9)?,
                    },
                    queued: r.get(6)?,
                },
                r.get(0)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let mut uploads = vec![];
    for (n, (mut q, file)) in queued.into_iter().enumerate() {
        q.path = format!("uploads/{n:04}");
        ar.add(&upload_dir.join(file), &q.path)?;
        uploads.push(q);
    }
    sum.uploads = uploads.len();

    let phone = Phone {
        format: FORMAT,
        app: env!("CARGO_PKG_VERSION").into(),
        created: util::now(),
        server,
        user,
        summary: sum.clone(),
        uploads,
        entities,
        files: std::mem::take(&mut ar.files),
    };
    let b = serde_json::to_vec(&phone)?;
    let mut h = tar::Header::new_gnu();
    h.set_size(b.len() as u64);
    h.set_mode(0o600);
    ar.tar.append_data(&mut h, "phone.json", b.as_slice())?;
    let counting = match ar.tar.into_inner()?.finish()? {
        Sink::Plain(w) => w,
        Sink::Age(w) => w.finish()?,
    };
    sum.size = counting.n;
    let out = counting
        .inner
        .into_inner()
        .map_err(|e| anyhow!("{}", e.error()))?;
    report(total, total);
    Ok((sum, out))
}

/// A document as it is shown on the phone, edits that were not sent yet included.
fn record(db: &rusqlite::Connection, id: i64) -> Result<Record> {
    let (server, content, content_rev, keep): (String, String, Option<String>, bool) = db
        .query_row(
            "SELECT server, content, content_rev, keep FROM docs WHERE id = ?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
    let (title, created, corr, dtype): (String, String, Option<i64>, Option<i64>) = db.query_row(
        "SELECT title, created, correspondent, document_type FROM docs WHERE id = ?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let mut s: Value = serde_json::from_str(&server)?;
    let tags: Vec<i64> = db
        .prepare_cached("SELECT tag FROM doc_tags WHERE doc = ? ORDER BY tag")?
        .query_map([id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    s["title"] = title.into();
    s["created"] = created.into();
    s["correspondent"] = corr.into();
    s["document_type"] = dtype.into();
    s["tags"] = tags.into();
    let mut q = db.prepare_cached(
        "SELECT body, created FROM edits WHERE doc = ? AND kind = 'note' ORDER BY id",
    )?;
    for r in q.query_map([id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })? {
        let (body, created) = r?;
        let note: Value = serde_json::from_str(&body)?;
        if let Some(a) = s["notes"].as_array_mut() {
            a.insert(
                0,
                json!({"note": note["note"], "created": created, "user": null}),
            );
        }
    }
    let files = db
        .prepare_cached("SELECT kind, etag, rev FROM files WHERE doc = ?")?
        .query_map([id], |r| {
            Ok((
                r.get(0)?,
                RecordFile {
                    path: String::new(),
                    etag: r.get(1)?,
                    rev: r.get(2)?,
                },
            ))
        })?
        .collect::<Result<_, _>>()?;
    Ok(Record {
        server: s,
        content,
        content_rev,
        keep,
        files,
    })
}

/// The viewable file is a PDF made by the server, not what was uploaded.
fn is_archive(s: &Value) -> bool {
    !s["archived_file_name"].is_null()
}

fn extension(s: &Value, kind: &str) -> String {
    if kind == "view" && is_archive(s) {
        return ".pdf".into();
    }
    s["original_file_name"]
        .as_str()
        .and_then(|n| Path::new(n).extension())
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 8 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(|e| format!(".{}", e.to_lowercase()))
        .unwrap_or_default()
}

fn entity_records(entities: &BTreeMap<String, Vec<Value>>) -> Vec<Value> {
    let mut out = vec![];
    for (kind, model) in [
        ("correspondents", "documents.correspondent"),
        ("document_types", "documents.documenttype"),
        ("storage_paths", "documents.storagepath"),
        ("tags", "documents.tag"),
        ("custom_fields", "documents.customfield"),
    ] {
        for e in entities.get(kind).into_iter().flatten() {
            let mut f = json!({"name": e["name"]});
            if kind == "custom_fields" {
                f["data_type"] = e["data_type"].clone();
                f["extra_data"] = e["extra_data"].clone();
                f["created"] = util::now().into();
            } else {
                f["match"] = e["match"].as_str().unwrap_or("").into();
                f["matching_algorithm"] = e["matching_algorithm"].as_i64().unwrap_or(1).into();
                f["is_insensitive"] = e["is_insensitive"].as_bool().unwrap_or(true).into();
                f["owner"] = Value::Null;
            }
            if kind == "tags" {
                f["color"] = e["color"].as_str().unwrap_or("#a6cee3").into();
                f["is_inbox_tag"] = e["is_inbox_tag"].as_bool().unwrap_or(false).into();
            }
            if kind == "storage_paths" {
                f["path"] = e["path"].as_str().unwrap_or("").into();
            }
            out.push(json!({"model": model, "pk": e["id"], "fields": f}));
        }
    }
    let mut n = 0;
    for v in entities.get("saved_views").into_iter().flatten() {
        out.push(json!({"model": "documents.savedview", "pk": v["id"], "fields": {
            "name": v["name"], "sort_field": v["sort_field"], "sort_reverse": v["sort_reverse"].as_bool().unwrap_or(false),
            "show_on_dashboard": v["show_on_dashboard"].as_bool().unwrap_or(false),
            "show_in_sidebar": v["show_in_sidebar"].as_bool().unwrap_or(false), "owner": null}}));
        for r in v["filter_rules"].as_array().into_iter().flatten() {
            n += 1;
            out.push(json!({"model": "documents.savedviewfilterrule", "pk": n,
                "fields": {"saved_view": v["id"], "rule_type": r["rule_type"], "value": r["value"]}}));
        }
    }
    out
}

/// The document in the format of paperless-ngx's exporter. Owners are left out: the accounts are not in the backup.
fn export_records(
    id: i64,
    rec: &Record,
    sums: &BTreeMap<String, String>,
    entities: &BTreeMap<String, Vec<Value>>,
    note_id: &mut i64,
) -> Vec<Value> {
    let s = &rec.server;
    let main = if rec.files.contains_key("original") {
        "original"
    } else {
        "view"
    };
    // only the server's PDF is here: then that is the document
    let only_archive = main == "view" && is_archive(s);
    let (mime, name) = if only_archive {
        (json!("application/pdf"), s["archived_file_name"].clone())
    } else {
        (s["mime_type"].clone(), s["original_file_name"].clone())
    };
    let mut doc = json!({"model": "documents.document", "pk": id, "fields": {
        "title": s["title"], "content": rec.content, "created": s["created"], "modified": s["modified"], "added": s["added"],
        "mime_type": mime, "checksum": sums.get(main), "archive_checksum": null, "original_filename": name,
        "archive_serial_number": s["archive_serial_number"], "correspondent": s["correspondent"], "document_type": s["document_type"],
        "storage_path": s["storage_path"], "tags": s["tags"], "owner": null, "page_count": s["page_count"],
    }});
    doc["__exported_file_name__"] = json!(rec.files[main].path);
    if main == "original" {
        doc["__exported_archive_name__"] = json!(rec.files["view"].path);
        doc["fields"]["archive_checksum"] = json!(sums.get("view"));
    }
    if let Some(t) = rec.files.get("thumb") {
        doc["__exported_thumbnail_name__"] = json!(t.path);
    }
    let mut out = vec![doc];
    // oldest first, so that new numbers keep the order
    for n in s["notes"].as_array().into_iter().flatten().rev() {
        *note_id += 1;
        out.push(json!({"model": "documents.note", "pk": *note_id, "fields": {"note": n["note"], "created": n["created"], "document": id, "user": null}}));
    }
    for (i, c) in s["custom_fields"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let ty = entities["custom_fields"]
            .iter()
            .find(|f| f["id"] == c["field"])
            .and_then(|f| f["data_type"].as_str());
        let column = match ty {
            Some("url") => "value_url",
            Some("date") => "value_date",
            Some("boolean") => "value_bool",
            Some("integer") => "value_int",
            Some("float") => "value_float",
            Some("monetary") => "value_monetary",
            Some("documentlink") => "value_document_ids",
            Some("select") => "value_select",
            Some("longtext") => "value_long_text",
            Some(_) => "value_text",
            None => continue,
        };
        out.push(
            json!({"model": "documents.customfieldinstance", "pk": id * 1000 + i as i64,
            "fields": {"document": id, "field": c["field"], column: c["value"]}}),
        );
    }
    out
}

// ---- reading ----

fn reader<'a, R: Read + 'a>(r: R, passphrase: Option<&str>) -> Result<Box<dyn Read + 'a>> {
    let mut r = BufReader::with_capacity(256 * 1024, r);
    let encrypted = r.fill_buf()?.starts_with(MAGIC);
    let inner: Box<dyn Read> = if encrypted {
        let pass = passphrase
            .filter(|p| !p.is_empty())
            .context("This backup is encrypted. Enter its passphrase.")?;
        let d = age::Decryptor::new_buffered(r)
            .map_err(|e| anyhow!("The backup file is damaged ({e})."))?;
        let mut id = age::scrypt::Identity::new(SecretString::from(pass.to_string()));
        // made on a faster phone or computer
        id.set_max_work_factor(22);
        Box::new(
            d.decrypt(std::iter::once(&id as &dyn age::Identity))
                .map_err(|_| anyhow!("The passphrase is not right."))?,
        )
    } else {
        Box::new(r)
    };
    Ok(Box::new(zstd::stream::read::Decoder::new(inner)?))
}

/// Only names this module writes; anything else in the file is not a backup of ours.
fn known(name: &str) -> bool {
    match name.split_once('/') {
        None => ["manifest.json", "library.jsonl", "phone.json"].contains(&name),
        Some((d, f)) => {
            ["documents", "originals", "thumbnails", "uploads"].contains(&d)
                && !f.is_empty()
                && !f.starts_with('.')
                && f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        }
    }
}

/// Read a backup to its end and compare every file with its checksum; with `to`, unpack it there.
fn read_all(r: impl Read, passphrase: Option<&str>, to: Option<&Path>) -> Result<Phone> {
    let damaged = |e: std::io::Error| match to {
        Some(d) if util::free_space(d).is_ok_and(|f| f < 1_000_000) => {
            anyhow!("There is not enough free space on this phone.")
        }
        _ => anyhow!("The backup file is damaged or not a whitepaper backup ({e})."),
    };
    let mut ar = tar::Archive::new(reader(r, passphrase)?);
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut phone: Option<Phone> = None;
    for e in ar.entries().map_err(damaged)? {
        let mut e = e.map_err(damaged)?;
        let name = e.path().map_err(damaged)?.to_string_lossy().to_string();
        if !known(&name) || !e.header().entry_type().is_file() {
            bail!("This is not a backup made by the whitepaper app.");
        }
        if name == "phone.json" {
            let mut b = vec![];
            e.read_to_end(&mut b).map_err(damaged)?;
            phone = Some(serde_json::from_slice(&b).context("The backup file is damaged.")?);
            continue;
        }
        let mut out = match to {
            Some(d) => {
                let p = d.join(&name);
                std::fs::create_dir_all(p.parent().unwrap_or(d))?;
                Some(File::create(p)?)
            }
            None => None,
        };
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = e.read(&mut buf).map_err(damaged)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            if let Some(o) = &mut out {
                o.write_all(&buf[..n]).map_err(damaged)?;
            }
        }
        if let Some(o) = out {
            o.sync_all()?;
        }
        seen.insert(name, util::hex(h.finalize()));
    }
    let phone = phone.context("The backup file is incomplete.")?;
    if phone.format > FORMAT {
        bail!("This backup was made by a newer version of the app.");
    }
    if phone.files != seen {
        bail!("The backup file is damaged: its contents do not match their checksums.");
    }
    Ok(phone)
}

/// Read the whole file and check it.
pub fn verify(r: impl Read, passphrase: Option<&str>) -> Result<Summary> {
    Ok(read_all(r, passphrase, None)?.summary)
}

/// Replace the library by the one in the backup. Until everything was read and checked, nothing changes.
/// Uploads waiting on the phone stay; those of the backup are added.
pub fn restore(store: &mut Store, r: impl Read, passphrase: Option<&str>) -> Result<Summary> {
    let staging = store.dir.join("staging");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let new_root = format!("library-{}", util::unique());
    let res = restore_inner(store, r, passphrase, &staging, &new_root);
    let _ = std::fs::remove_dir_all(&staging);
    if res.is_err() {
        let _ = std::fs::remove_dir_all(store.dir.join(&new_root));
    }
    res
}

fn restore_inner(
    store: &mut Store,
    r: impl Read,
    passphrase: Option<&str>,
    staging: &Path,
    new_root: &str,
) -> Result<Summary> {
    let phone = read_all(r, passphrase, Some(staging))?;
    let (old_root, root) = (store.root(), store.dir.join(new_root));
    let upload_dir = store.upload_dir();
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&upload_dir)?;
    let mut new_uploads: Vec<PathBuf> = vec![];
    let done = (|| -> Result<()> {
        let tx = store.tx()?;
        for t in ["docs", "doc_tags", "entities", "files", "edits"] {
            tx.execute(&format!("DELETE FROM {t}"), [])?;
        }
        tx.execute("INSERT INTO docs_fts (docs_fts) VALUES ('delete-all')", [])?;
        for (k, list) in &phone.entities {
            store::put_entities(&tx, k, list)?;
        }
        for line in BufReader::new(File::open(staging.join("library.jsonl"))?).lines() {
            let mut rec: Record = serde_json::from_str(&line?)?;
            let id = rec.server["id"]
                .as_i64()
                .context("The backup file is damaged.")?;
            if let Some(o) = rec.server.as_object_mut() {
                o.insert("content".into(), std::mem::take(&mut rec.content).into());
            }
            store::put_doc(&tx, &rec.server)?;
            tx.execute(
                "UPDATE docs SET content_rev = ?, keep = ? WHERE id = ?",
                params![rec.content_rev, rec.keep, id],
            )?;
            for (kind, f) in &rec.files {
                if !known(&f.path) || !["view", "original", "thumb"].contains(&kind.as_str()) {
                    bail!("The backup file is damaged.");
                }
                let dest = root.join(format!("{id}.{kind}"));
                std::fs::rename(staging.join(&f.path), &dest)?;
                tx.execute(
                    "INSERT INTO files (doc, kind, etag, size, rev, opened) VALUES (?,?,?,?,?,1)",
                    params![id, kind, f.etag, dest.metadata()?.len() as i64, f.rev],
                )?;
            }
        }
        for u in &phone.uploads {
            let have: i64 = tx.query_row(
                "SELECT count(*) FROM uploads WHERE sha256 = ? AND state != 'done'",
                [&u.sha256],
                |r| r.get(0),
            )?;
            if have > 0 || !known(&u.path) {
                continue;
            }
            let name = util::unique();
            let dest = upload_dir.join(&name);
            std::fs::rename(staging.join(&u.path), &dest)?;
            new_uploads.push(dest.clone());
            // sent long ago perhaps: `attempts` 1 makes the queue look for it on the server first
            tx.execute(
                "INSERT INTO uploads (name, mime, path, size, sha256, title, tags, queued, correspondent, document_type, created, attempts) VALUES (?,?,?,?,?,?,?,?,?,?,?,1)",
                params![
                    util::safe_name(&u.name, "document"), u.mime, name, dest.metadata()?.len() as i64, u.sha256, u.title,
                    json!(u.about.tags).to_string(), u.queued, u.about.correspondent, u.about.document_type, u.about.created
                ],
            )?;
        }
        util::sync_dir(&root);
        util::sync_dir(&upload_dir);
        set_meta(&tx, "root", new_root)?;
        // whose library this is, is known again after signing in; see `held` for why that is safe
        tx.execute("DELETE FROM meta WHERE key IN ('token', 'server', 'pin', 'door', 'door_key', 'door_code', 'door_answer', 'door_note', 'held', 'follow_server', 'synced', 'sync_error', 'signed_out')", [])?;
        for (k, v) in [("last_server", &phone.server), ("user", &phone.user)] {
            if let Some(v) = v {
                set_meta(&tx, k, v)?;
            }
        }
        tx.commit()?;
        Ok(())
    })();
    if let Err(e) = done {
        for p in new_uploads {
            let _ = std::fs::remove_file(p);
        }
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(old_root);
    Ok(phone.summary)
}

// ---- scheduled backups ----

/// A folder the user picked, wherever it is (on Android behind the system's document access).
pub trait Folder {
    fn list(&self) -> Result<Vec<String>>;
    fn create(&self, name: &str) -> Result<File>;
    fn open(&self, name: &str) -> Result<File>;
    fn delete(&self, name: &str) -> Result<()>;
}

/// What the names of this library's backups start with. Several servers may use one folder, and
/// cleaning up after one must not remove the backups of another.
fn prefix(store: &Store) -> String {
    if crate::places::base(&store.dir) == store.dir {
        return PREFIX.into();
    }
    let who = [store.get("server"), store.get("user")].map(Option::unwrap_or_default);
    let id = util::hex(&Sha256::digest(who.join("\n"))[..4]);
    format!("{PREFIX}s{id}-")
}

/// Write a backup into the folder, read it back, then remove the oldest of ours beyond `keep`.
pub fn to_folder(
    store: &mut Store,
    folder: &dyn Folder,
    passphrase: Option<&str>,
    keep: usize,
    cancel: &AtomicBool,
    report: &dyn Fn(usize, usize),
) -> Result<Summary> {
    let encrypted = passphrase.is_some_and(|p| !p.is_empty());
    let prefix = prefix(store);
    let name = file_name(encrypted).replacen(PREFIX, &prefix, 1);
    let mut run = || -> Result<Summary> {
        let (sum, f) = write(store, folder.create(&name)?, passphrase, cancel, report)?;
        // some storage providers do not support it; the check below reads the file anyway
        let _ = f.sync_all();
        drop(f);
        let back = verify(folder.open(&name)?, passphrase)
            .context("The backup was written but cannot be read back")?;
        if (back.documents, back.uploads) != (sum.documents, sum.uploads) {
            bail!("The backup that was read back is not the one that was written.");
        }
        Ok(sum)
    };
    let res = run();
    match &res {
        Err(_) => {
            // half a backup is worse than none
            let _ = folder.delete(&name);
        }
        Ok(_) => {
            let mut ours: Vec<String> = folder
                .list()?
                .into_iter()
                .filter(|n| {
                    // the time follows, not the mark of another server
                    n.strip_prefix(&prefix)
                        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
                        && (n.ends_with(".tar.zst") || n.ends_with(".tar.zst.age"))
                })
                .collect();
            // the names contain the time
            ours.sort();
            let extra = ours.len().saturating_sub(keep.max(1));
            for n in ours.iter().take(extra) {
                folder.delete(n)?;
            }
        }
    }
    res
}

/// Whether a scheduled backup should run now.
pub fn due(store: &Store) -> bool {
    let days = match store.get("backup_every").as_deref() {
        Some("daily") => 1,
        Some("weekly") => 7,
        _ => return false,
    };
    let last = store
        .get("backup_auto_ok")
        .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        .map_or(0, |t| t.as_second());
    // two hours early: otherwise each day's would start a little later
    util::unix_now() - last >= days * 86400 - 7200
}

/// Keep how a backup went, for the backup screen.
pub fn remember(store: &Store, auto: bool, res: &Result<Summary>) -> Result<()> {
    match res {
        Ok(s) => {
            store.set("backup_ok", &util::now())?;
            store.set("backup_summary", &serde_json::to_string(s)?)?;
            store.unset("backup_error")?;
            if auto {
                store.set("backup_auto_ok", &util::now())?;
            }
        }
        Err(e) => store.set("backup_error", &format!("{e:#}"))?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        Filter, put_doc, put_entities,
        tests::{TempDir, server_doc},
    };

    struct Dir(PathBuf);
    impl Folder for Dir {
        fn list(&self) -> Result<Vec<String>> {
            Ok(std::fs::read_dir(&self.0)?
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect())
        }
        fn create(&self, n: &str) -> Result<File> {
            Ok(File::create(self.0.join(n))?)
        }
        fn open(&self, n: &str) -> Result<File> {
            Ok(File::open(self.0.join(n))?)
        }
        fn delete(&self, n: &str) -> Result<()> {
            Ok(std::fs::remove_file(self.0.join(n))?)
        }
    }

    /// Three documents: with original and PDF, with its PDF only, without any file; and one waiting upload.
    fn library() -> (TempDir, Store) {
        let d = TempDir::new();
        let mut s = Store::open(&d.0).unwrap();
        for k in KINDS {
            let e = match k {
                "tags" => vec![
                    json!({"id": 1, "name": "Inbox", "is_inbox_tag": true}),
                    json!({"id": 2, "name": "Steuer", "color": "#123456"}),
                ],
                "correspondents" => vec![json!({"id": 1, "name": "Stadtwerke"})],
                "custom_fields" => vec![
                    json!({"id": 5, "name": "Betrag", "data_type": "monetary", "extra_data": {}}),
                ],
                _ => vec![],
            };
            put_entities(&s.db, k, &e).unwrap();
        }
        for i in 1..=3 {
            let mut v = server_doc(i, &format!("Rechnung {i}"));
            v["notes"] = json!([{"id": 9, "note": "bezahlt", "created": "2024-04-01T00:00:00Z", "user": {"username": "eva"}}]);
            v["custom_fields"] = json!([{"field": 5, "value": "EUR12.50"}]);
            put_doc(&s.db, &v).unwrap();
        }
        std::fs::create_dir_all(s.root()).unwrap();
        for (id, kind) in [(1, "view"), (1, "original"), (1, "thumb"), (2, "view")] {
            let b = format!("{kind} of {id}").into_bytes();
            std::fs::write(s.file_path(id, kind), &b).unwrap();
            s.put_file(
                id,
                kind,
                Some("\"tag\""),
                b.len() as u64,
                "2024-03-16T10:00:00+00:00",
            )
            .unwrap();
        }
        s.set("token", "very-secret-token").unwrap();
        s.set("server", "https://docs.example").unwrap();
        s.enqueue(
            &mut &b"%PDF-scan"[..],
            "scan.pdf",
            "application/pdf",
            Some("Scan"),
            &[2],
        )
        .unwrap();
        // not sent yet
        s.edit_fields(1, json!({"title": "Strom"}).as_object().unwrap().clone())
            .unwrap();
        s.edit_tags(1, &[2]).unwrap();
        s.add_note(1, "prüfen").unwrap();
        (d, s)
    }

    fn make(s: &mut Store, pass: Option<&str>) -> (Summary, Vec<u8>) {
        write(s, vec![], pass, &AtomicBool::new(false), &|_, _| {}).unwrap()
    }

    #[test]
    fn everything_comes_back_on_an_empty_phone() {
        let (_d, mut s) = library();
        let (sum, data) = make(&mut s, None);
        assert_eq!(
            sum,
            Summary {
                documents: 3,
                without_file: 1,
                uploads: 1,
                size: data.len() as u64
            }
        );
        assert!(verify(data.as_slice(), None).is_ok());
        let raw = zstd::decode_all(data.as_slice()).unwrap();
        assert!(!raw.windows(17).any(|w| w == b"very-secret-token"));

        let d2 = TempDir::new();
        let mut t = Store::open(&d2.0).unwrap();
        restore(&mut t, data.as_slice(), None).unwrap();
        let doc = t.detail(1).unwrap().unwrap();
        assert_eq!(
            (
                doc.doc.title.as_str(),
                doc.doc.tags.clone(),
                doc.doc.pending
            ),
            ("Strom", vec![2], false)
        );
        assert_eq!(
            doc.notes
                .iter()
                .map(|n| n.text.as_str())
                .collect::<Vec<_>>(),
            ["prüfen", "bezahlt"]
        );
        assert_eq!(
            doc.custom_fields,
            [("Betrag".to_string(), "EUR12.50".to_string())]
        );
        assert_eq!(
            std::fs::read(t.file(1, "original").unwrap()).unwrap(),
            b"original of 1"
        );
        assert_eq!(t.file(3, "view"), None);
        assert_eq!(
            t.count(&Filter {
                text: "Müllabfuhr".into(),
                ..Default::default()
            })
            .unwrap(),
            3
        );
        assert_eq!(
            t.count(&Filter {
                text: "strom steuer".into(),
                ..Default::default()
            })
            .unwrap(),
            1
        );
        let u = &t.uploads().unwrap()[0];
        assert_eq!(
            (std::fs::read(&u.path).unwrap(), u.about.tags.clone()),
            (b"%PDF-scan".to_vec(), vec![2])
        );
        assert_eq!(t.get("server"), None);
        assert_eq!(
            t.get("last_server").as_deref(),
            Some("https://docs.example")
        );
        // a second time over a filled library: nothing doubles, the old files are gone
        restore(&mut t, data.as_slice(), None).unwrap();
        assert_eq!(
            (t.counts().unwrap().docs, t.uploads().unwrap().len()),
            (3, 1)
        );
        let libs = std::fs::read_dir(&d2.0)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("library-"))
            .count();
        assert_eq!(libs, 1);
    }

    #[test]
    fn a_wrong_passphrase_or_damage_changes_nothing() {
        let (_d, mut s) = library();
        let (_, data) = make(&mut s, Some("correct horse"));
        assert!(data.starts_with(MAGIC));
        assert!(verify(data.as_slice(), Some("correct horse")).is_ok());
        let d2 = TempDir::new();
        let mut t = Store::open(&d2.0).unwrap();
        put_doc(&t.db, &server_doc(7, "Mine")).unwrap();
        let err = |t: &mut Store, b: &[u8], p| restore(t, b, p).unwrap_err().to_string();
        assert!(err(&mut t, &data, Some("wrong")).contains("not right"));
        assert!(err(&mut t, &data, None).contains("encrypted"));
        let (_, plain) = make(&mut s, None);
        for cut in [plain.len() / 2, plain.len() - 1, 10, 0] {
            restore(&mut t, &plain[..cut], None).unwrap_err();
        }
        assert!(restore(&mut t, &b"PK\x03\x04 something else"[..], None).is_err());
        assert_eq!(t.detail(7).unwrap().unwrap().doc.title, "Mine");
        assert_eq!(t.counts().unwrap().docs, 1);
        assert!(!d2.0.join("staging").exists());
        assert_eq!(
            std::fs::read_dir(t.upload_dir())
                .map(|d| d.count())
                .unwrap_or(0),
            0
        );
    }

    #[test]
    fn a_changed_byte_is_noticed() {
        let (_d, mut s) = library();
        let (_, data) = make(&mut s, None);
        let mut raw = zstd::decode_all(data.as_slice()).unwrap();
        let at = raw.windows(9).position(|w| w == b"view of 1").unwrap();
        raw[at] = b'V';
        let bad = zstd::encode_all(raw.as_slice(), 1).unwrap();
        assert!(
            verify(bad.as_slice(), None)
                .unwrap_err()
                .to_string()
                .contains("checksums")
        );
    }

    #[test]
    fn foreign_paths_are_refused() {
        for name in [
            "../evil",
            "documents/../../evil",
            "/etc/passwd",
            "documents/a/b",
            "uploads/.x",
            "other",
        ] {
            assert!(!known(name), "{name}");
        }
        assert!(known("documents/0000001.pdf"));
    }

    #[test]
    fn a_folder_keeps_the_newest_and_foreign_files() {
        let (_d, mut s) = library();
        let f = TempDir::new();
        for n in [
            "whitepaper-phone-2020-01-01-000000.tar.zst",
            "whitepaper-phone-2020-01-02-000000.tar.zst.age",
            "holiday.jpg",
            "whitepaper-phone-notes.txt",
        ] {
            std::fs::write(f.0.join(n), b"x").unwrap();
        }
        let stop = AtomicBool::new(false);
        s.set("backup_every", "daily").unwrap();
        assert!(due(&s));
        let r = to_folder(&mut s, &Dir(f.0.clone()), Some("pw"), 2, &stop, &|_, _| {});
        remember(&s, true, &r).unwrap();
        assert!(!due(&s));
        let mut l = Dir(f.0.clone()).list().unwrap();
        l.sort();
        assert_eq!(l.len(), 4, "{l:?}");
        assert!(!l.contains(&"whitepaper-phone-2020-01-01-000000.tar.zst".to_string()));
        // stopped: nothing half-written stays, nothing old is removed
        stop.store(true, Ordering::Relaxed);
        let r = to_folder(&mut s, &Dir(f.0.clone()), None, 1, &stop, &|_, _| {});
        remember(&s, true, &r).unwrap();
        assert!(r.is_err() && s.get("backup_error").unwrap().contains("stopped"));
        assert_eq!(Dir(f.0.clone()).list().unwrap().len(), 4);
        // the folder is gone
        assert!(
            to_folder(
                &mut s,
                &Dir(f.0.join("gone")),
                None,
                1,
                &AtomicBool::new(false),
                &|_, _| {}
            )
            .is_err()
        );
        assert!(s.get("backup_ok").is_some());
    }

    #[test]
    fn servers_sharing_a_folder_keep_their_backups_apart() {
        let d = TempDir::new();
        let (folder, base) = (d.0.join("out"), d.0.join("app"));
        for p in [&folder, &base] {
            std::fs::create_dir_all(p).unwrap();
        }
        let id = crate::places::add(&base).unwrap();
        let mut one = Store::open(&base).unwrap();
        let mut two = Store::open(&crate::places::dir_of(&base, &id)).unwrap();
        two.set("server", "https://b").unwrap();
        let folder = Dir(folder);
        for s in [&one, &two] {
            put_doc(&s.db, &server_doc(1, "x")).unwrap();
            for old in ["2026-01-01-000000", "2026-01-02-000000"] {
                let n = format!("{}{old}.tar.zst", prefix(s));
                folder.create(&n).unwrap();
            }
        }
        let never = AtomicBool::new(false);
        to_folder(&mut one, &folder, None, 1, &never, &|_, _| {}).unwrap();
        assert_eq!(folder.list().unwrap().len(), 3, "{:?}", folder.list());
        to_folder(&mut two, &folder, None, 1, &never, &|_, _| {}).unwrap();
        assert_eq!(folder.list().unwrap().len(), 2);
    }
}
