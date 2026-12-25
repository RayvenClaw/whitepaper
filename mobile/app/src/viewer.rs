//! Pages of the open document: drawn off the screen's thread, as wide as the screen and only those near what is visible.
//! Looked at more closely, what is on the screen is drawn once more, as sharp as the screen can show it.
use crate::{
    Ui, ViewPage, ViewPart,
    ctl::{Ctl, Worker, pieces},
    docs::to_buffer,
};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use whitepaper_mobile_core::render::{self, Viewer};

/// Space between pages, as a share of their width.
const GAP: f32 = 0.02;
/// Enlarged by more than this, a page as wide as the screen is not sharp any more.
const CLOSE: f32 = 1.1;
/// Around what is on the screen so much of it is drawn sharply, too: it may be moved a little.
const MARGIN: f32 = 0.15;

/// What of the pages the screen shows. All of it is measured in widths of a page, only that itself is in pixels.
#[derive(Clone, Copy, Default)]
pub struct Look {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub px: f32,
}

impl Look {
    /// As much of it as lies on paper: left, top, right and bottom.
    fn on_paper(&self, height: f32) -> [f32; 4] {
        [
            self.x.clamp(0.0, 1.0),
            self.y.clamp(0.0, height),
            (self.x + self.w).clamp(0.0, 1.0),
            (self.y + self.h).clamp(0.0, height),
        ]
    }
}

/// A part of a page to be drawn, in pixels, and where its page begins.
struct Cut {
    page: usize,
    top: f32,
    rect: [u32; 4],
}

pub struct Pages {
    worker: Worker,
    /// Lives on the worker's thread most of the time; `None` while nothing is open.
    open: Arc<Mutex<Option<Viewer>>>,
    /// Counts documents opened, so that late answers for an earlier one are ignored.
    generation: Arc<AtomicU64>,
    model: Rc<VecModel<ViewPage>>,
    /// Width in pixels each page was asked for; 0: not at all.
    asked: RefCell<Vec<u32>>,
    /// First and last wanted page, read by the worker to skip what was scrolled past.
    wanted: Arc<Mutex<(usize, usize)>>,
    /// The first page as the lists show it, until it is drawn.
    cover: RefCell<Image>,
    /// What is drawn sharply, on top of the pages.
    parts: Rc<VecModel<ViewPart>>,
    /// The part of the document that was asked for last to be drawn sharply; and how many were.
    close: Cell<Option<Look>>,
    closer: Arc<AtomicU64>,
    last: Cell<Look>,
}

#[allow(clippy::new_without_default)] // it starts a thread
impl Pages {
    pub fn new() -> Pages {
        Pages {
            worker: Worker::new("pages"),
            open: Default::default(),
            generation: Default::default(),
            model: Default::default(),
            asked: Default::default(),
            wanted: Default::default(),
            cover: Default::default(),
            parts: Default::default(),
            close: Default::default(),
            closer: Default::default(),
            last: Default::default(),
        }
    }

    pub fn close(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.model.set_vec(vec![]);
        self.asked.borrow_mut().clear();
        self.cover.take();
        self.stay_away();
        let open = self.open.clone();
        self.worker
            .run(move || *open.lock().unwrap() = None, |_, _| {});
    }

    /// Something to look at until the file is there: the picture of the first page the lists have. `file` holds it a
    /// little larger.
    pub fn cover(&self, c: &Ctl, picture: Option<Image>, file: PathBuf) {
        if let Some(p) = picture {
            self.show_cover(c, p);
        }
        let (generation, current) = (self.current(), self.generation.clone());
        self.worker.run(
            move || {
                (current.load(Ordering::SeqCst) == generation)
                    .then(|| render::thumbnail(&file, 1000).ok().map(|i| to_buffer(&i)))
                    .flatten()
            },
            move |c, b| {
                if let Some(b) = b
                    && c.pages.current() == generation
                {
                    c.pages.show_cover(c, Image::from_rgba8(b));
                }
            },
        );
    }

    fn show_cover(&self, c: &Ctl, picture: Image) {
        let size = picture.size();
        self.cover.replace(picture.clone());
        match self.model.row_data(0) {
            // the pages are known already, but this one was not drawn yet
            Some(p) if !p.ready => self.model.set_row_data(0, ViewPage { picture, ..p }),
            Some(_) => {}
            None if size.width > 0 => {
                self.layout(c, &[size.height as f32 / size.width as f32]);
                // resets zoom and position, and makes the view report what it shows
                let ui = c.app.global::<Ui>();
                ui.set_view_generation(ui.get_view_generation() + 1);
            }
            None => {}
        }
    }

