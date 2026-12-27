//! What the pages beside the library do: memos, letters, receipts, the server's tasks and trash,
//! the emergency folder, the app lock, notifications and the settings that came with them.
use super::*;
use crate::{Desk, Line};
use std::sync::atomic::AtomicI64;
use whitepaper_mobile_core::{
    compose::{self, Font, Letter, Memo},
    desk::{self, Got, Receipt, Template},
    export, places,
};

/// For the page "What's new".
const NEWS: [(&str, &str); 1] = [(
    "This version",
    "• A new look: the bar at the bottom floats, with + in its middle; what can be done with a document is below it, near your \
       thumb; documents of one month lie together; questions come from below. On its side the phone has the bar at the left.\n\
     • The start page has a search field, ways to everything new, and the latest documents as pages.\n\
     • Look at your documents as large pages beside each other: the squares on top of the list.\n\
     • What was moved to the trash can be taken back at once.\n\
     • whitepaper is free software under the GNU General Public License. About has its text, and the licences of the works in it.\n\
     • Faster and smoother: lists, search and documents are there at once, also with thousands of documents and \
       during a sync. What comes and goes moves, unless your phone is set to remove animations.\n\
     • Push a document in the inbox to the right when you are done with it. Hold one in the list to select several. \
       In a document, swipe to the next one. Enlarged pages are as sharp as the screen.\n\
     • In long lists a handle at the edge leads anywhere; a tap on the tab you are on leads back to the top.\n\
     • Everything the web page can do, the app can do now: labels with their rules, custom fields, saved views, share links, \
       permissions, several documents at once, turning, splitting, merging, cutting and cleaning up pages.\n\
     • Administration: users and groups, the server's backup and settings, its state, and moving in from paperless-ngx.\n\
     • Your account: password, two-factor authentication, browsers and phones that are signed in.\n\
     • Search with phrases, fields and AND, OR, NOT; more filters and orders; views saved from here.\n\
     • Accent colour, date format, first page, and more facts in lists.\n\
     • The app has a scanner of its own: it marks the edges of the page while you point the camera at it and takes \
       the photo by itself once it is sure. Several pages follow each other without pressing anything.\n\
     • Write memos and letters; they are filed as PDF. Letters fit window envelopes and have an address book.\n\
     • Get receipts from the QR code on the till.\n\
     • Deadlines on the start page, notifications about them and about new documents.\n\
     • Lock the app, forbid screenshots, or let other apps choose your documents.\n\
     • Several servers on one phone, own HTTP headers.\n\
     • An emergency folder for your relatives.\n\
     • The server's tasks and its trash, here in the app.\n\
     • A widget for the home screen.\n\
     • Labels for new documents, quality of scans, lists the way you like them, and a ZIP of all files.",
)];

/// The terms this app is published under.
const LICENCE: &str = include_str!("../../../LICENSE");
/// The licences of what is in it besides (notices.py).
const NOTICES: &str = include_str!(concat!(env!("OUT_DIR"), "/notices.txt"));
/// Where the source code is; empty if whoever built it did not say.
pub(super) const SOURCE: &str = match option_env!("SOURCE_URL") {
    Some(u) => u,
    None => "",
};

/// The app is in front. Then there is no need to tell what can be seen.
static VISIBLE: AtomicBool = AtomicBool::new(false);
pub(super) fn in_front() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}
/// When it was last left, in seconds.
static LEFT: AtomicI64 = AtomicI64::new(0);

/// Runs at once, on whatever thread tells. The screen's own thread rests while the app is in the
/// background and hears of it only when the app is back.
pub(super) fn note(e: &Event) {
    match e {
        Event::Paused => {
            LEFT.store(util::unix_now(), Ordering::Relaxed);
            VISIBLE.store(false, Ordering::Relaxed);
        }
        Event::Resumed => VISIBLE.store(true, Ordering::Relaxed),
        _ => {}
    }
}

/// Something that is about to be filed.
enum Pending {
    /// With a title if there is one better than the file's name.
    Files(Vec<Incoming>, String),
    Memo(Memo),
    Letter(Letter),
}
impl Pending {
    fn count(&self) -> usize {
        match self {
            Pending::Files(l, _) => l.len(),
            _ => 1,
        }
    }
    fn title(&self) -> String {
        match self {
            Pending::Files(_, t) => t.clone(),
            Pending::Memo(m) => m.title.clone(),
            Pending::Letter(l) => l.subject.clone(),
        }
    }
}

/// How files that wait for an answer are remembered: path, name and kind of each, title, labels.
type Kept = (Vec<[String; 3]>, String, About);

pub(super) enum SaveJob {
    Emergency(i64, String),
    Everything,
    /// What the server answers to this, with a body if it is to be posted.
    Server(String, Option<Value>),
}

#[derive(Default)]
pub(super) struct State {
    pub about: RefCell<About>,
    pending: RefCell<Option<Pending>>,
    /// The page the address book was opened from.
    from: Cell<Option<Page>>,
    address: RefCell<String>,
    draft: Timer,
    save: RefCell<Option<SaveJob>>,
    /// Since when the app is in the background, if that counts for the lock.
    away: Cell<Option<i64>>,
    /// Another app was opened by this one, e.g. the camera.
    errand: Cell<bool>,
    ask_again: Cell<bool>,
    after: RefCell<Vec<Event>>,
    pub widget: RefCell<String>,
}

fn on(v: &str) -> bool {
    v == "1"
}

/// Which library a page of the screens belongs to: back leads there.
pub(super) fn parent(p: Page) -> Option<Page> {
    Some(match p {
        Page::Backup
        | Page::About
        | Page::Tasks
        | Page::Trash
        | Page::Emergency
        | Page::Instances
        | Page::Headers
        | Page::Look
        | Page::Filing
        | Page::Writing
        | Page::Security
        | Page::Notify
        | Page::News
        | Page::Storage => Page::Settings,
        Page::Log => Page::Storage,
        Page::Legal => Page::About,
        _ => return None,
    })
}

fn line(id: i64, text: &str, hint: &str) -> Line {
    Line {
        id: id as i32,
        key: id.to_string().into(),
        text: text.into(),
        hint: hint.into(),
        ..Default::default()
    }
}

/// How memos and letters look, by the settings that `get` knows.
fn look(get: impl Fn(&str) -> Option<String>) -> compose::Look {
    compose::Look {
        font: match get("write-font").as_deref() {
            Some("1") => Font::Serif,
            Some("2") => Font::Mono,
            _ => Font::Sans,
        },
        size: get("write-size")
            .and_then(|v| v.parse().ok())
            .unwrap_or(11.0),
        us_letter: get("write-paper").as_deref() == Some("1"),
    }
}

/// What the widget on the home screen shows.
pub(super) fn widget(
    total: i64,
    inbox: i64,
    recent: &[whitepaper_mobile_core::store::Doc],
    locked: bool,
) -> String {
    // what is locked in the app is not on the home screen either
    let docs: Vec<Value> = (recent.iter())
        .take(if locked { 0 } else { 3 })
        .map(|d| json!({"id": d.id, "title": d.title}))
        .collect();
    json!({"total": total, "inbox": inbox, "docs": docs}).to_string()
}

/// Tell about new documents and deadlines, and bring the widget up to date.
pub(super) fn tell(s: &Store, phone: &dyn Phone) {
    let seen = in_front();
    let hide = s.flag("lock", false);
    for (title, text, doc) in s.news(&util::today(), seen).unwrap_or_default() {
        phone.notify(&title, if hide { "" } else { &text }, doc);
    }
    let w = || -> Result<String> {
        let inbox = s.count(&Filter {
            inbox: true,
            ..Default::default()
        })?;
        Ok(widget(s.counts()?.docs, inbox, &s.recent(3)?, hide))
    };
    if let Ok(w) = w() {
        phone.widget(&w);
    }
}

