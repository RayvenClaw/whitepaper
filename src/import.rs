//! Imports paperless-ngx exporter bundles (manifest.json + files, as a directory or a ZIP file).
//!
//! An import adds to what is here and never replaces it. Ids are kept where they are free, so an import into an
//! empty archive keeps all of them; what is already here (accounts, groups and custom fields by name, labels by name
//! and owner, documents by content) is used instead of imported twice, so importing again only adds what is new.
//! The database changes in one transaction at the end: an import that fails leaves nothing behind.
use crate::{auth, files, sql, state::AppState, unzip};
use anyhow::{Context, Result, bail};
use md5::Md5;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Called with the current step, and how much of it is done and in total.
pub type Progress = Arc<dyn Fn(&'static str, u64, u64) + Send + Sync>;

// ---- reading the manifest ------------------------------------------------------------------------------------
fn fields(r: &Value) -> &Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    r.get("fields")
        .and_then(|f| f.as_object())
        .unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}
fn s(f: &Map<String, Value>, k: &str) -> String {
    os(f, k).unwrap_or_default()
}
fn os(f: &Map<String, Value>, k: &str) -> Option<String> {
    f.get(k).and_then(|v| v.as_str()).map(str::to_string)
}
fn i(f: &Map<String, Value>, k: &str) -> Option<i64> {
    f.get(k).and_then(|v| v.as_i64())
}
fn b(f: &Map<String, Value>, k: &str, d: bool) -> i64 {
    f.get(k).and_then(|v| v.as_bool()).unwrap_or(d) as i64
}
fn list<'a>(f: &'a Map<String, Value>, k: &str) -> impl Iterator<Item = &'a Value> {
    f.get(k).and_then(|v| v.as_array()).into_iter().flatten()
}
fn time(f: &Map<String, Value>, k: &str) -> String {
    os(f, k).unwrap_or_else(crate::sql::now)
}

/// Django permission lists: pks (resolved through `auth.permission`), `[codename, app, model]` natural keys, or plain codenames.
fn perms(f: &Map<String, Value>, k: &str, names: &HashMap<i64, String>) -> String {
    let v: Vec<Value> = list(f, k)
        .filter_map(|p| match p {
            Value::Array(x) => x.first().cloned(),
            Value::String(_) => Some(p.clone()),
            Value::Number(n) => n
                .as_i64()
                .and_then(|i| names.get(&i))
                .map(|c| Value::String(c.clone())),
            _ => None,
        })
        .collect();
    Value::Array(v).to_string()
}

/// The day of a document. Before 2.16 paperless-ngx stored a time, usually midnight where the server was, which in
/// UTC may be the day before: a time on the hour (or half or quarter hour) is taken as such a midnight.
fn day(created: Option<String>) -> String {
    use chrono::Timelike;
    let Some(c) = created.filter(|c| !c.is_empty()) else {
        return chrono::Utc::now().date_naive().to_string();
    };
    match chrono::DateTime::parse_from_rfc3339(&c) {
        Ok(t) => {
            let mut t = t.to_utc();
            if t.second() == 0 && t.nanosecond() == 0 && t.minute() % 15 == 0 {
                t += chrono::Duration::hours(12);
            }
            t.date_naive().to_string()
        }
        Err(_) => c.chars().take(10).collect(),
    }
}

/// SHA-256 of a file, and whether it has the checksum the manifest states (MD5 or, since 3.0, SHA-256).
fn hash(path: &Path, expected: &str) -> Result<(String, bool)> {
    let mut f = std::fs::File::open(path)?;
    let (mut sha, mut md5) = (Sha256::new(), Md5::new());
    let want_md5 = expected.len() == 32;
    let mut buf = vec![0u8; 1 << 18];
    loop {
        let n = std::io::Read::read(&mut f, &mut buf)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
        if want_md5 {
            md5.update(&buf[..n]);
        }
    }
    let sha = crate::enc::hex(sha.finalize());
    let ok = match expected.len() {
        32 => crate::enc::hex(md5.finalize()) == expected.to_lowercase(),
        64 => sha == expected.to_lowercase(),
        _ => true,
    };
    Ok((sha, ok))
}

pub struct Bundle {
    dir: PathBuf,
    records: Vec<Value>,
}

/// One document to import; file versions of paperless-ngx 3.x are already folded into it.
#[derive(Clone)]
struct Doc {
    rec: usize,
    /// The record with the newest file and text: `rec` itself, or a later version.
    src: usize,
    /// The name of the file in the export.
    name: String,
    file: PathBuf,
    sha: String,
    archive: Option<(PathBuf, String)>,
    thumb: Option<PathBuf>,
}

/// A bundle whose files were read and compared with the manifest.
pub struct Checked {
    bundle: Bundle,
    docs: Vec<Doc>,
    pub problems: Vec<String>,
}

/// Every manifest of the export in `dir`. The export may be one or more directories down (a zipped folder), and
/// `document_exporter --split-manifest` puts one more manifest next to each document.
fn open(dir: &Path) -> Result<Bundle> {
    let mut level = vec![dir.to_path_buf()];
    let root = loop {
        if let Some(d) = level.iter().find(|d| d.join("manifest.json").is_file()) {
            break d.clone();
        }
        let mut next = vec![];
        for d in &level {
            for e in std::fs::read_dir(d)?.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    next.push(e.path());
                }
            }
        }
        if next.is_empty() {
            bail!(
                "no manifest.json found: this is not an export made with paperless-ngx's document_exporter"
            );
        }
        next.sort();
        level = next;
    };
    let mut paths = vec![];
    let mut dirs = vec![root.clone()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d)?.flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                dirs.push(p);
            } else if name.ends_with("-manifest.json") || p == root.join("manifest.json") {
                paths.push(p);
            }
        }
    }
    paths.sort();
    let mut records = vec![];
    for p in paths {
        let v: Value = serde_json::from_slice(&std::fs::read(&p)?)
            .with_context(|| format!("{} is damaged", p.display()))?;
        if let Value::Array(a) = v {
            records.extend(a);
        }
    }
    Ok(Bundle { dir: root, records })
}

/// Reads the bundle in `dir` and compares its files with the manifest.
pub fn check(dir: &Path, progress: &Progress) -> Result<Checked> {
    let bundle = open(dir)?;
    let docs: Vec<usize> = (0..bundle.records.len())
        .filter(|&n| bundle.records[n]["model"] == "documents.document")
        .collect();
    let rec = |n: usize| &bundle.records[n];
    if !docs.is_empty()
        && docs
            .iter()
            .all(|&n| rec(n)["__exported_file_name__"].is_null())
    {
        bail!("the export contains no files; make it without --data-only");
    }
    // file versions are separate records that point at a root document; the newest one counts
    let mut latest: HashMap<i64, usize> = HashMap::new();
    for &n in &docs {
        if let Some(root) = i(fields(rec(n)), "root_document") {
            let best = latest.entry(root).or_insert(n);
            if rec(*best)["pk"].as_i64() < rec(n)["pk"].as_i64() {
                *best = n;
            }
        }
    }
    let roots: Vec<usize> = docs
        .into_iter()
        .filter(|&n| i(fields(rec(n)), "root_document").is_none())
        .collect();
    let mut problems = vec![];
    // the manifest is untrusted: only names inside the export
    let path = |v: &Value| -> Option<(String, PathBuf)> {
        let name = v.as_str().filter(|n| unzip::is_plain(n))?;
        let p = bundle.dir.join(name);
        // no links either, they could point to any file of the server
        let real = p.canonicalize().ok()?;
        (p.is_file() && real.starts_with(bundle.dir.canonicalize().ok()?))
            .then(|| (name.to_string(), p))
    };
    let mut out = vec![];
    for (done, &n) in roots.iter().enumerate() {
        progress("verify", done as u64, roots.len() as u64);
        let r = rec(n);
        let id = r["pk"].as_i64().context("document without an id")?;
        let src = latest.get(&id).copied().unwrap_or(n);
        let (r2, f2) = (rec(src), fields(rec(src)));
        let label = || {
            let title = s(fields(r), "title");
            let file = r2["__exported_file_name__"].as_str().unwrap_or("no file");
            format!("document {id} “{title}” ({file})")
        };
        let Some((name, file)) = path(&r2["__exported_file_name__"]) else {
            problems.push(format!("missing file: {}", label()));
            continue;
        };
        let (sha, ok) = hash(&file, &s(f2, "checksum"))?;
        if !ok {
            problems.push(format!("checksum mismatch: {}", label()));
        }
        let mut archive = None;
        if !r2["__exported_archive_name__"].is_null() {
            match path(&r2["__exported_archive_name__"]) {
                Some((_, p)) => {
                    let (sha, ok) = hash(&p, &s(f2, "archive_checksum"))?;
                    if !ok {
                        problems.push(format!("checksum mismatch in the PDF of {}", label()));
                    }
                    archive = Some((p, sha));
                }
                None => problems.push(format!("missing PDF of {}", label())),
            }
        }
        let thumb = path(&r2["__exported_thumbnail_name__"])
            .or_else(|| path(&r["__exported_thumbnail_name__"]))
            .map(|t| t.1);
        out.push(Doc {
            rec: n,
            src,
            name,
            file,
            sha,
            archive,
            thumb,
        });
    }
    progress("verify", roots.len() as u64, roots.len() as u64);
    Ok(Checked {
        bundle,
        docs: out,
        problems,
    })
}

