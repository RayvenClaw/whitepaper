//! Following the server and delivering what waits on the phone.
//!
//! One sync at a time: edits, uploads, the library, running tasks, files. Whatever stops it (no
//! connection, Android ending the job, a dead battery), the next one goes on from what is stored.
use crate::{
    api::{Client, Fetched, Knock, Net, NetError, NewDocument, normalize},
    door::{self, Door, PhoneKey},
    gate,
    store::{self, Edit, KINDS, Store, Upload},
    util,
};
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// Everything about a document except its text.
const FIELDS: &str = "id,title,correspondent,document_type,storage_path,tags,created,modified,added,archive_serial_number,original_file_name,archived_file_name,owner,user_can_change,notes,custom_fields,page_count,mime_type,versions";
const PAGE: usize = 1000;
/// Automatic downloads stop while less than this is free.
pub const MIN_FREE: u64 = 500_000_000;
/// A sync removes at most this many documents without asking, unless they are less than a fifth of all.
const REMOVE_WITHOUT_ASKING: usize = 10;
/// How often `follow` looks, every two seconds.
const FOLLOW: usize = 300;
const AT_HOME: &str = "This is possible only where the server's own address can be reached, at home or over the VPN. The public port for phones does not serve it, so that nobody can do it with a stolen phone from elsewhere.";

fn find(c: &Client, query: &[(String, String)]) -> Net<Vec<i64>> {
    let mut out = vec![];
    for page in 1.. {
        let mut q: Vec<(&str, String)> =
            query.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        q.extend([
            ("fields", "id".into()),
            ("page", page.to_string()),
            ("page_size", PAGE.to_string()),
        ]);
        let v = match c.get("/api/documents/", &q) {
            Ok(v) => v,
            Err(NetError::Refused(404, _)) if page > 1 => break,
            Err(e) => return Err(e),
        };
        let list = v["results"].as_array().cloned().unwrap_or_default();
        out.extend(list.iter().filter_map(|d| d["id"].as_i64()));
        if v["next"].is_null() || list.is_empty() {
            break;
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub running: bool,
    /// What is being done, for the user. Empty when nothing is.
    pub what: String,
    pub done: usize,
    pub total: usize,
    /// Upload being sent and its share of bytes, 0 to 1.
    pub upload: Option<(i64, f32)>,
}

/// How the last sync ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    /// Not signed in to any server.
    NoServer,
    Failed(NetError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Connection {
    /// Unmetered: Wi-Fi and the like.
    pub free: bool,
}

/// What the user confirmed about a server when an earlier attempt to sign in asked for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trust {
    /// The fingerprint of a certificate the phone does not know.
    pub certificate: Option<String>,
    /// The fingerprint of the server's key, where nothing else vouches for it.
    pub key: Option<String>,
    /// To send the password without any encryption.
    pub plain: bool,
}

type Listener = Box<dyn Fn(&Progress) + Send + Sync>;

pub struct Engine {
    pub dir: PathBuf,
    cancel: Arc<AtomicBool>,
    /// Held during a sync.
    running: Mutex<()>,
    /// Asked for while one was running: it goes round once more.
    again: AtomicBool,
    /// So many want to have the library to themselves: no sync begins until they are done.
    alone: AtomicUsize,
    progress: Arc<Mutex<Progress>>,
    listener: Arc<Listener>,
    /// Files being downloaded, so that opening a document and a sync never write the same one.
    busy: Mutex<BTreeSet<(i64, String)>>,
    freed: Condvar,
    /// Ends the downloads of documents being opened; a new one for each library.
    opening: Mutex<Arc<AtomicBool>>,
    /// How long to wait for the server to process an upload within a sync.
    pub task_wait: Duration,
    /// This phone's own key, for servers that know what to do with it.
    pub key: Option<Arc<dyn PhoneKey>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // a panic elsewhere must not make the queue unusable
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Busy<'a>(&'a Engine, (i64, String));
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        lock(&self.0.busy).remove(&self.1);
        self.0.freed.notify_all();
    }
}

impl Engine {
    pub fn new(dir: &Path, listener: Listener) -> Engine {
        Engine {
            dir: dir.to_path_buf(),
            cancel: Default::default(),
            running: Mutex::new(()),
            again: AtomicBool::new(false),
            alone: AtomicUsize::new(0),
            progress: Default::default(),
            listener: Arc::new(listener),
            busy: Default::default(),
            freed: Condvar::new(),
            opening: Default::default(),
            task_wait: Duration::from_secs(60),
            key: None,
        }
    }

    pub fn store(&self) -> anyhow::Result<Store> {
        Store::open(&self.dir)
    }

    pub fn progress(&self) -> Progress {
        lock(&self.progress).clone()
    }

    fn report(&self, f: impl FnOnce(&mut Progress)) {
        let p = {
            let mut p = lock(&self.progress);
            f(&mut p);
            p.clone()
        };
        (self.listener)(&p);
    }