/// Send what waits for servers that are not open.
pub(super) fn send_others(e: &Engine, conn: whitepaper_mobile_core::sync::Connection) {
    for dir in places::waiting(&places::base(&e.dir)) {
        let mut other = Engine::new(&dir, Box::new(|_| {}));
        other.key = e.key.clone();
        other.sync(conn);
    }
}

fn task_line(t: &Value) -> Line {
    let s = |k: &str| t[k].as_str().unwrap_or("").to_string();
    let status = s("status");
    let bad = status.eq_ignore_ascii_case("failure");
    let name = match (s("task_file_name"), s("task_name")) {
        (f, _) if !f.is_empty() => f,
        (_, n) => n.replace('_', " "),
    };
    let what = match status.to_uppercase().as_str() {
        "SUCCESS" => "Done".to_string(),
        "FAILURE" => Some(s("result"))
            .filter(|r| !r.is_empty())
            .unwrap_or("Failed".into()),
        "STARTED" => "Being read".into(),
        "REVOKED" => "Not taken in".into(),
        _ => "Waiting".into(),
    };
    // the first line of a success says which document it became; what did not work with it comes after that
    let result = s("result");
    let notes = (result.lines().skip(1))
        .filter(|l| !bad && !l.trim().is_empty())
        .fold(String::new(), |all, l| all + "\n" + l.trim());
    let doc = t["related_document"]
        .as_i64()
        .or_else(|| t["related_document"].as_str().and_then(|d| d.parse().ok()));
    Line {
        on: status.eq_ignore_ascii_case("success"),
        bad,
        ..line(
            doc.unwrap_or(0),
            &name,
            &format!("{what} · {}{notes}", util::nice_time(&s("date_created"))),
        )
    }
}

fn list_of(v: &Value) -> Vec<Value> {
    v.as_array()
        .or_else(|| v["results"].as_array())
        .cloned()
        .unwrap_or_default()
}

