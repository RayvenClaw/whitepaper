//! The connection to Android. The Java side (`android/java`) is one method for requests and one for events.
use crate::{
    ctl::{self, Ctl},
    phone::{Event, Feel, Incoming, Phone, Shot},
};
use anyhow::{Result, anyhow, bail};
use data_encoding::BASE64;
use jni::{
    Env, EnvUnowned, JavaVM,
    errors::LogErrorAndDefault,
    jni_sig, jni_str,
    objects::{JByteBuffer, JClass, JFloatArray, JString, JValue},
    refs::Global,
    sys::{jboolean, jint, jlong},
};
use serde_json::Value;
use std::{
    fs::File,
    os::fd::FromRawFd,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use whitepaper_mobile_core::{
    Engine,
    backup::Folder,
    door::PhoneKey,
    live::{self, Live},
    sync::Connection,
};

/// Threads made by Rust do not find the app's classes by name, so the class is kept from the first call.
struct Bridge {
    vm: JavaVM,
    class: Global<JClass<'static>>,
    engine: Arc<Engine>,
}
static BRIDGE: OnceLock<Bridge> = OnceLock::new();

fn call(op: &str, args: [&str; 3]) -> Result<String> {
    let b = BRIDGE.get().ok_or_else(|| anyhow!("not started"))?;
    let r = b.vm.attach_current_thread(|env: &mut Env| -> jni::errors::Result<String> {
        env.with_local_frame(8, |env| {
            let s = [op, args[0], args[1], args[2]].map(|a| JString::from_str(env, a));
            let [op, a, c, d] = s;
            let (op, a, c, d) = (op?, a?, c?, d?);
            let out = env
                .call_static_method(
                    &b.class,
                    jni_str!("call"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&op), JValue::Object(&a), JValue::Object(&c), JValue::Object(&d)],
                )?
                .l()?;
            env.cast_local::<JString>(out)?.try_to_string(env)
        })
    })?;
    match r.strip_prefix('!') {
        Some(e) => bail!("{e}"),
        None => Ok(r),
    }
}

fn open(op: &str, a: &str, mode: &str) -> Result<File> {
    let fd: i32 = call(op, [a, mode, ""])?.parse()?;
    // SAFETY: Java detached this descriptor for us; nobody else owns or closes it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub struct Android;

struct Tree;
impl Folder for Tree {
    fn list(&self) -> Result<Vec<String>> {
        Ok(serde_json::from_str(&call("folder-list", [""; 3])?)?)
    }
    fn create(&self, name: &str) -> Result<File> {
        open("folder-create", name, "")
    }
    fn open(&self, name: &str) -> Result<File> {
        open("folder-open", name, "")
    }
    fn delete(&self, name: &str) -> Result<()> {
        call("folder-delete", [name, "", ""]).map(|_| ())
    }
}

/// The key lives in Android's key store, on most phones in a chip of its own: apps, backups and even
/// a rooted phone can at best use it, never copy it.
struct KeyStore;
impl PhoneKey for KeyStore {
    fn public(&self) -> Result<Vec<u8>> {
        Ok(BASE64.decode(call("key-public", [""; 3])?.as_bytes())?)
    }
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        let r = call("key-sign", [&BASE64.encode(message), "", ""])?;
        Ok(BASE64.decode(r.as_bytes())?)
    }
    fn forget(&self) {
        if let Err(e) = call("key-forget", [""; 3]) {
            log::error!("forgetting the key: {e:#}");
        }
    }
    fn name(&self) -> String {
        call("phone-name", [""; 3]).unwrap_or_default()
    }
}

