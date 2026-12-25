//! Pages described in Rust and drawn by one component (ui/panel.slint): what is managed on the server.
//!
//! Whatever the web page can do has to be possible here, too (openspec/project.md). A new page is a `Board`: what
//! it asks the server, how the answer is shown, and what happens when something is tapped.
use super::*;
use crate::{Block, Cell, CellKind, Icons, Panel};
use whitepaper_mobile_core::api::{Client, Net};

type Load = Arc<dyn Fn(&Client) -> Net<Value> + Send + Sync>;
type View = Box<dyn Fn(&Ctl, &Open) -> Vec<Block>>;
type Act = Box<dyn Fn(&Rc<Ctl>, &Rc<Open>, &str, &str)>;
type Ready = Box<dyn Fn(&Rc<Ctl>, &Rc<Open>)>;
type Chosen = Box<dyn FnOnce(&Rc<Ctl>, Vec<i64>)>;

pub(super) struct Board {
    title: String,
    load: Option<Load>,
    form: Box<dyn Fn(&Value) -> Value>,
    view: View,
    act: Act,
    save: String,
    add: String,
    search: bool,
    /// Read again by itself every few seconds while this says so.
    busy: Box<dyn Fn(&Value) -> bool>,
    ready: Ready,
}

impl Board {
    pub fn new(title: &str) -> Board {
        Board {
            title: title.into(),
            load: None,
            form: Box::new(|_| json!({})),
            view: Box::new(|_, _| vec![]),
            act: Box::new(|_, _, _, _| {}),
            save: String::new(),
            add: String::new(),
            search: false,
            busy: Box::new(|_| false),
            ready: Box::new(|_, _| {}),
        }
    }
    /// What it shows comes from the server.
    pub fn load(mut self, f: impl Fn(&Client) -> Net<Value> + Send + Sync + 'static) -> Board {
        self.load = Some(Arc::new(f));
        self
    }
    /// What can be changed, made of the server's answer. Leaving it with changes asks first.
    pub fn form(mut self, f: impl Fn(&Value) -> Value + 'static) -> Board {
        self.form = Box::new(f);
        self
    }
    pub fn view(mut self, f: impl Fn(&Ctl, &Open) -> Vec<Block> + 'static) -> Board {
        self.view = Box::new(f);
        self
    }
    /// Something was tapped: its key and its value. The button below is `save`, the plus is `add`.
    pub fn act(mut self, f: impl Fn(&Rc<Ctl>, &Rc<Open>, &str, &str) + 'static) -> Board {
        self.act = Box::new(f);
        self
    }
    pub fn save(mut self, text: &str) -> Board {
        self.save = text.into();
        self
    }
    pub fn add(mut self, text: &str) -> Board {
        self.add = text.into();
        self
    }
    pub fn search(mut self) -> Board {
        self.search = true;
        self
    }
    pub fn busy(mut self, f: impl Fn(&Value) -> bool + 'static) -> Board {
        self.busy = Box::new(f);
        self
    }
    /// The server has answered: get what else is needed, e.g. pictures.
    pub fn ready(mut self, f: impl Fn(&Rc<Ctl>, &Rc<Open>) + 'static) -> Board {
        self.ready = Box::new(f);
        self
    }
}

/// A page that is open.
pub(super) struct Open {
    board: Board,
    /// What the server said.
    pub data: RefCell<Value>,
    /// What stands in the fields.
    pub form: RefCell<Value>,
    first: RefCell<Value>,
    loaded: std::cell::Cell<bool>,
    /// Answers on their way, and how many of them belong to something the server was told to do.
    waiting: std::cell::Cell<usize>,
    doing: std::cell::Cell<usize>,
    /// Counts how often it was read; only the last answer is shown.
    read: std::cell::Cell<u64>,
    problem: RefCell<String>,
    /// Something was typed since the page was drawn, so its fields show more than the cells say.
    typed: std::cell::Cell<bool>,
    pub query: RefCell<String>,
    pub pictures: RefCell<HashMap<String, Option<Image>>>,
    /// How far it was scrolled when another one was opened on it.
    top: std::cell::Cell<f32>,
}