    fn current(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Show the file at `path`; call after `close`.
    pub fn show(&self, path: PathBuf, mime: String) {
        let generation = self.current();
        let (open, current) = (self.open.clone(), self.generation.clone());
        self.worker.run(
            move || {
                if current.load(Ordering::SeqCst) != generation {
                    return Err(String::new());
                }
                let v = Viewer::open(&path, &mime)
                    .map_err(|e| whitepaper_mobile_core::util::say(&e))?;
                if let Viewer::Text(t) = &v {
                    // an empty text would look like an empty document
                    let t = if t.trim().is_empty() { "(empty)" } else { t };
                    return Ok((Some(pieces(t)), vec![]));
                }
                let ratios: Vec<f32> = (0..v.pages()).map(|i| v.ratio(i)).collect();
                *open.lock().unwrap() = Some(v);
                Ok((None, ratios))
            },
            move |c, res| {
                if c.pages.current() != generation {
                    return;
                }
                let ui = c.app.global::<Ui>();
                ui.set_view_loading(false);
                match res {
                    Err(e) => c.pages.fail(c, &e),
                    Ok((Some(t), _)) => {
                        c.pages.model.set_vec(vec![]);
                        ui.set_view_text(Rc::new(VecModel::from(t)).into())
                    }
                    Ok((None, ratios)) => c.pages.begin(c, &ratios),
                }
            },
        );
    }

    /// There is nothing to show, and why.
    pub fn fail(&self, c: &Ctl, why: &str) {
        self.model.set_vec(vec![]);
        let ui = c.app.global::<Ui>();
        ui.set_view_loading(false);
        ui.set_view_problem(why.into());
    }

    /// The document is open. Whoever looks at its cover already stays where they are.
    fn begin(&self, c: &Ctl, ratios: &[f32]) {
        let fresh = self.model.row_count() == 0;
        self.layout(c, ratios);
        *self.asked.borrow_mut() = vec![0; ratios.len()];
        let mut l = self.last.get();
        if fresh {
            let ui = c.app.global::<Ui>();
            ui.set_view_generation(ui.get_view_generation() + 1);
            (l.x, l.y) = (0.0, 0.0);
        }
        self.moved(c, l);
    }

    fn layout(&self, c: &Ctl, ratios: &[f32]) {
        let mut top = 0.0;
        let mut pages: Vec<ViewPage> = ratios
            .iter()
            .map(|r| {
                let p = ViewPage {
                    picture: Image::default(),
                    ready: false,
                    ratio: *r,
                    top,
                };
                top += r + GAP;
                p
            })
            .collect();
        if let Some(p) = pages.first_mut() {
            p.picture = self.cover.borrow().clone();
        }
        self.model.set_vec(pages);
        let ui = c.app.global::<Ui>();
        ui.set_view_pages(ModelRc::from(self.model.clone()));
        ui.set_view_parts(ModelRc::from(self.parts.clone()));
        ui.set_view_height(top - GAP);
    }

    /// The view shows something else now.
    pub fn moved(&self, c: &Ctl, l: Look) {
        self.last.set(l);
        let n = self.model.row_count();
        // nothing to draw, or only its cover
        if n == 0 || l.px <= 0.0 || self.asked.borrow().len() != n {
            return;
        }
        // as wide as the view, however much it is enlarged
        let px = (l.w * l.px).round() as u32;
        let rows: Vec<ViewPage> = self.model.iter().collect();
        let visible = |p: &ViewPage| p.top < l.y + l.h && p.top + p.ratio > l.y;
        let first = rows.iter().position(visible).unwrap_or(0);
        let last = rows.iter().rposition(visible).unwrap_or(first);
        // the page that takes the middle of the screen, or the next one if a gap does
        let middle = l.y + l.h / 2.0;
        let at = rows
            .iter()
            .position(|p| p.top + p.ratio > middle)
            .unwrap_or(last);
        c.app.global::<Ui>().set_view_page(at as i32 + 1);
        let (from, to) = (first.saturating_sub(1), (last + 1).min(n - 1));
        *self.wanted.lock().unwrap() = (from, to);
        {
            let mut asked = self.asked.borrow_mut();
            for (i, r) in rows.iter().enumerate() {
                if (i + 2 < from || i > to + 2) && asked[i] != 0 {
                    asked[i] = 0;
                    self.model.set_row_data(
                        i,
                        ViewPage {
                            picture: Image::default(),
                            ready: false,
                            ..r.clone()
                        },
                    );
                }
            }
            // the visible ones first
            let order = (first..=last).chain(from..first).chain(last + 1..to + 1);
            for i in order {
                if asked[i].abs_diff(px) * 20 > px {
                    asked[i] = px;
                    self.draw(i, px);
                }
            }
        }
        if l.px > px as f32 * CLOSE {
            self.look_closely(&rows, l);
        } else {
            self.stay_away();
        }
    }

    fn draw(&self, page: usize, px: u32) {
        let generation = self.current();
        let (open, current, wanted) = (
            self.open.clone(),
            self.generation.clone(),
            self.wanted.clone(),
        );
        self.worker.run(
            move || {
                let (a, b) = *wanted.lock().unwrap();
                if current.load(Ordering::SeqCst) != generation || page < a || page > b {
                    return None;
                }
                let v = open.lock().unwrap();
                Some(v.as_ref()?.render(page, px).map(|i| to_buffer(&i)))
            },
            move |c, res| {
                let p = &c.pages;
                if p.current() != generation {
                    return;
                }
                match res {
                    // skipped: may be asked for again
                    None => {
                        if let Some(a) = p.asked.borrow_mut().get_mut(page)
                            && *a == px
                        {
                            *a = 0;
                        }
                    }
                    Some(Ok(b)) => {
                        // evicted meanwhile
                        if p.asked.borrow().get(page).is_none_or(|a| *a == 0) {
                            return;
                        }
                        if let Some(r) = p.model.row_data(page) {
                            p.model.set_row_data(
                                page,
                                ViewPage {
                                    picture: Image::from_rgba8(b),
                                    ready: true,
                                    ..r
                                },
                            );
                        }
                    }
                    Some(Err(e)) => c.toast(&whitepaper_mobile_core::util::say(&e)),
                }
            },
        );
    }

    /// Draw what is on the screen, and a little around it, as it is enlarged.
    fn look_closely(&self, pages: &[ViewPage], l: Look) {
        let height = pages.last().map_or(0.0, |p| p.top + p.ratio);
        let seen = l.on_paper(height);
        let enough = |c: &Look| {
            let has = c.on_paper(height);
            let covers = |i: usize, sign: f32| (seen[i] - has[i]) * sign >= -0.001;
            (c.px - l.px).abs() * 50.0 < l.px
                && covers(0, 1.0)
                && covers(1, 1.0)
                && covers(2, -1.0)
                && covers(3, -1.0)
        };
        if self.close.get().as_ref().is_some_and(enough) {
            return;
        }
        let wide = Look {
            x: l.x - l.w * MARGIN,
            y: l.y - l.h * MARGIN,
            w: l.w * (1.0 + 2.0 * MARGIN),
            h: l.h * (1.0 + 2.0 * MARGIN),
            px: l.px,
        };
        self.close.set(Some(wide));
        let [left, top, right, bottom] = wide.on_paper(height);
        let px = l.px;
        let cuts: Vec<Cut> = (pages.iter().enumerate())
            .filter_map(|(page, p)| {
                let (a, b) = (top.max(p.top) - p.top, bottom.min(p.top + p.ratio) - p.top);
                let (x, y) = ((left * px) as u32, (a * px) as u32);
                let (w, h) = ((right * px).ceil() as u32 - x, (b * px).ceil() as u32);
                (b > a && w > 0).then(|| Cut {
                    page,
                    top: p.top,
                    rect: [x, y, w, h - y],
                })
            })
            .collect();
        let number = self.closer.fetch_add(1, Ordering::SeqCst) + 1;
        let generation = self.current();
        let (open, latest) = (self.open.clone(), self.closer.clone());
        self.worker.run(
            move || {
                // moved on meanwhile
                if latest.load(Ordering::SeqCst) != number {
                    return None;
                }
                let v = open.lock().unwrap();
                let v = v.as_ref()?;
                let draw = |c: Cut| {
                    let i = v.part(c.page, px.round() as u32, c.rect).ok()?;
                    Some((c, to_buffer(&i)))
                };
                Some(cuts.into_iter().filter_map(draw).collect::<Vec<_>>())
            },
            move |c, res| {
                let p = &c.pages;
                // with a finger on it the next one is asked for already; until that is there this one is better than none
                let same = p.close.get().is_some_and(|l| l.px == px) && p.current() == generation;
                if let Some(l) = res.filter(|_| same) {
                    let parts = l.into_iter().map(|(c, b)| {
                        let [x, y, w, h] = c.rect.map(|v| v as f32 / px);
                        ViewPart {
                            picture: Image::from_rgba8(b),
                            x,
                            y: c.top + y,
                            width: w,
                            height: h,
                        }
                    });
                    p.parts.set_vec(parts.collect::<Vec<_>>());
                }
            },
        );
    }

    /// The pages themselves are sharp enough.
    fn stay_away(&self) {
        if self.close.take().is_some() {
            self.closer.fetch_add(1, Ordering::SeqCst);
            self.parts.set_vec(vec![]);
        }
    }
}
