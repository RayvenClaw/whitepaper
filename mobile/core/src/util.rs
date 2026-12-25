use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};

pub fn hex(b: impl AsRef<[u8]>) -> String {
    data_encoding::HEXLOWER.encode(b.as_ref())
}

/// Now, as RFC 3339 in UTC with whole seconds.
pub fn now() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

pub fn unix_now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// `2026-12-22 14:05` in the phone's time zone, for showing. Unreadable input is returned as it is.
pub fn local_time(ts: &str) -> String {
    match ts.parse::<jiff::Timestamp>() {
        Ok(t) => t
            .to_zoned(jiff::tz::TimeZone::system())
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
        Err(_) => ts.to_string(),
    }
}

/// `28 November 2026`, for letters.
pub fn long_date(day: &str) -> String {
    match day.parse::<jiff::civil::Date>() {
        Ok(d) => d.strftime("%-d %B %Y").to_string(),
        Err(_) => day.to_string(),
    }
}

/// How dates can be written; the examples are all the 31st of December.
pub const DATES: [&str; 6] = [
    "31 Dec 2026",
    "2026-12-31",
    "31.12.2026",
    "31/12/2026",
    "12/31/2026",
    "December 31, 2026",
];
const DATE_FORMATS: [&str; 6] = [
    "%-d %b %Y",
    "%Y-%m-%d",
    "%d.%m.%Y",
    "%d/%m/%Y",
    "%m/%d/%Y",
    "%B %-d, %Y",
];
static DATE: AtomicUsize = AtomicUsize::new(0);
static TWELVE: AtomicBool = AtomicBool::new(false);

/// How to write dates (a place in `DATES`) and times from now on.
pub fn write_dates(how: usize, twelve_hours: bool) {
    DATE.store(how.min(DATES.len() - 1), Ordering::Relaxed);
    TWELVE.store(twelve_hours, Ordering::Relaxed);
}

/// `28 Nov 2026`, or as the user wants it; what is not a date is returned as it is.
pub fn nice_date(day: &str) -> String {
    match day.get(..10).unwrap_or(day).parse::<jiff::civil::Date>() {
        Ok(d) => d
            .strftime(DATE_FORMATS[DATE.load(Ordering::Relaxed)])
            .to_string(),
        Err(_) => day.to_string(),
    }
}

/// A moment the way people say it: `today, 17:32`, `yesterday, 9:05`, `3 Nov, 8:00`, `3 Nov 2025`.
pub fn nice_time(ts: &str) -> String {
    match ts.parse::<jiff::Timestamp>() {
        Ok(t) => {
            let tz = jiff::tz::TimeZone::system();
            nice_between(&t.to_zoned(tz).datetime(), &jiff::Zoned::now().datetime())
        }
        Err(_) => ts.to_string(),
    }
}

fn nice_between(t: &jiff::civil::DateTime, now: &jiff::civil::DateTime) -> String {
    let clock = t.strftime(if TWELVE.load(Ordering::Relaxed) {
        "%-I:%M %P"
    } else {
        "%-H:%M"
    });
    let how = DATE.load(Ordering::Relaxed);
    let days = (now.date() - t.date()).get_days();
    match days {
        0 => format!("today, {clock}"),
        1 => format!("yesterday, {clock}"),
        _ if t.year() == now.year() && how == 0 => format!("{}, {clock}", t.strftime("%-d %b")),
        _ if t.year() == now.year() => format!("{}, {clock}", t.strftime(DATE_FORMATS[how])),
        _ => t.strftime(DATE_FORMATS[how]).to_string(),
    }
}

/// Whether this moment is over; what is no moment never is.
pub fn is_past(ts: &str) -> bool {
    ts.parse::<jiff::Timestamp>()
        .is_ok_and(|t| t < jiff::Timestamp::now())
}

/// The moment so many days from now.
pub fn in_days(n: i64) -> Option<String> {
    jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_hours(24 * n))
        .ok()
        .map(|t| t.to_string())
}

/// The six weeks a calendar shows for a month, from a Monday, as (day, whether it is in the month).
pub fn calendar(year: i16, month: i8) -> Vec<(String, bool)> {
    use jiff::{ToSpan, civil::Date};
    let Ok(first) = Date::new(year, month, 1) else {
        return vec![];
    };
    let back = first.weekday().to_monday_zero_offset() as i64;
    (0..42)
        .filter_map(|n| first.checked_add((n - back).days()).ok())
        .map(|d| (d.to_string(), d.month() == month))
        .collect()
}

