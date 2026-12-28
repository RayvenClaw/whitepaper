//! Configuration from `PAPERLESS_*` environment variables (with `WHITEPAPER_*` aliases).
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: String,
    /// The port for phones with their own key, if there is one.
    pub phone: Option<crate::phone::Door>,
    pub data_dir: PathBuf,
    pub media_root: PathBuf,
    pub consumption_dir: PathBuf,
    pub consumer_ignore: Vec<String>,
    pub task_workers: usize,
    /// Pages of one document that are read at the same time; `None` leaves it to the server.
    pub pages_at_once: Option<usize>,
    pub admin_user: Option<String>,
    pub admin_password: Option<String>,
    /// What can also be set in the web UI, as the environment has it.
    env: Changeable,
    /// The same as an administrator set it; this goes first.
    chosen: Arc<RwLock<Chosen>>,
    pub version: &'static str,
    /// paperless-ngx version we present to clients (they gate features on it).
    pub compat_version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OcrMode {
    Skip,
    Redo,
    Force,
    Off,
}

impl OcrMode {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            // "auto" and "skip_noarchive": what other clients of paperless-ngx know
            "skip" | "skip_noarchive" | "auto" => Self::Skip,
            "redo" => Self::Redo,
            "force" => Self::Force,
            "off" => Self::Off,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::Redo => "redo",
            Self::Force => "force",
            Self::Off => "off",
        }
    }
}

#[derive(Clone, Debug)]
struct Changeable {
    ocr_mode: OcrMode,
    ocr_language: String,
    filename_format: Option<String>,
    empty_trash_delay: i64,
    consumer_recursive: bool,
    consumer_subdirs_as_tags: bool,
}

/// The part of `/api/config/` that this server acts on. None: as the environment has it.
#[derive(Clone, Debug, Default)]
struct Chosen {
    ocr_mode: Option<OcrMode>,
    ocr_language: Option<String>,
    filename_format: Option<String>,
    empty_trash_delay: Option<i64>,
    consumer_recursive: Option<bool>,
    consumer_subdirs_as_tags: Option<bool>,
}

const MAX_TRASH_DELAY: i64 = 36_500;

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl Chosen {
    /// Values this server cannot use count as not set: older versions stored whatever they were sent.
    fn read(v: &Value) -> Self {
        Self {
            ocr_mode: v["mode"].as_str().and_then(OcrMode::parse),
            ocr_language: text(&v["language"]),
            filename_format: text(&v["filename_format"]),
            empty_trash_delay: v["empty_trash_delay"].as_i64().filter(|d| *d >= 1),
            consumer_recursive: v["consumer_recursive"].as_bool(),
            consumer_subdirs_as_tags: v["consumer_subdirs_as_tags"].as_bool(),
        }
    }
}

/// Why a value for `/api/config/` cannot be used. `languages` are those Tesseract has, if it is there.
pub fn check_choice(key: &str, v: &Value, languages: Option<&[String]>) -> Result<(), String> {
    if v.is_null() {
        return Ok(());
    }
    let short = |max: usize| match v.as_str() {
        Some(s) if s.chars().count() <= max => Ok(()),
        Some(_) => Err(format!(
            "Ensure this field has no more than {max} characters."
        )),
        None => Err("Not a valid string.".to_string()),
    };
    match key {
        "mode" => match v.as_str() {
            Some(s) if s.is_empty() || OcrMode::parse(s).is_some() => Ok(()),
            _ => Err(format!("{v} is not a valid choice.")),
        },
        "language" => {
            short(200)?;
            let wanted = text(v).unwrap_or_default();
            match languages {
                Some(have) if !wanted.is_empty() => {
                    match wanted.split('+').find(|l| !have.iter().any(|h| h == l)) {
                        Some(l) => Err(format!(
                            "The language {l:?} is not installed; installed: {}",
                            have.join(", ")
                        )),
                        None => Ok(()),
                    }
                }
                _ => Ok(()),
            }
        }
        "app_title" => short(48),
        "filename_format" => {
            short(500)?;
            crate::files::check_template(v.as_str().unwrap_or_default())
        }
        "empty_trash_delay" => match v.as_i64() {
            Some(1..=MAX_TRASH_DELAY) => Ok(()),
            _ => Err("Enter a number of days from 1 to 36500.".into()),
        },
        "consumer_recursive" | "consumer_subdirs_as_tags" if !v.is_boolean() => {
            Err("Must be a valid boolean.".into())
        }
        _ => Ok(()),
    }
}

