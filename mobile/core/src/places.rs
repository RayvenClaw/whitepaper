//! Several servers on one phone. Each has its own directory with its own library, queue and settings;
//! one is open at a time. The first is the app's directory itself, the others are in `instances/`.
use crate::{Store, util};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// What belongs to the phone rather than to a server goes along to a new library.
pub(crate) const SHARED: [&str; 21] = [
    "theme",
    "lock",
    "lock_after",
    "secure",
    "picker",
    "label_sort",
    "row-compact",
    "row-who",
    "row-kind",
    "row-tags",
    "home-deadlines",
    "home-views",
    "home-types",
    "home-recent",
    "write-font",
    "write-size",
    "write-paper",
    "scan_look",
    "scan_smooth",
    "scan_quality",
    "sync_every",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// Empty for the first.
    pub id: String,
    pub server: String,
    pub user: String,
    pub active: bool,
    /// Uploads and changes that were not sent yet.
    pub waiting: i64,
}

fn valid(id: &str) -> bool {
    id.is_empty() || (id.len() <= 9 && id.bytes().all(|b| b.is_ascii_digit()))
}

fn active_id(base: &Path) -> String {
    std::fs::read_to_string(base.join("active"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|i| valid(i) && dir_of(base, i).is_dir())
        .unwrap_or_default()
}

pub fn dir_of(base: &Path, id: &str) -> PathBuf {
    if id.is_empty() {
        base.to_path_buf()
    } else {
        base.join("instances").join(id)
    }
}

/// The directory of the library that is open.
pub fn active(base: &Path) -> PathBuf {
    dir_of(base, &active_id(base))
}

/// The app's directory, from that of any library in it.
pub fn base(dir: &Path) -> PathBuf {
    match dir.parent() {
        Some(p) if p.file_name().is_some_and(|n| n == "instances") => {
            p.parent().unwrap_or(p).to_path_buf()
        }
        _ => dir.to_path_buf(),
    }
}

fn ids(base: &Path) -> Vec<String> {
    let mut l: Vec<u32> = std::fs::read_dir(base.join("instances"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect();
    l.sort_unstable();
    std::iter::once(String::new())
        .chain(l.iter().map(u32::to_string))
        .collect()
}

/// The directories of all libraries.
pub fn dirs(base: &Path) -> Vec<PathBuf> {
    ids(base).iter().map(|i| dir_of(base, i)).collect()
}

pub fn list(base: &Path) -> Result<Vec<Place>> {
    let now = active_id(base);
    ids(base)
        .into_iter()
        .map(|id| {
            let s = Store::open(&dir_of(base, &id))?;
            let n = s.counts()?;
            Ok(Place {
                server: s.get("server").unwrap_or_default(),
                user: s.get("user").unwrap_or_default(),
                active: id == now,
                waiting: n.uploads + n.edits,
                id,
            })
        })
        .collect()
}

/// Which library opens at the next start.
pub fn choose(base: &Path, id: &str) -> Result<()> {
    if !valid(id) || !dir_of(base, id).is_dir() {
        bail!("This server is no longer on the phone.");
    }
    util::store_file(&mut id.as_bytes(), &base.join("active"))?;
    Ok(())
}

/// Make room for another server; it is not chosen yet.
///
/// One that was added before and never used is taken again, so that trying does not pile them up.
pub fn add(base: &Path) -> Result<String> {
    for id in ids(base).into_iter().filter(|i| !i.is_empty()) {
        let s = Store::open(&dir_of(base, &id))?;
        let n = s.counts()?;
        if s.get("server").is_none()
            && s.get("root").is_none()
            && n.docs == 0
            && s.uploads()?.is_empty()
            && s.scan_pages()?.is_empty()
        {
            return Ok(id);
        }
    }
    let n = ids(base)
        .iter()
        .filter_map(|i| i.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let id = n.to_string();
    let dir = dir_of(base, &id);
    std::fs::create_dir_all(&dir)?;
    let (from, to) = (Store::open(&active(base))?, Store::open(&dir)?);
    for k in SHARED {
        if let Some(v) = from.get(k) {
            to.set(k, &v)?;
        }
    }
    Ok(id)
}

/// Erase a library that is not open. The first one's directory stays, empty.
pub fn remove(base: &Path, id: &str) -> Result<()> {
    if !valid(id) || id == active_id(base) {
        bail!("Open another server first.");
    }
    let dir = dir_of(base, id);
    Store::open(&dir)?.erase()?;
    if !id.is_empty() {
        std::fs::remove_dir_all(&dir).context("The copy of this server could not be removed")?;
    }
    Ok(())
}

/// Whether any library on this phone is connected by the phone's own key.
pub fn any_paired(base: &Path) -> bool {
    // one that cannot be read may be
    ids(base)
        .iter()
        .any(|i| Store::open(&dir_of(base, i)).map_or(true, |s| s.get("door_key").is_some()))
}

/// Directories of the libraries that are not open but have something to send.
pub fn waiting(base: &Path) -> Vec<PathBuf> {
    let now = active_id(base);
    ids(base)
        .iter()
        .filter(|i| **i != now)
        .map(|i| dir_of(base, i))
        .filter(|d| {
            Store::open(d).is_ok_and(|s| {
                s.get("token").is_some()
                    && s.get("door_code").is_none()
                    && !s.flag("signed_out", false)
                    && s.counts().is_ok_and(|n| n.uploads + n.edits > 0)
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TempDir;

    #[test]
    fn libraries_are_apart_and_one_is_open() {
        let d = TempDir::new();
        let b = d.0.as_path();
        let first = Store::open(b).unwrap();
        first.set("server", "https://a").unwrap();
        first.set("lock", "1").unwrap();
        assert_eq!(active(b), b);
        let id = add(b).unwrap();
        assert_eq!(add(b).unwrap(), id, "not yet used");
        choose(b, &id).unwrap();
        let dir = active(b);
        assert_eq!(
            (dir.ends_with("instances/1"), base(&dir)),
            (true, b.to_path_buf())
        );
        let second = Store::open(&dir).unwrap();
        // the lock is the phone's, the server is not
        assert_eq!(
            (second.flag("lock", false), second.get("server")),
            (true, None)
        );
        let l = list(b).unwrap();
        assert_eq!((l.len(), l[0].active, l[1].active), (2, false, true));
        assert!(remove(b, &id).is_err());
        assert!(choose(b, "../x").is_err());
        assert!(!any_paired(b));
        second.set("door_key", "00").unwrap();
        assert!(any_paired(b));
        choose(b, "").unwrap();
        drop(second);
        remove(b, &id).unwrap();
        assert_eq!(list(b).unwrap().len(), 1);
        assert_eq!(first.get("server").as_deref(), Some("https://a"));
        // a damaged note about which one is open leads to the first
        std::fs::write(b.join("active"), "77").unwrap();
        assert_eq!(active(b), b);
    }
}