/// `November 2026`
pub fn month_name(year: i16, month: i8) -> String {
    jiff::civil::Date::new(year, month, 1)
        .map(|d| d.strftime("%B %Y").to_string())
        .unwrap_or_default()
}

/// `Nov 2026`, of a day or a moment.
pub fn month(ts: &str) -> String {
    (ts.get(..10).unwrap_or(ts).parse::<jiff::civil::Date>())
        .map(|d| d.strftime("%b %Y").to_string())
        .unwrap_or_default()
}

/// Year and month `by` months away, within what makes sense for documents.
pub fn move_month(year: i16, month: i8, by: i32) -> (i16, i8) {
    let n = (year as i32 * 12 + month as i32 - 1 + by).clamp(1900 * 12, 2199 * 12 + 11);
    ((n / 12) as i16, (n % 12 + 1) as i8)
}

pub fn valid_date(s: &str) -> bool {
    s.len() == 10 && s.parse::<jiff::civil::Date>().is_ok()
}

/// First and last day of a span of time named on the filter page, as of `today`.
pub fn span(name: &str, today: &str) -> Option<(String, String)> {
    use jiff::{ToSpan, civil::Date};
    let t: Date = today.parse().ok()?;
    let (a, b) = match name {
        "Last 7 days" => (t.checked_sub(6.days()).ok()?, t),
        "Last 30 days" => (t.checked_sub(29.days()).ok()?, t),
        "This month" => (t.first_of_month(), t.last_of_month()),
        "Last month" => {
            let m = t.first_of_month().checked_sub(1.day()).ok()?;
            (m.first_of_month(), m)
        }
        "This year" => (t.first_of_year(), t.last_of_year()),
        "Last year" => {
            let y = t.first_of_year().checked_sub(1.day()).ok()?;
            (y.first_of_year(), y)
        }
        _ => return None,
    };
    Some((a.to_string(), b.to_string()))
}

/// `2026-12-31` moved by days; what is not a date stays as it is.
pub fn add_days(day: &str, by: i32) -> String {
    day.parse::<jiff::civil::Date>()
        .ok()
        .and_then(|d| d.checked_add(jiff::Span::new().days(by)).ok())
        .map_or_else(|| day.to_string(), |d| d.to_string())
}

pub fn today() -> String {
    jiff::Zoned::now().date().to_string()
}

/// A name no other call in this or an earlier run of the app has returned.
pub fn unique() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{:x}-{:x}-{:x}",
        jiff::Timestamp::now().as_nanosecond(),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// A file name without path separators, control characters and the like; never empty.
pub fn safe_name(name: &str, fallback: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let s = s.trim().trim_matches('.').trim();
    if s.is_empty() {
        return fallback.to_string();
    }
    // keep the extension when shortening
    let n = s.chars().count();
    if n <= 120 {
        return s.to_string();
    }
    match s.rsplit_once('.') {
        Some((stem, ext)) if ext.chars().count() <= 8 => {
            let keep = 119 - ext.chars().count();
            format!("{}.{ext}", stem.chars().take(keep).collect::<String>())
        }
        _ => s.chars().take(120).collect(),
    }
}

