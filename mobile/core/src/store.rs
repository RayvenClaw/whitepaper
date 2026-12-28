//! The library on the phone: one SQLite database, and the files beside it.
//!
//! The screens only read from here and the network only writes to here, so being offline is not a
//! special case. Every thread opens its own `Store`; SQLite's WAL keeps readers and the writer apart.
use crate::{util, views};
use anyhow::{Context, Result, bail};
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, functions::FunctionFlags,
    params, types::ToSql,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
-- `server` is the document as the server last sent it (without its text); the other columns are that
-- plus the edits still waiting, so undoing or resending an edit never needs the network.
CREATE TABLE docs (
  id INTEGER PRIMARY KEY,
  server TEXT NOT NULL,
  content TEXT NOT NULL DEFAULT '',
  content_rev TEXT,
  title TEXT NOT NULL DEFAULT '',
  created TEXT NOT NULL DEFAULT '',
  added TEXT NOT NULL DEFAULT '',
  modified TEXT NOT NULL DEFAULT '',
  correspondent INTEGER,
  document_type INTEGER,
  asn INTEGER,
  checksum TEXT,
  hidden INTEGER NOT NULL DEFAULT 0,
  keep INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX docs_created ON docs (created DESC, id DESC);
CREATE INDEX docs_checksum ON docs (checksum);
CREATE TABLE doc_tags (doc INTEGER NOT NULL, tag INTEGER NOT NULL, PRIMARY KEY (doc, tag)) WITHOUT ROWID;
CREATE INDEX doc_tags_tag ON doc_tags (tag);
CREATE VIRTUAL TABLE docs_fts USING fts5 (title, content, extra, content='', contentless_delete=1, tokenize='unicode61 remove_diacritics 2');
CREATE TABLE entities (kind TEXT NOT NULL, id INTEGER NOT NULL, name TEXT NOT NULL, raw TEXT NOT NULL, PRIMARY KEY (kind, id)) WITHOUT ROWID;
CREATE TABLE files (
  doc INTEGER NOT NULL, kind TEXT NOT NULL, etag TEXT, size INTEGER NOT NULL, rev TEXT NOT NULL,
  opened INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (doc, kind)
) WITHOUT ROWID;
CREATE TABLE edits (
  id INTEGER PRIMARY KEY AUTOINCREMENT, doc INTEGER NOT NULL, kind TEXT NOT NULL, body TEXT NOT NULL,
  created TEXT NOT NULL, tried INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX edits_doc ON edits (doc);
CREATE TABLE uploads (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL, mime TEXT NOT NULL, path TEXT NOT NULL, size INTEGER NOT NULL, sha256 TEXT NOT NULL,
  title TEXT, tags TEXT NOT NULL DEFAULT '[]',
  queued TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'waiting',
  attempts INTEGER NOT NULL DEFAULT 0, next_try INTEGER NOT NULL DEFAULT 0,
  first_sent TEXT, task TEXT, doc INTEGER, message TEXT, finished TEXT
);
CREATE TABLE notices (id INTEGER PRIMARY KEY AUTOINCREMENT, created TEXT NOT NULL, message TEXT NOT NULL);
CREATE TABLE scan_pages (
  id INTEGER PRIMARY KEY AUTOINCREMENT, pos INTEGER NOT NULL, photo TEXT NOT NULL,
  corners TEXT NOT NULL, turns INTEGER NOT NULL DEFAULT 0, look TEXT NOT NULL DEFAULT 'color'
);
";

/// Changes to the database since the first release, applied in order; `SCHEMA` is version 1.
const UPGRADES: [&str; 4] = [
    "
ALTER TABLE uploads ADD COLUMN correspondent INTEGER;
ALTER TABLE uploads ADD COLUMN document_type INTEGER;
ALTER TABLE uploads ADD COLUMN created TEXT;
",
    // `server` with the waiting edits on top; empty while there are none
    "ALTER TABLE docs ADD COLUMN now TEXT;",
    "ALTER TABLE scan_pages ADD COLUMN smooth INTEGER NOT NULL DEFAULT 0;",
    // Lists, orders and counts are read from this index alone. In the table the text of a document stands before its
    // title, its date and the rest, so that looking at any of them means going past all of the text.
    "
ALTER TABLE docs ADD COLUMN storage_path INTEGER GENERATED ALWAYS AS (json_extract(coalesce(now, server), '$.storage_path')) VIRTUAL;
ALTER TABLE docs ADD COLUMN page_count INTEGER GENERATED ALWAYS AS (json_extract(coalesce(now, server), '$.page_count')) VIRTUAL;
ALTER TABLE docs ADD COLUMN field_count INTEGER GENERATED ALWAYS AS (json_array_length(coalesce(now, server), '$.custom_fields')) VIRTUAL;
DROP INDEX docs_created;
CREATE INDEX docs_list ON docs (hidden, created DESC, id DESC, title, added, modified, correspondent, document_type, storage_path, asn, page_count, field_count, keep);
",
];

/// A document as it is shown, as JSON, in a query over `docs d`.
pub const NOW: &str = "coalesce(d.now, d.server)";
/// It has an inbox tag, in a query over `docs d`.
pub const IN_INBOX: &str = "d.id IN (SELECT x.doc FROM entities e JOIN doc_tags x ON x.tag = e.id WHERE e.kind = 'tags' AND json_extract(e.raw, '$.is_inbox_tag') = 1)";

pub const KINDS: [&str; 6] = [
    "tags",
    "correspondents",
    "document_types",
    "storage_paths",
    "custom_fields",
    "saved_views",
];

pub struct Store {
    pub dir: PathBuf,
    pub db: Connection,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub id: i64,
    pub title: String,
    pub created: String,
    pub added: String,
    pub correspondent: Option<i64>,
    pub document_type: Option<i64>,
    pub asn: Option<i64>,
    pub tags: Vec<i64>,
    /// The kind of file that opens this document is on the phone.
    pub on_phone: bool,
    pub keep: bool,
    /// Edits that have not reached the server yet.
    pub pending: bool,
    /// Changes when the thumbnail does.
    pub thumb: Option<String>,
    /// Where the search words occur in the text.
    pub snippet: String,
    /// More facts for the list, as chosen in the settings.
    pub more: String,
}

#[derive(Clone, Debug, Default)]
pub struct DocDetail {
    pub doc: Doc,
    pub content: String,
    pub file_name: String,
    pub mime: String,
    pub pages: Option<i64>,
    pub can_change: bool,
    pub notes: Vec<Note>,
    pub custom_fields: Vec<(String, String)>,
    pub size: Option<u64>,
    /// Everything the server says about it, with the waiting edits on top.
    pub raw: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// 0: not on the server yet.
    pub id: i64,
    pub text: String,
    pub created: String,
    pub user: String,
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub count: i64,
    /// An inbox tag: documents with it still have to be looked at.
    pub inbox: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SavedView {
    pub id: i64,
    pub name: String,
    /// The phone can apply all its conditions.
    pub usable: bool,
    /// Meant for the start page.
    pub front: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    #[default]
    Created,
    Added,
    Title,
    Modified,
    Correspondent,
    Type,
    Storage,
    Asn,
    Pages,
    /// The best matches of a search first.
    Relevance,
}
impl Order {
    /// In the order they are offered.
    pub const ALL: [Order; 10] = [
        Order::Created,
        Order::Added,
        Order::Title,
        Order::Modified,
        Order::Correspondent,
        Order::Type,
        Order::Storage,
        Order::Asn,
        Order::Pages,
        Order::Relevance,
    ];
    /// What the server calls it, and whether that is from the highest down.
    pub fn field(self) -> (&'static str, bool) {
        match self {
            Order::Created => ("created", true),
            Order::Added => ("added", true),
            Order::Title => ("title", false),
            Order::Modified => ("modified", true),
            Order::Correspondent => ("correspondent__name", false),
            Order::Type => ("document_type__name", false),
            Order::Storage => ("storage_path__name", false),
            Order::Asn => ("archive_serial_number", true),
            Order::Pages => ("page_count", true),
            Order::Relevance => ("score", true),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub text: String,
    /// Every one of these.
    pub tags: Vec<i64>,
    /// None of these.
    pub without: Vec<i64>,
    pub untagged: bool,
    /// 0: documents that have none.
    pub correspondent: Option<i64>,
    pub document_type: Option<i64>,
    pub storage_path: Option<i64>,
    /// A condition on a custom field: its number, the operator as the server calls it, and the value.
    pub field: Option<(i64, String, Value)>,
    /// What the server found for something only it can look for: the words asked for, and the documents.
    pub found: Option<(String, Vec<i64>)>,
    /// First and last day of the document's date, `2026-12-31`; empty: open.
    pub from: String,
    pub to: String,
    pub inbox: bool,
    pub on_phone: bool,
    /// A saved view; its conditions apply on top of the others.
    pub view: Option<i64>,
    pub order: Order,
    pub reverse: bool,
}

impl Filter {
    pub fn active(&self) -> usize {
        self.tags.len()
            + self.without.len()
            + self.untagged as usize
            + self.field.is_some() as usize
            + self.correspondent.is_some() as usize
            + self.document_type.is_some() as usize
            + self.storage_path.is_some() as usize
            + !(self.from.is_empty() && self.to.is_empty()) as usize
            + self.inbox as usize
            + self.on_phone as usize
            + self.view.is_some() as usize
    }
}

/// What is already known about a file when it is uploaded; the server fills in the rest.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub tags: Vec<i64>,
    #[serde(default)]
    pub correspondent: Option<i64>,
    #[serde(default)]
    pub document_type: Option<i64>,
    /// `2026-12-31`; empty: the server finds the date in the text.
    #[serde(default)]
    pub created: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Upload {
    pub id: i64,
    pub name: String,
    pub mime: String,
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    pub title: Option<String>,
    pub about: About,
    pub queued: String,
    /// waiting, sending, processing, done, failed
    pub state: String,
    pub attempts: i64,
    pub next_try: i64,
    pub first_sent: Option<String>,
    pub task: Option<String>,
    pub doc: Option<i64>,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub id: i64,
    pub doc: i64,
    pub kind: String,
    pub body: Value,
    pub created: String,
    pub tried: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counts {
    pub docs: i64,
    pub files: i64,
    pub bytes: i64,
    pub uploads: i64,
    pub failed_uploads: i64,
    pub edits: i64,
}

fn ints(v: &Value) -> Vec<i64> {
    v.as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

impl Filter {
    /// What the server found, if that was for the words that are asked for now.
    pub fn found(&self) -> Option<&(String, Vec<i64>)> {
        self.found.as_ref().filter(|(q, _)| *q == self.text)
    }
}

/// The parts of an ORDER BY; commas inside of brackets are none between them.
fn parts(order: &str) -> Vec<&str> {
    let (mut out, mut from, mut deep) = (vec![], 0, 0);
    for (i, c) in order.char_indices() {
        match c {
            '(' => deep += 1,
            ')' => deep -= 1,
            ',' if deep == 0 => {
                out.push(order[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(order[from..].trim());
    out
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// The search words as an FTS5 query: all must occur, each may be the start of a longer word.
pub fn fts_query(input: &str) -> Option<String> {
    let words: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// A piece of the text around the first search word found in it.
fn snippet(content: &str, query: &str) -> String {
    let lower = content.to_lowercase();
    let at = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter_map(|w| lower.find(&w.to_lowercase()))
        .min();
    let Some(at) = at else {
        return String::new();
    };
    // lower-casing can change lengths, so count characters instead of trusting the byte offset
    let n = lower[..at].chars().count();
    let from = n.saturating_sub(40);
    let piece: String = content.chars().skip(from).take(160).collect();
    let piece = piece.split_whitespace().collect::<Vec<_>>().join(" ");
    if from > 0 {
        format!("… {piece}")
    } else {
        piece
    }
}

/// Space the library can still use when the phone is full, so that everything stays readable.
const RESERVE: &str = "reserve";
const RESERVE_SIZE: usize = 2_000_000;

impl Store {
    /// Also works on a phone without any space left: then the reserve is given up for it.
    pub fn open(dir: &Path) -> Result<Store> {
        match Self::try_open(dir) {
            Err(e) if util::is_full(&e) && std::fs::remove_file(dir.join(RESERVE)).is_ok() => {
                Self::try_open(dir)
            }
            r => r,
        }
    }

    /// Put some space aside, unless the phone is short of it already.
    pub fn keep_reserve(&self) {
        let p = self.dir.join(RESERVE);
        if p.exists() || !util::free_space(&self.dir).is_ok_and(|f| f > 50_000_000) {
            return;
        }
        if std::fs::write(&p, vec![0x55; RESERVE_SIZE]).is_err() {
            let _ = std::fs::remove_file(&p);
        }
    }

    fn try_open(dir: &Path) -> Result<Store> {
        std::fs::create_dir_all(dir)?;
        let mut db = Connection::open(dir.join("library.db"))?;
        db.busy_timeout(Duration::from_secs(20))?;
        db.create_collation(crate::names::COLLATION, crate::names::compare)?;
        crate::names::like_for_all_letters(&db)?;
        // for the order of whole lists: worked out once for each name, not for each comparison
        db.create_scalar_function(
            "name_key",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |c| Ok(c.get::<Option<String>>(0)?.map(|n| crate::names::key(&n))),
        )?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // FULL: a queued upload must survive the battery being pulled
        db.pragma_update(None, "synchronous", "FULL")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let newest = 1 + UPGRADES.len() as i64;
        if version > newest {
            bail!("the library on this phone was written by a newer version of the app");
        }
        if version < newest {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // another thread may have been first
            let v: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if v == 0 {
                tx.execute_batch(SCHEMA)?;
            }
            for sql in &UPGRADES[(v.max(1) - 1) as usize..] {
                tx.execute_batch(sql)?;
            }
            tx.pragma_update(None, "user_version", newest)?;
            tx.commit()?;
        }
        Ok(Store {
            dir: dir.to_path_buf(),
            db,
        })
    }

    /// Another value than before if anything in the library was changed since, by this connection or another one.
    pub fn state(&self) -> Result<(i64, i64)> {
        Ok(self.db.query_row(
            "SELECT data_version, total_changes() FROM pragma_data_version",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn tx(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    // ---- settings ----

    pub fn get(&self, key: &str) -> Option<String> {
        get_meta(&self.db, key)
    }
    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        set_meta(&self.db, key, value)
    }
    pub fn unset(&self, key: &str) -> Result<()> {
        self.db.execute("DELETE FROM meta WHERE key = ?", [key])?;
        Ok(())
    }
    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.get(key).map_or(default, |v| v == "1")
    }
    /// All of them, for the screens, which must not wait for one.
    pub fn all(&self) -> Result<HashMap<String, String>> {
        Ok(self
            .db
            .prepare_cached("SELECT key, value FROM meta")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    // ---- files ----

    /// Files live in a directory per library: restoring a backup fills a new one and switches over.
    pub fn root(&self) -> PathBuf {
        self.dir
            .join(self.get("root").unwrap_or_else(|| "library-0".into()))
    }

    pub fn file_path(&self, doc: i64, kind: &str) -> PathBuf {
        self.root().join(format!("{doc}.{kind}"))
    }

    /// The path of a file that is on the phone.
    pub fn file(&self, doc: i64, kind: &str) -> Option<PathBuf> {
        let n: i64 = self
            .db
            .query_row(
                "SELECT count(*) FROM files WHERE doc = ? AND kind = ?",
                params![doc, kind],
                |r| r.get(0),
            )
            .ok()?;
        let p = self.file_path(doc, kind);
        (n > 0 && p.is_file()).then_some(p)
    }

    pub fn file_state(&self, doc: i64, kind: &str) -> Result<Option<(Option<String>, String)>> {
        Ok(self
            .db
            .query_row(
                "SELECT etag, rev FROM files WHERE doc = ? AND kind = ?",
                params![doc, kind],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn put_file(
        &self,
        doc: i64,
        kind: &str,
        etag: Option<&str>,
        size: u64,
        rev: &str,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO files (doc, kind, etag, size, rev) VALUES (?,?,?,?,?)
             ON CONFLICT (doc, kind) DO UPDATE SET etag = excluded.etag, size = excluded.size, rev = excluded.rev",
            params![doc, kind, etag, size as i64, rev],
        )?;
        Ok(())
    }

    pub fn mark_opened(&self, doc: i64) -> Result<()> {
        self.db
            .execute("UPDATE files SET opened = 1 WHERE doc = ?", [doc])?;
        Ok(())
    }

    fn drop_files(&self, doc: i64, kinds: &[&str]) -> Result<()> {
        for k in kinds {
            // the row first: a file without a row is swept later, a row without a file would lie
            self.db.execute(
                "DELETE FROM files WHERE doc = ? AND kind = ?",
                params![doc, k],
            )?;
            let _ = std::fs::remove_file(self.file_path(doc, k));
        }
        Ok(())
    }

    /// Files the phone should have but does not, or has in an older state: `(document, kind)`, newest first.
    pub fn wanted_files(&self, everything: bool) -> Result<Vec<(i64, String)>> {
        let mut out = vec![];
        for (kind, cond) in [
            ("thumb", "1"),
            (
                "view",
                if everything {
                    "1"
                } else {
                    "(d.keep = 1 OR f.opened = 1)"
                },
            ),
            (
                "original",
                if everything {
                    "json_extract(d.server, '$.archived_file_name') IS NOT NULL"
                } else {
                    "0"
                },
            ),
        ] {
            let mut q = self.db.prepare(&format!(
                "SELECT d.id FROM docs d LEFT JOIN files f ON f.doc = d.id AND f.kind = ?1
                 WHERE d.hidden = 0 AND {cond} AND (f.doc IS NULL OR f.rev != d.modified) ORDER BY d.created DESC, d.id DESC"
            ))?;
            for id in q.query_map([kind], |r| r.get::<_, i64>(0))? {
                out.push((id?, kind.to_string()));
            }
        }
        Ok(out)
    }

    /// Give back the space of files that are neither marked nor were ever opened.
    pub fn drop_unmarked_files(&self) -> Result<()> {
        let mut q = self.db.prepare(
            "SELECT DISTINCT d.id FROM docs d JOIN files f ON f.doc = d.id
             WHERE d.keep = 0 AND NOT EXISTS (SELECT 1 FROM files o WHERE o.doc = d.id AND o.opened = 1)",
        )?;
        let ids: Vec<i64> = q.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for id in ids {
            self.drop_files(id, &["view", "original"])?;
        }
        Ok(())
    }

    /// Remove what an interruption left behind. Only while nothing else is running.
    pub fn sweep(&self) -> Result<()> {
        self.keep_reserve();
        let _ = std::fs::remove_file(self.dir.join("preview.pdf"));
        let root = self.root();
        for e in std::fs::read_dir(&self.dir)?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let other_library = name.starts_with("library-") && e.path() != root;
            let gate = name.starts_with(crate::gate::DIR);
            if (other_library || gate || name == "staging") && e.path().is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        let uploads: BTreeSet<String> = self
            .db
            .prepare("SELECT path FROM uploads")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let photos: BTreeSet<String> = self
            .db
            .prepare("SELECT photo FROM scan_pages")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        // photos the camera may just be writing, see scan.rs
        let capture = self.get("capture").map(|n| n.replace(".jpg", "."));
        for (dir, known) in [("uploads", uploads), ("scan", photos)] {
            let Ok(rd) = std::fs::read_dir(self.dir.join(dir)) else {
                continue;
            };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let now = capture.as_ref().is_some_and(|c| name.starts_with(c));
                if !known.contains(&name) && !now {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        Ok(())
    }

    // ---- documents ----

    fn where_sql(&self, f: &Filter, binds: &mut Vec<Box<dyn ToSql>>) -> String {
        let mut w = vec!["d.hidden = 0".to_string()];
        for t in &f.tags {
            w.push("d.id IN (SELECT doc FROM doc_tags WHERE tag = ?)".into());
            binds.push(Box::new(*t));
        }
        for t in &f.without {
            w.push("d.id NOT IN (SELECT doc FROM doc_tags WHERE tag = ?)".into());
            binds.push(Box::new(*t));
        }
        if f.untagged {
            w.push("NOT EXISTS (SELECT 1 FROM doc_tags x WHERE x.doc = d.id)".into());
        }
        for (col, v) in [
            ("d.correspondent", f.correspondent),
            ("d.document_type", f.document_type),
            ("d.storage_path", f.storage_path),
        ] {
            match v {
                None => {}
                Some(0) => w.push(format!("{col} IS NULL")),
                Some(id) => {
                    w.push(format!("{col} = ?"));
                    binds.push(Box::new(id));
                }
            }
        }
        if let Some((id, op, v)) = &f.field {
            w.push(views::field_sql(*id, op, v, binds).unwrap_or_else(|| "0".into()));
        }
        for (day, op) in [(&f.from, ">="), (&f.to, "<=")] {
            if !day.is_empty() {
                w.push(format!("d.created {op} ?"));
                binds.push(Box::new(day.clone()));
            }
        }
        if f.inbox {
            w.push(IN_INBOX.into());
        }
        if f.on_phone {
            w.push("EXISTS (SELECT 1 FROM files x WHERE x.doc = d.id AND x.kind = 'view')".into());
        }
        if let Some(v) = f.view {
            let sql = self
                .view(v)
                .ok()
                .flatten()
                .and_then(|v| views::sql(&v, binds));
            // only the server can apply it: what it said last. Removed: nothing rather than everything
            w.push(sql.unwrap_or_else(|| {
                let ids = self.view_ids().remove(&v).unwrap_or_default();
                binds.push(Box::new(json!(ids).to_string()));
                "d.id IN (SELECT value FROM json_each(?))".into()
            }));
        }
        if let Some((_, ids)) = f.found() {
            binds.push(Box::new(json!(ids).to_string()));
            w.push("d.id IN (SELECT value FROM json_each(?))".into());
        } else if let Some(q) = fts_query(&f.text) {
            w.push("d.id IN (SELECT rowid FROM docs_fts WHERE docs_fts MATCH ?)".into());
            binds.push(Box::new(q));
        } else if !f.text.trim().is_empty() {
            // only punctuation: matches nothing rather than everything
            w.push("0".into());
        }
        w.join(" AND ")
    }

    fn view(&self, id: i64) -> Result<Option<Value>> {
        let raw: Option<String> = self
            .db
            .query_row(
                "SELECT raw FROM entities WHERE kind = 'saved_views' AND id = ?",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
    }

    /// The documents of the views only the server can apply, as of the last sync.
    fn view_ids(&self) -> HashMap<i64, Vec<i64>> {
        self.json("view_ids")
    }

    /// The views whose conditions the phone cannot apply itself, as questions for the server.
    pub fn views_for_the_server(&self) -> Result<Vec<(i64, views::Query)>> {
        let mut out = vec![];
        for (id, v) in self.raw_entities("saved_views")? {
            if views::sql(&v, &mut vec![]).is_none() {
                out.push((id, views::query(&v)));
            }
        }
        Ok(out)
    }

    /// Tags, custom fields, … as the server describes them, by name.
    pub fn raw_entities(&self, kind: &str) -> Result<Vec<(i64, Value)>> {
        self.db
            .prepare("SELECT id, raw FROM entities WHERE kind = ? ORDER BY name COLLATE names")?
            .query_map([kind], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?
            .map(|r| {
                let (id, raw) = r?;
                Ok((id, serde_json::from_str(&raw)?))
            })
            .collect()
    }

    /// The server made or changed this tag, view, …: known at once, not only after the next sync.
    pub fn learn(&mut self, kind: &str, v: &Value) -> Result<()> {
        let id = v["id"].as_i64().context("without id")?;
        let mut all: Vec<Value> = self
            .raw_entities(kind)?
            .into_iter()
            .filter(|(i, _)| *i != id)
            .map(|(_, v)| v)
            .collect();
        all.push(v.clone());
        let tx = self.tx()?;
        put_entities(&tx, kind, &all)?;
        tx.commit()?;
        Ok(())
    }
    /// It is gone. What documents have of it goes with the next sync.
    pub fn unlearn(&mut self, kind: &str, id: i64) -> Result<()> {
        let all: Vec<Value> = self
            .raw_entities(kind)?
            .into_iter()
            .filter(|(i, _)| *i != id)
            .map(|(_, v)| v)
            .collect();
        let tx = self.tx()?;
        put_entities(&tx, kind, &all)?;
        tx.commit()?;
        Ok(())
    }

    /// What the server says about the account: `user`, `permissions` and `settings`; `Null` if it did not.
    pub fn account(&self) -> Value {
        self.get("account")
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }

    pub fn views(&self) -> Result<Vec<SavedView>> {
        let raw: Vec<(i64, String, String)> = self
            .db
            .prepare("SELECT id, name, raw FROM entities WHERE kind = 'saved_views' ORDER BY name COLLATE names")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let asked = self.view_ids();
        // whitepaper keeps this with the account, others with the view
        let front = self.account()["settings"]["saved_views"]["dashboard_views_visible_ids"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_i64).collect::<Vec<_>>());
        raw.into_iter()
            .map(|(id, name, raw)| {
                let v: Value = serde_json::from_str(&raw)?;
                Ok(SavedView {
                    id,
                    name,
                    usable: views::sql(&v, &mut vec![]).is_some() || asked.contains_key(&id),
                    front: match &front {
                        Some(l) => l.contains(&id),
                        None => v["show_on_dashboard"] == true,
                    },
                })
            })
            .collect()
    }

    pub fn count(&self, f: &Filter) -> Result<i64> {
        let mut binds = vec![];
        let w = self.where_sql(f, &mut binds);
        Ok(self.db.query_row(
            &format!("SELECT count(*) FROM docs d WHERE {w}"),
            rusqlite::params_from_iter(binds.iter()),
            |r| r.get(0),
        )?)
    }

    fn order_sql(&self, f: &Filter) -> String {
        let view = f.view.and_then(|v| self.view(v).ok().flatten());
        let by_name = |kind: &str, id: &str| {
            format!(
                "name_key((SELECT name FROM entities WHERE kind = '{kind}' AND id = {id})), d.id DESC"
            )
        };
        let order = match (f.order, &view) {
            (Order::Created | Order::Relevance, Some(v)) => views::order(v).to_string(),
            (Order::Created | Order::Relevance, _) => "d.created DESC, d.id DESC".into(),
            (Order::Added, _) => "d.added DESC, d.id DESC".into(),
            (Order::Title, _) => "name_key(d.title), d.id DESC".into(),
            (Order::Modified, _) => "d.modified DESC, d.id DESC".into(),
            (Order::Correspondent, _) => by_name("correspondents", "d.correspondent"),
            (Order::Type, _) => by_name("document_types", "d.document_type"),
            (Order::Storage, _) => by_name("storage_paths", "d.storage_path"),
            (Order::Asn, _) => "d.asn DESC, d.id DESC".into(),
            (Order::Pages, _) => "d.page_count DESC, d.id DESC".into(),
        };
        if !f.reverse {
            return order;
        }
        // turned round as a whole, whatever a view sorts by
        parts(&order)
            .iter()
            .map(|o| match o.strip_suffix(" DESC") {
                Some(o) => o.to_string(),
                None => format!("{} DESC", o.trim_end_matches(" ASC")),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn list(&self, f: &Filter, limit: usize, offset: usize) -> Result<Vec<Doc>> {
        let mut binds = vec![];
        let w = self.where_sql(f, &mut binds);
        let order = self.order_sql(f);
        let searching = !f.text.trim().is_empty();
        let mut q = self.db.prepare(&format!(
            "SELECT {DOC_COLS} FROM docs d WHERE {w} ORDER BY {order} LIMIT {limit} OFFSET {offset}"
        ))?;
        let mut out = q
            .query_map(rusqlite::params_from_iter(binds.iter()), doc_row)?
            .collect::<Result<Vec<_>, _>>()?;
        if f.order == Order::Relevance
            && let Some(rank) = self.ranked(f)?
        {
            out.sort_by_key(|d| rank.get(&d.id).copied().unwrap_or(usize::MAX));
            if f.reverse {
                out.reverse();
            }
        }
        if searching {
            // nobody scrolls through thousands of hits, but a common word can have that many
            for d in out.iter_mut().take(200) {
                let content: String = self
                    .db
                    .prepare_cached("SELECT content FROM docs WHERE id = ?")?
                    .query_row([d.id], |r| r.get(0))?;
                d.snippet = snippet(&content, &f.text);
            }
        }
        self.add_tags(&mut out)?;
        self.add_facts(&mut out)?;
        Ok(out)
    }

    fn add_tags(&self, docs: &mut [Doc]) -> Result<()> {
        // for many documents all there are are read in one go, which is faster than asking for each
        if docs.len() < 200 {
            for d in docs {
                d.tags = self.doc_tags(d.id)?;
            }
            return Ok(());
        }
        let mut of: HashMap<i64, Vec<i64>> = HashMap::with_capacity(docs.len());
        let mut q = self
            .db
            .prepare_cached("SELECT doc, tag FROM doc_tags ORDER BY doc, tag")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            of.entry(r.get(0)?).or_default().push(r.get(1)?);
        }
        for d in docs {
            d.tags = of.remove(&d.id).unwrap_or_default();
        }
        Ok(())
    }

    /// What the lists show besides, if the user wants that.
    fn add_facts(&self, docs: &mut [Doc]) -> Result<()> {
        let [storage, asn, pages, added, modified] = [
            "row-storage",
            "row-asn",
            "row-pages",
            "row-added",
            "row-modified",
        ]
        .map(|k| self.flag(k, false));
        let fields: Vec<i64> = self.json("row-fields");
        if !(storage || asn || pages || added || modified) && fields.is_empty() {
            return Ok(());
        }
        let defs: HashMap<i64, Value> = self.raw_entities("custom_fields")?.into_iter().collect();
        let mut q = self
            .db
            .prepare(&format!("SELECT {NOW} FROM docs d WHERE d.id = ?"))?;
        for d in docs {
            let raw: String = q.query_row([d.id], |r| r.get(0))?;
            let v: Value = serde_json::from_str(&raw)?;
            let mut l = vec![];
            if storage {
                l.push(name_of(
                    &self.db,
                    "storage_paths",
                    v["storage_path"].as_i64(),
                )?);
            }
            if let Some(n) = d.asn.filter(|_| asn) {
                l.push(format!("No. {n}"));
            }
            if let Some(n) = v["page_count"].as_i64().filter(|_| pages) {
                l.push(if n == 1 {
                    "1 page".into()
                } else {
                    format!("{n} pages")
                });
            }
            if added {
                l.push(format!("Added {}", util::nice_date(&d.added)));
            }
            if modified {
                l.push(format!("Changed {}", util::nice_date(text(&v["modified"]))));
            }
            for id in &fields {
                let c = v["custom_fields"]
                    .as_array()
                    .and_then(|a| a.iter().find(|c| c["field"] == *id));
                if let (Some(c), Some(f)) = (c, defs.get(id)) {
                    l.push(format!(
                        "{}: {}",
                        text(&f["name"]),
                        field_text(f, &c["value"])
                    ));
                }
            }
            l.retain(|x| !x.is_empty());
            d.more = l.join(" · ");
        }
        Ok(())
    }

    /// How well each document matches the search, the best one 0; `None` without a search.
    fn ranked(&self, f: &Filter) -> Result<Option<HashMap<i64, usize>>> {
        let ids: Vec<i64> = match (f.found(), fts_query(&f.text)) {
            (Some((_, ids)), _) => ids.clone(),
            (None, Some(q)) => self
                .db
                .prepare("SELECT rowid FROM docs_fts WHERE docs_fts MATCH ? ORDER BY rank")?
                .query_map([q], |r| r.get(0))?
                .collect::<Result<_, _>>()?,
            (None, None) => return Ok(None),
        };
        Ok(Some(
            ids.into_iter().enumerate().map(|(i, d)| (d, i)).collect(),
        ))
    }

    /// How the word being typed may go on: words of the documents, the most frequent first.
    pub fn complete(&self, start: &str) -> Result<Vec<String>> {
        let start: String = crate::names::fold(start);
        if start.chars().count() < 2 {
            return Ok(vec![]);
        }
        self.db.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS temp.words USING fts5vocab(main, docs_fts, row)",
        )?;
        let terms: Vec<String> = self
            .db
            .prepare("SELECT term FROM temp.words WHERE term >= ?1 AND term < ?1 || char(1114111) ORDER BY doc DESC, term LIMIT 6")?
            .query_map([&start], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        // the index has the words without accents: as they are written stands in the text
        let mut text = self.db.prepare("SELECT title || ' ' || content FROM docs WHERE id = (SELECT rowid FROM docs_fts WHERE docs_fts MATCH ? LIMIT 1)")?;
        let mut out = vec![];
        for t in terms {
            let c: Option<String> = text
                .query_row([format!("\"{t}\"")], |r| r.get(0))
                .optional()?;
            let word = c
                .as_deref()
                .into_iter()
                .flat_map(|c| c.split(|c: char| !c.is_alphanumeric()))
                .find(|w| crate::names::fold(w) == t)
                .map_or(t.clone(), str::to_lowercase);
            if !out.contains(&word) {
                out.push(word);
            }
        }
        Ok(out)
    }

    fn doc_tags(&self, id: i64) -> Result<Vec<i64>> {
        Ok(self
            .db
            .prepare_cached("SELECT tag FROM doc_tags WHERE doc = ? ORDER BY tag")?
            .query_map([id], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn detail(&self, id: i64) -> Result<Option<DocDetail>> {
        let row = self
            .db
            .query_row(
                &format!("SELECT {DOC_COLS}, d.content, {NOW} FROM docs d WHERE d.id = ? AND d.hidden = 0"),
                [id],
                |r| {
                    Ok((
                        doc_row(r)?,
                        r.get::<_, String>(DOC_COLS_N)?,
                        r.get::<_, String>(DOC_COLS_N + 1)?,
                    ))
                },
            )
            .optional()?;
        let Some((mut doc, content, server)) = row else {
            return Ok(None);
        };
        doc.tags = self.doc_tags(id)?;
        let s: Value = serde_json::from_str(&server)?;
        let mut notes: Vec<Note> = s["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|n| Note {
                id: n["id"].as_i64().unwrap_or(0),
                text: text(&n["note"]).into(),
                created: text(&n["created"]).into(),
                user: text(&n["user"]["username"]).into(),
                pending: false,
            })
            .collect();
        for e in self.edits(Some(id))?.iter().filter(|e| e.kind == "note") {
            notes.insert(
                0,
                Note {
                    id: 0,
                    text: text(&e.body["note"]).into(),
                    created: e.created.clone(),
                    user: String::new(),
                    pending: true,
                },
            );
        }
        let mut custom_fields = vec![];
        for c in s["custom_fields"].as_array().into_iter().flatten() {
            let raw: Option<String> = self
                .db
                .query_row(
                    "SELECT raw FROM entities WHERE kind = 'custom_fields' AND id = ?",
                    [c["field"].as_i64()],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(field) = raw.and_then(|r| serde_json::from_str::<Value>(&r).ok()) else {
                continue;
            };
            custom_fields.push((
                text(&field["name"]).to_string(),
                field_text(&field, &c["value"]),
            ));
        }
        let size = self
            .file(id, "view")
            .and_then(|p| p.metadata().ok())
            .map(|m| m.len());
        Ok(Some(DocDetail {
            content,
            file_name: s["original_file_name"]
                .as_str()
                .unwrap_or(&doc.title)
                .to_string(),
            mime: text(&s["mime_type"]).to_string(),
            pages: s["page_count"].as_i64(),
            can_change: s["user_can_change"].as_bool().unwrap_or(true),
            notes,
            custom_fields,
            size,
            doc,
            raw: s,
        }))
    }

    /// The file name and media type the viewable file has outside the app.
    pub fn outside_name(&self, id: i64) -> Result<(String, String)> {
        let server: String =
            self.db
                .query_row("SELECT server FROM docs WHERE id = ?", [id], |r| r.get(0))?;
        let s: Value = serde_json::from_str(&server)?;
        Ok(match s["archived_file_name"].as_str() {
            Some(a) => (util::safe_name(a, "document.pdf"), "application/pdf".into()),
            None => (
                util::safe_name(text(&s["original_file_name"]), "document"),
                s["mime_type"]
                    .as_str()
                    .unwrap_or("application/octet-stream")
                    .into(),
            ),
        })
    }

    pub fn entities(&self, kind: &str) -> Result<Vec<Entity>> {
        // counted in one go: a question for each of them would go through all documents every time
        let counted = match kind {
            "tags" => {
                "SELECT tag AS id, count(*) AS n FROM doc_tags WHERE doc NOT IN (SELECT id FROM docs WHERE hidden = 1) GROUP BY tag"
            }
            "correspondents" => {
                "SELECT correspondent AS id, count(*) AS n FROM docs WHERE hidden = 0 GROUP BY correspondent"
            }
            "document_types" => {
                "SELECT document_type AS id, count(*) AS n FROM docs WHERE hidden = 0 GROUP BY document_type"
            }
            "storage_paths" => {
                "SELECT storage_path AS id, count(*) AS n FROM docs WHERE hidden = 0 GROUP BY storage_path"
            }
            "custom_fields" => {
                "SELECT json_extract(f.value, '$.field') AS id, count(DISTINCT d.id) AS n FROM docs d, json_each(coalesce(d.now, d.server), '$.custom_fields') f
                 WHERE d.hidden = 0 AND d.field_count > 0 GROUP BY 1"
            }
            _ => "SELECT 0 AS id, 0 AS n",
        };
        Ok(self
            .db
            .prepare(&format!(
                "SELECT e.id, e.name, coalesce(json_extract(e.raw, '$.color'), ''), coalesce(c.n, 0), coalesce(json_extract(e.raw, '$.is_inbox_tag'), 0)
                 FROM entities e LEFT JOIN ({counted}) c ON c.id = e.id WHERE e.kind = ? ORDER BY e.name COLLATE names"
            ))?
            .query_map([kind], |r| {
                Ok(Entity {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    color: r.get(2)?,
                    count: r.get(3)?,
                    inbox: r.get(4)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    pub fn counts(&self) -> Result<Counts> {
        Ok(self.db.query_row(
            "SELECT (SELECT count(*) FROM docs WHERE hidden = 0),
                    (SELECT count(*) FROM files f JOIN docs d ON d.id = f.doc WHERE f.kind = 'view' AND d.hidden = 0),
                    (SELECT coalesce(sum(size), 0) FROM files),
                    (SELECT count(*) FROM uploads WHERE state IN ('waiting', 'sending', 'processing')),
                    (SELECT count(*) FROM uploads WHERE state = 'failed'),
                    (SELECT count(*) FROM edits)",
            [],
            |r| {
                Ok(Counts {
                    docs: r.get(0)?,
                    files: r.get(1)?,
                    bytes: r.get(2)?,
                    uploads: r.get(3)?,
                    failed_uploads: r.get(4)?,
                    edits: r.get(5)?,
                })
            },
        )?)
    }

    /// Whether something waits for the server and may be tried now.
    pub fn work_due(&self) -> Result<bool> {
        let n: i64 = self.db.query_row(
            "SELECT (SELECT count(*) FROM edits) + (SELECT count(*) FROM uploads
             WHERE state IN ('sending', 'processing') OR (state = 'waiting' AND next_try <= ?))",
            [util::unix_now()],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    pub fn set_keep(&self, id: i64, keep: bool) -> Result<()> {
        self.db
            .execute("UPDATE docs SET keep = ? WHERE id = ?", params![keep, id])?;
        Ok(())
    }

    // ---- edits ----

    pub fn edits(&self, doc: Option<i64>) -> Result<Vec<Edit>> {
        read_edits(&self.db, doc)
    }

    /// Change fields of a document: `title`, `created`, `correspondent`, `document_type`.
    pub fn edit_fields(&mut self, doc: i64, fields: Map<String, Value>) -> Result<()> {
        self.queue_edit(doc, "patch", Value::Object(fields))
    }

    pub fn edit_tags(&mut self, doc: i64, tags: &[i64]) -> Result<()> {
        let old: BTreeSet<i64> = self.doc_tags(doc)?.into_iter().collect();
        let new: BTreeSet<i64> = tags.iter().copied().collect();
        let add: Vec<i64> = new.difference(&old).copied().collect();
        let remove: Vec<i64> = old.difference(&new).copied().collect();
        if add.is_empty() && remove.is_empty() {
            return Ok(());
        }
        self.queue_edit(doc, "tags", json!({"add": add, "remove": remove}))
    }

    pub fn add_note(&mut self, doc: i64, note: &str) -> Result<()> {
        if note.trim().is_empty() {
            return Ok(());
        }
        self.queue_edit(doc, "note", json!({"note": note.trim()}))
    }

    pub fn delete_doc(&mut self, doc: i64) -> Result<()> {
        self.queue_edit(doc, "delete", json!({}))
    }

    /// Take deletions back that nobody has begun to send. Returns the documents this was too late for: the server may
    /// have them in its trash by now.
    pub fn undelete(&mut self, docs: &[i64]) -> Result<Vec<i64>> {
        let tx = self.tx()?;
        let mut late = vec![];
        for &doc in docs {
            let back = tx.execute(
                "DELETE FROM edits WHERE doc = ? AND kind = 'delete' AND tried = 0",
                [doc],
            )?;
            let sent: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM edits WHERE doc = ? AND kind = 'delete')",
                [doc],
                |r| r.get(0),
            )?;
            if back == 0 || sent {
                late.push(doc);
            } else {
                refresh(&tx, doc)?;
            }
        }
        tx.commit()?;
        Ok(late)
    }

    fn queue_edit(&mut self, doc: i64, kind: &str, body: Value) -> Result<()> {
        let tx = self.tx()?;
        // join with an edit of the same kind that has not been tried yet; one that was may be on its way
        let last = read_edits(&tx, Some(doc))?
            .into_iter()
            .rfind(|e| e.kind == kind && !e.tried);
        match (last, kind) {
            (Some(e), "patch") => {
                let mut b = e.body;
                if let (Some(b), Some(n)) = (b.as_object_mut(), body.as_object()) {
                    b.extend(n.clone());
                }
                tx.execute(
                    "UPDATE edits SET body = ? WHERE id = ?",
                    params![b.to_string(), e.id],
                )?;
            }
            (Some(e), "tags") => {
                let mut add: BTreeSet<i64> = ints(&e.body["add"]).into_iter().collect();
                let mut remove: BTreeSet<i64> = ints(&e.body["remove"]).into_iter().collect();
                for t in ints(&body["add"]) {
                    remove.remove(&t);
                    add.insert(t);
                }
                for t in ints(&body["remove"]) {
                    add.remove(&t);
                    remove.insert(t);
                }
                tx.execute(
                    "UPDATE edits SET body = ? WHERE id = ?",
                    params![json!({"add": add, "remove": remove}).to_string(), e.id],
                )?;
            }
            (Some(_), "delete") => {}
            _ => {
                tx.execute(
                    "INSERT INTO edits (doc, kind, body, created) VALUES (?,?,?,?)",
                    params![doc, kind, body.to_string(), util::now()],
                )?;
            }
        }
        refresh(&tx, doc)?;
        tx.commit()?;
        Ok(())
    }

    /// Commit "this is being sent" before it is: afterwards nothing is merged into it any more.
    /// False if it is not to be sent any more: it was taken back a moment ago.
    pub fn edit_tried(&self, id: i64) -> Result<bool> {
        let n = (self.db).execute("UPDATE edits SET tried = 1 WHERE id = ?", [id])?;
        Ok(n > 0)
    }

    /// The edit reached the server (or was refused); `server` is the document's state there now.
    pub fn finish_edit(&mut self, e: &Edit, server: Option<&Value>) -> Result<()> {
        let tx = self.tx()?;
        tx.execute("DELETE FROM edits WHERE id = ?", [e.id])?;
        if let Some(s) = server {
            put_doc(&tx, s)?;
        } else {
            refresh(&tx, e.doc)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_doc(&mut self, id: i64) -> Result<()> {
        let tx = self.tx()?;
        for sql in [
            "DELETE FROM docs WHERE id = ?",
            "DELETE FROM doc_tags WHERE doc = ?",
            "DELETE FROM docs_fts WHERE rowid = ?",
            "DELETE FROM edits WHERE doc = ?",
            "DELETE FROM files WHERE doc = ?",
        ] {
            tx.execute(sql, [id])?;
        }
        tx.commit()?;
        for k in ["view", "original", "thumb"] {
            let _ = std::fs::remove_file(self.file_path(id, k));
        }
        Ok(())
    }

    // ---- notices ----

    pub fn notice(&self, message: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO notices (created, message) VALUES (?,?)",
            params![util::now(), message],
        )?;
        Ok(())
    }
    pub fn notices(&self) -> Result<Vec<(i64, String)>> {
        Ok(self
            .db
            .prepare("SELECT id, message FROM notices ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }
    pub fn dismiss_notice(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM notices WHERE id = ?", [id])?;
        Ok(())
    }

    // ---- uploads ----

    pub fn upload_dir(&self) -> PathBuf {
        self.dir.join("uploads")
    }

    /// Copy `r` into the queue. When this returns, the file is safely on the phone. The same file
    /// already waiting is not queued twice.
    pub fn enqueue(
        &mut self,
        r: &mut dyn Read,
        name: &str,
        mime: &str,
        title: Option<&str>,
        tags: &[i64],
    ) -> Result<i64> {
        let about = About {
            tags: tags.to_vec(),
            ..Default::default()
        };
        self.enqueue_about(r, name, mime, title, &about)
    }

    pub fn enqueue_about(
        &mut self,
        r: &mut dyn Read,
        name: &str,
        mime: &str,
        title: Option<&str>,
        about: &About,
    ) -> Result<i64> {
        let file = util::unique();
        let path = self.upload_dir().join(&file);
        let (size, sha) = util::store_file(r, &path)?;
        let done = (|| -> Result<Option<i64>> {
            if size == 0 {
                bail!("“{name}” is empty");
            }
            let tx = self.tx()?;
            let same: Option<i64> = tx
                .query_row(
                    "SELECT id FROM uploads WHERE sha256 = ? AND state IN ('waiting', 'sending', 'processing')",
                    [&sha],
                    |r| r.get(0),
                )
                .optional()?;
            if same.is_some() {
                return Ok(same);
            }
            tx.execute(
                "INSERT INTO uploads (name, mime, path, size, sha256, title, tags, queued, correspondent, document_type, created) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    util::safe_name(name, "document"),
                    mime,
                    file,
                    size as i64,
                    sha,
                    title.map(str::trim).filter(|t| !t.is_empty()),
                    json!(about.tags).to_string(),
                    util::now(),
                    about.correspondent,
                    about.document_type,
                    about.created
                ],
            )?;
            tx.commit()?;
            Ok(None)
        })();
        match done {
            Ok(None) => Ok(self.db.last_insert_rowid()),
            Ok(Some(id)) => {
                let _ = std::fs::remove_file(&path);
                Ok(id)
            }
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                Err(e)
            }
        }
    }

    pub fn uploads(&self) -> Result<Vec<Upload>> {
        let dir = self.upload_dir();
        Ok(self
            .db
            .prepare(
                "SELECT id, name, mime, path, size, sha256, title, tags, queued, state, attempts, next_try, first_sent, task, doc, message, correspondent, document_type, created FROM uploads ORDER BY id",
            )?
            .query_map([], |r| {
                Ok(Upload {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    mime: r.get(2)?,
                    path: dir.join(r.get::<_, String>(3)?),
                    size: r.get::<_, i64>(4)? as u64,
                    sha256: r.get(5)?,
                    title: r.get(6)?,
                    about: About {
                        tags: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
                        correspondent: r.get(16)?,
                        document_type: r.get(17)?,
                        created: r.get(18)?,
                    },
                    queued: r.get(8)?,
                    state: r.get(9)?,
                    attempts: r.get(10)?,
                    next_try: r.get(11)?,
                    first_sent: r.get(12)?,
                    task: r.get(13)?,
                    doc: r.get(14)?,
                    message: r.get(15)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    pub fn upload(&self, id: i64) -> Result<Option<Upload>> {
        Ok(self.uploads()?.into_iter().find(|u| u.id == id))
    }

    /// About to send: committed before the first byte leaves the phone.
    pub fn upload_sending(&self, id: i64) -> Result<()> {
        self.db.execute(
            "UPDATE uploads SET state = 'sending', attempts = attempts + 1, first_sent = coalesce(first_sent, ?), message = NULL WHERE id = ?",
            params![util::now(), id],
        )?;
        Ok(())
    }
    pub fn upload_processing(&self, id: i64, task: &str) -> Result<()> {
        self.db.execute(
            "UPDATE uploads SET state = 'processing', task = ?, message = NULL WHERE id = ?",
            params![task, id],
        )?;
        Ok(())
    }
    /// Back into the queue after a temporary failure; each time it waits longer, up to an hour.
    pub fn upload_retry(&self, id: i64, message: &str) -> Result<()> {
        let n: i64 = self
            .db
            .query_row("SELECT attempts FROM uploads WHERE id = ?", [id], |r| {
                r.get(0)
            })?;
        let pause = (15i64 << n.clamp(0, 8)).min(3600);
        self.db.execute(
            "UPDATE uploads SET state = 'waiting', task = NULL, message = ?, next_try = ? WHERE id = ?",
            params![message, util::unix_now() + pause, id],
        )?;
        Ok(())
    }
    pub fn upload_failed(&self, id: i64, message: &str) -> Result<()> {
        self.db.execute(
            "UPDATE uploads SET state = 'failed', message = ? WHERE id = ?",
            params![message, id],
        )?;
        Ok(())
    }
    /// The server has the document, so the phone's queued copy can go.
    pub fn upload_done(&self, u: &Upload, doc: Option<i64>, message: Option<&str>) -> Result<()> {
        self.db.execute(
            "UPDATE uploads SET state = 'done', doc = ?, message = ?, finished = ? WHERE id = ?",
            params![doc, message, util::now(), u.id],
        )?;
        let _ = std::fs::remove_file(&u.path);
        Ok(())
    }
    /// The user wants it tried now: a failed one from the start, a waiting one without its pause.
    pub fn upload_again(&self, id: i64) -> Result<()> {
        self.db.execute(
            "UPDATE uploads SET state = 'waiting', next_try = 0, attempts = CASE state WHEN 'failed' THEN 0 ELSE attempts END, task = NULL WHERE id = ? AND state IN ('failed', 'waiting')",
            [id],
        )?;
        Ok(())
    }
    /// Give a file that was not sent yet another title.
    pub fn rename_upload(&self, id: i64, title: &str) -> Result<()> {
        self.db.execute(
            "UPDATE uploads SET title = ? WHERE id = ?",
            params![title, id],
        )?;
        Ok(())
    }

    pub fn remove_upload(&self, id: i64) -> Result<()> {
        if let Some(u) = self.upload(id)? {
            self.db.execute("DELETE FROM uploads WHERE id = ?", [id])?;
            let _ = std::fs::remove_file(&u.path);
        }
        Ok(())
    }
    /// Finished ones disappear from the list after a week.
    pub fn forget_old_uploads(&self) -> Result<()> {
        self.db.execute(
            "DELETE FROM uploads WHERE state = 'done' AND finished < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-7 days')",
            [],
        )?;
        Ok(())
    }

    // ---- signing out ----

    /// Remove everything: documents, files, queue, scan, credentials. Theme, app lock and the like stay.
    pub fn erase(&mut self) -> Result<()> {
        let kept = crate::places::SHARED.map(|k| (k, self.get(k)));
        let tx = self.tx()?;
        for t in [
            "meta",
            "docs",
            "doc_tags",
            "entities",
            "files",
            "edits",
            "uploads",
            "notices",
            "scan_pages",
        ] {
            tx.execute(&format!("DELETE FROM {t}"), [])?;
        }
        tx.execute("INSERT INTO docs_fts (docs_fts) VALUES ('delete-all')", [])?;
        for (k, v) in kept {
            if let Some(v) = v {
                set_meta(&tx, k, &v)?;
            }
        }
        tx.commit()?;
        let _ = std::fs::remove_file(self.dir.join("preview.pdf"));
        for e in std::fs::read_dir(&self.dir)?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if e.path().is_dir()
                && (name.starts_with("library-")
                    || ["uploads", "scan", "staging", "share"].contains(&name.as_str()))
            {
                std::fs::remove_dir_all(e.path())?;
            }
        }
        // deleted rows would otherwise stay readable in the free pages of the database file
        self.db
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }
}

const DOC_COLS: &str = "d.id, d.title, d.created, d.added, d.correspondent, d.document_type, d.asn, d.keep,
    EXISTS (SELECT 1 FROM files f WHERE f.doc = d.id AND f.kind = 'view'), EXISTS (SELECT 1 FROM edits e WHERE e.doc = d.id),
    (SELECT coalesce(etag, rev) FROM files f WHERE f.doc = d.id AND f.kind = 'thumb')";
const DOC_COLS_N: usize = 11;

fn doc_row(r: &rusqlite::Row) -> rusqlite::Result<Doc> {
    Ok(Doc {
        id: r.get(0)?,
        title: r.get(1)?,
        created: r.get(2)?,
        added: r.get(3)?,
        correspondent: r.get(4)?,
        document_type: r.get(5)?,
        asn: r.get(6)?,
        keep: r.get(7)?,
        on_phone: r.get(8)?,
        pending: r.get(9)?,
        thumb: r.get(10)?,
        ..Default::default()
    })
}

pub fn field_text(field: &Value, v: &Value) -> String {
    if field["data_type"] == "select" {
        let opts = field["extra_data"]["select_options"].as_array();
        if let Some(o) = opts.and_then(|o| {
            o.iter()
                .find(|o| &o["id"] == v)
                .or_else(|| v.as_u64().and_then(|i| o.get(i as usize)))
        }) {
            return text(&o["label"]).to_string();
        }
    }
    match v {
        Value::Null => "–".into(),
        Value::String(s) if field["data_type"] == "date" => util::nice_date(s),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "Yes" } else { "No" }.into(),
        Value::Array(a) => a
            .iter()
            .map(|x| format!("#{x}"))
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    }
}

pub fn get_meta(db: &Connection, key: &str) -> Option<String> {
    db.query_row("SELECT value FROM meta WHERE key = ?", [key], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}
pub fn set_meta(db: &Connection, key: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT INTO meta (key, value) VALUES (?,?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

fn read_edits(db: &Connection, doc: Option<i64>) -> Result<Vec<Edit>> {
    db.prepare_cached("SELECT id, doc, kind, body, created, tried FROM edits WHERE ?1 IS NULL OR doc = ?1 ORDER BY id")?
        .query_map([doc], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, String>(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .map(|r| {
            let (id, doc, kind, body, created, tried) = r?;
            Ok(Edit {
                id,
                doc,
                kind,
                body: serde_json::from_str(&body)?,
                created,
                tried,
            })
        })
        .collect()
}

/// Store a document as the server sent it (with or without its text) and show it with the waiting edits on top.
pub fn put_doc(tx: &Connection, v: &Value) -> Result<()> {
    let id = v["id"].as_i64().context("document without id")?;
    let mut slim = v.clone();
    let content = slim.as_object_mut().and_then(|o| o.remove("content"));
    tx.execute(
        "INSERT INTO docs (id, server) VALUES (?,?) ON CONFLICT (id) DO UPDATE SET server = excluded.server",
        params![id, slim.to_string()],
    )?;
    if let Some(c) = content.as_ref().and_then(Value::as_str) {
        put_content(tx, id, c, text(&v["modified"]))?;
    }
    refresh(tx, id)
}

/// Does not update the search index; `refresh` does.
pub fn put_content(tx: &Connection, id: i64, content: &str, modified: &str) -> Result<()> {
    tx.execute(
        "UPDATE docs SET content = ?, content_rev = ? WHERE id = ?",
        params![content, modified, id],
    )?;
    Ok(())
}

fn name_of(tx: &Connection, kind: &str, id: Option<i64>) -> Result<String> {
    Ok(tx
        .prepare_cached("SELECT name FROM entities WHERE kind = ? AND id = ?")?
        .query_row(params![kind, id], |r| r.get(0))
        .optional()?
        .unwrap_or_default())
}

/// Recompute what is shown of a document: the server's state plus the waiting edits, and its search index.
pub fn refresh(tx: &Connection, id: i64) -> Result<()> {
    let row: Option<(String, String)> = tx
        .prepare_cached("SELECT server, content FROM docs WHERE id = ?")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((server, content)) = row else {
        return Ok(());
    };
    let mut d: Value = serde_json::from_str(&server)?;
    let mut tags: BTreeSet<i64> = ints(&d["tags"]).into_iter().collect();
    let mut hidden = false;
    let mut patched = false;
    let mut notes: Vec<String> = d["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| text(&n["note"]).to_string())
        .collect();
    for e in read_edits(tx, Some(id))? {
        match e.kind.as_str() {
            "patch" => {
                if let (Some(d), Some(p)) = (d.as_object_mut(), e.body.as_object()) {
                    d.extend(p.clone());
                    patched = true;
                }
            }
            "tags" => {
                for t in ints(&e.body["remove"]) {
                    tags.remove(&t);
                }
                tags.extend(ints(&e.body["add"]));
            }
            "note" => notes.push(text(&e.body["note"]).to_string()),
            "delete" => hidden = true,
            _ => {}
        }
    }
    let created: String = text(&d["created"]).chars().take(10).collect();
    let (corr, dtype) = (d["correspondent"].as_i64(), d["document_type"].as_i64());
    tx.prepare_cached(
        "UPDATE docs SET title = ?, created = ?, added = ?, modified = ?, correspondent = ?, document_type = ?, asn = ?, checksum = ?, hidden = ?, now = ? WHERE id = ?",
    )?
    .execute(params![
        text(&d["title"]),
        created,
        text(&d["added"]),
        text(&d["modified"]),
        corr,
        dtype,
        d["archive_serial_number"].as_i64(),
        d["versions"][0]["checksum"].as_str(),
        hidden,
        patched.then(|| d.to_string()),
        id
    ])?;
    tx.prepare_cached("DELETE FROM doc_tags WHERE doc = ?")?
        .execute([id])?;
    let mut extra = vec![
        name_of(tx, "correspondents", corr)?,
        name_of(tx, "document_types", dtype)?,
        text(&d["original_file_name"]).to_string(),
    ];
    if let Some(asn) = d["archive_serial_number"].as_i64() {
        extra.push(asn.to_string());
    }
    for t in &tags {
        tx.prepare_cached("INSERT INTO doc_tags (doc, tag) VALUES (?,?)")?
            .execute([id, *t])?;
        extra.push(name_of(tx, "tags", Some(*t))?);
    }
    extra.extend(notes);
    tx.prepare_cached("DELETE FROM docs_fts WHERE rowid = ?")?
        .execute([id])?;
    tx.prepare_cached("INSERT INTO docs_fts (rowid, title, content, extra) VALUES (?,?,?,?)")?
        .execute(params![id, text(&d["title"]), content, extra.join("\n")])?;
    Ok(())
}

/// Add or replace one tag, correspondent, …
pub fn put_entity(tx: &Connection, kind: &str, v: &Value) -> Result<()> {
    let id = v["id"].as_i64().context("without id")?;
    tx.execute(
        "INSERT INTO entities (kind, id, name, raw) VALUES (?,?,?,?) ON CONFLICT (kind, id) DO UPDATE SET name = excluded.name, raw = excluded.raw",
        params![kind, id, text(&v["name"]), v.to_string()],
    )?;
    Ok(())
}

/// Replace all tags, correspondents, … with what the server has.
pub fn put_entities(tx: &Connection, kind: &str, list: &[Value]) -> Result<()> {
    let old: HashMap<i64, (String, String)> = tx
        .prepare("SELECT id, name, raw FROM entities WHERE kind = ?")?
        .query_map([kind], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
        .collect::<Result<_, _>>()?;
    let mut renamed = vec![];
    let mut seen = BTreeSet::new();
    for v in list {
        let Some(id) = v["id"].as_i64() else { continue };
        seen.insert(id);
        let (name, raw) = (text(&v["name"]), v.to_string());
        match old.get(&id) {
            Some((_, r)) if *r == raw => continue,
            Some((n, _)) if n != name => renamed.push(id),
            None => renamed.push(id),
            _ => {}
        }
        tx.execute(
            "INSERT INTO entities (kind, id, name, raw) VALUES (?,?,?,?) ON CONFLICT (kind, id) DO UPDATE SET name = excluded.name, raw = excluded.raw",
            params![kind, id, name, raw],
        )?;
    }
    for id in old.keys().filter(|i| !seen.contains(i)) {
        tx.execute(
            "DELETE FROM entities WHERE kind = ? AND id = ?",
            params![kind, id],
        )?;
        renamed.push(*id);
    }
    // names are part of the search index
    let sql = match kind {
        "tags" => "SELECT doc FROM doc_tags WHERE tag = ?",
        "correspondents" => "SELECT id FROM docs WHERE correspondent = ?",
        "document_types" => "SELECT id FROM docs WHERE document_type = ?",
        _ => return Ok(()),
    };
    let mut docs = BTreeSet::new();
    for id in renamed {
        for d in tx
            .prepare_cached(sql)?
            .query_map([id], |r| r.get::<_, i64>(0))?
        {
            docs.insert(d?);
        }
    }
    for d in docs {
        refresh(tx, d)?;
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct TempDir(pub PathBuf);
    #[allow(clippy::new_without_default)]
    impl TempDir {
        pub fn new() -> Self {
            let p = std::env::temp_dir().join(format!("wp-mobile-{}", util::unique()));
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn server_doc(id: i64, title: &str) -> Value {
        json!({"id": id, "title": title, "content": format!("Text of document {id} about Müllabfuhr"), "created": "2024-03-15", "added": "2024-03-16T10:00:00+00:00",
            "modified": "2024-03-16T10:00:00+00:00", "correspondent": 1, "document_type": null, "tags": [1], "notes": [], "custom_fields": [],
            "original_file_name": "scan.png", "archived_file_name": "scan.pdf", "mime_type": "image/png", "page_count": 1, "user_can_change": true,
            "versions": [{"checksum": format!("sum{id}")}]})
    }

    fn filled() -> (TempDir, Store) {
        let d = TempDir::new();
        let mut s = Store::open(&d.0).unwrap();
        let tx = s.tx().unwrap();
        put_entities(
            &tx,
            "tags",
            &[
                json!({"id": 1, "name": "Inbox", "color": "#ff0000", "is_inbox_tag": true}),
                json!({"id": 2, "name": "Steuer"}),
            ],
        )
        .unwrap();
        put_entities(
            &tx,
            "correspondents",
            &[json!({"id": 1, "name": "Stadtwerke"})],
        )
        .unwrap();
        for i in 1..=3 {
            put_doc(&tx, &server_doc(i, &format!("Rechnung {i}"))).unwrap();
        }
        tx.commit().unwrap();
        (d, s)
    }

    fn find(s: &Store, q: &str) -> usize {
        s.list(
            &Filter {
                text: q.into(),
                ..Default::default()
            },
            50,
            0,
        )
        .unwrap()
        .len()
    }

    #[test]
    fn search_finds_text_names_and_prefixes() {
        let (_d, s) = filled();
        assert_eq!(find(&s, "mullabfuhr"), 3, "without the umlaut");
        assert_eq!(find(&s, "Müllab"), 3, "start of a word");
        assert_eq!(
            find(&s, "stadtwerke rechnung"),
            3,
            "correspondent and title"
        );
        assert_eq!(
            find(&s, "\"rechnung\" 2 OR"),
            0,
            "operators are plain words"
        );
        assert_eq!(find(&s, "***"), 0);
        assert_eq!(find(&s, ""), 3);
        let hit = &s
            .list(
                &Filter {
                    text: "müllabfuhr".into(),
                    ..Default::default()
                },
                1,
                0,
            )
            .unwrap()[0];
        assert!(hit.snippet.contains("Müllabfuhr"), "{}", hit.snippet);
    }

    #[test]
    fn a_library_of_the_first_version_is_upgraded() {
        let d = TempDir::new();
        std::fs::create_dir_all(&d.0).unwrap();
        {
            let db = Connection::open(d.0.join("library.db")).unwrap();
            db.execute_batch(SCHEMA).unwrap();
            db.pragma_update(None, "user_version", 1).unwrap();
            db.execute("INSERT INTO uploads (name, mime, path, size, sha256, queued) VALUES ('a.pdf', 'x', 'p', 1, 's', 'q')", []).unwrap();
            for (id, path) in [(1, 4), (2, 5)] {
                db.execute(
                    "INSERT INTO docs (id, server, title) VALUES (?, ?, 'Old')",
                    params![id, json!({"storage_path": path, "page_count": 3, "custom_fields": [{"field": 1, "value": 2}]}).to_string()],
                )
                .unwrap();
            }
        }
        let s = Store::open(&d.0).unwrap();
        assert_eq!(s.uploads().unwrap()[0].about, About::default());
        let in_path = Filter {
            storage_path: Some(4),
            ..Default::default()
        };
        assert_eq!(s.list(&in_path, 9, 0).unwrap()[0].id, 1);
        let with_field = Filter {
            field: Some((1, "exact".into(), json!(2))),
            ..Default::default()
        };
        assert_eq!(s.count(&with_field).unwrap(), 2);
        drop(s);
        Store::open(&d.0).unwrap();
    }

    #[test]
    fn filters_combine() {
        let (_d, mut s) = filled();
        s.edit_tags(2, &[1, 2]).unwrap();
        s.edit_tags(3, &[]).unwrap();
        let n = |f: Filter| s.count(&f).unwrap();
        assert_eq!(
            n(Filter {
                tags: vec![1],
                ..Default::default()
            }),
            2
        );
        assert_eq!(
            n(Filter {
                tags: vec![1, 2],
                ..Default::default()
            }),
            1
        );
        assert_eq!(
            n(Filter {
                inbox: true,
                ..Default::default()
            }),
            2
        );
        assert_eq!(
            n(Filter {
                correspondent: Some(9),
                ..Default::default()
            }),
            0
        );
        assert_eq!(
            n(Filter {
                on_phone: true,
                ..Default::default()
            }),
            0
        );
        assert_eq!(s.entities("tags").unwrap()[0].count, 2);
        let days = |from: &str, to: &str| {
            n(Filter {
                from: from.into(),
                to: to.into(),
                ..Default::default()
            })
        };
        assert_eq!(
            (
                days("2024-03-15", ""),
                days("2024-03-16", ""),
                days("", "2024-03-15")
            ),
            (3, 0, 3)
        );
    }

    /// Each label with its number of documents, however many labels and documents there are.
    #[test]
    fn labels_are_counted_without_what_is_hidden() {
        let (_d, mut s) = filled();
        for i in 4..=300 {
            let mut v = server_doc(i, &format!("Vertrag {i}"));
            v["correspondent"] = json!((i % 2 == 0).then_some(1));
            v["storage_path"] = json!((i % 3 == 0).then_some(7));
            v["custom_fields"] = json!([{"field": 5, "value": i}, {"field": 5, "value": 0}]);
            v["tags"] = json!([2, 1]);
            put_doc(&s.db, &v).unwrap();
        }
        for (kind, id) in [
            ("storage_paths", 7),
            ("custom_fields", 5),
            ("storage_paths", 8),
        ] {
            put_entity(
                &s.db,
                kind,
                &json!({"id": id, "name": format!("{kind} {id}")}),
            )
            .unwrap();
        }
        let counts = |s: &Store, kind: &str| -> Vec<i64> {
            s.entities(kind).unwrap().iter().map(|e| e.count).collect()
        };
        assert_eq!(counts(&s, "tags"), [300, 297]);
        assert_eq!(counts(&s, "correspondents"), [3 + 149]);
        assert_eq!(counts(&s, "storage_paths"), [99, 0]);
        assert_eq!(counts(&s, "custom_fields"), [297], "each document once");
        // hidden until the server confirms it, and with a change that was not sent yet
        s.delete_doc(6).unwrap();
        s.edit_fields(12, json!({"storage_path": 8}).as_object().unwrap().clone())
            .unwrap();
        assert_eq!(counts(&s, "tags"), [299, 296]);
        assert_eq!(counts(&s, "correspondents"), [151]);
        assert_eq!(counts(&s, "storage_paths"), [97, 1]);
        assert_eq!(counts(&s, "custom_fields"), [296]);
        // tags are the same, asked for one by one or all at once
        let all = s.list(&Filter::default(), 1000, 0).unwrap();
        assert_eq!(all.len(), 299);
        for d in all {
            assert_eq!(d.tags, s.doc_tags(d.id).unwrap());
        }
    }

    /// Reading the documents themselves takes many times as long, because their text is in between.
    #[test]
    fn lists_are_read_from_the_index() {
        let (_d, s) = filled();
        let plan = |f: &Filter| -> String {
            let mut binds = vec![];
            let w = s.where_sql(f, &mut binds);
            let order = s.order_sql(f);
            s.db.prepare(&format!(
                "EXPLAIN QUERY PLAN SELECT {DOC_COLS} FROM docs d WHERE {w} ORDER BY {order}"
            ))
            .unwrap()
            .query_map(rusqlite::params_from_iter(binds.iter()), |r| {
                r.get::<_, String>(3)
            })
            .unwrap()
            .map(|l| l.unwrap() + "\n")
            .collect()
        };
        for order in Order::ALL {
            for f in [
                Filter::default(),
                Filter {
                    tags: vec![1],
                    without: vec![2],
                    inbox: true,
                    ..Default::default()
                },
                Filter {
                    correspondent: Some(1),
                    document_type: Some(0),
                    storage_path: Some(3),
                    from: "2024-01-01".into(),
                    ..Default::default()
                },
            ] {
                let p = plan(&Filter { order, ..f });
                assert!(
                    p.contains(" d USING") && p.contains("INDEX docs_list"),
                    "{order:?}: {p}"
                );
            }
        }
        assert!(plan(&Filter::default()).contains("COVERING INDEX docs_list"));
        assert!(
            !plan(&Filter::default()).contains("TEMP B-TREE"),
            "in order already"
        );
    }

    #[test]
    fn whoever_changes_something_is_noticed() {
        let (d, mut s) = filled();
        let (mine, before) = (Store::open(&d.0).unwrap(), s.state().unwrap());
        assert_eq!(s.state().unwrap(), before);
        mine.set("a", "1").unwrap();
        let after = s.state().unwrap();
        assert_ne!(after, before);
        s.edit_tags(1, &[2]).unwrap();
        assert_ne!(s.state().unwrap(), after);
        let now = s.state().unwrap();
        drop(s.list(&Filter::default(), 9, 0).unwrap());
        assert_eq!(s.state().unwrap(), now, "reading changes nothing");
    }

    #[test]
    fn edits_show_at_once_and_survive_a_newer_server_state() {
        let (_d, mut s) = filled();
        s.edit_fields(1, json!({"title": "Mine"}).as_object().unwrap().clone())
            .unwrap();
        s.edit_fields(
            1,
            json!({"created": "2020-01-01"})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
        s.edit_tags(1, &[2]).unwrap();
        assert_eq!(s.edits(Some(1)).unwrap().len(), 2, "field edits are joined");
        // meanwhile the server got a third tag and another correspondent
        let mut v = server_doc(1, "Theirs");
        v["tags"] = json!([1, 3]);
        v["correspondent"] = Value::Null;
        put_doc(&s.db, &v).unwrap();
        let d = s.detail(1).unwrap().unwrap().doc;
        assert_eq!(
            (d.title.as_str(), d.created.as_str()),
            ("Mine", "2020-01-01")
        );
        assert_eq!(d.tags, [2, 3]);
        assert_eq!(d.correspondent, None);
        assert!(d.pending);
        assert_eq!(find(&s, "mine"), 1);
        assert_eq!(find(&s, "theirs"), 0);
        // refused: back to the server's state
        for e in s.edits(None).unwrap() {
            s.finish_edit(&e, None).unwrap();
        }
        let d = s.detail(1).unwrap().unwrap().doc;
        assert_eq!((d.title.as_str(), d.pending), ("Theirs", false));
    }

    #[test]
    fn an_edit_on_its_way_is_not_changed() {
        let (_d, mut s) = filled();
        s.edit_tags(1, &[1, 2]).unwrap();
        s.edit_tried(s.edits(None).unwrap()[0].id).unwrap();
        s.edit_tags(1, &[1]).unwrap();
        let e = s.edits(None).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].body, json!({"add": [2], "remove": []}));
        assert_eq!(e[1].body, json!({"add": [], "remove": [2]}));
        assert_eq!(s.detail(1).unwrap().unwrap().doc.tags, [1]);
    }

    #[test]
    fn deleting_hides_until_confirmed() {
        let (_d, mut s) = filled();
        s.delete_doc(2).unwrap();
        assert_eq!(s.counts().unwrap().docs, 2);
        assert_eq!(find(&s, "rechnung"), 2);
        assert!(s.detail(2).unwrap().is_none());
    }

    #[test]
    fn a_deletion_can_be_taken_back_until_it_is_sent() {
        let (_d, mut s) = filled();
        s.delete_doc(1).unwrap();
        s.delete_doc(2).unwrap();
        let waiting = s.edits(Some(1)).unwrap().remove(0);
        assert!(s.edit_tried(s.edits(Some(2)).unwrap()[0].id).unwrap());
        assert_eq!(s.undelete(&[1, 2]).unwrap(), [2], "too late for this one");
        assert!(s.detail(1).unwrap().is_some() && s.detail(2).unwrap().is_none());
        // whoever has read it already and is about to send it learns of it
        assert!(!s.edit_tried(waiting.id).unwrap());
    }

    #[test]
    fn renaming_a_correspondent_updates_the_search() {
        let (_d, s) = filled();
        put_entities(
            &s.db,
            "correspondents",
            &[json!({"id": 1, "name": "Wasserwerk"})],
        )
        .unwrap();
        assert_eq!(find(&s, "stadtwerke"), 0);
        assert_eq!(find(&s, "wasserwerk"), 3);
    }

    #[test]
    fn queue_keeps_files_and_ignores_the_same_file_twice() {
        let (d, mut s) = filled();
        let a = s
            .enqueue(
                &mut &b"%PDF-1"[..],
                "a/b.pdf",
                "application/pdf",
                Some(" "),
                &[2],
            )
            .unwrap();
        let b = s
            .enqueue(&mut &b"%PDF-1"[..], "b.pdf", "application/pdf", None, &[])
            .unwrap();
        assert_eq!(a, b);
        assert!(
            s.enqueue(&mut &b""[..], "empty.pdf", "application/pdf", None, &[])
                .is_err()
        );
        assert_eq!(std::fs::read_dir(d.0.join("uploads")).unwrap().count(), 1);
        std::fs::write(d.0.join("uploads/leftover.part"), b"x").unwrap();
        s.sweep().unwrap();
        // a new process sees the same queue
        let s2 = Store::open(&d.0).unwrap();
        let u = &s2.uploads().unwrap()[0];
        assert_eq!(
            (u.name.as_str(), u.title.clone(), u.about.tags.clone()),
            ("a-b.pdf", None, vec![2])
        );
        assert_eq!(std::fs::read(&u.path).unwrap(), b"%PDF-1");
        assert_eq!(std::fs::read_dir(d.0.join("uploads")).unwrap().count(), 1);
    }

    #[test]
    fn pauses_grow_and_the_user_can_skip_them() {
        let (_d, mut s) = filled();
        let id = s
            .enqueue(&mut &b"x"[..], "x.pdf", "application/pdf", None, &[])
            .unwrap();
        let mut last = 0;
        for _ in 0..12 {
            s.upload_sending(id).unwrap();
            s.upload_retry(id, "no answer").unwrap();
            let p = s.upload(id).unwrap().unwrap().next_try - util::unix_now();
            assert!(p >= last - 1 && p <= 3600, "{p}");
            last = p;
        }
        s.upload_again(id).unwrap();
        assert_eq!(s.upload(id).unwrap().unwrap().next_try, 0);
    }

    #[test]
    fn signing_out_leaves_nothing() {
        let (d, mut s) = filled();
        s.set("token", "very-secret-token").unwrap();
        s.set("theme", "dark").unwrap();
        s.enqueue(&mut &b"x"[..], "x.pdf", "application/pdf", None, &[])
            .unwrap();
        std::fs::create_dir_all(s.root()).unwrap();
        std::fs::write(s.file_path(1, "view"), b"x").unwrap();
        s.erase().unwrap();
        assert_eq!(s.counts().unwrap(), Counts::default());
        assert_eq!(find(&s, "rechnung"), 0);
        assert_eq!(s.get("theme").as_deref(), Some("dark"));
        assert!(!d.0.join("uploads").exists() && !s.root().exists());
        for f in std::fs::read_dir(&d.0).unwrap().flatten() {
            let b = std::fs::read(f.path()).unwrap();
            assert!(
                !b.windows(17).any(|w| w == b"very-secret-token"),
                "{:?}",
                f.path()
            );
        }
        // and it is usable again
        put_doc(&s.db, &server_doc(1, "New")).unwrap();
        assert_eq!(find(&s, "new"), 1);
    }

    /// The screen, the sync and the job of the system open and close the library as they like.
    #[test]
    fn many_can_open_and_close_it_at_once() {
        let d = TempDir::new();
        Store::open(&d.0).unwrap();
        std::thread::scope(|t| {
            for n in 0..6 {
                let dir = &d.0;
                t.spawn(move || {
                    for i in 0..60 {
                        let s = Store::open(dir).unwrap_or_else(|e| panic!("open {n}/{i}: {e:?}"));
                        if n % 2 == 0 {
                            s.set(&format!("k{n}"), &i.to_string())
                                .unwrap_or_else(|e| panic!("write {n}/{i}: {e:?}"));
                        }
                        s.counts().unwrap_or_else(|e| panic!("read {n}/{i}: {e:?}"));
                    }
                });
            }
        });
    }

    /// Needs a small disk of its own, named by `FULL_DISK`; check.sh brings one.
    #[test]
    fn full_disk() {
        let Ok(dir) = std::env::var("FULL_DISK") else {
            return;
        };
        let dir = Path::new(&dir);
        let fill = || {
            let mut f =
                std::fs::File::create(dir.join(format!("fill{}", util::unix_now()))).unwrap();
            for n in [65536, 512, 1] {
                while std::io::Write::write_all(&mut f, &vec![1; n]).is_ok() {}
            }
        };
        Store::open(dir).unwrap().set("a", "1").unwrap();
        std::fs::write(dir.join(RESERVE), vec![1; RESERVE_SIZE]).unwrap();
        fill();
        let s = Store::open(dir).expect("readable without any space");
        assert_eq!(s.get("a").as_deref(), Some("1"));
        s.set("a", "2").expect("small edits still fit");
        drop(s);
        assert!(!dir.join(RESERVE).exists());
        // and when even that is used up, it says what is wrong
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fill();
        let e = Store::open(dir).err().expect("no space at all");
        assert!(util::say(&e).contains("storage is full"), "{e:?}");
    }
}