    /// End the running sync soon; everything it did stays.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn check_cancel(&self) -> Net<()> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(NetError::Cancelled)
        } else {
            Ok(())
        }
    }

    // ---- account ----

    /// Sign in. Where the server can do it, over mutual TLS from the first word on.
    pub fn sign_in(
        &self,
        address: &str,
        user: &str,
        password: &str,
        code: Option<&str>,
        trust: &Trust,
    ) -> Net<()> {
        let base = normalize(address).map_err(|e| NetError::Refused(0, e))?;
        let s = self.store()?;
        let headers = s.json::<Vec<(String, String)>>("headers");
        let pin = trust.certificate.clone();
        let mut c = Client::new(&base, None, pin.clone(), &self.dir)?.with_headers(&headers)?;
        c.locate()?;
        let base = c.base.clone();
        let encrypted = base.starts_with("https://");
        // a phone that cannot make a key can still be used where it needs none
        let mine = self
            .key
            .as_ref()
            .and_then(|k| Some((k.public().ok()?, k.name())));
        let mut note = None;
        if let (Some(k), Some(_)) = (&self.key, &mine) {
            let inside = Client::inside(&base, None, None, k.clone(), pin, &headers, &self.dir)?;
            match inside.knock()? {
                Knock::Key(shown) => {
                    // the key this phone knew already, if it is the same server
                    let known = s
                        .get("door_key")
                        .filter(|_| s.get("server").as_deref() == Some(base.as_str()));
                    if !encrypted
                        && trust.key.as_ref() != Some(&shown)
                        && known.as_ref() != Some(&shown)
                    {
                        return Err(NetError::Key(shown));
                    }
                    c = inside;
                }
                // it could, but something is in the way
                Knock::No(426) => note = Some(gate::PROXY_DROPS_IT.to_string()),
                Knock::No(s) if s >= 500 || s == 400 => {
                    note = Some(format!(
                        "The server answered with an error ({s}) when this phone asked for a protected connection; maybe a reverse proxy does not allow “Upgrade” requests, as for WebSockets."
                    ));
                }
                // paperless-ngx, or a whitepaper that does not know this yet
                Knock::No(_) => {}
            }
        }
        if !c.with_keys() && !encrypted && !trust.plain {
            return Err(NetError::Unencrypted);
        }
        let (token, door) = c.sign_in(
            user.trim(),
            password,
            code,
            mine.as_ref().map(|(k, n)| (k.as_slice(), n.as_str())),
        )?;
        // it proved to have one, so this is the one that counts, whatever it says
        if let (Some(d), Some(shown)) = (&door, c.shown())
            && d.key != shown
        {
            return Err(NetError::WrongServer);
        }
        // All or nothing: a token must never meet the address or key of another sign-in.
        // The address to sign in stays; with a port for paired phones, everything else goes through that one.
        let pairing = match (&door, &mine) {
            (
                Some(Door {
                    address: Some(_),
                    key,
                }),
                Some((k, _)),
            ) => Some(door::pairing(key, &door::fingerprint(k), &token)),
            _ => None,
        };
        let (code, answer) = pairing.map(|p| (p.code, p.answer)).unzip();
        let (door, door_key) = door.map(|d| (d.address, d.key)).unzip();
        let door = door.flatten();
        let mut s = s;
        let tx = s.tx()?;
        for (k, v) in [
            ("server", Some(base.as_str())),
            ("user", Some(user.trim())),
            ("token", Some(token.as_str())),
            ("pin", trust.certificate.as_deref()),
            ("door", door.as_deref()),
            ("door_key", door_key.as_deref()),
            ("door_code", code.as_deref()),
            ("door_answer", answer.as_deref()),
            ("door_note", note.as_deref()),
            ("signed_out", None),
        ] {
            match v {
                Some(v) => store::set_meta(&tx, k, v)?,
                None => {
                    tx.execute("DELETE FROM meta WHERE key = ?", [k])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The code to type into the server's console, while the pairing waits for that.
    pub fn pairing_code(&self) -> Option<String> {
        self.store().ok()?.get("door_code")
    }

    /// Finish the pairing with the number the console answered; false if it is not that.
    pub fn finish_pairing(&self, answer: &str) -> anyhow::Result<bool> {
        let mut s = self.store()?;
        let digits: String = answer.chars().filter(char::is_ascii_digit).collect();
        if s.get("door_answer").is_none_or(|a| a != digits) {
            return Ok(false);
        }
        let tx = s.tx()?;
        tx.execute(
            "DELETE FROM meta WHERE key IN ('door_code', 'door_answer')",
            [],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Whether signing in as this user there would replace what is on the phone by another library.
    pub fn is_other_library(&self, address: &str, user: &str) -> anyhow::Result<bool> {
        let s = self.store()?;
        // no server yet: a restored backup, which may well belong to this one
        if s.counts()?.docs == 0 || s.get("server").is_none() {
            return Ok(false);
        }
        let host = |a: &str| {
            normalize(a)
                .ok()
                .map(|a| a.split("://").nth(1).unwrap_or("").to_string())
        };
        Ok(s.get("server").and_then(|x| host(&x)) != host(address)
            || s.get("user").as_deref() != Some(user.trim()))
    }

    /// Forget the account and everything of it on the phone.
    pub fn sign_out(&self) -> anyhow::Result<()> {
        self.replace_library(|| self.store()?.erase())?;
        // it is the phone's one key: another server on this phone may still know it
        if let Some(k) = &self.key
            && !crate::places::any_paired(&crate::places::base(&self.dir))
        {
            k.forget();
        }
        Ok(())
    }

    /// Run `f`, which exchanges or erases the library, while nothing is written into it.
    pub fn replace_library<T>(&self, f: impl FnOnce() -> T) -> T {
        self.exclusive(|| {
            std::mem::take(&mut *lock(&self.opening)).store(true, Ordering::Relaxed);
            let mut b = lock(&self.busy);
            while !b.is_empty() {
                b = self.freed.wait(b).unwrap_or_else(|e| e.into_inner());
            }
            // held on to, so that no download starts meanwhile
            f()
        })
    }

    fn client(&self, s: &Store) -> Net<Option<Client>> {
        let (Some(base), Some(token)) = (s.get("server"), s.get("token")) else {
            return Ok(None);
        };
        // the keys are not known to be the right ones yet: nothing is sent to anyone
        if s.get("door_code").is_some() {
            return Ok(None);
        }
        let headers = s.json::<Vec<(String, String)>>("headers");
        let pin = s.get("pin");
        // signed in with this phone's key: only ever that way, whatever happens
        let (door, server) = (s.get("door"), s.get("door_key"));
        if door.is_some() || server.is_some() {
            let key = self.key.clone().ok_or_else(|| {
                NetError::SignIn("This phone's key is gone. Sign in again.".into())
            })?;
            let server = server.unwrap_or_default();
            return match door {
                Some(address) => Client::paired(&address, server, token, key, &self.dir),
                None => Client::inside(
                    &base,
                    Some(server),
                    Some(token),
                    key,
                    pin,
                    &headers,
                    &self.dir,
                ),
            }
            .map(Some);
        }
        Client::new(&base, Some(token), pin, &self.dir)?
            .with_headers(&headers)
            .map(Some)
    }

    /// The server this phone is signed in to.
    pub fn connect(&self) -> Net<Client> {
        self.client(&self.store()?)?
            .ok_or_else(|| NetError::SignIn("Sign in to your server first.".into()))
    }

    /// Ask the server something that is not kept on the phone.
    pub fn ask<T>(&self, f: impl FnOnce(&Client) -> Net<T>) -> Net<T> {
        f(&self.connect()?)
    }

    /// Bring documents back that were moved to the trash a moment ago, wherever that has got to: still waiting here, on
    /// its way, or done. The next sync fetches those the phone has forgotten already.
    pub fn undelete(&self, docs: &[i64]) -> Net<()> {
        let mut s = self.store()?;
        let late = s.undelete(docs)?;
        // an empty list would mean everything in the trash
        if late.is_empty() {
            return Ok(());
        }
        let on_its_way = |s: &Store| -> Net<bool> {
            Ok((s.edits(None)?.iter()).any(|e| e.kind == "delete" && late.contains(&e.doc)))
        };
        // what is being sent just now is there in a moment, and cannot be brought back before
        for _ in 0..100 {
            if !self.progress().running || !on_its_way(&s)? {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let c = self.connect()?;
        let restore = |ids: &[i64]| {
            c.post(
                "/api/trash/",
                &json!({"documents": ids, "action": "restore"}),
            )
        };
        match restore(&late) {
            Ok(_) => {}
            // one of them is not in the trash, because its deletion never got there: the others are
            Err(NetError::Refused(400, _)) => {
                for id in &late {
                    match restore(&[*id]) {
                        Ok(_) | Err(NetError::Refused(400, _)) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            Err(e) => return Err(e),
        }
        // one that was tried in vain shall not be tried again
        for e in s.edits(None)? {
            if e.kind == "delete" && late.contains(&e.doc) {
                s.finish_edit(&e, None)?;
            }
        }
        Ok(())
    }

    /// The server at its ordinary address, for what the port for paired phones does not serve: accounts, settings,
    /// backups, sharing. A paired phone reaches that address at home or over the VPN only, with the same
    /// key and token as elsewhere. Nothing of it is ever asked for through the public port.
    pub fn home(&self) -> Net<Client> {
        let s = self.store()?;
        if s.get("door").is_none() {
            return self.connect();
        }
        let (Some(base), Some(server), Some(token), None) = (
            s.get("server"),
            s.get("door_key"),
            s.get("token"),
            s.get("door_code"),
        ) else {
            return Err(NetError::SignIn("Finish pairing this phone first.".into()));
        };
        let key = (self.key.clone())
            .ok_or_else(|| NetError::SignIn("This phone's key is gone. Sign in again.".into()))?;
        let headers = s.json::<Vec<(String, String)>>("headers");
        Client::inside(
            &base,
            Some(server),
            Some(token),
            key,
            s.get("pin"),
            &headers,
            &self.dir,
        )
    }

    /// Ask the server something at its ordinary address.
    pub fn ask_home<T>(&self, f: impl FnOnce(&Client) -> Net<T>) -> Net<T> {
        let paired = self.store()?.get("door").is_some();
        self.home().and_then(|c| f(&c)).map_err(|e| match e {
            NetError::Offline(_) | NetError::Gate(_) if paired => NetError::Offline(AT_HOME.into()),
            e => e,
        })
    }

    // ---- what the server does to a document ----

    /// Take over one document from the server now, with its text, and its files if they were here.
    pub fn pull_doc(&self, c: &Client, id: i64) -> Net<()> {
        let v = c.get(&format!("/api/documents/{id}/"), &[])?;
        let mut s = self.store()?;
        let tx = s.tx()?;
        store::put_doc(&tx, &v)?;
        tx.commit()?;
        for kind in ["thumb", "view", "original"] {
            if s.file(id, kind).is_some() {
                match self.fetch(&s, c, id, kind, &AtomicBool::new(false)) {
                    // comes with the next sync
                    Ok(()) | Err(NetError::Refused(..)) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    /// The server changes a file and reads its text again in the background: wait until it has, and take the
    /// document over. `before`: when it was last changed, as the phone knows it. False if nothing happened in time.
    pub fn follow(&self, id: i64, before: &str, stop: &AtomicBool) -> Net<bool> {
        let c = self.connect()?;
        for _ in 0..FOLLOW {
            for _ in 0..10 {
                if stop.load(Ordering::Relaxed) {
                    return Err(NetError::Cancelled);
                }
                std::thread::sleep(self.task_wait.min(Duration::from_millis(200)));
            }
            let v = match c.get(&format!("/api/documents/{id}/"), &[]) {
                Ok(v) => v,
                Err(e) if e.temporary() => continue,
                Err(e) => return Err(e),
            };
            if v["modified"].as_str().unwrap_or("") != before {
                self.pull_doc(&c, id)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The numbers of the documents the server finds, in its order.
    pub fn find(&self, query: &[(String, String)]) -> Net<Vec<i64>> {
        find(&self.connect()?, query)
    }

    /// Run `f` while no sync is running. One that is asked for meanwhile comes after it.
    pub fn exclusive<T>(&self, f: impl FnOnce() -> T) -> T {
        struct Alone<'a>(&'a AtomicUsize);
        impl Drop for Alone<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        self.alone.fetch_add(1, Ordering::SeqCst);
        let _alone = Alone(&self.alone);
        self.stop();
        let _g = lock(&self.running);
        self.cancel.store(false, Ordering::Relaxed);
        f()
    }

    // ---- sync ----

    /// Sync now. If one is running it goes round again, and this returns `None` at once; if somebody has the library to
    /// themselves, it waits.
    pub fn sync(&self, conn: Connection) -> Option<Outcome> {
        self.again.store(true, Ordering::SeqCst);
        let mut last = None;
        // the loop closes the gap between "nothing more to do" and letting go of the lock
        while self.again.load(Ordering::SeqCst) {
            if self.alone.load(Ordering::SeqCst) > 0 {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            let Ok(_g) = (match self.running.try_lock() {
                Err(std::sync::TryLockError::Poisoned(p)) => Ok(p.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => Err(()),
                Ok(g) => Ok(g),
            }) else {
                if self.alone.load(Ordering::SeqCst) > 0 {
                    continue;
                }
                return last;
            };
            self.cancel.store(false, Ordering::Relaxed);
            while self.again.swap(false, Ordering::SeqCst) {
                self.report(|p| {
                    *p = Progress {
                        running: true,
                        what: "Connecting".into(),
                        ..Default::default()
                    }
                });
                if let Ok(s) = self.store() {
                    s.keep_reserve();
                }
                let r = self.run(conn);
                let out = match r {
                    Ok(true) => Outcome::Done,
                    Ok(false) => Outcome::NoServer,
                    Err(e) => Outcome::Failed(e),
                };
                let _ = self.remember(&out);
                let failed = matches!(out, Outcome::Failed(_));
                last = Some(out);
                if failed && self.alone.load(Ordering::SeqCst) > 0 {
                    // it was stopped for somebody else: what was asked for since comes after them
                    break;
                }
                if failed {
                    self.again.store(false, Ordering::SeqCst);
                }
            }
            self.report(|p| *p = Progress::default());
        }
        last
    }

    fn remember(&self, o: &Outcome) -> anyhow::Result<()> {
        let s = self.store()?;
        s.log(&match o {
            Outcome::Done => "In sync".to_string(),
            Outcome::NoServer => "Not signed in".into(),
            Outcome::Failed(e) => e.to_string(),
        });
        match o {
            Outcome::Done => {
                s.set("synced", &util::now())?;
                s.unset("sync_error")?;
                s.unset("signed_out")?;
            }
            Outcome::Failed(NetError::Cancelled) | Outcome::NoServer => {}
            Outcome::Failed(e) => {
                s.set("sync_error", &e.to_string())?;
                if matches!(e, NetError::SignIn(_)) {
                    s.set("signed_out", "1")?;
                }
            }
        }
        Ok(())
    }

    fn run(&self, conn: Connection) -> Net<bool> {
        let mut s = self.store()?;
        let Some(c) = self.client(&s)? else {
            return Ok(false);
        };
        s.forget_old_uploads()?;
        // trouble with single things is told in the end; it is no reason to leave the rest undone
        let mut trouble = self.push_edits(&mut s, &c)?;
        self.push_uploads(&s, &c)?;
        self.pull(&mut s, &c)?;
        if self.wait_for_tasks(&s, &c)? {
            // the new documents
            self.pull(&mut s, &c)?;
        }
        if conn.free || s.flag("metered_files", false) {
            let t = self.fetch_files(&s, &c)?;
            trouble = trouble.or(t);
        }
        trouble.map_or(Ok(true), Err)
    }

    // ---- edits ----

    /// Returns what went wrong with single documents; their edits stay, in order, for the next time.
    fn push_edits(&self, s: &mut Store, c: &Client) -> Net<Option<NetError>> {
        let mut trouble = None;
        let mut later = BTreeSet::new();
        // read anew each time: the user may go on editing
        while let Some(e) = s.edits(None)?.into_iter().find(|e| !later.contains(&e.doc)) {
            self.check_cancel()?;
            self.report(|p| p.what = "Sending changes".into());
            let before = e.tried;
            if !s.edit_tried(e.id)? {
                continue;
            }
            match self.push_edit(c, &e, before) {
                Ok(doc) => {
                    if e.kind == "delete" {
                        s.remove_doc(e.doc)?;
                    } else {
                        s.finish_edit(&e, doc.as_ref())?;
                    }
                }
                Err(err @ NetError::Refused(..)) if err.temporary() => {
                    later.insert(e.doc);
                    trouble.get_or_insert(err);
                }
                Err(err)
                    if err.temporary()
                        || matches!(
                            err,
                            NetError::SignIn(_)
                                | NetError::Certificate(_)
                                | NetError::WrongServer
                                | NetError::Gate(_)
                                | NetError::Local(_)
                        ) =>
                {
                    return Err(err);
                }
                Err(err) => {
                    let title: String = s
                        .db
                        .query_row("SELECT title FROM docs WHERE id = ?", [e.doc], |r| r.get(0))
                        .unwrap_or_else(|_| format!("Document {}", e.doc));
                    s.finish_edit(&e, None)?;
                    let what = match e.kind.as_str() {
                        "delete" => "could not be deleted",
                        "note" => "did not get the note",
                        _ => "could not be changed",
                    };
                    s.notice(&format!("“{title}” {what} on the server: {err}"))?;
                }
            }
        }
        Ok(trouble)
    }

    /// Returns the document's new state on the server.
    fn push_edit(&self, c: &Client, e: &Edit, tried_before: bool) -> Net<Option<Value>> {
        let path = format!("/api/documents/{}/", e.doc);
        match e.kind.as_str() {
            "patch" => return c.patch(&path, &e.body).map(Some),
            "tags" => {
                c.post(
                    "/api/documents/bulk_edit/",
                    &json!({"documents": [e.doc], "method": "modify_tags", "parameters": {"add_tags": e.body["add"], "remove_tags": e.body["remove"]}}),
                )?;
            }
            "note" => {
                let notes = format!("/api/documents/{}/notes/", e.doc);
                // the answer to an earlier attempt may have been lost
                let there = tried_before
                    && c.get(&notes, &[])?
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|n| {
                            n["note"] == e.body["note"]
                                && n["created"].as_str().unwrap_or("").get(..10)
                                    >= e.created.get(..10)
                        });
                if !there {
                    c.post(&notes, &e.body)?;
                }
            }
            "delete" => {
                return match c.delete(&path) {
                    Ok(()) | Err(NetError::Refused(404, _)) => Ok(None),
                    Err(e) => Err(e),
                };
            }
            _ => return Ok(None),
        }
        c.get(&path, &[]).map(Some)
    }

    // ---- uploads ----

    fn push_uploads(&self, s: &Store, c: &Client) -> Net<()> {
        let mut seen = BTreeSet::new();
        loop {
            // `sending` here means the app was ended in the middle of it
            let next = s.uploads()?.into_iter().find(|u| {
                !seen.contains(&u.id)
                    && matches!(u.state.as_str(), "waiting" | "sending")
                    && u.next_try <= util::unix_now()
            });
            let Some(u) = next else { return Ok(()) };
            seen.insert(u.id);
            self.check_cancel()?;
            self.report(|p| p.what = format!("Uploading {}", u.name));
            let r = self.push_upload(s, c, &u);
            self.report(|p| p.upload = None);
            match r {
                Ok(()) => {}
                // stopped, not failed: at the next opportunity, without a pause
                Err(NetError::Cancelled) => {
                    s.db.execute(
                        "UPDATE uploads SET state = 'waiting' WHERE id = ? AND state = 'sending'",
                        [u.id],
                    )?;
                    return Err(NetError::Cancelled);
                }
                Err(
                    e @ (NetError::SignIn(_)
                    | NetError::Certificate(_)
                    | NetError::WrongServer
                    | NetError::Gate(_)),
                ) => {
                    s.db.execute(
                        "UPDATE uploads SET state = 'waiting', message = ? WHERE id = ? AND state = 'sending'",
                        params![e.to_string(), u.id],
                    )?;
                    return Err(e);
                }
                Err(e @ NetError::Offline(_)) => {
                    s.upload_retry(u.id, &e.to_string())?;
                    // the others would not get through either; with a connection there is no reason to pause
                    s.db.execute("UPDATE uploads SET next_try = 0 WHERE id = ?", [u.id])?;
                    return Err(e);
                }
                // the server has trouble with this one: go on with the others
                Err(e) if e.temporary() => s.upload_retry(u.id, &e.to_string())?,
                Err(e) => s.upload_failed(u.id, &e.to_string())?,
            }
        }
    }

    fn push_upload(&self, s: &Store, c: &Client, u: &Upload) -> Net<()> {
        if !u.path.is_file() {
            return Err(NetError::Local(
                "The file is no longer on this phone.".into(),
            ));
        }
        if let Some(id) = self.find_by_checksum(c, &u.sha256)? {
            let msg = (u.attempts == 0).then_some("Already in the library");
            s.upload_done(u, Some(id), msg)?;
            return Ok(());
        }
        if u.attempts > 0
            && let Some(task) = self.find_task(c, u)?
        {
            s.upload_processing(u.id, &task)?;
            return Ok(());
        }
        s.upload_sending(u.id)?;
        let (id, size) = (u.id, u.size.max(1));
        let (progress, listener) = (self.progress.clone(), self.listener.clone());
        let last = Mutex::new(0u64);
        let task = c.upload(
            &NewDocument {
                path: &u.path,
                name: &u.name,
                mime: &u.mime,
                title: u.title.as_deref(),
                about: &u.about,
                size: u.size,
            },
            self.cancel.clone(),
            Box::new(move |sent| {
                let mut l = lock(&last);
                // about every percent is enough for a progress bar
                if sent != size && sent < *l + size / 100 {
                    return;
                }
                *l = sent;
                let p = {
                    let mut p = lock(&progress);
                    p.upload = Some((id, sent as f32 / size as f32));
                    p.clone()
                };
                listener(&p);
            }),
        )?;
        s.upload_processing(u.id, &task)?;
        Ok(())
    }

    fn find_by_checksum(&self, c: &Client, sha: &str) -> Net<Option<i64>> {
        let v = c.get(
            "/api/documents/",
            &[
                ("checksum__iexact", sha.to_string()),
                ("fields", "id,versions".into()),
                ("page_size", "5".into()),
            ],
        );
        match v {
            // compared here too: a server that does not know the filter returns just any documents
            Ok(v) => Ok(v["results"].as_array().into_iter().flatten().find_map(|d| {
                (d["versions"][0]["checksum"].as_str() == Some(sha))
                    .then(|| d["id"].as_i64())
                    .flatten()
            })),
            // an account that may add but not view documents
            Err(NetError::Refused(403, _)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// A task from an earlier attempt whose answer never arrived.
    fn find_task(&self, c: &Client, u: &Upload) -> Net<Option<String>> {
        let v = match c.get("/api/tasks/", &[]) {
            Ok(v) => v,
            Err(NetError::Refused(..)) => return Ok(None),
            Err(e) => return Err(e),
        };
        // to the minute, a little earlier: the clocks of phone and server differ
        let since = u
            .first_sent
            .as_deref()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok());
        Ok(tasks(&v).iter().find_map(|t| {
            let created = t["date_created"]
                .as_str()
                .and_then(|x| x.parse::<jiff::Timestamp>().ok());
            let recent = match (since, created) {
                (Some(s), Some(c)) => c.as_second() >= s.as_second() - 120,
                _ => false,
            };
            let running = matches!(t["status"].as_str(), Some("PENDING" | "STARTED"));
            (recent && running && t["task_file_name"].as_str() == Some(&u.name))
                .then(|| t["task_id"].as_str().map(str::to_string))
                .flatten()
        }))
    }

    /// Ask what became of sent files, for a while. True if at least one became a document.
    fn wait_for_tasks(&self, s: &Store, c: &Client) -> Net<bool> {
        let start = Instant::now();
        let mut any = false;
        loop {
            let open: Vec<Upload> = s
                .uploads()?
                .into_iter()
                .filter(|u| u.state == "processing")
                .collect();
            if open.is_empty() {
                return Ok(any);
            }
            self.report(|p| p.what = "The server is reading the uploads".into());
            for u in &open {
                self.check_cancel()?;
                any |= self.check_task(s, c, u)?;
            }
            // new work goes first; the rest is asked for in the next round
            if start.elapsed() >= self.task_wait || self.again.load(Ordering::SeqCst) {
                return Ok(any);
            }
            for _ in 0..10 {
                self.check_cancel()?;
                std::thread::sleep(self.task_wait.min(Duration::from_millis(150)));
            }
        }
    }

    fn check_task(&self, s: &Store, c: &Client, u: &Upload) -> Net<bool> {
        let task = u.task.clone().unwrap_or_default();
        let v = match c.get("/api/tasks/", &[("task_id", task.clone())]) {
            Ok(v) => Some(v),
            Err(NetError::Refused(403 | 404, _)) => None,
            // asked again with the next sync
            Err(NetError::Refused(..)) => return Ok(false),
            Err(e) => return Err(e),
        };
        let found = v.as_ref().and_then(|v| {
            tasks(v)
                .into_iter()
                .find(|t| t["task_id"].as_str() == Some(&task))
        });
        let Some(t) = found else {
            // the account may not see tasks, or it was cleared away: the document itself tells
            if let Some(id) = self.find_by_checksum(c, &u.sha256)? {
                s.upload_done(u, Some(id), None)?;
                return Ok(true);
            }
            let old = u.queued_seconds() > 24 * 3600;
            if old {
                s.upload_failed(
                    u.id,
                    "The server took the file, but the document never appeared.",
                )?;
            }
            return Ok(false);
        };
        let id = |v: &Value| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|x| x.parse().ok()))
        };
        match t["status"].as_str() {
            Some("SUCCESS") => {
                s.upload_done(u, id(&t["related_document"]), None)?;
                Ok(true)
            }
            Some("FAILURE" | "REVOKED") => {
                let dup = id(&t["duplicate_documents"][0])
                    .or_else(|| t["duplicate_documents"][0]["id"].as_i64());
                if dup.is_some() {
                    s.upload_done(u, dup, Some("Already in the library"))?;
                    return Ok(true);
                }
                let why = t["result"]
                    .as_str()
                    .unwrap_or("The server could not read the file.");
                s.upload_failed(u.id, why)?;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    // ---- library ----

    fn pull(&self, s: &mut Store, c: &Client) -> Net<()> {
        self.report(|p| p.what = "Updating the library".into());
        for kind in KINDS {
            self.check_cancel()?;
            match c.get(&format!("/api/{kind}/"), &[("page_size", "100000".into())]) {
                Ok(v) => {
                    let list = v["results"].as_array().cloned().unwrap_or_default();
                    let tx = s.tx()?;
                    store::put_entities(&tx, kind, &list)?;
                    tx.commit().map_err(NetError::from)?;
                }
                // not allowed to see them: their names stay unknown, documents still work
                Err(NetError::Refused(403, _)) => {}
                Err(e) => return Err(e),
            }
        }
        self.pull_account(s, c)?;
        self.tell_backup(s, c)?;
        let listed = self.list_all(c)?;
        let local: HashMap<i64, (String, String)> =
            s.db.prepare("SELECT id, server, added FROM docs")?
                .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
                .collect::<Result<_, _>>()?;

        // gone, or replaced: the same number for a document that was added at another time
        let absent: Vec<i64> = local
            .keys()
            .copied()
            .filter(|i| !listed.contains_key(i))
            .collect();
        let mut gone = self.confirm_absent(c, &absent)?;
        gone.extend(listed.iter().filter_map(|(id, v)| {
            let (_, added) = local.get(id)?;
            (v["added"].as_str() != Some(added)).then_some(*id)
        }));
        if gone.len() > REMOVE_WITHOUT_ASKING
            && gone.len() * 5 > local.len()
            && !s.flag("follow_server", false)
        {
            // nothing is taken over: the phone may hold the only copy
            s.set("held", &format!("{} {}", gone.len(), local.len()))?;
            return Ok(());
        }
        s.unset("held")?;
        s.unset("follow_server")?;
        for id in gone {
            s.remove_doc(id)?;
        }

        let changed: Vec<&Value> = listed
            .values()
            .filter(|v| {
                local
                    .get(&v["id"].as_i64().unwrap_or(0))
                    .is_none_or(|(old, _)| *old != v.to_string())
            })
            .collect();
        for chunk in changed.chunks(200) {
            self.check_cancel()?;
            let tx = s.tx()?;
            for v in chunk {
                store::put_doc(&tx, v)?;
            }
            tx.commit()?;
        }
        self.pull_texts(s, c)
    }

    /// Whoever looks after the server learns that its last backup failed, once for each. Nobody looks at that page by chance.
    fn tell_backup(&self, s: &Store, c: &Client) -> Net<()> {
        let account = s.account();
        if account["user"]["is_superuser"] != true {
            return Ok(());
        }
        let run = match c.get("/api/backup/", &[]) {
            Ok(v) => v["last_run"].clone(),
            Err(NetError::Refused(..)) => return Ok(()),
            Err(e) => return Err(e),
        };
        let id = run["id"].to_string();
        let what = match run["status"].as_str() {
            Some("failed") => "failed",
            Some("partial") => "is not complete",
            _ => return Ok(()),
        };
        if s.get("told_backup").as_ref() != Some(&id) {
            let why = run["error"].as_str().unwrap_or("See Server backup.");
            s.notice(&format!("The server's last backup {what}: {why}"))?;
            s.set("told_backup", &id)?;
        }
        Ok(())
    }

    /// What the account may do and has chosen on the web page, and the documents of the saved views whose
    /// conditions only the server can apply. Without them everything else still works.
    fn pull_account(&self, s: &Store, c: &Client) -> Net<()> {
        match c.get("/api/ui_settings/", &[]) {
            Ok(v) => s.set("account", &v.to_string())?,
            // the port for paired phones does not tell, and some accounts may not know
            Err(NetError::Refused(..)) => {}
            Err(e) => return Err(e),
        }
        let mut found = HashMap::new();
        for (id, query) in s.views_for_the_server()? {
            self.check_cancel()?;
            match find(c, &query) {
                Ok(ids) => {
                    found.insert(id, ids);
                }
                Err(NetError::Refused(..)) => {}
                Err(e) => return Err(e),
            }
        }
        s.set_json("view_ids", &found)?;
        Ok(())
    }

    fn list_all(&self, c: &Client) -> Net<HashMap<i64, Value>> {
        let mut out = HashMap::new();
        for page in 1.. {
            self.check_cancel()?;
            let v = c.get(
                "/api/documents/",
                &[
                    ("page", page.to_string()),
                    ("page_size", PAGE.to_string()),
                    ("ordering", "id".into()),
                    ("fields", FIELDS.into()),
                ],
            );
            let v = match v {
                Ok(v) => v,
                // the last page vanished while paging
                Err(NetError::Refused(404, _)) if page > 1 => break,
                Err(e) => return Err(e),
            };
            let Some(list) = v["results"].as_array() else {
                return Err(NetError::Refused(
                    502,
                    "The server's document list is not readable.".into(),
                ));
            };
            for d in list {
                if let Some(id) = d["id"].as_i64() {
                    let mut d = d.clone();
                    // sent although not asked for by servers that do not know `fields`
                    if let Some(o) = d.as_object_mut() {
                        o.remove("content");
                    }
                    out.insert(id, d);
                }
            }
            let total = v["count"].as_u64().unwrap_or(0) as usize;
            self.report(|p| (p.done, p.total) = (out.len(), total));
            if v["next"].is_null() || list.is_empty() {
                break;
            }
        }
        Ok(out)
    }

    /// Of documents missing from the listing, those the server really does not have (any more).
    fn confirm_absent(&self, c: &Client, ids: &[i64]) -> Net<Vec<i64>> {
        let mut gone = vec![];
        for chunk in ids.chunks(100) {
            self.check_cancel()?;
            let there = self.by_ids(c, chunk, "id")?;
            gone.extend(
                chunk
                    .iter()
                    .filter(|i| !there.iter().any(|d| d["id"].as_i64() == Some(**i))),
            );
        }
        Ok(gone)
    }

    fn by_ids(&self, c: &Client, ids: &[i64], fields: &str) -> Net<Vec<Value>> {
        let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let v = c.get(
            "/api/documents/",
            &[
                ("id__in", list),
                ("fields", fields.into()),
                ("page_size", ids.len().to_string()),
            ],
        )?;
        v["results"].as_array().cloned().ok_or_else(|| {
            NetError::Refused(502, "The server's document list is not readable.".into())
        })
    }

    fn pull_texts(&self, s: &mut Store, c: &Client) -> Net<()> {
        let ids: Vec<i64> = s
            .db
            .prepare("SELECT id FROM docs WHERE content_rev IS NOT modified ORDER BY created DESC")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        self.report(|p| (p.done, p.total) = (0, ids.len()));
        for chunk in ids.chunks(50) {
            self.check_cancel()?;
            let docs = self.by_ids(c, chunk, "id,content,modified")?;
            let tx = s.tx()?;
            for d in &docs {
                let Some(id) = d["id"].as_i64() else { continue };
                store::put_content(
                    &tx,
                    id,
                    d["content"].as_str().unwrap_or(""),
                    d["modified"].as_str().unwrap_or(""),
                )?;
                store::refresh(&tx, id)?;
            }
            tx.commit()?;
            self.report(|p| p.done += chunk.len());
        }
        Ok(())
    }

    // ---- files ----

    fn fetch_files(&self, s: &Store, c: &Client) -> Net<Option<NetError>> {
        let mut trouble = None;
        let mut in_a_row = 0;
        let wanted = s.wanted_files(s.get("keep").as_deref() != Some("opened"))?;
        if wanted.is_empty() {
            s.unset("storage_full")?;
            return Ok(trouble);
        }
        self.report(|p| {
            p.what = "Downloading files".into();
            (p.done, p.total) = (0, wanted.len());
        });
        for (i, (id, kind)) in wanted.iter().enumerate() {
            self.check_cancel()?;
            // new uploads and edits do not wait for a long download
            if self.again.load(Ordering::SeqCst) {
                return Ok(trouble);
            }
            if i % 20 == 0 && util::free_space(&self.dir)? < MIN_FREE {
                s.set("storage_full", "1")?;
                return Ok(trouble);
            }
            match self.fetch(s, c, *id, kind, &self.cancel) {
                Ok(()) => in_a_row = 0,
                // this one is not available (e.g. no thumbnail): not a reason to stop
                Err(NetError::Refused(code, _)) if code < 500 => {}
                // the server fails for this one; if it does for several in a row, it is the server
                Err(e @ NetError::Refused(..)) => {
                    in_a_row += 1;
                    if in_a_row >= 3 {
                        return Err(e);
                    }
                    trouble.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
            self.report(|p| p.done += 1);
        }
        s.unset("storage_full")?;
        Ok(trouble)
    }

    fn fetch(&self, s: &Store, c: &Client, id: i64, kind: &str, cancel: &AtomicBool) -> Net<()> {
        let key = (id, kind.to_string());
        let mut b = lock(&self.busy);
        while b.contains(&key) {
            b = self.freed.wait(b).unwrap_or_else(|e| e.into_inner());
        }
        // while waiting for the lock the library may have been exchanged
        if cancel.load(Ordering::Relaxed) {
            return Err(NetError::Cancelled);
        }
        b.insert(key.clone());
        drop(b);
        let _busy = Busy(self, key);
        let rev: Option<String> =
            s.db.query_row("SELECT modified FROM docs WHERE id = ?", [id], |r| r.get(0))
                .ok();
        let Some(rev) = rev else { return Ok(()) };
        let state = s.file_state(id, kind)?;
        if state.as_ref().is_some_and(|(_, r)| *r == rev) && s.file(id, kind).is_some() {
            // fetched by someone else while waiting
            return Ok(());
        }
        let path = match kind {
            "thumb" => format!("/api/documents/{id}/thumb/"),
            "original" => format!("/api/documents/{id}/download/?original=true"),
            _ => format!("/api/documents/{id}/preview/"),
        };
        let dest = s.file_path(id, kind);
        let etag = state.and_then(|(e, _)| e);
        let have = etag.as_deref().filter(|_| dest.is_file());
        match c.download(&path, &dest, have, cancel)? {
            Fetched::Unchanged => {
                let size = std::fs::metadata(&dest)?.len();
                s.put_file(id, kind, etag.as_deref(), size, &rev)?;
            }
            Fetched::New { etag, size } => s.put_file(id, kind, etag.as_deref(), size, &rev)?,
        }
        Ok(())
    }

    /// The file to show for a document: the one on the phone, or fetched now over any connection.
    pub fn open(&self, id: i64) -> Net<PathBuf> {
        let s = self.store()?;
        if let Some(p) = s.file(id, "view") {
            s.mark_opened(id)?;
            return Ok(p);
        }
        let c = self
            .client(&s)?
            .ok_or_else(|| NetError::Offline("This file is not on this phone.".into()))?;
        // not stopped with a sync: someone is looking at the screen
        let cancel = lock(&self.opening).clone();
        self.fetch(&s, &c, id, "view", &cancel)?;
        s.mark_opened(id)?;
        s.file(id, "view")
            .ok_or_else(|| NetError::Refused(404, "The server does not have this file.".into()))
    }

    /// Make a new tag, correspondent or document type; `kind` as in the API. Needs the server, which
    /// gives it its number.
    pub fn create(&self, kind: &str, name: &str) -> Net<i64> {
        let mut s = self.store()?;
        let c = self
            .client(&s)?
            .ok_or_else(|| NetError::Offline("Not connected to a server.".into()))?;
        let v = c.post(&format!("/api/{kind}/"), &json!({"name": name.trim()}))?;
        let id = v["id"]
            .as_i64()
            .ok_or_else(|| NetError::Refused(502, "The server did not create it.".into()))?;
        let tx = s.tx()?;
        store::put_entity(&tx, kind, &v)?;
        tx.commit()?;
        Ok(id)
    }

    /// `Some((gone, all))` while the library is not updated because the server lost most of it.
    pub fn held(s: &Store) -> Option<(usize, usize)> {
        let v = s.get("held")?;
        let (a, b) = v.split_once(' ')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    }
}

/// The task list of API versions below 10 is an array, later ones wrap it.
fn tasks(v: &Value) -> Vec<Value> {
    v.as_array()
        .or_else(|| v["results"].as_array())
        .cloned()
        .unwrap_or_default()
}

impl Upload {
    fn queued_seconds(&self) -> i64 {
        self.first_sent
            .as_deref()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            .map_or(0, |t| util::unix_now() - t.as_second())
    }
}
