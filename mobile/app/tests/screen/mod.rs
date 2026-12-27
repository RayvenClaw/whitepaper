//! Runs the app's real screens without a display: finds controls by their accessible label, taps
//! them with pointer events, and stores pictures of what is drawn.
pub mod library;

use i_slint_backend_testing::{ElementHandle, ElementQuery};
use i_slint_core::{input::TouchPhase, lengths::logical_point_from_api, platform::InternalEvent};
use slint::{
    ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel,
    platform::{
        EventLoopProxy, Platform, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::{
    cell::{Cell, RefCell},
    hash::{BuildHasher, RandomState},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use whitepaper_app::{
    ctl::{self, Ctl},
    phone::{Event, Incoming, Phone, Shot},
};
use whitepaper_mobile_core::{Engine, backup::Folder, door::PhoneKey, sync::Connection, util};

/// What other threads have to tell the screen, and when it gets there.
type Queue = Arc<Mutex<Vec<(Instant, Box<dyn FnOnce() + Send>)>>>;

/// `LATE=300 cargo test`: every answer takes so many milliseconds longer, as on a busy machine. Finds what does not wait for it.
static LATE: LazyLock<Duration> = LazyLock::new(|| millis("LATE"));
/// `SLOW=40 cargo test`: every picture takes up to so many milliseconds longer, one more than the other, as on another machine.
/// Finds what depends on when they come.
static SLOW: LazyLock<Duration> = LazyLock::new(|| millis("SLOW"));
fn millis(name: &str) -> Duration {
    Duration::from_millis(std::env::var(name).map_or(0, |v| v.parse().unwrap()))
}

struct Proxy(Queue);
impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(
        &self,
        f: Box<dyn FnOnce() + Send>,
    ) -> Result<(), slint::EventLoopError> {
        self.0.lock().unwrap().push((Instant::now() + *LATE, f));
        Ok(())
    }
}
struct Headless {
    window: RefCell<Option<Rc<MinimalSoftwareWindow>>>,
    queue: Queue,
    start: Instant,
}
thread_local!(static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) });
thread_local! {
    /// The time as the screen sees it, if it is held; and how far it is ahead of the real one since it was.
    static CLOCK: Cell<(Option<Duration>, Duration)> = const { Cell::new((None, Duration::ZERO)) };
}
/// Let the screen believe that so much time went by.
fn skip(by: Duration) {
    let (held, ahead) = CLOCK.get();
    CLOCK.set((held.map(|h| h + by), ahead + by));
}
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        *self.window.borrow_mut() = Some(w.clone());
        WINDOW.set(Some(w.clone()));
        Ok(w)
    }
    fn duration_since_start(&self) -> Duration {
        let now = self.start.elapsed();
        CLOCK.with(|c| {
            let (held, ahead) = c.get();
            held.unwrap_or(now + ahead)
        })
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy(self.queue.clone())))
    }
}

/// Once per process.
pub fn init() -> Queue {
    let queue = Queue::default();
    slint::platform::set_platform(Box::new(Headless {
        window: Default::default(),
        queue: queue.clone(),
        start: Instant::now(),
    }))
    .unwrap();
    queue
}