pub fn human_size(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if v < 1000.0 {
            return if unit == "B" || v >= 100.0 {
                format!("{v:.0} {unit}")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1000.0;
    }
    format!("{v:.1} TB")
}

/// No room left on the phone, whoever noticed it.
pub fn is_full(e: &anyhow::Error) -> bool {
    use rusqlite::ffi;
    e.chain().any(|c| {
        if let Some(rusqlite::Error::SqliteFailure(f, _)) = c.downcast_ref() {
            // SQLite needs a small file next to the library even for reading
            return f.code == rusqlite::ErrorCode::DiskFull
                || i32::from(f.extended_code) == ffi::SQLITE_IOERR_SHMSIZE;
        }
        c.downcast_ref::<std::io::Error>().is_some_and(|e| {
            matches!(
                e.kind(),
                std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
            )
        })
    })
}

/// An error in words for the person holding the phone.
pub fn say(e: &anyhow::Error) -> String {
    if is_full(e) {
        "This phone's storage is full. Free some space, then try again.".into()
    } else {
        format!("{e:#}")
    }
}

pub fn free_space(dir: &Path) -> Result<u64> {
    let s = rustix::fs::statvfs(dir)?;
    Ok(s.f_bavail.saturating_mul(s.f_frsize))
}

pub fn sha256_file(p: &Path) -> Result<String> {
    let mut f = File::open(p).with_context(|| format!("opening {}", p.display()))?;
    let mut h = Sha256::new();
    copy_with(&mut f, |b| {
        h.update(b);
        Ok(())
    })?;
    Ok(hex(h.finalize()))
}

/// Read to the end in chunks.
pub fn copy_with(r: &mut dyn Read, mut each: impl FnMut(&[u8]) -> Result<()>) -> Result<u64> {
    let mut buf = vec![0u8; 256 * 1024];
    let mut n = 0u64;
    loop {
        let k = match r.read(&mut buf) {
            Ok(0) => return Ok(n),
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        each(&buf[..k])?;
        n += k as u64;
    }
}

/// Make the renames inside `dir` survive a power cut.
pub fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Copy `r` into `dest` so that `dest` is either complete or absent; returns size and SHA-256.
pub fn store_file(r: &mut dyn Read, dest: &Path) -> Result<(u64, String)> {
    let dir = dest.parent().context("no parent directory")?;
    std::fs::create_dir_all(dir)?;
    let tmp: PathBuf = dir.join(format!("{}.part", unique()));
    let mut run = || -> Result<(u64, String)> {
        let mut f = File::create(&tmp)?;
        let mut h = Sha256::new();
        let n = copy_with(r, |b| {
            h.update(b);
            f.write_all(b)?;
            Ok(())
        })?;
        f.sync_all()?;
        std::fs::rename(&tmp, dest)?;
        sync_dir(dir);
        Ok((n, hex(h.finalize())))
    };
    let res = run();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_and_keep_their_extension() {
        assert_eq!(safe_name("../../etc/passwd", "x"), "-..-etc-passwd");
        assert_eq!(safe_name(" . ", "Scan"), "Scan");
        assert_eq!(safe_name("Rechnung März.pdf", "x"), "Rechnung März.pdf");
        let long = safe_name(&format!("{}.pdf", "ä".repeat(300)), "x");
        assert_eq!(long.chars().count(), 120);
        assert!(long.ends_with(".pdf"));
    }

    #[test]
    fn dates_for_people() {
        assert_eq!(nice_date("2026-11-08"), "8 Nov 2026");
        assert_eq!(nice_date("2026-11-08T10:00:00Z"), "8 Nov 2026");
        assert_eq!(nice_date("soon"), "soon");
        let n =
            |t: &str| nice_between(&t.parse().unwrap(), &"2026-03-01T08:00:00".parse().unwrap());
        assert_eq!(n("2026-03-01T07:05:00"), "today, 7:05");
        assert_eq!(n("2026-02-28T23:59:00"), "yesterday, 23:59");
        assert_eq!(n("2026-01-31T09:00:00"), "31 Jan, 9:00");
        assert_eq!(n("2025-12-31T09:00:00"), "31 Dec 2025");
    }

    #[test]
    fn calendars() {
        // starts on a Sunday, so six days of January come first
        let c = calendar(2026, 2);
        assert_eq!(
            (c.len(), c[0].clone(), c[6].clone()),
            (
                42,
                ("2026-01-26".into(), false),
                ("2026-02-01".into(), true)
            )
        );
        assert_eq!(calendar(2024, 2).iter().filter(|d| d.1).count(), 29);
        assert_eq!(
            (
                move_month(2026, 1, -1),
                move_month(2026, 12, 1),
                move_month(2026, 5, -12)
            ),
            ((2025, 12), (2027, 1), (2025, 5))
        );
    }

    #[test]
    fn spans() {
        let s = |n: &str, t: &str| {
            let (a, b) = span(n, t).unwrap();
            format!("{a} {b}")
        };
        assert_eq!(s("Last 7 days", "2026-03-03"), "2026-02-25 2026-03-03");
        assert_eq!(s("Last month", "2024-03-31"), "2024-02-01 2024-02-29");
        assert_eq!(s("Last month", "2026-01-15"), "2025-12-01 2025-12-31");
        assert_eq!(s("This year", "2026-12-22"), "2026-01-01 2026-12-31");
        assert_eq!(s("Last year", "2026-01-01"), "2025-01-01 2025-12-31");
        assert_eq!(span("Some day", "2026-01-01"), None);
    }

    #[test]
    fn dates_and_sizes() {
        assert!(valid_date("2024-02-29"));
        assert!(!valid_date("2023-02-29"));
        assert!(!valid_date("2024-2-9"));
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1_540_000), "1.5 MB");
        assert_ne!(unique(), unique());
    }
}
