//! Serving a file with `Range`, conditional requests and streaming (used for document downloads and shares).
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::Response,
};
use std::{path::Path, time::SystemTime};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

/// How long a browser may keep a file: for good if its version is in its address, else it has to ask each time.
pub fn keep_for(versioned: bool) -> &'static str {
    match versioned {
        true => "private, max-age=31536000, immutable",
        false => "private, max-age=0, must-revalidate",
    }
}

/// Parsed `Range: bytes=…` (single range only; several ranges are answered with the whole file).
#[derive(Debug, PartialEq)]
pub enum Range {
    Whole,
    Part(u64, u64), // inclusive start..=end
    Unsatisfiable,
}

pub fn parse_range(header: Option<&str>, len: u64) -> Range {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else {
        return Range::Whole;
    };
    if spec.contains(',') {
        return Range::Whole;
    }
    let Some((a, b)) = spec.split_once('-') else {
        return Range::Whole;
    };
    let (a, b) = (a.trim(), b.trim());
    let (start, end) = match (a.is_empty(), b.is_empty()) {
        (true, true) => return Range::Whole,
        // suffix: the last N bytes
        (true, false) => match b.parse::<u64>() {
            Ok(0) | Err(_) => return Range::Unsatisfiable,
            Ok(n) => (len.saturating_sub(n), len.saturating_sub(1)),
        },
        (false, true) => match a.parse::<u64>() {
            Ok(s) => (s, len.saturating_sub(1)),
            Err(_) => return Range::Whole,
        },
        (false, false) => match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(s), Ok(e)) if s <= e => (s, e.min(len.saturating_sub(1))),
            _ => return Range::Whole,
        },
    };
    if len == 0 || start >= len {
        Range::Unsatisfiable
    } else {
        Range::Part(start, end)
    }
}

fn http_date(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t)
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string()
}