fn var(name: &str) -> Option<String> {
    let suffix = name.strip_prefix("PAPERLESS_").unwrap_or(name);
    std::env::var(name)
        .ok()
        .or_else(|| std::env::var(format!("WHITEPAPER_{suffix}")).ok())
        .filter(|v| !v.is_empty())
}

fn flag(name: &str, default: bool) -> Result<bool> {
    let Some(v) = var(name) else {
        return Ok(default);
    };
    parse_flag(&v).ok_or_else(|| anyhow::anyhow!("{name}={v:?}: expected one of true/false"))
}

/// What paperless-ngx takes for yes, and its opposites, in capitals or not.
fn parse_flag(v: &str) -> Option<bool> {
    match v.to_lowercase().as_str() {
        "1" | "true" | "t" | "yes" | "y" | "on" => Some(true),
        "0" | "false" | "f" | "no" | "n" | "off" => Some(false),
        _ => None,
    }
}

/// Days until the trash is emptied. At least one, as with paperless-ngx: with 0 a document would be gone for good within
/// minutes.
fn trash_delay(v: &str) -> Result<i64> {
    match v.trim().parse::<i64>() {
        Ok(days) => Ok(days.clamp(1, MAX_TRASH_DELAY)),
        Err(_) => bail!("PAPERLESS_EMPTY_TRASH_DELAY={v:?}: expected a number of days"),
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let data_dir: PathBuf = var("PAPERLESS_DATA_DIR")
            .unwrap_or_else(|| "data".into())
            .into();
        let media_root: PathBuf = var("PAPERLESS_MEDIA_ROOT")
            .unwrap_or_else(|| "media".into())
            .into();
        let consumption_dir: PathBuf = var("PAPERLESS_CONSUMPTION_DIR")
            .unwrap_or_else(|| "consume".into())
            .into();
        let ocr_mode = var("PAPERLESS_OCR_MODE").unwrap_or_else(|| "skip".into());
        let Some(ocr_mode) = OcrMode::parse(&ocr_mode) else {
            bail!("PAPERLESS_OCR_MODE={ocr_mode:?}: allowed values are skip, redo, force, off")
        };
        let admin_password = var("PAPERLESS_ADMIN_PASSWORD");
        // what an older .env.example led to: a password that everyone can read there
        if admin_password
            .as_deref()
            .is_some_and(|p| p.trim_start().starts_with("# required"))
        {
            bail!(
                "PAPERLESS_ADMIN_PASSWORD is a comment from .env.example; set a password of your own (and change it in whitepaper if it was in use)"
            );
        }
        let port = var("PAPERLESS_PORT").unwrap_or_else(|| "8000".into());
        let bind = var("PAPERLESS_BIND_ADDR").unwrap_or_else(|| "0.0.0.0".into());
        let phone = match (var("PAPERLESS_MTLS_PORT"), var("PAPERLESS_MTLS_ADDRESS")) {
            (Some(p), address) => Some(crate::phone::Door::new(
                &var("PAPERLESS_MTLS_BIND_ADDR").unwrap_or_else(|| bind.clone()),
                &p,
                address.as_deref(),
                &port,
            )?),
            // half a configuration must not pass for a working one
            (None, Some(_)) => {
                bail!("PAPERLESS_MTLS_ADDRESS is set, but PAPERLESS_MTLS_PORT is not")
            }
            (None, None) => None,
        };
        let count = |name: &str| -> Result<Option<usize>> {
            let Some(v) = var(name) else { return Ok(None) };
            let n = v.parse::<usize>();
            Ok(Some(n.map_err(|_| {
                anyhow::anyhow!("{name}={v:?}: expected a positive integer")
            })?))
        };
        let task_workers = count("PAPERLESS_TASK_WORKERS")?.unwrap_or(1).max(1);
        let pages_at_once = count("PAPERLESS_THREADS_PER_WORKER")?.map(|n| n.max(1));
        Ok(Self {
            bind: format!("{bind}:{port}"),
            phone,
            data_dir,
            media_root,
            consumption_dir,
            consumer_ignore: var("PAPERLESS_CONSUMER_IGNORE_PATTERNS")
                .map(|v| {
                    v.trim_matches(|c| c == '[' || c == ']')
                        .split(',')
                        .map(|s| s.trim().trim_matches('"').to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_else(|| {
                    vec![
                        ".DS_Store".into(),
                        ".DS_STORE".into(),
                        "._*".into(),
                        ".stfolder/*".into(),
                        "@eaDir/*".into(),
                        "Thumbs.db".into(),
                    ]
                }),
            task_workers,
            pages_at_once,
            admin_user: var("PAPERLESS_ADMIN_USER"),
            admin_password,
            env: Changeable {
                ocr_mode,
                ocr_language: var("PAPERLESS_OCR_LANGUAGE").unwrap_or_else(|| "eng".into()),
                filename_format: var("PAPERLESS_FILENAME_FORMAT"),
                empty_trash_delay: var("PAPERLESS_EMPTY_TRASH_DELAY")
                    .map_or(Ok(30), |v| trash_delay(&v))?,
                consumer_recursive: flag("PAPERLESS_CONSUMER_RECURSIVE", false)?,
                consumer_subdirs_as_tags: flag("PAPERLESS_CONSUMER_SUBDIRS_AS_TAGS", false)?,
            },
            chosen: Default::default(),
            version: crate::version::VERSION,
            compat_version: var("PAPERLESS_COMPAT_VERSION").unwrap_or_else(|| "3.6.0".into()),
        })
    }

    fn chosen<T>(&self, pick: impl Fn(&Chosen) -> Option<T>) -> Option<T> {
        pick(&self.chosen.read().unwrap_or_else(|e| e.into_inner()))
    }
    /// Takes over what `/api/config/` holds, at once and for all copies of this configuration.
    pub fn choose(&self, stored: &Value) {
        *self.chosen.write().unwrap_or_else(|e| e.into_inner()) = Chosen::read(stored);
    }
    pub fn ocr_mode(&self) -> OcrMode {
        self.chosen(|c| c.ocr_mode).unwrap_or(self.env.ocr_mode)
    }
    pub fn ocr_language(&self) -> String {
        self.chosen(|c| c.ocr_language.clone())
            .unwrap_or_else(|| self.env.ocr_language.clone())
    }
    pub fn filename_format(&self) -> Option<String> {
        self.chosen(|c| c.filename_format.clone())
            .or_else(|| self.env.filename_format.clone())
    }
    pub fn empty_trash_delay_days(&self) -> i64 {
        self.chosen(|c| c.empty_trash_delay)
            .unwrap_or(self.env.empty_trash_delay)
    }
    pub fn consumer_recursive(&self) -> bool {
        self.chosen(|c| c.consumer_recursive)
            .unwrap_or(self.env.consumer_recursive)
    }
    pub fn consumer_subdirs_as_tags(&self) -> bool {
        self.chosen(|c| c.consumer_subdirs_as_tags)
            .unwrap_or(self.env.consumer_subdirs_as_tags)
    }
    /// What applies where nothing is chosen, under the names `/api/config/` uses.
    pub fn environment(&self) -> Value {
        json!({
            "mode": self.env.ocr_mode.name(),
            "language": self.env.ocr_language,
            "filename_format": self.env.filename_format,
            "empty_trash_delay": self.env.empty_trash_delay,
            "consumer_recursive": self.env.consumer_recursive,
            "consumer_subdirs_as_tags": self.env.consumer_subdirs_as_tags,
            "consumption_dir": self.consumption_dir.display().to_string(),
        })
    }

    /// Where this server answers from the same computer.
    pub fn local_address(&self) -> String {
        local_address(&self.bind)
    }
    pub fn originals_dir(&self) -> PathBuf {
        self.media_root.join("documents/originals")
    }
    pub fn archive_dir(&self) -> PathBuf {
        self.media_root.join("documents/archive")
    }
    pub fn thumbs_dir(&self) -> PathBuf {
        self.media_root.join("documents/thumbnails")
    }
    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("whitepaper.db")
    }
}

/// One that listens on all addresses does so on 127.0.0.1; one that has an address of its own, only there.
fn local_address(bind: &str) -> String {
    match bind.rsplit_once(':') {
        Some(("0.0.0.0" | "::" | "[::]" | "", port)) => format!("127.0.0.1:{port}"),
        _ => bind.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_health_check_asks_where_the_server_listens() {
        for (bind, asked) in [
            ("0.0.0.0:8000", "127.0.0.1:8000"),
            ("[::]:8000", "127.0.0.1:8000"),
            (":::8000", "127.0.0.1:8000"),
            ("192.0.2.7:80", "192.0.2.7:80"),
            ("[::1]:8000", "[::1]:8000"),
        ] {
            assert_eq!(local_address(bind), asked);
        }
    }

    #[test]
    fn the_trash_keeps_documents_for_a_day_at_least() {
        for (set, days) in [("0", 1), ("-5", 1), (" 14 ", 14), ("99999999999", 36_500)] {
            assert_eq!(trash_delay(set).unwrap(), days);
        }
        assert!(trash_delay("30d").is_err());
    }

    #[test]
    fn yes_and_no_can_be_written_as_for_paperless() {
        for yes in ["1", "true", "True", "TRUE", "Yes", "y", "T", "on"] {
            assert_eq!(parse_flag(yes), Some(true), "{yes}");
        }
        for no in ["0", "FALSE", "No", "off"] {
            assert_eq!(parse_flag(no), Some(false), "{no}");
        }
        assert_eq!(parse_flag("maybe"), None);
    }

    #[test]
    fn what_is_chosen_goes_before_the_environment() {
        let cfg = Config::from_env().unwrap();
        let copy = cfg.clone();
        let before = (cfg.ocr_mode(), cfg.ocr_language());
        cfg.choose(
            &json!({"mode": "off", "language": "deu", "filename_format": " {title} ",
            "empty_trash_delay": 7, "consumer_recursive": true}),
        );
        assert_eq!(copy.ocr_mode(), OcrMode::Off);
        assert_eq!(copy.ocr_language(), "deu");
        assert_eq!(copy.filename_format().as_deref(), Some("{title}"));
        assert_eq!(copy.empty_trash_delay_days(), 7);
        assert!(copy.consumer_recursive());
        // what cannot be used is as good as not set
        cfg.choose(&json!({"mode": "nonsense", "language": "", "empty_trash_delay": 0}));
        assert_eq!((copy.ocr_mode(), copy.ocr_language()), before);
        assert_eq!(copy.empty_trash_delay_days(), 30);
    }

    #[test]
    fn choices_are_checked() {
        let have = ["deu".to_string(), "eng".to_string()];
        let ok = |k: &str, v: Value| check_choice(k, &v, Some(&have)).is_ok();
        assert!(ok("mode", json!("redo")) && ok("mode", Value::Null) && !ok("mode", json!("x")));
        assert!(ok("language", json!("deu+eng")) && !ok("language", json!("deu+fra")));
        assert!(!ok("language", json!("--list-langs")) && !ok("language", json!(3)));
        assert!(ok("empty_trash_delay", json!(1)) && !ok("empty_trash_delay", json!(0)));
        assert!(!ok("consumer_recursive", json!("yes")) && ok("consumer_recursive", json!(true)));
        assert!(!ok("app_title", json!("x".repeat(49))));
        // other clients keep settings here that mean nothing to this server
        assert!(ok("barcode_dpi", json!(300)));
    }
}