impl Phone for Android {
    fn network(&self) -> Option<Connection> {
        match call("network", [""; 3]).ok()?.as_str() {
            "" => None,
            n => Some(Connection { free: n == "free" }),
        }
    }
    fn dark(&self) -> bool {
        call("dark", [""; 3]).is_ok_and(|v| v == "1")
    }
    fn take_photo(&self, to: &Path, what: Shot) -> Result<()> {
        let what = match what {
            Shot::Pages => "pages",
            Shot::Page => "page",
            Shot::Code => "code",
        };
        call("photo", [&to.to_string_lossy(), what, ""]).map(|_| ())
    }
    fn pick_files(&self, pictures: bool) -> Result<()> {
        call(if pictures { "pictures" } else { "files" }, [""; 3]).map(|_| ())
    }
    fn pick_backup_target(&self, name: &str) -> Result<()> {
        call("backup-to", [name, "", ""]).map(|_| ())
    }
    fn pick_backup(&self) -> Result<()> {
        call("restore-from", [""; 3]).map(|_| ())
    }
    fn pick_folder(&self) -> Result<()> {
        call("folder", [""; 3]).map(|_| ())
    }
    fn open_chosen(&self, handle: &str, write: bool) -> Result<File> {
        open("open", handle, if write { "wt" } else { "r" })
    }
    fn delete_chosen(&self, handle: &str) {
        let _ = call("delete", [handle, "", ""]);
    }
    fn folder(&self) -> Option<Box<dyn Folder>> {
        call("folder-set", [""; 3])
            .is_ok_and(|v| v == "1")
            .then(|| Box::new(Tree) as Box<dyn Folder>)
    }
    fn hand_over(&self, file: &Path, _name: &str, mime: &str, share: bool) -> Result<()> {
        call(
            "hand-over",
            [
                &file.to_string_lossy(),
                mime,
                if share { "share" } else { "view" },
            ],
        )
        .map(|_| ())
    }
    fn schedule(&self, waiting: bool, backups: bool) {
        let f = |b: bool| if b { "1" } else { "" };
        if let Err(e) = call("schedule", [f(waiting), f(backups), ""]) {
            log::error!("scheduling: {e:#}");
        }
    }
    fn refresh_every(&self, hours: u32) {
        let _ = call("refresh-every", [&hours.to_string(), "", ""]);
    }
    fn pick_notes(&self) -> Result<()> {
        call("notes", [""; 3]).map(|_| ())
    }
    fn pick_save(&self, name: &str) -> Result<()> {
        call("save-to", [name, "", ""]).map(|_| ())
    }
    fn pick_import(&self) -> Result<()> {
        call("import-from", [""; 3]).map(|_| ())
    }
    fn send_text(&self, text: &str) -> Result<()> {
        call("send-text", [text, "", ""]).map(|_| ())
    }
    fn can_unlock(&self) -> bool {
        // in doubt it stays locked
        !call("can-unlock", [""; 3]).is_ok_and(|v| v.is_empty())
    }
    fn unlock(&self) -> Result<()> {
        call("unlock", [""; 3]).map(|_| ())
    }
    fn secure(&self, on: bool) {
        let _ = call("secure", [if on { "1" } else { "" }, "", ""]);
    }
    fn picker(&self, on: bool) {
        let _ = call("picker", [if on { "1" } else { "" }, "", ""]);
    }
    fn allow_notify(&self) {
        let _ = call("allow-notify", [""; 3]);
    }
    fn notify(&self, title: &str, text: &str, doc: i64) {
        if let Err(e) = call("notify", [title, text, &doc.to_string()]) {
            log::error!("notifying: {e:#}");
        }
    }
    fn widget(&self, data: &str) {
        if let Err(e) = call("widget", [data, "", ""]) {
            log::error!("widget: {e:#}");
        }
    }
    fn open_link(&self, url: &str) -> Result<()> {
        call("link", [url, "", ""]).map(|_| ())
    }
    fn restart(&self) {
        let _ = call("restart", [""; 3]);
    }
    fn feel(&self, what: Feel) {
        let _ = call(
            "feel",
            [if what == Feel::Held { "held" } else { "" }, "", ""],
        );
    }
    fn leave(&self) {
        let _ = call("leave", [""; 3]);
    }
}

// ---- called by Java ----

#[unsafe(no_mangle)]
pub extern "system" fn Java_at_linuxio_whitepaper_Bridge_start<'a>(
    mut env: EnvUnowned<'a>,
    class: JClass<'a>,
    dir: JString<'a>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        android_logger::init_once(
            android_logger::Config::default()
                .with_tag("whitepaper")
                .with_max_level(log::LevelFilter::Info),
        );
        std::panic::set_hook(Box::new(|p| log::error!("{p}")));
        let dir = PathBuf::from(dir.try_to_string(env)?);
        let bridge = Bridge {
            vm: env.get_java_vm()?,
            class: env.new_global_ref(class)?,
            engine: crate::engine(&dir, Some(Arc::new(KeyStore))),
        };
        let _ = BRIDGE.set(bridge);
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

fn incoming(data: &str) -> Vec<Incoming> {
    let v: Vec<Value> = serde_json::from_str(data).unwrap_or_default();
    v.iter()
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap_or_default().to_string();
            Incoming {
                path: s("path").into(),
                name: s("name"),
                mime: s("mime"),
            }
        })
        .collect()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_at_linuxio_whitepaper_Bridge_event<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    kind: JString<'a>,
    data: JString<'a>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let (kind, data) = (kind.try_to_string(env)?, data.try_to_string(env)?);
        ctl::event(match kind.as_str() {
            "photo" => Event::Photo,
            "files" => Event::Files(incoming(&data)),
            "pictures" => Event::Pictures(incoming(&data)),
            "backup-to" => Event::BackupTo(data),
            "restore-from" => Event::RestoreFrom(data),
            "folder" => Event::Folder(data),
            "notes" => Event::Notes(incoming(&data)),
            "save-to" => Event::SaveTo(data),
            "import-from" => {
                let v: Value = serde_json::from_str(&data).unwrap_or_default();
                let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                Event::ImportFrom(s("uri"), s("name"))
            }
            "paused" => Event::Paused,
            "unlocked" => Event::Unlocked(data == "1"),
            "network" => Event::Network,
            "resumed" => Event::Resumed,
            "back" => Event::Back,
            "dark" => Event::Dark,
            "shortcut" => Event::Shortcut(data),
            _ => Event::Problem(data),
        });
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_at_linuxio_whitepaper_Bridge_run<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
) -> jboolean {
    env.with_env(|_| -> jni::errors::Result<jboolean> {
        Ok(BRIDGE
            .get()
            .is_some_and(|b| ctl::background(&b.engine, &Android)))
    })
    .resolve::<LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_at_linuxio_whitepaper_Bridge_stop<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
) {
    if let Some(b) = BRIDGE.get() {
        ctl::stop_background(&b.engine);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_at_linuxio_whitepaper_Bridge_library<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    words: JString<'a>,
) -> JString<'a> {
    env.with_env(|env| -> jni::errors::Result<JString<'a>> {
        let words = words.try_to_string(env)?;
        let list = BRIDGE
            .get()
            .and_then(|b| b.engine.store().and_then(|s| s.shelf(&words)).ok())
            .unwrap_or_else(|| "[]".into());
        JString::from_str(env, list)
    })
    .resolve::<LogErrorAndDefault>()
}