impl Open {
    pub fn get(&self, key: &str) -> Value {
        self.form.borrow()[key].clone()
    }
    pub fn text(&self, key: &str) -> String {
        match &self.form.borrow()[key] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            v => v.to_string(),
        }
    }
    pub fn on(&self, key: &str) -> bool {
        self.form.borrow()[key] == true
    }
    pub fn id(&self, key: &str) -> Option<i64> {
        self.form.borrow()[key].as_i64()
    }
    pub fn put(&self, key: &str, v: impl Into<Value>) {
        self.form.borrow_mut()[key] = v.into();
    }
    /// Whether the words looked for on this page are in the name.
    pub fn wanted(&self, name: &str) -> bool {
        let q = names::fold(self.query.borrow().trim());
        q.is_empty() || names::fold(name).contains(&q)
    }
    fn changed(&self) -> bool {
        !self.board.save.is_empty() && *self.form.borrow() != *self.first.borrow()
    }
    /// What stands in the fields now is what is kept.
    pub fn settled(&self) {
        *self.first.borrow_mut() = self.form.borrow().clone();
    }
}

/// Asked before a page with changes is left.
const DISCARD: &str = "Discard your changes?";

#[derive(Default)]
pub(super) struct Boards {
    stack: RefCell<Vec<Rc<Open>>>,
    /// The page the first one was opened from.
    from: std::cell::Cell<Option<Page>>,
    /// What to do with what is chosen from a list.
    pub chosen: RefCell<Option<Chosen>>,
    /// The answer that is dealt with now came after its page was left: it leads nowhere any more.
    pub late: std::cell::Cell<bool>,
}

// ---- what stands on a page ----

pub(super) fn block(title: &str, cells: Vec<Cell>) -> Block {
    Block {
        title: title.into(),
        cells: model(cells),
    }
}
fn cell(kind: CellKind, key: &str, text: &str) -> Cell {
    Cell {
        kind,
        key: key.into(),
        text: text.into(),
        ..Default::default()
    }
}
pub(super) fn text(t: &str) -> Cell {
    cell(CellKind::Text, "", t)
}
pub(super) fn note(t: &str) -> Cell {
    cell(CellKind::Note, "", t)
}
pub(super) fn problem(t: &str) -> Cell {
    cell(CellKind::Problem, "", t)
}
pub(super) fn code(t: &str) -> Cell {
    cell(CellKind::Code, "", t)
}
pub(super) fn fact(name: &str, value: &str) -> Cell {
    Cell {
        value: value.into(),
        ..cell(CellKind::Fact, "", name)
    }
}
pub(super) fn button(key: &str, t: &str) -> Cell {
    cell(CellKind::Button, key, t)
}
pub(super) fn primary(key: &str, t: &str) -> Cell {
    cell(CellKind::Primary, key, t)
}
pub(super) fn danger(key: &str, t: &str) -> Cell {
    cell(CellKind::Danger, key, t)
}
pub(super) fn buttons(key: &str, options: &[&str]) -> Cell {
    Cell {
        options: strings(options),
        ..cell(CellKind::Buttons, key, "")
    }
}
pub(super) fn toggle(o: &Open, key: &str, t: &str, hint: &str) -> Cell {
    switch(key, t, hint, o.on(key))
}
pub(super) fn switch(key: &str, t: &str, hint: &str, on: bool) -> Cell {
    Cell {
        hint: hint.into(),
        on,
        ..cell(CellKind::Toggle, key, t)
    }
}
/// A line of text.
pub(super) fn field(o: &Open, key: &str, label: &str, hint: &str) -> Cell {
    Cell {
        hint: hint.into(),
        value: o.text(key).into(),
        ..cell(CellKind::Field, key, label)
    }
}
/// The same for names, codes and the like, which the keyboard must not improve.
pub(super) fn exact(o: &Open, key: &str, label: &str, hint: &str) -> Cell {
    Cell {
        on: true,
        ..field(o, key, label, hint)
    }
}
pub(super) fn number(o: &Open, key: &str, label: &str, hint: &str) -> Cell {
    Cell {
        at: 1,
        ..exact(o, key, label, hint)
    }
}
pub(super) fn secret(o: &Open, key: &str, label: &str, hint: &str) -> Cell {
    Cell {
        kind: CellKind::Secret,
        ..field(o, key, label, hint)
    }
}
pub(super) fn area(o: &Open, key: &str, label: &str, placeholder: &str, lines: i32) -> Cell {
    Cell {
        kind: CellKind::Area,
        at: lines,
        ..field(o, key, label, placeholder)
    }
}
pub(super) fn segments(key: &str, t: &str, options: &[&str], at: usize) -> Cell {
    Cell {
        options: strings(options),
        at: at as i32,
        ..cell(CellKind::Segments, key, t)
    }
}
pub(super) fn picture(o: &Open, key: &str, t: &str) -> Cell {
    let p = o.pictures.borrow().get(key).cloned();
    Cell {
        hint: match p {
            Some(None) => "This page cannot be shown.".into(),
            _ => "".into(),
        },
        picture: p.flatten().unwrap_or_default(),
        ..cell(CellKind::Picture, key, t)
    }
}
pub(super) fn progress(t: &str, done: u64, total: u64) -> Cell {
    Cell {
        share: done as f32 / total.max(1) as f32,
        ..cell(CellKind::Progress, "", t)
    }
}
pub(super) fn strings(l: &[&str]) -> ModelRc<SharedString> {
    model(l.iter().map(|s| SharedString::from(*s)).collect())
}
pub(super) fn off(c: Cell, off: bool) -> Cell {
    Cell { off, ..c }
}
pub(super) fn with_value(c: Cell, v: &str) -> Cell {
    Cell {
        value: v.into(),
        ..c
    }
}