impl Ctl {
    pub(super) fn desk_ui(&self) -> Desk<'_> {
        self.app.global::<Desk>()
    }

    pub(super) fn connect_desk(self: &Rc<Self>) {
        let ui = self.desk_ui();
        let w = Rc::downgrade(self);
        ui.on_back(move || {
            if let Some(c) = w.upgrade() {
                c.back()
            }
        });
        let w = Rc::downgrade(self);
        ui.on_open(move |p| {
            let Some(c) = w.upgrade() else { return };
            match p.as_str() {
                "contacts" => {
                    c.desk.from.set(Some(c.ui().get_page()));
                    c.go(Page::Contacts);
                }
                "manage" => c.open_manage(),
                "labels" => c.open_kind(c.ui().get_labels_tab().clamp(0, 2) as usize),
                "administration" => c.open_administration(),
                "account" => c.open_account(),
                "taste" => c.open_taste(),
                "facts" => c.open_facts(),
                "home" => c.open_home(),
                "licence" => c.open_legal("Licence", LICENCE),
                "notices" => c.open_legal("Works of others", NOTICES),
                "source" => c.ask_phone(|p| p.open_link(SOURCE)),
                _ => {}
            }
        });
        let w = Rc::downgrade(self);
        ui.on_set(move |k, v| {
            if let Some(c) = w.upgrade() {
                c.desk_set(&k, &v)
            }
        });
        let w = Rc::downgrade(self);
        ui.on_act(move |k, v| {
            if let Some(c) = w.upgrade() {
                c.act(&k, &v)
            }
        });
        let w = Rc::downgrade(self);
        ui.on_drafted(move || {
            let Some(c) = w.upgrade() else { return };
            c.show_lost();
            let w = Rc::downgrade(&c);
            c.desk.draft.start(
                TimerMode::SingleShot,
                Duration::from_millis(600),
                move || {
                    if let Some(c) = w.upgrade() {
                        c.keep_draft();
                    }
                },
            );
        });
        let version = self.ui().get_version();
        ui.set_version(version);
    }

    // ---- settings ----

    pub(super) fn load_desk_settings(&self) {
        let ui = self.desk_ui();
        let (s, number) = (self, |k, d| self.number(k, d));
        ui.set_lock(s.flag("lock", false));
        ui.set_lock_after(match number("lock_after", 1) {
            0 => 0,
            1 => 1,
            5 => 2,
            _ => 3,
        });
        ui.set_secure(s.flag("secure", false));
        ui.set_picker(s.flag("picker", false));
        ui.set_notify(s.flag("notify", false));
        ui.set_notify_new(s.flag("notify_new", true));
        ui.set_deadline_field(s.get("deadline_field").unwrap_or_default().into());
        ui.set_deadline_days(number("deadline_days", 3));
        ui.set_details(s.flag("upload_details", false));
        ui.set_scan_look(match s.get("scan_look").as_deref() {
            Some("gray") => 1,
            Some("bw") => 2,
            Some("photo") => 3,
            _ => 0,
        });
        ui.set_scan_smooth(s.flag("scan_smooth", false));
        ui.set_scan_quality(match s.get("scan_quality").as_deref() {
            Some("small") => 0,
            Some("fine") => 2,
            _ => 1,
        });
        ui.set_save_reviews(s.flag("save_reviews", false));
        ui.set_write_font(number("write-font", 0));
        ui.set_write_size(number("write-size", 11));
        ui.set_us_letter(s.flag("write-paper", false));
        ui.set_sync_start(s.flag("sync_start", true));
        ui.set_sync_every(number("sync_every", 6));
        ui.set_compact(s.flag("row-compact", false));
        let grid = s.flag("row-grid", false);
        ui.set_grid(grid);
        if self.thumbs.enlarge(grid) {
            for l in [&self.docs, &self.inbox, &self.recent] {
                l.redraw_all();
            }
        }
        ui.set_show_who(s.flag("row-who", true));
        ui.set_show_kind(s.flag("row-kind", true));
        ui.set_show_tags(s.flag("row-tags", true));
        ui.set_label_count(s.get("label_sort").as_deref() == Some("count"));
        ui.set_home_deadlines(s.flag("home-deadlines", true));
        ui.set_home_views(s.flag("home-views", true));
        ui.set_home_types(s.flag("home-types", true));
        ui.set_home_recent(s.flag("home-recent", true));
        self.ui().set_filter_reverse(self.filter.borrow().reverse);
    }

    /// Tell the phone what it has to know of the settings, at the start.
    pub(super) fn settle(self: &Rc<Self>) {
        self.phone.secure(self.flag("secure", false));
        self.scan_about.replace(self.defaults());
        if self.flag("lock", false) {
            self.lock_now();
        }
    }

    fn desk_set(self: &Rc<Self>, k: &str, v: &str) {
        // comes with every letter typed: nothing else depends on it
        if k == "emergency_note" {
            return self.keep(k, Some(v));
        }
        self.setting(k, v);
        match k {
            "secure" => self.phone.secure(on(v)),
            "picker" => self.phone.picker(on(v)),
            "notify" if on(v) => self.phone.allow_notify(),
            "deadline_field" => self.fill_notify(),
            "label_sort" => self.show_labels(),
            _ => {}
        }
        self.refresh();
    }

    // ---- lists ----

    /// A page was opened: fill what it shows.
    pub(super) fn opened(self: &Rc<Self>, p: Page) {
        let ui = self.desk_ui();
        if matches!(
            p,
            Page::Contacts
                | Page::Tasks
                | Page::Trash
                | Page::Log
                | Page::Emergency
                | Page::Instances
                | Page::Headers
                | Page::Notify
                | Page::News
        ) {
            ui.set_lines(model(vec![]));
            ui.set_problem("".into());
            ui.set_loading(false);
        }
        match p {
            Page::Memo | Page::Letter => self.load_draft(p),
            Page::Contacts => self.fill_contacts(),
            Page::Tasks => {
                let mut q = vec![
                    ("page_size", "100".to_string()),
                    ("acknowledged", "false".into()),
                ];
                match ui.get_task_show() {
                    1 => q.push(("is_complete", "false".into())),
                    2 => q.extend([("status", "failure".into()), ("status", "revoked".into())]),
                    _ => {}
                }
                self.fetch(move |c| {
                    let v = c.get("/api/tasks/", &q)?;
                    Ok(list_of(&v).iter().take(100).map(task_line).collect())
                })
            }
            Page::Trash => self.fetch(|c| {
                let v = c.get("/api/trash/", &[("page_size", "200".to_string())])?;
                Ok(list_of(&v)
                    .iter()
                    .map(|d| {
                        let s = |k: &str| d[k].as_str().unwrap_or("");
                        let when = Some(s("deleted_at"))
                            .filter(|t| !t.is_empty())
                            .map(|t| format!("Deleted {}", util::nice_time(t)));
                        let hint = when.unwrap_or_else(|| util::nice_date(s("created")));
                        line(d["id"].as_i64().unwrap_or(0), s("title"), &hint)
                    })
                    .collect())
            }),
            Page::Log => self.ask_store(
                |s| Ok(s.json::<Vec<(String, String)>>("log")),
                |c, r| {
                    let l = r.unwrap_or_default();
                    let l = l.iter().rev().map(|(t, m)| Line {
                        bad: m != "In sync",
                        ..line(0, m, &util::nice_time(t))
                    });
                    c.desk_ui().set_lines(model(l.collect()));
                },
            ),
            Page::Emergency => self.fill_emergency(),
            Page::Instances => self.fill_places(),
            Page::Headers => self.fill_headers(),
            Page::Notify => self.fill_notify(),
            Page::Filing => self.show_defaults(),
            Page::Settings => self.learn_account(),
            Page::News => {
                let l = NEWS.iter().map(|(t, m)| line(0, t, m));
                ui.set_lines(model(l.collect()));
            }
            _ => {}
        }
    }

    /// Ask the server for the lines of the page that is open.
    fn fetch(
        self: &Rc<Self>,
        f: impl FnOnce(&api::Client) -> Result<Vec<Row>, NetError> + Send + 'static,
    ) {
        let ui = self.desk_ui();
        ui.set_loading(true);
        ui.set_problem("".into());
        let (e, page) = (self.engine.clone(), self.ui().get_page());
        std::thread::spawn(wrap(
            move || e.ask(f),
            move |c, r| {
                // another page is open by now
                if c.ui().get_page() != page {
                    return;
                }
                let ui = c.desk_ui();
                ui.set_loading(false);
                match r {
                    Ok(l) => {
                        let done = l.iter().any(|l| l.on || l.bad);
                        ui.set_tasks_finished(done && c.can("change_paperlesstask"));
                        ui.set_lines(model(l));
                    }
                    Err(e) => ui.set_problem(e.to_string().into()),
                }
            },
        ));
    }

    fn trash(self: &Rc<Self>, ids: Vec<i64>, action: &'static str) {
        let ui = self.desk_ui();
        ui.set_loading(true);
        let e = self.engine.clone();
        std::thread::spawn(wrap(
            move || {
                let f = |c: &api::Client| {
                    c.post("/api/trash/", &json!({"documents": ids, "action": action}))
                        .map(|_| ())
                };
                // the port for paired phones deletes nothing for good
                if action == "restore" {
                    e.ask(f)
                } else {
                    e.ask_home(f)
                }
            },
            move |c, r| {
                c.desk_ui().set_loading(false);
                match r {
                    Ok(()) => {
                        if action == "restore" {
                            c.toast("The document is back.");
                            c.sync(false);
                        }
                        if c.ui().get_page() == Page::Trash {
                            c.opened(Page::Trash);
                        }
                    }
                    Err(e) => c.desk_ui().set_problem(e.to_string().into()),
                }
            },
        ));
    }

    fn act(self: &Rc<Self>, what: &str, v: &str) {
        let ui = self.desk_ui();
        let page = self.ui().get_page();
        let id: i64 = v.parse().unwrap_or(0);
        match what {
            "reload" => self.opened(page),
            "task-show" => {
                ui.set_task_show(id as i32);
                self.opened(page);
            }
            "dismiss-tasks" => self.dismiss_tasks(),
            "open-doc" => self.ask_store(move |s| s.detail(id), move |c, r| {
                if matches!(r, Ok(Some(_))) {
                    c.open_doc(id);
                } else {
                    c.toast("This document is not on the phone. It comes with the next sync.");
                }
            }),
            "restore" => self.trash(vec![id], "restore"),
            "delete" => self.ask(
                "Delete for good?",
                "The document is removed from the server and cannot be brought back.",
                "Delete",
                true,
                move |c| c.trash(vec![id], "empty"),
            ),
            "empty" => {
                // those that are shown, not what came in since
                let all: Vec<i64> = ui.get_lines().iter().map(|l| l.id as i64).collect();
                self.ask(
                    "Empty the trash?",
                    &format!("{} documents are removed from the server and cannot be brought back.", all.len()),
                    "Delete all",
                    true,
                    move |c| c.trash(all, "empty"),
                );
            }

            // writing
            "templates" => self.show_templates(page == Page::Letter),
            "use-template" => self.use_template(page == Page::Letter, v),
            "save-template" => {
                ui.set_choosing(0);
                self.dialog_text("Save as template", "The name of the template. One of the same name is replaced.", "Name", "Save", move |c, name| {
                    let ui = c.desk_ui();
                    let t = Template {
                        name: name.trim().to_string(),
                        title: ui.get_title().to_string(),
                        text: ui.get_text().to_string(),
                    };
                    c.with_store(move |s| s.save_template(page == Page::Letter, t), |c, r| {
                        c.toast(&r.map_or_else(|e| util::say(&e), |_| "The template was saved.".into()));
                    });
                });
            }
            "remove-template" => {
                let v = v.to_string();
                self.ask(&format!("Delete the template “{v}”?"), "", "Delete", true, move |c| {
                    c.with_store(move |s| s.remove_template(page == Page::Letter, &v), move |c, r| {
                        if let Err(e) = r {
                            c.toast(&util::say(&e));
                        }
                        c.show_templates(page == Page::Letter);
                    });
                });
            }
            "addresses" => self.ask_store(|s| Ok(s.contacts()), |c, r| {
                let ui = c.desk_ui();
                ui.set_choices(model(r.unwrap_or_default().iter().map(contact_line).collect()));
                ui.set_choosing(2);
            }),
            "use-address" => {
                ui.set_recipient(v.into());
                ui.set_choosing(0);
                self.keep_draft();
            }
            "remember-address" => {
                let a = ui.get_recipient().to_string();
                self.with_store(move |s| s.change_contact("", &a), |c, r| {
                    c.toast(&r.map_or_else(|e| util::say(&e), |_| "Kept in the address book.".into()));
                });
            }
            "edit-address" => {
                self.desk.address.replace(v.to_string());
                ui.set_address(v.into());
                ui.set_address_new(v.is_empty());
                self.go(Page::Contact);
            }
            "save-address" => self.change_address(ui.get_address().to_string()),
            "remove-address" => self.ask("Delete this address?", "", "Delete", true, |c| c.change_address(String::new())),
            "discard" => self.ask("Discard this text?", "", "Discard", true, move |c| {
                c.forget_draft(page == Page::Letter);
                c.load_draft(page);
            }),
            "preview" => self.preview(page == Page::Letter),
            "file" => self.file_written(page == Page::Letter),
            "file-now" => self.file_now(),
            "pick" => self.open_pick(v),
            "pick-date" => self.open_calendar("file"),
            "clear" => {
                {
                    let a = &mut *self.desk.about.borrow_mut();
                    match v {
                        "tags" => a.tags.clear(),
                        "correspondent" => a.correspondent = None,
                        "type" => a.document_type = None,
                        _ => a.created = None,
                    }
                }
                self.show_file_about();
            }
            "clear-default" => self.change_defaults(|a, receipt| match v {
                "tags" => a.tags.clear(),
                "correspondent" => a.correspondent = None,
                "type" => a.document_type = None,
                _ => receipt.clear(),
            }),
            "import-notes" => {
                self.desk.errand.set(true);
                self.ask_phone(|p| p.pick_notes())
            }

            // emergency folder, export
            "emergency-zip" => {
                if let Some(tag) = self.get("emergency_tag").and_then(|t| t.parse().ok()) {
                    self.start_save(SaveJob::Emergency(tag, ui.get_note().to_string()), "Emergency folder.zip");
                }
            }
            "emergency-list" => self.emergency_list(),
            "export" => self.start_save(SaveJob::Everything, &format!("whitepaper {}.zip", util::today())),

            // space
            "clear-thumbs" => self.with_store(|s| s.clear_thumbs(), |c, r| {
                if c.report(r).is_some() {
                    c.toast("The previews were removed. The next sync gets them again.");
                }
            }),
            "clear-files" => self.ask(
                "Remove all files from this phone?",
                "Details and text stay, and everything stays on the server. From now on only files you open or mark are kept.",
                "Remove files",
                true,
                |c| {
                    c.setting("keep", "opened");
                    c.with_store(|s| s.clear_files_of_docs(), |c, r| { c.report(r); });
                },
            ),
            "get-again" => self.ask(
                "Get all files again?",
                "All files are removed from this phone first and then downloaded anew. Without a connection they cannot be read until then.",
                "Get again",
                false,
                |c| c.with_store(|s| s.clear_files_of_docs().and_then(|_| s.clear_thumbs()), |c, r| {
                    if c.report(r).is_some() {
                        c.sync(true);
                    }
                }),
            ),

            // servers
            "open-place" => self.open_place(v),
            "add-place" => {
                let b = places::base(&self.engine.dir);
                match places::add(&b) {
                    Ok(id) => self.open_place(&id),
                    Err(e) => self.toast(&util::say(&e)),
                }
            }
            "remove-place" => {
                let id = v.to_string();
                self.ask(
                    "Remove this server?",
                    "Its documents, settings and everything not sent yet are erased from this phone. The documents stay on the server.",
                    "Remove",
                    true,
                    move |c| {
                        if let Err(e) = places::remove(&places::base(&c.engine.dir), &id) {
                            c.toast(&util::say(&e));
                        }
                        c.fill_places();
                        c.ui().set_more_servers(c.several_servers());
                    },
                );
            }
            "add-header" => {
                let (n, val) = (ui.get_header_name().trim().to_string(), ui.get_header_value().trim().to_string());
                if let Err(e) = api::own_header(&n, &val) {
                    return ui.set_problem(e.into());
                }
                self.change_headers(move |l| {
                    l.retain(|(x, _)| !x.eq_ignore_ascii_case(&n));
                    l.push((n, val));
                });
                ui.set_header_name("".into());
                ui.set_header_value("".into());
                ui.set_problem("".into());
            }
            "remove-header" => self.change_headers(|l| l.retain(|(n, _)| n != v)),

            // lock
            "lock" if !on(v) => self.desk_set("lock", "0"),
            "lock" => {
                // it is switched on only once it was opened, so that nobody is locked out
                self.desk.ask_again.set(true);
                if let Err(e) = self.phone.unlock() {
                    self.desk.ask_again.set(false);
                    self.toast(&util::say(&e));
                    let on = ui.get_lock();
                    ui.set_lock(!on);
                    ui.set_lock(on);
                }
            }
            "unlock" => {
                if let Err(e) = self.phone.unlock() {
                    self.toast(&util::say(&e));
                }
            }
            _ => {}
        }
    }

    // ---- memos and letters ----

    fn written_memo(&self) -> Memo {
        let ui = self.desk_ui();
        Memo {
            title: ui.get_title().trim().to_string(),
            line: util::nice_date(&util::today()),
            text: ui.get_text().to_string(),
            look: look(|k| self.get(k)),
        }
    }
    fn written_letter(&self) -> Letter {
        let ui = self.desk_ui();
        Letter {
            sender: ui.get_sender().to_string(),
            contact: ui.get_contact().to_string(),
            recipient: ui.get_recipient().to_string(),
            place_date: ui.get_place_date().to_string(),
            subject: ui.get_title().trim().to_string(),
            text: ui.get_text().to_string(),
            look: look(|k| self.get(k)),
        }
    }

    fn load_draft(&self, p: Page) {
        let (ui, s) = (self.desk_ui(), self);
        ui.set_choosing(0);
        if p == Page::Memo {
            let m: Memo = s.json("memo_draft");
            ui.set_title(m.title.into());
            ui.set_text(m.text.into());
        } else {
            let l: Letter = s.json("letter_draft");
            let fresh = |v: String, key: &str| {
                if v.is_empty() {
                    s.get(key).unwrap_or_default()
                } else {
                    v
                }
            };
            ui.set_sender(fresh(l.sender, "letter_sender").into());
            ui.set_contact(fresh(l.contact, "letter_contact").into());
            ui.set_recipient(l.recipient.into());
            ui.set_title(l.subject.into());
            ui.set_text(l.text.into());
            let today = util::long_date(&util::today());
            ui.set_place_date(match s.get("letter_place").filter(|p| !p.is_empty()) {
                _ if !l.place_date.is_empty() => l.place_date.into(),
                Some(p) => format!("{p}, {today}").into(),
                None => today.into(),
            });
        }
        self.show_lost();
    }

    /// Nothing written is lost when Android ends the app.
    pub(super) fn keep_draft(&self) {
        self.desk.draft.stop();
        match self.ui().get_page() {
            Page::Memo => self.keep_json("memo_draft", &self.written_memo()),
            Page::Letter => self.keep_json("letter_draft", &self.written_letter()),
            _ => {}
        }
    }

    fn forget_draft(&self, letter: bool) {
        self.desk.draft.stop();
        self.keep(if letter { "letter_draft" } else { "memo_draft" }, None);
    }

    fn show_lost(&self) {
        let ui = self.desk_ui();
        let mut all = format!("{}{}", ui.get_title(), ui.get_text());
        if self.ui().get_page() == Page::Letter {
            all += &format!(
                "{}{}{}{}",
                ui.get_sender(),
                ui.get_contact(),
                ui.get_recipient(),
                ui.get_place_date()
            );
        }
        ui.set_lost(compose::lost(&all).into());
    }

    fn show_templates(&self, letter: bool) {
        self.ask_store(
            move |s| Ok(s.templates(letter)),
            |c, r| {
                let l = (r.unwrap_or_default().iter())
                    .map(|t| Line {
                        key: t.name.as_str().into(),
                        ..line(0, &t.name, &t.title.replace("{date}", "…"))
                    })
                    .collect();
                let ui = c.desk_ui();
                ui.set_choices(fresh(ui.get_choices(), l));
                ui.set_choosing(1);
            },
        );
    }

    fn use_template(self: &Rc<Self>, letter: bool, name: &str) {
        self.desk_ui().set_choosing(0);
        let name = name.to_string();
        self.ask_store(
            move |s| Ok(s.templates(letter).into_iter().find(|t| t.name == name)),
            |c, r| {
                let Ok(Some(t)) = r else { return };
                let fill = move |c: &Rc<Ctl>| {
                    let today = util::nice_date(&util::today());
                    let ui = c.desk_ui();
                    ui.set_title(t.title.replace("{date}", &today).into());
                    ui.set_text(t.text.replace("{date}", &today).into());
                    c.show_lost();
                    c.keep_draft();
                };
                if c.desk_ui().get_text().trim().is_empty() {
                    fill(c);
                } else {
                    c.ask(
                        "Replace what you wrote?",
                        "The template takes its place.",
                        "Replace",
                        true,
                        fill,
                    );
                }
            },
        );
    }

    fn preview(self: &Rc<Self>, letter: bool) {
        self.keep_draft();
        let pdf = if letter {
            compose::letter(&self.written_letter())
        } else {
            compose::memo(&self.written_memo())
        };
        let path = self.engine.dir.join("preview.pdf");
        if let Err(e) = pdf.and_then(|p| Ok(std::fs::write(&path, p)?)) {
            return self.toast(&util::say(&e));
        }
        self.shown.set(Shown::Preview(letter));
        let ui = self.ui();
        self.reset_view();
        ui.set_doc_is_upload(true);
        ui.set_doc_on_phone(true);
        ui.set_doc_tab(0);
        ui.set_doc_title("Preview".into());
        ui.set_page(Page::Document);
        self.pages.show(path, "application/pdf".into());
    }

    fn file_written(self: &Rc<Self>, letter: bool) {
        self.keep_draft();
        let what = if letter {
            let l = self.written_letter();
            if let Err(e) = compose::letter(&l) {
                return self.toast(&util::say(&e));
            }
            let place = l.place_date.split_once(',').map_or("", |p| p.0.trim());
            self.keep("letter_sender", Some(&l.sender));
            self.keep("letter_contact", Some(&l.contact));
            self.keep("letter_place", Some(place));
            Pending::Letter(l)
        } else {
            let m = self.written_memo();
            if let Err(e) = compose::memo(&m) {
                return self.toast(&util::say(&e));
            }
            Pending::Memo(m)
        };
        let about = About {
            created: Some(util::today()),
            ..self.defaults()
        };
        self.file(what, about);
    }

    /// What new documents get unless said otherwise.
    pub(super) fn defaults(&self) -> About {
        self.json("upload_about")
    }

    // ---- filing ----

    pub(super) fn file_files(self: &Rc<Self>, l: Vec<Incoming>) {
        self.file(Pending::Files(l, String::new()), self.defaults());
    }

    /// Put it into the queue, or ask for details first if the user wants that.
    fn file(self: &Rc<Self>, what: Pending, about: About) {
        let ui = self.desk_ui();
        let ask = self.flag("upload_details", false);
        let name = match &what {
            Pending::Files(l, _) => l
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            Pending::Letter(_) => "Letter".into(),
            Pending::Memo(_) => "Memo".into(),
        };
        // nothing gets lost: what is still being asked about goes as it is
        if self.desk.pending.borrow().is_some() {
            self.file_now();
        }
        ui.set_file_count(what.count() as i32);
        ui.set_file_title(what.title().into());
        ui.set_file_name(name.into());
        self.desk.about.replace(about);
        *self.desk.pending.borrow_mut() = Some(what);
        if ask {
            self.keep_pending();
            self.show_file_about();
            self.go(Page::File);
        } else {
            self.file_now();
        }
    }

    /// Files that wait for an answer are remembered, as Android may end the app meanwhile.
    fn keep_pending(&self) {
        let kept: Option<Kept> = match &*self.desk.pending.borrow() {
            Some(Pending::Files(l, title)) => Some((
                l.iter()
                    .map(|f| [f.path.display().to_string(), f.name.clone(), f.mime.clone()])
                    .collect(),
                title.clone(),
                self.desk.about.borrow().clone(),
            )),
            _ => None,
        };
        match kept {
            Some(k) => self.keep_json("pending_files", &k),
            None => self.keep("pending_files", None),
        }
    }

    /// Those of the last time: ask again.
    pub(super) fn take_up_pending(self: &Rc<Self>) {
        let (l, title, about): Kept = self.json("pending_files");
        let l: Vec<Incoming> = l
            .into_iter()
            .map(|[path, name, mime]| Incoming {
                path: path.into(),
                name,
                mime,
            })
            .filter(|f| f.path.is_file())
            .collect();
        if !l.is_empty() {
            self.file(Pending::Files(l, title), about);
        }
    }

    /// The page with the question is left for something else: what it was about is filed as it is.
    pub(super) fn settle_pending(self: &Rc<Self>) {
        if self.ui().get_page() == Page::File {
            self.file_now();
        }
    }

    pub(super) fn show_file_about(&self) {
        let (ui, a) = (self.desk_ui(), self.desk.about.borrow());
        let day = a.created.clone().unwrap_or_default();
        ui.set_file_date_shown(util::nice_date(&day).into());
        ui.set_file_date(day.into());
        ui.set_file_tags(self.tag_names(&a.tags, "None"));
        ui.set_file_correspondent(self.name("correspondents", a.correspondent, "None").into());
        ui.set_file_type(self.name("document_types", a.document_type, "None").into());
    }

    fn file_now(self: &Rc<Self>) {
        let Some(what) = self.desk.pending.take() else {
            return;
        };
        let title = self.desk_ui().get_file_title().trim().to_string();
        let about = self.desk.about.take();
        let written = match &what {
            Pending::Memo(_) => Some(false),
            Pending::Letter(_) => Some(true),
            _ => None,
        };
        let total = what.count();
        let from = self.ui().get_page();
        self.with_store(
            move |s| {
                let title = Some(title).filter(|t| !t.is_empty());
                Ok(match what {
                    Pending::Files(l, _) => {
                        let done = enqueue(s, l, title.as_deref(), &about);
                        s.unset("pending_files")?;
                        done
                    }
                    Pending::Memo(mut m) => {
                        m.title = title.unwrap_or(m.title);
                        s.file_memo(&m, &about)?;
                        (1, None)
                    }
                    Pending::Letter(l) => {
                        // the name of the document may differ from what the letter says
                        let id = s.file_letter(&l, &about)?;
                        if let Some(t) = title {
                            s.rename_upload(id, &t)?;
                        }
                        (1, None)
                    }
                })
            },
            move |c, r| {
                let Some((n, problem)) = c.report(r) else {
                    // the draft is still there
                    return if written.is_some() {
                        c.go(c.tab.get())
                    };
                };
                if let Some(letter) = written {
                    c.forget_draft(letter);
                }
                match problem {
                    Some(p) => c.toast(&format!("{n} of {total} files added. {p}")),
                    None if c.phone.network().is_none() => {
                        c.toast("Waiting for a connection. The upload starts by itself.")
                    }
                    None => {}
                }
                // the page may ask about the next ones already
                if c.desk.pending.borrow().is_none() {
                    c.go_on(from, Page::Uploads);
                }
                c.reschedule();
                c.sync(false);
            },
        );
    }

    /// Back from the page before filing.
    pub(super) fn leave_file(self: &Rc<Self>) {
        let written = match &*self.desk.pending.borrow() {
            Some(Pending::Memo(_)) => Some(Page::Memo),
            Some(Pending::Letter(_)) => Some(Page::Letter),
            _ => None,
        };
        if let Some(p) = written {
            self.desk.pending.take();
            return self.go(p);
        }
        self.ask(
            "Do not add it?",
            "Nothing is uploaded.",
            "Do not add",
            true,
            |c| {
                if let Some(Pending::Files(l, _)) = c.desk.pending.take() {
                    for f in l {
                        let _ = std::fs::remove_file(f.path);
                    }
                }
                c.keep_pending();
                c.go(c.tab.get());
            },
        );
    }

    // ---- defaults for new documents ----

    fn show_defaults(&self) {
        let (ui, a) = (self.desk_ui(), self.defaults());
        ui.set_up_tags(self.tag_names(&a.tags, "None"));
        ui.set_up_correspondent(self.name("correspondents", a.correspondent, "None").into());
        ui.set_up_type(self.name("document_types", a.document_type, "None").into());
        let r = self.receipt_tags();
        ui.set_receipt_tags(self.tag_names(&r, "None"));
    }

    pub(super) fn receipt_tags(&self) -> Vec<i64> {
        self.json("receipt_tags")
    }

    pub(super) fn change_defaults(&self, f: impl FnOnce(&mut About, &mut Vec<i64>)) {
        let (mut a, mut r) = (self.defaults(), self.receipt_tags());
        let before = a.clone();
        f(&mut a, &mut r);
        // a scan that was not given its own labels gets the new ones
        if *self.scan_about.borrow() == before {
            self.scan_about.replace(a.clone());
        }
        self.keep_json("upload_about", &a);
        self.keep_json("receipt_tags", &r);
        self.show_defaults();
        self.show_scan_about();
    }

    // ---- receipts ----

    pub(super) fn photograph_receipt(self: &Rc<Self>) {
        self.desk.errand.set(true);
        self.with_store(
            |s| {
                let p = s.start_capture(None)?;
                s.set("capture_receipt", "1")?;
                Ok(p)
            },
            |c, r| {
                if let Err(e) = r.and_then(|p| c.phone.take_photo(&p, Shot::Code)) {
                    c.toast(&util::say(&e));
                }
            },
        );
    }

    pub(super) fn take_receipt(self: &Rc<Self>) {
        let e = self.engine.clone();
        self.toast("Reading the QR code…");
        self.pictures.run(
            move || {
                let s = e.store()?;
                let code = s.finish_receipt()?;
                Ok(code.map(|c| desk::understand(&c, look(|k| s.get(k)))))
            },
            |c, r: Result<Option<Receipt>>| {
                c.ui().set_toast("".into());
                match r {
                    Err(e) => c.toast(&util::say(&e)),
                    Ok(None) => {}
                    Ok(Some(Receipt::Said(m, day))) => {
                        let r = compose::memo(&m).and_then(|pdf| {
                            c.file_receipt(
                                m.title.clone(),
                                "Receipt.pdf",
                                "application/pdf",
                                &pdf,
                                day,
                            )
                        });
                        if let Err(e) = r {
                            c.toast(&util::say(&e));
                        }
                    }
                    Ok(Some(Receipt::Link(u))) => {
                        let host = u.host_str().unwrap_or_default().to_string();
                        c.ask(
                            &format!("Get the receipt from {host}?"),
                            "The phone asks this address for it, outside of your server.",
                            "Get it",
                            false,
                            move |c| c.fetch_receipt(u),
                        );
                    }
                }
            },
        );
    }

    /// From here on it is a file like those shared from other apps, and as safe.
    fn file_receipt(
        self: &Rc<Self>,
        title: String,
        name: &str,
        mime: &str,
        data: &[u8],
        day: Option<String>,
    ) -> Result<()> {
        let dir = places::base(&self.engine.dir).join("incoming");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(util::unique());
        util::store_file(&mut &data[..], &path)?;
        let f = Incoming {
            path,
            name: name.into(),
            mime: mime.into(),
        };
        self.file(Pending::Files(vec![f], title), self.receipt_about(day));
        Ok(())
    }

    fn receipt_about(&self, day: Option<String>) -> About {
        let mut a = self.defaults();
        for t in self.receipt_tags() {
            if !a.tags.contains(&t) {
                a.tags.push(t);
            }
        }
        a.created = day;
        a
    }

    fn fetch_receipt(self: &Rc<Self>, u: whitepaper_mobile_core::Url) {
        self.toast("Getting the receipt…");
        let (dir, at) = (self.engine.dir.clone(), u.clone());
        std::thread::spawn(wrap(
            move || desk::fetch_receipt(&at, &dir),
            move |c, r| match r {
                Ok(Got::File(name, mime, data)) => {
                    c.ui().set_toast("".into());
                    let host = u.host_str().unwrap_or_default().trim_start_matches("www.");
                    let title = format!("Receipt {}, {host}", util::nice_date(&util::today()));
                    let ext = if mime == "application/pdf" {
                        "pdf"
                    } else {
                        mime.rsplit('/').next().unwrap_or("jpg")
                    };
                    let name = if name.contains('.') {
                        name
                    } else {
                        format!("Receipt.{ext}")
                    };
                    let r = c.file_receipt(title, &name, mime, &data, Some(util::today()));
                    if let Err(e) = r {
                        c.toast(&util::say(&e));
                    }
                }
                Ok(Got::Page) => c.toast_with(
                    "This shop shows the receipt on a web page only.",
                    "Open",
                    move |c| {
                        c.ask_phone(|p| p.open_link(u.as_str()));
                    },
                ),
                Err(e) => c.toast(&e.to_string()),
            },
        ));
    }

    pub(super) fn import_notes(self: &Rc<Self>, l: Vec<Incoming>) {
        let from = self.ui().get_page();
        self.with_store(
            move |s| {
                let (look, about) = (look(|k| s.get(k)), s.upload_defaults());
                let (mut n, mut problem) = (0, None);
                for f in l {
                    let r = std::fs::read(&f.path)
                        .map_err(anyhow::Error::from)
                        .and_then(|b| desk::read_note(&f.name, &b, look))
                        .and_then(|m| match m {
                            Some((m, day)) => s
                                .file_memo(
                                    &m,
                                    &About {
                                        created: day,
                                        ..about.clone()
                                    },
                                )
                                .map(|_| n += 1),
                            None => Ok(()),
                        });
                    let _ = std::fs::remove_file(&f.path);
                    if let Err(e) = r {
                        problem = Some(format!("{}: {}", f.name, util::say(&e)));
                    }
                }
                Ok((n, problem))
            },
            move |c, r| {
                let Some((n, problem)) = c.report(r) else {
                    return;
                };
                c.toast(&match problem {
                    Some(p) => format!("{n} notes imported. {p}"),
                    None => format!("{n} notes imported."),
                });
                if n > 0 {
                    c.go_on(from, Page::Uploads);
                }
                c.reschedule();
                c.sync(false);
            },
        );
    }

    // ---- address book ----

    fn fill_contacts(&self) {
        self.ask_store(
            |s| Ok(s.contacts()),
            |c, r| {
                let l = r.unwrap_or_default().iter().map(contact_line).collect();
                c.desk_ui().set_lines(model(l));
            },
        );
    }
    fn change_address(self: &Rc<Self>, new: String) {
        let old = self.desk.address.take();
        self.with_store(
            move |s| s.change_contact(&old, &new),
            |c, r| match r {
                Ok(()) => c.go(Page::Contacts),
                Err(e) => c.toast(&util::say(&e)),
            },
        );
    }
    pub(super) fn leave_contacts(self: &Rc<Self>) {
        self.go(self.desk.from.take().unwrap_or(Page::Writing));
    }

    // ---- emergency folder and export ----

    fn fill_emergency(self: &Rc<Self>) {
        let tag: Option<i64> = self.get("emergency_tag").and_then(|t| t.parse().ok());
        let ui = self.desk_ui();
        ui.set_emergency_tag(tag.map(|t| self.tag_names(&[t], "")).unwrap_or_default());
        ui.set_note(self.get("emergency_note").unwrap_or_default().into());
        self.ask_store(
            move |s| match tag {
                Some(t) => s.list(
                    &Filter {
                        tags: vec![t],
                        order: Order::Title,
                        ..Default::default()
                    },
                    10_000,
                    0,
                ),
                None => Ok(vec![]),
            },
            |c, r| {
                let Ok(docs) = r else { return };
                let ui = c.desk_ui();
                let l = docs.iter().map(|d| Line {
                    bad: !d.on_phone,
                    ..line(
                        d.id,
                        &d.title,
                        if d.on_phone {
                            ""
                        } else {
                            "Not on this phone, so it will be missing. Open it once."
                        },
                    )
                });
                ui.set_lines(model(l.collect()));
            },
        );
    }

    pub(super) fn set_emergency_tag(self: &Rc<Self>, tag: Option<i64>) {
        self.setting(
            "emergency_tag",
            &tag.map(|t| t.to_string()).unwrap_or_default(),
        );
        self.fill_emergency();
    }

    fn emergency_list(self: &Rc<Self>) {
        let ui = self.desk_ui();
        let rows: String = ui
            .get_lines()
            .iter()
            .map(|l| format!("- {}\n", l.text))
            .collect();
        let note = ui.get_note().to_string();
        let dir = self.engine.dir.join("share");
        let r = export::overview(&note, &rows, compose::Look::default()).and_then(|pdf| {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
            let to = dir.join("Emergency folder.pdf");
            std::fs::write(&to, pdf)?;
            self.desk.errand.set(true);
            // the other app can print it
            self.phone
                .hand_over(&to, "Emergency folder.pdf", "application/pdf", false)
        });
        if let Err(e) = r {
            self.toast(&util::say(&e));
        }
    }

    /// A paired phone learns what its account may do only where the server's own address can be reached.
    fn learn_account(self: &Rc<Self>) {
        let e = self.engine.clone();
        if !self.desk_ui().get_paired() || self.phone.network().is_none() {
            return;
        }
        std::thread::spawn(wrap(
            move || -> Result<()> {
                let v = e.ask_home(|c| c.get("/api/ui_settings/", &[]))?;
                e.store()?.set("account", &v.to_string())
            },
            // without it everything is offered, and the server has the last word
            |c, r| {
                if r.is_ok() {
                    c.refresh();
                }
            },
        ));
    }

    pub(super) fn start_save(self: &Rc<Self>, job: SaveJob, name: &str) {
        if self.desk_ui().get_exporting() {
            return;
        }
        *self.desk.save.borrow_mut() = Some(job);
        self.desk.errand.set(true);
        let name = name.to_string();
        self.ask_phone(move |p| p.pick_save(&name));
    }

    /// A place for the ZIP was chosen.
    pub(super) fn save_to(self: &Rc<Self>, handle: String) {
        let Some(job) = self.desk.save.take() else {
            // Android ended the app meanwhile
            self.phone.delete_chosen(&handle);
            return self.toast("The app was closed in the meantime. Please try again.");
        };
        self.desk_ui().set_exporting(true);
        self.toast("Saving the file…");
        let (e, phone) = (self.engine.clone(), self.phone.clone());
        let job = match job {
            SaveJob::Server(path, body) => return self.save_answer(handle, path, body),
            j => j,
        };
        std::thread::spawn(wrap(
            move || {
                let run = || {
                    let s = e.store()?;
                    let (filter, note) = match &job {
                        SaveJob::Emergency(t, n) => (
                            Filter {
                                tags: vec![*t],
                                order: Order::Title,
                                ..Default::default()
                            },
                            Some(n.as_str()),
                        ),
                        _ => (Filter::default(), None),
                    };
                    let ids: Vec<i64> = s
                        .list(&filter, 1_000_000, 0)?
                        .iter()
                        .map(|d| d.id)
                        .collect();
                    let out = phone.open_chosen(&handle, true)?;
                    export::write(&s, &ids, note, out, &AtomicBool::new(false))
                };
                let r: Result<export::Exported> = run();
                if r.is_err() {
                    phone.delete_chosen(&handle);
                }
                r
            },
            |c, r| {
                c.desk_ui().set_exporting(false);
                match r {
                    Ok(x) if x.missing.is_empty() => {
                        c.toast(&format!("Saved, with {} documents.", x.documents))
                    }
                    Ok(x) => c.toast(&format!(
                        "Saved, with {} documents. {} are missing because their file is not on this phone.",
                        x.documents,
                        x.missing.len()
                    )),
                    Err(e) => c.toast(&format!("The ZIP file was not saved: {}", util::say(&e))),
                }
            },
        ));
    }

    /// Write what the server answers to the place that was chosen.
    fn save_answer(self: &Rc<Self>, handle: String, path: String, body: Option<Value>) {
        let (e, phone) = (self.engine.clone(), self.phone.clone());
        std::thread::spawn(wrap(
            move || {
                let r = phone
                    .open_chosen(&handle, true)
                    .map_err(NetError::from)
                    .and_then(|mut out| {
                        let stop = AtomicBool::new(false);
                        let n = e.ask_home(|c| c.save(&path, body.as_ref(), &mut out, &stop))?;
                        let _ = out.sync_all();
                        Ok(n)
                    });
                if r.is_err() {
                    phone.delete_chosen(&handle);
                }
                r
            },
            |c, r| {
                c.desk_ui().set_exporting(false);
                match r {
                    Ok(n) => c.toast(&format!("Saved, {}.", util::human_size(n))),
                    Err(e) => c.toast(&format!("The file was not saved: {e}")),
                }
            },
        ));
    }

    // ---- servers ----

    fn fill_places(&self) {
        let l = places::list(&places::base(&self.engine.dir)).unwrap_or_default();
        self.desk_ui().set_lines(model(
            l.iter()
                .enumerate()
                .map(|(i, p)| {
                    let name = if p.server.is_empty() {
                        "Not signed in".to_string()
                    } else {
                        p.server
                            .split("://")
                            .nth(1)
                            .unwrap_or(&p.server)
                            .to_string()
                    };
                    let mut hint = vec![];
                    if !p.user.is_empty() {
                        hint.push(p.user.clone());
                    }
                    if p.active {
                        hint.push("open now".into());
                    }
                    if p.waiting > 0 {
                        hint.push(format!("{} not sent yet", p.waiting));
                    }
                    Line {
                        key: p.id.as_str().into(),
                        on: p.active,
                        ..line(i as i64, &name, &hint.join(" · "))
                    }
                })
                .collect(),
        ));
    }

    pub(super) fn several_servers(&self) -> bool {
        places::list(&places::base(&self.engine.dir)).is_ok_and(|l| l.len() > 1)
    }

    fn open_place(self: &Rc<Self>, id: &str) {
        match places::choose(&places::base(&self.engine.dir), id) {
            Ok(()) => {
                self.engine.stop();
                // after everything that is still to be written into this one
                self.with_store(|_| Ok(()), |c, _| c.phone.restart());
            }
            Err(e) => self.toast(&util::say(&e)),
        }
    }

    fn fill_headers(&self) {
        let l: Vec<(String, String)> = self.json("headers");
        let l = l.iter().map(|(n, v)| {
            // enough to recognise it, not enough to use it
            let start: String = v.chars().take(3).collect();
            Line {
                key: n.as_str().into(),
                ..line(0, n, &format!("{start}…"))
            }
        });
        self.desk_ui().set_lines(model(l.collect()));
    }
    fn change_headers(&self, f: impl FnOnce(&mut Vec<(String, String)>)) {
        let mut l = self.json("headers");
        f(&mut l);
        self.keep_json("headers", &l);
        self.fill_headers();
    }

    fn open_legal(self: &Rc<Self>, title: &str, text: &str) {
        let l: Vec<SharedString> = paragraphs(text).into_iter().map(Into::into).collect();
        self.desk_ui().set_legal_title(title.into());
        (self.desk_ui()).set_legal(ModelRc::from(Rc::new(VecModel::from(l))));
        self.go(Page::Legal);
    }

    // ---- notifications ----

    fn fill_notify(&self) {
        let chosen = self.get("deadline_field").unwrap_or_default();
        let mut l: Vec<Line> = (self.raw("custom_fields").iter())
            .filter(|(_, f)| f["data_type"] == "date")
            .map(|(id, f)| Line {
                on: id.to_string() == chosen,
                ..line(*id, f["name"].as_str().unwrap_or(""), "")
            })
            .collect();
        if !l.is_empty() {
            l.push(Line {
                on: chosen.is_empty(),
                key: "".into(),
                ..line(0, "None", "")
            });
        }
        self.desk_ui().set_lines(model(l));
    }

    /// Fill what the start page says about deadlines.
    pub(super) fn show_desk(&self, deadlines: &[(i64, String, String)]) {
        let (ui, today) = (self.desk_ui(), util::today());
        ui.set_deadlines(fresh(
            ui.get_deadlines(),
            deadlines
                .iter()
                .map(|(id, title, day)| {
                    let late = *day < today;
                    let when = match day {
                        d if *d == today => "Today".to_string(),
                        d if late => format!("Was due {}", util::nice_date(d)),
                        d => util::nice_date(d),
                    };
                    Line {
                        bad: *day <= today,
                        ..line(*id, title, &when)
                    }
                })
                .collect(),
        ));
    }

    // ---- the lock ----

    pub(super) fn errand(&self) {
        self.desk.errand.set(true);
    }

    pub(super) fn locked(&self) -> bool {
        self.desk_ui().get_locked()
    }

    fn lock_now(self: &Rc<Self>) {
        if !self.phone.can_unlock() {
            // nothing to ask for: whoever removed the phone's own lock could open it
            self.keep("lock", Some("0"));
            self.desk_ui().set_lock(false);
            return self.toast(
                "The app lock was switched off, because the phone has no PIN, pattern or password itself any more.",
            );
        }
        self.desk_ui().set_locked(true);
        // if it cannot ask now, the button on the page can
        let _ = self.phone.unlock();
    }

    pub(super) fn went_away(self: &Rc<Self>) {
        self.keep_draft();
        // the question for the finger or the PIN may itself put the app into the background
        if !self.locked() && !self.desk.ask_again.get() {
            self.desk.away.set(Some(LEFT.load(Ordering::Relaxed)));
        }
    }

    pub(super) fn came_back(self: &Rc<Self>) {
        let errand = self.desk.errand.replace(false);
        let Some(since) = self.desk.away.take() else {
            return;
        };
        if !self.flag("lock", false) || self.locked() {
            return;
        }
        let after = self.number("lock_after", 1) as i64 * 60;
        // a photo or a choice of files takes a moment and was asked for here
        let after = if errand { after.max(300) } else { after };
        let gone = util::unix_now() - since;
        // a clock that was set back does not open it
        if gone >= after || gone < 0 {
            self.lock_now();
        }
    }

    pub(super) fn unlocked(self: &Rc<Self>, yes: bool) {
        // a visit to another app before this one grants no more time
        self.desk.errand.set(false);
        if self.desk.ask_again.replace(false) {
            if yes {
                self.desk_set("lock", "1");
            } else {
                // the switch shows what is set, not what was wished for
                self.desk_ui().set_lock(true);
                self.desk_ui().set_lock(false);
            }
            return;
        }
        if !yes || !self.locked() {
            return;
        }
        self.desk_ui().set_locked(false);
        for e in self.desk.after.take() {
            self.event(e);
        }
    }

    /// Kept until the app is open.
    pub(super) fn wait_for_unlock(&self, e: Event) {
        self.desk.after.borrow_mut().push(e);
    }
}

