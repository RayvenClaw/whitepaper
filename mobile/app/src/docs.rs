//! The lists of documents. A row is made when it comes into view, so a long list costs no more than a short one.
use crate::{DocRow, Tag, ctl::Worker};
use slint::{
    Color, Image, Model, ModelNotify, ModelRc, ModelTracker, Rgba8Pixel, SharedPixelBuffer,
    SharedString, VecModel,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};
use whitepaper_mobile_core::{
    names, render,
    store::{Doc, Entity, Order},
    util,
};

/// Pictures that are kept: about a dozen screens full.
const CACHED: usize = 150;
/// How many pixels wide they are: as on the sharpest screens, and no more, as each is kept uncompressed.
const WIDTH: u32 = 240;
/// Pictures that wait to be made: more than fit on any screen.
const WAITING: usize = 24;
/// More changes than this at once, and the list is drawn anew.
const FEW: usize = 20;

pub fn to_buffer(i: &image::RgbaImage) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(i.as_raw(), i.width(), i.height())
}

pub fn hex_color(s: &str) -> Option<Color> {
    let n = u32::from_str_radix(s.strip_prefix('#')?, 16).ok()?;
    (s.len() == 7).then(|| Color::from_argb_encoded(0xff00_0000 | n))
}

pub fn tag(e: &Entity) -> Tag {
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

/// Tags, correspondents, document types and storage paths: by their number, and each kind in its order.
#[derive(Clone, Default, PartialEq)]
pub struct Names {
    lists: HashMap<&'static str, Vec<Entity>>,
    at: HashMap<(&'static str, i64), usize>,
}

impl Names {
    pub fn new(lists: Vec<(&'static str, Vec<Entity>)>) -> Names {
        let mut n = Names {
            lists: lists.into_iter().collect(),
            at: Default::default(),
        };
        n.number();
        n
    }
    fn number(&mut self) {
        self.at = (self.lists.iter())
            .flat_map(|(k, l)| l.iter().enumerate().map(|(i, e)| ((*k, e.id), i)))
            .collect();
    }
    pub fn get(&self, kind: &'static str, id: i64) -> Option<&Entity> {
        self.lists.get(kind)?.get(*self.at.get(&(kind, id))?)
    }
    /// All of a kind, by name.
    pub fn all(&self, kind: &str) -> &[Entity] {
        self.lists.get(kind).map_or(&[], |l| l)
    }
    pub fn add(&mut self, kind: &'static str, e: Entity) {
        let l = self.lists.entry(kind).or_default();
        l.push(e);
        l.sort_by(|a, b| names::compare(&a.name, &b.name));
        self.number();
    }
}

// ---- pictures of the first pages ----

struct Wanted {
    id: i64,
    rev: Option<String>,
    path: PathBuf,
}

struct Thumb {
    /// Of which state of the document it is.
    rev: Option<String>,
    /// `None`: it was asked for, or there is none.
    picture: Option<Image>,
}

/// The pictures for all lists. Those asked for last are made first, as they are what is on the screen now; after a
/// quick scroll through hundreds of rows nobody waits for those that went by.
pub struct Thumbs {
    ready: RefCell<HashMap<i64, Thumb>>,
    order: RefCell<VecDeque<i64>>,
    root: RefCell<PathBuf>,
    asked: Arc<Mutex<Vec<Wanted>>>,
    workers: [Worker; 2],
    turn: Cell<usize>,
}

impl Thumbs {
    #[allow(clippy::new_without_default)] // it starts threads
    pub fn new() -> Thumbs {
        Thumbs {
            ready: Default::default(),
            order: Default::default(),
            root: Default::default(),
            asked: Default::default(),
            workers: [Worker::new("thumbnails 1"), Worker::new("thumbnails 2")],
            turn: Default::default(),
        }
    }

    /// Where the files are; a restored backup has them elsewhere.
    pub fn look_in(&self, root: &Path) {
        if *self.root.borrow() != root {
            *self.root.borrow_mut() = root.to_path_buf();
            self.forget();
        }
    }

    pub fn file(&self, id: i64) -> PathBuf {
        self.root.borrow().join(format!("{id}.thumb"))
    }

    pub fn forget(&self) {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.ready.borrow_mut().clear();
        self.order.borrow_mut().clear();
    }

    /// The picture if it is there. If not it is asked for, and the lists are told when it is.
    pub fn get(&self, d: &Doc) -> Option<Image> {
        // it was not downloaded yet
        d.thumb.as_ref()?;
        let mut ready = self.ready.borrow_mut();
        if let Some(t) = ready.get(&d.id)
            && t.rev == d.thumb
        {
            return t.picture.clone();
        }
        // one of an earlier state of the document stays until the new one is there
        let before = ready.remove(&d.id).and_then(|t| t.picture);
        ready.insert(
            d.id,
            Thumb {
                rev: d.thumb.clone(),
                picture: before.clone(),
            },
        );
        {
            let mut asked = self.asked.lock().unwrap_or_else(|e| e.into_inner());
            asked.push(Wanted {
                id: d.id,
                rev: d.thumb.clone(),
                path: self.file(d.id),
            });
            while asked.len() > WAITING {
                // scrolled past: asked for again when it comes back
                ready.remove(&asked.remove(0).id);
            }
        }
        let asked = self.asked.clone();
        self.turn.set((self.turn.get() + 1) % self.workers.len());
        self.workers[self.turn.get()].run(
            move || {
                let w = asked.lock().unwrap_or_else(|e| e.into_inner()).pop()?;
                let i = render::thumbnail(&w.path, WIDTH).ok();
                Some((w, i.map(|i| to_buffer(&i))))
            },
            |c, r| {
                if let Some((w, b)) = r
                    && c.thumbs.keep(&w, b.map(Image::from_rgba8))
                {
                    c.docs.redraw(w.id);
                    c.inbox.redraw(w.id);
                }
            },
        );
        before
    }

    /// False if it is not wanted any more.
    fn keep(&self, w: &Wanted, picture: Option<Image>) -> bool {
        let mut ready = self.ready.borrow_mut();
        let Some(t) = ready.get_mut(&w.id).filter(|t| t.rev == w.rev) else {
            return false;
        };
        t.picture = picture;
        let mut order = self.order.borrow_mut();
        order.retain(|id| *id != w.id);
        order.push_back(w.id);
        if order.len() > CACHED
            && let Some(old) = order.pop_front()
        {
            ready.remove(&old);
        }
        true
    }
}

// ---- the rows ----

pub struct DocModel {
    docs: RefCell<Arc<Vec<Doc>>>,
    names: RefCell<Arc<Names>>,
    ticked: RefCell<HashSet<i64>>,
    thumbs: Rc<Thumbs>,
    /// The list of the inbox rather than of all documents.
    inbox: bool,
    notify: ModelNotify,
}

impl DocModel {
    pub fn new(inbox: bool, thumbs: Rc<Thumbs>) -> DocModel {
        DocModel {
            docs: Default::default(),
            names: Default::default(),
            ticked: Default::default(),
            thumbs,
            inbox,
            notify: Default::default(),
        }
    }

    /// Show these documents. Rows that stay the same are not touched, so that a finger on one of them stays on it,
    /// and the list keeps its place unless it is another list altogether.
    pub fn set(&self, new: Arc<Vec<Doc>>, names: Arc<Names>) {
        let old = self.docs.replace(new.clone());
        let renamed = {
            let before = self.names.replace(names.clone());
            !Arc::ptr_eq(&before, &names) && before != names
        };
        if Arc::ptr_eq(&old, &new) && !renamed {
            return;
        }
        let same = |(a, b): &(&Doc, &Doc)| a.id == b.id;
        let head = old.iter().zip(new.iter()).take_while(same).count();
        let tail = (old[head..].iter().rev())
            .zip(new[head..].iter().rev())
            .take_while(same)
            .count();
        let (gone, come) = (old.len() - head - tail, new.len() - head - tail);
        if gone + come > FEW {
            return self.notify.reset();
        }
        if gone > 0 {
            self.notify.row_removed(head, gone);
        }
        if come > 0 {
            self.notify.row_added(head, come);
        }
        for i in (0..head).chain(new.len() - tail..new.len()) {
            let was = if i < head {
                i
            } else {
                i + old.len() - new.len()
            };
            if renamed || old[was] != new[i] {
                self.notify.row_changed(i);
            }
        }
    }

    /// Dates and the like are written in another way now.
    pub fn redraw_all(&self) {
        for i in 0..self.row_count() {
            self.notify.row_changed(i);
        }
    }

    /// The picture of a document is there.
    fn redraw(&self, id: i64) {
        let at = self.docs.borrow().iter().position(|d| d.id == id);
        if let Some(i) = at {
            self.notify.row_changed(i);
        }
    }

    /// The documents in the list, from the top.
    pub fn ids(&self) -> Vec<i64> {
        self.docs.borrow().iter().map(|d| d.id).collect()
    }

    pub fn find(&self, id: i64) -> Option<Doc> {
        self.docs.borrow().iter().find(|d| d.id == id).cloned()
    }

    /// What the list has at this place, for whoever scrolls past quickly: a month, a letter, a name.
    pub fn word(&self, i: usize, order: Order) -> String {
        let docs = self.docs.borrow();
        let Some(d) = docs.get(i) else {
            return String::new();
        };
        let names = self.names.borrow();
        let name = |kind, id: Option<i64>| -> String {
            (id.and_then(|i| names.get(kind, i)))
                .map_or("–".into(), |e| e.name.chars().take(20).collect())
        };
        match order {
            Order::Title => d
                .title
                .chars()
                .take(1)
                .flat_map(char::to_uppercase)
                .collect(),
            Order::Added => util::month(&d.added),
            Order::Correspondent => name("correspondents", d.correspondent),
            Order::Type => name("document_types", d.document_type),
            Order::Asn => d.asn.map_or("–".into(), |n| n.to_string()),
            // a row does not know these
            Order::Modified | Order::Storage | Order::Pages => {
                format!("{} of {}", i + 1, docs.len())
            }
            Order::Created | Order::Relevance => util::month(&d.created),
        }
    }

    /// These are ticked, the others are not.
    pub fn tick(&self, ids: &[i64]) {
        let new: HashSet<i64> = ids.iter().copied().collect();
        let old = self.ticked.replace(new.clone());
        let docs = self.docs.borrow().clone();
        for (i, d) in docs.iter().enumerate() {
            if old.contains(&d.id) != new.contains(&d.id) {
                self.notify.row_changed(i);
            }
        }
    }

    fn row(&self, d: &Doc) -> DocRow {
        let names = self.names.borrow();
        let name = |kind, id: Option<i64>| -> SharedString {
            (id.and_then(|i| names.get(kind, i)))
                .map(|e| e.name.as_str().into())
                .unwrap_or_default()
        };
        let tags: Vec<Tag> = (d.tags.iter())
            .filter_map(|t| names.get("tags", *t))
            // that these are in the inbox is clear from the page they are on
            .filter(|t| !(self.inbox && t.inbox))
            .take(4)
            .map(tag)
            .collect();
        let thumb = self.thumbs.get(d);
        DocRow {
            id: d.id as i32,
            title: d.title.as_str().into(),
            who: name("correspondents", d.correspondent),
            date: util::nice_date(&d.created).into(),
            kind: name("document_types", d.document_type),
            snippet: d.snippet.as_str().into(),
            tags: ModelRc::from(Rc::new(VecModel::from(tags))),
            has_thumb: thumb.is_some(),
            thumb: thumb.unwrap_or_default(),
            on_phone: d.on_phone,
            keep: d.keep,
            pending: d.pending,
            more: d.more.as_str().into(),
            ticked: self.ticked.borrow().contains(&d.id),
        }
    }
}

impl Model for DocModel {
    type Data = DocRow;

    fn row_count(&self) -> usize {
        self.docs.borrow().len()
    }

    fn row_data(&self, i: usize) -> Option<DocRow> {
        let docs = self.docs.borrow().clone();
        docs.get(i).map(|d| self.row(d))
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_says_where_one_is() {
        let model = DocModel::new(false, Rc::new(Thumbs::new()));
        let company = Entity {
            id: 4,
            name: "City Utilities".into(),
            color: String::new(),
            count: 1,
            inbox: false,
        };
        let doc = Doc {
            title: "über Strom".into(),
            created: "2026-11-28".into(),
            added: "2026-12-01T10:00:00Z".into(),
            correspondent: Some(4),
            asn: Some(12),
            ..Default::default()
        };
        model.set(
            Arc::new(vec![Doc::default(), doc]),
            Arc::new(Names::new(vec![("correspondents", vec![company])])),
        );
        for (order, word) in [
            (Order::Created, "Nov 2026"),
            (Order::Added, "Dec 2026"),
            (Order::Title, "Ü"),
            (Order::Correspondent, "City Utilities"),
            (Order::Type, "–"),
            (Order::Asn, "12"),
            (Order::Pages, "2 of 2"),
        ] {
            assert_eq!(model.word(1, order), word);
        }
        // nothing is known of the first one, and there is no third
        assert_eq!(model.word(0, Order::Created), "");
        assert_eq!(model.word(2, Order::Title), "");
    }
}
