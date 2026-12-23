//! Configuration from `PAPERLESS_*` environment variables (with `WHITEPAPER_*` aliases).
use anyhow::{Result, bail};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: String,
    /// The port for phones with their own key, if there is one.
    pub phone: Option<crate::phone::Door>,
    pub data_dir: PathBuf,
    pub media_root: PathBuf,
    pub consumption_dir: PathBuf,
    pub consumer_recursive: bool,
    pub consumer_subdirs_as_tags: bool,
    pub consumer_ignore: Vec<String>,
    pub ocr_mode: OcrMode,
    pub ocr_language: String,
    pub task_workers: usize,
    pub filename_format: Option<String>,
    pub admin_user: Option<String>,
    pub admin_password: Option<String>,
    pub empty_trash_delay_days: i64,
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

fn var(name: &str) -> Option<String> {
    let suffix = name.strip_prefix("PAPERLESS_").unwrap_or(name);
    std::env::var(name)
        .ok()
        .or_else(|| std::env::var(format!("WHITEPAPER_{suffix}")).ok())
        .filter(|v| !v.is_empty())
}

fn flag(name: &str, default: bool) -> Result<bool> {
    match var(name).as_deref() {
        None => Ok(default),
        Some("1" | "true" | "yes" | "on" | "True") => Ok(true),
        Some("0" | "false" | "no" | "off" | "False") => Ok(false),
        Some(v) => bail!("{name}={v:?}: expected one of true/false"),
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
        let ocr_mode = match var("PAPERLESS_OCR_MODE").as_deref().unwrap_or("skip") {
            "skip" | "skip_noarchive" => OcrMode::Skip,
            "redo" => OcrMode::Redo,
            "force" => OcrMode::Force,
            "off" => OcrMode::Off,
            v => bail!("PAPERLESS_OCR_MODE={v:?}: allowed values are skip, redo, force, off"),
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
        let task_workers = match var("PAPERLESS_TASK_WORKERS") {
            Some(v) => v.parse().map_err(|_| {
                anyhow::anyhow!("PAPERLESS_TASK_WORKERS={v:?}: expected a positive integer")
            })?,
            None => 1usize,
        }
        .max(1);
        Ok(Self {
            bind: format!("{bind}:{port}"),
            phone,
            data_dir,
            media_root,
            consumption_dir,
            consumer_recursive: flag("PAPERLESS_CONSUMER_RECURSIVE", false)?,
            consumer_subdirs_as_tags: flag("PAPERLESS_CONSUMER_SUBDIRS_AS_TAGS", false)?,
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
            ocr_mode,
            ocr_language: var("PAPERLESS_OCR_LANGUAGE").unwrap_or_else(|| "eng".into()),
            task_workers,
            filename_format: var("PAPERLESS_FILENAME_FORMAT"),
            admin_user: var("PAPERLESS_ADMIN_USER"),
            admin_password,
            empty_trash_delay_days: var("PAPERLESS_EMPTY_TRASH_DELAY")
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            version: crate::version::VERSION,
            compat_version: var("PAPERLESS_COMPAT_VERSION").unwrap_or_else(|| "3.6.0".into()),
        })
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
