//! What the screens know of the library, and how they come to know it.
//!
//! The screen's thread never opens the library: a sync may be writing there for a second, and the screen would stand
//! still for as long. One thread reads for the screens, which it can do at any time, and another one writes what they
//! change, which may have to wait.
use super::*;
use whitepaper_mobile_core::{
    DeserializeOwned, Serialize,
    store::{Counts, Doc, KINDS, Upload},
};

thread_local! {
    /// On each of the two threads: opening it for each question would take longer than most answers do.
    static READER: RefCell<Option<Reader>> = const { RefCell::new(None) };
}

/// The settings as the screens know them.
#[derive(Default)]
pub(super) struct Kept {
    now: RefCell<HashMap<String, String>>,
    /// Changed here, on their way to the library: what comes from there meanwhile is older.
    ahead: RefCell<HashMap<String, usize>>,
}

impl Kept {
    fn learn(&self, all: &HashMap<String, String>) {
        let (mut now, ahead) = (self.now.borrow_mut(), self.ahead.borrow());
        now.retain(|k, _| all.contains_key(k) || ahead.contains_key(k));
        for (k, v) in all {
            if !ahead.contains_key(k) && now.get(k) != Some(v) {
                now.insert(k.clone(), v.clone());
            }
        }
    }
    fn arrived(&self, key: &str) {
        let mut ahead = self.ahead.borrow_mut();
        if let Some(n) = ahead.get_mut(key) {
            *n -= 1;
            if *n == 0 {
                ahead.remove(key);
            }
        }
    }
}

/// Everything the main screens show, apart from the list of documents and how many each view has.
#[derive(Default, PartialEq)]
pub(super) struct Rest {
    /// What is said of a moment depends on it: "today, 17:32".
    day: String,
    settings: HashMap<String, String>,
    names: Arc<Names>,
    /// Tags, custom fields, views and so on, as the server describes them.
    raw: HashMap<&'static str, Arc<Vec<(i64, Value)>>>,
    views: Vec<SavedView>,
    inbox: Arc<Vec<Doc>>,
    root: PathBuf,
    counts: Counts,
    uploads: Vec<Upload>,
    held: Option<(usize, usize)>,
    notices: Vec<(i64, String)>,
    deadlines: Vec<(i64, String, String)>,
    recent: Arc<Vec<Doc>>,
}

/// A view and its number of documents, if the phone can tell.
type Counted = Vec<(SavedView, Option<i64>)>;

pub(super) struct Snapshot {
    filter: Filter,
    /// `None`: not read yet.
    docs: Option<Arc<Vec<Doc>>>,
    rest: Arc<Rest>,
    /// Something in the library changed since the last one.
    news: bool,
}

/// What the first page needs to know of the library.
pub(super) struct Look {
    all: Snapshot,
    views: Counted,
}
impl Look {
    pub fn has_documents(&self) -> bool {
        self.all.rest.counts.docs > 0
    }
}

/// The one there was if it is the same, so that the screens see at a glance that there is nothing to do.
fn same<T: PartialEq>(before: &Arc<T>, now: T) -> Arc<T> {
    if **before == now {
        before.clone()
    } else {
        Arc::new(now)
    }
}

impl Rest {
    fn read(s: &Store, before: &Rest) -> Result<Rest> {
        let number = |k: &str, d: i32| s.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
        let length = number("home-length", 5) as usize;
        let mut lists = vec![];
        for k in ["tags", "correspondents", "document_types", "storage_paths"] {
            lists.push((k, s.entities(k)?));
        }
        let mut raw = HashMap::new();
        for k in KINDS {
            raw.insert(k, Arc::new(s.raw_entities(k)?));
        }
        // those just missed are the most urgent
        let since = util::add_days(&util::today(), -number("deadline-missed", 14));
        let mut deadlines = s.deadlines(&since)?;
        deadlines.truncate(length);
        let inbox = Filter {
            inbox: true,
            ..Default::default()
        };
        Ok(Rest {
            day: util::today(),
            settings: s.all()?,
            names: same(&before.names, Names::new(lists)),
            raw,
            views: s.views()?,
            inbox: same(&before.inbox, s.list(&inbox, ALL, 0)?),
            root: s.root(),
            counts: s.counts()?,
            uploads: s.uploads()?,
            held: Engine::held(s),
            notices: s.notices()?,
            deadlines,
            recent: same(&before.recent, s.recent(length)?),
        })
    }
}