/// What the scanner is looking for: sheets, or a QR code to be stored as this photo.
enum Looking {
    Sheets(Live),
    Code(PathBuf),
}
static LOOKING: Mutex<Option<Looking>> = Mutex::new(None);

#[unsafe(no_mangle)]
pub extern "system" fn Java_at_linuxio_whitepaper_Bridge_lookFor<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    code: JString<'a>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let code = code.try_to_string(env)?;
        *LOOKING.lock().unwrap_or_else(|e| e.into_inner()) = Some(if code.is_empty() {
            Looking::Sheets(Live::default())
        } else {
            Looking::Code(code.into())
        });
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

/// Looks at one picture of the camera: its brightness, and its tint in two parts. The answer: what to say
/// (`live::Say`, or 5: the code was read and stored), how sure it is, how much of holding still is done,
/// whether to take the photo; then x and y of the four corners, if a sheet is seen.
#[unsafe(no_mangle)]
pub extern "system" fn Java_at_linuxio_whitepaper_Bridge_look<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    y: JByteBuffer<'a>,
    stride: jint,
    u: JByteBuffer<'a>,
    v: JByteBuffer<'a>,
    tint_stride: jint,
    tint_step: jint,
    width: jint,
    height: jint,
    turns: jint,
    ms: jlong,
) -> JFloatArray<'a> {
    env.with_env(|env| -> jni::errors::Result<JFloatArray<'a>> {
        let mut bytes = |b: &JByteBuffer<'a>| -> jni::errors::Result<&'a [u8]> {
            let (at, len) = (
                env.get_direct_buffer_address(b)?,
                env.get_direct_buffer_capacity(b)?,
            );
            // SAFETY: the buffer belongs to an image that Java closes only after this call has returned, and
            // the camera does not write into an image that was handed out.
            Ok(unsafe { std::slice::from_raw_parts(at, len) })
        };
        let (y, u, v) = (bytes(&y)?, bytes(&u)?, bytes(&v)?);
        let size = |v: jint| u32::try_from(v).unwrap_or(0);
        let tint = live::Tint {
            u,
            v,
            stride: size(tint_stride) as usize,
            step: size(tint_step) as usize,
        };
        let mut out = vec![0.0; 4];
        if let Some(gray) = live::brightness(y, size(stride) as usize, size(width), size(height)) {
            match LOOKING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                Some(Looking::Sheets(l)) => {
                    let s = l.frame(&live::colours(&gray, tint, turns as u8), ms as u64);
                    out = vec![s.say as u8 as f32, s.sure, s.held, s.take as u8 as f32];
                    out.extend(s.corners.iter().flatten().flat_map(|c| [c.0, c.1]));
                }
                Some(Looking::Code(photo)) => match live::code(&gray, photo) {
                    Ok(read) => out[0] = if read { 5.0 } else { 0.0 },
                    Err(e) => log::error!("storing the code: {e:#}"),
                },
                None => {}
            }
        }
        let a = env.new_float_array(out.len())?;
        a.set_region(env, 0, &out)?;
        Ok(a)
    })
    .resolve::<LogErrorAndDefault>()
}

/// A photo was taken of what the last picture showed.
#[unsafe(no_mangle)]
pub extern "system" fn Java_at_linuxio_whitepaper_Bridge_taken<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
) {
    if let Some(Looking::Sheets(l)) = LOOKING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        l.taken();
    }
}

#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    let run = || -> Result<()> {
        slint::android::init(app)?;
        let b = BRIDGE
            .get()
            .ok_or_else(|| anyhow!("the Java side did not start"))?;
        let c = Ctl::start(b.engine.clone(), Arc::new(Android))?;
        slint::ComponentHandle::run(&c.app)?;
        Ok(())
    };
    if let Err(e) = run() {
        log::error!("{e:#}");
    }
    // Android may recreate the activity in the same process (e.g. for a new wallpaper's colours):
    // then this runs again on another thread, so nothing of this window may stay behind.
    ctl::closed();
}