fn parse_http_date(s: &str) -> Option<SystemTime> {
    chrono::NaiveDateTime::parse_from_str(s.trim(), "%a, %d %b %Y %H:%M:%S GMT")
        .ok()
        .map(|d| d.and_utc().into())
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Serve `path`. `etag` (without quotes) enables `If-None-Match`/`If-Range` by entity tag; the file's
/// modification time always enables `If-Modified-Since`/`If-Range` by date. `keep`: the address has the file's version in
/// it, so a browser need not ask again.
pub async fn file(
    method: &Method,
    req_headers: &HeaderMap,
    path: &Path,
    content_type: &str,
    disposition: &str,
    etag: Option<&str>,
    keep: bool,
) -> std::io::Result<Response> {
    let mut f = tokio::fs::File::open(path).await?;
    let meta = f.metadata().await?;
    let (len, modified) = (
        meta.len(),
        meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
    );
    let etag_value = etag.map(|e| format!("\"{e}\""));
    let h = |name: &str| req_headers.get(name).and_then(|v| v.to_str().ok());

    let mut base = Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::LAST_MODIFIED, http_date(modified))
        .header(header::CACHE_CONTROL, keep_for(keep));
    if let Ok(v) = HeaderValue::from_str(disposition) {
        base.headers_mut()
            .unwrap()
            .insert(header::CONTENT_DISPOSITION, v);
    }
    if let Some(e) = &etag_value {
        base = base.header(header::ETAG, e.as_str());
    }

    // conditional request: not modified?
    let not_modified = match (h("if-none-match"), &etag_value) {
        (Some(inm), Some(e)) => inm
            .split(',')
            .any(|t| t.trim().trim_start_matches("W/") == e || t.trim() == "*"),
        _ => h("if-modified-since")
            .and_then(parse_http_date)
            .is_some_and(|since| secs(modified) <= secs(since)),
    };
    if not_modified {
        return Ok(base
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .unwrap());
    }

    // `If-Range`: only honour the range when the validator still matches
    let range_ok = match h("if-range") {
        None => true,
        Some(v) if v.starts_with('"') || v.starts_with("W/") => etag_value.as_deref() == Some(v),
        Some(v) => parse_http_date(v).is_some_and(|d| secs(d) == secs(modified)),
    };
    let range = if range_ok {
        parse_range(h("range"), len)
    } else {
        Range::Whole
    };

    let (status, start, count) = match range {
        Range::Whole => (StatusCode::OK, 0, len),
        Range::Part(s, e) => {
            base = base.header(header::CONTENT_RANGE, format!("bytes {s}-{e}/{len}"));
            (StatusCode::PARTIAL_CONTENT, s, e - s + 1)
        }
        Range::Unsatisfiable => {
            return Ok(base
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .header(header::CONTENT_LENGTH, "0")
                .body(Body::empty())
                .unwrap());
        }
    };
    base = base.status(status).header(header::CONTENT_LENGTH, count);
    if method == Method::HEAD {
        return Ok(base.body(Body::empty()).unwrap());
    }
    if start > 0 {
        f.seek(std::io::SeekFrom::Start(start)).await?;
    }
    Ok(base
        .body(Body::from_stream(tokio_util::io::ReaderStream::new(
            f.take(count),
        )))
        .unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_header_forms() {
        assert_eq!(parse_range(None, 100), Range::Whole);
        assert_eq!(parse_range(Some("bytes=0-9"), 100), Range::Part(0, 9));
        assert_eq!(parse_range(Some("bytes=90-"), 100), Range::Part(90, 99));
        assert_eq!(parse_range(Some("bytes=-10"), 100), Range::Part(90, 99));
        assert_eq!(
            parse_range(Some("bytes=-500"), 100),
            Range::Part(0, 99),
            "suffix longer than the file"
        );
        assert_eq!(
            parse_range(Some("bytes=50-5000"), 100),
            Range::Part(50, 99),
            "end is clamped"
        );
        assert_eq!(parse_range(Some("bytes=100-"), 100), Range::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=-0"), 100), Range::Unsatisfiable);
        assert_eq!(
            parse_range(Some("bytes=0-0"), 0),
            Range::Unsatisfiable,
            "empty file"
        );
        assert_eq!(
            parse_range(Some("bytes=9-3"), 100),
            Range::Whole,
            "inverted range is ignored"
        );
        assert_eq!(
            parse_range(Some("bytes=0-1,5-6"), 100),
            Range::Whole,
            "multi-range: whole file"
        );
        assert_eq!(parse_range(Some("items=0-1"), 100), Range::Whole);
    }

    #[tokio::test]
    async fn serves_ranges_conditionals_and_head() {
        let dir = std::env::temp_dir().join(format!("wp-serve-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.bin");
        std::fs::write(&p, (0..=255u8).collect::<Vec<_>>()).unwrap();
        let body = |r: Response| async move {
            axum::body::to_bytes(r.into_body(), 1 << 20)
                .await
                .unwrap()
                .to_vec()
        };
        let mut hm = HeaderMap::new();

        let r = file(
            &Method::GET,
            &hm,
            &p,
            "application/octet-stream",
            "inline",
            Some("abc"),
            false,
        )
        .await
        .unwrap();
        assert_eq!(
            (
                r.status(),
                r.headers()[header::ACCEPT_RANGES].to_str().unwrap(),
                r.headers()[header::ETAG].to_str().unwrap()
            ),
            (StatusCode::OK, "bytes", "\"abc\"")
        );
        assert_eq!(body(r).await.len(), 256);

        hm.insert(header::RANGE, "bytes=10-19".parse().unwrap());
        let r = file(&Method::GET, &hm, &p, "x/y", "inline", Some("abc"), false)
            .await
            .unwrap();
        assert_eq!(
            (
                r.status(),
                r.headers()[header::CONTENT_RANGE]
                    .to_str()
                    .unwrap()
                    .to_string()
            ),
            (StatusCode::PARTIAL_CONTENT, "bytes 10-19/256".to_string())
        );
        assert_eq!(body(r).await, (10..=19u8).collect::<Vec<_>>());

        // a stale If-Range validator means: send the whole file
        hm.insert(header::IF_RANGE, "\"other\"".parse().unwrap());
        assert_eq!(
            file(&Method::GET, &hm, &p, "x/y", "inline", Some("abc"), false)
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        hm.remove(header::IF_RANGE);

        hm.insert(header::RANGE, "bytes=999-".parse().unwrap());
        let r = file(&Method::GET, &hm, &p, "x/y", "inline", None, false)
            .await
            .unwrap();
        assert_eq!(
            (
                r.status(),
                r.headers()[header::CONTENT_RANGE].to_str().unwrap()
            ),
            (StatusCode::RANGE_NOT_SATISFIABLE, "bytes */256")
        );
        hm.remove(header::RANGE);

        hm.insert(header::IF_NONE_MATCH, "\"abc\"".parse().unwrap());
        assert_eq!(
            file(&Method::GET, &hm, &p, "x/y", "inline", Some("abc"), false)
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_MODIFIED
        );
        hm.remove(header::IF_NONE_MATCH);

        let r = file(&Method::HEAD, &hm, &p, "x/y", "inline", None, false)
            .await
            .unwrap();
        assert_eq!(
            (
                r.status(),
                r.headers()[header::CONTENT_LENGTH].to_str().unwrap()
            ),
            (StatusCode::OK, "256")
        );
        assert!(body(r).await.is_empty());

        let last = http_date(SystemTime::now() + std::time::Duration::from_secs(3600));
        hm.insert(header::IF_MODIFIED_SINCE, last.parse().unwrap());
        assert_eq!(
            file(&Method::GET, &hm, &p, "x/y", "inline", None, false)
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_MODIFIED
        );

        assert_eq!(
            file(
                &Method::GET,
                &HeaderMap::new(),
                &dir.join("missing"),
                "x/y",
                "inline",
                None,
                false
            )
            .await
            .unwrap_err()
            .kind(),
            std::io::ErrorKind::NotFound
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
