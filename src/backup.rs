//! Backups: a consistent snapshot of the database plus the media files, written to a local directory
//! (compressed `tar.zst`, optionally passphrase-encrypted with age) and/or to a Proxmox Backup Server
//! through the official `proxmox-backup-client` (certificate fingerprint pinned manually, optional
//! client-side encryption). Restore is an offline operation (`whitepaper restore`).
use crate::{config::Config, state::AppState};
use age::secrecy::SecretString;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

pub const FORMAT_VERSION: u32 = 1;

// ---- settings -------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub enabled: bool,
    /// Local time, `HH:MM`.
    pub time: String,
    /// 0 = Monday … 6 = Sunday; empty = every day.
    pub weekdays: Vec<u8>,
}
impl Default for Schedule {
    fn default() -> Self {
        Self {
            enabled: false,
            time: "02:30".into(),
            weekdays: vec![],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalCfg {
    pub enabled: bool,
    /// Directory for archives; default `<data dir>/backups`.
    pub dir: String,
    pub keep_last: u32,
    pub include_thumbnails: bool,
}
impl Default for LocalCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            dir: String::new(),
            keep_last: 7,
            include_thumbnails: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Retention {
    pub enabled: bool,
    pub keep_last: u32,
    pub keep_daily: u32,
    pub keep_weekly: u32,
    pub keep_monthly: u32,
    pub keep_yearly: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PbsCfg {
    pub enabled: bool,
    /// `user@realm[!token]@host[:port]:datastore`
    pub repository: String,
    pub namespace: String,
    pub backup_id: String,
    /// SHA-256 fingerprint of the server certificate, entered by the administrator (never trusted on first use).
    pub fingerprint: String,
    /// Encrypt on the client with the key stored in the data directory.
    pub encrypt: bool,
    /// Skip unchanged media files quickly on repeated backups.
    pub change_detection: bool,
    pub prune: Retention,
}
impl Default for PbsCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            repository: String::new(),
            namespace: String::new(),
            backup_id: "whitepaper".into(),
            fingerprint: String::new(),
            encrypt: false,
            change_detection: true,
            prune: Retention::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schedule: Schedule,
    pub local: LocalCfg,
    pub pbs: PbsCfg,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// A secret from `NAME`, `NAME_FILE` or the file stored in the backup directory.
fn secret(cfg: &Config, env_name: &str, stored: &str) -> Option<String> {
    if let Some(v) = env(env_name) {
        return Some(v);
    }
    if let Some(p) = env(&format!("{env_name}_FILE")) {
        return std::fs::read_to_string(p)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    std::fs::read_to_string(secret_dir(cfg).join(stored))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Creates (or empties) a file that only this user can read, from the start and not only once it is written.
fn private_file(p: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let f = o.open(p)?;
    // it may have existed with other permissions
    #[cfg(unix)]
    f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(f)
}

pub fn secret_dir(cfg: &Config) -> PathBuf {
    cfg.data_dir.join("backup")
}

/// Where the database of a backup is unpacked to be checked.
pub fn check_dir(cfg: &Config) -> PathBuf {
    secret_dir(cfg).join("check")
}

fn write_secret(cfg: &Config, name: &str, value: &str) -> Result<()> {
    let dir = secret_dir(cfg);
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(name);
    private_file(&p)?.write_all(value.as_bytes())?;
    Ok(())
}

/// Defaults from the environment, overridden by what the administrator saved.
pub async fn settings(st: &AppState) -> Result<Settings> {
    let mut s = Settings::default();
    s.local.dir = env("PAPERLESS_BACKUP_DIR").unwrap_or_default();
    if let Some(r) = env("PAPERLESS_BACKUP_PBS_REPOSITORY") {
        s.pbs.repository = r;
        s.pbs.enabled = true;
    }
    if let Some(f) = env("PAPERLESS_BACKUP_PBS_FINGERPRINT") {
        s.pbs.fingerprint = f;
    }
    if env("PAPERLESS_BACKUP_PBS_ENCRYPT")
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes"))
    {
        s.pbs.encrypt = true;
    }
    if let Some(stored) =
        crate::sql::scalar::<String>("SELECT value FROM meta WHERE key = 'backup_settings'")
            .fetch_optional(&st.pool)
            .await?
    {
        // saved values win over the environment defaults
        let mut base = serde_json::to_value(&s)?;
        merge(&mut base, &serde_json::from_str::<Value>(&stored)?);
        s = serde_json::from_value(base)?;
    }
    if s.local.dir.is_empty() {
        s.local.dir = st.cfg.data_dir.join("backups").display().to_string();
    }
    Ok(s)
}

fn merge(a: &mut Value, b: &Value) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (a, b) => *a = b.clone(),
    }
}

pub fn validate_settings(s: &Settings) -> Result<(), String> {
    let t = &s.schedule.time;
    if chrono::NaiveTime::parse_from_str(t, "%H:%M").is_err() {
        return Err(format!("schedule.time {t:?} is not HH:MM"));
    }
    if s.schedule.weekdays.iter().any(|d| *d > 6) {
        return Err("schedule.weekdays must be 0 (Monday) to 6 (Sunday)".into());
    }
    if s.pbs.enabled {
        if !valid_repository(&s.pbs.repository) {
            return Err("pbs.repository must look like user@realm@host:datastore or user@realm!token@host:8007:datastore".into());
        }
        if !valid_fingerprint(&s.pbs.fingerprint) {
            return Err("pbs.fingerprint must be the 32 colon-separated hex bytes (SHA-256) shown on the Proxmox Backup Server dashboard".into());
        }
        if s.pbs.backup_id.is_empty()
            || !s
                .pbs
                .backup_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            return Err("pbs.backup_id may only contain letters, digits, '-', '_' and '.'".into());
        }
    }
    Ok(())
}

pub fn valid_fingerprint(f: &str) -> bool {
    let parts: Vec<&str> = f.trim().split(':').collect();
    parts.len() == 32
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

pub fn valid_repository(r: &str) -> bool {
    // [[user@realm[!token]@]host[:port]:]datastore -- we require the full form for unattended runs
    let Some((auth_host, store)) = r.rsplit_once(':') else {
        return false;
    };
    !store.is_empty()
        && store
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && auth_host.matches('@').count() >= 2
        && !r.contains(char::is_whitespace)
}

pub async fn save_settings(st: &AppState, patch: &Value) -> Result<Settings> {
    let current = settings(st).await?;
    let mut v = serde_json::to_value(&current)?;
    // `local.dir` is stored only when the administrator changed it
    merge(&mut v, patch);
    let new: Settings = serde_json::from_value(v.clone()).context("invalid backup settings")?;
    validate_settings(&new).map_err(|e| anyhow!(e))?;
    crate::sql::query("INSERT INTO meta (key, value) VALUES ('backup_settings', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value").bind(v.to_string()).execute(&st.pool).await?;
    settings(st).await
}

// ---- staging: consistent database snapshot ------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub format: u32,
    pub app_version: String,
    pub created: String,
    pub schema_version: Option<i64>,
    pub documents: i64,
    pub db_sha256: String,
    pub media: Vec<FileEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

pub struct Stage {
    pub dir: PathBuf,
    pub db_sha256: String,
    pub documents: i64,
    pub schema_version: Option<i64>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `VACUUM INTO` writes a transactionally consistent copy of the live database, WAL included.
pub async fn stage_database(st: &AppState) -> Result<Stage> {
    let base = secret_dir(&st.cfg).join("stage");
    std::fs::create_dir_all(&base)?;
    let dir = base.join(format!(
        "{}-{}",
        chrono::Utc::now().format("%Y%m%dT%H%M%S"),
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    ));
    std::fs::create_dir_all(&dir)?;
    let db = dir.join("whitepaper.db");
    // the path is generated by us (no user input), quotes escaped anyway
    crate::sql::query(format!(
        "VACUUM INTO '{}'",
        db.display().to_string().replace('\'', "''")
    ))
    .execute(&st.pool)
    .await?;
    let (db2, dir2) = (db.clone(), dir.clone());
    let (sha, docs, schema) =
        tokio::task::spawn_blocking(move || -> Result<(String, i64, Option<i64>)> {
            let conn = rusqlite_lite::check(&db2)?;
            let sha = file_sha256(&db2)?;
            let _ = dir2;
            Ok((sha, conn.0, conn.1))
        })
        .await??;
    // PBS snapshots carry a small manifest next to the database (media integrity is guaranteed by PBS chunk digests)
    let m = Manifest {
        format: FORMAT_VERSION,
        app_version: st.cfg.version.into(),
        created: crate::sql::now(),
        schema_version: schema,
        documents: docs,
        db_sha256: sha.clone(),
        media: vec![],
    };
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m)?)?;
    Ok(Stage {
        dir,
        db_sha256: sha,
        documents: docs,
        schema_version: schema,
    })
}

/// Integrity check of a database file, opened read-only.
mod rusqlite_lite {
    use anyhow::{Result, bail};
    use std::path::Path;

    /// A stored file of a document: its id, whether it is the archive version, and its name.
    pub type Stored = (i64, bool, String);

    pub fn open(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
        let c = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        c.busy_timeout(std::time::Duration::from_secs(10))?;
        Ok(c)
    }

    /// The files the documents of a database have.
    pub fn files(path: &Path) -> Result<Vec<Stored>> {
        let c = open(path)?;
        let mut q = c.prepare("SELECT id, 0, filename FROM documents WHERE filename != '' UNION ALL SELECT id, 1, archive_filename FROM documents WHERE archive_filename IS NOT NULL")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What such a file is called in another database, which may be newer. `None` if it is not there.
    pub fn name(c: &rusqlite::Connection, id: i64, archive: bool) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        let column = if archive {
            "archive_filename"
        } else {
            "filename"
        };
        let q = format!("SELECT {column} FROM documents WHERE id = ?");
        let name: Option<Option<String>> = c.query_row(&q, [id], |r| r.get(0)).optional()?;
        Ok(name.flatten().filter(|n| !n.is_empty()))
    }

    /// Returns (document count, latest migration version) after `PRAGMA integrity_check`.
    pub fn check(path: &Path) -> Result<(i64, Option<i64>)> {
        let c = open(path)?;
        let r: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if r != "ok" {
            bail!("database integrity check failed: {r}");
        }
        let docs: i64 = c.query_row("SELECT count(*) FROM documents", [], |r| r.get(0))?;
        let schema: Option<i64> =
            c.query_row("SELECT max(version) FROM _sqlx_migrations", [], |r| {
                r.get(0)
            })?;
        Ok((docs, schema))
    }
}

pub fn file_sha256(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(crate::enc::hex(h.finalize()))
}

fn media_files(cfg: &Config, include_thumbnails: bool) -> Vec<(PathBuf, String)> {
    let mut out = vec![];
    let mut dirs = vec![
        ("originals", cfg.originals_dir()),
        ("archive", cfg.archive_dir()),
    ];
    if include_thumbnails {
        dirs.push(("thumbnails", cfg.thumbs_dir()));
    }
    for (name, root) in dirs {
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(rel) = p.strip_prefix(&root) {
                    out.push((
                        p.clone(),
                        format!("media/documents/{name}/{}", rel.to_string_lossy()),
                    ));
                }
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

// ---- local archive -------------------------------------------------------------------------------------------

struct HashingWriter<W: Write> {
    inner: W,
    sha: Sha256,
    n: u64,
}
impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.sha.update(&buf[..n]);
        self.n += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Reads a file and takes its checksum on the way.
struct HashingReader<R: Read> {
    inner: R,
    sha: Sha256,
}
impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.sha.update(&buf[..n]);
        Ok(n)
    }
}

/// Puts a file into the archive, reading it once: the checksum is that of what is stored, whatever happens to the file
/// meanwhile. `None` if it is gone.
fn pack<W: Write>(tar: &mut tar::Builder<W>, path: &Path, name: &str) -> Result<Option<FileEntry>> {
    let file = match std::fs::File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        f => f.with_context(|| format!("reading {}", path.display()))?,
    };
    let meta = file.metadata()?;
    let mut header = tar::Header::new_gnu();
    header.set_metadata(&meta);
    let mut r = HashingReader {
        // exactly as long as the header says
        inner: std::io::BufReader::with_capacity(1 << 17, file)
            .chain(std::io::repeat(0))
            .take(meta.len()),
        sha: Sha256::new(),
    };
    tar.append_data(&mut header, name, &mut r)
        .with_context(|| format!("storing {}", path.display()))?;
    Ok(Some(FileEntry {
        path: name.to_string(),
        size: meta.len(),
        sha256: crate::enc::hex(r.sha.finalize()),
    }))
}

/// Where a stored file is, and what it is called in an archive.
fn place(cfg: &Config, archive: bool, name: &str) -> (PathBuf, String) {
    match archive {
        true => (
            cfg.archive_dir().join(name),
            format!("media/documents/archive/{name}"),
        ),
        false => (
            cfg.originals_dir().join(name),
            format!("media/documents/originals/{name}"),
        ),
    }
}

/// Documents of the copied database without their file: nothing can be restored of them.
fn lost(cfg: &Config, stage: &Stage) -> Result<Vec<i64>> {
    let live = rusqlite_lite::open(&cfg.db_path())?;
    let mut out = vec![];
    for (id, archive, name) in rusqlite_lite::files(&stage.dir.join("whitepaper.db"))? {
        if place(cfg, archive, &name).0.exists() {
            continue;
        }
        // it may have got another name since the copy was made, or be deleted
        if let Some(now) = rusqlite_lite::name(&live, id, archive)?
            && !place(cfg, archive, &now).0.exists()
        {
            out.push(id);
        }
    }
    out.dedup();
    Ok(out)
}

/// A file that is removed again unless it is finished.
struct Unfinished {
    path: PathBuf,
    done: bool,
}
impl Drop for Unfinished {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

const PARTIAL: &str = ".partial";

/// Backups that ended with the server never became one, and take as much space. (One that is being made by the command
/// line right now is written to.)
fn sweep(dir: &Path) {
    let day = std::time::Duration::from_secs(24 * 3600);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > day));
        if name.starts_with("whitepaper-backup-") && name.ends_with(PARTIAL) && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub struct ArchiveInfo {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    pub files: usize,
}

pub fn archive_name(encrypted: bool) -> String {
    format!(
        "whitepaper-backup-{}.tar.zst{}",
        chrono::Utc::now().format("%Y%m%dT%H%M%SZ"),
        if encrypted { ".age" } else { "" }
    )
}

/// Stream database + media into `tar.zst[.age]`; the manifest (with per-file hashes) is the last entry.
pub fn write_archive(
    cfg: &Config,
    stage: &Stage,
    dest_dir: &Path,
    passphrase: Option<&str>,
    include_thumbnails: bool,
) -> Result<ArchiveInfo> {
    std::fs::create_dir_all(dest_dir)?;
    sweep(dest_dir);
    let final_path = dest_dir.join(archive_name(passphrase.is_some()));
    let mut tmp = final_path.clone().into_os_string();
    tmp.push(PARTIAL);
    let mut tmp = Unfinished {
        path: tmp.into(),
        done: false,
    };
    let file = private_file(&tmp.path)?;
    let hw = HashingWriter {
        inner: std::io::BufWriter::new(file),
        sha: Sha256::new(),
        n: 0,
    };
    // layers: tar -> zstd -> (age) -> hashing writer -> file
    enum Out {
        Plain(HashingWriter<std::io::BufWriter<std::fs::File>>),
        Age(age::stream::StreamWriter<HashingWriter<std::io::BufWriter<std::fs::File>>>),
    }
    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            match self {
                Out::Plain(w) => w.write(b),
                Out::Age(w) => w.write(b),
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            match self {
                Out::Plain(w) => w.flush(),
                Out::Age(w) => w.flush(),
            }
        }
    }
    let sink = match passphrase {
        Some(p) => Out::Age(
            age::Encryptor::with_user_passphrase(SecretString::from(p.to_string()))
                .wrap_output(hw)?,
        ),
        None => Out::Plain(hw),
    };
    let mut enc = zstd::stream::write::Encoder::new(sink, 3)?;
    enc.multithread(
        std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1)
            .min(4),
    )?;
    let mut tar = tar::Builder::new(enc);
    // database snapshot first
    let db = stage.dir.join("whitepaper.db");
    pack(&mut tar, &db, "whitepaper.db")?.context("the copy of the database is gone")?;
    let mut media = vec![];
    for (path, name) in media_files(cfg, include_thumbnails) {
        media.extend(pack(&mut tar, &path, &name)?);
    }
    // a document that got another name while this ran is known by the old one in the copied database
    let live = rusqlite_lite::open(&cfg.db_path())?;
    let there: std::collections::HashSet<String> = media.iter().map(|f| f.path.clone()).collect();
    for (id, archive, old) in rusqlite_lite::files(&db)? {
        let (_, name) = place(cfg, archive, &old);
        if !there.contains(&name)
            && let Some(now) = rusqlite_lite::name(&live, id, archive)?
        {
            media.extend(pack(&mut tar, &place(cfg, archive, &now).0, &name)?);
        }
    }
    let manifest = Manifest {
        format: FORMAT_VERSION,
        app_version: cfg.version.into(),
        created: crate::sql::now(),
        schema_version: stage.schema_version,
        documents: stage.documents,
        db_sha256: stage.db_sha256.clone(),
        media,
    };
    let files = manifest.media.len();
    let mbytes = serde_json::to_vec_pretty(&manifest)?;
    let mut h = tar::Header::new_gnu();
    h.set_size(mbytes.len() as u64);
    h.set_mode(0o600);
    h.set_cksum();
    tar.append_data(&mut h, "manifest.json", &mbytes[..])?;
    let enc = tar.into_inner()?;
    let sink = enc.finish()?;
    let mut hw = match sink {
        Out::Plain(w) => w,
        Out::Age(w) => w.finish()?,
    };
    hw.flush()?;
    hw.inner.get_ref().sync_all()?;
    let (size, sha) = (hw.n, crate::enc::hex(hw.sha.clone().finalize()));
    drop(hw);
    std::fs::rename(&tmp.path, &final_path)?;
    tmp.done = true;
    std::fs::write(
        final_path.with_extension(format!(
            "{}.sha256",
            final_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
        )),
        format!(
            "{sha}  {}\n",
            final_path.file_name().unwrap().to_string_lossy()
        ),
    )?;
    Ok(ArchiveInfo {
        path: final_path,
        size,
        sha256: sha,
        files,
    })
}

