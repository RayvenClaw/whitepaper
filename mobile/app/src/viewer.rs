//! Pages of the open document: drawn off the screen's thread, and only those near what is visible.
use crate::{
    Ui, ViewPage,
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
use whitepaper_mobile_core::render::Viewer;

/// Space between pages, as a share of their width.
const GAP: f32 = 0.02;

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
    last: Cell<(f32, f32, f32)>,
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
            last: Default::default(),
        }
    }

    pub fn close(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.model.set_vec(vec![]);
        self.asked.borrow_mut().clear();
        let open = self.open.clone();
        self.worker
            .run(move || *open.lock().unwrap() = None, |_, _| {});
    }

    /// Show the file at `path`; call after `close`.
    pub fn show(&self, path: PathBuf, mime: String) {
        let generation = self.generation.load(Ordering::SeqCst);
        let (open, current) = (self.open.clone(), self.generation.clone());
        self.worker.run(
            move || {
                if current.load(Ordering::SeqCst) != generation {
                    return Err(String::new());
                }
                let v = Viewer::open(&path, &mime)
                    .map_err(|e| whitepaper_mobile_core::util::say(&e))?;
                if let Viewer::Text(t) = &v {
                    return Ok((Some(t.clone()), vec![]));
                }
                let ratios: Vec<f32> = (0..v.pages()).map(|i| v.ratio(i)).collect();
                *open.lock().unwrap() = Some(v);
                Ok((None, ratios))
            },
            move |c, res| {
                if c.pages.generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let ui = c.app.global::<Ui>();
                ui.set_view_loading(false);
                match res {
                    Err(e) => ui.set_view_problem(e.into()),
                    // an empty text would look like an empty document
                    Ok((Some(t), _)) => {
                        ui.set_view_text(pieces(if t.trim().is_empty() { "(empty)" } else { &t }))
                    }
                    Ok((None, ratios)) => c.pages.layout(c, &ratios),
                }
            },
        );
    }

    fn layout(&self, c: &Ctl, ratios: &[f32]) {
        let mut top = 0.0;
        let pages: Vec<ViewPage> = ratios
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
        *self.asked.borrow_mut() = vec![0; pages.len()];
        self.model.set_vec(pages);
        let ui = c.app.global::<Ui>();
        ui.set_view_pages(ModelRc::from(self.model.clone()));
        ui.set_view_height(top - GAP);
        // resets zoom and position, and makes the view report what it shows
        ui.set_view_generation(ui.get_view_generation() + 1);
        let (y, h, w) = self.last.get();
        self.moved(c, y, h, w);
    }

    /// The view shows `height` from `top` (both as a share of the page width) with pages `width` wide.
    pub fn moved(&self, c: &Ctl, top: f32, height: f32, width: f32) {
        self.last.set((top, height, width));
        let n = self.model.row_count();
        if n == 0 || width <= 0.0 {
            return;
        }
        let px = (width * c.app.window().scale_factor()) as u32;
        let visible = |p: &ViewPage| p.top < top + height && p.top + p.ratio > top;
        let rows: Vec<ViewPage> = self.model.iter().collect();
        let first = rows.iter().position(visible).unwrap_or(0);
        let last = rows.iter().rposition(visible).unwrap_or(first);
        // the page that takes the middle of the screen, or the next one if a gap does
        let middle = top + height / 2.0;
        let at = rows
            .iter()
            .position(|p| p.top + p.ratio > middle)
            .unwrap_or(last);
        c.app.global::<Ui>().set_view_page(at as i32 + 1);
        let (from, to) = (first.saturating_sub(1), (last + 1).min(n - 1));
        *self.wanted.lock().unwrap() = (from, to);
        let mut asked = self.asked.borrow_mut();
        for (i, r) in rows.into_iter().enumerate() {
            if (i + 2 < from || i > to + 2) && asked[i] != 0 {
                asked[i] = 0;
                self.model.set_row_data(
                    i,
                    ViewPage {
                        picture: Image::default(),
                        ready: false,
                        ..r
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

    fn draw(&self, page: usize, px: u32) {
        let generation = self.generation.load(Ordering::SeqCst);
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
                if p.generation.load(Ordering::SeqCst) != generation {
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
}