pub struct FakePhone {
    pub dir: PathBuf,
    pub net: Mutex<Option<Connection>>,
    pub photo: Mutex<Option<Vec<u8>>>,
    /// So many further pages the scanner takes before it is closed.
    pub more_photos: Mutex<usize>,
    pub files: Mutex<Vec<(String, Vec<u8>)>>,
    pub scheduled: Mutex<(bool, bool)>,
    pub handed_over: Mutex<Option<(PathBuf, String, bool)>>,
    pub left: Mutex<usize>,
    /// Whether the finger is the right one.
    pub finger: Mutex<bool>,
    pub told: Mutex<Vec<String>>,
    /// Texts given to other apps.
    pub sent: Mutex<Vec<String>>,
}
struct Dir(PathBuf);
impl Folder for Dir {
    fn list(&self) -> anyhow::Result<Vec<String>> {
        Ok(std::fs::read_dir(&self.0)?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect())
    }
    fn create(&self, n: &str) -> anyhow::Result<std::fs::File> {
        Ok(std::fs::File::create(self.0.join(n))?)
    }
    fn open(&self, n: &str) -> anyhow::Result<std::fs::File> {
        Ok(std::fs::File::open(self.0.join(n))?)
    }
    fn delete(&self, n: &str) -> anyhow::Result<()> {
        Ok(std::fs::remove_file(self.0.join(n))?)
    }
}
impl Phone for FakePhone {
    fn network(&self) -> Option<Connection> {
        *self.net.lock().unwrap()
    }
    fn dark(&self) -> bool {
        false
    }
    fn take_photo(&self, to: &Path, what: Shot) -> anyhow::Result<()> {
        if let Some(p) = self.photo.lock().unwrap().as_ref() {
            std::fs::write(to, p)?;
            let more = *self.more_photos.lock().unwrap();
            for n in (0..more).filter(|_| what == Shot::Pages) {
                std::fs::write(to.with_extension(format!("{}.jpg", n + 2)), p)?;
            }
        }
        ctl::event(Event::Photo);
        Ok(())
    }
    fn pick_files(&self, pictures: bool) -> anyhow::Result<()> {
        let dir = self.dir.join("incoming");
        std::fs::create_dir_all(&dir)?;
        let l = self
            .files
            .lock()
            .unwrap()
            .iter()
            .map(|(name, b)| {
                let path = dir.join(util::unique());
                std::fs::write(&path, b).unwrap();
                Incoming {
                    path,
                    name: name.clone(),
                    mime: "application/octet-stream".into(),
                }
            })
            .collect();
        ctl::event(if pictures {
            Event::Pictures(l)
        } else {
            Event::Files(l)
        });
        Ok(())
    }
    fn pick_backup_target(&self, name: &str) -> anyhow::Result<()> {
        ctl::event(Event::BackupTo(
            self.dir.parent().unwrap().join(name).display().to_string(),
        ));
        Ok(())
    }
    fn pick_backup(&self) -> anyhow::Result<()> {
        let d = self.dir.parent().unwrap();
        let mut l: Vec<PathBuf> = std::fs::read_dir(d)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.display().to_string().contains(".tar.zst"))
            .collect();
        l.sort();
        ctl::event(Event::RestoreFrom(l.pop().unwrap().display().to_string()));
        Ok(())
    }
    fn pick_folder(&self) -> anyhow::Result<()> {
        ctl::event(Event::Folder("Documents/Backups".into()));
        Ok(())
    }
    fn pick_notes(&self) -> anyhow::Result<()> {
        let path = self.dir.join("note");
        std::fs::write(&path, "# Garden plan\n\n- [ ] tomatoes")?;
        ctl::event(Event::Notes(vec![Incoming {
            path,
            name: "garden.md".into(),
            mime: "text/plain".into(),
        }]));
        Ok(())
    }
    fn pick_save(&self, name: &str) -> anyhow::Result<()> {
        let to = self.dir.parent().unwrap().join(name);
        ctl::event(Event::SaveTo(to.display().to_string()));
        Ok(())
    }
    fn pick_import(&self) -> anyhow::Result<()> {
        let to = self.dir.parent().unwrap().join("export.zip");
        ctl::event(Event::ImportFrom(
            to.display().to_string(),
            "export.zip".into(),
        ));
        Ok(())
    }
    fn send_text(&self, text: &str) -> anyhow::Result<()> {
        self.sent.lock().unwrap().push(text.into());
        Ok(())
    }
    fn unlock(&self) -> anyhow::Result<()> {
        ctl::event(Event::Unlocked(*self.finger.lock().unwrap()));
        Ok(())
    }
    fn open_link(&self, _: &str) -> anyhow::Result<()> {
        Ok(())
    }
    fn notify(&self, title: &str, text: &str, _: i64) {
        self.told.lock().unwrap().push(format!("{title}: {text}"));
    }
    fn open_chosen(&self, h: &str, write: bool) -> anyhow::Result<std::fs::File> {
        Ok(if write {
            std::fs::File::create(h)?
        } else {
            std::fs::File::open(h)?
        })
    }
    fn delete_chosen(&self, h: &str) {
        let _ = std::fs::remove_file(h);
    }
    fn folder(&self) -> Option<Box<dyn Folder>> {
        Some(Box::new(Dir(self.dir.parent().unwrap().join("auto"))))
    }
    fn hand_over(&self, f: &Path, name: &str, _mime: &str, share: bool) -> anyhow::Result<()> {
        *self.handed_over.lock().unwrap() = Some((f.to_path_buf(), name.into(), share));
        Ok(())
    }
    fn schedule(&self, waiting: bool, backups: bool) {
        *self.scheduled.lock().unwrap() = (waiting, backups);
    }
    fn leave(&self) {
        *self.left.lock().unwrap() += 1;
    }
}