fn open_archive_reader(path: &Path, passphrase: Option<&str>) -> Result<Box<dyn Read>> {
    let mut f = std::io::BufReader::new(
        std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?,
    );
    // by content: a file copied from a phone may have lost its name
    let is_age = std::io::BufRead::fill_buf(&mut f)?.starts_with(b"age-encryption.org/");
    let inner: Box<dyn Read> = if is_age {
        let pass = passphrase
            .ok_or_else(|| anyhow!("this backup is encrypted: a passphrase is required"))?;
        let dec =
            age::Decryptor::new(f).map_err(|e| anyhow!("not a valid encrypted backup: {e}"))?;
        let mut ident = age::scrypt::Identity::new(SecretString::from(pass.to_string()));
        // the default refuses archives written by a faster machine than this one
        ident.set_max_work_factor(22);
        Box::new(
            dec.decrypt(std::iter::once(&ident as &dyn age::Identity))
                .map_err(|_| anyhow!("wrong passphrase or damaged encrypted backup"))?,
        )
    } else {
        Box::new(f)
    };
    Ok(Box::new(zstd::stream::read::Decoder::new(inner)?))
}

#[derive(Debug, Serialize)]
pub struct VerifyReport {
    pub ok: bool,
    pub files_checked: usize,
    pub documents: i64,
    pub problems: Vec<String>,
    pub app_version: String,
    pub created: String,
}

