//! The paperless-ngx REST API as far as the app needs it.
use crate::{
    door::{self, Door, Met, PhoneKey},
    gate::{self, Gate},
    tls, util,
};
use reqwest::{
    StatusCode,
    blocking::{Body, RequestBuilder, Response, multipart},
    header,
};
use serde_json::{Value, json};
use std::{
    fmt,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Version 9: the newest both paperless-ngx 2.x and whitepaper speak.
const ACCEPT: &str = "application/json; version=9";
/// How long nothing may happen before the connection counts as dead.
const QUIET: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
pub enum NetError {
    /// No answer: no connection, server down, connection lost. Worth trying again.
    Offline(String),
    /// The token (or password) is not accepted.
    SignIn(String),
    /// The account has two-factor authentication: a code is needed.
    CodeNeeded,
    /// The certificate is not trusted; its SHA-256.
    Certificate(String),
    /// Whoever answers at the paired server's address does not have its key.
    WrongServer,
    /// The reverse proxy in front of the paired server is not the right one, or not good enough.
    Gate(String),
    /// The server answered, but not with what was asked for.
    Refused(u16, String),
    /// Something on the phone, e.g. no space left.
    Local(String),
    Cancelled,
}
pub type Net<T> = Result<T, NetError>;

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            NetError::Offline(m)
            | NetError::SignIn(m)
            | NetError::Refused(_, m)
            | NetError::Gate(m)
            | NetError::Local(m) => f.write_str(m),
            NetError::CodeNeeded => f.write_str("This account needs a two-factor code."),
            NetError::Certificate(_) => {
                f.write_str("The server's certificate is not trusted by this phone.")
            }
            NetError::WrongServer => f.write_str("The answer did not come from the server this phone was paired with, so nothing was sent. If the server was set up anew, sign in again at home or over the VPN."),
            NetError::Cancelled => f.write_str("Stopped."),
        }
    }
}
impl std::error::Error for NetError {}
impl From<anyhow::Error> for NetError {
    fn from(e: anyhow::Error) -> Self {
        NetError::Local(crate::util::say(&e))
    }
}
impl From<rusqlite::Error> for NetError {
    fn from(e: rusqlite::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}
impl From<std::io::Error> for NetError {
    fn from(e: std::io::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}
impl NetError {
    /// The same request may succeed later without anyone doing anything.
    pub fn temporary(&self) -> bool {
        match self {
            NetError::Offline(_) | NetError::Cancelled => true,
            NetError::Refused(s, _) => *s >= 500 || *s == 408 || *s == 429,
            _ => false,
        }
    }
}

pub struct Client {
    http: reqwest::blocking::Client,
    pub base: String,
    token: Option<String>,
    refused: tls::Refused,
    /// Set when connected through the port for paired phones.
    met: Option<door::LastMet>,
    /// The connection to the reverse proxy, around everything else.
    gate: Option<Gate>,
    /// Sent along with every request, e.g. for a gate in front of the server.
    headers: header::HeaderMap,
    /// There are such headers, so requests must not be led to another server.
    stay: Arc<AtomicBool>,
}

/// What a download brought.
#[derive(Debug, PartialEq)]
pub enum Fetched {
    Unchanged,
    New { etag: Option<String>, size: u64 },
}

/// The address as typed → what is prepended to `/api/…`. Without a scheme it is https.
pub fn normalize(address: &str) -> Result<String, String> {
    let a = address.trim();
    let a = if a.contains("://") {
        a.to_string()
    } else {
        format!("https://{a}")
    };
    let u = reqwest::Url::parse(&a).map_err(|_| "This is not a valid address.".to_string())?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none_or(str::is_empty) {
        return Err("The address must start with https:// or http://.".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("Leave user name and password out of the address.".into());
    }
    let path = u.path().trim_end_matches('/');
    let path = path
        .strip_suffix("/api")
        .unwrap_or(path)
        .trim_end_matches('/');
    Ok(format!("{}{path}", u.origin().ascii_serialization()))
}

/// Check a header the user typed.
pub fn own_header(
    name: &str,
    value: &str,
) -> Result<(header::HeaderName, header::HeaderValue), String> {
    let n = header::HeaderName::from_bytes(name.trim().as_bytes())
        .map_err(|_| "This is not a valid header name.".to_string())?;
    const OURS: [header::HeaderName; 9] = [
        header::AUTHORIZATION,
        header::ACCEPT,
        header::ACCEPT_ENCODING,
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::TRANSFER_ENCODING,
        header::HOST,
        header::RANGE,
        header::CONNECTION,
    ];
    if OURS.contains(&n) {
        return Err(format!("The app sets “{n}” itself."));
    }
    let mut v = header::HeaderValue::from_str(value.trim())
        .map_err(|_| "This is not a valid header value.".to_string())?;
    v.set_sensitive(true);
    Ok((n, v))
}

fn error_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => a.iter().find_map(error_text),
        Value::Object(o) => o
            .get("detail")
            .and_then(error_text)
            .or_else(|| o.values().find_map(error_text)),
        _ => None,
    }
}

/// A file being uploaded: reports progress and stops when the sync is told to.
struct Sending {
    file: File,
    sent: u64,
    progress: Box<dyn Fn(u64) + Send>,
    cancel: Arc<AtomicBool>,
}
impl Read for Sending {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("stopped"));
        }
        let n = self.file.read(buf)?;
        self.sent += n as u64;
        (self.progress)(self.sent);
        Ok(n)
    }
}

