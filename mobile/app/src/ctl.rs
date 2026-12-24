//! What the screens do. Lives on the screen's thread; everything slow runs on others.
use crate::{
    App, Corner, Day, Page, Pair, Palette, PickItem, ScanPage, Sheet, Tag, Theme, ThemeChoice,
    Typing, Ui, UploadRow, UploadState, ViewChip,
    docs::{DocModel, to_buffer},
    phone::{Event, Incoming, Phone, Shot},
    viewer::Pages,
};
use anyhow::{Context, Result, anyhow};
use serde_json::{Map, Value, json};
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel,
};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashMap,
    fs::File,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};
use whitepaper_mobile_core::{
    Engine, Store,
    api::{self, NetError},
    backup, door, names, places, render, scan,
    store::{About, DocDetail, Entity, Filter, Order, SavedView},
    sync::{Outcome, Progress, Trust},
    tls, util,
};

mod account;
mod desk;
mod manage;
mod panel;
mod papers;
mod server;

thread_local! {
    static CTL: RefCell<Option<Rc<Ctl>>> = const { RefCell::new(None) };
    /// What to do with the answers of other threads; these closures never leave this thread.
    static ANSWERS: RefCell<HashMap<u64, Answer>> = Default::default();
}
type Answer = Box<dyn FnOnce(&Rc<Ctl>, Box<dyn Any>)>;

/// Run `f` on the screen's thread, if there is a screen.
pub fn on_screen(f: impl FnOnce(&Rc<Ctl>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        let c = CTL.with_borrow(|c| c.clone());
        if let Some(c) = c {
            f(&c);
        }
    });
}

/// What happened before the screen was there, e.g. files shared to an app that was closed.
static EARLY: Mutex<Option<Vec<Event>>> = Mutex::new(Some(Vec::new()));

pub fn event(e: Event) {
    desk::note(&e);
    match e {
        // never kept for later, or the app would leave as soon as it is there
        Event::Back => return on_screen(|c| c.back()),
        // perhaps from the system's settings, where some space was freed
        Event::Resumed => on_screen(|c| c.open_library()),
        _ => {}
    }
    if let Some(early) = &mut *EARLY.lock().unwrap_or_else(|e| e.into_inner()) {
        early.push(e);
        return;
    }
    on_screen(move |c| c.event(e));
}

/// The page to return to when the window is made anew in the same process.
static TAB: Mutex<Page> = Mutex::new(Page::Home);

/// The window is gone. What happens until there is another one is kept for it.
pub fn closed() {
    let c = CTL.take();
    if let Some(c) = &c {
        *TAB.lock().unwrap_or_else(|e| e.into_inner()) = c.tab.get();
    }
    EARLY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_default();
    ANSWERS.take();
    drop(c);
}

fn wrap<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&Rc<Ctl>, T) + 'static,
) -> impl FnOnce() + Send + 'static {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    ANSWERS.with_borrow_mut(|a| {
        a.insert(
            id,
            Box::new(move |c, v| {
                if let Ok(v) = v.downcast::<T>() {
                    done(c, *v);
                }
            }),
        )
    });
    move || {
        let v = work();
        on_screen(move |c| {
            let f = ANSWERS.with_borrow_mut(|a| a.remove(&id));
            if let Some(f) = f {
                f(c, Box::new(v));
            }
        });
    }
}

/// A thread doing one thing after the other.
pub struct Worker(mpsc::Sender<Box<dyn FnOnce() + Send>>);
impl Worker {
    pub fn new(name: &str) -> Worker {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                for f in rx {
                    // one broken document must not end the thread
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
                }
            })
            .expect("start a thread");
        Worker(tx)
    }
    pub fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&Rc<Ctl>, T) + 'static,
    ) {
        let _ = self.0.send(Box::new(wrap(work, done)));
    }
}

type Todo = Box<dyn FnOnce(&Rc<Ctl>)>;
type DialogAnswer = Box<dyn FnOnce(&Rc<Ctl>, Option<String>)>;

#[derive(Clone, Copy, PartialEq)]
enum PickFor {
    FilterTags,
    FilterCorrespondent,
    FilterType,
    EditTags,
    EditCorrespondent,
    EditType,
    ScanTags,
    ScanCorrespondent,
    ScanType,
    FilterStorage,
    FileTags,
    FileCorrespondent,
    FileType,
    UpTags,
    UpCorrespondent,
    UpType,
    ReceiptTags,
    Emergency,
    FilterWithout,
    /// Asked for by a page of panel.rs.
    Panel,
}
struct Pick {
    what: PickFor,
    all: Vec<Entity>,
    chosen: Vec<i64>,
}

#[derive(Clone, Default)]
struct Edit {
    doc: i64,
    title: String,
    date: String,
    correspondent: Option<i64>,
    document_type: Option<i64>,
    tags: Vec<i64>,
    storage_path: Option<i64>,
    /// As typed; empty: none.
    asn: String,
    /// Custom fields in the order they are shown, as typed.
    fields: Vec<(i64, String)>,
}

type DayFor = (String, Box<dyn FnOnce(&Rc<Ctl>, String)>);

#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Nothing,
    Doc(i64),
    Upload(i64),
    /// What is being written; true: a letter.
    Preview(bool),
}

pub struct Ctl {
    pub app: App,
    engine: Arc<Engine>,
    phone: Arc<dyn Phone>,
    db: Worker,
    pictures: Worker,
    pub docs: Rc<DocModel>,
    pub inbox: Rc<DocModel>,
    /// The main page to go back to.
    tab: Cell<Page>,
    pub pages: Pages,
    filter: RefCell<Filter>,
    dialog: RefCell<Option<DialogAnswer>>,
    pick: RefCell<Option<Pick>>,
    shown: Cell<Shown>,
    detail: RefCell<Option<DocDetail>>,
    edit: RefCell<(Edit, Edit)>,
    scan_about: RefCell<About>,
    scan_models: (Rc<VecModel<ScanPage>>, RefCell<HashMap<i64, scan::Page>>),
    corner: RefCell<Option<scan::Page>>,
    /// Counts previews asked for; only the last answer is shown.
    corner_job: Cell<u64>,
    /// The library could be read; until then the window only says why not.
    open: Cell<bool>,
    names: RefCell<HashMap<(&'static str, i64), Entity>>,
    banner: Cell<Banner>,
    stop_backup: Arc<AtomicBool>,
    toast_timer: Timer,
    toast_do: RefCell<Option<Todo>>,
    /// What the calendar is open for, and the month it shows.
    month: RefCell<(String, i16, i8)>,
    search_timer: Timer,
    tick: Timer,
    refresh_queued: Cell<bool>,
    /// What the running sync was doing when the list was last read.
    step: RefCell<(String, usize)>,
    soon: Timer,
    /// Failed syncs in a row, and when to try again on our own.
    pause: Cell<(u32, i64)>,
    desk: desk::State,
    boards: panel::Boards,
    /// What a date is chosen for on a page of panel.rs: the day now, and what to do with the new one.
    day_for: RefCell<Option<DayFor>>,
    /// Documents ticked in the list, in that order.
    ticked: RefCell<Vec<i64>>,
    /// Documents the server is working on because of this phone.
    working: RefCell<Vec<i64>>,
    /// What the server reads from the text of the open document.
    suggested: RefCell<Option<Value>>,
    /// Pages of the open document that do not seem to be cut to the paper.
    proposal: RefCell<Vec<i64>>,
    /// The page of a document whose corners are being set, and when that was last changed.
    cutting: RefCell<Option<(i64, i64, String)>>,
    /// An archive is being sent: how much of how much.
    sending: Cell<Option<(u64, u64)>>,
    stop_sending: Arc<AtomicBool>,
    /// Until when the server's own address is not tried without being asked to, because it did not answer.
    away: Cell<i64>,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Banner {
    #[default]
    None,
    SignIn,
    /// Signed in, but the pairing was not confirmed on the server yet.
    Pair,
    Held,
    Notice(i64),
    Storage,
}

fn ids(v: &[i64]) -> Value {
    json!(v)
}

fn hex_color(s: &str) -> Option<Color> {
    let n = u32::from_str_radix(s.strip_prefix('#')?, 16).ok()?;
    (s.len() == 7).then(|| Color::from_argb_encoded(0xff00_0000 | n))
}

fn tag(e: &Entity) -> Tag {
    let bg = hex_color(&e.color).unwrap_or(Color::from_rgb_u8(0xa6, 0xce, 0xe3));
    let light = 0.299 * bg.red() as f32 + 0.587 * bg.green() as f32 + 0.114 * bg.blue() as f32;
    Tag {
        id: e.id as i32,
        name: e.name.as_str().into(),
        bg,
        fg: if light > 140.0 {
            Color::from_rgb_u8(0x1c, 0x1b, 0x19)
        } else {
            Color::from_rgb_u8(255, 255, 255)
        },
    }
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(v)))
}

/// The list there is if nothing in it changed: a new one would be drawn anew, and a finger that is just
/// touching an entry would touch nothing.
fn fresh<T: Clone + PartialEq + 'static>(old: ModelRc<T>, new: Vec<T>) -> ModelRc<T> {
    let same = old.row_count() == new.len() && old.iter().zip(&new).all(|(a, b)| a == *b);
    if same { old } else { model(new) }
}

/// Text in pieces of whole lines, about a screenful each.
pub fn pieces(text: &str) -> ModelRc<SharedString> {
    let mut out: Vec<String> = vec![];
    for line in text.lines() {
        // text without line breaks exists too
        let chars: Vec<char> = line.chars().collect();
        for (n, part) in chars
            .chunks(1000)
            .map(|c| c.iter().collect::<String>())
            .enumerate()
        {
            match out
                .last_mut()
                .filter(|l| n == 0 && l.len() + part.len() < 1000)
            {
                Some(l) => {
                    l.push('\n');
                    l.push_str(&part);
                }
                None => out.push(part),
            }
        }
        if chars.is_empty()
            && let Some(l) = out.last_mut()
        {
            l.push('\n');
        }
    }
    model(out.iter().map(SharedString::from).collect())
}

/// Whether an edit from `before` to `now` put in the last word of the field that had the focus before.
fn stray(before: &str, now: &str, left: &str) -> bool {
    let word = left.split_whitespace().next_back().unwrap_or("");
    if word.chars().count() < 2 || now.len() != before.len() + word.len() {
        return false;
    }
    now.match_indices(word).any(|(i, _)| {
        before.get(..i) == Some(&now[..i]) && before.get(i..) == Some(&now[i + word.len()..])
    })
}

const QUICK: [&str; 6] = [
    "Last 7 days",
    "Last 30 days",
    "This month",
    "Last month",
    "This year",
    "Last year",
];

fn pick_item(e: &Entity, selected: bool) -> PickItem {
    PickItem {
        id: e.id as i32,
        name: e.name.as_str().into(),
        count: e.count as i32,
        color: hex_color(&e.color).unwrap_or_default(),
        has_color: !e.color.is_empty(),
        selected,
    }
}

fn default_scan_title() -> String {
    format!("Scan {}", util::local_time(&util::now()).replace(':', "."))
}

/// Put files from outside into the queue; returns how many and what went wrong.
fn enqueue(
    s: &mut Store,
    files: Vec<Incoming>,
    title: Option<&str>,
    about: &About,
) -> (usize, Option<String>) {
    let (mut n, mut problem) = (0, None);
    for f in files {
        let res = (|| -> Result<()> {
            let mut head = [0u8; 64];
            let k = std::io::Read::read(&mut File::open(&f.path)?, &mut head)?;
            let mime = render::sniff(&head[..k], &f.name)
                .map(str::to_string)
                .unwrap_or(f.mime.clone());
            s.enqueue_about(&mut File::open(&f.path)?, &f.name, &mime, title, about)?;
            Ok(())
        })();
        let _ = std::fs::remove_file(&f.path);
        match res {
            Ok(()) => n += 1,
            Err(e) => problem = Some(format!("{}: {}", f.name, util::say(&e))),
        }
    }
    (n, problem)
}

impl Ctl {
    /// Build the window and fill it. Call on the thread that runs the event loop.
    pub fn start(engine: Arc<Engine>, phone: Arc<dyn Phone>) -> Result<Rc<Ctl>> {
        let app = App::new()?;
        let c = Rc::new(Ctl {
            app,
            engine,
            phone,
            db: Worker::new("library"),
            pictures: Worker::new("pictures"),
            docs: Rc::new(DocModel::new(false)),
            inbox: Rc::new(DocModel::new(true)),
            tab: Cell::new(Page::Home),
            pages: Pages::new(),
            filter: Default::default(),
            dialog: Default::default(),
            pick: Default::default(),
            shown: Cell::new(Shown::Nothing),
            detail: Default::default(),
            edit: Default::default(),
            scan_about: Default::default(),
            scan_models: Default::default(),
            corner: Default::default(),
            corner_job: Default::default(),
            names: Default::default(),
            banner: Default::default(),
            stop_backup: Default::default(),
            toast_timer: Default::default(),
            toast_do: Default::default(),
            month: Default::default(),
            search_timer: Default::default(),
            tick: Default::default(),
            refresh_queued: Default::default(),
            step: Default::default(),
            soon: Default::default(),
            pause: Default::default(),
            open: Default::default(),
            desk: Default::default(),
            boards: Default::default(),
            day_for: Default::default(),
            ticked: Default::default(),
            working: Default::default(),
            suggested: Default::default(),
            proposal: Default::default(),
            cutting: Default::default(),
            sending: Default::default(),
            stop_sending: Default::default(),
            away: Default::default(),
        });
        CTL.set(Some(c.clone()));
        c.connect_callbacks();
        c.connect_desk();
        c.connect_panel();
        c.app
            .global::<Typing>()
            .on_stray(|a, b, l| stray(&a, &b, &l));
        let ui = c.ui();
        ui.set_docs(ModelRc::from(c.docs.clone()));
        ui.set_inbox_docs(ModelRc::from(c.inbox.clone()));
        ui.set_scan_pages(ModelRc::from(c.scan_models.0.clone()));
        ui.set_version(
            option_env!("APP_VERSION")
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .into(),
        );
        ui.set_scan_title(default_scan_title().into());

        c.open_library();
        Ok(c)
    }