/// Read the whole archive, compare every file with the manifest and run `PRAGMA integrity_check` on the database, which is
/// unpacked in `dir` for that: not in the usual place for such files, which may be in memory, nor beside the backup, which
/// may be encrypted because others can read that place.
pub fn verify_archive(path: &Path, passphrase: Option<&str>, dir: &Path) -> Result<VerifyReport> {
    std::fs::create_dir_all(dir)?;
    let mut ar = tar::Archive::new(open_archive_reader(path, passphrase)?);
    let mut seen: std::collections::HashMap<String, (u64, String)> = Default::default();
    let mut manifest: Option<Manifest> = None;
    // removed on every way out: it holds everything, password hashes included
    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let tmp = Tmp(dir.join(format!("verify-{}.db", uuid::Uuid::new_v4())));
    let tmp = &tmp.0;
    for e in ar.entries()? {
        let mut e = e?;
        let name = e.path()?.to_string_lossy().to_string();
        if name == "manifest.json" {
            let mut b = vec![];
            e.read_to_end(&mut b)?;
            manifest = Some(serde_json::from_slice(&b).context("manifest.json is damaged")?);
            continue;
        }
        let mut h = Sha256::new();
        let mut n = 0u64;
        let mut out = if name == "whitepaper.db" {
            Some(private_file(tmp)?)
        } else {
            None
        };
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let r = e.read(&mut buf)?;
            if r == 0 {
                break;
            }
            h.update(&buf[..r]);
            n += r as u64;
            if let Some(o) = out.as_mut() {
                o.write_all(&buf[..r])?;
            }
        }
        seen.insert(name, (n, crate::enc::hex(h.finalize())));
    }
    let m = manifest.ok_or_else(|| {
        anyhow!("the archive has no manifest (incomplete or not a whitepaper backup)")
    })?;
    let mut problems = vec![];
    match seen.get("whitepaper.db") {
        Some((_, sha)) if *sha == m.db_sha256 => {}
        Some(_) => problems.push("whitepaper.db does not match its checksum".into()),
        None => problems.push("whitepaper.db is missing".into()),
    }
    let mut documents = m.documents;
    if tmp.exists() {
        match rusqlite_lite::check(tmp) {
            Ok((d, _)) => documents = d,
            Err(e) => problems.push(format!("{e:#}")),
        }
    }
    for f in &m.media {
        match seen.get(&f.path) {
            Some((size, sha)) if *size == f.size && *sha == f.sha256 => {}
            Some(_) => problems.push(format!("{} does not match its checksum", f.path)),
            None => problems.push(format!("{} is missing", f.path)),
        }
    }
    Ok(VerifyReport {
        ok: problems.is_empty(),
        files_checked: m.media.len() + 1,
        documents,
        problems,
        app_version: m.app_version,
        created: m.created,
    })
}

/// Unpack into `to/data/whitepaper.db` and `to/media/documents/...`, after verifying the archive.
pub fn restore_archive(
    path: &Path,
    to: &Path,
    passphrase: Option<&str>,
    force: bool,
) -> Result<VerifyReport> {
    let (data, media) = (to.join("data"), to.join("media"));
    if has_data(to) && !force {
        bail!(
            "{} already contains data; restore into an empty directory (or pass --force to overwrite)",
            to.display()
        );
    }
    let report = verify_archive(path, passphrase, to)?;
    if !report.ok {
        bail!(
            "the backup failed verification, nothing was restored:\n  {}",
            report.problems.join("\n  ")
        );
    }
    std::fs::create_dir_all(&data)?;
    std::fs::create_dir_all(&media)?;
    make_way(&data)?;
    let mut ar = tar::Archive::new(open_archive_reader(path, passphrase)?);
    for e in ar.entries()? {
        let mut e = e?;
        let name = e.path()?.to_string_lossy().to_string();
        let dest = if name == "whitepaper.db" {
            data.join("whitepaper.db")
        } else if let Some(rel) = name.strip_prefix("media/") {
            media.join(rel)
        } else {
            continue;
        };
        // never write outside the target (tar entries are untrusted input): no `..`, no absolute path after
        // `media/`, and no links that a later entry could be written through
        let plain = Path::new(name.strip_prefix("media/").unwrap_or(&name))
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        let kind = e.header().entry_type();
        if !plain || !(kind.is_file() || kind.is_dir()) {
            bail!("unsafe path in archive: {name}");
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p)?;
        }
        e.unpack(&dest)?;
    }
    Ok(report)
}

/// Unpack a backup made by the Android app: an export bundle for `import`, plus `phone.json` with the
/// checksum of every file. Returns the uploads that had not reached a server as (file, name).
pub fn unpack_phone_backup(
    path: &Path,
    to: &Path,
    passphrase: Option<&str>,
) -> Result<Vec<(PathBuf, String)>> {
    let mut ar = tar::Archive::new(open_archive_reader(path, passphrase)?);
    let mut sums: std::collections::HashMap<String, String> = Default::default();
    for e in ar.entries()? {
        let mut e = e.context("the backup is damaged")?;
        let name = e.path()?.to_string_lossy().to_string();
        // never write outside the target (tar entries are untrusted input)
        let plain = Path::new(&name)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !plain || !e.header().entry_type().is_file() {
            bail!("unexpected entry in archive: {name}");
        }
        let dest = to.join(&name);
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::io::copy(&mut e, &mut std::fs::File::create(&dest)?)
            .context("the backup is damaged")?;
        sums.insert(name, file_sha256(&dest)?);
    }
    let phone = std::fs::read(to.join("phone.json"))
        .context("this is not a complete backup of the whitepaper app (a server's own backup is restored with `whitepaper restore`)")?;
    let phone: Value = serde_json::from_slice(&phone).context("phone.json is damaged")?;
    if phone["format"].as_u64() != Some(1) {
        bail!("this backup was made by a newer version of the app");
    }
    let files = phone["files"]
        .as_object()
        .context("phone.json is damaged")?;
    for (name, sum) in files {
        if sums.get(name).map(String::as_str) != sum.as_str() {
            bail!("the backup is damaged: {name}");
        }
    }
    Ok(phone["uploads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| {
            let file = u["path"].as_str().filter(|p| files.contains_key(*p))?;
            let name = Path::new(u["name"].as_str()?).file_name()?;
            Some((to.join(file), name.to_string_lossy().to_string()))
        })
        .collect())
}

// ---- Proxmox Backup Server -----------------------------------------------------------------------------------------