/// What the server calls a thing, for people: "correspondent__name" is none of it.
pub(super) fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
pub(super) fn rows(v: &Value) -> Vec<Value> {
    v.as_array()
        .or_else(|| v["results"].as_array())
        .cloned()
        .unwrap_or_default()
}
pub(super) fn ints(v: &Value) -> Vec<i64> {
    v.as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}
pub(super) fn count(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// Whether two cells look the same.
fn same(a: &Cell, b: &Cell) -> bool {
    // two lists with the same entries are not equal to each other, so both cells get the same ones
    let alike = Cell {
        options: a.options.clone(),
        colors: a.colors.clone(),
        ..b.clone()
    };
    a.options.iter().eq(b.options.iter()) && a.colors.iter().eq(b.colors.iter()) && *a == alike
}

/// Change only the cells that are different, so that the others keep the finger or the cursor that is in them. False
/// if the page has to be drawn anew: it has other cells, or a text that somebody typed was changed from here.
fn update(old: &ModelRc<Block>, new: &[Block]) -> bool {
    let typed = |k| matches!(k, CellKind::Field | CellKind::Secret | CellKind::Area);
    let fits = old.row_count() == new.len()
        && old.iter().zip(new).all(|(a, b)| {
            a.title == b.title
                && a.cells.row_count() == b.cells.row_count()
                && (a.cells.iter().zip(b.cells.iter())).all(|(x, y)| {
                    x.kind == y.kind && x.key == y.key && (!typed(x.kind) || same(&x, &y))
                })
        });
    if fits {
        for (a, b) in old.iter().zip(new) {
            for (i, (x, y)) in a.cells.iter().zip(b.cells.iter()).enumerate() {
                if !same(&x, &y) {
                    a.cells.set_row_data(i, y);
                }
            }
        }
    }
    fits
}

impl Ctl {
    pub(super) fn icons(&self) -> Icons<'_> {
        self.app.global::<Icons>()
    }
    pub(super) fn nav(&self, key: &str, icon: Image, t: &str, hint: &str) -> Cell {
        Cell {
            icon,
            hint: hint.into(),
            on: true,
            ..cell(CellKind::Nav, key, t)
        }
    }
    /// A field that opens a list. `clear`: it can be emptied.
    pub(super) fn choose(&self, key: &str, t: &str, value: &str, clear: bool) -> Cell {
        Cell {
            icon: self.icons().get_down(),
            value: value.into(),
            second: if clear && !value.is_empty() {
                "Clear".into()
            } else {
                "".into()
            },
            ..cell(CellKind::Pick, key, t)
        }
    }

    /// Whether the account may do this. Not known: it may, and the server has the last word.
    pub(super) fn can(&self, what: &str) -> bool {
        let a = self.account();
        a.is_null()
            || a["user"]["is_superuser"] == true
            || (a["permissions"].as_array()).is_none_or(|p| p.iter().any(|p| p == what))
    }
    pub(super) fn is_admin(&self) -> bool {
        let a = self.account();
        a.is_null() || a["user"]["is_superuser"] == true
    }
    pub(super) fn connect_panel(self: &Rc<Self>) {
        let ui = self.app.global::<Panel>();
        let w = Rc::downgrade(self);
        ui.on_back(move || {
            if let Some(c) = w.upgrade() {
                c.back();
            }
        });
        let w = Rc::downgrade(self);
        ui.on_act(move |k, v| {
            let Some(c) = w.upgrade() else { return };
            if let Some(k) = k.strip_prefix("edit-") {
                return c.edit_act(k);
            }
            let Some(o) = c.board() else { return };
            // one thing at a time: a second tap would do it twice
            if o.doing.get() > 0 {
                return;
            }
            match k.as_str() {
                "reload" => c.reload_board(),
                _ => (o.board.act)(&c, &o, &k, &v),
            }
        });
        let w = Rc::downgrade(self);
        ui.on_typed(move |k, v| {
            let Some(c) = w.upgrade() else { return };
            if let Some(k) = k.strip_prefix("edit-") {
                return c.edit_typed(k, &v);
            }
            if let Some(o) = c.board() {
                o.put(&k, v.as_str());
                o.typed.set(true);
            }
        });
        let w = Rc::downgrade(self);
        ui.on_set(move |k, v| {
            let Some(c) = w.upgrade() else { return };
            if let Some(k) = k.strip_prefix("edit-") {
                return c.edit_set(k, &v);
            }
            let Some(o) = c.board() else { return };
            if k == "query" {
                o.query.replace(v.to_string());
                return c.draw_board();
            }
            let now = o.get(&k);
            match now {
                Value::Bool(_) => o.put(&k, v == "1"),
                // cleared
                _ if v.is_empty() => o.put(&k, Value::Null),
                Value::Number(_) => o.put(&k, v.parse::<i64>().unwrap_or(0)),
                _ => o.put(&k, v.as_str()),
            }
            (o.board.act)(&c, &o, &format!("set:{k}"), &v);
            c.draw_board();
        });
    }

    /// The page that is open on top.
    pub(super) fn board(&self) -> Option<Rc<Open>> {
        self.boards.stack.borrow().last().cloned()
    }

    pub(super) fn open_board(self: &Rc<Self>, board: Board) -> Rc<Open> {
        let o = Rc::new(Open {
            loaded: std::cell::Cell::new(board.load.is_none()),
            form: RefCell::new((board.form)(&Value::Null)),
            first: RefCell::new((board.form)(&Value::Null)),
            board,
            data: Default::default(),
            waiting: Default::default(),
            doing: Default::default(),
            read: Default::default(),
            problem: Default::default(),
            typed: Default::default(),
            query: Default::default(),
            pictures: Default::default(),
            top: Default::default(),
        });
        let ui = self.ui();
        if ui.get_page() != Page::Panel {
            self.keep_draft();
            self.boards.stack.borrow_mut().clear();
            self.boards.from.set(Some(ui.get_page()));
        } else if let Some(o) = self.board() {
            o.top.set(self.app.global::<Panel>().get_top());
        }
        ui.set_toast("".into());
        ui.set_sheet(Sheet::None);
        self.boards.stack.borrow_mut().push(o.clone());
        self.new_board();
        ui.set_page(Page::Panel);
        self.reload_board();
        o
    }

    /// Another page is on top now: from its beginning, or where it was left.
    fn new_board(&self) {
        let ui = self.app.global::<Panel>();
        ui.set_depth(self.boards.stack.borrow().len() as i32);
        // nothing of the page before stays, such as what was typed there
        ui.set_blocks(Default::default());
        let o = self.board();
        if let Some(o) = &o {
            ui.set_query(o.query.borrow().as_str().into());
        }
        self.draw_board();
        ui.set_top(o.map_or(0.0, |o| o.top.get()));
    }

    /// Ask the server again for what the page shows.
    pub(super) fn reload_board(self: &Rc<Self>) {
        let Some(o) = self.board() else { return };
        let Some(load) = o.board.load.clone() else {
            return self.draw_board();
        };
        let n = o.read.get() + 1;
        o.read.set(n);
        self.ask_for(&o, false, move |c| load(c), {
            let o = o.clone();
            move |c, v| {
                if o.read.get() != n {
                    return;
                }
                // what was typed meanwhile stays
                if !o.changed() {
                    *o.form.borrow_mut() = (o.board.form)(&v);
                    o.settled();
                }
                let again = (o.board.busy)(&v);
                *o.data.borrow_mut() = v;
                o.loaded.set(true);
                (o.board.ready)(c, &o);
                if again {
                    c.look_again(&o);
                }
            }
        });
    }

    /// Something is being done on the server: look again in a moment, as long as the page is open.
    fn look_again(self: &Rc<Self>, o: &Rc<Open>) {
        let (w, o) = (Rc::downgrade(self), Rc::downgrade(o));
        Timer::single_shot(Duration::from_millis(1500), move || {
            let (Some(c), Some(o)) = (w.upgrade(), o.upgrade()) else {
                return;
            };
            if c.ui().get_page() == Page::Panel && c.board().is_some_and(|t| Rc::ptr_eq(&t, &o)) {
                c.reload_board();
            }
        });
    }

    /// Do something on the server for a page, off the screen's thread; `done` gets its answer.
    pub(super) fn work<T: Send + 'static>(
        self: &Rc<Self>,
        o: &Rc<Open>,
        f: impl FnOnce(&Client) -> Net<T> + Send + 'static,
        done: impl FnOnce(&Rc<Ctl>, T) + 'static,
    ) {
        self.ask_for(o, true, f, done);
    }

    /// `order`: it changes something, and until the answer is there the page takes no other one.
    fn ask_for<T: Send + 'static>(
        self: &Rc<Self>,
        o: &Rc<Open>,
        order: bool,
        f: impl FnOnce(&Client) -> Net<T> + Send + 'static,
        done: impl FnOnce(&Rc<Ctl>, T) + 'static,
    ) {
        o.waiting.set(o.waiting.get() + 1);
        o.doing.set(o.doing.get() + usize::from(order));
        o.problem.borrow_mut().clear();
        self.draw_board();
        let (e, o) = (self.engine.clone(), o.clone());
        std::thread::spawn(wrap(
            move || e.ask_home(f),
            move |c, r| {
                o.waiting.set(o.waiting.get() - 1);
                o.doing.set(o.doing.get() - usize::from(order));
                let here = c.ui().get_page() == Page::Panel
                    && c.board().is_some_and(|t| Rc::ptr_eq(&t, &o));
                match r {
                    Ok(v) => {
                        c.boards.late.set(!here);
                        done(c, v);
                        c.boards.late.set(false);
                    }
                    Err(e) if here => *o.problem.borrow_mut() = e.to_string(),
                    Err(e) => c.toast(&e.to_string()),
                }
                c.draw_board();
            },
        ));
    }

    /// The same without a page: trouble is told in a message.
    pub(super) fn ask_server<T: Send + 'static>(
        self: &Rc<Self>,
        f: impl FnOnce(&Client) -> Net<T> + Send + 'static,
        done: impl FnOnce(&Rc<Ctl>, T) + 'static,
    ) {
        let e = self.engine.clone();
        std::thread::spawn(wrap(
            move || e.ask_home(f),
            move |c, r| match r {
                Ok(v) => done(c, v),
                Err(e) => c.toast(&e.to_string()),
            },
        ));
    }

    /// Say something is wrong with what was entered.
    pub(super) fn complain(&self, o: &Open, what: &str) {
        *o.problem.borrow_mut() = what.into();
        self.draw_board();
        // at the top, where it is written
        self.app.global::<Panel>().set_top(0.0);
    }

    pub(super) fn draw_board(&self) {
        let Some(o) = self.board() else { return };
        let ui = self.app.global::<Panel>();
        ui.set_title(o.board.title.as_str().into());
        ui.set_loading(o.waiting.get() > 0);
        ui.set_problem(o.problem.borrow().as_str().into());
        ui.set_again(o.board.load.is_some());
        ui.set_search(o.board.search);
        let ready = o.loaded.get();
        let bar = |t: &str| {
            if ready { t.into() } else { SharedString::new() }
        };
        ui.set_save(bar(&o.board.save));
        ui.set_add(bar(&o.board.add));
        let new = if ready {
            (o.board.view)(self, &o)
        } else {
            vec![]
        };
        if o.typed.replace(false) || !update(&ui.get_blocks(), &new) {
            ui.set_blocks(model(new));
        }
    }

    /// Leave the page on top without asking, e.g. after it was saved.
    pub(super) fn close_board(self: &Rc<Self>) {
        if self.boards.late.get() {
            // the user has left it already; the page they are on may show what was saved
            if self.ui().get_page() == Page::Panel {
                self.reload_board();
            }
            return;
        }
        // it was saved while the app asked whether to leave it
        let ui = self.ui();
        if ui.get_dialog_open() && ui.get_dialog_title() == DISCARD {
            self.answer(false);
        }
        self.boards.stack.borrow_mut().pop();
        if self.board().is_some() {
            self.new_board();
            return self.reload_board();
        }
        let to = self.boards.from.take().unwrap_or(self.tab.get());
        self.ui().set_page(to);
        if matches!(to, Page::Document | Page::Edit) {
            // it may have changed
            if let Shown::Doc(id) = self.shown.get() {
                self.load_detail(id);
            }
            return;
        }
        self.opened(to);
        self.refresh();
    }

    /// Leave all of them, for a document or a list they led to.
    pub(super) fn close_boards(&self) {
        self.boards.stack.borrow_mut().clear();
    }

    pub(super) fn leave_board(self: &Rc<Self>) {
        match self.board() {
            Some(o) if o.changed() => self.ask(DISCARD, "", "Discard", true, |c| c.close_board()),
            _ => self.close_board(),
        }
    }

    // ---- choosing from a list ----

    /// Let the user choose from `all`; with `many` any number of them. `done` gets their numbers.
    pub(super) fn choose_from(
        self: &Rc<Self>,
        title: &str,
        all: Vec<Entity>,
        chosen: Vec<i64>,
        many: bool,
        done: impl FnOnce(&Rc<Ctl>, Vec<i64>) + 'static,
    ) {
        let ui = self.ui();
        ui.set_pick_title(title.into());
        ui.set_pick_many(many);
        ui.set_pick_query("".into());
        *self.boards.chosen.borrow_mut() = Some(Box::new(done));
        *self.pick.borrow_mut() = Some(Pick {
            what: PickFor::Panel,
            all,
            chosen,
        });
        self.show_pick();
        ui.set_pick_open(true);
    }

    /// The same for a few words; `done` gets the place of the chosen one.
    pub(super) fn choose_word(
        self: &Rc<Self>,
        title: &str,
        words: &[&str],
        at: usize,
        done: impl FnOnce(&Rc<Ctl>, usize) + 'static,
    ) {
        let all = words
            .iter()
            .enumerate()
            .map(|(i, w)| plain_entity(i as i64 + 1, w))
            .collect();
        self.choose_from(title, all, vec![at as i64 + 1], false, move |c, l| {
            if let Some(i) = l.first() {
                done(c, *i as usize - 1);
            }
        });
    }

    /// A picture from the server for the page `o`.
    pub(super) fn load_picture(self: &Rc<Self>, o: &Rc<Open>, key: &str, path: String) {
        let (e, o, key) = (self.engine.clone(), o.clone(), key.to_string());
        o.pictures.borrow_mut().remove(&key);
        std::thread::spawn(wrap(
            move || e.ask_home(|c| c.bytes(&path)).map(|b| decode(&b)),
            move |c, r| {
                let p = r.ok().flatten().map(Image::from_rgba8);
                o.pictures.borrow_mut().insert(key, p);
                c.draw_board();
            },
        ));
    }
}