    /// Fill the window, or say why that is not possible; it can be tried again.
    fn open_library(self: &Rc<Self>) {
        if self.open.get() {
            return;
        }
        if let Err(e) = self.try_open_library() {
            let why = if util::is_full(&e) {
                util::say(&e)
            } else {
                format!("Nothing was deleted. The phone says: {}", e.root_cause())
            };
            self.ui().set_trouble(why.into());
        }
    }

    fn try_open_library(self: &Rc<Self>) -> Result<()> {
        let (c, ui) = (self, self.ui());
        let s = c.engine.store()?;
        c.load_settings(&s);
        if s.flag("filter_remember", false)
            && let Some(f) = s.get("filter").and_then(|f| serde_json::from_str(&f).ok())
        {
            c.filter.replace(f);
        } else {
            // the order is a matter of taste, not a filter
            let (order, reverse) = s.json("order");
            let f = &mut *c.filter.borrow_mut();
            (f.order, f.reverse) = (order, reverse);
        }
        ui.set_filter_reverse(c.filter.borrow().reverse);
        c.settle(&s);
        let known = s.get("token").is_some() || s.counts()?.docs > 0 || s.get("root").is_some();
        let tab = *TAB.lock().unwrap_or_else(|e| e.into_inner());
        c.tab.set(tab);
        ui.set_page(if known { tab } else { Page::Connect });
        ui.set_has_library(known);
        ui.set_more_servers(c.several_servers());
        // the database in the first frame, not a moment later
        c.refresh_now()?;
        ui.set_trouble("".into());
        c.open.set(true);
        if known && tab == Page::Home {
            c.start_page();
        }
        let weak = Rc::downgrade(c);
        c.tick
            .start(TimerMode::Repeated, Duration::from_secs(30), move || {
                if let Some(c) = weak.upgrade() {
                    c.on_tick();
                }
            });
        // a photo taken while Android had ended the app
        c.take_over_photo();
        c.load_scan();
        c.reschedule();
        c.take_up_pending();
        let early = EARLY.lock().unwrap_or_else(|e| e.into_inner()).take();
        for e in early.into_iter().flatten() {
            c.event(e);
        }
        Ok(())
    }