type Row = Line;

/// A long text in pieces of a few paragraphs: only those on the screen are laid out. Lines that were broken to fit a
/// terminal are put together again, as a phone is narrower than that.
fn paragraphs(text: &str) -> Vec<String> {
    let mut l: Vec<String> = vec![];
    for p in text.split("\n\n").filter(|p| !p.trim().is_empty()) {
        let lines: Vec<&str> = p.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let list = lines.iter().skip(1).any(|l| l.starts_with("Copyright"));
        let long = !list && lines.iter().rev().skip(1).all(|l| l.chars().count() > 50);
        let p = lines.join(if long { " " } else { "\n" });
        match l.last_mut() {
            Some(last) if last.len() + p.len() < 700 => {
                last.push_str("\n\n");
                last.push_str(&p);
            }
            _ => l.push(p),
        }
    }
    l
}

fn contact_line(c: &desk::Contact) -> Line {
    let rest: Vec<&str> = c.address.lines().skip(1).map(str::trim).collect();
    Line {
        key: c.address.as_str().into(),
        ..line(0, c.name(), &rest.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_says_what_did_not_work() {
        let hint = |status: &str, result: &str| {
            let t = json!({"status": status, "result": result, "task_file_name": "a.pdf",
                "date_created": "2020-01-02T10:00:00Z", "related_document": "4"});
            let l = task_line(&t);
            (l.on, l.bad, l.id, l.hint.to_string())
        };
        let done = "Success. New document id 4 created";
        let when = util::nice_time("2020-01-02T10:00:00Z");
        assert_eq!(
            hint("SUCCESS", done),
            (true, false, 4, format!("Done · {when}"))
        );
        let note = "The PDF is protected by a password, so its text cannot be read";
        assert_eq!(
            hint("SUCCESS", &format!("{done}\n{note}\nAnother one")).3,
            format!("Done · {when}\n{note}\nAnother one")
        );
        // a failure is told once, as before
        assert_eq!(
            hint("FAILURE", "Not a PDF\nat all").3,
            format!("Not a PDF\nat all · {when}")
        );
    }

    #[test]
    fn licences_are_readable_and_complete() {
        let line = "Permission is hereby granted, free of charge, to any person";
        let text = format!(
            "Copyright (c) 2019-2026 Somebody with quite a long name, Inc.\nCopyright (c) 2019 Another\n\n{line}\n{line}\n\n  a list\n  of things\n"
        );
        assert_eq!(
            paragraphs(&text),
            [format!(
                "Copyright (c) 2019-2026 Somebody with quite a long name, Inc.\nCopyright (c) 2019 Another\n\n{line} {line}\n\na list\nof things"
            )]
        );
        let words = |s: &str| -> Vec<String> { s.split_whitespace().map(Into::into).collect() };
        let l = paragraphs(LICENCE);
        assert!(l.len() > 30);
        assert_eq!(words(&l.join("\n")), words(LICENCE), "nothing is left out");
    }
}