pub fn client_available() -> Option<String> {
    // it is part of the image, or it is not
    static VERSION: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let ask = || {
        let out = Command::new("proxmox-backup-client")
            .arg("version")
            .output()
            .ok()?;
        out.status.success().then(|| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .to_string()
        })
    };
    VERSION.get_or_init(ask).clone()
}

pub fn key_path(cfg: &Config) -> PathBuf {
    secret_dir(cfg).join("pbs-encryption.key")
}
pub fn master_pub_path(cfg: &Config) -> PathBuf {
    secret_dir(cfg).join("pbs-master-public.pem")
}

fn pbs_command(cfg: &Config, pbs: &PbsCfg) -> Result<Command> {
    let pw = secret(cfg, "PAPERLESS_BACKUP_PBS_PASSWORD", "pbs-password").ok_or_else(|| {
        anyhow!("no Proxmox Backup Server password / API token secret is configured")
    })?;
    let mut c = Command::new("proxmox-backup-client");
    c.env("PBS_REPOSITORY", &pbs.repository)
        .env("PBS_PASSWORD", pw)
        .env("PBS_FINGERPRINT", pbs.fingerprint.trim().to_lowercase());
    c.env_remove("PBS_ENCRYPTION_PASSWORD");
    if let Some(p) = secret(cfg, "PAPERLESS_BACKUP_PBS_KEY_PASSWORD", "pbs-key-password") {
        c.env("PBS_ENCRYPTION_PASSWORD", p);
    }
    c.stdin(Stdio::null());
    Ok(c)
}

fn ns_args(c: &mut Command, pbs: &PbsCfg) {
    if !pbs.namespace.is_empty() {
        c.args(["--ns", &pbs.namespace]);
    }
}

/// Longest time for a backup: the first one of a large archive over a slow line takes hours. Without an end, a server that
/// stops answering in the middle would keep all later backups from starting.
const BACKUP_LIMIT: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
/// Longest time for questions and small changes.
const ASK_LIMIT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Run a client command; on failure return its last meaningful output lines as the error.
fn run(mut c: Command, limit: std::time::Duration) -> Result<String> {
    let child = c
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running proxmox-backup-client (is it installed?)")?;
    let (status, out, err) =
        crate::program::finish(child, limit).context("proxmox-backup-client did not end")?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    if !status.success() {
        // prefer the client's own error lines over the progress chatter before them
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let errors: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| {
                l.starts_with("Error") || l.contains("fingerprint") || l.contains("certificate")
            })
            .collect();
        let pick: Vec<&str> = if errors.is_empty() {
            lines.iter().rev().take(4).rev().copied().collect()
        } else {
            errors
        };
        bail!("{}", pick.join(" / "));
    }
    Ok(text)
}

fn friendly_pbs_error(e: &anyhow::Error) -> String {
    let m = format!("{e:#}");
    if m.contains("fingerprint") {
        format!(
            "{m} - check the certificate fingerprint against the Proxmox Backup Server dashboard"
        )
    } else if m.contains("permission check failed") && !m.contains("missing") {
        format!("{m} - wrong user, password/API-token secret, or no access to the datastore")
    } else {
        m
    }
}

pub fn pbs_snapshots(cfg: &Config, pbs: &PbsCfg) -> Result<Vec<Value>> {
    let mut c = pbs_command(cfg, pbs)?;
    c.args([
        "snapshot",
        "list",
        &format!("host/{}", pbs.backup_id),
        "--output-format",
        "json",
    ]);
    ns_args(&mut c, pbs);
    let out = run(c, ASK_LIMIT).map_err(|e| anyhow!(friendly_pbs_error(&e)))?;
    let json_start = out.find('[').unwrap_or(0);
    let v: Vec<Value> = serde_json::from_str(&out[json_start..])
        .context("unexpected answer from proxmox-backup-client")?;
    let mut v: Vec<Value> = v
        .into_iter()
        .map(|s| {
            let t = s["backup-time"].as_i64().unwrap_or(0);
            let encrypted = s["files"].as_array().is_some_and(|f| f.iter().any(|x| x["crypt-mode"] == "encrypt" && x["filename"].as_str().is_some_and(|n| n.starts_with("whitepaper"))));
            json!({"time": chrono::DateTime::from_timestamp(t, 0).map(|d| d.to_rfc3339()), "snapshot": format!("host/{}/{}", s["backup-id"].as_str().unwrap_or(""), chrono::DateTime::from_timestamp(t, 0).map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default()),
                   "size": s["size"], "encrypted": encrypted, "key_fingerprint": s["fingerprint"], "protected": s["protected"]})
        })
        .collect();
    v.sort_by(|a, b| b["time"].as_str().cmp(&a["time"].as_str()));
    Ok(v)
}

/// Connectivity, fingerprint, credentials and (for encrypted backups) key checks without uploading anything.
pub fn pbs_test(cfg: &Config, pbs: &PbsCfg) -> Result<Value> {
    let version = client_available()
        .ok_or_else(|| anyhow!("proxmox-backup-client is not installed in this container"))?;
    let snaps = pbs_snapshots(cfg, pbs)?;
    let key = if pbs.encrypt {
        Some(key_status(cfg)?)
    } else {
        None
    };
    if pbs.encrypt && !key_path(cfg).exists() {
        bail!("encryption is enabled but no encryption key exists yet; create or import one first");
    }
    Ok(json!({"client": version, "snapshots": snaps.len(), "key": key}))
}

pub fn pbs_backup(
    cfg: &Config,
    pbs: &PbsCfg,
    stage: &Stage,
    include_thumbnails: bool,
) -> Result<Value> {
    if pbs.encrypt && !key_path(cfg).exists() {
        bail!(
            "encryption is enabled but no encryption key exists; create or import one in the backup settings"
        );
    }
    let mut c = pbs_command(cfg, pbs)?;
    c.arg("backup")
        .arg(format!("whitepaper-db.pxar:{}", stage.dir.display()))
        .arg(format!(
            "whitepaper-media.pxar:{}",
            cfg.media_root.join("documents").display()
        ))
        .args([
            "--backup-id",
            &pbs.backup_id,
            "--skip-lost-and-found",
            "true",
        ]);
    if pbs.change_detection {
        c.args(["--change-detection-mode", "metadata"]);
    }
    if !include_thumbnails {
        c.args(["--exclude", "thumbnails"]);
    }
    ns_args(&mut c, pbs);
    if pbs.encrypt {
        c.args([
            "--keyfile",
            &key_path(cfg).display().to_string(),
            "--crypt-mode",
            "encrypt",
        ]);
        if master_pub_path(cfg).exists() {
            c.args([
                "--master-pubkey-file",
                &master_pub_path(cfg).display().to_string(),
            ]);
        }
    } else {
        c.args(["--crypt-mode", "none"]);
    }
    let out = run(c, BACKUP_LIMIT).map_err(|e| anyhow!(friendly_pbs_error(&e)))?;
    let snapshot = out
        .lines()
        .find_map(|l| l.strip_prefix("Starting backup: "))
        .unwrap_or("")
        .trim()
        .to_string();
    let duration = out
        .lines()
        .find_map(|l| l.strip_prefix("Duration: "))
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(json!({"snapshot": snapshot, "duration": duration, "encrypted": pbs.encrypt}))
}

pub fn pbs_prune(cfg: &Config, pbs: &PbsCfg) -> Result<String> {
    let r = &pbs.prune;
    let mut c = pbs_command(cfg, pbs)?;
    c.args(["prune", &format!("host/{}", pbs.backup_id)]);
    for (flag, v) in [
        ("--keep-last", r.keep_last),
        ("--keep-daily", r.keep_daily),
        ("--keep-weekly", r.keep_weekly),
        ("--keep-monthly", r.keep_monthly),
        ("--keep-yearly", r.keep_yearly),
    ] {
        if v > 0 {
            c.args([flag, &v.to_string()]);
        }
    }
    ns_args(&mut c, pbs);
    run(c, ASK_LIMIT).map_err(|e| anyhow!("pruning failed (the PBS user needs the Datastore.Prune privilege, e.g. role DatastorePowerUser; alternatively use a prune job on the server): {e:#}"))
}