pub struct NewDocument<'a> {
    pub path: &'a Path,
    pub name: &'a str,
    pub mime: &'a str,
    pub title: Option<&'a str>,
    pub about: &'a crate::store::About,
    pub size: u64,
}

fn builder(cfg: rustls::ClientConfig) -> reqwest::blocking::ClientBuilder {
    reqwest::blocking::Client::builder()
        .tls_backend_preconfigured(cfg)
        .user_agent(concat!("whitepaper-android/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(QUIET)
}

/// Encrypted, or not leaving this machine (tests).
fn unchanged_on_the_way(base: &str) -> bool {
    reqwest::Url::parse(base).is_ok_and(|u| {
        u.scheme() == "https" || matches!(u.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
    })
}

fn door_of(v: &Value) -> Option<Door> {
    let (address, key) = (v["address"].as_str()?, v["key"].as_str()?);
    let ok = address.starts_with("https://")
        && normalize(address).as_deref() == Ok(address)
        && key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    ok.then(|| Door {
        address: address.into(),
        key: key.into(),
    })
}

/// Whether the server ended the connection because it does not know the key.
fn access_denied(e: &reqwest::Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(c) = cause {
        let inner = c
            .downcast_ref::<std::io::Error>()
            .and_then(|e| e.get_ref())
            .and_then(|e| e.downcast_ref::<rustls::Error>());
        if let Some(rustls::Error::AlertReceived(a)) =
            inner.or_else(|| c.downcast_ref::<rustls::Error>())
        {
            return *a == rustls::AlertDescription::AccessDenied;
        }
        cause = c.source();
    }
    false
}

impl Client {
    pub fn new(
        base: &str,
        token: Option<String>,
        pin: Option<String>,
        data_dir: &Path,
    ) -> Net<Client> {
        let (cfg, refused) = tls::config(data_dir, pin)?;
        let secure = base.starts_with("https:");
        let stay = Arc::new(AtomicBool::new(false));
        let stays = stay.clone();
        let http = builder(cfg)
            // never from https to a readable connection
            .redirect(reqwest::redirect::Policy::custom(move |a| {
                if a.previous().len() > 5 {
                    a.error("too many redirects")
                } else if secure && a.url().scheme() != "https" {
                    a.error("the server redirects to an unencrypted address")
                } else if stays.load(Ordering::Relaxed)
                    && a.previous().first().map(|u| u.host_str()) != Some(a.url().host_str())
                {
                    a.error(
                        "the server redirects to another one, which must not get your own headers",
                    )
                } else {
                    a.follow()
                }
            }))
            .build()
            .map_err(|e| NetError::Local(e.to_string()))?;
        Ok(Client {
            http,
            base: base.to_string(),
            token,
            refused,
            met: None,
            gate: None,
            headers: Default::default(),
            stay,
        })
    }

    /// Through the server's port for paired phones, with this phone's own key.
    pub fn paired(
        door: &Door,
        token: String,
        key: Arc<dyn PhoneKey>,
        data_dir: &Path,
    ) -> Net<Client> {
        Client::through(Gate::open(&door.address, data_dir)?, door, token, key)
    }

    pub fn through(gate: Gate, door: &Door, token: String, key: Arc<dyn PhoneKey>) -> Net<Client> {
        let (cfg, met) = door::config(door, key)?;
        let http = builder(cfg)
            .https_only(true)
            .no_proxy()
            // there is no other way out for this client than through the gate
            .unix_socket(gate.socket())
            .connect_timeout(gate::ALL + Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| NetError::Local(e.to_string()))?;
        Ok(Client {
            http,
            base: door.address.clone(),
            token: Some(token),
            refused: Default::default(),
            met: Some(met),
            gate: Some(gate),
            headers: Default::default(),
            stay: Default::default(),
        })
    }

    /// Send these headers too. Names the app needs itself are left out.
    pub fn with_headers(mut self, l: &[(String, String)]) -> Net<Client> {
        for (n, v) in l {
            let (n, v) = own_header(n, v).map_err(NetError::Local)?;
            self.headers.insert(n, v);
        }
        self.stay.store(!self.headers.is_empty(), Ordering::Relaxed);
        Ok(self)
    }

    fn send(&self, r: RequestBuilder) -> Net<Response> {
        let mut r = r
            .headers(self.headers.clone())
            .header(header::ACCEPT, ACCEPT);
        if let Some(t) = &self.token {
            r = r.header(header::AUTHORIZATION, format!("Token {t}"));
        }
        self.refused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(g) = &self.gate {
            g.trouble(); // of an earlier request
        }
        if let Some(m) = &self.met {
            *m.lock().unwrap_or_else(|e| e.into_inner()) = Met::Nobody;
        }
        r.send().map_err(|e| self.broken(e))
    }

    fn broken(&self, e: reqwest::Error) -> NetError {
        if let Some(fp) = self
            .refused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            return NetError::Certificate(fp);
        }
        if let Some(t) = self.gate.as_ref().and_then(Gate::trouble) {
            return t;
        }
        match self
            .met
            .as_ref()
            .map(|m| *m.lock().unwrap_or_else(|e| e.into_inner()))
        {
            Some(Met::Stranger) => return NetError::WrongServer,
            // said by the server itself, not by someone in between
            Some(Met::Server) if access_denied(&e) => {
                return NetError::SignIn(
                    "The server no longer knows this phone. Sign in again at home or over the VPN."
                        .into(),
                );
            }
            _ => {}
        }
        // the innermost cause says what happened ("Connection refused"), the outer ones only that it did
        let mut cause: &dyn std::error::Error = &e;
        while let Some(c) = cause.source() {
            cause = c;
        }
        if e.is_timeout() {
            return NetError::Offline("The server did not answer in time.".into());
        }
        NetError::Offline(format!("No connection to the server ({cause})."))
    }

    fn check(&self, r: Response) -> Net<Response> {
        let s = r.status();
        if s.is_success() || s == StatusCode::NOT_MODIFIED {
            return Ok(r);
        }
        let body = r.json::<Value>().ok();
        let msg = body
            .as_ref()
            .and_then(error_text)
            .unwrap_or_else(|| format!("The server answered with an error ({s})."));
        Err(match s {
            StatusCode::UNAUTHORIZED => NetError::SignIn(msg),
            _ => NetError::Refused(s.as_u16(), msg),
        })
    }

    fn json(&self, r: Response) -> Net<Value> {
        let r = self.check(r)?;
        // read first: a connection lost here is not a wrong answer
        let b = r.bytes().map_err(|e| self.broken(e))?;
        serde_json::from_slice(&b).map_err(|_| {
            NetError::Refused(
                502,
                "This address answers, but not like a whitepaper server.".into(),
            )
        })
    }

    pub fn get(&self, path: &str, query: &[(&str, String)]) -> Net<Value> {
        let r = self.send(self.http.get(format!("{}{path}", self.base)).query(query))?;
        self.json(r)
    }
    pub fn post(&self, path: &str, body: &Value) -> Net<Value> {
        let r = self.send(self.http.post(format!("{}{path}", self.base)).json(body))?;
        self.json(r)
    }
    pub fn patch(&self, path: &str, body: &Value) -> Net<Value> {
        let r = self.send(self.http.patch(format!("{}{path}", self.base)).json(body))?;
        self.json(r)
    }
    pub fn delete(&self, path: &str) -> Net<()> {
        let r = self.send(self.http.delete(format!("{}{path}", self.base)))?;
        self.check(r).map(|_| ())
    }

    /// Find the API behind the address, following redirects such as http → https, which would turn
    /// a sign-in into something else.
    pub fn locate(&mut self) -> Net<()> {
        let r = self.send(self.http.get(format!("{}/api/", self.base)))?;
        let s = r.status();
        let url = r.url().clone();
        if s.is_server_error() {
            return self.check(r).map(|_| ());
        }
        let found = url.path().strip_suffix("/api/").map(str::to_string);
        // whitepaper answers 401 without a token; paperless-ngx 401 or 403
        let json = r
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("json"));
        match found {
            Some(p) if json && (s.is_success() || s == 401 || s == 403) => {
                self.base = format!("{}{p}", url.origin().ascii_serialization());
                Ok(())
            }
            _ => Err(NetError::Refused(
                404,
                "There is no whitepaper server at this address.".into(),
            )),
        }
    }

    /// With `phone`, a server that has a port for paired phones gives a token for that port only, and
    /// says where it is.
    pub fn sign_in(
        &self,
        user: &str,
        password: &str,
        code: Option<&str>,
        phone: Option<(&[u8], &str)>,
    ) -> Net<(String, Option<Door>)> {
        let mut b = json!({"username": user, "password": password});
        if let Some((key, name)) = phone {
            b["phone"] = json!({"key": data_encoding::BASE64.encode(key), "name": name});
        }
        if let Some(c) = code.map(str::trim).filter(|c| !c.is_empty()) {
            b["code"] = json!(c);
        }
        let v = self.post("/api/token/", &b).map_err(|e| match e {
            NetError::Refused(400, m) if m.contains("MFA code is required") => NetError::CodeNeeded,
            NetError::Refused(400, m) if m.contains("MFA") => {
                NetError::SignIn("This code is not right.".into())
            }
            NetError::Refused(400, _) => {
                NetError::SignIn("User name or password is not right.".into())
            }
            e => e,
        })?;
        let token = v["token"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| NetError::Refused(502, "The server did not send a token.".into()))?;
        if v["phone"].is_null() {
            return Ok((token, None));
        }
        let door = door_of(&v["phone"]).ok_or_else(|| {
            NetError::Refused(
                502,
                "The server's answer about its phone port is not valid.".into(),
            )
        })?;
        // its key came with this answer; if someone could have changed that, it is worth nothing
        if !unchanged_on_the_way(&self.base) {
            return Err(NetError::Refused(
                0,
                "This server pairs phones with a key, which needs an encrypted connection. Use its https:// address.".into(),
            ));
        }
        Ok((token, Some(door)))
    }

    /// Send a document; returns the id of the server's task that takes it in.
    pub fn upload(
        &self,
        d: &NewDocument,
        cancel: Arc<AtomicBool>,
        progress: Box<dyn Fn(u64) + Send>,
    ) -> Net<String> {
        let file = File::open(d.path)?;
        let body = Sending {
            file,
            sent: 0,
            progress,
            cancel: cancel.clone(),
        };
        let part = multipart::Part::reader_with_length(body, d.size).file_name(d.name.to_string());
        let part = part
            .mime_str(d.mime)
            .map_err(|e| NetError::Local(e.to_string()))?;
        let mut form = multipart::Form::new();
        if let Some(t) = d.title {
            form = form.text("title", t.chars().take(128).collect::<String>());
        }
        for t in &d.about.tags {
            form = form.text("tags", t.to_string());
        }
        if let Some(c) = d.about.correspondent {
            form = form.text("correspondent", c.to_string());
        }
        if let Some(t) = d.about.document_type {
            form = form.text("document_type", t.to_string());
        }
        if let Some(c) = &d.about.created {
            form = form.text("created", c.clone());
        }
        let req = self
            .http
            .post(format!("{}/api/documents/post_document/", self.base))
            .multipart(form.part("document", part))
            // the limit covers the whole request: allow for 16 KB/s
            .timeout(QUIET + Duration::from_secs(d.size / 16_000));
        let v = self.send(req).and_then(|r| self.json(r)).map_err(|e| {
            if cancel.load(Ordering::Relaxed) {
                NetError::Cancelled
            } else {
                e
            }
        })?;
        v.as_str().map(str::to_string).ok_or_else(|| {
            NetError::Refused(
                502,
                "The server did not say what became of the file.".into(),
            )
        })
    }

    /// Download into `dest`, going on where an earlier attempt stopped. `have`: the ETag of the file
    /// that is already there. A file that does not match the server's checksum is never kept.
    pub fn download(
        &self,
        path: &str,
        dest: &Path,
        have: Option<&str>,
        cancel: &AtomicBool,
    ) -> Net<Fetched> {
        let mut mismatch: Option<String> = None;
        loop {
            match self.download_once(path, dest, have, cancel)? {
                Ok(f) => return Ok(f),
                Err((sum, part, etag, size)) => {
                    if mismatch.as_ref() == Some(&sum) {
                        // twice the same bytes: they are what the server has, its record is out of date
                        finish(&part, dest)?;
                        return Ok(Fetched::New { etag, size });
                    }
                    std::fs::remove_file(&part)?;
                    if mismatch.is_some() {
                        return Err(NetError::Offline("The file arrived damaged.".into()));
                    }
                    mismatch = Some(sum);
                }
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn download_once(
        &self,
        path: &str,
        dest: &Path,
        have: Option<&str>,
        cancel: &AtomicBool,
    ) -> Net<Result<Fetched, (String, PathBuf, Option<String>, u64)>> {
        let part = dest.with_added_extension("part");
        let tag_file = dest.with_added_extension("part-etag");
        let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let part_tag = std::fs::read_to_string(&tag_file)
            .ok()
            .filter(|t| !t.is_empty());
        let mut req = self.http.get(format!("{}{path}", self.base));
        // the bytes as stored: a compressed transfer could not be resumed
        req = req.header(header::ACCEPT_ENCODING, "identity");
        let resume = match &part_tag {
            Some(t) if got > 0 => {
                req = req
                    .header(header::RANGE, format!("bytes={got}-"))
                    .header(header::IF_RANGE, t.clone());
                true
            }
            _ => false,
        };
        if let Some(h) = have.filter(|_| !resume && dest.is_file()) {
            req = req.header(header::IF_NONE_MATCH, h);
        }
        let r = self.send(req)?;
        if r.status() == StatusCode::RANGE_NOT_SATISFIABLE {
            // nothing left to fetch, or a different file: start over
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_file(&tag_file);
            return self.download_once(path, dest, have, cancel);
        }
        let mut r = self.check(r)?;
        if r.status() == StatusCode::NOT_MODIFIED {
            return Ok(Ok(Fetched::Unchanged));
        }
        let etag = r
            .headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let append = r.status() == StatusCode::PARTIAL_CONTENT;
        let expected = r.content_length().map(|n| if append { n + got } else { n });
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(
            &tag_file,
            etag.as_deref()
                .filter(|t| !t.starts_with("W/"))
                .unwrap_or(""),
        )?;
        let mut out = File::options()
            .create(true)
            .write(true)
            .truncate(!append)
            .append(append)
            .open(&part)
            .or_else(|_| {
                if append {
                    File::options().append(true).open(&part)
                } else {
                    File::create(&part)
                }
            })?;
        let mut buf = vec![0u8; 128 * 1024];
        let mut n = if append { got } else { 0 };
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(NetError::Cancelled);
            }
            let k = match r.read(&mut buf) {
                Ok(k) => k,
                Err(_) => {
                    return Err(NetError::Offline(
                        "The connection was lost while downloading.".into(),
                    ));
                }
            };
            if k == 0 {
                break;
            }
            std::io::Write::write_all(&mut out, &buf[..k])?;
            n += k as u64;
        }
        out.sync_all()?;
        if expected.is_some_and(|e| e != n) {
            return Err(NetError::Offline(
                "The connection was lost while downloading.".into(),
            ));
        }
        let _ = std::fs::remove_file(&tag_file);
        // whitepaper's ETags are the SHA-256 of the file; others are only compared
        let sum = etag
            .as_deref()
            .map(|t| t.trim_matches('"').to_lowercase())
            .filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()));
        if let Some(sum) = sum.filter(|_| !path.ends_with("/thumb/")) {
            let real = util::sha256_file(&part)?;
            if real != sum {
                return Ok(Err((real, part, etag, n)));
            }
        }
        finish(&part, dest)?;
        Ok(Ok(Fetched::New { etag, size: n }))
    }
}