pub struct Screen {
    pub ctl: Rc<Ctl>,
    pub phone: Arc<FakePhone>,
    pub engine: Arc<Engine>,
    queue: Queue,
    window: Rc<MinimalSoftwareWindow>,
    /// How long the screen's thread was busy with one thing at most, and with all of them, without drawing.
    pub longest: Cell<Duration>,
    pub busy: Cell<Duration>,
}

pub const SCALE: f32 = 2.0;
// a tall, large phone such as the Nothing Phone (3)
pub const WIDTH: u32 = 420;
pub const HEIGHT: u32 = 933;

impl Screen {
    pub fn start(queue: &Queue, dir: &Path) -> Screen {
        Screen::with_key(queue, dir, None)
    }

    pub fn with_key(queue: &Queue, dir: &Path, key: Option<Arc<dyn PhoneKey>>) -> Screen {
        let phone = Arc::new(FakePhone {
            dir: dir.to_path_buf(),
            net: Mutex::new(Some(Connection { free: true })),
            photo: Default::default(),
            more_photos: Default::default(),
            files: Default::default(),
            scheduled: Default::default(),
            handed_over: Default::default(),
            left: Default::default(),
            finger: Mutex::new(true),
            told: Default::default(),
            sent: Default::default(),
        });
        let engine = whitepaper_app::engine(dir, key);
        let ctl = Ctl::start(engine.clone(), phone.clone()).unwrap();
        ctl.app.show().unwrap();
        let window = WINDOW.with_borrow(|w| w.clone()).unwrap();
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: SCALE,
        });
        window.set_size(PhysicalSize::new(
            (WIDTH as f32 * SCALE) as u32,
            (HEIGHT as f32 * SCALE) as u32,
        ));
        let s = Screen {
            ctl,
            phone,
            engine,
            queue: queue.clone(),
            window,
            longest: Default::default(),
            busy: Default::default(),
        };
        // its camera hole and gesture bar
        i_slint_core::window::WindowInner::from_pub(s.ctl.app.window()).set_window_item_safe_area(
            i_slint_core::lengths::LogicalEdges::new(44.0, 24.0, 0.0, 0.0),
        );
        s.pump(50);
        s
    }

    fn turn(&self) {
        if !SLOW.is_zero() {
            let some = RandomState::new().hash_one(0) as f64 / u64::MAX as f64;
            std::thread::sleep(SLOW.mul_f64(some));
        }
        let there: Vec<_> = {
            let mut q = self.queue.lock().unwrap();
            let n = q.partition_point(|(at, _)| *at <= Instant::now());
            q.drain(..n).collect()
        };
        for (_, f) in there {
            self.timed(f);
        }
        self.timed(slint::platform::update_timers_and_animations);
    }
    /// No answer is on its way to the screen.
    pub fn quiet(&self) -> bool {
        self.queue.lock().unwrap().is_empty()
    }
    fn timed(&self, f: impl FnOnce()) {
        let t = Instant::now();
        f();
        let d = t.elapsed();
        self.longest.set(self.longest.get().max(d));
        self.busy.set(self.busy.get() + d);
    }
    /// Like `pump`, but draws nothing: the build machine draws without a graphics chip.
    pub fn pump_quietly(&self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.turn();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    pub fn pump(&self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.turn();
            self.draw();
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    pub fn until(&self, what: &str, f: impl Fn(&Screen) -> bool) {
        let end = Instant::now() + Duration::from_secs(180);
        while !f(self) {
            if Instant::now() > end {
                self.shot("failed");
                panic!(
                    "waited in vain for: {what}\non the screen: {:#?}",
                    self.labels()
                );
            }
            self.pump(10);
        }
        self.pump(20);
    }

    /// Nobody taps what still moves: let it arrive, faster than on a phone.
    pub fn settle(&self) {
        for _ in 0..3 {
            if !self.window.has_active_animations() {
                return;
            }
            // what comes and goes counts pictures, too, but not whether they were drawn
            for _ in 0..12 {
                skip(Duration::from_millis(30));
                self.turn();
            }
            self.draw();
        }
    }

    fn draw(&self) -> Vec<Rgb8Pixel> {
        let size = self.window.size();
        let (w, h) = (size.width as usize, size.height as usize);
        let mut b = vec![Rgb8Pixel::new(255, 0, 255); w * h];
        self.window.draw_if_needed(|r| {
            r.render(&mut b, w);
        });
        b
    }
    pub fn shot(&self, name: &str) {
        if std::env::var_os("SCREENSHOTS").is_some() {
            self.settle();
            self.picture(name);
        }
    }
    /// What is on the screen right now, also if it moves.
    fn picture(&self, name: &str) {
        let Some(d) = std::env::var_os("SCREENSHOTS") else {
            return;
        };
        std::fs::create_dir_all(&d).unwrap();
        self.window.request_redraw();
        let b = self.draw();
        let raw: Vec<u8> = b.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        let size = self.window.size();
        image::save_buffer(
            Path::new(&d).join(format!("{name}.png")),
            &raw,
            size.width,
            size.height,
            image::ColorType::Rgb8,
        )
        .unwrap();
    }

    /// Pictures of something that moves, so many milliseconds after `f` set it going.
    pub fn film(&self, name: &str, at: &[u64], f: impl FnOnce()) {
        let real = Instant::now();
        let start = Duration::from(i_slint_core::animations::current_tick());
        let ahead = CLOCK.get().1;
        CLOCK.set((Some(start), ahead));
        f();
        // sixty pictures a second, as on a phone
        let end = at.last().copied().unwrap_or(0);
        let mut left = at.iter().copied().peekable();
        for ms in (0..=end + 16).step_by(16) {
            CLOCK.set((Some(start + Duration::from_millis(ms)), ahead));
            self.turn();
            if left.next_if(|t| *t <= ms).is_some() {
                self.picture(&format!("{name}-{ms:03}"));
            } else {
                self.draw();
            }
        }
        // the clock never goes back
        let last = Duration::from_millis(end + 16);
        CLOCK.set((
            None,
            ahead + last.saturating_sub(real.elapsed()) + Duration::from_millis(1),
        ));
        self.pump(50);
    }

    fn all(&self) -> Vec<ElementHandle> {
        ElementQuery::from_root(&self.ctl.app)
            .match_descendants()
            .find_all()
    }
    pub fn labels(&self) -> Vec<String> {
        let mut l: Vec<String> = self
            .all()
            .iter()
            .filter(|e| self.visible(e))
            .filter_map(|e| e.accessible_label())
            .map(|l| l.to_string())
            .collect();
        // an element of an element has the same label
        l.dedup();
        l
    }
    fn visible(&self, e: &ElementHandle) -> bool {
        let (p, s) = (e.absolute_position(), e.size());
        let (x, y) = (p.x + s.width / 2.0, p.y + s.height / 2.0);
        s.width > 0.0
            && s.height > 0.0
            && x >= 0.0
            && y >= 0.0
            && x <= WIDTH as f32
            && y <= HEIGHT as f32
    }
    pub fn find(&self, label: &str) -> Option<ElementHandle> {
        // the last one is the one on top
        self.all()
            .into_iter()
            .rfind(|e| e.accessible_label().is_some_and(|l| l == label) && self.visible(e))
    }
    /// How high it begins, also if most of it is beyond the edges.
    pub fn top_of(&self, label: &str) -> Option<f32> {
        let e = self.all().into_iter();
        let mut e = e.filter(|e| e.accessible_label().is_some_and(|l| l == label));
        e.next_back().map(|e| e.absolute_position().y)
    }
    pub fn has(&self, label: &str) -> bool {
        self.labels().iter().any(|l| l.contains(label))
    }
    pub fn wait(&self, label: &str) {
        self.until(label, |s| s.has(label));
    }
    /// The way fingers arrive on Android.
    fn finger(&self, id: i32, at: (f32, f32), phase: TouchPhase) {
        self.ctl
            .app
            .window()
            .dispatch_event(WindowEvent::internal(InternalEvent::Touch {
                id,
                position: logical_point_from_api(LogicalPosition::new(at.0, at.1)),
                phase,
                event_time: None,
                history: Default::default(),
            }));
    }
    /// What other threads have to tell does not come between pressing and letting go: it may move what is pressed.
    fn press(&self, at: (f32, f32)) {
        self.finger(0, at, TouchPhase::Started);
        self.timed(slint::platform::update_timers_and_animations);
        self.finger(0, at, TouchPhase::Ended);
    }
    pub fn tap_at(&self, x: f32, y: f32) {
        self.settle();
        self.press((x, y));
        self.pump(30);
    }
    pub fn double_tap(&self, x: f32, y: f32) {
        self.settle();
        self.by_the_clock(|pass| {
            for _ in 0..2 {
                self.finger(0, (x, y), TouchPhase::Started);
                pass(40);
                self.finger(0, (x, y), TouchPhase::Ended);
                pass(80);
            }
        });
        self.pump(30);
        self.settle();
    }
    /// A tap on what is there now, without waiting for anything.
    pub fn touch(&self, label: &str) {
        let e = self.find(label).expect(label);
        let (p, s) = (e.absolute_position(), e.size());
        self.press((p.x + s.width / 2.0, p.y + s.height / 2.0));
        self.turn();
    }
    /// The next picture comes so many milliseconds later.
    pub fn picture_after(&self, ms: u64) {
        self.by_the_clock(|pass| pass(ms));
    }
    pub fn touch_twice(&self, x: f32, y: f32) {
        for _ in 0..2 {
            self.press((x, y));
            self.turn();
        }
    }
    /// A finger pushes what lies at `from` so far to the right, stops for a picture and lets go.
    pub fn push(&self, from: (f32, f32), by: f32, name: &str) {
        self.settle();
        self.finger(0, from, TouchPhase::Started);
        for i in 1..=10 {
            self.finger(
                0,
                (from.0 + by * i as f32 / 10.0, from.1),
                TouchPhase::Moved,
            );
            self.pump(12);
        }
        self.picture(name);
        self.finger(0, (from.0 + by, from.1), TouchPhase::Ended);
    }
    /// While `f` runs, time passes on the screen only as `f` says: what a finger does takes as long there on a busy machine
    /// as on an idle one.
    fn by_the_clock(&self, f: impl FnOnce(&dyn Fn(u64))) {
        let real = Instant::now();
        let start = Duration::from(i_slint_core::animations::current_tick());
        let ahead = CLOCK.get().1;
        CLOCK.set((Some(start), ahead));
        f(&|ms| {
            let held = CLOCK.get().0.unwrap_or(start);
            CLOCK.set((Some(held + Duration::from_millis(ms)), ahead));
            self.turn();
        });
        // the clock never goes back
        let passed = CLOCK.get().0.unwrap_or(start) - start;
        let more = passed.saturating_sub(real.elapsed()) + Duration::from_millis(1);
        CLOCK.set((None, ahead + more));
    }
    /// A finger goes from one place to another in so many steps of so many milliseconds, whatever moves there now.
    pub fn slide(&self, from: (f32, f32), to: (f32, f32), steps: u16, ms: u64) {
        self.by_the_clock(|pass| {
            self.finger(0, from, TouchPhase::Started);
            self.turn();
            for i in 1..=steps {
                pass(ms);
                let t = i as f32 / steps as f32;
                let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                self.finger(0, at, TouchPhase::Moved);
                self.turn();
                self.draw();
            }
            self.finger(0, to, TouchPhase::Ended);
            self.turn();
        });
    }
    /// A quick thumb: down, along and up again within 50 ms.
    pub fn flick(&self, from: (f32, f32), to: (f32, f32)) {
        self.settle();
        self.slide(from, to, 6, 8);
    }
    /// A second finger comes, and the first one is lifted; then the second one.
    pub fn other_finger(&self, first: (f32, f32), second: (f32, f32)) {
        self.settle();
        self.finger(0, first, TouchPhase::Started);
        self.pump(20);
        self.finger(1, second, TouchPhase::Started);
        self.pump(20);
        self.finger(0, first, TouchPhase::Ended);
        self.pump(20);
        self.finger(1, second, TouchPhase::Moved);
        self.pump(20);
        self.finger(1, second, TouchPhase::Ended);
        self.pump(50);
    }
    /// A mouse or pen is moved above the screen, and goes away if `off`.
    pub fn hover(&self, from: (f32, f32), to: (f32, f32), off: bool) {
        self.settle();
        for i in 0..=10 {
            let t = i as f32 / 10.0;
            let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            let position = LogicalPosition::new(x, y);
            (self.ctl.app.window()).dispatch_event(WindowEvent::PointerMoved { position });
            self.pump(5);
        }
        if off {
            (self.ctl.app.window()).dispatch_event(WindowEvent::PointerExited);
            self.pump(20);
        }
    }
    /// A finger stays for a while.
    pub fn hold(&self, at: (f32, f32), ms: u64) {
        self.settle();
        self.by_the_clock(|pass| {
            self.finger(0, at, TouchPhase::Started);
            for _ in 0..ms / 20 {
                pass(20);
            }
            self.finger(0, at, TouchPhase::Ended);
        });
        self.pump(50);
    }
    /// Two fingers around `c` moving apart from `from` to `to`.
    pub fn pinch(&self, c: (f32, f32), from: f32, to: f32) {
        self.settle();
        let at = |d: f32| ((c.0 - d / 2.0, c.1), (c.0 + d / 2.0, c.1));
        let (a, b) = at(from);
        self.finger(0, a, TouchPhase::Started);
        self.finger(1, b, TouchPhase::Started);
        for i in 1..=10 {
            let (a, b) = at(from + (to - from) * i as f32 / 10.0);
            self.finger(0, a, TouchPhase::Moved);
            self.finger(1, b, TouchPhase::Moved);
            self.pump(12);
        }
        let (a, b) = at(to);
        self.finger(1, b, TouchPhase::Ended);
        self.finger(0, a, TouchPhase::Ended);
        self.pump(30);
        self.settle();
    }
    pub fn tap(&self, label: &str) {
        self.until(label, |s| s.find(label).is_some());
        self.settle();
        let Some(e) = self.find(label) else {
            // drawn anew just now
            return self.tap(label);
        };
        let (p, s) = (e.absolute_position(), e.size());
        // at once: a moment later it may be somewhere else
        self.press((p.x + s.width / 2.0, p.y + s.height / 2.0));
        self.pump(30);
    }
    /// A finger that takes its time.
    pub fn drag(&self, from: (f32, f32), to: (f32, f32)) {
        self.settle();
        self.slide(from, to, 10, 60);
        self.pump(50);
    }
    /// Pull the page down from its top, stopping for a look half way.
    pub fn pull(&self) {
        self.settle();
        self.finger(0, (200.0, 300.0), TouchPhase::Started);
        for i in 1..=15 {
            self.finger(0, (200.0, 300.0 + 10.0 * i as f32), TouchPhase::Moved);
            self.pump(12);
        }
        self.shot("04b-pull");
        self.finger(0, (200.0, 450.0), TouchPhase::Ended);
        self.pump(50);
    }
    pub fn resize(&self, w: f32, h: f32) {
        self.window
            .set_size(PhysicalSize::new((w * SCALE) as u32, (h * SCALE) as u32));
        self.pump(60);
        self.settle();
    }
    /// With a system font half as large again on a small phone, and with the phone on its side.
    pub fn stretched(&self, name: &str) {
        let ctx = i_slint_core::window::WindowInner::from_pub(self.ctl.app.window())
            .context()
            .clone();
        let size = |w: f32, h: f32| PhysicalSize::new((w * SCALE) as u32, (h * SCALE) as u32);
        self.settle();
        ctx.set_platform_default_font_size(Some(i_slint_core::lengths::LogicalLength::new(24.0)));
        self.window.set_size(size(360.0, 740.0));
        self.pump(80);
        self.shot(&format!("{name}-large"));
        ctx.set_platform_default_font_size(None);
        self.window.set_size(size(HEIGHT as f32, 400.0));
        self.pump(80);
        self.shot(&format!("{name}-wide"));
        self.window.set_size(size(WIDTH as f32, HEIGHT as f32));
        self.pump(60);
    }
    /// On the narrowest phones nothing may reach beyond the edge of the screen.
    pub fn narrow(&self, name: &str) {
        let width = 320.0;
        let size = |w: f32| PhysicalSize::new((w * SCALE) as u32, (HEIGHT as f32 * SCALE) as u32);
        self.window.set_size(size(width));
        self.pump(60);
        self.settle();
        let mut wide = vec![];
        for e in self.all() {
            let (x, w) = (e.absolute_position().x, e.size().width);
            // elements of the page behind and list rows not in use have no size or a place far away
            // rows of chips, and the shelf with the latest documents, scroll sideways on purpose
            let sideways = ["Sort", "Date", "Filter", "Filters"];
            let days = |l: &str| {
                ["Last ", "This ", "Search for ", "Recently added: "]
                    .iter()
                    .any(|s| l.starts_with(s))
            };
            if let Some(l) = e.accessible_label()
                && !sideways.contains(&l.as_str())
                && l != self.ctl.app.global::<whitepaper_app::Ui>().get_order_name()
                && !days(&l)
                && w > 0.0
                && (x < -0.5 || x + w > width + 0.5)
            {
                wide.push(format!("{l}: {x} + {w}"));
            }
        }
        assert!(wide.is_empty(), "{name} at {width}: {wide:#?}");
        self.window.set_size(size(WIDTH as f32));
        self.pump(60);
    }
    /// Scroll until the control is on the screen, then tap it.
    pub fn scroll_tap(&self, label: &str) {
        // a message may lie on it; tapping that only puts it away
        if self
            .ctl
            .app
            .global::<whitepaper_app::Ui>()
            .get_toast_action()
            .is_empty()
        {
            self.ctl
                .app
                .global::<whitepaper_app::Ui>()
                .set_toast("".into());
        }
        self.settle();
        for _ in 0..12 {
            if self
                .find(label)
                .is_some_and(|e| e.absolute_position().y + e.size().height < HEIGHT as f32 - 30.0)
            {
                self.pump(400);
                return self.tap(label);
            }
            self.drag((206.0, 640.0), (206.0, 400.0));
            self.pump(300);
        }
        panic!("{label} is nowhere: {:#?}", self.labels());
    }
    pub fn write(&self, field: &str, text: &str) {
        // what is on its way out may have something of that name, too
        self.settle();
        // a page that is drawn anew just now has other fields a moment later
        self.until(field, |s| {
            let e = s.find(field);
            e.inspect(|e| e.set_accessible_value(text)).is_some()
        });
    }
}