pub fn pbs_restore(
    cfg: &Config,
    pbs: &PbsCfg,
    snapshot: &str,
    to: &Path,
    force: bool,
    keyfile: Option<&Path>,
) -> Result<()> {
    let (data, media) = (to.join("data"), to.join("media").join("documents"));
    if has_data(to) && !force {
        bail!(
            "{} already contains data; restore into an empty directory (or pass --force)",
            to.display()
        );
    }
    std::fs::create_dir_all(&data)?;
    std::fs::create_dir_all(&media)?;
    make_way(&data)?;
    let res = (|| -> Result<()> {
        for (archive, dest) in [
            ("whitepaper-db.pxar", &data),
            ("whitepaper-media.pxar", &media),
        ] {
            let mut c = pbs_command(cfg, pbs)?;
            c.args(["restore", snapshot, archive, &dest.display().to_string()]);
            ns_args(&mut c, pbs);
            match keyfile {
                Some(k) => {
                    c.args(["--keyfile", &k.display().to_string()]);
                }
                None if key_path(cfg).exists() => {
                    c.args(["--keyfile", &key_path(cfg).display().to_string()]);
                }
                None => {}
            }
            run(c, BACKUP_LIMIT).map_err(|e| anyhow!("{}", friendly_pbs_error(&e)))?;
        }
        // the db archive also holds manifest.json; keep only the database next to the data directory
        let db = data.join("whitepaper.db");
        if !db.exists() {
            bail!("the snapshot does not contain whitepaper.db");
        }
        let (docs, _) = rusqlite_lite::check(&db)?;
        println!("restored database with {docs} documents; integrity check passed");
        Ok(())
    })();
    if res.is_err() && !force {
        // leave nothing half-restored behind
        let _ = std::fs::remove_dir_all(&data);
        let _ = std::fs::remove_dir_all(to.join("media"));
    }
    res
}

/// Before a database is replaced: what belongs to the old one must not be taken for the new one's.
fn make_way(data: &Path) -> Result<()> {
    crate::phone::drop_key(data)?;
    for f in ["whitepaper.db-wal", "whitepaper.db-shm"] {
        match std::fs::remove_file(data.join(f)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

/// Whether `to` already holds a database or media files (empty directories do not count).
fn has_data(to: &Path) -> bool {
    to.join("data/whitepaper.db").exists()
        || std::fs::read_dir(to.join("media/documents")).is_ok_and(|mut d| d.next().is_some())
        || std::fs::read_dir(to.join("media")).is_ok_and(|mut d| d.next().is_some())
}

// ---- encryption key management (proxmox-backup-client key ...) ---------------------------------------------------

pub fn key_status(cfg: &Config) -> Result<Value> {
    let p = key_path(cfg);
    if !p.exists() {
        return Ok(json!({"exists": false}));
    }
    let v: Value =
        serde_json::from_slice(&std::fs::read(&p)?).context("encryption key file is not valid")?;
    Ok(
        json!({"exists": true, "fingerprint": v["fingerprint"], "created": v["created"], "password_protected": !v["kdf"].is_null()}),
    )
}

/// Create a new key (no password, so scheduled backups run unattended) and return its text for safekeeping.
pub fn key_create(cfg: &Config) -> Result<String> {
    let p = key_path(cfg);
    if p.exists() {
        bail!(
            "an encryption key already exists; delete it first (backups made with it need it for restore)"
        );
    }
    std::fs::create_dir_all(secret_dir(cfg))?;
    let mut c = Command::new("proxmox-backup-client");
    c.args(["key", "create", &p.display().to_string(), "--kdf", "none"]);
    run(c, ASK_LIMIT)?;
    #[cfg(unix)]
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(std::fs::read_to_string(&p)?)
}

pub fn key_import(cfg: &Config, contents: &str) -> Result<()> {
    let v: Value = serde_json::from_str(contents.trim())
        .context("that is not a Proxmox Backup key file (expected JSON)")?;
    if v["data"].is_null() || v["fingerprint"].is_null() && v["kdf"].is_null() {
        bail!("that is not a Proxmox Backup key file");
    }
    if key_path(cfg).exists() {
        bail!("an encryption key already exists; delete it first");
    }
    write_secret(cfg, "pbs-encryption.key", contents.trim())
}

pub fn key_delete(cfg: &Config) -> Result<()> {
    let _ = std::fs::remove_file(key_path(cfg));
    Ok(())
}

// ---- orchestration -------------------------------------------------------------------------------------------------------

static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

struct RunGuard;
impl Drop for RunGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

pub fn local_passphrase(cfg: &Config) -> Option<String> {
    secret(cfg, "PAPERLESS_BACKUP_PASSPHRASE", "local-passphrase")
}

/// Run every enabled target. `only` restricts to "local" or "pbs". Returns the run id.
pub async fn run_backup(st: &AppState, trigger: &str, only: Option<&str>) -> Result<i64> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        bail!("a backup is already running");
    }
    let _guard = RunGuard;
    let s = settings(st).await?;
    let want_local = s.local.enabled && only.is_none_or(|o| o == "local");
    let want_pbs = s.pbs.enabled && only.is_none_or(|o| o == "pbs");
    if !want_local && !want_pbs {
        bail!("no backup target is enabled");
    }
    let id = crate::sql::query(
        "INSERT INTO backup_runs (started, trigger_source, status) VALUES (?, ?, 'running')",
    )
    .bind(crate::sql::now())
    .bind(trigger)
    .execute(&st.pool)
    .await?
    .last_insert_rowid();
    let mut results: Vec<Value> = vec![];
    let outcome = async {
        let stage = stage_database(st).await.context("creating the database snapshot")?;
        if want_local {
            let (cfg, dir, pass, thumbs, keep) = (st.cfg.clone(), PathBuf::from(&s.local.dir), local_passphrase(&st.cfg), s.local.include_thumbnails, s.local.keep_last);
            let (stage_dir, work) = (stage.dir.clone(), check_dir(&st.cfg));
            let (db_sha256, documents, schema_version) = (stage.db_sha256.clone(), stage.documents, stage.schema_version);
            let r = tokio::task::spawn_blocking(move || -> Result<Value> {
                let stage = Stage { dir: stage_dir, db_sha256, documents, schema_version };
                let info = write_archive(&cfg, &stage, &dir, pass.as_deref(), thumbs)?;
                std::mem::forget(stage); // the owner removes the staging directory
                // read it back: a backup that cannot be verified is not a backup
                let rep = verify_archive(&info.path, pass.as_deref(), &work);
                let bad = match &rep {
                    Ok(r) if r.ok => None,
                    Ok(r) => Some(r.problems.join("; ")),
                    Err(e) => Some(format!("{e:#}")),
                };
                if let Some(why) = bad {
                    // it would count as one of those to keep
                    remove_local(&info.path);
                    bail!("the new backup could not be read back and was removed; earlier ones are still there: {why}");
                }
                prune_local(&dir, keep)?;
                Ok(json!({"target": "local", "ok": true, "file": info.path.file_name().unwrap().to_string_lossy(), "size": info.size, "sha256": info.sha256, "files": info.files, "encrypted": pass.is_some(), "verified": true}))
            })
            .await?;
            results.push(r.unwrap_or_else(|e| json!({"target": "local", "ok": false, "error": format!("{e:#}")})));
        }
        if want_pbs {
            let (cfg, pbs, stage_dir, thumbs) = (st.cfg.clone(), s.pbs.clone(), stage.dir.clone(), s.local.include_thumbnails);
            let (db_sha256, documents, schema_version) = (stage.db_sha256.clone(), stage.documents, stage.schema_version);
            let r = tokio::task::spawn_blocking(move || -> Result<Value> {
                let stage = Stage { dir: stage_dir, db_sha256, documents, schema_version };
                let res = pbs_backup(&cfg, &pbs, &stage, thumbs);
                std::mem::forget(stage);
                let mut v = res?;
                if pbs.prune.enabled {
                    match pbs_prune(&cfg, &pbs) { Ok(_) => v["pruned"] = true.into(), Err(e) => v["prune_error"] = format!("{e:#}").into() }
                }
                v["target"] = "pbs".into();
                v["ok"] = true.into();
                Ok(v)
            })
            .await?;
            results.push(r.unwrap_or_else(|e| json!({"target": "pbs", "ok": false, "error": format!("{e:#}")})));
        }
        let cfg = st.cfg.clone();
        tokio::task::spawn_blocking(move || lost(&cfg, &stage)).await?
    }
    .await;
    let ok = results.iter().filter(|r| r["ok"] == true).count();
    let (status, error) = match (&outcome, ok, results.len()) {
        (Err(e), _, _) => ("failed", Some(format!("{e:#}"))),
        (Ok(lost), n, t) if n == t && t > 0 && !lost.is_empty() => {
            ("partial", Some(without_file(lost)))
        }
        (_, n, t) if n == t && t > 0 => ("success", None),
        (_, 0, _) => (
            "failed",
            results
                .iter()
                .find_map(|r| r["error"].as_str().map(String::from)),
        ),
        _ => (
            "partial",
            results
                .iter()
                .find_map(|r| r["error"].as_str().map(String::from)),
        ),
    };
    crate::sql::query(
        "UPDATE backup_runs SET finished = ?, status = ?, targets = ?, error = ? WHERE id = ?",
    )
    .bind(crate::sql::now())
    .bind(status)
    .bind(Value::Array(results).to_string())
    .bind(&error)
    .bind(id)
    .execute(&st.pool)
    .await?;
    crate::sql::query("DELETE FROM backup_runs WHERE id NOT IN (SELECT id FROM backup_runs ORDER BY id DESC LIMIT 100)").execute(&st.pool).await?;
    // stage directory is removed by the Stage drop of the outcome future; also sweep leftovers
    let _ = std::fs::remove_dir_all(secret_dir(&st.cfg).join("stage"));
    match status {
        "success" => tracing::info!("backup #{id} finished"),
        _ => tracing::error!(
            "backup #{id} {status}: {}",
            error.clone().unwrap_or_default()
        ),
    }
    Ok(id)
}

/// What people are told about documents whose file is gone from the server.
fn without_file(ids: &[i64]) -> String {
    let some: Vec<String> = ids.iter().take(20).map(|i| format!("#{i}")).collect();
    let more = if ids.len() > some.len() { ", …" } else { "" };
    format!(
        "Everything that is there was backed up, but the files of {} documents are missing on the server: {}{more}. An earlier backup may have them.",
        ids.len(),
        some.join(", ")
    )
}

fn remove_local(archive: &Path) {
    let _ = std::fs::remove_file(archive);
    let mut sum = archive.to_path_buf().into_os_string();
    sum.push(".sha256");
    let _ = std::fs::remove_file(sum);
}

pub fn prune_local(dir: &Path, keep_last: u32) -> Result<()> {
    if keep_last == 0 {
        return Ok(());
    }
    let mut files = list_local(dir)?;
    files.sort_by(|a, b| b.0.cmp(&a.0)); // newest first (timestamp in the name)
    for (name, _, _) in files.into_iter().skip(keep_last as usize) {
        remove_local(&dir.join(name));
    }
    Ok(())
}

/// (file name, size, modified) of backup archives in `dir`.
pub fn list_local(dir: &Path) -> Result<Vec<(String, u64, String)>> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(out);
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("whitepaper-backup-")
            && (name.ends_with(".tar.zst") || name.ends_with(".tar.zst.age"))
        {
            let m = e.metadata()?;
            let t: chrono::DateTime<chrono::Utc> = m.modified().map(Into::into).unwrap_or_default();
            out.push((name, m.len(), t.to_rfc3339()));
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(out)
}

// ---- scheduler ------------------------------------------------------------------------------------------------------------------

/// What stands beside a backup that ended with the server.
const INTERRUPTED: &str = "The server was stopped while the backup was running.";

pub fn spawn_scheduler(st: AppState) {
    tokio::spawn(async move {
        // nothing runs yet, so these never ended, and what they left is of no use
        for dir in [check_dir(&st.cfg), secret_dir(&st.cfg).join("stage")] {
            let _ = std::fs::remove_dir_all(dir);
        }
        let left = crate::sql::query(
            "UPDATE backup_runs SET status = 'failed', finished = ?, error = ? WHERE status = 'running'",
        )
        .bind(crate::sql::now())
        .bind(INTERRUPTED)
        .execute(&st.pool)
        .await;
        if let Err(e) = left {
            tracing::warn!("backup scheduler: {e:#}");
        }
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            if let Err(e) = tick(&st).await {
                tracing::warn!("backup scheduler: {e:#}");
            }
        }
    });
}