fn finish(part: &Path, dest: &Path) -> Net<()> {
    std::fs::rename(part, dest)?;
    if let Some(d) = dest.parent() {
        util::sync_dir(d);
    }
    Ok(())
}

// `Body` is named so that the blocking multipart reader's bounds are visible in one place.
const _: fn(Sending) -> Body = |s| Body::new(s);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(
            normalize(" docs.example.org/ ").unwrap(),
            "https://docs.example.org"
        );
        assert_eq!(
            normalize("http://192.168.1.5:8000").unwrap(),
            "http://192.168.1.5:8000"
        );
        assert_eq!(
            normalize("https://example.org/paper/api/").unwrap(),
            "https://example.org/paper"
        );
        assert!(normalize("ftp://x").is_err());
        assert!(normalize("").is_err());
        assert!(normalize("https://me:pw@example.org").is_err());
    }

    #[test]
    fn a_door_must_be_complete() {
        let k = "ab".repeat(32);
        let d = |a: &str, k: &str| door_of(&json!({"address": a, "key": k})).is_some();
        assert!(d("https://phone.example.org", &k));
        assert!(d("https://phone.example.org:8443", &k));
        assert!(!d("http://phone.example.org", &k));
        assert!(!d("https://me@phone.example.org", &k));
        assert!(!d("https://phone.example.org", &k[1..]));
        assert!(!d("https://phone.example.org", &"XY".repeat(32)));
        assert!(!unchanged_on_the_way("http://192.168.1.5:8000"));
        assert!(unchanged_on_the_way("https://192.168.1.5"));
    }

    #[test]
    fn error_texts() {
        assert_eq!(error_text(&json!({"detail": "No."})).unwrap(), "No.");
        assert_eq!(
            error_text(&json!({"document": ["File type not supported"]})).unwrap(),
            "File type not supported"
        );
        assert_eq!(error_text(&json!({"n": 3})), None);
    }
}