const ALL: usize = 1_000_000;

pub(super) struct Reader {
    pub s: Store,
    /// What the library was like, and the day, when it was read last.
    state: Option<((i64, i64), String)>,
    docs: Option<(Filter, Arc<Vec<Doc>>)>,
    rest: Arc<Rest>,
}

impl Reader {
    /// `docs`: whether the list of documents is needed at all.
    fn read(&mut self, f: &Filter, docs: bool) -> Result<Snapshot> {
        let state = (self.s.state()?, util::today());
        let news = self.state.as_ref() != Some(&state);
        if news {
            let rest = Rest::read(&self.s, &self.rest)?;
            self.rest = same(&self.rest, rest);
        }
        let known = self.docs.as_ref().is_some_and(|d| d.0 == *f);
        if docs && (news || !known) {
            let l = self.s.list(f, ALL, 0)?;
            let l = match &self.docs {
                Some((_, before)) => same(before, l),
                None => Arc::new(l),
            };
            self.docs = Some((f.clone(), l));
        } else if news {
            // of an earlier state, and nobody would notice
            self.docs = None;
        }
        self.state = Some(state);
        Ok(Snapshot {
            filter: f.clone(),
            docs: self
                .docs
                .as_ref()
                .filter(|d| d.0 == *f)
                .map(|d| d.1.clone()),
            rest: self.rest.clone(),
            news,
        })
    }

    fn count_views(&mut self) -> Result<Counted> {
        (self.s.views()?.into_iter())
            .map(|v| {
                let f = Filter {
                    view: Some(v.id),
                    ..Default::default()
                };
                let n = if v.usable {
                    Some(self.s.count(&f)?)
                } else {
                    None
                };
                Ok((v, n))
            })
            .collect()
    }
}

/// Run `f` with the connection of this thread, which is made when it is needed first.
fn with_reader<T>(e: &Engine, f: impl FnOnce(&mut Reader) -> Result<T>) -> Result<T> {
    READER.with_borrow_mut(|r| {
        let reader = match r {
            Some(r) => r,
            None => r.insert(Reader {
                s: e.store()?,
                state: None,
                docs: None,
                rest: Default::default(),
            }),
        };
        let res = f(reader);
        // perhaps it was the connection's fault, e.g. because the phone was full: the next one starts anew
        if res.is_err() {
            *r = None;
        }
        res
    })
}