    fn ui(&self) -> Ui<'_> {
        self.app.global::<Ui>()
    }

    fn connect_callbacks(self: &Rc<Self>) {
        let ui = self.ui();
        macro_rules! on {
            ($set:ident, |$c:ident $(, $a:ident)*| $body:expr) => {{
                let w = Rc::downgrade(self);
                ui.$set(move |$($a),*| {
                    if let Some($c) = w.upgrade() { $body; }
                });
            }};
        }
        on!(on_dialog_answer, |c, yes| c.answer(yes));
        on!(on_open_again, |c| c.open_library());
        on!(on_go, |c, p| c.go(p));
        on!(on_back, |c| c.back());
        on!(on_connect, |c| c.sign_in(Trust::default()));
        on!(on_finish_pairing, |c| c.finish_pairing());
        on!(on_restore_instead, |c| c.pick_restore());
        on!(on_query_changed, |c, _t| {
            let w = Rc::downgrade(&c);
            // while typing, not for every letter
            c.search_timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(150),
                move || {
                    if let Some(c) = w.upgrade() {
                        c.filter.borrow_mut().text = c.ui().get_query().trim().to_string();
                        c.refresh();
                        c.show_words();
                        c.search_server();
                    }
                },
            );
        });
        on!(on_open_doc, |c, id| if c.ui().get_ticking() {
            c.tick(id as i64)
        } else {
            c.open_doc(id as i64)
        });
        on!(on_tick_start, |c| {
            // it would lie on the buttons for what is ticked
            c.ui().set_toast("".into());
            c.ui().set_ticking(true);
        });
        on!(on_tick_end, |c| c.stop_ticking());
        on!(on_tick_all, |c| c.tick_all());
        on!(on_tick_actions, |c| c.open_bulk());
        on!(on_complete, |c, w| c.complete(&w));
        on!(on_set_filter_untagged, |c, v| c
            .change_filter(|f| f.untagged = v));
        on!(on_open_filter_field, |c| c.open_filter_field());
        on!(on_save_view, |c| c.save_view());
        on!(on_remove_note, |c, id| c.remove_note(id as i64));
        on!(on_doc_more, |c| c.open_doc_more());
        on!(on_doc_step, |c, by| c.step_doc(by));
        on!(on_doc_suggestion, |c, i| c.take_suggestion(i as usize));
        on!(on_open_proposal, |c| c.open_proposal());
        on!(on_save_edit_next, |c| c.save_edit(true));
        on!(on_sync, |c| c.sync(true));
        on!(on_banner_clicked, |c| c.banner_action(true));
        on!(on_banner_second_clicked, |c| c.banner_action(false));
        on!(on_set_filter_inbox, |c, v| c.change_filter(|f| f.inbox = v));
        on!(on_set_filter_on_phone, |c, v| c
            .change_filter(|f| f.on_phone = v));
        on!(on_toggle_view, |c, id| c.choose_view(id as i64));
        on!(on_view_open, |c, id| {
            if c.choose_view(id as i64) {
                c.go(Page::Documents);
            }
        });
        on!(on_type_open, |c, id| c
            .show_only(|f| f.document_type = Some(id as i64)));
        on!(on_labels_show, |c, tab| {
            c.ui().set_labels_tab(tab);
            c.show_labels();
        });
        on!(on_label_open, |c, id| {
            let (tab, id) = (c.ui().get_labels_tab(), id as i64);
            c.show_only(|f| match tab {
                0 => f.tags = vec![id],
                1 => f.correspondent = Some(id),
                _ => f.document_type = Some(id),
            })
        });
        on!(on_search, |c| {
            c.go(Page::Documents);
            let ui = c.ui();
            ui.set_search_count(ui.get_search_count() + 1);
        });
        on!(on_reviewed_doc, |c, id| c.reviewed(id as i64));
        on!(on_quick_dates, |c, name| {
            // a second tap takes it back
            let f = c.filter.borrow().clone();
            let new = util::span(&name, &util::today()).filter(|(a, b)| (a, b) != (&f.from, &f.to));
            c.change_filter(|f| (f.from, f.to) = new.unwrap_or_default());
            c.show_dates();
        });
        ui.on_nice_date(|d| util::nice_date(&d).into());
        on!(on_calendar, |c, what| c.open_calendar(&what));
        on!(on_calendar_move, |c, by| {
            let (what, y, m) = c.month.borrow().clone();
            let (y, m) = util::move_month(y, m, by);
            c.month.replace((what, y, m));
            c.show_calendar();
        });
        on!(on_calendar_pick, |c, day| c.pick_day(&day));
        on!(on_calendar_close, |c| c.ui().set_calendar_open(false));
        on!(on_pick_create, |c| c.create_pick());
        on!(on_toast_clicked, |c| {
            c.ui().set_toast("".into());
            let f = c.toast_do.borrow_mut().take();
            if let Some(f) = f {
                f(&c);
            }
        });
        on!(on_set_remember, |c, v| {
            c.ui().set_filter_remember(v);
            c.setting("filter_remember", if v { "1" } else { "0" });
            c.keep_filter();
        });
        on!(on_clear_edit, |c, what| {
            {
                let e = &mut c.edit.borrow_mut().1;
                match what.as_str() {
                    "tags" => e.tags.clear(),
                    "correspondent" => e.correspondent = None,
                    _ => e.document_type = None,
                }
            }
            c.show_edit();
        });
        on!(on_clear_scan, |c, what| {
            {
                let a = &mut *c.scan_about.borrow_mut();
                match what.as_str() {
                    "tags" => a.tags.clear(),
                    "correspondent" => a.correspondent = None,
                    _ => a.document_type = None,
                }
            }
            c.show_scan_about();
        });
        on!(on_reviewed, |c| if let Shown::Doc(id) = c.shown.get() {
            c.reviewed(id)
        });
        on!(on_set_order, |c, i| {
            c.change_filter(|f| f.order = (Order::ALL.get(i as usize).copied()).unwrap_or_default())
        });
        on!(on_set_reverse, |c, v| c.change_filter(|f| f.reverse = v));
        on!(on_scan_receipt, |c| c.photograph_receipt());
        on!(on_clear_filter, |c, what| {
            c.change_filter(|f| match what.as_str() {
                "tags" => f.tags.clear(),
                "correspondent" => f.correspondent = None,
                "type" => f.document_type = None,
                "storage" => f.storage_path = None,
                "without" => f.without.clear(),
                "field" => f.field = None,
                _ => {
                    *f = Filter {
                        text: f.text.clone(),
                        order: f.order,
                        reverse: f.reverse,
                        ..Default::default()
                    }
                }
            });
            c.show_dates();
        });
        on!(on_pick, |c, what| c.open_pick(&what));
        on!(on_pick_query_changed, |c, _t| c.show_pick());
        on!(on_pick_toggle, |c, id| c.toggle_pick(id as i64));
        on!(on_pick_done, |c, yes| c.close_pick(yes));
        on!(on_view_moved, |c, y, h, w| c.pages.moved(&c, y, h, w));
        on!(on_toggle_keep, |c| c.toggle_keep());
        on!(on_share_doc, |c| c.hand_over(true));
        on!(on_open_elsewhere, |c| c.hand_over(false));
        on!(on_edit_doc, |c| c.start_edit());
        on!(on_delete_doc, |c| c.delete_doc());
        on!(on_add_note, |c, t| c.add_note(t.to_string()));
        on!(on_save_edit, |c| c.save_edit(false));
        on!(on_scan_photo, |c| c.photograph(None));
        on!(on_scan_pictures, |c| c.ask_phone(|p| p.pick_files(true)));
        on!(on_scan_edit, |c, id| c.open_corners(id as i64));
        on!(on_scan_save, |c| c.save_scan());
        on!(on_scan_discard, |c| c.ask(
            "Discard this scan?",
            "All its pages are removed.",
            "Discard",
            true,
            |c| {
                c.scan_change(|s| {
                    for p in s.scan_pages()? {
                        s.remove_scan_page(p.id)?;
                    }
                    Ok(())
                })
            }
        ));
        on!(on_corner_whole, |c| c.set_corners(scan::WHOLE));
        on!(on_corner_find, |c| c.find_corners());
        on!(on_corner_retake, |c| {
            let id = c.corner.borrow().as_ref().map(|p| p.id);
            c.photograph(id)
        });
        on!(on_corner_turn, |c| {
            if let Some(p) = &mut *c.corner.borrow_mut() {
                p.turns = (p.turns + 1) % 4;
            }
            // the photo with its corners stays as it was taken; the result shows the turn
            c.show_corner_tab(1);
        });
        on!(on_corner_move, |c, by| {
            let id = c.corner.borrow().as_ref().map(|p| p.id);
            if let Some(id) = id {
                c.scan_change(move |s| s.move_scan_page(id, by as i64));
            }
        });
        on!(on_corner_remove, |c| {
            let id = c.corner.borrow().as_ref().map(|p| p.id);
            if let Some(id) = id {
                c.ask("Remove this page?", "", "Remove", true, move |c| {
                    c.ui().set_page(Page::Scan);
                    c.scan_change(move |s| s.remove_scan_page(id));
                });
            }
        });
        on!(on_corner_save, |c| if c.ui().get_corner_server() {
            c.save_cut()
        } else {
            c.save_corners()
        });
        on!(on_corner_show, |c, tab| c.show_corner_tab(tab));
        on!(on_add_files, |c| c.ask_phone(|p| p.pick_files(false)));
        on!(on_upload_open, |c, id| c.open_upload(id as i64));
        on!(on_upload_again, |c, id| c.with_store(
            move |s| s.upload_again(id as i64),
            |c, r| {
                c.report(r);
                c.sync(true);
            }
        ));
        on!(on_upload_remove, |c, id| c.remove_upload(id as i64));
        on!(on_set_keep_all, |c, v| c.set_keep_all(v));
        on!(on_set_metered, |c, v| c
            .setting("metered_files", if v { "1" } else { "0" }));
        on!(on_set_theme, |c, t| c.setting(
            "theme",
            match t {
                ThemeChoice::Light => "light",
                ThemeChoice::Dark => "dark",
                _ => "system",
            }
        ));
        on!(on_sign_out, |c| c.sign_out());
        on!(on_sign_in_again, |c| c.show_connect());
        on!(on_backup_now, |c| {
            let name = backup::file_name(!c.ui().get_passphrase().is_empty());
            c.ask_phone(move |p| p.pick_backup_target(&name))
        });
        on!(on_backup_restore, |c| c.pick_restore());
        on!(on_backup_set_every, |c, i| {
            c.setting(
                "backup_every",
                ["off", "daily", "weekly"][i.clamp(0, 2) as usize],
            );
            if i > 0 && c.phone.folder().is_none() {
                c.ask_phone(|p| p.pick_folder());
            }
        });
        on!(on_backup_pick_folder, |c| c.ask_phone(|p| p.pick_folder()));
        on!(on_backup_set_keep, |c, n| c
            .setting("backup_keep", &n.to_string()));
        on!(on_backup_set_passphrase, |c, t| c
            .setting("backup_passphrase", &t));
        on!(on_backup_stop, |c| c
            .stop_backup
            .store(true, Ordering::Relaxed));
    }

    // ---- basics ----

    fn with_store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
        done: impl FnOnce(&Rc<Ctl>, Result<T>) + 'static,
    ) {
        let e = self.engine.clone();
        self.db
            .run(move || e.store().and_then(|mut s| work(&mut s)), done);
    }

    fn report<T>(self: &Rc<Self>, r: Result<T>) -> Option<T> {
        match r {
            Ok(v) => {
                self.refresh();
                Some(v)
            }
            Err(e) => {
                self.toast(&util::say(&e));
                None
            }
        }
    }

    /// A message with something to do about it.
    fn toast_with(&self, text: &str, action: &str, f: impl FnOnce(&Rc<Ctl>) + 'static) {
        self.toast(text);
        self.ui().set_toast_action(action.into());
        *self.toast_do.borrow_mut() = Some(Box::new(f));
    }

    pub fn toast(&self, text: &str) {
        self.ui().set_toast_action("".into());
        self.toast_do.take();
        self.ui().set_toast(text.into());
        let app = self.app.as_weak();
        self.toast_timer
            .start(TimerMode::SingleShot, Duration::from_secs(5), move || {
                if let Some(a) = app.upgrade() {
                    a.global::<Ui>().set_toast("".into());
                }
            });
    }

    fn ask_phone(&self, f: impl FnOnce(&dyn Phone) -> Result<()>) {
        self.errand();
        if let Err(e) = f(&*self.phone) {
            self.toast(&util::say(&e));
        }
    }

    fn ask(
        self: &Rc<Self>,
        title: &str,
        text: &str,
        confirm: &str,
        danger: bool,
        yes: impl FnOnce(&Rc<Ctl>) + 'static,
    ) {
        self.dialog(title, text, confirm, danger, false, move |c, a| {
            if a.is_some() {
                yes(c)
            }
        });
    }

    /// `answer` gets `None` for cancel, else what was typed (empty without an input field).
    fn dialog(
        &self,
        title: &str,
        text: &str,
        confirm: &str,
        danger: bool,
        input: bool,
        answer: impl FnOnce(&Rc<Ctl>, Option<String>) + 'static,
    ) {
        let ui = self.ui();
        ui.set_dialog_title(title.into());
        ui.set_dialog_text(text.into());
        ui.set_dialog_confirm(confirm.into());
        ui.set_dialog_cancel("Cancel".into());
        ui.set_dialog_danger(danger);
        ui.set_dialog_input(input);
        ui.set_dialog_field("".into());
        ui.set_dialog_value("".into());
        *self.dialog.borrow_mut() = Some(Box::new(answer));
        ui.set_dialog_open(true);
    }

    /// Ask for a word or two.
    fn dialog_text(
        &self,
        title: &str,
        text: &str,
        field: &str,
        confirm: &str,
        done: impl FnOnce(&Rc<Ctl>, String) + 'static,
    ) {
        self.dialog(title, text, confirm, false, false, move |c, a| {
            if let Some(a) = a {
                done(c, a)
            }
        });
        self.ui().set_dialog_field(field.into());
    }

    fn answer(self: &Rc<Self>, yes: bool) {
        let ui = self.ui();
        ui.set_dialog_open(false);
        let value = ui.get_dialog_value().to_string();
        ui.set_dialog_value("".into());
        let f = self.dialog.borrow_mut().take();
        if let Some(f) = f {
            f(self, yes.then_some(value));
        }
    }

    fn go(self: &Rc<Self>, p: Page) {
        if matches!(p, Page::Home | Page::Documents | Page::Labels | Page::Inbox) {
            self.tab.set(p);
        }
        if p != Page::Documents && self.ui().get_ticking() {
            self.stop_ticking();
        }
        if p != Page::Panel {
            self.close_boards();
        }
        self.ui().set_sheet(Sheet::None);
        // it was about the page before
        self.ui().set_toast("".into());
        self.keep_draft();
        self.ui().set_page(p);
        self.opened(p);
        self.refresh();
    }

    pub fn back(self: &Rc<Self>) {
        let ui = self.ui();
        if !self.open.get() {
            return self.phone.leave();
        }
        if self.locked() {
            return self.phone.leave();
        }
        if ui.get_dialog_open() {
            return self.answer(false);
        }
        if ui.get_calendar_open() {
            return ui.set_calendar_open(false);
        }
        if ui.get_pick_open() {
            return self.close_pick(false);
        }
        if ui.get_sheet() != Sheet::None {
            return ui.set_sheet(Sheet::None);
        }
        let chooser = self.app.global::<crate::Desk>();
        if chooser.get_choosing() > 0 {
            return chooser.set_choosing(0);
        }
        match ui.get_page() {
            Page::Home => self.phone.leave(),
            Page::Panel => self.leave_board(),
            Page::Documents if ui.get_ticking() => self.stop_ticking(),
            Page::Documents if !ui.get_query().is_empty() => {
                ui.set_query("".into());
                self.change_filter(|f| f.text.clear());
            }
            Page::Documents | Page::Labels | Page::Inbox => self.go(Page::Home),
            Page::Connect if !ui.get_has_library() => self.phone.leave(),
            Page::Document => {
                self.pages.close();
                if let Shown::Preview(letter) = self.shown.replace(Shown::Nothing) {
                    return self.go(if letter { Page::Letter } else { Page::Memo });
                }
                self.shown.set(Shown::Nothing);
                self.go(if ui.get_doc_is_upload() {
                    Page::Uploads
                } else {
                    self.tab.get()
                });
            }
            Page::Edit => {
                if self.edit_differs() {
                    self.ask("Discard your changes?", "", "Discard", true, |c| {
                        c.ui().set_page(Page::Document)
                    });
                } else {
                    ui.set_page(Page::Document);
                }
            }
            Page::Corners if ui.get_corner_server() => self.leave_cut(),
            Page::Corners => ui.set_page(Page::Scan),
            Page::File => self.leave_file(),
            Page::Contact => self.go(Page::Contacts),
            Page::Contacts => self.leave_contacts(),
            // opened from there, before there is anything else
            _ if !ui.get_has_library() => ui.set_page(Page::Connect),
            p => self.go(desk::parent(p).unwrap_or(self.tab.get())),
        }
    }

    pub fn event(self: &Rc<Self>, e: Event) {
        match e {
            Event::Shortcut(_) if self.locked() => self.wait_for_unlock(e),
            Event::Paused => self.went_away(),
            Event::Unlocked(yes) => self.unlocked(yes),
            Event::Notes(l) => self.import_notes(l),
            Event::SaveTo(h) => self.save_to(h),
            Event::ImportFrom(h, name) => self.send_import(h, name),
            Event::Back => self.back(),
            Event::Problem(m) => self.toast(&m),
            Event::Network => {
                self.away.set(0);
                self.pause.set((0, 0));
                self.sync_if_wanted();
            }
            Event::Resumed => {
                self.came_back();
                self.sync_if_wanted();
                self.refresh();
            }
            Event::Shortcut(name) => {
                let ui = self.ui();
                // nowhere to put anything yet, or a question is open that has to be answered first
                if !ui.get_has_library() || ui.get_dialog_open() {
                    return;
                }
                ui.set_calendar_open(false);
                self.settle_pending();
                if ui.get_pick_open() {
                    self.close_pick(false);
                }
                ui.set_sheet(Sheet::None);
                match name.as_str() {
                    "scan" => {
                        self.go(Page::Scan);
                        self.photograph(None);
                    }
                    "files" => self.ask_phone(|p| p.pick_files(false)),
                    "search" => ui.invoke_search(),
                    "memo" => self.go(Page::Memo),
                    "receipt" => self.photograph_receipt(),
                    "inbox" => self.go(Page::Inbox),
                    n if n.starts_with("doc-") => {
                        self.open_doc(n[4..].parse().unwrap_or(0));
                    }
                    _ => {}
                }
            }
            Event::Dark => self.apply_theme(),
            Event::Photo => self.take_over_photo(),
            Event::Pictures(l) => {
                self.ui().set_scan_busy(true);
                let e = self.engine.clone();
                self.pictures.run(
                    move || {
                        let mut problem = None;
                        for f in l {
                            let r = e
                                .store()
                                .and_then(|mut s| s.add_scan_photo(&f.path, None, None));
                            let _ = std::fs::remove_file(&f.path);
                            if let Err(e) = r {
                                problem = Some(format!("{}: {}", f.name, util::say(&e)));
                            }
                        }
                        problem
                    },
                    |c, problem| {
                        c.ui().set_scan_busy(false);
                        if let Some(p) = problem {
                            c.toast(&p);
                        }
                        c.load_scan();
                    },
                );
            }
            Event::Files(l) => self.file_files(l),
            Event::BackupTo(h) => self.backup_to(h),
            Event::RestoreFrom(h) => self.restore_from(h, None),
            Event::Folder(name) => {
                self.setting("backup_folder", &name);
                self.toast("Automatic backups go to this folder.");
            }
        }
    }

    // ---- showing the library ----

    /// Read everything again soon; many calls in a row become one.
    pub fn refresh(self: &Rc<Self>) {
        if self.refresh_queued.replace(true) {
            return;
        }
        let f = self.filter.borrow().clone();
        self.with_store(
            move |s| Snapshot::read(s, &f),
            |c, r| {
                c.refresh_queued.set(false);
                match r {
                    Ok(v) => c.show(v),
                    Err(e) => c.toast(&util::say(&e)),
                }
            },
        );
    }

    fn refresh_now(self: &Rc<Self>) -> Result<()> {
        let v = Snapshot::read(&mut self.engine.store()?, &self.filter.borrow())?;
        self.show(v);
        Ok(())
    }

    fn show(self: &Rc<Self>, v: Snapshot) {
        // typed on while this was being read
        if v.filter != *self.filter.borrow() {
            self.refresh();
        }
        let ui = self.ui();
        {
            let mut names = self.names.borrow_mut();
            names.clear();
            for (k, l) in &v.entities {
                for e in l {
                    names.insert((k, e.id), e.clone());
                }
            }
        }
        let revs = v.inbox.iter().map(|d| (d.id, d.thumb.clone())).collect();
        // that these are in the inbox is clear from the page they are on
        let marks: Vec<i64> = (self.names.borrow().iter())
            .filter(|((k, _), e)| *k == "tags" && e.inbox)
            .map(|((_, id), _)| *id)
            .collect();
        let rows = (v.inbox.iter())
            .map(|d| {
                let mut d = d.clone();
                d.tags.retain(|t| !marks.contains(t));
                self.doc_row(&d)
            })
            .collect();
        self.inbox.set(rows, revs, &v.root);
        ui.set_inbox_count(v.inbox.len() as i32);
        ui.set_total(v.counts.docs as i32);
        self.show_labels();
        let mut types: Vec<Entity> = self
            .kind("document_types")
            .into_iter()
            .filter(|e| e.count > 0)
            .collect();
        types.sort_by_key(|e| std::cmp::Reverse(e.count));
        ui.set_types(model(
            types
                .iter()
                .take(self.home_length())
                .map(|e| pick_item(e, false))
                .collect(),
        ));
        let rows = v.docs.iter().map(|d| self.doc_row(d)).collect::<Vec<_>>();
        ui.set_doc_count(rows.len() as i32);
        let revs = v.docs.iter().map(|d| (d.id, d.thumb.clone())).collect();
        self.docs.set(rows, revs, &v.root);
        self.show_ticked();
        let chips: Vec<ViewChip> = v
            .views
            .iter()
            .map(|(w, count)| ViewChip {
                id: w.id as i32,
                name: w.name.as_str().into(),
                active: v.filter.view == Some(w.id),
                usable: count.is_some(),
                count: count.unwrap_or(0) as i32,
            })
            .collect();
        // the start page shows those marked for it in the web interface, or the first few
        let marked = v.views.iter().any(|w| w.0.front);
        let front = chips
            .iter()
            .zip(&v.views)
            .filter(|(c, w)| c.usable && (w.0.front || !marked))
            .map(|(c, _)| c.clone());
        ui.set_front_views(model(front.take(self.home_length()).collect()));
        ui.set_views(model(chips));
        self.show_desk(&v.deadlines, &v.recent);
        let desk = self.desk_ui();
        let has = [
            desk.get_home_deadlines() && !v.deadlines.is_empty(),
            desk.get_home_views() && !v.views.is_empty(),
            desk.get_home_types() && ui.get_types().row_count() > 0,
            desk.get_home_recent() && !v.recent.is_empty(),
        ];
        desk.set_home_parts(model(
            (self.home_order().into_iter())
                .filter(|p| has[*p as usize])
                .collect(),
        ));
        ui.set_library_empty(v.counts.docs == 0);
        self.show_filter();

        ui.set_uploads(model(v.uploads.iter().rev().map(upload_row).collect()));
        ui.set_uploads_open((v.counts.uploads + v.counts.failed_uploads) as i32);
        self.show_progress(&self.engine.progress());

        // the open document may have changed
        if let Shown::Doc(id) = self.shown.get() {
            self.load_detail(id);
        }

        let c = &v.counts;
        ui.set_storage(
            format!(
                "{} of {} documents are on this phone, {}.{}",
                c.files,
                c.docs,
                util::human_size(c.bytes as u64),
                if v.storage_full {
                    " Downloads are paused: less than 500 MB of storage is free."
                } else {
                    ""
                }
            )
            .into(),
        );
        ui.set_account(match (&v.server, &v.user) {
            (Some(s), Some(u)) => format!("{u} on {}", s.trim_start_matches("https://")).into(),
            _ => "Not connected to a server".into(),
        });
        self.desk_ui().set_paired(v.door.is_some());
        ui.set_door(
            match (&v.door, &v.door_key) {
                (Some(_), _) if v.pairing => "Pairing is not finished.".into(),
                (Some(d), _) => format!(
                    "Paired: connects without VPN through {}, with a key that only this phone has.",
                    d.trim_start_matches("https://").trim_start_matches("mtls://")
                ),
                (None, Some(k)) => format!(
                    "Protected from end to end: only this phone and the server have the keys to this connection. The server's key is {}.",
                    door::code_of(k)
                ),
                // it could be, but something is in the way
                (None, None) => v.door_note.clone().unwrap_or_default(),
            }
            .into(),
        );
        let last = v.synced.as_deref().map(util::nice_time);
        let line = match (&v.sync_error, &last, &v.server) {
            (_, _, None) => "Not connected to a server".to_string(),
            (Some(e), Some(t), _) => format!("{e} Last synced {t}."),
            (Some(e), None, _) => e.clone(),
            (None, Some(t), _) => format!("Synced {t}"),
            _ => String::new(),
        };
        ui.set_last_sync(line.as_str().into());
        if !ui.get_syncing() {
            ui.set_sync_line(line.into());
        }

        let b = if v.server.is_none() || v.signed_out {
            Banner::SignIn
        } else if v.pairing {
            Banner::Pair
        } else if v.held.is_some() {
            Banner::Held
        } else if let Some((id, _)) = v.notices.first() {
            Banner::Notice(*id)
        } else if v.storage_full {
            Banner::Storage
        } else {
            Banner::None
        };
        self.banner.set(b);
        let (text, action, second) = match b {
            Banner::None => (String::new(), "", ""),
            Banner::SignIn if v.server.is_none() => ("This phone is not connected to a server. Your documents can be read; new ones are kept here.".into(), "Sign in", ""),
            Banner::SignIn => ("The server no longer accepts this phone's sign-in. Everything on the phone is kept.".into(), "Sign in again", ""),
            Banner::Pair => ("This phone is not paired completely. Until then nothing is sent or fetched.".into(), "Finish pairing", ""),
            Banner::Held => {
                let (gone, all) = v.held.unwrap_or_default();
                (
                    format!("{gone} of the {all} documents on this phone are no longer on the server. Nothing was removed here, and the library is not updated until you decide."),
                    "Back up",
                    "Follow server",
                )
            }
            Banner::Notice(_) => (v.notices[0].1.clone(), "OK", ""),
            Banner::Storage => ("Less than 500 MB of storage is free, so no more files are downloaded.".into(), "Settings", ""),
        };
        ui.set_banner(text.into());
        ui.set_banner_action(action.into());
        ui.set_banner_second(second.into());
        ui.set_banner_danger(matches!(b, Banner::Held | Banner::Notice(_)));

        // backup page
        ui.set_backup_ok(v.backup_ok.as_str().into());
        ui.set_backup_error(
            v.backup_error
                .map(|e| format!("The last backup failed: {e}"))
                .unwrap_or_default()
                .into(),
        );
        ui.set_backup_line(if v.backup_ok.is_empty() {
            "None yet".into()
        } else {
            v.backup_ok.lines().next().unwrap_or("").into()
        });
    }

    fn doc_row(&self, d: &whitepaper_mobile_core::store::Doc) -> crate::DocRow {
        let names = self.names.borrow();
        let name = |kind: &'static str, id: Option<i64>| -> SharedString {
            id.and_then(|i| names.get(&(kind, i)))
                .map(|e| e.name.as_str().into())
                .unwrap_or_default()
        };
        crate::DocRow {
            id: d.id as i32,
            title: d.title.as_str().into(),
            who: name("correspondents", d.correspondent),
            date: util::nice_date(&d.created).into(),
            kind: name("document_types", d.document_type),
            snippet: d.snippet.as_str().into(),
            tags: model(
                d.tags
                    .iter()
                    .filter_map(|t| names.get(&("tags", *t)))
                    .take(4)
                    .map(tag)
                    .collect(),
            ),
            thumb: Image::default(),
            has_thumb: false,
            on_phone: d.on_phone,
            keep: d.keep,
            pending: d.pending,
            more: d.more.as_str().into(),
            ticked: false,
        }
    }

    fn name(&self, kind: &'static str, id: Option<i64>, none: &str) -> String {
        match id {
            None => none.into(),
            // a filter for documents without one
            Some(0) => "None".into(),
            Some(i) => self
                .names
                .borrow()
                .get(&(kind, i))
                .map_or(format!("#{i}"), |e| e.name.clone()),
        }
    }
    fn tag_names(&self, l: &[i64], none: &str) -> SharedString {
        if l.is_empty() {
            return none.into();
        }
        l.iter()
            .map(|t| self.name("tags", Some(*t), ""))
            .collect::<Vec<_>>()
            .join(", ")
            .into()
    }

    fn change_filter(self: &Rc<Self>, f: impl FnOnce(&mut Filter)) {
        f(&mut self.filter.borrow_mut());
        self.show_filter();
        self.keep_filter();
        self.refresh();
    }

    /// For the next start, if the user wants that. The search words are not kept.
    fn keep_filter(&self) {
        self.ui().set_filter_reverse(self.filter.borrow().reverse);
        let order = (self.filter.borrow().order, self.filter.borrow().reverse);
        let _ = (self.engine.store()).and_then(|s| s.set_json("order", &order));
        if !self.ui().get_filter_remember() {
            return;
        }
        let f = Filter {
            text: String::new(),
            found: None,
            ..self.filter.borrow().clone()
        };
        if let Ok(f) = serde_json::to_string(&f) {
            let _ = self.engine.store().and_then(|s| s.set("filter", &f));
        }
    }

    /// Forget all other conditions, set this one and show the documents.
    fn show_only(self: &Rc<Self>, set: impl FnOnce(&mut Filter)) {
        self.ui().set_query("".into());
        self.change_filter(|f| {
            *f = Filter {
                order: f.order,
                reverse: f.reverse,
                ..Default::default()
            };
            set(f);
        });
        self.show_dates();
        self.go(Page::Documents);
    }

    /// Show a saved view, or all documents for 0. False if only the server can.
    fn choose_view(self: &Rc<Self>, id: i64) -> bool {
        let usable = id == 0
            || self
                .ui()
                .get_views()
                .iter()
                .any(|v| v.id as i64 == id && v.usable);
        if !usable {
            self.toast(
                "Only the server can tell what is in this view. It comes with the next sync.",
            );
            return false;
        }
        self.show_only(|f| f.view = (id != 0).then_some(id));
        true
    }

    fn show_filter(&self) {
        let (ui, f) = (self.ui(), self.filter.borrow());
        // the view has its own chip
        ui.set_filters((f.active() - f.view.is_some() as usize) as i32);
        let view = f
            .view
            .and_then(|id| ui.get_views().iter().find(|v| v.id as i64 == id));
        ui.set_view_name(match (view, f.view) {
            (Some(v), _) => v.name,
            (None, Some(_)) => "View".into(),
            _ => "All documents".into(),
        });
        ui.set_order_name(
            [
                "Date",
                "Added",
                "Title",
                "Changed",
                "Correspondent",
                "Type",
                "Storage path",
                "Number",
                "Pages",
                "Best match",
            ][f.order as usize]
                .into(),
        );
        ui.set_filter_without(self.tag_names(&f.without, "Any"));
        ui.set_filter_untagged(f.untagged);
        ui.set_filter_tags(self.tag_names(&f.tags, "Any"));
        ui.set_filter_correspondent(self.name("correspondents", f.correspondent, "Any").into());
        ui.set_filter_type(self.name("document_types", f.document_type, "Any").into());
        ui.set_filter_storage(self.name("storage_paths", f.storage_path, "Any").into());
        ui.set_filter_inbox(f.inbox);
        ui.set_filter_on_phone(f.on_phone);
        ui.set_filter_order(f.order as i32);
        let today = util::today();
        let quick = QUICK.iter().find(|q| {
            util::span(q, &today).is_some_and(|(a, b)| (a, b) == (f.from.clone(), f.to.clone()))
        });
        ui.set_filter_quick(quick.copied().unwrap_or("").into());
        drop(f);
        ui.set_filter_field(self.filter_field_name().into());
    }

    /// Write the filter's dates into their fields; not while they are being typed.
    fn show_dates(&self) {
        let f = self.filter.borrow();
        self.ui().set_filter_from(f.from.as_str().into());
        self.ui().set_filter_to(f.to.as_str().into());
    }

    /// All of a kind, by name.
    fn kind(&self, kind: &str) -> Vec<Entity> {
        let mut l: Vec<Entity> = self
            .names
            .borrow()
            .iter()
            .filter(|(k, _)| k.0 == kind)
            .map(|(_, e)| e.clone())
            .collect();
        l.sort_by(|a, b| names::compare(&a.name, &b.name));
        l
    }

    // ---- the calendar ----

    fn day_of(&self, what: &str) -> String {
        let ui = self.ui();
        match what {
            "from" => ui.get_filter_from(),
            "to" => ui.get_filter_to(),
            "edit" => ui.get_edit_date(),
            "file" => self.app.global::<crate::Desk>().get_file_date(),
            "panel" => (self.day_for.borrow().as_ref()).map_or("".into(), |d| d.0.as_str().into()),
            _ => ui.get_scan_date(),
        }
        .to_string()
    }

    fn open_calendar(&self, what: &str) {
        let day = Some(self.day_of(what))
            .filter(|d| util::valid_date(d))
            .unwrap_or_else(util::today);
        let year = day[..4].parse().unwrap_or(2000);
        let month = day[5..7].parse().unwrap_or(1);
        self.month.replace((what.to_string(), year, month));
        self.show_calendar();
        self.ui().set_calendar_open(true);
    }

    fn show_calendar(&self) {
        let (what, y, m) = self.month.borrow().clone();
        let (chosen, today) = (self.day_of(&what), util::today());
        let ui = self.ui();
        ui.set_calendar_title(util::month_name(y, m).into());
        let days = util::calendar(y, m).into_iter().map(|(iso, inside)| Day {
            number: iso[8..].parse().unwrap_or(0),
            inside,
            today: iso == today,
            selected: iso == chosen,
            iso: iso.into(),
        });
        ui.set_calendar_days(model(days.collect()));
    }

    /// A day was tapped, or `clear-…` a field emptied.
    fn pick_day(self: &Rc<Self>, day: &str) {
        let ui = self.ui();
        ui.set_calendar_open(false);
        let (what, day) = match day.strip_prefix("clear-") {
            Some(w) => (w.to_string(), String::new()),
            None if day == "today" => (self.month.borrow().0.clone(), util::today()),
            None => (self.month.borrow().0.clone(), day.to_string()),
        };
        match what.as_str() {
            "from" => self.change_filter(|f| f.from = day),
            "to" => self.change_filter(|f| f.to = day),
            "edit" => ui.set_edit_date(day.into()),
            "panel" => {
                if let Some((_, done)) = self.day_for.take() {
                    done(self, day);
                }
            }
            "file" => {
                self.desk.about.borrow_mut().created = Some(day).filter(|d| !d.is_empty());
                self.show_file_about();
            }
            _ => ui.set_scan_date(day.into()),
        }
        self.show_dates();
    }

    fn show_labels(&self) {
        let ui = self.ui();
        let kind =
            ["tags", "correspondents", "document_types"][ui.get_labels_tab().clamp(0, 2) as usize];
        let mut l = self.kind(kind);
        if self.app.global::<crate::Desk>().get_label_count() {
            l.sort_by_key(|e| std::cmp::Reverse(e.count));
        }
        ui.set_labels(model(l.iter().map(|e| pick_item(e, false)).collect()));
    }

    fn show_scan_about(&self) {
        let (ui, a) = (self.ui(), self.scan_about.borrow());
        ui.set_scan_tags(self.tag_names(&a.tags, "None"));
        ui.set_scan_correspondent(self.name("correspondents", a.correspondent, "None").into());
        ui.set_scan_type(self.name("document_types", a.document_type, "None").into());
    }

    fn open_pick(self: &Rc<Self>, what: &str) {
        let one = |o: Option<i64>| o.into_iter().collect::<Vec<_>>();
        let (what, title, kind, chosen) = {
            let (n, up) = (self.desk.about.borrow(), self.default_about());
            let (f, e, a) = (
                self.filter.borrow(),
                self.edit.borrow(),
                self.scan_about.borrow(),
            );
            match what {
                "filter-tags" => (PickFor::FilterTags, "Tags", "tags", f.tags.clone()),
                "filter-correspondent" => (
                    PickFor::FilterCorrespondent,
                    "Correspondent",
                    "correspondents",
                    one(f.correspondent),
                ),
                "filter-type" => (
                    PickFor::FilterType,
                    "Document type",
                    "document_types",
                    one(f.document_type),
                ),
                "edit-tags" => (PickFor::EditTags, "Tags", "tags", e.1.tags.clone()),
                "edit-correspondent" => (
                    PickFor::EditCorrespondent,
                    "Correspondent",
                    "correspondents",
                    one(e.1.correspondent),
                ),
                "edit-type" => (
                    PickFor::EditType,
                    "Document type",
                    "document_types",
                    one(e.1.document_type),
                ),
                "filter-storage" => (
                    PickFor::FilterStorage,
                    "Storage path",
                    "storage_paths",
                    one(f.storage_path),
                ),
                "file-tags" => (PickFor::FileTags, "Tags", "tags", n.tags.clone()),
                "up-tags" => (PickFor::UpTags, "Tags", "tags", up.tags),
                "filter-without" => (
                    PickFor::FilterWithout,
                    "Without these tags",
                    "tags",
                    f.without.clone(),
                ),
                "receipt-tags" => (PickFor::ReceiptTags, "Tags", "tags", self.receipt_tags()),
                "emergency" => (PickFor::Emergency, "Tag", "tags", vec![]),
                "file-correspondent" | "up-correspondent" => {
                    let file = what == "file-correspondent";
                    let id = if file {
                        n.correspondent
                    } else {
                        up.correspondent
                    };
                    let w = if file {
                        PickFor::FileCorrespondent
                    } else {
                        PickFor::UpCorrespondent
                    };
                    (w, "Correspondent", "correspondents", one(id))
                }
                "file-type" | "up-type" => {
                    let file = what == "file-type";
                    let id = if file {
                        n.document_type
                    } else {
                        up.document_type
                    };
                    let w = if file {
                        PickFor::FileType
                    } else {
                        PickFor::UpType
                    };
                    (w, "Document type", "document_types", one(id))
                }
                "scan-correspondent" => (
                    PickFor::ScanCorrespondent,
                    "Correspondent",
                    "correspondents",
                    one(a.correspondent),
                ),
                "scan-type" => (
                    PickFor::ScanType,
                    "Document type",
                    "document_types",
                    one(a.document_type),
                ),
                _ => (PickFor::ScanTags, "Tags", "tags", a.tags.clone()),
            }
        };
        let ui = self.ui();
        ui.set_pick_title(title.into());
        let many = kind == "tags" && what != PickFor::Emergency;
        // here "None" is a condition of its own, and no condition is chosen by clearing the field
        let filter = matches!(
            what,
            PickFor::FilterCorrespondent | PickFor::FilterType | PickFor::FilterStorage
        );
        ui.set_pick_many(many);
        ui.set_pick_query("".into());
        self.with_store(
            move |s| s.entities(kind),
            move |c, r| {
                let Some(mut all) = c.report(r) else { return };
                // choosing nothing is a choice where a document or filter has at most one
                if !many {
                    all.insert(
                        0,
                        Entity {
                            id: 0,
                            name: if filter { "Without one" } else { "None" }.into(),
                            color: String::new(),
                            count: 0,
                            inbox: false,
                        },
                    );
                }
                *c.pick.borrow_mut() = Some(Pick { what, all, chosen });
                c.show_pick();
                c.ui().set_pick_open(true);
            },
        );
    }

    fn show_pick(&self) {
        let ui = self.ui();
        let q = ui.get_pick_query().to_lowercase();
        if let Some(p) = &*self.pick.borrow() {
            let items = p
                .all
                .iter()
                .filter(|e| e.name.to_lowercase().contains(q.trim()))
                .map(|e| {
                    let none = e.id == 0
                        && p.chosen.is_empty()
                        && !matches!(
                            p.what,
                            PickFor::Panel
                                | PickFor::FilterCorrespondent
                                | PickFor::FilterType
                                | PickFor::FilterStorage
                        );
                    pick_item(e, p.chosen.contains(&e.id) || none)
                })
                .collect();
            ui.set_pick_items(model(items));
            // not for filters, where a new one would match nothing, and not for storage paths
            let creates = !matches!(
                p.what,
                PickFor::Panel
                    | PickFor::FilterWithout
                    | PickFor::FilterTags
                    | PickFor::FilterCorrespondent
                    | PickFor::FilterType
                    | PickFor::FilterStorage
            );
            let name = ui.get_pick_query().trim().to_string();
            let exists = p
                .all
                .iter()
                .any(|e| e.name.to_lowercase() == name.to_lowercase());
            ui.set_pick_new(if creates && !exists {
                name.into()
            } else {
                "".into()
            });
        }
    }

    /// Make what was typed on the server, and choose it.
    fn create_pick(self: &Rc<Self>) {
        let kind = match self.pick.borrow().as_ref().map(|p| p.what) {
            Some(
                PickFor::EditTags
                | PickFor::ScanTags
                | PickFor::FileTags
                | PickFor::UpTags
                | PickFor::ReceiptTags
                | PickFor::Emergency,
            ) => "tags",
            Some(
                PickFor::EditCorrespondent
                | PickFor::ScanCorrespondent
                | PickFor::FileCorrespondent
                | PickFor::UpCorrespondent,
            ) => "correspondents",
            Some(PickFor::EditType | PickFor::ScanType | PickFor::FileType | PickFor::UpType) => {
                "document_types"
            }
            _ => return,
        };
        if self.phone.network().is_none() {
            return self.toast("Creating something new needs a connection to the server.");
        }
        let ui = self.ui();
        let name = ui.get_pick_new().to_string();
        ui.set_pick_busy(true);
        let e = self.engine.clone();
        std::thread::spawn(wrap(
            move || e.create(kind, &name).map(|id| (id, name)),
            move |c, r| {
                let ui = c.ui();
                ui.set_pick_busy(false);
                match r {
                    Ok((id, name)) => {
                        let e = Entity {
                            id,
                            name,
                            color: String::new(),
                            count: 0,
                            inbox: false,
                        };
                        // known by name at once, not only after the next look into the database
                        c.names.borrow_mut().insert((kind, id), e.clone());
                        if let Some(p) = &mut *c.pick.borrow_mut() {
                            p.all.push(e);
                        }
                        ui.set_pick_query("".into());
                        c.toggle_pick(id);
                    }
                    Err(e) => c.toast(&e.to_string()),
                }
            },
        ));
    }

    fn toggle_pick(self: &Rc<Self>, id: i64) {
        let many = self.ui().get_pick_many();
        if let Some(p) = &mut *self.pick.borrow_mut() {
            let filter = matches!(
                p.what,
                PickFor::Panel
                    | PickFor::FilterCorrespondent
                    | PickFor::FilterType
                    | PickFor::FilterStorage
            );
            if !many {
                p.chosen = if id == 0 && !filter { vec![] } else { vec![id] };
            } else if let Some(i) = p.chosen.iter().position(|x| *x == id) {
                p.chosen.remove(i);
            } else {
                p.chosen.push(id);
            }
        }
        if many {
            self.show_pick()
        } else {
            self.close_pick(true)
        }
    }

    fn close_pick(self: &Rc<Self>, apply: bool) {
        self.ui().set_pick_open(false);
        let chosen = self.boards.chosen.take();
        let Some(p) = self.pick.borrow_mut().take().filter(|_| apply) else {
            return;
        };
        let one = p.chosen.first().copied();
        match p.what {
            PickFor::FilterTags => self.change_filter(|f| f.tags = p.chosen),
            PickFor::FilterCorrespondent => self.change_filter(|f| f.correspondent = one),
            PickFor::FilterType => self.change_filter(|f| f.document_type = one),
            PickFor::EditTags => self.edit.borrow_mut().1.tags = p.chosen,
            PickFor::EditCorrespondent => self.edit.borrow_mut().1.correspondent = one,
            PickFor::EditType => self.edit.borrow_mut().1.document_type = one,
            PickFor::ScanTags => self.scan_about.borrow_mut().tags = p.chosen,
            PickFor::ScanCorrespondent => self.scan_about.borrow_mut().correspondent = one,
            PickFor::ScanType => self.scan_about.borrow_mut().document_type = one,
            PickFor::FilterStorage => self.change_filter(|f| f.storage_path = one),
            PickFor::FileTags => self.desk.about.borrow_mut().tags = p.chosen,
            PickFor::FileCorrespondent => self.desk.about.borrow_mut().correspondent = one,
            PickFor::FileType => self.desk.about.borrow_mut().document_type = one,
            PickFor::UpTags => self.change_defaults(|a, _| a.tags = p.chosen),
            PickFor::UpCorrespondent => self.change_defaults(|a, _| a.correspondent = one),
            PickFor::UpType => self.change_defaults(|a, _| a.document_type = one),
            PickFor::ReceiptTags => self.change_defaults(|_, r| *r = p.chosen),
            PickFor::Emergency => self.set_emergency_tag(one),
            PickFor::FilterWithout => self.change_filter(|f| f.without = p.chosen),
            PickFor::Panel => {
                if let Some(f) = chosen {
                    f(self, p.chosen);
                }
                return;
            }
        }
        self.show_file_about();
        self.show_edit();
        self.show_scan_about();
    }

    // ---- one document ----

    fn open_doc(self: &Rc<Self>, id: i64) {
        self.shown.set(Shown::Doc(id));
        let ui = self.ui();
        self.reset_view();
        ui.set_doc_is_upload(false);
        ui.set_doc_tab(0);
        self.load_detail(id);
        ui.set_page(Page::Document);
        self.show_place(id);
        self.fetch_and_show(id);
        self.look_closer(id);
    }

    fn reset_view(&self) {
        let ui = self.ui();
        self.pages.close();
        ui.set_view_problem("".into());
        ui.set_view_text(Default::default());
        ui.set_view_loading(true);
    }

    fn fetch_and_show(self: &Rc<Self>, id: i64) {
        let e = self.engine.clone();
        // a thread of its own: it may download, and the others go on
        let job = wrap(
            move || -> Result<(PathBuf, String), NetError> {
                let p = e.open(id)?;
                let mime = e.store()?.outside_name(id)?.1;
                Ok((p, mime))
            },
            move |c, r| {
                if c.shown.get() != Shown::Doc(id) {
                    return;
                }
                match r {
                    Ok((p, mime)) => {
                        c.pages.show(p, mime);
                        c.load_detail(id);
                    }
                    Err(e) => {
                        let ui = c.ui();
                        ui.set_view_loading(false);
                        ui.set_view_problem(match e {
                            NetError::Offline(_) => "This file is not on this phone, and there is no connection to the server. Its details and text are here.".into(),
                            e => e.to_string().into(),
                        });
                    }
                }
            },
        );
        std::thread::spawn(job);
    }

    fn load_detail(self: &Rc<Self>, id: i64) {
        self.with_store(
            move |s| s.detail(id),
            move |c, r| {
                if c.shown.get() != Shown::Doc(id) {
                    return;
                }
                match r {
                    Ok(Some(d)) => c.show_detail(d),
                    Ok(None) => {
                        // removed on the server meanwhile
                        if matches!(c.ui().get_page(), Page::Document | Page::Edit) {
                            c.toast("This document is no longer on the server.");
                            c.pages.close();
                            c.shown.set(Shown::Nothing);
                            c.go(c.tab.get());
                        }
                    }
                    Err(e) => c.toast(&util::say(&e)),
                }
            },
        );
    }

    fn show_detail(&self, d: DocDetail) {
        let ui = self.ui();
        ui.set_doc_title(d.doc.title.as_str().into());
        ui.set_doc_text(if d.content.trim().is_empty() {
            pieces("No text was recognised in this document.")
        } else {
            pieces(&d.content)
        });
        ui.set_doc_keep(d.doc.keep);
        ui.set_doc_on_phone(d.doc.on_phone);
        ui.set_doc_can_change(d.can_change);
        let names = self.names.borrow();
        let inbox = d
            .doc
            .tags
            .iter()
            .any(|t| names.get(&("tags", *t)).is_some_and(|e| e.inbox));
        ui.set_doc_in_inbox(inbox && d.can_change);
        ui.set_doc_tags(fresh(
            ui.get_doc_tags(),
            d.doc
                .tags
                .iter()
                .filter_map(|t| names.get(&("tags", *t)))
                .map(tag)
                .collect(),
        ));
        drop(names);
        let mut facts = vec![
            ("Title".to_string(), d.doc.title.clone()),
            ("Date".into(), util::nice_date(&d.doc.created)),
            (
                "Correspondent".into(),
                self.name("correspondents", d.doc.correspondent, "–"),
            ),
            (
                "Document type".into(),
                self.name("document_types", d.doc.document_type, "–"),
            ),
        ];
        facts.push((
            "Storage path".into(),
            self.name("storage_paths", d.raw["storage_path"].as_i64(), "–"),
        ));
        if let Some(n) = d.doc.asn {
            facts.push(("Archive serial number".into(), n.to_string()));
        }
        facts.extend(d.custom_fields.iter().cloned());
        facts.push(("File".into(), d.file_name.clone()));
        if let Some(p) = d.pages {
            facts.push(("Pages".into(), p.to_string()));
        }
        facts.push(("Added".into(), util::nice_time(&d.doc.added)));
        facts.push((
            "On this phone".into(),
            d.size
                .map_or("Only details and text".into(), util::human_size),
        ));
        facts.retain(|(_, v)| v != "–");
        ui.set_doc_facts(fresh(
            ui.get_doc_facts(),
            facts
                .into_iter()
                .map(|(n, v)| Pair {
                    name: n.into(),
                    value: v.into(),
                    id: 0,
                })
                .collect(),
        ));
        ui.set_doc_notes(fresh(
            ui.get_doc_notes(),
            d.notes
                .iter()
                .map(|n| Pair {
                    id: n.id as i32,
                    name: n.text.as_str().into(),
                    value: match (n.pending, n.user.as_str()) {
                        (true, _) => "Not sent yet".into(),
                        (_, "") => util::nice_time(&n.created).into(),
                        (_, u) => format!("{u}, {}", util::nice_time(&n.created)).into(),
                    },
                })
                .collect(),
        ));
        *self.detail.borrow_mut() = Some(d);
        self.show_suggestions();
        self.show_proposal();
        self.show_working();
    }

    fn toggle_keep(self: &Rc<Self>) {
        let Shown::Doc(id) = self.shown.get() else {
            return;
        };
        let keep = !self.ui().get_doc_keep();
        self.with_store(
            move |s| s.set_keep(id, keep),
            move |c, r| {
                if c.report(r).is_some() {
                    c.toast(if keep {
                        "Always kept on this phone."
                    } else {
                        "No longer marked to be kept."
                    });
                }
            },
        );
    }

    fn hand_over(self: &Rc<Self>, share: bool) {
        let shown = self.shown.get();
        self.with_store(
            move |s| {
                let (from, name, mime) = match shown {
                    Shown::Doc(id) => {
                        let (n, m) = s.outside_name(id)?;
                        (
                            s.file(id, "view")
                                .context("This file is not on this phone.")?,
                            n,
                            m,
                        )
                    }
                    Shown::Upload(id) => {
                        let u = s.upload(id)?.context("This upload is gone.")?;
                        (u.path, u.name, u.mime)
                    }
                    Shown::Preview(letter) => (
                        s.dir.join("preview.pdf"),
                        if letter { "Letter.pdf" } else { "Memo.pdf" }.into(),
                        "application/pdf".into(),
                    ),
                    Shown::Nothing => return Err(anyhow!("Nothing is open.")),
                };
                // a copy under its own name: the other app gets this file and no way to any other
                let dir = s.dir.join("share");
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir)?;
                let to = dir.join(&name);
                std::fs::copy(from, &to)?;
                Ok((to, name, mime))
            },
            move |c, r| match r.and_then(|(p, n, m)| c.phone.hand_over(&p, &n, &m, share)) {
                Ok(()) => {}
                Err(e) => c.toast(&util::say(&e)),
            },
        );
    }

    /// Take the inbox tags off a document.
    fn reviewed(self: &Rc<Self>, id: i64) {
        let inbox: Vec<i64> = self
            .kind("tags")
            .iter()
            .filter(|e| e.inbox)
            .map(|e| e.id)
            .collect();
        self.with_store(
            move |s| {
                let before = s.detail(id)?.context("This document is gone.")?.doc.tags;
                let rest: Vec<i64> = before
                    .iter()
                    .copied()
                    .filter(|t| !inbox.contains(t))
                    .collect();
                s.edit_tags(id, &rest)?;
                Ok(before)
            },
            move |c, r| {
                let Some(before) = c.report(r) else { return };
                // the open one is finished: on to the next
                if c.ui().get_page() == Page::Document && c.tab.get() == Page::Inbox {
                    c.back();
                }
                c.toast_with("Removed from the inbox.", "Undo", move |c| {
                    c.with_store(move |s| s.edit_tags(id, &before), |c, r| c.after_edit(r));
                });
                c.reschedule();
                c.sync_soon();
            },
        );
    }

    fn delete_doc(self: &Rc<Self>) {
        let Shown::Doc(id) = self.shown.get() else {
            return;
        };
        let remove = move |c: &Rc<Ctl>| {
            c.pages.close();
            c.shown.set(Shown::Nothing);
            c.go(c.tab.get());
            c.with_store(move |s| s.delete_doc(id), |c, r| c.after_edit(r));
        };
        if (self.engine.store()).is_ok_and(|s| !s.flag("ask_trash", true)) {
            remove(self);
            return self.toast("Moved to the trash.");
        }
        self.ask(
            "Move to trash?",
            "The document can be brought back from the trash, in the settings.",
            "Move to trash",
            true,
            remove,
        );
    }

    fn after_edit(self: &Rc<Self>, r: Result<()>) {
        if self.report(r).is_some() {
            self.reschedule();
            self.sync(false);
        }
    }

    fn add_note(self: &Rc<Self>, t: String) {
        if let Shown::Doc(id) = self.shown.get()
            && !t.trim().is_empty()
        {
            self.with_store(move |s| s.add_note(id, &t), |c, r| c.after_edit(r));
        }
    }

    fn start_edit(self: &Rc<Self>) {
        let Some((d, raw)) =
            (self.detail.borrow().as_ref()).map(|d| (d.doc.clone(), d.raw.clone()))
        else {
            return;
        };
        let e = Edit {
            storage_path: raw["storage_path"].as_i64(),
            asn: d.asn.map(|n| n.to_string()).unwrap_or_default(),
            fields: (raw["custom_fields"].as_array().into_iter().flatten())
                .filter_map(|f| Some((f["field"].as_i64()?, papers::typed_text(&f["value"]))))
                .collect(),
            doc: d.id,
            title: d.title,
            date: d.created,
            correspondent: d.correspondent,
            document_type: d.document_type,
            tags: d.tags,
        };
        let ui = self.ui();
        ui.set_edit_title(e.title.as_str().into());
        ui.set_edit_date(e.date.as_str().into());
        ui.set_edit_error("".into());
        *self.edit.borrow_mut() = (e.clone(), e);
        self.show_edit();
        ui.set_page(Page::Edit);
    }

    fn show_edit(&self) {
        let (ui, e) = (self.ui(), self.edit.borrow());
        ui.set_edit_correspondent(
            self.name("correspondents", e.1.correspondent, "None")
                .into(),
        );
        ui.set_edit_type(
            self.name("document_types", e.1.document_type, "None")
                .into(),
        );
        ui.set_edit_tags(self.tag_names(&e.1.tags, "None"));
        drop(e);
        self.show_edit_more();
    }

    /// The fields as they are on the screen.
    fn edited(&self) -> (Edit, Edit) {
        let (old, mut new) = self.edit.borrow().clone();
        new.title = self.ui().get_edit_title().trim().to_string();
        new.date = self.ui().get_edit_date().trim().to_string();
        new.tags.sort();
        (old, new)
    }

    fn edit_differs(&self) -> bool {
        let (o, n) = self.edited();
        (
            o.title,
            o.date,
            o.correspondent,
            o.document_type,
            ids(&o.tags),
            (o.storage_path, o.asn, o.fields),
        ) != (
            n.title,
            n.date,
            n.correspondent,
            n.document_type,
            ids(&n.tags),
            (n.storage_path, n.asn, n.fields),
        )
    }

    fn save_edit(self: &Rc<Self>, next: bool) {
        let (o, n) = self.edited();
        let ui = self.ui();
        if n.title.is_empty() {
            return ui.set_edit_error("The title must not be empty.".into());
        }
        if !util::valid_date(&n.date) {
            return ui.set_edit_error("The date must look like 2026-12-31.".into());
        }
        let mut f = Map::new();
        if o.title != n.title {
            f.insert(
                "title".into(),
                n.title.chars().take(128).collect::<String>().into(),
            );
        }
        if o.date != n.date {
            f.insert("created".into(), n.date.into());
        }
        if o.correspondent != n.correspondent {
            f.insert("correspondent".into(), n.correspondent.into());
        }
        if o.document_type != n.document_type {
            f.insert("document_type".into(), n.document_type.into());
        }
        if o.storage_path != n.storage_path {
            f.insert("storage_path".into(), n.storage_path.into());
        }
        if o.asn.trim() != n.asn.trim() {
            let v = match n.asn.trim() {
                "" => Value::Null,
                t => match t.parse::<u32>() {
                    Ok(n) => n.into(),
                    Err(_) => {
                        return ui.set_edit_error(
                            "The archive serial number must be a whole number.".into(),
                        );
                    }
                },
            };
            f.insert("archive_serial_number".into(), v);
        }
        if o.fields != n.fields {
            match self.edited_fields(&n.fields) {
                Ok(v) => {
                    f.insert("custom_fields".into(), v);
                }
                Err(e) => return ui.set_edit_error(e.into()),
            }
        }
        ui.set_page(Page::Document);
        let after = next.then(|| self.neighbour(n.doc, 1)).flatten();
        let marks: Vec<i64> = self
            .kind("tags")
            .iter()
            .filter(|e| e.inbox)
            .map(|e| e.id)
            .collect();
        self.with_store(
            move |s| {
                if !f.is_empty() {
                    s.edit_fields(n.doc, f)?;
                }
                // against what the document has now, not what it had when the page was opened
                let now = s.detail(n.doc)?.map(|d| d.doc.tags).unwrap_or_default();
                let mut tags: Vec<i64> = now
                    .into_iter()
                    .filter(|t| !o.tags.contains(t) || n.tags.contains(t))
                    .collect();
                if s.flag("save_reviews", false) {
                    tags.retain(|t| !marks.contains(t));
                }
                tags.extend(n.tags.iter().filter(|t| !o.tags.contains(t)));
                s.edit_tags(n.doc, &tags)
            },
            move |c, r| {
                c.after_edit(r);
                if let Some(id) = after {
                    c.open_doc(id);
                }
            },
        );
    }

    // ---- scanning ----

    fn photograph(self: &Rc<Self>, replace: Option<i64>) {
        self.errand();
        let r = self
            .engine
            .store()
            .and_then(|s| s.start_capture(replace))
            .and_then(|p| {
                let what = if replace.is_some() {
                    Shot::Page
                } else {
                    Shot::Pages
                };
                self.phone.take_photo(&p, what)
            });
        if let Err(e) = r {
            self.toast(&util::say(&e));
        }
    }

    fn take_over_photo(self: &Rc<Self>) {
        let e = self.engine.clone();
        // before the thread is done: the button must not be pressed again meanwhile
        let pending = e.store().is_ok_and(|s| s.get("capture").is_some());
        if !pending {
            return;
        }
        if e.store().is_ok_and(|s| s.flag("capture_receipt", false)) {
            return self.take_receipt();
        }
        self.ui().set_scan_busy(true);
        self.next_photo(true);
    }

    /// The scanner may have taken several: one after the other, so that each page shows at once.
    fn next_photo(self: &Rc<Self>, first: bool) {
        let e = self.engine.clone();
        self.pictures.run(
            move || e.store().and_then(|mut s| s.finish_capture()),
            move |c, r| {
                let more = !matches!(r, Ok(None));
                match r {
                    Ok(Some(_)) => {
                        // later the user may have gone on to another page
                        if first && c.ui().get_page() != Page::Connect {
                            c.ui().set_page(Page::Scan);
                        }
                    }
                    Ok(None) => c.ui().set_scan_busy(false),
                    Err(e) => c.toast(&format!("The photo cannot be used: {}", util::say(&e))),
                }
                c.load_scan();
                if more {
                    c.next_photo(false);
                }
            },
        );
    }

    fn scan_change(self: &Rc<Self>, f: impl FnOnce(&mut Store) -> Result<()> + Send + 'static) {
        self.with_store(f, |c, r| {
            if let Err(e) = r {
                c.toast(&util::say(&e));
            }
            c.load_scan();
        });
    }

    fn load_scan(self: &Rc<Self>) {
        self.with_store(
            |s| s.scan_pages(),
            |c, r| {
                let Ok(pages) = r else { return };
                let (rows, known) = &c.scan_models;
                // pictures of unchanged pages stay
                let old: HashMap<i32, ScanPage> = rows.iter().map(|r| (r.id, r)).collect();
                let mut new = vec![];
                for p in &pages {
                    let same = known.borrow().get(&p.id) == Some(p);
                    match old.get(&(p.id as i32)).filter(|r| same && r.ready) {
                        Some(r) => new.push(r.clone()),
                        None => {
                            new.push(ScanPage {
                                id: p.id as i32,
                                ..Default::default()
                            });
                            let (id, p) = (p.id as i32, p.clone());
                            c.pictures.run(
                                move || scan::render(&p, 500).map(|i| to_buffer(&i.into_rgba8())),
                                move |c, r| {
                                    let rows = &c.scan_models.0;
                                    let at = rows.iter().position(|r| r.id == id);
                                    if let (Some(i), Ok(b)) = (at, r) {
                                        rows.set_row_data(
                                            i,
                                            ScanPage {
                                                id,
                                                picture: Image::from_rgba8(b),
                                                ready: true,
                                            },
                                        );
                                    }
                                },
                            );
                        }
                    }
                }
                *known.borrow_mut() = pages.into_iter().map(|p| (p.id, p)).collect();
                rows.set_vec(new);
                c.number_corner_page();
                c.show_scan_about();
            },
        );
    }

    fn save_scan(self: &Rc<Self>) {
        let ui = self.ui();
        let day = ui.get_scan_date().trim().to_string();
        if !day.is_empty() && !util::valid_date(&day) {
            return self.toast("The date must look like 2026-12-31, or stay empty.");
        }
        ui.set_scan_busy(true);
        let about = About {
            created: Some(day).filter(|d| !d.is_empty()),
            ..self.scan_about.borrow().clone()
        };
        let (e, title) = (self.engine.clone(), ui.get_scan_title().to_string());
        self.pictures.run(
            move || e.store().and_then(|mut s| s.save_scan(&title, &about)),
            |c, r| {
                let ui = c.ui();
                ui.set_scan_busy(false);
                match r {
                    Ok(_) => {
                        ui.set_scan_title(default_scan_title().into());
                        c.scan_about.replace(c.default_about());
                        ui.set_scan_date("".into());
                        ui.set_page(Page::Uploads);
                        if c.phone.network().is_none() {
                            c.toast("Saved. It is uploaded as soon as there is a connection.");
                        }
                        c.refresh();
                        c.reschedule();
                        c.sync(false);
                    }
                    Err(e) => c.toast(&format!("The scan was not saved: {}", util::say(&e))),
                }
                c.load_scan();
            },
        );
    }

    fn open_corners(self: &Rc<Self>, id: i64) {
        let Some(p) = self.scan_models.1.borrow().get(&id).cloned() else {
            return;
        };
        let ui = self.ui();
        ui.set_corner_photo(Image::default());
        ui.set_corner_tab(0);
        ui.set_corner_look(match p.look {
            scan::Look::Color => 0,
            scan::Look::Gray => 1,
            scan::Look::BlackWhite => 2,
            scan::Look::Photo => 3,
        });
        ui.set_corner_smooth(p.smooth);
        let corners = p.corners;
        *self.corner.borrow_mut() = Some(p.clone());
        self.set_corners(corners);
        self.number_corner_page();
        ui.set_page(Page::Corners);
        self.pictures.run(
            move || render::thumbnail(&p.photo, 1200).map(|i| to_buffer(&i)),
            move |c, r| match r {
                Ok(b) => c.ui().set_corner_photo(Image::from_rgba8(b)),
                Err(e) => c.toast(&util::say(&e)),
            },
        );
    }

    /// Which page of the scan is open.
    fn number_corner_page(&self) {
        let rows = &self.scan_models.0;
        let id = self.corner.borrow().as_ref().map(|p| p.id as i32);
        if let Some(i) = rows.iter().position(|r| Some(r.id) == id) {
            self.ui().set_corner_number(i as i32 + 1);
            self.ui().set_corner_count(rows.row_count() as i32);
        }
    }

    fn set_corners(&self, k: scan::Corners) {
        self.ui()
            .set_corners(model(k.iter().map(|p| Corner { x: p.0, y: p.1 }).collect()));
    }

    fn find_corners(self: &Rc<Self>) {
        let Some(p) = self.corner.borrow().clone() else {
            return;
        };
        self.pictures.run(
            move || scan::load(&p.photo).map(|i| scan::detect(&i)),
            |c, r| match r {
                Ok(Some(k)) => c.set_corners(k),
                Ok(None) => c.toast("No sheet found. Move the corners by hand."),
                Err(e) => c.toast(&util::say(&e)),
            },
        );
    }

    /// The page as set on the screen, or `None` if the corners are crossed.
    fn corner_page(&self) -> Option<scan::Page> {
        let mut p = self.corner.borrow().clone()?;
        let k: Vec<(f32, f32)> = self.ui().get_corners().iter().map(|c| (c.x, c.y)).collect();
        p.corners = k.try_into().ok()?;
        p.look = [
            scan::Look::Color,
            scan::Look::Gray,
            scan::Look::BlackWhite,
            scan::Look::Photo,
        ][self.ui().get_corner_look().clamp(0, 3) as usize];
        p.smooth = self.ui().get_corner_smooth();
        scan::usable(&p.corners).then_some(p)
    }

    fn show_corner_tab(self: &Rc<Self>, tab: i32) {
        let ui = self.ui();
        ui.set_corner_tab(tab);
        if tab != 1 {
            return;
        }
        if ui.get_corner_server() {
            return self.show_cut();
        }
        let Some(p) = self.corner_page() else {
            ui.set_corner_tab(0);
            return self
                .toast("The corners cross each other. Move them to the corners of the sheet.");
        };
        ui.set_corner_ready(false);
        let job = self.corner_job.get() + 1;
        self.corner_job.set(job);
        self.pictures.run(
            move || scan::render(&p, 1200).map(|i| to_buffer(&i.into_rgba8())),
            move |c, r| {
                if c.corner_job.get() != job {
                    return;
                }
                match r {
                    Ok(b) => {
                        c.ui().set_corner_result(Image::from_rgba8(b));
                        c.ui().set_corner_ready(true);
                    }
                    Err(e) => c.toast(&util::say(&e)),
                }
            },
        );
    }

    fn save_corners(self: &Rc<Self>) {
        let Some(p) = self.corner_page() else {
            return self
                .toast("The corners cross each other. Move them to the corners of the sheet.");
        };
        self.ui().set_page(Page::Scan);
        self.scan_change(move |s| s.set_scan_page(&p));
    }

    // ---- uploads ----

    fn open_upload(self: &Rc<Self>, id: i64) {
        self.with_store(
            move |s| s.upload(id),
            move |c, r| {
                let Some(Some(u)) = c.report(r) else { return };
                match (u.state.as_str(), u.doc) {
                    ("done", Some(doc))
                        if c.engine
                            .store()
                            .is_ok_and(|s| s.detail(doc).is_ok_and(|d| d.is_some())) =>
                    {
                        c.open_doc(doc)
                    }
                    ("done", _) => {
                        c.toast("The document is on the server and comes with the next sync.")
                    }
                    _ => {
                        c.shown.set(Shown::Upload(id));
                        let ui = c.ui();
                        c.reset_view();
                        ui.set_doc_is_upload(true);
                        ui.set_doc_on_phone(true);
                        ui.set_doc_tab(0);
                        ui.set_doc_title(u.name.as_str().into());
                        ui.set_page(Page::Document);
                        c.pages.show(u.path, u.mime);
                    }
                }
            },
        );
    }

    fn remove_upload(self: &Rc<Self>, id: i64) {
        self.with_store(move |s| s.upload(id), move |c, r| {
            let Some(Some(u)) = c.report(r) else { return };
            let remove = move |c: &Rc<Ctl>| {
                c.with_store(move |s| s.remove_upload(id), |c, r| {
                    c.report(r);
                    c.reschedule();
                })
            };
            if u.state == "done" {
                remove(c);
            } else {
                c.ask("Remove this upload?", &format!("“{}” has not reached the library and is deleted from this phone's queue.", u.name), "Remove", true, remove);
            }
        });
    }

    // ---- sync ----

    fn waiting(&self) -> bool {
        self.engine
            .store()
            .and_then(|s| s.counts())
            .is_ok_and(|n| n.uploads + n.edits > 0)
    }

    fn reschedule(&self) {
        let backups = places::dirs(&places::base(&self.engine.dir))
            .iter()
            .any(|d| {
                Store::open(d).is_ok_and(|s| s.get("backup_every").is_some_and(|e| e != "off"))
            });
        self.phone.schedule(self.waiting(), backups);
        let hours = self
            .engine
            .store()
            .ok()
            .and_then(|s| s.get("sync_every")?.parse().ok())
            .unwrap_or(6);
        self.phone.refresh_every(hours);
    }

    /// What was done here is always sent; whether to look for news by itself is a setting.
    fn sync_if_wanted(self: &Rc<Self>) {
        let wanted = (self.engine.store()).is_ok_and(|s| s.flag("sync_start", true));
        if wanted || self.waiting() {
            self.sync_soon();
        }
    }

    /// Opening the app and a new connection often come together: one sync is enough.
    fn sync_soon(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        self.soon.start(
            TimerMode::SingleShot,
            Duration::from_millis(400),
            move || {
                if let Some(c) = w.upgrade()
                    && c.phone.network().is_some()
                {
                    c.sync(false);
                }
            },
        );
    }

    /// The network says nothing when only the server was away, so look now and then, but only for
    /// work that is due, and less and less often while it fails.
    fn on_tick(self: &Rc<Self>) {
        let due = self
            .engine
            .store()
            .and_then(|s| s.work_due())
            .unwrap_or(false);
        if due
            && util::unix_now() >= self.pause.get().1
            && self.phone.network().is_some()
            && !self.engine.progress().running
        {
            self.sync(false);
        }
    }

    pub fn sync(self: &Rc<Self>, asked: bool) {
        let Some(conn) = self.phone.network() else {
            if asked {
                self.toast("There is no connection. Everything on this phone still works.");
            }
            return;
        };
        let e = self.engine.clone();
        std::thread::spawn(wrap(
            move || e.sync(conn),
            move |c, r| {
                c.refresh();
                c.reschedule();
                if let Ok(s) = c.engine.store() {
                    desk::tell(&s, &*c.phone);
                }
                match &r {
                    Some(Outcome::Failed(_)) => {
                        let n = c.pause.get().0;
                        c.pause.set((n + 1, util::unix_now() + (30 << n.min(5))));
                    }
                    Some(_) => c.pause.set((0, 0)),
                    None => {}
                }
                match r {
                    // the banner says so, with a button to sign in
                    Some(Outcome::Failed(NetError::SignIn(_))) => {}
                    Some(Outcome::Failed(e)) if asked && e != NetError::Cancelled => {
                        c.toast(&e.to_string())
                    }
                    Some(Outcome::Failed(NetError::Certificate(_))) => {
                        c.toast("The server's certificate changed. Sign in again to check it.")
                    }
                    Some(Outcome::Failed(e @ (NetError::WrongServer | NetError::Gate(_)))) => {
                        c.toast(&e.to_string())
                    }
                    _ => {}
                }
            },
        ));
    }

    pub fn show_progress(self: &Rc<Self>, p: &Progress) {
        let ui = self.ui();
        let was = ui.get_syncing();
        ui.set_syncing(p.running);
        if p.running {
            // a first sync takes long: show what is there after each step and every few files
            let step = (p.what.clone(), p.done / 25);
            if *self.step.borrow() != step {
                self.step.replace(step);
                self.refresh();
            }
            let n = if p.total > 0 {
                format!("{} {} of {}", p.what, p.done.min(p.total), p.total)
            } else {
                p.what.clone()
            };
            ui.set_sync_line(n.into());
            ui.set_sync_share(if p.total > 0 {
                p.done as f32 / p.total as f32
            } else {
                -1.0
            });
        } else if was {
            ui.set_sync_line(ui.get_last_sync());
        }
        if let Some((id, share)) = p.upload {
            let m = ui.get_uploads();
            if let Some(i) = m.iter().position(|u| u.id as i64 == id)
                && let Some(mut r) = m.row_data(i)
            {
                r.state = UploadState::Sending;
                r.progress = share;
                r.detail = format!("Sending, {:.0} %", share * 100.0).into();
                m.set_row_data(i, r);
            }
        }
    }

    fn banner_action(self: &Rc<Self>, first: bool) {
        match self.banner.get() {
            Banner::SignIn => self.show_connect(),
            Banner::Pair => self.show_pairing(),
            Banner::Held if first => self.go(Page::Backup),
            Banner::Held => self.ask(
                "Follow the server?",
                "Documents that are no longer on the server are removed from this phone. If the server lost them, make a backup first.",
                "Remove them",
                true,
                |c| c.with_store(|s| s.set("follow_server", "1"), |c, r| {
                    c.report(r);
                    c.sync(true);
                }),
            ),
            Banner::Notice(id) => self.with_store(move |s| s.dismiss_notice(id), |c, r| {
                c.report(r);
            }),
            Banner::Storage => self.go(Page::Settings),
            Banner::None => {}
        }
    }

    // ---- account ----

    fn show_connect(&self) {
        let ui = self.ui();
        if let Ok(s) = self.engine.store() {
            ui.set_server(
                s.get("server")
                    .or(s.get("last_server"))
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_user(s.get("user").unwrap_or_default().into());
        }
        ui.set_password("".into());
        ui.set_code("".into());
        ui.set_code_needed(false);
        ui.set_connect_error("".into());
        ui.set_pair_code("".into());
        ui.set_page(Page::Connect);
    }

    /// The second half of signing in to a server with a port for paired phones.
    fn show_pairing(&self) {
        let ui = self.ui();
        let code = self.engine.pairing_code().unwrap_or_default();
        let parts: Vec<&str> = (0..code.len())
            .step_by(4)
            .filter_map(|i| code.get(i..i + 4))
            .collect();
        ui.set_pair_code(parts.join("-").into());
        ui.set_pair_answer("".into());
        ui.set_connect_error("".into());
        ui.set_page(Page::Connect);
    }

    fn finish_pairing(self: &Rc<Self>) {
        let ui = self.ui();
        match self.engine.finish_pairing(&ui.get_pair_answer()) {
            Ok(true) => {
                ui.set_pair_code("".into());
                ui.set_connect_error("".into());
                self.go(Page::Home);
                self.refresh();
                self.reschedule();
                self.sync(true);
            }
            Ok(false) => ui.set_connect_error("This is not the number the server shows for this phone. If the server does not accept the code, do not go on: something in between may have exchanged the keys.".into()),
            Err(e) => ui.set_connect_error(util::say(&e).into()),
        }
    }

    /// `trust`: what the user confirmed after an earlier attempt.
    fn sign_in(self: &Rc<Self>, mut trust: Trust) {
        let ui = self.ui();
        let (address, user, password, code) = (
            ui.get_server().to_string(),
            ui.get_user().to_string(),
            ui.get_password().to_string(),
            ui.get_code().to_string(),
        );
        ui.set_connect_error("".into());
        let base = match api::normalize(&address) {
            Ok(b) => b,
            Err(e) => return ui.set_connect_error(e.into()),
        };
        if user.trim().is_empty() || password.is_empty() {
            return ui.set_connect_error("Enter your user name and password.".into());
        }
        ui.set_connecting(true);
        let e = self.engine.clone();
        let confirmed = trust.clone();
        std::thread::spawn(wrap(
            move || -> Result<bool, NetError> {
                if e.is_other_library(&base, &user)? {
                    return Ok(false);
                }
                // a certificate accepted earlier for this server
                let s = e.store()?;
                if trust.certificate.is_none() {
                    trust.certificate = s
                        .get("pin")
                        .filter(|_| s.get("server").as_deref() == Some(base.as_str()));
                }
                e.sign_in(&base, &user, &password, Some(&code), &trust)?;
                Ok(true)
            },
            move |c, r| c.signed_in(r, confirmed),
        ));
    }

    fn signed_in(self: &Rc<Self>, r: Result<bool, NetError>, trust: Trust) {
        let ui = self.ui();
        ui.set_connecting(false);
        match r {
            Ok(true) => {
                ui.set_password("".into());
                ui.set_code("".into());
                ui.set_code_needed(false);
                ui.set_has_library(true);
                self.refresh();
                if self.engine.pairing_code().is_some() {
                    return self.show_pairing();
                }
                self.go(Page::Home);
                self.reschedule();
                self.sync(true);
            }
            Ok(false) => self.confirm_replace(trust),
            Err(NetError::CodeNeeded) => ui.set_code_needed(true),
            Err(NetError::Certificate(fp)) => self.ask(
                "Trust this certificate?",
                &format!("This phone does not know who issued the server's certificate. Compare its SHA-256 fingerprint with the one on your server:\n\n{}", tls::pretty(&fp)),
                "Trust",
                false,
                move |c| {
                    c.sign_in(Trust {
                        certificate: Some(fp),
                        ..trust
                    })
                },
            ),
            Err(NetError::Key(fp)) => self.ask(
                "Is this your server?",
                &format!("The address begins with http://, so the phone cannot tell who answered. Compare this code with the one on your server's web page (Settings → Security) or from the command “whitepaper phone list”:\n\n{}\n\nYour password has not been sent yet. From here on, only the server with this key can read anything.", door::code_of(&fp)),
                "It is the same",
                false,
                move |c| {
                    c.sign_in(Trust {
                        key: Some(fp),
                        ..trust
                    })
                },
            ),
            Err(NetError::Unencrypted) => self.ask(
                "Connect without encryption?",
                "Your password and documents can be read by others on the same network. Continue only at home or over a VPN.",
                "Continue",
                true,
                move |c| {
                    c.sign_in(Trust {
                        plain: true,
                        ..trust
                    })
                },
            ),
            Err(e) => ui.set_connect_error(e.to_string().into()),
        }
    }

    /// What signing out would lose, as a sentence to add; empty if nothing.
    fn unsent(&self) -> String {
        let store = self.engine.store();
        let n = store
            .as_ref()
            .map(|s| s.counts().unwrap_or_default())
            .unwrap_or_default();
        let pages = store
            .and_then(|s| s.scan_pages())
            .map_or(0, |p| p.len() as i64);
        let count = |n: i64, one: &str, many: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {many}")),
        };
        let parts: Vec<String> = [
            count(n.uploads + n.failed_uploads, "upload", "uploads"),
            count(n.edits, "change", "changes"),
            count(pages, "scanned page", "scanned pages"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() {
            return String::new();
        }
        format!(
            " Not on the server yet and lost for good: {}.",
            parts.join(", ")
        )
    }

    fn confirm_replace(self: &Rc<Self>, trust: Trust) {
        self.ask(
            "Replace the documents on this phone?",
            &format!("They belong to another account or server.{} The documents on that server are not touched.", self.unsent()),
            "Replace",
            true,
            |c| c.erase(|c| c.sign_in(trust)),
        );
    }

    fn erase(self: &Rc<Self>, then: impl FnOnce(&Rc<Ctl>) + 'static) {
        self.pages.close();
        self.shown.set(Shown::Nothing);
        let e = self.engine.clone();
        std::thread::spawn(wrap(
            move || e.sign_out(),
            move |c, r| {
                if let Err(e) = r {
                    return c.toast(&util::say(&e));
                }
                c.docs.forget_thumbs();
                c.inbox.forget_thumbs();
                c.filter.take();
                c.ui().set_query("".into());
                c.ui().set_has_library(false);
                if let Ok(s) = c.engine.store() {
                    c.load_settings(&s);
                }
                // their labels are gone
                c.scan_about.take();
                c.load_scan();
                c.refresh();
                c.reschedule();
                then(c);
            },
        ));
    }

    fn sign_out(self: &Rc<Self>) {
        self.ask(
            "Sign out?",
            &format!(
                "All documents are erased from this phone. They stay on the server.{}",
                self.unsent()
            ),
            "Sign out",
            true,
            |c| c.erase(|c| c.show_connect()),
        );
    }

    // ---- settings ----

    fn load_settings(&self, s: &Store) {
        let ui = self.ui();
        ui.set_filter_remember(s.flag("filter_remember", false));
        ui.set_keep_all(s.get("keep").as_deref() != Some("opened"));
        ui.set_metered(s.flag("metered_files", false));
        ui.set_theme(match s.get("theme").as_deref() {
            Some("light") => ThemeChoice::Light,
            Some("dark") => ThemeChoice::Dark,
            _ => ThemeChoice::System,
        });
        ui.set_passphrase(s.get("backup_passphrase").unwrap_or_default().into());
        ui.set_backup_every(match s.get("backup_every").as_deref() {
            Some("daily") => 1,
            Some("weekly") => 2,
            _ => 0,
        });
        ui.set_backup_keep(
            s.get("backup_keep")
                .and_then(|v| v.parse().ok())
                .unwrap_or(5),
        );
        ui.set_backup_folder(
            s.get("backup_folder")
                .unwrap_or_else(|| "Choose a folder".into())
                .into(),
        );
        self.load_desk_settings(s);
        let n = |k: &str| s.get(k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        util::write_dates(n("date_format"), n("time_format") == 1);
        self.app
            .global::<Theme>()
            .set_hue(n("accent").min(8) as i32);
        self.apply_theme();
    }

    fn apply_theme(&self) {
        let dark = match self.ui().get_theme() {
            ThemeChoice::Light => false,
            ThemeChoice::Dark => true,
            _ => self.phone.dark(),
        };
        self.app.global::<Theme>().set_dark(dark);
        self.app.global::<Palette>().set_color_scheme(if dark {
            slint::language::ColorScheme::Dark
        } else {
            slint::language::ColorScheme::Light
        });
    }

    fn setting(&self, key: &str, value: &str) {
        match self.engine.store().and_then(|s| {
            s.set(key, value)?;
            self.load_settings(&s);
            Ok(())
        }) {
            Ok(()) => self.reschedule(),
            Err(e) => self.toast(&util::say(&e)),
        }
    }

    fn set_keep_all(self: &Rc<Self>, all: bool) {
        self.setting("keep", if all { "all" } else { "opened" });
        if all {
            self.sync(false);
        } else {
            self.with_store(
                |s| s.drop_unmarked_files(),
                |c, r| {
                    c.report(r);
                },
            );
        }
    }

    // ---- backup ----

    fn backup_started(&self, what: &str) {
        self.stop_backup.store(false, Ordering::Relaxed);
        self.ui().set_backup_busy(true);
        self.ui().set_backup_progress(what.into());
    }

    fn backup_to(self: &Rc<Self>, handle: String) {
        self.backup_started("Preparing…");
        let (e, phone, stop) = (
            self.engine.clone(),
            self.phone.clone(),
            self.stop_backup.clone(),
        );
        let pass = self.ui().get_passphrase().to_string();
        std::thread::spawn(wrap(
            move || {
                e.exclusive(|| {
                    let mut s = e.store()?;
                    let run = |s: &mut Store| -> Result<backup::Summary> {
                        let (sum, f) = backup::write(
                            s,
                            phone.open_chosen(&handle, true)?,
                            Some(&pass),
                            &stop,
                            &report_backup,
                        )?;
                        let _ = f.sync_all();
                        drop(f);
                        on_screen(|c| c.ui().set_backup_progress("Checking the backup…".into()));
                        backup::verify(phone.open_chosen(&handle, false)?, Some(&pass))
                            .context("The backup was written but cannot be read back")?;
                        Ok(sum)
                    };
                    let r = run(&mut s);
                    if r.is_err() {
                        phone.delete_chosen(&handle);
                    }
                    backup::remember(&s, false, &r)?;
                    r
                })
            },
            |c, r| {
                c.ui().set_backup_busy(false);
                match r {
                    Ok(_) => c.toast("The backup is complete and was checked."),
                    Err(e) => c.toast(&format!("The backup failed: {}", util::say(&e))),
                }
                c.refresh();
                c.sync(false);
            },
        ));
    }

    fn pick_restore(self: &Rc<Self>) {
        self.ask_phone(|p| p.pick_backup());
    }

    fn restore_from(self: &Rc<Self>, handle: String, pass: Option<String>) {
        let have = self
            .engine
            .store()
            .and_then(|s| s.counts())
            .unwrap_or_default();
        if pass.is_none() && have.docs > 0 {
            let edits = if have.edits > 0 {
                " Changes that were not sent yet are lost."
            } else {
                ""
            };
            return self.ask(
                "Replace the library on this phone?",
                &format!("Its {} documents are replaced by those in the backup.{edits} Waiting uploads stay.", have.docs),
                "Restore",
                true,
                move |c| c.restore_from(handle, Some(String::new())),
            );
        }
        self.backup_started("Restoring…");
        let (e, phone) = (self.engine.clone(), self.phone.clone());
        let (p, h) = (pass.unwrap_or_default(), handle.clone());
        std::thread::spawn(wrap(
            move || {
                e.replace_library(|| {
                    let f = phone.open_chosen(&h, false)?;
                    backup::restore(&mut e.store()?, f, Some(&p))
                })
            },
            move |c, r| {
                let ui = c.ui();
                ui.set_backup_busy(false);
                match r {
                    Ok(s) => {
                        c.docs.forget_thumbs();
                        c.inbox.forget_thumbs();
                        c.shown.set(Shown::Nothing);
                        ui.set_has_library(true);
                        c.go(Page::Home);
                        c.refresh();
                        c.toast(&format!("{} documents restored.", s.documents));
                    }
                    Err(e) => {
                        let m = util::say(&e);
                        if m.contains("passphrase") {
                            c.dialog(
                                "Encrypted backup",
                                &m,
                                "Restore",
                                false,
                                true,
                                move |c, a| {
                                    if let Some(p) = a {
                                        c.restore_from(handle, Some(p));
                                    }
                                },
                            );
                        } else if ui.get_page() == Page::Connect {
                            ui.set_connect_error(m.into());
                        } else {
                            c.toast(&m);
                        }
                    }
                }
            },
        ));
    }
}

fn report_backup(done: usize, total: usize) {
    // about a hundred updates are plenty
    if total < 100 || done.is_multiple_of(total / 100) {
        on_screen(move |c| {
            c.ui()
                .set_backup_progress(format!("{done} of {total} documents").into())
        });
    }
}

/// The scheduled backup of the library in `dir`.
fn back_up_if_due(dir: &Path, phone: &dyn Phone) -> Result<()> {
    let mut s = Store::open(dir)?;
    if backup::due(&s)
        && let Some(f) = phone.folder()
    {
        let pass = s.get("backup_passphrase");
        let keep = s
            .get("backup_keep")
            .and_then(|v| v.parse().ok())
            .unwrap_or(5);
        let never = AtomicBool::new(false);
        let r = backup::to_folder(&mut s, &*f, pass.as_deref(), keep, &never, &|_, _| {});
        backup::remember(&s, true, &r)?;
    }
    Ok(())
}

/// What a background job does: sync, then a scheduled backup if one is due. Returns whether work is left.
pub fn background(e: &Engine, phone: &dyn Phone) -> bool {
    let conn = phone.network();
    if let Some(c) = conn {
        e.sync(c);
        desk::send_others(e, c);
    }
    if let Ok(s) = e.store() {
        desk::tell(&s, phone);
    }
    // the open one first; trouble with one server's is no reason to leave out the others
    let mut trouble = e.exclusive(|| back_up_if_due(&e.dir, phone)).err();
    for dir in places::dirs(&places::base(&e.dir)) {
        if dir != e.dir {
            trouble = trouble.or(back_up_if_due(&dir, phone).err());
        }
    }
    let left = || -> Result<bool> {
        if let Some(e) = trouble {
            return Err(e);
        }
        let s = e.store()?;
        let n = s.counts()?;
        Ok(n.uploads + n.edits > 0
            && s.get("token").is_some()
            && s.get("door_code").is_none()
            && !s.flag("signed_out", false))
    };
    let left = left().unwrap_or(true);
    on_screen(|c| c.refresh());
    left
}

fn upload_row(u: &whitepaper_mobile_core::store::Upload) -> UploadRow {
    let (state, detail) = match u.state.as_str() {
        "sending" => (UploadState::Sending, "Sending".to_string()),
        "processing" => (UploadState::Processing, "The server is reading it".into()),
        "done" => (
            UploadState::Done,
            u.message.clone().unwrap_or("In the library".into()),
        ),
        "failed" => (
            UploadState::Failed,
            u.message.clone().unwrap_or("Failed".into()),
        ),
        _ => (
            UploadState::Waiting,
            u.message
                .as_ref()
                .map_or("Waiting for a connection".into(), |m| {
                    format!("Waiting. {m}")
                }),
        ),
    };
    UploadRow {
        id: u.id as i32,
        name: u.title.clone().unwrap_or(u.name.clone()).into(),
        detail: detail.into(),
        state,
        progress: 0.0,
    }
}

/// Everything the main screens show, read in one go off the screen's thread.
struct Snapshot {
    filter: Filter,
    /// With the number of documents, if the phone can tell.
    views: Vec<(SavedView, Option<i64>)>,
    inbox: Vec<whitepaper_mobile_core::store::Doc>,
    root: PathBuf,
    docs: Vec<whitepaper_mobile_core::store::Doc>,
    entities: Vec<(&'static str, Vec<Entity>)>,
    counts: whitepaper_mobile_core::store::Counts,
    uploads: Vec<whitepaper_mobile_core::store::Upload>,
    server: Option<String>,
    /// The port for paired phones, if this is one.
    door: Option<String>,
    /// The server's key, if this phone signed in with its own.
    door_key: Option<String>,
    /// Why it did not, though the server could.
    door_note: Option<String>,
    user: Option<String>,
    synced: Option<String>,
    sync_error: Option<String>,
    signed_out: bool,
    pairing: bool,
    held: Option<(usize, usize)>,
    notices: Vec<(i64, String)>,
    storage_full: bool,
    backup_ok: String,
    backup_error: Option<String>,
    deadlines: Vec<(i64, String, String)>,
    recent: Vec<whitepaper_mobile_core::store::Doc>,
}

impl Snapshot {
    fn read(s: &mut Store, f: &Filter) -> Result<Snapshot> {
        let mut entities = vec![];
        for k in ["tags", "correspondents", "document_types", "storage_paths"] {
            entities.push((k, s.entities(k)?));
        }
        let sum: Option<backup::Summary> = s
            .get("backup_summary")
            .and_then(|v| serde_json::from_str(&v).ok());
        let backup_ok = match (s.get("backup_ok"), sum) {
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
        Ok(Snapshot {
            filter: f.clone(),
            views: s
                .views()?
                .into_iter()
                .map(|v| {
                    let f = Filter {
                        view: Some(v.id),
                        ..Default::default()
                    };
                    let n = if v.usable { Some(s.count(&f)?) } else { None };
                    Ok((v, n))
                })
                .collect::<Result<_>>()?,
            inbox: s.list(
                &Filter {
                    inbox: true,
                    ..Default::default()
                },
                1_000_000,
                0,
            )?,
            root: s.root(),
            docs: s.list(f, 1_000_000, 0)?,
            entities,
            counts: s.counts()?,
            uploads: s.uploads()?,
            server: s.get("server"),
            door: s.get("door"),
            door_key: s.get("door_key"),
            door_note: s.get("door_note"),
            user: s.get("user"),
            synced: s.get("synced"),
            sync_error: s.get("sync_error"),
            signed_out: s.flag("signed_out", false),
            pairing: s.get("door_code").is_some(),
            held: Engine::held(s),
            notices: s.notices()?,
            storage_full: s.flag("storage_full", false),
            backup_ok,
            backup_error: s.get("backup_error"),
            // those just missed are the most urgent
            deadlines: {
                let n = |k: &str, d: i32| s.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
                let mut l =
                    s.deadlines(&util::add_days(&util::today(), -n("deadline-missed", 14)))?;
                l.truncate(n("home-length", 5) as usize);
                l
            },
            recent: s.recent(
                s.get("home-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(5),
            )?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_from_the_field_before_is_noticed() {
        assert!(stray("", "Admin", "Admin"));
        assert!(stray("ge", "geAdmin", "my Admin"));
        assert!(stray("ab", "aMüllerb", "Müller"));
        // typed, pasted, corrected
        assert!(!stray("", "A", "A"));
        assert!(!stray("", "secret", "Admin"));
        assert!(!stray("Adm", "Admin", "Admin"));
        assert!(!stray("", "x", ""));
    }

    #[test]
    fn long_text_comes_in_pieces_and_complete() {
        let text = format!(
            "a\n\nb\n{}\n{}",
            "x".repeat(5000),
            "line of text\n".repeat(500)
        );
        let p: Vec<SharedString> = pieces(&text).iter().collect();
        assert!(p.len() > 8 && p.iter().all(|x| x.chars().count() <= 1010));
        let count = |s: &str, c: char| s.chars().filter(|x| *x == c).count();
        let all: String = p.iter().map(|x| x.as_str()).collect();
        assert_eq!(
            (count(&all, 'x') - 500, count(&all, 'a'), count(&all, 'f')),
            (5000, 1, 500)
        );
        assert_eq!(pieces("").row_count(), 0);
    }
}