// ---- what is here already ------------------------------------------------------------------------------------
/// Recognises documents that are here already, by content, or as imported earlier if their file was changed since.
struct Present {
    sha: HashMap<String, i64>,
    added: HashMap<(String, String), i64>,
}
impl Present {
    async fn load(st: &AppState) -> Result<Self> {
        let mut p = Present {
            sha: HashMap::new(),
            added: HashMap::new(),
        };
        for r in sql::query("SELECT id, checksum, added, original_filename FROM documents")
            .fetch_all(&st.pool)
            .await?
        {
            let id: i64 = r.get("id");
            p.sha.insert(r.get("checksum"), id);
            let name: Option<String> = r.get("original_filename");
            p.added
                .insert((r.get("added"), name.unwrap_or_default()), id);
        }
        Ok(p)
    }
    fn find(&self, d: &Doc, records: &[Value]) -> Option<i64> {
        let f = fields(&records[d.rec]);
        self.sha.get(&d.sha).copied().or_else(|| {
            let key = (os(f, "added")?, original_name(d, records));
            self.added.get(&key).copied()
        })
    }
}

fn original_name(d: &Doc, records: &[Value]) -> String {
    os(fields(&records[d.rec]), "original_filename")
        .or_else(|| os(fields(&records[d.src]), "original_filename"))
        .unwrap_or_else(|| {
            Path::new(&d.name)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
}

/// What an import would do, for people to look at before it starts.
#[derive(Serialize, Clone, Default)]
pub struct Summary {
    pub documents: usize,
    pub already_here: usize,
    pub tags: usize,
    pub correspondents: usize,
    pub document_types: usize,
    pub storage_paths: usize,
    pub custom_fields: usize,
    pub saved_views: usize,
    pub new_users: Vec<String>,
    /// Accounts that exist here too and stay as they are.
    pub kept_users: Vec<String>,
    /// What whitepaper has no use for, by kind.
    pub not_imported: BTreeMap<&'static str, usize>,
    pub problems: Vec<String>,
}

const UNSUPPORTED: [(&str, &str); 4] = [
    (
        "socialaccount.socialaccount",
        "sign-ins with other services",
    ),
    ("documents.workflow", "workflows"),
    ("paperless_mail.mailaccount", "mail accounts"),
    ("paperless_mail.mailrule", "mail rules"),
];

pub async fn summary(st: &AppState, c: &Checked) -> Result<Summary> {
    let records = &c.bundle.records;
    let count = |m: &str| records.iter().filter(|r| r["model"] == m).count();
    let present = Present::load(st).await?;
    let here = c
        .docs
        .iter()
        .filter(|d| present.find(d, records).is_some())
        .count();
    let names: Vec<String> = sql::scalar("SELECT lower(username) FROM users")
        .fetch_all(&st.pool)
        .await?;
    let (kept_users, new_users) = records
        .iter()
        .filter(|r| r["model"] == "auth.user")
        .map(|r| s(fields(r), "username"))
        .partition(|n| names.contains(&n.to_ascii_lowercase()));
    Ok(Summary {
        documents: c.docs.len(),
        already_here: here,
        tags: count("documents.tag"),
        correspondents: count("documents.correspondent"),
        document_types: count("documents.documenttype"),
        storage_paths: count("documents.storagepath"),
        custom_fields: count("documents.customfield"),
        saved_views: count("documents.savedview"),
        new_users,
        kept_users,
        not_imported: UNSUPPORTED
            .iter()
            .map(|(m, name)| (*name, count(m)))
            .filter(|(_, n)| *n > 0)
            .collect(),
        problems: c.problems.clone(),
    })
}

// ---- importing -----------------------------------------------------------------------------------------------
#[derive(Serialize, Clone, Default, Debug)]
pub struct Report {
    pub imported: usize,
    pub already_here: usize,
    /// Documents that got a new number because theirs was taken.
    pub renumbered: usize,
    pub new_users: Vec<String>,
    pub warnings: Vec<String>,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "imported {} documents", self.imported)?;
        if self.already_here > 0 {
            write!(f, ", {} were here already", self.already_here)?;
        }
        if self.renumbered > 0 {
            write!(
                f,
                ", {} of them with a new number because theirs was taken",
                self.renumbered
            )?;
        }
        if !self.new_users.is_empty() {
            write!(f, "\nnew accounts: {}", self.new_users.join(", "))?;
        }
        for w in &self.warnings {
            write!(f, "\nnote: {w}")?;
        }
        Ok(())
    }
}

/// Hands out ids: the wanted one if it is free, otherwise one that nothing here or in the export uses.
struct Ids {
    taken: HashSet<i64>,
    next: i64,
}
impl Ids {
    async fn new(
        tx: &mut sql::Conn,
        table: &str,
        wanted: impl Iterator<Item = i64>,
    ) -> Result<Ids> {
        let taken: HashSet<i64> = sql::scalar(format!("SELECT id FROM {table}"))
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
        let max = wanted.chain(taken.iter().copied()).max().unwrap_or(0);
        Ok(Ids {
            taken,
            next: max.max(0) + 1,
        })
    }
    fn give(&mut self, want: Option<i64>) -> i64 {
        match want {
            Some(w) if w > 0 && self.taken.insert(w) => w,
            _ => {
                self.next += 1;
                self.next - 1
            }
        }
    }
}

/// `name`, or `name (2)` and so on if it is taken; compared like the database does.
fn free_name(taken: &mut HashSet<String>, name: &str) -> String {
    let mut out = name.to_string();
    let mut n = 1;
    while !taken.insert(out.to_ascii_lowercase()) {
        n += 1;
        out = format!("{name} ({n})");
    }
    out
}

/// Deletes what it knows of unless told that all went well.
#[derive(Default)]
struct Cleanup(Vec<PathBuf>);
impl Drop for Cleanup {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
        }
    }
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    std::fs::copy(from, to)
        .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    Ok(())
}

/// Puts a staged file at `dir/want`, or a free name like it; returns the name.
fn place(from: &Path, dir: &Path, want: &str, placed: &mut Cleanup) -> Result<String> {
    let name = files::unique(dir, want, None);
    let to = dir.join(&name);
    placed.0.push(to.clone());
    // staged files are ours and on the same disk, so a second name is enough; not every file system has those
    if std::fs::hard_link(from, &to).is_err() {
        copy(from, &to)?;
    }
    Ok(name)
}

type IdMap = HashMap<i64, i64>;

/// Points the ids inside a saved view's filter at what they became here.
fn map_rule(rule: i64, value: Option<String>, maps: &HashMap<&str, IdMap>) -> Option<String> {
    let v = value?;
    let model = match rule {
        6 | 17 | 22 => "tag",
        3 | 26 | 27 => "correspondent",
        4 | 28 | 29 => "documenttype",
        25 | 30 | 31 => "storagepath",
        32 | 33 | 35 | 37 => "user",
        38..=40 => "customfield",
        21 => "document",
        42 => {
            fn walk(q: &mut Value, m: &IdMap) {
                if let Value::Array(a) = q {
                    match a.first().and_then(|f| f.as_i64()) {
                        Some(id) => a[0] = json!(m.get(&id).copied().unwrap_or(id)),
                        None => a.iter_mut().for_each(|x| walk(x, m)),
                    }
                }
            }
            return Some(match serde_json::from_str::<Value>(&v) {
                Ok(mut q) => {
                    walk(&mut q, &maps["customfield"]);
                    q.to_string()
                }
                Err(_) => v,
            });
        }
        _ => return Some(v),
    };
    let ids = v.split(',').map(|p| {
        p.trim()
            .parse::<i64>()
            .ok()
            .and_then(|id| maps[model].get(&id))
            .map_or_else(|| p.to_string(), |id| id.to_string())
    });
    Some(ids.collect::<Vec<_>>().join(","))
}

/// The options of a select field as (key used by the values, id, label). Before 2.14 options were plain strings and
/// the values their positions.
fn select_options(extra: &Value) -> Vec<(String, String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    extra["select_options"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(n, o)| match o {
            Value::String(label) => (n.to_string(), format!("option-{n}"), label.clone()),
            _ => (text(&o["id"]), text(&o["id"]), text(&o["label"])),
        })
        .collect()
}

