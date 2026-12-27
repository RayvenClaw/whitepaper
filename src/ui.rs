//! Embedded single-page app, served with SPA fallback.
use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::{EmbeddedFile, RustEmbed};
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "frontend/dist/"]
#[allow_missing = true]
struct Assets;

/// The SPA only needs same-origin scripts/XHR, inline styles, and blob/data URLs for previews and thumbnails.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; frame-src 'self' blob:; object-src 'self' blob:; connect-src 'self'; base-uri 'self'; form-action 'self'; frame-ancestors 'self'";

/// What a page of ours never does. The camera is for scanning.
const PERMISSIONS: &str = "camera=(self), microphone=(), geolocation=(), payment=(), usb=(), serial=(), bluetooth=(), display-capture=()";

/// The copy made by `frontend/scripts/compress.mjs` that the browser can read, or the file itself.
fn smallest(path: &str, file: EmbeddedFile, accepts: &str) -> (EmbeddedFile, Option<&'static str>) {
    let takes = |name: &str| {
        accepts.split(',').any(|e| {
            let (kind, q) = e.split_once(';').unwrap_or((e, ""));
            kind.trim() == name && !matches!(q.trim(), "q=0" | "q=0.0")
        })
    };
    for (kind, ending) in [("br", "br"), ("gzip", "gz")] {
        if takes(kind)
            && let Some(f) = Assets::get(&format!("{path}.{ending}"))
        {
            return (f, Some(kind));
        }
    }
    (file, None)
}

pub async fn serve(uri: Uri, headers: HeaderMap) -> Response {
    let asked = uri.path().trim_start_matches('/');
    if asked.starts_with("api/") {
        return crate::error::ApiError::not_found().into_response();
    }
    let not_found = || (StatusCode::NOT_FOUND, "not found").into_response();
    // the copies are no files of their own, and anything else that is no file is an address within the app
    let known = !asked.is_empty() && !asked.ends_with(".br") && !asked.ends_with(".gz");
    let (path, file) = match Assets::get(asked).filter(|_| known) {
        Some(f) => (asked, f),
        None if asked.contains('.') => return not_found(),
        None => match Assets::get("index.html") {
            Some(f) => ("index.html", f),
            None => return not_found(),
        },
    };
    let given = |n| headers.get(n).and_then(|v| v.to_str().ok()).unwrap_or("");
    let (file, encoding) = smallest(path, file, given(header::ACCEPT_ENCODING));
    let tag = format!(
        "\"{}\"",
        &crate::enc::hex(file.metadata.sha256_hash())[..32]
    );
    let same = given(header::IF_NONE_MATCH)
        .split(',')
        .any(|t| t.trim().trim_start_matches("W/") == tag);
    let body = match (same, file.data) {
        (true, _) => Bytes::new(),
        (_, Cow::Borrowed(b)) => Bytes::from_static(b),
        (_, Cow::Owned(b)) => b.into(),
    };
    let mut r = Response::new(body.into());
    if same {
        *r.status_mut() = StatusCode::NOT_MODIFIED;
    }
    let h = r.headers_mut();
    let mut set = |name, value: &str| {
        if let Ok(v) = HeaderValue::from_str(value) {
            h.insert(name, v);
        }
    };
    let kind = crate::mime::from_path(path);
    match kind.starts_with("text/") {
        true => set(header::CONTENT_TYPE, &format!("{kind}; charset=utf-8")),
        false => set(header::CONTENT_TYPE, kind),
    }
    set(header::VARY, "accept-encoding");
    set(header::ETAG, &tag);
    if let Some(e) = encoding {
        set(header::CONTENT_ENCODING, e);
    }
    // the names of those change with their content
    set(
        header::CACHE_CONTROL,
        match path.starts_with("assets/") {
            true => "public, max-age=31536000, immutable",
            false => "no-cache",
        },
    );
    set(header::CONTENT_SECURITY_POLICY, CSP);
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::REFERRER_POLICY, "same-origin");
    set(
        header::HeaderName::from_static("permissions-policy"),
        PERMISSIONS,
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn get(path: &str, headers: &[(&'static str, &str)]) -> Response {
        let mut h = HeaderMap::new();
        for (k, v) in headers {
            h.insert(*k, v.parse().unwrap());
        }
        serve(path.parse().unwrap(), h).await
    }

    #[tokio::test]
    async fn the_page_is_sent_compressed_and_only_once() {
        let r = get("/api/nothing/", &[]).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        if Assets::get("index.html").is_none() {
            return; // the web UI was not built
        }
        // an address within the app is answered with the app
        for path in ["/", "/documents/12", "/settings/list"] {
            let r = get(path, &[]).await;
            assert_eq!(
                (r.status(), &r.headers()["content-type"]),
                (
                    StatusCode::OK,
                    &HeaderValue::from_static("text/html; charset=utf-8")
                )
            );
            assert!(
                r.headers()["content-security-policy"]
                    .to_str()
                    .unwrap()
                    .contains("script-src 'self'")
            );
        }
        assert_eq!(
            get("/assets/gone.js", &[]).await.status(),
            StatusCode::NOT_FOUND
        );
        let page = get("/", &[]).await;
        let tag = page.headers()["etag"].to_str().unwrap().to_string();
        let r = get("/", &[("if-none-match", &tag)]).await;
        assert_eq!(r.status(), StatusCode::NOT_MODIFIED);

        let html = axum::body::to_bytes(page.into_body(), 1 << 16)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&html);
        let at = html.find("/assets/index-").unwrap();
        let script = &html[at..at + html[at..].find('"').unwrap()];
        for (accept, kind) in [
            ("gzip, deflate, br", Some("br")),
            ("gzip, br;q=0", Some("gzip")),
            ("identity", None),
        ] {
            let r = get(script, &[("accept-encoding", accept)]).await;
            assert_eq!(r.status(), StatusCode::OK);
            let got = r
                .headers()
                .get("content-encoding")
                .map(|v| v.to_str().unwrap());
            assert_eq!(got, kind, "{accept}");
            assert!(
                r.headers()["cache-control"]
                    .to_str()
                    .unwrap()
                    .contains("immutable")
            );
        }
        assert_eq!(
            get(&format!("{script}.gz"), &[]).await.status(),
            StatusCode::NOT_FOUND
        );
    }
}