impl Ctl {
    /// Look something up in the library; `done` gets the answer. What was just changed with `with_store` is there once
    /// that is done.
    pub(super) fn ask_store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> Result<T> + Send + 'static,
        done: impl FnOnce(&Rc<Ctl>, Result<T>) + 'static,
    ) {
        let e = self.engine.clone();
        self.db.run(move || with_reader(&e, |r| work(&r.s)), done);
    }
    /// Change something in the library, one after the other; `done` gets the result.
    pub(super) fn with_store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
        done: impl FnOnce(&Rc<Ctl>, Result<T>) + 'static,
    ) {
        let e = self.engine.clone();
        self.ink
            .run(move || with_reader(&e, |r| work(&mut r.s)), done);
    }

    // ---- settings ----

    pub(super) fn get(&self, key: &str) -> Option<String> {
        self.kept.now.borrow().get(key).cloned()
    }
    pub(super) fn flag(&self, key: &str, default: bool) -> bool {
        (self.kept.now.borrow().get(key)).map_or(default, |v| v == "1")
    }
    pub(super) fn number(&self, key: &str, default: i32) -> i32 {
        (self.kept.now.borrow().get(key))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }
    /// A setting kept as JSON; the default if it is not there or not readable.
    pub(super) fn json<T: DeserializeOwned + Default>(&self, key: &str) -> T {
        (self.kept.now.borrow().get(key))
            .and_then(|v| serde_json::from_str(v).ok())
            .unwrap_or_default()
    }
    /// Keep a setting, or forget it. It counts at once; the library gets it a moment later.
    pub(super) fn keep(&self, key: &str, value: Option<&str>) {
        self.keep_and(key, value, |_| {});
    }
    /// `then`: once the library has it.
    pub(super) fn keep_and(
        &self,
        key: &str,
        value: Option<&str>,
        then: impl FnOnce(&Rc<Ctl>) + 'static,
    ) {
        let old = {
            let mut now = self.kept.now.borrow_mut();
            match value {
                Some(v) => now.insert(key.into(), v.into()),
                None => now.remove(key),
            }
        };
        if old.as_deref() == value {
            return;
        }
        *(self.kept.ahead.borrow_mut().entry(key.into())).or_default() += 1;
        let (k, v) = (key.to_string(), value.map(str::to_string));
        let key = k.clone();
        self.with_store(
            move |s| match v {
                Some(v) => s.set(&k, &v),
                None => s.unset(&k),
            },
            move |c, r| {
                c.kept.arrived(&key);
                match r {
                    Ok(()) => then(c),
                    Err(e) => c.toast(&util::say(&e)),
                }
            },
        );
    }
    pub(super) fn keep_json(&self, key: &str, v: &impl Serialize) {
        if let Ok(v) = serde_json::to_string(v) {
            self.keep(key, Some(&v));
        }
    }

    // ---- what is known of the library ----

    pub(super) fn counts(&self) -> Counts {
        self.rest.borrow().counts.clone()
    }
    /// Tags, custom fields and so on as the server describes them, by name.
    pub(super) fn raw(&self, kind: &str) -> Arc<Vec<(i64, Value)>> {
        (self.rest.borrow().raw.get(kind))
            .cloned()
            .unwrap_or_default()
    }
    pub(super) fn raw_one(&self, kind: &str, id: i64) -> Option<Value> {
        let l = self.raw(kind);
        l.iter().find(|e| e.0 == id).map(|e| e.1.clone())
    }
    pub(super) fn views(&self) -> Vec<SavedView> {
        self.rest.borrow().views.clone()
    }
    pub(super) fn entity(&self, kind: &'static str, id: i64) -> Option<Entity> {
        self.names.borrow().get(kind, id).cloned()
    }
    /// All of a kind, by name.
    pub(super) fn kind(&self, kind: &str) -> Vec<Entity> {
        self.names.borrow().all(kind).to_vec()
    }
    /// What the server says about the account: `user`, `permissions` and `settings`; `Null` if it did not.
    pub(super) fn account(&self) -> Rc<Value> {
        let raw = self.get("account").unwrap_or_default();
        let mut known = self.known_account.borrow_mut();
        if known.0 != raw {
            let v = serde_json::from_str(&raw).unwrap_or_default();
            *known = (raw, Rc::new(v));
        }
        known.1.clone()
    }

    // ---- showing it ----

    /// Read what changed, soon; many calls in a row become one.
    pub fn refresh(self: &Rc<Self>) {
        if self.reading.replace(true) {
            // what was changed just now may be too late for the one that is running
            return self.read_again.set(true);
        }
        let (e, f) = (self.engine.clone(), self.filter.borrow().clone());
        self.db.run(
            move || with_reader(&e, |r| r.read(&f, true)),
            |c, r| {
                c.reading.set(false);
                match r {
                    Ok(v) => {
                        let news = v.news;
                        c.show(v);
                        if news {
                            c.count_views();
                        }
                    }
                    Err(e) => c.toast(&util::say(&e)),
                }
                if c.read_again.take() {
                    c.refresh();
                }
            },
        );
    }

    /// The library is another one now: go on when the screens know it.
    pub(super) fn look_anew(self: &Rc<Self>, then: impl FnOnce(&Rc<Ctl>) + 'static) {
        let (e, f) = (self.engine.clone(), self.filter.borrow().clone());
        self.db.run(
            move || with_reader(&e, |r| r.read(&f, true)),
            |c, r| {
                match r {
                    Ok(v) => c.show(v),
                    Err(e) => c.toast(&util::say(&e)),
                }
                c.count_views();
                then(c);
            },
        );
    }

    /// Once more in a moment: while a sync brings one document after the other, now and then is enough.
    pub(super) fn refresh_soon(self: &Rc<Self>) {
        if self.later.running() {
            return;
        }
        let w = Rc::downgrade(self);
        self.later.start(
            TimerMode::SingleShot,
            Duration::from_millis(900),
            move || {
                if let Some(c) = w.upgrade() {
                    c.refresh();
                }
            },
        );
    }

    /// Apart from the rest: that takes longest, and the numbers are seen on the first page only.
    fn count_views(self: &Rc<Self>) {
        let e = self.engine.clone();
        self.db.run(
            move || with_reader(&e, |r| r.count_views()),
            |c, r| {
                if let Ok(l) = r {
                    c.show_views(l);
                }
            },
        );
    }

    /// What the first page shows, and wait for it: the library is in the first frame, not a moment later.
    /// The only time the screen waits for the library.
    pub(super) fn first_look(&self) -> Result<Look> {
        let (e, (tx, rx)) = (self.engine.clone(), mpsc::channel());
        self.db.run(
            move || {
                let look = with_reader(&e, |r| {
                    Ok(Look {
                        all: r.read(&Filter::default(), false)?,
                        views: r.count_views()?,
                    })
                });
                let _ = tx.send(look);
            },
            |_, _| {},
        );
        let l = rx.recv().context("The library could not be read.")??;
        self.kept.learn(&l.all.rest.settings);
        Ok(l)
    }

    pub(super) fn show_look(self: &Rc<Self>, l: Look) {
        self.show(l.all);
        self.show_views(l.views);
        // the list of documents, which the first page does not have
        self.refresh();
    }

    fn show(self: &Rc<Self>, v: Snapshot) {
        let ui = self.ui();
        // typed on while this was being read
        if v.filter != *self.filter.borrow() {
            self.refresh();
        }
        let r = v.rest;
        let before = self.rest.replace(r.clone());
        self.kept.learn(&r.settings);
        self.thumbs.look_in(&r.root);
        let names = r.names.clone();
        let renamed = !Arc::ptr_eq(&self.names.replace(names.clone()), &names);
        self.inbox.set(r.inbox.clone(), names.clone(), None);
        self.recent.set(r.recent.clone(), names.clone(), None);
        ui.set_inbox_count(r.inbox.len() as i32);
        if let Some(docs) = v.docs {
            ui.set_doc_count(docs.len() as i32);
            self.docs.set(docs, names, Some(self.sorted_by(&v.filter)));
            // another question has another answer, and that is read from its beginning
            let mut asked = self.listed.borrow_mut();
            if *asked != v.filter {
                let words = |f: &Filter| Filter {
                    found: None,
                    ..f.clone()
                };
                if words(&asked) != words(&v.filter) {
                    ui.set_list_top(ui.get_list_top() + 1);
                }
                *asked = v.filter.clone();
            }
        }
        if Arc::ptr_eq(&before, &r) {
            // nothing else can be different
            self.show_filter();
            return;
        }

        ui.set_total(r.counts.docs as i32);
        self.show_labels();
        let mut types: Vec<Entity> = self.kind("document_types");
        types.retain(|e| e.count > 0);
        types.sort_by_key(|e| std::cmp::Reverse(e.count));
        types.truncate(self.home_length());
        let types = types.iter().map(|e| pick_item(e, false)).collect();
        ui.set_types(fresh(ui.get_types(), types));
        self.show_desk(&r.deadlines);
        self.show_home_parts();
        ui.set_library_empty(r.counts.docs == 0);
        self.show_filter();

        let uploads = r.uploads.iter().rev().map(upload_row).collect();
        ui.set_uploads(fresh(ui.get_uploads(), uploads));
        ui.set_uploads_open((r.counts.uploads + r.counts.failed_uploads) as i32);
        self.show_progress(&self.engine.progress());

        // the open document may have changed
        if let Shown::Doc(id) = self.shown.get() {
            self.load_detail(id);
        }
        if renamed || before.raw != r.raw || before.views != r.views {
            self.draw_board();
        }
        self.show_state(&r);
        self.show_widget(&r);
    }

    /// What the list is really sorted by: a view has an order of its own, which counts until the user chooses another one.
    pub(super) fn sorted_by(&self, f: &Filter) -> Order {
        let own = (f.view.filter(|_| f.order == Order::Created))
            .and_then(|id| self.raw_one("saved_views", id))
            .and_then(|v| {
                let by = v["sort_field"].as_str()?;
                Order::ALL.into_iter().find(|o| o.field().0 == by)
            });
        own.unwrap_or(f.order)
    }

    fn show_views(&self, l: Counted) {
        let ui = self.ui();
        let chips: Vec<ViewChip> = l
            .iter()
            .map(|(w, count)| ViewChip {
                id: w.id as i32,
                name: w.name.as_str().into(),
                usable: count.is_some(),
                count: count.unwrap_or(0) as i32,
            })
            .collect();
        // the start page shows those marked for it in the web interface, or the first few
        let marked = l.iter().any(|w| w.0.front);
        let front = (chips.iter().zip(&l))
            .filter(|(c, w)| c.usable && (w.0.front || !marked))
            .map(|(c, _)| c.clone())
            .take(self.home_length())
            .collect();
        ui.set_front_views(fresh(ui.get_front_views(), front));
        ui.set_views(fresh(ui.get_views(), chips));
        self.show_home_parts();
        self.show_filter();
    }

    /// Which parts the start page has, in the order chosen: only those that are wanted and have something to show.
    fn show_home_parts(&self) {
        let (ui, desk) = (self.ui(), self.desk_ui());
        let has = [
            desk.get_home_deadlines() && desk.get_deadlines().row_count() > 0,
            desk.get_home_views() && ui.get_views().row_count() > 0,
            desk.get_home_types() && ui.get_types().row_count() > 0,
            desk.get_home_recent() && ui.get_recent_docs().row_count() > 0,
        ];
        let parts = (self.home_order().into_iter())
            .filter(|p| has[*p as usize])
            .collect();
        desk.set_home_parts(fresh(desk.get_home_parts(), parts));
    }

    /// The account, the last sync, backups, and what has to be said about them.
    fn show_state(&self, r: &Rest) {
        let ui = self.ui();
        let (server, door) = (self.get("server"), self.get("door"));
        let storage_full = self.flag("storage_full", false);
        let pairing = self.get("door_code").is_some();
        ui.set_storage(
            format!(
                "{} of {} documents are on this phone, {}.{}",
                r.counts.files,
                r.counts.docs,
                util::human_size(r.counts.bytes as u64),
                if storage_full {
                    " Downloads are paused: less than 500 MB of storage is free."
                } else {
                    ""
                }
            )
            .into(),
        );
        ui.set_account(match (&server, self.get("user")) {
            (Some(s), Some(u)) => format!("{u} on {}", s.trim_start_matches("https://")).into(),
            _ => "Not connected to a server".into(),
        });
        self.desk_ui().set_paired(door.is_some());
        ui.set_door(
            match (&door, self.get("door_key")) {
                (Some(_), _) if pairing => "Pairing is not finished.".into(),
                (Some(d), _) => format!(
                    "Paired: connects without VPN through {}, with a key that only this phone has.",
                    d.trim_start_matches("https://").trim_start_matches("mtls://")
                ),
                (None, Some(k)) => format!(
                    "Protected from end to end: only this phone and the server have the keys to this connection. The server's key is {}.",
                    door::code_of(&k)
                ),
                // it could be, but something is in the way
                (None, None) => self.get("door_note").unwrap_or_default(),
            }
            .into(),
        );
        let last = self.get("synced").as_deref().map(util::nice_time);
        let line = match (self.get("sync_error"), &last, &server) {
            (_, _, None) => "Not connected to a server".to_string(),
            (Some(e), Some(t), _) => format!("{e} Last synced {t}."),
            (Some(e), None, _) => e,
            (None, Some(t), _) => format!("Synced {t}"),
            _ => String::new(),
        };
        ui.set_last_sync(line.as_str().into());
        if !ui.get_syncing() {
            ui.set_sync_line(line.into());
        }

        let b = if server.is_none() || self.flag("signed_out", false) {
            Banner::SignIn
        } else if pairing {
            Banner::Pair
        } else if r.held.is_some() {
            Banner::Held
        } else if let Some((id, _)) = r.notices.first() {
            Banner::Notice(*id)
        } else if storage_full {
            Banner::Storage
        } else {
            Banner::None
        };
        self.banner.set(b);
        let (text, action, second) = match b {
            Banner::None => (String::new(), "", ""),
            Banner::SignIn if server.is_none() => ("This phone is not connected to a server. Your documents can be read; new ones are kept here.".into(), "Sign in", ""),
            Banner::SignIn => ("The server no longer accepts this phone's sign-in. Everything on the phone is kept.".into(), "Sign in again", ""),
            Banner::Pair => ("This phone is not paired completely. Until then nothing is sent or fetched.".into(), "Finish pairing", ""),
            Banner::Held => {
                let (gone, all) = r.held.unwrap_or_default();
                (
                    format!("{gone} of the {all} documents on this phone are no longer on the server. Nothing was removed here, and the library is not updated until you decide."),
                    "Back up",
                    "Follow server",
                )
            }
            Banner::Notice(_) => (r.notices[0].1.clone(), "OK", ""),
            Banner::Storage => ("Less than 500 MB of storage is free, so no more files are downloaded.".into(), "Settings", ""),
        };
        ui.set_banner(text.into());
        ui.set_banner_action(action.into());
        ui.set_banner_second(second.into());
        ui.set_banner_danger(matches!(b, Banner::Held | Banner::Notice(_)));

        // backup page
        let sum: Option<backup::Summary> =
            (self.get("backup_summary")).and_then(|v| serde_json::from_str(&v).ok());
        let ok = match (self.get("backup_ok"), sum) {
            (Some(t), Some(b)) => {
                let mut m = format!(
                    "Last backup {}\n{} documents, {}",
                    util::nice_time(&t),
                    b.documents,
                    util::human_size(b.size)
                );
                if b.without_file > 0 {
                    m += &format!(
                        ". {} of them without their file, because it was not on this phone",
                        b.without_file
                    );
                }
                m
            }
            _ => String::new(),
        };
        ui.set_backup_ok(ok.as_str().into());
        ui.set_backup_error(
            self.get("backup_error")
                .map(|e| format!("The last backup failed: {e}"))
                .unwrap_or_default()
                .into(),
        );
        ui.set_backup_line(ok.lines().next().unwrap_or("None yet").into());
    }

    fn show_widget(&self, r: &Rest) {
        let w = desk::widget(
            r.counts.docs,
            r.inbox.len() as i64,
            &r.recent,
            self.flag("lock", false),
        );
        if *self.desk.widget.borrow() != w {
            self.desk.widget.replace(w.clone());
            let phone = self.phone.clone();
            self.db.run(move || phone.widget(&w), |_, _| {});
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(l: &[(&str, &str)]) -> HashMap<String, String> {
        (l.iter())
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn what_was_changed_here_counts_until_it_has_arrived() {
        let k = Kept::default();
        k.learn(&map(&[("a", "1"), ("b", "1")]));
        // changed twice, and something older comes from the library
        k.now.borrow_mut().insert("a".into(), "3".into());
        k.ahead.borrow_mut().insert("a".into(), 2);
        k.learn(&map(&[("a", "1"), ("b", "2")]));
        assert_eq!(*k.now.borrow(), map(&[("a", "3"), ("b", "2")]));
        k.arrived("a");
        k.learn(&map(&[("a", "2"), ("c", "1")]));
        assert_eq!(*k.now.borrow(), map(&[("a", "3"), ("c", "1")]));
        k.arrived("a");
        k.learn(&map(&[("a", "4")]));
        assert_eq!(*k.now.borrow(), map(&[("a", "4")]));
    }
}