/// A picture as the screen takes it; `None` if it is none.
pub(super) fn decode(b: &[u8]) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    let i = render::picture(b).ok()?;
    Some(to_buffer(&i))
}

pub(super) fn plain_entity(id: i64, name: &str) -> Entity {
    Entity {
        id,
        name: name.into(),
        color: String::new(),
        count: 0,
        inbox: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(on: bool, typed: &str, more: bool) -> Vec<Block> {
        let field = Cell {
            value: typed.into(),
            ..cell(CellKind::Field, "name", "Name")
        };
        let mut l = vec![
            switch("a", "A", "", on),
            field,
            segments("s", "", &["x", "y"], 0),
        ];
        if more {
            l.push(note("more"));
        }
        vec![block("", l)]
    }

    #[test]
    fn only_what_changed_is_drawn_anew() {
        let shown: ModelRc<Block> = model(page(false, "Ann", false));
        let cells = shown.row_data(0).unwrap().cells;
        assert!(same(
            &cells.row_data(2).unwrap(),
            &page(true, "", false)[0].cells.row_data(2).unwrap()
        ));
        assert!(update(&shown, &page(true, "Ann", false)));
        assert!(cells.row_data(0).unwrap().on, "changed in place");
        // other cells, or a text set from here: the whole page
        assert!(!update(&shown, &page(true, "Ann", true)));
        assert!(!update(&shown, &page(true, "Bob", false)));
        assert_eq!(cells.row_data(1).unwrap().value, "Ann");
    }
}