/// That time on that day. When clocks are put forward an hour is missing, and it is the time after it; when they are put
/// back an hour comes twice, and it is the first.
fn moment<T: chrono::TimeZone>(
    tz: &T,
    day: chrono::NaiveDate,
    time: chrono::NaiveTime,
) -> chrono::DateTime<T> {
    let local = day.and_time(time);
    let missing = || tz.from_local_datetime(&(local + chrono::Duration::hours(1)));
    tz.from_local_datetime(&local)
        .earliest()
        .or_else(|| missing().earliest())
        .unwrap_or_else(|| tz.from_utc_datetime(&local))
}

/// When a backup is due on that day, if it is.
fn due<T: chrono::TimeZone>(
    s: &Schedule,
    tz: &T,
    day: chrono::NaiveDate,
) -> Option<chrono::DateTime<T>> {
    use chrono::Datelike;
    let weekday = day.weekday().num_days_from_monday() as u8;
    let time = chrono::NaiveTime::parse_from_str(&s.time, "%H:%M").ok()?;
    (s.enabled && (s.weekdays.is_empty() || s.weekdays.contains(&weekday)))
        .then(|| moment(tz, day, time))
}

/// The next time the schedule starts a backup, after now.
pub fn next_run(s: &Schedule) -> Option<String> {
    let now = chrono::Local::now();
    (0..8)
        .filter_map(|n| due(s, &chrono::Local, now.date_naive() + chrono::Days::new(n)))
        .find(|t| *t > now)
        .map(|t| t.to_rfc3339())
}

async fn tick(st: &AppState) -> Result<()> {
    let s = settings(st).await?;
    let now = chrono::Local::now();
    let Some(due) = due(&s.schedule, &chrono::Local, now.date_naive()).filter(|t| *t <= now) else {
        return Ok(());
    };
    if is_running() {
        return Ok(());
    }
    // Once is enough, whether it succeeded or not. One that was interrupted is made up for, but not again and again: it may
    // be the backup that brings the server down.
    let (done, interrupted) = crate::sql::query_as::<(i64, i64)>(
        "SELECT coalesce(sum(error IS NOT ?1), 0), coalesce(sum(error IS ?1), 0) FROM backup_runs WHERE trigger_source = 'schedule' AND started >= ?2",
    )
    .bind(INTERRUPTED)
    .bind(due.to_utc().to_rfc3339())
    .fetch_optional(&st.pool)
    .await?
    .unwrap_or_default();
    if done > 0 || interrupted > 1 {
        return Ok(());
    }
    tracing::info!("starting scheduled backup");
    run_backup(st, "schedule", None).await?;
    Ok(())
}

pub async fn runs(st: &AppState, limit: i64) -> Result<Vec<Value>> {
    let rows = crate::sql::query("SELECT * FROM backup_runs ORDER BY id DESC LIMIT ?")
        .bind(limit)
        .fetch_all(&st.pool)
        .await?;
    Ok(rows
        .iter()
        .map(|r| json!({"id": r.get::<i64,_>("id"), "started": r.get::<String,_>("started"), "finished": r.get::<Option<String>,_>("finished"), "trigger": r.get::<String,_>("trigger_source"), "status": r.get::<String,_>("status"),
            "targets": serde_json::from_str::<Value>(r.get::<&str,_>("targets")).unwrap_or(json!([])), "error": r.get::<Option<String>,_>("error")}))
        .collect())
}

/// Write or remove a secret file from the settings API (`None` removes it).
pub fn set_secret(cfg: &Config, name: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(v) if !v.is_empty() => write_secret(cfg, name, v),
        _ => {
            let _ = std::fs::remove_file(secret_dir(cfg).join(name));
            Ok(())
        }
    }
}

