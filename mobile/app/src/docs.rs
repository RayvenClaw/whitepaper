//! The list of documents: all rows, but thumbnails only for those on the screen.
use crate::{DocRow, ctl::Worker};
use slint::{Image, Model, ModelNotify, ModelTracker, Rgba8Pixel, SharedPixelBuffer};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
};
use whitepaper_mobile_core::render;

const CACHED: usize = 300;

#[derive(Default)]
struct Thumbs {
    /// `None`: there is no picture, do not ask again until the next change.
    ready: HashMap<i64, Option<Image>>,
    order: VecDeque<i64>,
    /// Which state of its thumbnail a document has now.
    revs: HashMap<i64, Option<String>>,
}

pub struct DocModel {
    rows: RefCell<Vec<DocRow>>,
    thumbs: RefCell<Thumbs>,
    root: RefCell<PathBuf>,
    worker: Worker,
    /// The list of the inbox rather than of all documents.
    inbox: bool,
    notify: ModelNotify,
}

pub fn to_buffer(i: &image::RgbaImage) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(i.as_raw(), i.width(), i.height())
}

impl DocModel {
    pub fn new(inbox: bool) -> DocModel {
        DocModel {
            rows: Default::default(),
            thumbs: Default::default(),
            root: Default::default(),
            worker: Worker::new("thumbnails"),
            inbox,
            notify: Default::default(),
        }
    }

    /// Show these rows. The list keeps its place unless other documents are in it now.
    pub fn set(&self, new: Vec<DocRow>, revs: HashMap<i64, Option<String>>, root: &Path) {
        // a restored backup has its files elsewhere
        if *self.root.borrow() != root {
            *self.root.borrow_mut() = root.to_path_buf();
            *self.thumbs.borrow_mut() = Thumbs::default();
        }
        {
            // others may have been made or changed since
            let t = &mut *self.thumbs.borrow_mut();
            t.ready.retain(|id, _| t.revs.get(id) == revs.get(id));
            t.revs.extend(revs);
        }
        let same = {
            let old = self.rows.borrow();
            old.len() == new.len() && old.iter().zip(&new).all(|(a, b)| a.id == b.id)
        };
        if same {
            let changed: Vec<usize> = {
                let old = self.rows.borrow();
                (0..new.len())
                    .filter(|i| {
                        old[*i] != new[*i]
                            || !self
                                .thumbs
                                .borrow()
                                .ready
                                .contains_key(&(new[*i].id as i64))
                    })
                    .collect()
            };
            *self.rows.borrow_mut() = new;
            for i in changed {
                self.notify.row_changed(i);
            }
        } else {
            *self.rows.borrow_mut() = new;
            self.notify.reset();
        }
    }

    /// The documents in the list, from the top.
    pub fn ids(&self) -> Vec<i64> {
        self.rows.borrow().iter().map(|r| r.id as i64).collect()
    }

    /// These are ticked, the others are not.
    pub fn tick(&self, ids: &[i64]) {
        let mut changed = vec![];
        for (i, r) in self.rows.borrow_mut().iter_mut().enumerate() {
            let on = ids.contains(&(r.id as i64));
            if r.ticked != on {
                r.ticked = on;
                changed.push(i);
            }
        }
        for i in changed {
            self.notify.row_changed(i);
        }
    }

    /// The file of a document changed.
    pub fn forget_thumbs(&self) {
        *self.thumbs.borrow_mut() = Thumbs::default();
    }

    fn loaded(&self, id: i64, img: Option<SharedPixelBuffer<Rgba8Pixel>>) {
        {
            let mut t = self.thumbs.borrow_mut();
            t.ready.insert(id, img.map(Image::from_rgba8));
            t.order.push_back(id);
            while t.order.len() > CACHED {
                if let Some(old) = t.order.pop_front()
                    && !t.order.contains(&old)
                {
                    t.ready.remove(&old);
                }
            }
        }
        let at = self.rows.borrow().iter().position(|r| r.id as i64 == id);
        if let Some(i) = at {
            self.notify.row_changed(i);
        }
    }
}

impl Model for DocModel {
    type Data = DocRow;

    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }

    fn row_data(&self, i: usize) -> Option<DocRow> {
        let mut r = self.rows.borrow().get(i)?.clone();
        let id = r.id as i64;
        let mut t = self.thumbs.borrow_mut();
        match t.ready.get(&id) {
            Some(Some(img)) => {
                r.thumb = img.clone();
                r.has_thumb = true;
            }
            Some(None) => {}
            None => {
                // asked for: not again before the answer
                t.ready.insert(id, None);
                let inbox = self.inbox;
                let path = self.root.borrow().join(format!("{id}.thumb"));
                self.worker.run(
                    move || render::thumbnail(&path, 240).ok().map(|i| to_buffer(&i)),
                    move |c, img| if inbox { &c.inbox } else { &c.docs }.loaded(id, img),
                );
            }
        }
        Some(r)
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}