/// Imports what `check` read. `staged` says that the files are a copy of ours inside the media directory, which may be
/// linked instead of copied. `force` imports although there are problems: damaged files as they are, without missing ones.
pub async fn run(
    st: &AppState,
    c: &Checked,
    staged: bool,
    force: bool,
    progress: &Progress,
) -> Result<Report> {
    if !c.problems.is_empty() && !force {
        let shown = c.problems.iter().take(50).cloned().collect::<Vec<_>>();
        bail!(
            "verification failed, {} problems:\n  {}\n(use --force to import anyway)",
            c.problems.len(),
            shown.join("\n  ")
        );
    }
    let records = &c.bundle.records;
    let mut report = Report {
        warnings: c.problems.clone(),
        ..Default::default()
    };
    let mut maps: HashMap<&str, IdMap> = HashMap::new();

    // copying takes long: it happens before the transaction, which keeps everyone else from saving
    let present = Present::load(st).await?;
    let mut doc_ids = IdMap::new();
    let mut fresh: Vec<Doc> = vec![];
    for d in &c.docs {
        match present.find(d, records) {
            Some(id) => {
                doc_ids.insert(records[d.rec]["pk"].as_i64().unwrap_or(0), id);
                report.already_here += 1;
            }
            None => fresh.push(d.clone()),
        }
    }
    let mut staging = Cleanup::default();
    if !staged {
        let dir = st
            .cfg
            .media_root
            .join(format!("import-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        staging.0.push(dir.clone());
        let progress = progress.clone();
        fresh = tokio::task::spawn_blocking(move || -> Result<Vec<Doc>> {
            let total = fresh.len() as u64;
            for (n, d) in fresh.iter_mut().enumerate() {
                progress("copy", n as u64, total);
                let take = |p: &mut PathBuf, kind: &str| -> Result<()> {
                    let to = dir.join(format!("{n}{kind}"));
                    copy(p, &to)?;
                    *p = to;
                    Ok(())
                };
                take(&mut d.file, "")?;
                if let Some((p, _)) = &mut d.archive {
                    take(p, "-archive")?;
                }
                if let Some(p) = &mut d.thumb {
                    take(p, "-thumb")?;
                }
            }
            Ok(fresh)
        })
        .await??;
    }

    // declared before the transaction, so that it is rolled back before the files go
    let mut placed = Cleanup::default();
    let mut tx = st.pool.begin().await?;
    let by_model = |m: &'static str| records.iter().filter(move |r| r["model"] == m);
    let pks = |m: &'static str| by_model(m).filter_map(|r| r["pk"].as_i64());
    let names = |m: &'static str, k: &'static str| -> HashMap<i64, String> {
        by_model(m)
            .filter_map(|r| Some((r["pk"].as_i64()?, s(fields(r), k))))
            .collect()
    };
    let pnames = names("auth.permission", "codename");
    let ctypes = names("contenttypes.contenttype", "model");

    // ---- accounts: those that exist keep their password and rights
    let mut groups = IdMap::new();
    let here: HashMap<String, i64> = sql::query_as("SELECT name, id FROM groups")
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
    let mut ids = Ids::new(&mut tx, "groups", pks("auth.group")).await?;
    for r in by_model("auth.group") {
        let (f, pk) = (fields(r), r["pk"].as_i64());
        let name = s(f, "name");
        let id = match here.get(&name) {
            Some(id) => *id,
            None => {
                let id = ids.give(pk);
                sql::query("INSERT INTO groups (id, name, permissions) VALUES (?,?,?)")
                    .bind(id)
                    .bind(name)
                    .bind(perms(f, "permissions", &pnames))
                    .execute(&mut *tx)
                    .await?;
                id
            }
        };
        groups.insert(pk.unwrap_or(0), id);
    }
    let mut users = IdMap::new();
    let mut new_users = HashSet::new();
    let here: HashMap<String, i64> = sql::query_as("SELECT lower(username), id FROM users")
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
    let mut taken: HashSet<String> = here.keys().cloned().collect();
    let mut ids = Ids::new(&mut tx, "users", pks("auth.user")).await?;
    for r in by_model("auth.user") {
        let (f, pk) = (fields(r), r["pk"].as_i64());
        let name = s(f, "username");
        if let Some(id) = here.get(&name.to_ascii_lowercase()) {
            users.insert(pk.unwrap_or(0), *id);
            report.warnings.push(format!(
                "the account {name} exists here already and keeps its password and permissions"
            ));
            continue;
        }
        let unique = free_name(&mut taken, &name);
        if unique != name {
            report
                .warnings
                .push(format!("the account {name} is called {unique} here"));
        }
        let id = ids.give(pk);
        sql::query("INSERT INTO users (id, username, password_hash, first_name, last_name, email, is_superuser, is_staff, is_active, date_joined, last_login, permissions) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(&unique).bind(s(f, "password")).bind(s(f, "first_name")).bind(s(f, "last_name")).bind(s(f, "email"))
            .bind(b(f, "is_superuser", false)).bind(b(f, "is_staff", false)).bind(b(f, "is_active", true))
            .bind(time(f, "date_joined")).bind(os(f, "last_login")).bind(perms(f, "user_permissions", &pnames))
            .execute(&mut *tx).await?;
        for g in list(f, "groups").filter_map(|g| groups.get(&g.as_i64()?)) {
            sql::query("INSERT OR IGNORE INTO user_groups (user_id, group_id) VALUES (?,?)")
                .bind(id)
                .bind(*g)
                .execute(&mut *tx)
                .await?;
        }
        users.insert(pk.unwrap_or(0), id);
        new_users.insert(id);
        report.new_users.push(unique);
    }
    // the bundle may refer to accounts it does not contain (paperless-ngx leaves out its internal ones)
    let user = |f: &Map<String, Value>, k: &str| i(f, k).and_then(|u| users.get(&u)).copied();
    for r in by_model("authtoken.token") {
        let f = fields(r);
        if let (Some(key), Some(uid)) = (
            r["pk"].as_str(),
            user(f, "user").filter(|u| new_users.contains(u)),
        ) {
            sql::query("INSERT OR IGNORE INTO tokens (key_hash, user_id, created) VALUES (?,?,?)")
                .bind(auth::token_hash(key))
                .bind(uid)
                .bind(time(f, "created"))
                .execute(&mut *tx)
                .await?;
        }
    }
    for r in by_model("documents.uisettings") {
        let f = fields(r);
        if let Some(uid) = user(f, "user").filter(|u| new_users.contains(u)) {
            sql::query("INSERT OR IGNORE INTO ui_settings (user_id, settings) VALUES (?,?)")
                .bind(uid)
                .bind(f.get("settings").cloned().unwrap_or(json!({})).to_string())
                .execute(&mut *tx)
                .await?;
        }
    }

    // ---- labels. `created` has what is new here, by kind: only that gets the permissions of the export
    let mut created: HashMap<&str, HashSet<i64>> = HashMap::new();
    for (model, kind, table) in [
        ("documents.correspondent", "correspondent", "correspondents"),
        ("documents.documenttype", "documenttype", "document_types"),
        ("documents.storagepath", "storagepath", "storage_paths"),
        ("documents.tag", "tag", "tags"),
    ] {
        let here: Vec<(i64, String, Option<i64>)> =
            sql::query_as(format!("SELECT id, name, owner_id FROM {table}"))
                .fetch_all(&mut *tx)
                .await?;
        let mut ids = Ids::new(&mut tx, table, pks(model)).await?;
        for r in by_model(model) {
            let (f, pk) = (fields(r), r["pk"].as_i64());
            let (name, owner) = (s(f, "name"), user(f, "owner"));
            // the one of the same owner, or one that is nobody's
            let same = here
                .iter()
                .filter(|h| h.1.to_lowercase() == name.to_lowercase())
                .filter(|h| h.2 == owner || h.2.is_none() || owner.is_none())
                .max_by_key(|h| h.2 == owner);
            let id = match same {
                Some(h) => h.0,
                None => {
                    let id = ids.give(pk);
                    let (col, ph) = match table {
                        "tags" => (", color, is_inbox_tag", ",?,?"),
                        "storage_paths" => (", path", ",?"),
                        _ => ("", ""),
                    };
                    let mut q = sql::query(format!(
                        "INSERT INTO {table} (id, name, \"match\", matching_algorithm, is_insensitive, owner_id{col}) VALUES (?,?,?,?,?,?{ph})"
                    ))
                    .bind(id)
                    .bind(&name)
                    .bind(s(f, "match"))
                    .bind(i(f, "matching_algorithm").unwrap_or(1))
                    .bind(b(f, "is_insensitive", true))
                    .bind(owner);
                    if table == "tags" {
                        q = q
                            .bind(os(f, "color").unwrap_or_else(|| "#a6cee3".into()))
                            .bind(b(f, "is_inbox_tag", false));
                    }
                    if table == "storage_paths" {
                        q = q.bind(s(f, "path"));
                        if let Err(why) = crate::files::check_template(&s(f, "path")) {
                            report.warnings.push(format!(
                                "not all of the template of the storage path “{name}” is understood, names of its files lack that part: {why}"
                            ));
                        }
                    }
                    q.execute(&mut *tx).await?;
                    created.entry(kind).or_default().insert(id);
                    id
                }
            };
            maps.entry(kind).or_default().insert(pk.unwrap_or(0), id);
        }
    }

    // ---- custom fields: the same name and type is the same field; its options are matched by name
    let here: Vec<(i64, String, String, Option<String>)> =
        sql::query_as("SELECT id, name, data_type, extra_data FROM custom_fields")
            .fetch_all(&mut *tx)
            .await?;
    let mut taken: HashSet<String> = here.iter().map(|h| h.1.to_ascii_lowercase()).collect();
    let mut ids = Ids::new(&mut tx, "custom_fields", pks("documents.customfield")).await?;
    let mut options: HashMap<i64, HashMap<String, String>> = HashMap::new();
    for r in by_model("documents.customfield") {
        let (f, pk) = (fields(r), r["pk"].as_i64().unwrap_or(0));
        let (name, kind) = (s(f, "name"), s(f, "data_type"));
        let mut extra = f.get("extra_data").cloned().unwrap_or(Value::Null);
        let theirs = select_options(&extra);
        let same = here
            .iter()
            .find(|h| h.1.eq_ignore_ascii_case(&name) && h.2 == kind)
            // or the one an earlier import had to call differently
            .or_else(|| {
                let renamed = format!("{name} (2)");
                here.iter()
                    .find(|h| h.1.eq_ignore_ascii_case(&renamed) && h.2 == kind)
            });
        let mut ours = match same {
            Some(h) => {
                extra =
                    h.3.as_deref()
                        .and_then(|e| serde_json::from_str(e).ok())
                        .unwrap_or(json!({}));
                select_options(&extra)
            }
            None => vec![],
        };
        for (key, id, label) in theirs {
            let id = match ours.iter().find(|o| o.2 == label) {
                Some(o) => o.1.clone(),
                None => {
                    let id = if ours.iter().any(|o| o.1 == id) {
                        uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
                    } else {
                        id
                    };
                    ours.push((id.clone(), id.clone(), label));
                    id
                }
            };
            options.entry(pk).or_default().insert(key, id);
        }
        if !ours.is_empty() {
            if !extra.is_object() {
                extra = json!({});
            }
            extra["select_options"] = ours
                .iter()
                .map(|(_, id, label)| json!({"id": id, "label": label}))
                .collect();
        }
        let extra = (!extra.is_null()).then(|| extra.to_string());
        let id = match same {
            Some(h) => {
                if kind == "select" {
                    sql::query("UPDATE custom_fields SET extra_data = ? WHERE id = ?")
                        .bind(extra)
                        .bind(h.0)
                        .execute(&mut *tx)
                        .await?;
                }
                h.0
            }
            None => {
                let unique = free_name(&mut taken, &name);
                if unique != name {
                    report.warnings.push(format!(
                        "the custom field {name} is called {unique} here, because there is one of another type"
                    ));
                }
                let id = ids.give(Some(pk));
                sql::query("INSERT INTO custom_fields (id, name, data_type, extra_data, created) VALUES (?,?,?,?,?)")
                    .bind(id).bind(unique).bind(kind).bind(extra).bind(time(f, "created"))
                    .execute(&mut *tx).await?;
                id
            }
        };
        maps.entry("customfield").or_default().insert(pk, id);
    }
    for k in [
        "tag",
        "correspondent",
        "documenttype",
        "storagepath",
        "customfield",
    ] {
        maps.entry(k).or_default();
    }

    // ---- documents
    let mut asns: HashSet<i64> = sql::scalar(
        "SELECT archive_serial_number FROM documents WHERE archive_serial_number IS NOT NULL",
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    let mut ids = Ids::new(&mut tx, "documents", pks("documents.document")).await?;
    let total = fresh.len() as u64;
    let mut new_docs = HashSet::new();
    let mut batch = vec![];
    for (n, d) in fresh.iter().enumerate() {
        progress("import", n as u64, total);
        if batch.len() >= 1000 {
            tx.execute_all(std::mem::take(&mut batch)).await?;
        }
        let (f, sf) = (fields(&records[d.rec]), fields(&records[d.src]));
        let pk = records[d.rec]["pk"].as_i64().unwrap_or(0);
        let id = ids.give(Some(pk));
        report.renumbered += (id != pk) as usize;
        let ext = Path::new(&d.name)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let name = place(
            &d.file,
            &st.cfg.originals_dir(),
            &format!("{id:07}{ext}"),
            &mut placed,
        )?;
        let (mut arch, mut arch_sha) = (None, None);
        if let Some((p, sha)) = &d.archive {
            arch = Some(place(
                p,
                &st.cfg.archive_dir(),
                &format!("{id:07}.pdf"),
                &mut placed,
            )?);
            arch_sha = Some(sha.clone());
        }
        if let Some(t) = &d.thumb {
            // thumbnails always have this name; one without a document is a leftover
            let want = format!("{id:07}.webp");
            let _ = std::fs::remove_file(st.cfg.thumbs_dir().join(&want));
            place(t, &st.cfg.thumbs_dir(), &want, &mut placed)?;
        }
        let asn = i(f, "archive_serial_number").filter(|a| {
            let free = asns.insert(*a);
            if !free {
                report.warnings.push(format!(
                    "“{}” (document {id}) lost its archive serial number {a}: another document has it",
                    s(f, "title")
                ));
            }
            free
        });
        let of = |kind: &str, k: &str| i(f, k).and_then(|x| maps[kind].get(&x)).copied();
        batch.push(sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, archive_checksum, created, modified, added, filename, archive_filename, original_filename, archive_serial_number, correspondent_id, document_type_id, storage_path_id, owner_id, page_count, deleted_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(s(f, "title")).bind(s(sf, "content"))
            .bind(os(sf, "mime_type").unwrap_or_else(|| "application/octet-stream".into()))
            .bind(&d.sha).bind(arch_sha).bind(day(os(f, "created"))).bind(time(f, "modified")).bind(time(f, "added"))
            .bind(name).bind(arch).bind(original_name(d, records)).bind(asn)
            .bind(of("correspondent", "correspondent")).bind(of("documenttype", "document_type")).bind(of("storagepath", "storage_path"))
            .bind(user(f, "owner")).bind(i(sf, "page_count")).bind(os(f, "deleted_at")));
        for t in list(f, "tags").filter_map(|t| maps["tag"].get(&t.as_i64()?)) {
            batch.push(
                sql::query(
                    "INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?,?)",
                )
                .bind(id)
                .bind(*t),
            );
        }
        for (page, corners, state) in
            crate::crops::exported(&records[d.rec]["__whitepaper_crops__"])
        {
            batch.push(
                sql::query("INSERT OR IGNORE INTO page_crops (document_id, page, corners, state) VALUES (?,?,?,?)")
                    .bind(id).bind(page).bind(corners).bind(state),
            );
        }
        for (page, look, smooth) in crate::looks::exported(&records[d.rec]["__whitepaper_looks__"])
        {
            batch.push(
                sql::query(
                    "INSERT OR IGNORE INTO page_looks (document_id, page, look, smooth) VALUES (?,?,?,?)",
                )
                .bind(id)
                .bind(page)
                .bind(look)
                .bind(smooth),
            );
        }
        doc_ids.insert(pk, id);
        new_docs.insert(id);
        report.imported += 1;
    }
    maps.insert("document", doc_ids);
    maps.insert("user", users.clone());
    // what belongs to a document comes with it; documents that were here already stay as they are
    let new_doc = |f: &Map<String, Value>| {
        i(f, "document")
            .and_then(|d| maps["document"].get(&d))
            .copied()
            .filter(|d| new_docs.contains(d))
    };
    let mut ids = Ids::new(&mut tx, "notes", pks("documents.note")).await?;
    for r in by_model("documents.note") {
        let f = fields(r);
        if let Some(doc) = new_doc(f) {
            batch.push(sql::query(
                "INSERT INTO notes (id, document_id, note, created, user_id) VALUES (?,?,?,?,?)",
            )
            .bind(ids.give(r["pk"].as_i64()))
            .bind(doc)
            .bind(s(f, "note"))
            .bind(s(f, "created"))
            .bind(user(f, "user")));
        }
    }
    for r in by_model("documents.customfieldinstance") {
        let f = fields(r);
        let (Some(doc), Some(field)) = (new_doc(f), i(f, "field")) else {
            continue;
        };
        let Some(id) = maps["customfield"].get(&field) else {
            continue;
        };
        let (key, mut val) = [
            "value_text",
            "value_bool",
            "value_url",
            "value_date",
            "value_int",
            "value_float",
            "value_monetary",
            "value_document_ids",
            "value_select",
            "value_long_text",
        ]
        .into_iter()
        .filter_map(|k| Some((k, f.get(k)?.clone())))
        .find(|v| !v.1.is_null())
        .unwrap_or(("", Value::Null));
        // a whitepaper export has every kind of value in value_text
        if let Some(opts) = options.get(&field) {
            let k = val.as_str().map_or_else(|| val.to_string(), str::to_string);
            if let Some(o) = opts.get(&k) {
                val = json!(o);
            }
        } else if key == "value_document_ids" || val.is_array() {
            val = val
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| maps["document"].get(&d.as_i64()?))
                .map(|d| json!(d))
                .collect();
        }
        batch.push(sql::query("INSERT OR IGNORE INTO custom_field_instances (document_id, field_id, value) VALUES (?,?,?)")
            .bind(doc).bind(*id).bind(val.to_string()));
    }
    let mut ids = Ids::new(&mut tx, "share_links", pks("documents.sharelink")).await?;
    for r in by_model("documents.sharelink") {
        let f = fields(r);
        if let Some(doc) = new_doc(f) {
            batch.push(sql::query("INSERT OR IGNORE INTO share_links (id, slug, document_id, created, expiration, file_version, owner_id) VALUES (?,?,?,?,?,?,?)")
                .bind(ids.give(r["pk"].as_i64())).bind(s(f, "slug")).bind(doc).bind(s(f, "created")).bind(os(f, "expiration"))
                .bind(os(f, "file_version").unwrap_or_else(|| "archive".into())).bind(user(f, "owner")));
        }
    }
    tx.execute_all(batch).await?;
    created.insert("document", new_docs.clone());

    // ---- saved views
    let mut rules: HashMap<i64, Vec<Value>> = HashMap::new();
    for r in by_model("documents.savedviewfilterrule") {
        let f = fields(r);
        if let (Some(view), Some(rule)) = (i(f, "saved_view"), i(f, "rule_type")) {
            let value = map_rule(rule, os(f, "value"), &maps);
            rules
                .entry(view)
                .or_default()
                .push(json!({"rule_type": rule, "value": value}));
        }
    }
    let here: Vec<(i64, String, Option<i64>)> =
        sql::query_as("SELECT id, name, owner_id FROM saved_views")
            .fetch_all(&mut *tx)
            .await?;
    let mut ids = Ids::new(&mut tx, "saved_views", pks("documents.savedview")).await?;
    for r in by_model("documents.savedview") {
        let (f, pk) = (fields(r), r["pk"].as_i64().unwrap_or(0));
        let (name, owner) = (s(f, "name"), user(f, "owner"));
        let id = match here.iter().find(|h| h.1 == name && h.2 == owner) {
            Some(h) => h.0,
            None => {
                let id = ids.give(Some(pk));
                let columns = match f.get("display_fields") {
                    Some(Value::Array(a)) if !a.is_empty() => Some(json!(a).to_string()),
                    Some(Value::String(t)) if !t.is_empty() => {
                        Some(json!(t.split(',').collect::<Vec<_>>()).to_string())
                    }
                    _ => None,
                };
                sql::query("INSERT INTO saved_views (id, name, show_on_dashboard, show_in_sidebar, sort_field, sort_reverse, filter_rules, page_size, display_mode, display_fields, icon, owner_id) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)")
                    .bind(id).bind(name).bind(b(f, "show_on_dashboard", false)).bind(b(f, "show_in_sidebar", false))
                    .bind(os(f, "sort_field")).bind(b(f, "sort_reverse", false))
                    .bind(Value::Array(rules.remove(&pk).unwrap_or_default()).to_string())
                    .bind(i(f, "page_size")).bind(os(f, "display_mode")).bind(columns).bind(os(f, "icon")).bind(owner)
                    .execute(&mut *tx).await?;
                created.entry("savedview").or_default().insert(id);
                id
            }
        };
        maps.entry("savedview").or_default().insert(pk, id);
    }
    // which of them the new accounts have on their start page and in their menu
    if let Some(views) = maps.get("savedview") {
        for uid in &new_users {
            let settings: Option<String> =
                sql::scalar("SELECT settings FROM ui_settings WHERE user_id = ?")
                    .bind(*uid)
                    .fetch_optional(&mut *tx)
                    .await?;
            let Some(mut settings) = settings.and_then(|s| serde_json::from_str::<Value>(&s).ok())
            else {
                continue;
            };
            for key in ["dashboard_views_visible_ids", "sidebar_views_visible_ids"] {
                if let Some(ids) = settings["saved_views"][key].as_array() {
                    let ids = ids.iter().filter_map(|v| views.get(&v.as_i64()?).copied());
                    settings["saved_views"][key] = ids.collect::<Vec<i64>>().into();
                }
            }
            sql::query("UPDATE ui_settings SET settings = ? WHERE user_id = ?")
                .bind(settings.to_string())
                .bind(*uid)
                .execute(&mut *tx)
                .await?;
        }
    }

    // ---- permissions on single objects
    for (model, subject, subjects) in [
        ("guardian.userobjectpermission", "user", &users),
        ("guardian.groupobjectpermission", "group", &groups),
    ] {
        for r in by_model(model) {
            let f = fields(r);
            let (Some(perm), Some(kind), Some(subj)) = (
                i(f, "permission").and_then(|p| pnames.get(&p)),
                i(f, "content_type").and_then(|c| ctypes.get(&c)),
                i(f, subject).and_then(|x| subjects.get(&x)),
            ) else {
                continue;
            };
            let action = perm.split('_').next().unwrap_or("");
            let obj = s(f, "object_pk")
                .parse::<i64>()
                .ok()
                .and_then(|o| maps.get(kind.as_str())?.get(&o));
            let (Some(obj), "view" | "change") = (obj, action) else {
                continue;
            };
            if !created.get(kind.as_str()).is_some_and(|c| c.contains(obj)) {
                continue;
            }
            sql::query("INSERT OR IGNORE INTO object_perms (object_type, object_id, subject_type, subject_id, perm) VALUES (?,?,?,?,?)")
                .bind(kind).bind(*obj).bind(subject).bind(*subj).bind(action)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    placed.0.clear();

    // the documents are in; from here on nothing is undone
    let new_docs: Vec<i64> = new_docs.into_iter().collect();
    for (n, some) in new_docs.chunks(100).enumerate() {
        progress("index", n as u64 * 100, total);
        crate::search::reindex(&st.pool, some)
            .await
            .context("the documents were imported, but the search index is incomplete; run `whitepaper reindex`")?;
    }
    progress("index", total, total);
    if by_model("documents.tag").any(|r| i(fields(r), "tn_parent").is_some()) {
        report.warnings.push(
            "tags inside other tags are now next to them, whitepaper has no nested tags".into(),
        );
    }
    // their secrets are encrypted with a key of the other server
    let codes: HashSet<i64> = by_model("mfa.authenticator")
        .filter_map(|r| user(fields(r), "user"))
        .filter(|u| new_users.contains(u))
        .collect();
    if !codes.is_empty() {
        report.warnings.push(format!(
            "{} of the new accounts had two-factor authentication. It has to be set up again under Settings, Security; until then the password alone is enough",
            codes.len()
        ));
    }
    for (m, name) in UNSUPPORTED {
        let n = by_model(m).count();
        if n > 0 {
            report.warnings.push(format!(
                "{n} {name} were not imported, whitepaper has no such feature"
            ));
        }
    }
    Ok(report)
}

// ---- command line --------------------------------------------------------------------------------------------
fn quiet() -> Progress {
    Arc::new(|_, _, _| {})
}

/// Imports the export in a directory, which is only read.
pub async fn import_dir(st: &AppState, dir: &Path, force: bool) -> Result<Report> {
    let d = dir.to_path_buf();
    let checked = tokio::task::spawn_blocking(move || check(&d, &quiet())).await??;
    run(st, &checked, false, force, &quiet()).await
}

/// Imports an export as a ZIP file (`document_exporter --zip`, or a zipped export directory).
pub async fn import_zip(st: &AppState, file: &Path, force: bool) -> Result<Report> {
    let dir = st
        .cfg
        .media_root
        .join(format!("import-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir)?;
    let _cleanup = Cleanup(vec![dir.clone()]);
    let file = file.to_path_buf();
    let checked = tokio::task::spawn_blocking(move || {
        unzip::extract(&file, &dir, &|_, _| {})?;
        check(&dir, &quiet())
    })
    .await??;
    run(st, &checked, true, force, &quiet()).await
}

/// Import a backup file written by the Android app. Files that were still waiting on the phone to be
/// uploaded go into the consumption directory, where the server picks them up.
pub async fn import_phone_backup(
    st: &AppState,
    file: &Path,
    passphrase: Option<&str>,
    force: bool,
) -> Result<Report> {
    let tmp = st
        .cfg
        .data_dir
        .join("tmp")
        .join(format!("import-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp)?;
    let _cleanup = Cleanup(vec![tmp.clone()]);
    let waiting = crate::backup::unpack_phone_backup(file, &tmp, passphrase)?;
    let mut report = import_dir(st, &tmp, force).await?;
    std::fs::create_dir_all(&st.cfg.consumption_dir)?;
    for (n, (from, name)) in waiting.iter().enumerate() {
        let mut to = st.cfg.consumption_dir.join(name);
        if to.exists() {
            to = st.cfg.consumption_dir.join(format!("{}-{name}", n + 1));
        }
        copy(from, &to)?;
    }
    if !waiting.is_empty() {
        report.warnings.push(format!(
            "{} files that had not been uploaded yet are in {}",
            waiting.len(),
            st.cfg.consumption_dir.display()
        ));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[tokio::test]
    async fn imports_a_paperless_3_export() {
        let root = std::env::temp_dir().join(format!("wp-import-{}", uuid::Uuid::new_v4()));
        let (src, data) = (root.join("export"), root.join("data"));
        std::fs::create_dir_all(src.join("documents")).unwrap();
        let (v1, v2) = (
            b"first version text".to_vec(),
            b"second version text, newer".to_vec(),
        );
        std::fs::write(src.join("documents/1.txt"), &v1).unwrap();
        std::fs::write(src.join("documents/2.txt"), &v2).unwrap();
        let md5 = |b: &[u8]| crate::enc::hex(Md5::digest(b));
        let mut django_hash = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(b"secret", b"salt", 1000, &mut django_hash);
        let django_hash = format!("pbkdf2_sha256$1000$salt${}", crate::enc::b64(django_hash));
        let manifest = json!([
            {"model": "contenttypes.contenttype", "pk": 7, "fields": {"app_label": "documents", "model": "document"}},
            {"model": "auth.permission", "pk": 41, "fields": {"codename": "view_document", "content_type": 7}},
            {"model": "auth.permission", "pk": 42, "fields": {"codename": "change_document", "content_type": 7}},
            {"model": "auth.group", "pk": 3, "fields": {"name": "staff", "permissions": [41]}},
            {"model": "auth.user", "pk": 5, "fields": {"username": "alice", "password": django_hash, "is_superuser": false, "is_staff": true, "is_active": true, "groups": [3], "user_permissions": [42], "date_joined": "2024-01-01T00:00:00Z"}},
            {"model": "auth.user", "pk": 6, "fields": {"username": "bob", "password": "x", "groups": [], "user_permissions": []}},
            {"model": "documents.tag", "pk": 11, "fields": {"name": "taxes", "color": "#ff0000", "match": "tax", "matching_algorithm": 1, "is_insensitive": true, "is_inbox_tag": false, "owner": 5}},
            {"model": "documents.correspondent", "pk": 12, "fields": {"name": "Finanzamt", "match": "", "matching_algorithm": 6, "is_insensitive": true, "owner": null}},
            {"model": "documents.customfield", "pk": 13, "fields": {"name": "Amount", "data_type": "monetary", "extra_data": null, "created": "2024-01-01T00:00:00Z"}},
            {"model": "documents.document", "pk": 100, "fields": {"title": "Tax return", "content": "old content", "mime_type": "text/plain", "checksum": md5(&v1), "created": "2023-05-04", "modified": "2024-02-02T00:00:00Z", "added": "2024-01-02T00:00:00Z",
                "original_filename": "return.txt", "correspondent": 12, "tags": [11], "owner": 5, "archive_serial_number": 77, "root_document": null, "deleted_at": null}, "__exported_file_name__": "documents/1.txt"},
            {"model": "documents.document", "pk": 101, "fields": {"title": "Tax return", "content": "newer content", "mime_type": "text/plain", "checksum": md5(&v2), "created": "2023-05-04", "original_filename": "return-v2.txt", "root_document": 100, "tags": []}, "__exported_file_name__": "documents/2.txt"},
            {"model": "documents.document", "pk": 102, "fields": {"title": "Trashed", "content": "", "mime_type": "text/plain", "checksum": md5(&v1), "created": "2023-05-04", "original_filename": "t.txt", "root_document": null, "deleted_at": "2024-03-03T00:00:00Z", "tags": []}, "__exported_file_name__": "documents/1.txt"},
            {"model": "documents.customfieldinstance", "pk": 1, "fields": {"document": 100, "field": 13, "value_monetary": "EUR12.00"}},
            {"model": "documents.note", "pk": 1, "fields": {"document": 100, "note": "remember", "created": "2024-01-03T00:00:00Z", "user": 5}},
            {"model": "guardian.userobjectpermission", "pk": 1, "fields": {"permission": 41, "content_type": 7, "object_pk": "100", "user": 6}},
            {"model": "documents.uisettings", "pk": 1, "fields": {"user": 5, "settings": {"theme": "dark"}}},
        ]);
        std::fs::write(src.join("manifest.json"), manifest.to_string()).unwrap();

        let mut cfg = Config::from_env().unwrap();
        cfg.data_dir = data.clone();
        cfg.media_root = root.join("media");
        for d in [cfg.originals_dir(), cfg.archive_dir(), cfg.thumbs_dir()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let pool = crate::db::connect(&cfg.db_path()).await.unwrap();
        let st = AppState {
            pool: pool.clone(),
            cfg: Arc::new(cfg),
            wake: Arc::new(tokio::sync::Notify::new()),
            import: Default::default(),
        };
        import_dir(&st, &src, false).await.unwrap();

        let one = |q: &'static str| {
            let p = pool.clone();
            async move { crate::sql::scalar::<i64>(q).fetch_one(&p).await.unwrap() }
        };
        // the newer version is folded into its root: two live documents + one trashed, ids preserved
        assert_eq!(
            one("SELECT count(*) FROM documents WHERE deleted_at IS NULL").await,
            1
        );
        assert_eq!(
            one("SELECT count(*) FROM documents WHERE deleted_at IS NOT NULL").await,
            1
        );
        let (content, title, asn, file): (String, String, Option<i64>, String) = crate::sql::query_as(
            "SELECT content, title, archive_serial_number, filename FROM documents WHERE id = 100",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            (content.as_str(), title.as_str(), asn),
            ("newer content", "Tax return", Some(77))
        );
        assert_eq!(
            std::fs::read(st.cfg.originals_dir().join(file)).unwrap(),
            v2
        );
        // permissions are resolved from pks to codenames, for groups and users
        let (gp,): (String,) = crate::sql::query_as("SELECT permissions FROM groups WHERE id = 3")
            .fetch_one(&pool)
            .await
            .unwrap();
        let (up,): (String,) = crate::sql::query_as("SELECT permissions FROM users WHERE id = 5")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            (gp.as_str(), up.as_str()),
            (r#"["view_document"]"#, r#"["change_document"]"#)
        );
        // guardian object permission -> view grant for bob on document 100
        assert_eq!(one("SELECT count(*) FROM object_perms WHERE object_type='document' AND object_id=100 AND subject_id=6 AND perm='view'").await, 1);
        assert_eq!(
            one("SELECT count(*) FROM document_tags WHERE document_id=100 AND tag_id=11").await,
            1
        );
        assert_eq!(one("SELECT count(*) FROM notes").await, 1);
        assert_eq!(one("SELECT count(*) FROM custom_field_instances").await, 1);
        assert_eq!(
            one("SELECT count(*) FROM ui_settings WHERE user_id = 5").await,
            1
        );
        // Django password hashes work and are upgraded to argon2id on first login
        assert_eq!(
            crate::auth::authenticate_password(&pool, "alice", "secret")
                .await
                .unwrap(),
            Some(5)
        );
        let (h,): (String,) = crate::sql::query_as("SELECT password_hash FROM users WHERE id = 5")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert_eq!(
            crate::auth::authenticate_password(&pool, "alice", "wrong")
                .await
                .unwrap(),
            None
        );
        // imported documents are searchable
        assert_eq!(
            one("SELECT count(*) FROM documents_fts WHERE documents_fts MATCH 'newer'").await,
            1
        );

        // a corrupted file aborts the import unless forced
        std::fs::write(src.join("documents/1.txt"), b"tampered").unwrap();
        let pool2 = crate::db::connect(&root.join("data2/whitepaper.db"))
            .await
            .unwrap();
        let mut cfg2 = (*st.cfg).clone();
        cfg2.data_dir = root.join("data2");
        cfg2.media_root = root.join("media2");
        for d in [cfg2.originals_dir(), cfg2.archive_dir(), cfg2.thumbs_dir()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let st2 = AppState {
            pool: pool2,
            cfg: Arc::new(cfg2),
            wake: Arc::new(tokio::sync::Notify::new()),
            import: Default::default(),
        };
        let err = import_dir(&st2, &src, false).await.unwrap_err().to_string();
        assert!(err.contains("checksum mismatch"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    async fn state(root: &Path) -> AppState {
        let mut cfg = Config::from_env().unwrap();
        cfg.data_dir = root.join("data");
        cfg.media_root = root.join("media");
        cfg.consumption_dir = root.join("consume");
        for d in [cfg.originals_dir(), cfg.archive_dir(), cfg.thumbs_dir()] {
            std::fs::create_dir_all(d).unwrap();
        }
        AppState {
            pool: crate::db::connect(&cfg.db_path()).await.unwrap(),
            cfg: Arc::new(cfg),
            wake: Arc::new(tokio::sync::Notify::new()),
            import: Default::default(),
        }
    }

    #[test]
    fn days_of_older_exports() {
        for (stored, want) in [
            ("2023-05-04", "2023-05-04"),
            ("2023-05-03T22:00:00Z", "2023-05-04"), // midnight in Vienna
            ("2023-05-04T04:00:00Z", "2023-05-04"), // midnight in New York
            ("2023-05-04T19:12:33Z", "2023-05-04"),
            ("2023-05-04T00:00:00+02:00", "2023-05-04"),
        ] {
            assert_eq!(day(Some(stored.into())), want, "{stored}");
        }
    }

    /// A zipped folder with split manifests, imported into an archive in use whose ids are taken.
    #[tokio::test]
    async fn merges_a_zip_into_an_archive_in_use() {
        let root = std::env::temp_dir().join(format!("wp-merge-{}", uuid::Uuid::new_v4()));
        let st = state(&root).await;
        let pool = &st.pool;
        crate::auth::create_user(pool, "admin", "current", true)
            .await
            .unwrap();
        for q in [
            "INSERT INTO tags (id, name, owner_id) VALUES (1, 'Mine', 1), (2, 'taxes', NULL)",
            "INSERT INTO custom_fields (id, name, data_type, extra_data, created) VALUES (1, 'State', 'select', '{\"select_options\":[{\"id\":\"o1\",\"label\":\"open\"}]}', ''), (2, 'Ref', 'string', NULL, '')",
            "INSERT INTO documents (id, title, mime_type, checksum, created, modified, added, filename, archive_serial_number) VALUES (1, 'mine', 'text/plain', 'abc', '2020-01-01', '', '', '0000001.txt', 7)",
        ] {
            crate::sql::query(q).execute(pool).await.unwrap();
        }
        std::fs::write(st.cfg.originals_dir().join("0000001.txt"), b"mine").unwrap();

        let sha = |b: &[u8]| crate::enc::hex(Sha256::digest(b));
        let main = json!([
            {"model": "auth.user", "pk": 1, "fields": {"username": "bob", "password": "x", "is_superuser": false}},
            {"model": "auth.user", "pk": 3, "fields": {"username": "Admin", "password": "stolen", "is_superuser": false}},
            {"model": "documents.tag", "pk": 1, "fields": {"name": "Taxes", "owner": 3}},
            {"model": "documents.tag", "pk": 2, "fields": {"name": "Car", "owner": 99}},
            {"model": "documents.customfield", "pk": 1, "fields": {"name": "Ref", "data_type": "integer"}},
            {"model": "documents.customfield", "pk": 2, "fields": {"name": "State", "data_type": "select", "extra_data": {"select_options": [{"id": "x1", "label": "paid"}, {"id": "x2", "label": "open"}]}}},
            {"model": "documents.customfield", "pk": 3, "fields": {"name": "See", "data_type": "documentlink"}},
            {"model": "documents.savedview", "pk": 1, "fields": {"name": "V", "owner": 1, "page_size": 50, "display_fields": "title,created"}},
            {"model": "documents.savedviewfilterrule", "pk": 1, "fields": {"saved_view": 1, "rule_type": 6, "value": "1"}},
            {"model": "documents.savedviewfilterrule", "pk": 2, "fields": {"saved_view": 1, "rule_type": 42, "value": "[\"AND\",[[1,\"exists\",true]]]"}},
            {"model": "documents.workflow", "pk": 1, "fields": {"name": "w"}},
        ]);
        let one = json!([
            {"model": "documents.document", "pk": 1, "fields": {"title": "First", "content": "alpha", "mime_type": "text/plain", "checksum": sha(b"one"), "created": "2023-05-04", "added": "2024-01-02T00:00:00Z", "tags": [1, 2], "owner": 1, "archive_serial_number": 7}, "__exported_file_name__": "2023/one.txt",
                "__whitepaper_crops__": [{"page": 1, "corners": [[0, 0], [0.5, 0], [0.5, 1], [0, 1]], "state": "applied"}, {"page": 2, "corners": [], "state": "applied"}],
                "__whitepaper_looks__": [{"page": 1, "look": "bw", "smooth": true}, {"page": 2, "look": "sepia"}, {"page": 3, "look": "gray"}]},
            {"model": "documents.note", "pk": 1, "fields": {"document": 1, "note": "n", "created": "", "user": 3}},
            {"model": "documents.customfieldinstance", "pk": 1, "fields": {"document": 1, "field": 2, "value_select": "x2"}},
            {"model": "documents.customfieldinstance", "pk": 2, "fields": {"document": 1, "field": 3, "value_document_ids": [2, 77]}},
            {"model": "documents.customfieldinstance", "pk": 3, "fields": {"document": 1, "field": 1, "value_int": 5}},
        ]);
        let two = json!([{"model": "documents.document", "pk": 2, "fields": {"title": "Second", "mime_type": "text/plain", "checksum": sha(b"two"), "created": "2023-05-04", "added": "2024-01-03T00:00:00Z", "tags": []}, "__exported_file_name__": "2023/two.txt"}]);
        let mut z = crate::zipw::ZipWriter::new(std::fs::File::create(root.join("e.zip")).unwrap());
        for (name, data) in [
            ("export/manifest.json", main.to_string().into_bytes()),
            ("export/2023/one.txt", b"one".to_vec()),
            (
                "export/2023/one-manifest.json",
                one.to_string().into_bytes(),
            ),
            ("export/2023/two.txt", b"two".to_vec()),
            (
                "export/2023/two-manifest.json",
                two.to_string().into_bytes(),
            ),
        ] {
            z.add_file(name, &data, true).unwrap();
        }
        z.finish().unwrap();
        let zip = root.join("e.zip");
        assert!(unzip::is_zip(&zip));
        let r = import_zip(&st, &zip, false).await.unwrap();
        assert_eq!((r.imported, r.already_here, r.renumbered), (2, 0, 1), "{r}");
        assert_eq!(r.new_users, ["bob"]);

        let text = |q: &'static str| async move {
            crate::sql::scalar::<Option<String>>(q)
                .fetch_one(pool)
                .await
                .unwrap()
                .unwrap_or_default()
        };
        // the account in use keeps its password; bob gets another id because 1 is taken
        assert_eq!(
            crate::auth::authenticate_password(pool, "admin", "current")
                .await
                .unwrap(),
            Some(1)
        );
        // document 1 is still mine; the imported one is 3 (2 is used in the export)
        assert_eq!(
            text("SELECT group_concat(id || title, ',') FROM (SELECT id, title FROM documents ORDER BY id)").await,
            "1mine,2Second,3First"
        );
        assert_eq!(
            std::fs::read(st.cfg.originals_dir().join("0000001.txt")).unwrap(),
            b"mine"
        );
        assert_eq!(
            std::fs::read(st.cfg.originals_dir().join("0000003.txt")).unwrap(),
            b"one"
        );
        assert_eq!(
            text("SELECT CAST(archive_serial_number AS TEXT) FROM documents WHERE id = 3").await,
            ""
        );
        assert_eq!(
            text("SELECT u.username FROM documents d JOIN users u ON u.id = d.owner_id WHERE d.id = 3").await,
            "bob"
        );
        // "Taxes" is the tag that was here, "Car" is new under a free id and its unknown owner is dropped
        assert_eq!(
            text("SELECT group_concat(name, ',') FROM (SELECT t.name FROM document_tags dt JOIN tags t ON t.id = dt.tag_id WHERE dt.document_id = 3 ORDER BY t.id)").await,
            "taxes,Car"
        );
        // select options are matched by label, links follow the documents, another type is another field
        assert_eq!(
            text("SELECT group_concat(v, ' ') FROM (SELECT f.name || '=' || i.value AS v FROM custom_field_instances i JOIN custom_fields f ON f.id = i.field_id ORDER BY f.name)").await,
            r#"Ref (2)=5 See=[2] State="o1""#
        );
        assert!(
            text("SELECT extra_data FROM custom_fields WHERE id = 1")
                .await
                .contains("paid")
        );
        let field = text("SELECT CAST(id AS TEXT) FROM custom_fields WHERE name = 'Ref (2)'").await;
        let rules: Value =
            serde_json::from_str(&text("SELECT filter_rules FROM saved_views").await).unwrap();
        assert_eq!(rules[0]["value"], "2");
        assert_eq!(
            rules[1]["value"],
            format!(r#"["AND",[[{field},"exists",true]]]"#)
        );
        assert_eq!(
            text("SELECT display_fields FROM saved_views").await,
            r#"["title","created"]"#
        );
        assert_eq!(
            text("SELECT group_concat(document_id || ' ' || page || ' ' || corners || ' ' || state) FROM page_crops").await,
            "3 1 [[0.0,0.0],[0.5,0.0],[0.5,1.0],[0.0,1.0]] applied"
        );
        assert_eq!(
            text("SELECT group_concat(document_id || ' ' || page || ' ' || look || ' ' || smooth) FROM page_looks")
                .await,
            // an older export says nothing about creases
            "3 1 bw 1,3 3 gray 0"
        );
        // nothing is left of the unpacked files
        assert_eq!(std::fs::read_dir(&st.cfg.media_root).unwrap().count(), 1);

        // again: everything is here already
        let counts = "SELECT (SELECT count(*) FROM documents) || ' ' || (SELECT count(*) FROM users) || ' ' || (SELECT count(*) FROM tags) || ' ' || (SELECT count(*) FROM custom_fields) || ' ' || (SELECT count(*) FROM saved_views) || ' ' || (SELECT count(*) FROM notes)";
        let before = text(counts).await;
        assert_eq!(before, "3 2 3 4 1 1");
        let r = import_zip(&st, &zip, false).await.unwrap();
        assert_eq!((r.imported, r.already_here), (0, 2));
        assert_eq!(text(counts).await, before);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Everything a server has, one line for each: to compare two of them.
    async fn all_of(st: &AppState) -> Vec<String> {
        let mut out = vec![];
        for q in [
            "SELECT 'user', id, username, is_superuser, permissions, NULL FROM users",
            "SELECT 'group', id, name, permissions, (SELECT group_concat(user_id) FROM user_groups WHERE group_id = id), NULL FROM groups",
            "SELECT 'tag', id, name, color, is_inbox_tag, \"match\" FROM tags",
            "SELECT 'path', id, name, path, owner_id, NULL FROM storage_paths",
            "SELECT 'field', id, name, data_type, extra_data, NULL FROM custom_fields",
            "SELECT 'value', document_id, field_id, value, NULL, NULL FROM custom_field_instances",
            "SELECT 'view', id, name, owner_id, filter_rules, display_fields FROM saved_views",
            "SELECT 'settings', user_id, settings, NULL, NULL, NULL FROM ui_settings",
            "SELECT 'note', id, document_id, note, user_id, created FROM notes",
            "SELECT 'link', id, slug, document_id, expiration, file_version FROM share_links",
            "SELECT 'shared', object_type, object_id, subject_type, subject_id, perm FROM object_perms",
            "SELECT 'document', id, title, content, checksum || created || added || coalesce(deleted_at, ''), original_filename || coalesce(storage_path_id, '') || coalesce(archive_serial_number, '') || coalesce(archive_checksum, '') FROM documents",
            "SELECT 'tagged', document_id, tag_id, NULL, NULL, NULL FROM document_tags",
        ] {
            let q = format!(
                "SELECT json_array(a, b, c, d, e, f) FROM (SELECT NULL a, NULL b, NULL c, NULL d, NULL e, NULL f WHERE 0 UNION ALL {q})"
            );
            let mut rows: Vec<String> = sql::scalar(q).fetch_all(&st.pool).await.unwrap();
            rows.sort();
            out.extend(rows);
        }
        out
    }

    #[tokio::test]
    async fn an_export_has_everything_and_can_be_imported() {
        let root = std::env::temp_dir().join(format!("wp-round-{}", uuid::Uuid::new_v4()));
        let st = state(&root.join("a")).await;
        let long = format!("{}.txt", "ä".repeat(200));
        let sha = |b: &[u8]| crate::enc::hex(Sha256::digest(b));
        for (id, name, deleted) in [
            (4, "one/1.txt", None),
            (5, "2.txt", Some("2026-01-02T00:00:00.000000+00:00")),
            (6, "gone.txt", None),
        ] {
            let text = format!("text {id}");
            let file = st.cfg.originals_dir().join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            if id != 6 {
                std::fs::write(&file, &text).unwrap();
            }
            sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename, original_filename, deleted_at) VALUES (?1, ?2, ?2, 'text/plain', ?3, '2025-01-02', '2026-01-01T00:00:00Z', '2026-01-0' || ?1 || 'T00:00:00Z', ?4, ?5, ?6)")
                .bind(id).bind(&text).bind(sha(text.as_bytes())).bind(name).bind(&long).bind(deleted)
                .execute(&st.pool).await.unwrap();
        }
        std::fs::write(st.cfg.archive_dir().join("1.pdf"), b"pdf").unwrap();
        for q in [
            "UPDATE documents SET archive_filename = '1.pdf', archive_serial_number = 7 WHERE id = 4",
            "INSERT INTO groups (id, name, permissions) VALUES (3, 'Staff', '[\"view_document\",\"view_mailrule\"]')",
            "INSERT INTO users (id, username, password_hash, date_joined, is_superuser, permissions) VALUES (8, 'ann', 'x', '2026-01-01T00:00:00Z', 1, '[\"view_tag\"]'), (9, 'bob', 'y', '2026-01-01T00:00:00Z', 0, '[]')",
            "INSERT INTO user_groups (user_id, group_id) VALUES (9, 3)",
            "INSERT INTO tags (id, name, color, is_inbox_tag, owner_id) VALUES (2, 'Inbox', '#a6cee3', 1, 8)",
            "INSERT INTO storage_paths (id, name, path, owner_id) VALUES (2, 'By year', '{created_year}/{title}', 9)",
            "UPDATE documents SET storage_path_id = 2",
            "INSERT INTO document_tags (document_id, tag_id) VALUES (4, 2)",
            "INSERT INTO custom_fields (id, name, data_type, extra_data, created) VALUES (1, 'Text', 'string', NULL, '2026'), (2, 'Day', 'date', NULL, '2026'), (3, 'Paid', 'boolean', NULL, '2026'), (4, 'Sum', 'monetary', NULL, '2026'), (5, 'See', 'documentlink', NULL, '2026'), (6, 'Kind', 'select', '{\"select_options\":[{\"id\":\"abc\",\"label\":\"Red\"}]}', '2026'), (7, 'Rate', 'float', NULL, '2026')",
            "INSERT INTO custom_field_instances (document_id, field_id, value) VALUES (4, 1, '\"a\"'), (4, 2, '\"2026-03-04\"'), (4, 3, 'false'), (4, 4, '\"EUR12.50\"'), (4, 5, '[5]'), (4, 6, '\"abc\"'), (4, 7, '1.5'), (5, 1, 'null')",
            "INSERT INTO saved_views (id, name, owner_id, show_on_dashboard, filter_rules, display_fields) VALUES (6, 'Mine', 8, 1, '[{\"rule_type\":6,\"value\":\"2\"},{\"rule_type\":7,\"value\":null}]', '[\"title\",\"tag\"]')",
            "INSERT INTO notes (id, document_id, note, created, user_id) VALUES (3, 4, 'n', '2026-01-01T00:00:00Z', 9), (4, 5, 'in the trash', '2026-01-01T00:00:00Z', NULL), (5, 6, 'lost', '2026-01-01T00:00:00Z', NULL)",
            "INSERT INTO share_links (id, slug, document_id, created, file_version, owner_id) VALUES (1, 'abc', 4, '2026-01-01T00:00:00Z', 'original', 8)",
            "INSERT INTO object_perms (object_type, object_id, subject_type, subject_id, perm) VALUES ('document', 4, 'user', 9, 'view'), ('document', 4, 'user', 9, 'change'), ('tag', 2, 'group', 3, 'view'), ('document', 6, 'user', 9, 'view')",
        ] {
            sql::query(q).execute(&st.pool).await.unwrap();
        }
        sql::query("UPDATE documents SET archive_checksum = ? WHERE id = 4")
            .bind(sha(b"pdf"))
            .execute(&st.pool)
            .await
            .unwrap();

        let dir = root.join("export");
        let done = crate::migrate::export(&st, &dir).await.unwrap();
        assert_eq!((done.documents, done.passwords), (2, 2));
        assert!(done.problems.len() == 1 && done.problems[0].starts_with("document 6: copying"));
        let manifest: Vec<Value> =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        // paperless-ngx puts in the records of one kind by their number
        let mut numbers = HashSet::new();
        for r in &manifest {
            assert!(
                numbers.insert((r["model"].to_string(), r["pk"].to_string())),
                "twice: {r}"
            );
        }
        let day = |r: &&Value| r["fields"]["field"] == 2;
        let day = manifest.iter().find(day).unwrap();
        assert_eq!(day["fields"]["value_date"], "2026-03-04");

        // the lost one cannot be there
        sql::query("DELETE FROM documents WHERE id = 6")
            .execute(&st.pool)
            .await
            .unwrap();
        sql::query("DELETE FROM object_perms WHERE object_id = 6")
            .execute(&st.pool)
            .await
            .unwrap();
        // where they are shown is said in the settings, as with paperless-ngx
        let shown = r#"{"saved_views":{"dashboard_views_visible_ids":[6]}}"#;
        sql::query("INSERT INTO ui_settings (user_id, settings) VALUES (8, ?)")
            .bind(shown)
            .execute(&st.pool)
            .await
            .unwrap();
        let other = state(&root.join("b")).await;
        let r = import_dir(&other, &dir, false).await.unwrap();
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        let (a, b) = (all_of(&st).await, all_of(&other).await);
        assert_eq!(a, b);

        // into an archive that has a view with that number already
        let third = state(&root.join("c")).await;
        sql::query("INSERT INTO saved_views (id, name) VALUES (6, 'Another')")
            .execute(&third.pool)
            .await
            .unwrap();
        import_dir(&third, &dir, false).await.unwrap();
        let shown: String = sql::scalar("SELECT json_extract(settings, '$.saved_views.dashboard_views_visible_ids[0]') || ' ' || (SELECT id FROM saved_views WHERE name = 'Mine') FROM ui_settings")
            .fetch_one(&third.pool).await.unwrap();
        let (setting, id) = shown.split_once(' ').unwrap();
        assert!(setting == id && id != "6", "{shown}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_failed_import_leaves_nothing_behind() {
        let root = std::env::temp_dir().join(format!("wp-fail-{}", uuid::Uuid::new_v4()));
        let st = state(&root).await;
        let dir = root.join("export");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"a").unwrap();
        std::fs::write(root.join("secret"), b"s").unwrap();
        let doc = |id: i64, file: &str| json!({"model": "documents.document", "pk": id, "fields": {"title": "t", "created": "2023-01-01", "checksum": ""}, "__exported_file_name__": file});
        let write = |v: Value| std::fs::write(dir.join("manifest.json"), v.to_string()).unwrap();

        // a file outside the export counts as missing; with force the rest is imported
        write(json!([doc(1, "a.txt"), doc(2, "../secret")]));
        let e = import_dir(&st, &dir, false).await.unwrap_err().to_string();
        assert!(e.contains("missing file: document 2"), "{e}");

        // the database refuses the second document after the files of the first were placed
        crate::sql::query("CREATE TRIGGER no BEFORE INSERT ON documents WHEN NEW.id = 3 BEGIN SELECT RAISE(ABORT, 'no'); END")
            .execute(&st.pool)
            .await
            .unwrap();
        write(json!([doc(1, "a.txt"), doc(3, "a.txt")]));
        assert!(import_dir(&st, &dir, false).await.is_err());
        let n: i64 = crate::sql::scalar("SELECT count(*) FROM documents")
            .fetch_one(&st.pool)
            .await
            .unwrap();
        assert_eq!(n, 0);
        assert_eq!(
            std::fs::read_dir(st.cfg.originals_dir()).unwrap().count(),
            0
        );
        assert_eq!(std::fs::read_dir(&st.cfg.media_root).unwrap().count(), 1);

        write(json!([doc(1, "a.txt"), doc(2, "../secret")]));
        let r = import_dir(&st, &dir, true).await.unwrap();
        assert_eq!((r.imported, r.warnings.len()), (1, 1));
        let _ = std::fs::remove_dir_all(&root);
    }
}