pub fn secret_is_set(cfg: &Config, env_name: &str, stored: &str) -> bool {
    secret(cfg, env_name, stored).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Central Europe in 2026: summer time from 29 March, 2:00, to 25 October, 3:00.
    #[derive(Clone, Copy, Debug)]
    struct Vienna;
    impl chrono::TimeZone for Vienna {
        type Offset = chrono::FixedOffset;
        fn from_offset(_: &Self::Offset) -> Self {
            Vienna
        }
        fn offset_from_local_date(
            &self,
            day: &chrono::NaiveDate,
        ) -> chrono::MappedLocalTime<Self::Offset> {
            self.offset_from_local_datetime(&day.and_time(chrono::NaiveTime::MIN))
        }
        fn offset_from_local_datetime(
            &self,
            t: &chrono::NaiveDateTime,
        ) -> chrono::MappedLocalTime<Self::Offset> {
            use chrono::MappedLocalTime as M;
            let h = |n| chrono::FixedOffset::east_opt(n * 3600).unwrap();
            match t.to_string().as_str() {
                t if !("2026-03-29 02:00:00".."2026-10-25 03:00:00").contains(&t) => {
                    M::Single(h(1))
                }
                t if t < "2026-03-29 03:00:00" => M::None,
                t if t < "2026-10-25 02:00:00" => M::Single(h(2)),
                _ => M::Ambiguous(h(2), h(1)),
            }
        }
        fn offset_from_utc_date(&self, day: &chrono::NaiveDate) -> Self::Offset {
            self.offset_from_utc_datetime(&day.and_time(chrono::NaiveTime::MIN))
        }
        fn offset_from_utc_datetime(&self, t: &chrono::NaiveDateTime) -> Self::Offset {
            let summer = ("2026-03-29 01:00:00".."2026-10-25 01:00:00").contains(&&*t.to_string());
            chrono::FixedOffset::east_opt(if summer { 7200 } else { 3600 }).unwrap()
        }
    }

    #[test]
    fn a_backup_is_due_every_day_whatever_the_clocks_do() {
        let s = Schedule {
            enabled: true,
            time: "02:30".into(),
            weekdays: vec![],
        };
        let at = |s: &Schedule, day: &str| {
            due(s, &Vienna, day.parse().unwrap()).map(|t| t.to_utc().format("%F %H:%M").to_string())
        };
        for (day, utc) in [
            ("2026-01-15", "2026-01-15 01:30"),
            // there is no half past two on this day, and two of them on the other
            ("2026-03-29", "2026-03-29 01:30"),
            ("2026-07-15", "2026-07-15 00:30"),
            ("2026-10-25", "2026-10-25 00:30"),
        ] {
            assert_eq!(at(&s, day).as_deref(), Some(utc), "{day}");
        }
        // a Thursday
        let thursdays = |weekdays| Schedule {
            weekdays,
            ..s.clone()
        };
        assert!(at(&thursdays(vec![3]), "2026-01-15").is_some());
        assert!(at(&thursdays(vec![0, 6]), "2026-01-15").is_none());
        assert!(next_run(&s).unwrap() > chrono::Local::now().to_rfc3339());
        assert!(
            next_run(&Schedule {
                enabled: false,
                ..s
            })
            .is_none()
        );
    }

    #[tokio::test]
    async fn an_interrupted_backup_is_made_up_for_but_not_forever() {
        let (st, root) = test_state().await;
        let patch = json!({"schedule": {"enabled": true, "time": "00:00", "weekdays": []}, "local": {"dir": root.join("b").display().to_string()}});
        save_settings(&st, &patch).await.unwrap();
        let count = async || {
            crate::sql::scalar::<i64>("SELECT count(*) FROM backup_runs")
                .fetch_one(&st.pool)
                .await
                .unwrap()
        };
        let interrupted = async || {
            crate::sql::query("INSERT INTO backup_runs (started, trigger_source, status, error) VALUES (?, 'schedule', 'failed', ?)")
                .bind(crate::sql::now()).bind(INTERRUPTED).execute(&st.pool).await.unwrap();
        };
        interrupted().await;
        tick(&st).await.unwrap();
        assert_eq!(count().await, 2, "made up for");
        tick(&st).await.unwrap();
        assert_eq!(count().await, 2, "once a day");
        crate::sql::query("DELETE FROM backup_runs")
            .execute(&st.pool)
            .await
            .unwrap();
        interrupted().await;
        interrupted().await;
        tick(&st).await.unwrap();
        assert_eq!(
            count().await,
            2,
            "it may be the backup that brings the server down"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    async fn test_state() -> (AppState, PathBuf) {
        let root = std::env::temp_dir().join(format!("wp-backup-test-{}", uuid::Uuid::new_v4()));
        let mut cfg = Config::from_env().unwrap();
        cfg.data_dir = root.join("data");
        cfg.media_root = root.join("media");
        for d in [cfg.originals_dir(), cfg.archive_dir(), cfg.thumbs_dir()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let pool = crate::db::connect(&cfg.db_path()).await.unwrap();
        let now = "2026-01-01T00:00:00+00:00";
        for i in 1..=3 {
            crate::sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename) VALUES (?,?,?,?,?,?,?,?,?)")
                .bind(i).bind(format!("Dokument {i}")).bind("Größe äöü").bind("text/plain").bind(format!("c{i}")).bind("2024-01-01").bind(now).bind(now).bind(format!("{i:07}.txt")).execute(&pool).await.unwrap();
            std::fs::write(
                cfg.originals_dir().join(format!("{i:07}.txt")),
                format!("content of document {i}\n").repeat(100),
            )
            .unwrap();
        }
        std::fs::create_dir_all(cfg.originals_dir().join("sub/dir")).unwrap();
        std::fs::write(
            cfg.originals_dir().join("sub/dir/nested.bin"),
            vec![7u8; 5000],
        )
        .unwrap();
        std::fs::write(cfg.thumbs_dir().join("0000001.webp"), b"thumb").unwrap();
        (
            AppState {
                pool,
                cfg: Arc::new(cfg),
                wake: Arc::new(tokio::sync::Notify::new()),
                import: Default::default(),
            },
            root,
        )
    }

    #[tokio::test]
    async fn local_archive_roundtrip_plain_and_encrypted() {
        let (st, root) = test_state().await;
        let out = root.join("out");
        for pass in [None, Some("correct horse battery staple")] {
            let stage = stage_database(&st).await.unwrap();
            assert_eq!(stage.documents, 3);
            let info = write_archive(&st.cfg, &stage, &out, pass, true).unwrap();
            assert!(info.size > 0 && info.files == 5);
            assert_eq!(
                info.path.extension().is_some_and(|e| e == "age"),
                pass.is_some()
            );
            // encrypted archives are not readable without the passphrase, and the plaintext never appears on disk
            let raw = std::fs::read(&info.path).unwrap();
            assert!(
                !raw.windows(8).any(|w| w == b"Dokument")
                    && !raw.windows(9).any(|w| w == b"SQLite fo")
            );
            if pass.is_some() {
                assert!(
                    verify_archive(&info.path, None, &root)
                        .unwrap_err()
                        .to_string()
                        .contains("passphrase")
                );
                assert!(
                    verify_archive(&info.path, Some("wrong"), &root)
                        .unwrap_err()
                        .to_string()
                        .contains("wrong passphrase")
                );
            }
            let rep = verify_archive(&info.path, pass, &root).unwrap();
            assert!(
                rep.ok && rep.documents == 3 && rep.files_checked == 6,
                "{rep:?}"
            );
            // restore into an empty directory reproduces database and media byte for byte
            let to = root.join(format!("restore-{}", pass.is_some()));
            restore_archive(&info.path, &to, pass, false).unwrap();
            assert_eq!(
                rusqlite_lite::check(&to.join("data/whitepaper.db"))
                    .unwrap()
                    .0,
                3
            );
            assert_eq!(
                std::fs::read(to.join("media/documents/originals/sub/dir/nested.bin")).unwrap(),
                vec![7u8; 5000]
            );
            assert_eq!(
                std::fs::read(to.join("media/documents/thumbnails/0000001.webp")).unwrap(),
                b"thumb"
            );
            // never over existing data without --force
            assert!(
                restore_archive(&info.path, &to, pass, false)
                    .unwrap_err()
                    .to_string()
                    .contains("already contains data")
            );
            let left = [
                crate::phone::KEY_FILE,
                "whitepaper.db-wal",
                "whitepaper.db-shm",
            ]
            .map(|f| to.join("data").join(f));
            for f in &left {
                std::fs::write(f, b"of the old database").unwrap();
            }
            assert!(restore_archive(&info.path, &to, pass, true).is_ok());
            assert!(left.iter().all(|f| !f.exists()));
        }
        assert_eq!(list_local(&out).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn what_happens_to_files_during_a_backup_does_no_harm() {
        let (st, root) = test_state().await;
        let out = PathBuf::from(settings(&st).await.unwrap().local.dir);
        std::fs::create_dir_all(&out).unwrap();
        let now = std::time::SystemTime::now();
        for (name, hours) in [
            ("whitepaper-backup-1.tar.zst.partial", 30),
            ("whitepaper-backup-2.tar.zst.partial", 2),
        ] {
            let f = std::fs::File::create(out.join(name)).unwrap();
            f.set_modified(now - std::time::Duration::from_secs(hours * 3600))
                .unwrap();
        }

        // the first gets another name after the database was copied
        let stage = stage_database(&st).await.unwrap();
        let files = st.cfg.originals_dir();
        std::fs::rename(files.join("0000001.txt"), files.join("new.txt")).unwrap();
        crate::sql::query("UPDATE documents SET filename = 'new.txt' WHERE id = 1")
            .execute(&st.pool)
            .await
            .unwrap();
        assert_eq!(lost(&st.cfg, &stage).unwrap(), [0i64; 0]);
        let info = write_archive(&st.cfg, &stage, &out, None, true).unwrap();
        let to = root.join("restored");
        restore_archive(&info.path, &to, None, false).unwrap();
        for (_, archive, name) in rusqlite_lite::files(&to.join("data/whitepaper.db")).unwrap() {
            let restored = to.join(place(&st.cfg, archive, &name).1);
            assert!(restored.exists(), "{name} is missing");
        }
        assert_eq!(
            to.read_dir().unwrap().count(),
            2,
            "data and media, and no copy that was checked"
        );
        let left = |end: &str| {
            let names = out.read_dir().unwrap().flatten().map(|e| e.file_name());
            names.filter(|n| n.to_string_lossy().ends_with(end)).count()
        };
        assert_eq!(
            left(PARTIAL),
            1,
            "only the one that may still be written to"
        );

        // a file that is gone altogether is no reason to have no backup, but somebody has to know
        let run = async || {
            run_backup(&st, "manual", None).await.unwrap();
            runs(&st, 1).await.unwrap().remove(0)
        };
        assert_eq!(run().await["status"], "success");
        std::fs::remove_file(files.join("0000003.txt")).unwrap();
        // two of the same second would have the same name
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        let r = run().await;
        assert_eq!(
            (&r["status"], &r["targets"][0]["ok"]),
            (&json!("partial"), &json!(true))
        );
        assert!(
            r["error"]
                .as_str()
                .unwrap()
                .contains("missing on the server: #3."),
            "{r}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn damaged_archive_is_detected_and_retention_prunes() {
        let (st, root) = test_state().await;
        let out = root.join("out");
        let stage = stage_database(&st).await.unwrap();
        let info = write_archive(&st.cfg, &stage, &out, None, false).unwrap();
        // flip one byte in the middle of the compressed stream
        let mut b = std::fs::read(&info.path).unwrap();
        let mid = b.len() / 2;
        b[mid] ^= 0xff;
        std::fs::write(&info.path, b).unwrap();
        let r = verify_archive(&info.path, None, &root);
        assert!(r.is_err() || !r.unwrap().ok, "corruption must not verify");
        // retention keeps the newest N archives (names carry the timestamp) and removes their checksum files
        for i in 1..=5 {
            let n = format!("whitepaper-backup-2026010{i}T000000Z.tar.zst");
            std::fs::write(out.join(&n), b"x").unwrap();
            std::fs::write(out.join(format!("{n}.sha256")), b"x").unwrap();
        }
        prune_local(&out, 2).unwrap();
        let names: Vec<String> = list_local(&out).unwrap().into_iter().map(|x| x.0).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(
            !out.join("whitepaper-backup-20260101T000000Z.tar.zst.sha256")
                .exists()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// Whoever hands over an archive must not get to write outside the target directory.
    #[tokio::test]
    async fn restore_stays_inside_the_target() {
        let (st, root) = test_state().await;
        let stage = stage_database(&st).await.unwrap();
        let db = std::fs::read(stage.dir.join("whitepaper.db")).unwrap();
        let manifest = json!({"format": 1, "app_version": "x", "created": "x", "schema_version": 1, "documents": 3, "db_sha256": stage.db_sha256, "media": []}).to_string();
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let abs = format!("media/{}/file", outside.display());
        for (n, (name, link)) in [
            (abs.as_str(), None),
            ("media/../../outside/file", None),
            ("media/link", Some(&outside)),
        ]
        .into_iter()
        .enumerate()
        {
            let file = root.join(format!("{n}.tar.zst"));
            let enc = zstd::stream::write::Encoder::new(std::fs::File::create(&file).unwrap(), 1)
                .unwrap();
            let mut tar = tar::Builder::new(enc);
            let mut add = |name: &str, data: &[u8], link: Option<&PathBuf>| {
                let mut h = tar::Header::new_gnu();
                // written directly: the library refuses such names
                h.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
                h.set_size(data.len() as u64);
                h.set_mode(0o600);
                if let Some(to) = link {
                    h.set_entry_type(tar::EntryType::Symlink);
                    h.set_link_name(to).unwrap();
                }
                h.set_cksum();
                tar.append(&h, data).unwrap();
            };
            add("whitepaper.db", &db, None);
            add("manifest.json", manifest.as_bytes(), None);
            add(name, if link.is_some() { b"" } else { b"x" }, link);
            if link.is_some() {
                add("media/link/file", b"x", None);
            }
            tar.into_inner().unwrap().finish().unwrap();
            let r = restore_archive(&file, &root.join(format!("to{n}")), None, false);
            assert!(!outside.join("file").exists(), "{name}");
            let e = r.unwrap_err().to_string();
            assert!(e.contains("unsafe path"), "{name}: {e}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settings_validation() {
        assert!(valid_fingerprint(
            "23:74:a8:de:10:6b:22:43:47:7f:d8:42:92:24:d4:ce:fa:0c:50:77:fa:c1:f6:a4:34:e5:c6:5f:92:57:37:5c"
        ));
        assert!(!valid_fingerprint("23:74:a8") && !valid_fingerprint(""));
        assert!(
            valid_repository("backup@pbs@192.168.1.5:8007:store")
                && valid_repository("user@pbs!token@pbs.example:store")
        );
        assert!(!valid_repository("store") && !valid_repository("host:store"));
        let mut s = Settings::default();
        s.pbs.enabled = true;
        s.pbs.repository = "backup@pbs@h:store".into();
        assert!(validate_settings(&s).unwrap_err().contains("fingerprint"));
        s.pbs.fingerprint = "23:74:a8:de:10:6b:22:43:47:7f:d8:42:92:24:d4:ce:fa:0c:50:77:fa:c1:f6:a4:34:e5:c6:5f:92:57:37:5c".into();
        assert!(validate_settings(&s).is_ok());
        s.schedule.time = "25:99".into();
        assert!(validate_settings(&s).is_err());
    }

    #[test]
    fn key_files_are_validated() {
        let mut cfg = Config::from_env().unwrap();
        cfg.data_dir = std::env::temp_dir().join(format!("wp-key-test-{}", uuid::Uuid::new_v4()));
        assert!(key_import(&cfg, "not json").is_err());
        assert!(key_import(&cfg, "{\"foo\": 1}").is_err());
        let key = r#"{"kdf":null,"created":"2026-12-14T16:35:14+01:00","modified":"2026-12-14T16:35:14+01:00","data":"x6Peu35BKIMsWMnG3Irt++UFZ1Cf0h0UGfij6FF1h8Q=","fingerprint":"01:d7:1a:ed:b8:13:ee:7b:77:e3:a4:f1:78:53:91:47:4b:6f:63:f0:4e:8c:50:39:9e:a8:0d:73:ee:4b:4d:00"}"#;
        key_import(&cfg, key).unwrap();
        assert_eq!(
            key_status(&cfg).unwrap()["fingerprint"]
                .as_str()
                .unwrap()
                .len(),
            95
        );
        assert!(
            key_import(&cfg, key).is_err(),
            "must not silently replace an existing key"
        );
        key_delete(&cfg).unwrap();
        assert_eq!(key_status(&cfg).unwrap()["exists"], false);
        let _ = std::fs::remove_dir_all(&cfg.data_dir);
    }

    /// What the Android app writes: files first, `phone.json` with their checksums last.
    fn phone_backup(path: &Path, files: &[(&str, &[u8])], sums: Option<&str>, pass: Option<&str>) {
        let mut tar = tar::Builder::new(vec![]);
        let mut add = |name: &str, b: &[u8]| {
            let mut h = tar::Header::new_gnu();
            h.set_size(b.len() as u64);
            h.set_mode(0o600);
            // set directly: `append_data` refuses the paths this test is about
            h.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
            h.set_cksum();
            tar.append(&h, b).unwrap();
        };
        let mut listed = serde_json::Map::new();
        for (n, b) in files {
            add(n, b);
            let sum = crate::enc::hex(Sha256::digest(b));
            listed.insert(n.to_string(), sums.unwrap_or(&sum).into());
        }
        let phone = json!({"format": 1, "files": listed,
            "uploads": [{"path": "uploads/0000", "name": "../../evil.pdf"}]});
        add("phone.json", phone.to_string().as_bytes());
        let z = zstd::encode_all(&tar.into_inner().unwrap()[..], 1).unwrap();
        let out = match pass {
            None => z,
            Some(p) => {
                let e = age::Encryptor::with_user_passphrase(SecretString::from(p.to_string()));
                let mut w = e.wrap_output(vec![]).unwrap();
                w.write_all(&z).unwrap();
                w.finish().unwrap()
            }
        };
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn unpacks_phone_backups_and_refuses_bad_ones() {
        let root = std::env::temp_dir().join(format!("wp-phone-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        // no .age in the name: it is recognised by its contents
        let f = root.join("download");
        let files: &[(&str, &[u8])] = &[("manifest.json", b"[]"), ("uploads/0000", b"%PDF")];
        let to = |n: &str| root.join(n);

        phone_backup(&f, files, None, Some("pw"));
        let up = unpack_phone_backup(&f, &to("a"), Some("pw")).unwrap();
        assert_eq!(
            up,
            [(to("a").join("uploads/0000"), "evil.pdf".to_string())],
            "only the name of the file counts, not its path"
        );
        assert!(unpack_phone_backup(&f, &to("b"), Some("no")).is_err());
        assert!(unpack_phone_backup(&f, &to("b"), None).is_err());

        phone_backup(&f, files, Some("00"), None);
        let e = unpack_phone_backup(&f, &to("c"), None).unwrap_err();
        assert!(e.to_string().contains("damaged"), "{e}");
        phone_backup(&f, &[("../outside", b"x")], None, None);
        let e = unpack_phone_backup(&f, &to("d"), None).unwrap_err();
        assert!(e.to_string().contains("unexpected entry"), "{e}");
        assert!(!to("outside").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
