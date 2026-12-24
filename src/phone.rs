//! Mutual TLS with phones: the app and this server know each other's keys, and nobody in between can read or
//! change what they say, whatever the connection is made of.
//!
//! There are two ways in. Both speak the same protocol and end at the same keys.
//!
//! * **On the general port** (`tunnel`), always on and with nothing to set up. The phone asks to go on with another
//!   protocol (`Upgrade`, as browsers do for WebSockets), which works straight to the server, also without
//!   any certificate, and through reverse proxies alike. Inside, the phone signs in and does what it
//!   could do on that port anyway: this protects the connection and the token, it is no wall around the server.
//! * **The phone port** (`listen`), for those who keep everything else inside their network: the only door meant to
//!   face the internet. A stranger gets as far as the handshake; no byte of HTTP of theirs is ever read. Behind it,
//!   only what the app needs is served (`allowed`), and phones have to be approved on the console first.
//!   A reverse proxy may stand in front that takes off a TLS connection of its own. The phone then checks
//!   that proxy's certificate first, and speaks to this port inside.
//!
//! What both have in common:
//!
//! * The keys themselves are compared (RFC 7250 raw public keys): no authority whose theft or mistake
//!   would let others in, no names or dates to get wrong, and no certificate of a stranger is parsed.
//! * TLS 1.3 only, with exactly one choice of everything: key exchange with ML-KEM-1024 and P-384 (both
//!   would have to be broken), AES-256-GCM, and a server key of ML-DSA-87. Phones sign with P-256, as
//!   their key chips can do nothing newer; the token, more than 150 random bits inside this connection, is what a
//!   quantum computer could not make up for. No resumption (it would skip the check of the key), no
//!   early data.
//! * The server shows its key first. The phone shows its own only to the right one, and sends its token last.
//! * A phone's token is worth nothing without the phone's key.
//!
//! How the phone gets to know the server's key: on the general port it is the one that answered when signing in.
//! Where the connection does not vouch for that (http), the app shows it as a code to compare before the password is
//! sent. For the phone port, phone and server derive a code from both keys and the token. It is typed from
//! the phone into the server's console, and the console's answer into the phone (`Pairing`).
use crate::{auth::token_hash, config::Config, enc::hex, error::ApiError, sql::Pool};
use anyhow::{Context, Result, ensure};
use axum::{
    Extension, Json, Router,
    extract::{ConnectInfo, Request, State, connect_info::Connected},
    http::{Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    serve::{IncomingStream, Listener},
};
use hyper_util::rt::TokioIo;
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, Error, PeerIncompatible,
    ServerConfig, SignatureScheme,
    client::danger::HandshakeSignatureValid,
    crypto::{CryptoProvider, aws_lc_rs, verify_tls13_signature_with_raw_key},
    pki_types::{
        CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, SubjectPublicKeyInfoDer, UnixTime,
    },
    server::{
        ClientHello, NoServerSessionStorage, ResolvesServerCert,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    sign::CertifiedKey,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashSet, VecDeque},
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

/// A phone that was not here for so long has to be paired again.
pub const FORGET_DAYS: i64 = 90;
/// Strangers can hold at most this many connections, each for at most `HANDSHAKE`.
const HANDSHAKES: usize = 64;
const HANDSHAKE: Duration = Duration::from_secs(10);

/// Where the phone port listens, and where phones find it.
#[derive(Clone, Debug, PartialEq)]
pub struct Door {
    pub bind: String,
    /// The public host name; connections asking for another one are refused.
    pub host: String,
    /// `https://host[:port]`: a reverse proxy with a certificate for that name is in front.
    /// `mtls://host[:port]`: nothing is, phones reach the port itself.
    pub url: String,
}

impl Door {
    pub fn new(bind_addr: &str, port: &str, address: Option<&str>, general: &str) -> Result<Door> {
        let port: u16 = port.parse().ok().filter(|p| *p > 0).with_context(|| {
            format!("PAPERLESS_MTLS_PORT={port:?}: expected a port number, e.g. 8443")
        })?;
        ensure!(
            general.parse() != Ok(port),
            "PAPERLESS_MTLS_PORT and PAPERLESS_PORT must be different ports"
        );
        let address = address.context(
            "PAPERLESS_MTLS_PORT needs PAPERLESS_MTLS_ADDRESS: the public host[:port] where phones reach it, e.g. phone.example.org",
        )?;
        let (scheme, address) = match address.strip_prefix("mtls://") {
            Some(a) => ("mtls", a),
            None => ("https", address),
        };
        let (host, public_port) = address
            .parse::<axum::http::uri::Authority>()
            .ok()
            .filter(|a| !address.contains('@') && !a.host().is_empty())
            .and_then(|a| {
                let port = match &address[a.host().len()..] {
                    "" => 443,
                    p => p.strip_prefix(':')?.parse::<u16>().ok().filter(|p| *p > 0)?,
                };
                Some((a.host().to_ascii_lowercase(), port))
            })
            .with_context(|| format!("PAPERLESS_MTLS_ADDRESS={address:?}: expected host or host:port, without https:// or a path; with mtls:// in front if there is no reverse proxy"))?;
        Ok(Door {
            bind: format!("{bind_addr}:{port}"),
            url: match public_port {
                443 => format!("{scheme}://{host}"),
                p => format!("{scheme}://{host}:{p}"),
            },
            host,
        })
    }
}

/// The phone's key a connection was made with. Ordinary requests never carry one.
#[derive(Clone, Debug, PartialEq)]
pub struct PhoneKey {
    /// SHA-256 of the public key, hex. That the phone has the private half was proven, not that it is a known one.
    pub key: String,
    /// The connection came through the phone port.
    pub outside: bool,
}

/// What `tokens.phone_ok` says of a phone.
mod state {
    pub const WAITS: i64 = 0;
    /// On the console: it may use the phone port.
    pub const APPROVED: i64 = 1;
    /// Signed in on the general port and allowed there only. Were a phone port opened later, it would have to
    /// be approved for that.
    pub const INSIDE: i64 = 2;
}

/// The start of every P-256 public key in SubjectPublicKeyInfo form; the point (64 bytes) follows.
const P256: [u8; 27] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00, 0x04,
];

/// Fingerprint of a public key a phone sent; `None` if it is not a P-256 key.
pub fn fingerprint(spki: &[u8]) -> Option<String> {
    (spki.len() == 91 && spki.starts_with(&P256)).then(|| hex(Sha256::digest(spki)))
}

// ---- the server's key ----

pub const KEY_FILE: &str = "phone-port.mldsa87.key";

fn key_file(cfg: &Config) -> PathBuf {
    cfg.data_dir.join(KEY_FILE)
}

/// For restores: with the old key a restored database would let phones in that were removed since the
/// backup was made. The server makes a new one and forgets them.
pub fn drop_key(data_dir: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_file(data_dir.join(KEY_FILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn read_key(cfg: &Config) -> Result<Arc<dyn rustls::sign::SigningKey>> {
    let f = key_file(cfg);
    let der = std::fs::read(&f).with_context(|| format!("reading {}", f.display()))?;
    aws_lc_rs::sign::any_supported_type(&PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der)))
        .ok()
        .filter(|k| k.choose_scheme(&[SignatureScheme::ML_DSA_87]).is_some())
        .with_context(|| {
            format!(
                "{} is damaged; delete it to make a new key (every phone must then be paired again)",
                f.display()
            )
        })
}

fn public(k: &dyn rustls::sign::SigningKey) -> Option<Vec<u8>> {
    k.public_key().map(|p| p.as_ref().to_vec())
}

/// Fingerprint of the server's key, which phones keep.
pub fn server_fingerprint(cfg: &Config) -> Result<String> {
    public(read_key(cfg)?.as_ref())
        .map(|p| hex(Sha256::digest(p)))
        .context("the server's key for phones has no public half")
}

/// The key as people compare it, 100 bits of it: too many to find another key for. The app has the same
/// function (mobile/core/src/door.rs).
pub fn code_of(fingerprint: &str) -> String {
    let b = data_encoding::BASE32_NOPAD
        .encode(&Sha256::digest(format!("whitepaper key 1\n{fingerprint}\n"))[..15]);
    let four: Vec<&str> = (0..20).step_by(4).map(|i| &b[i..i + 4]).collect();
    four.join("-")
}

/// Make the server's key if there is none. It is not part of backups: a restored server gets a new
/// one, and phones in the restored database (perhaps removed since) are forgotten with the old one.
pub async fn ensure_key(pool: &Pool, cfg: &Config) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = key_file(cfg);
    if f.try_exists()? {
        return Ok(());
    }
    let n = crate::sql::query("DELETE FROM tokens WHERE phone_key IS NOT NULL")
        .execute(pool)
        .await?
        .rows_affected();
    if n > 0 {
        tracing::warn!("the server has a new key: {n} phones must sign in again");
    }
    // before: a P-256 key
    let _ = std::fs::remove_file(cfg.data_dir.join("phone-port.key"));
    let key =
        ::aws_lc_rs::signature::PqdsaKeyPair::generate(&::aws_lc_rs::signature::ML_DSA_87_SIGNING)
            .and_then(|k| k.to_pkcs8v1())
            .map_err(|_| anyhow::anyhow!("the server's key for phones could not be made"))?;
    let tmp = f.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    out.write_all(key.as_ref())?;
    out.sync_all()?;
    std::fs::rename(&tmp, &f)?;
    Ok(())
}

// ---- TLS ----

/// Both ends are ours, so there is nothing to negotiate: only the strongest of each (category 5, the
/// highest NIST has). A client that cannot do it is not our app.
fn provider() -> CryptoProvider {
    CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::SECP384R1MLKEM1024],
        cipher_suites: vec![aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384],
        ..aws_lc_rs::default_provider()
    }
}

/// Lets in the phones registered when the connection was made; without a list everyone who proves to have
/// the key they show, as on the general port anyone may knock.
#[derive(Debug)]
struct Registered {
    keys: Option<HashSet<String>>,
    provider: Arc<CryptoProvider>,
}

impl ClientCertVerifier for Registered {
    fn offer_client_auth(&self) -> bool {
        true
    }
    fn client_auth_mandatory(&self) -> bool {
        true
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        key: &CertificateDer<'_>,
        more: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        match fingerprint(key) {
            Some(fp) if more.is_empty() && self.keys.as_ref().is_none_or(|k| k.contains(&fp)) => {
                Ok(ClientCertVerified::assertion())
            }
            _ => Err(CertificateError::ApplicationVerificationFailure.into()),
        }
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(PeerIncompatible::Tls12NotOffered.into())
    }
    /// Proves that the other side holds the private half of the key it named.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(key.as_ref()),
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ECDSA_NISTP256_SHA256]
    }
}

/// On the phone port, shows the server's key only to those who know its name: scanners trying addresses
/// learn nothing.
#[derive(Debug)]
struct OnlyByName {
    host: Option<String>,
    key: Arc<CertifiedKey>,
}

impl ResolvesServerCert for OnlyByName {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let ok = match (&self.host, hello.server_name()) {
            (None, _) => true,
            (Some(host), Some(n)) => n.eq_ignore_ascii_case(host),
            // names only are sent, never addresses
            (Some(host), None) => host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok(),
        };
        ok.then(|| self.key.clone())
    }
    fn only_raw_public_keys(&self) -> bool {
        true
    }
}

/// Phones not used since then have to sign in again.
fn forgotten_since() -> String {
    (chrono::Utc::now() - chrono::Duration::days(FORGET_DAYS)).to_rfc3339()
}

/// Keys of the phones that may connect to the phone port: approved, of active accounts, and used not too long ago.
async fn registered(pool: &Pool) -> Result<HashSet<String>> {
    let keys: Vec<String> = crate::sql::scalar(
        "SELECT t.phone_key FROM tokens t JOIN users u ON u.id = t.user_id
         WHERE t.phone_key IS NOT NULL AND t.phone_ok = ? AND u.is_active != 0 AND max(t.created, t.last_used) > ?",
    )
    .bind(state::APPROVED)
    .bind(forgotten_since())
    .fetch_all(pool)
    .await?;
    Ok(keys.into_iter().collect())
}

struct Tls {
    provider: Arc<CryptoProvider>,
    name: Arc<OnlyByName>,
}

impl Tls {
    fn new(cfg: &Config, host: Option<String>) -> Result<Tls> {
        let key = read_key(cfg)?;
        let public =
            public(key.as_ref()).context("the server's key for phones has no public half")?;
        Ok(Tls {
            provider: Arc::new(provider()),
            name: Arc::new(OnlyByName {
                host,
                key: Arc::new(CertifiedKey::new(vec![CertificateDer::from(public)], key)),
            }),
        })
    }

    fn config(&self, keys: Option<HashSet<String>>) -> Result<ServerConfig> {
        let mut c = ServerConfig::builder_with_provider(self.provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(Arc::new(Registered {
                keys,
                provider: self.provider.clone(),
            }))
            .with_cert_resolver(self.name.clone());
        c.session_storage = Arc::new(NoServerSessionStorage {});
        c.send_tls13_tickets = 0;
        c.max_early_data_size = 0;
        c.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(c)
    }
}

/// The connection, and the key the phone has.
async fn handshake<S>(cfg: Arc<ServerConfig>, s: S) -> Result<(TlsStream<S>, String)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let s = TlsAcceptor::from(cfg).accept(s).await?;
    let key = s
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .and_then(|c| fingerprint(c))
        .context("no key")?;
    Ok((s, key))
}

/// A phone that lost its connection never says goodbye.
pub fn keep_alive(s: &TcpStream) -> std::io::Result<()> {
    s.set_nodelay(true)?;
    socket2::SockRef::from(s).set_tcp_keepalive(
        &socket2::TcpKeepalive::new()
            .with_time(Duration::from_secs(60))
            .with_interval(Duration::from_secs(20)),
    )
}

/// The handshakes under way.
#[derive(Default)]
struct Shaking(Mutex<VecDeque<tokio::task::AbortHandle>>);

impl Shaking {
    /// Hand over the connection that `work` makes, if it does so in time. It is not one of those that may be
    /// dropped any more then.
    fn start<S: Send + 'static>(
        &self,
        from: String,
        to: mpsc::Sender<Ready<S>>,
        work: impl Future<Output = Result<Ready<S>>> + Send + 'static,
    ) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Full: the one that has waited longest goes, not the newcomer. A phone needs a moment, so
        // it gets through while someone else keeps connections open and says nothing.
        all.retain(|h| !h.is_finished());
        if all.len() >= HANDSHAKES
            && let Some(oldest) = all.pop_front()
        {
            oldest.abort();
        }
        let task = tokio::spawn(async move {
            let why = match tokio::time::timeout(HANDSHAKE, work).await {
                Ok(Ok(c)) => {
                    tokio::spawn(async move { to.send(c).await });
                    return;
                }
                Ok(Err(e)) => format!("{e:#}"),
                Err(_) => "no handshake in time".into(),
            };
            tracing::info!(target: "whitepaper::phone", "refused a connection {from}: {why}");
        });
        all.push_back(task.abort_handle());
    }
}

type Ready<S> = (TlsStream<S>, PhoneKey);

/// Yields only connections whose handshake succeeded.
pub struct PhoneListener<S> {
    ready: mpsc::Receiver<Ready<S>>,
}

impl<S> Listener for PhoneListener<S>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Io = TlsStream<S>;
    type Addr = PhoneKey;
    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(c) => c,
            None => std::future::pending().await,
        }
    }
    fn local_addr(&self) -> std::io::Result<PhoneKey> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

impl<S> Connected<IncomingStream<'_, PhoneListener<S>>> for PhoneKey
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    fn connect_info(s: IncomingStream<'_, PhoneListener<S>>) -> Self {
        s.remote_addr().clone()
    }
}

// ---- the phone port ----

pub async fn listen(pool: &Pool, cfg: &Config, door: &Door) -> Result<PhoneListener<TcpStream>> {
    let tls = Arc::new(Tls::new(cfg, Some(door.host.clone()))?);
    tls.config(None)?; // a mistake in it shows at the start
    let l = TcpListener::bind(&door.bind)
        .await
        .with_context(|| format!("phone port {}", door.bind))?;
    Ok(PhoneListener {
        ready: accept(l, pool.clone(), tls),
    })
}

fn accept(l: TcpListener, pool: Pool, tls: Arc<Tls>) -> mpsc::Receiver<Ready<TcpStream>> {
    let (tx, ready) = mpsc::channel(1);
    tokio::spawn(async move {
        let shaking = Shaking::default();
        loop {
            let (s, peer) = tokio::select! {
                _ = tx.closed() => return, // the server is shutting down
                a = l.accept() => match a {
                    Ok(a) => a,
                    Err(e) => {
                        // out of file descriptors, or the other side was gone already
                        tracing::debug!("phone port: {e}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                },
            };
            let (pool, tls) = (pool.clone(), tls.clone());
            shaking.start(format!("from {peer}"), tx.clone(), async move {
                keep_alive(&s)?;
                // Made anew for every connection, so that a phone removed a moment ago (also by the command
                // line, another process) is refused already. If the database cannot be read, so is everyone.
                let cfg = tls.config(Some(registered(&pool).await?))?;
                let (s, key) = handshake(Arc::new(cfg), s).await?;
                Ok((s, PhoneKey { key, outside: true }))
            });
        }
    });
    ready
}

// ---- on the general port ----

/// What the phone asks to go on with, as `Upgrade: whitepaper-mtls`.
pub const PROTOCOL: &str = "whitepaper-mtls";
pub const TUNNEL: &str = "/api/mtls/";
type Upgraded = TokioIo<hyper::upgrade::Upgraded>;

struct Tunnel {
    tls: Arc<ServerConfig>,
    shaking: Shaking,
    to: mpsc::Sender<Ready<Upgraded>>,
}

/// The route that turns a connection into one with mutual TLS, and where these connections come out.
pub fn tunnel(cfg: &Config) -> Result<(Router, PhoneListener<Upgraded>)> {
    let (to, ready) = mpsc::channel(1);
    let tunnel = Tunnel {
        // any key: who it belongs to shows with the token, which is looked up for each request
        tls: Arc::new(Tls::new(cfg, None)?.config(None)?),
        shaking: Default::default(),
        to,
    };
    let route = Router::new()
        .route(TUNNEL, get(upgrade))
        .with_state(Arc::new(tunnel));
    Ok((route, PhoneListener { ready }))
}

async fn upgrade(State(t): State<Arc<Tunnel>>, mut req: Request) -> Response {
    let asks = |name: header::HeaderName, value: &str| {
        req.headers()
            .get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .any(|v| v.trim().eq_ignore_ascii_case(value))
    };
    if !asks(header::CONNECTION, "upgrade") || !asks(header::UPGRADE, PROTOCOL) {
        // also what the phone gets if a reverse proxy leaves these headers out
        return (
            StatusCode::UPGRADE_REQUIRED,
            [(header::UPGRADE, PROTOCOL), (header::CONNECTION, "Upgrade")],
            Json(serde_json::json!({"detail": format!("This address is for the app only, with the headers Connection: Upgrade and Upgrade: {PROTOCOL}.")})),
        )
            .into_response();
    }
    let on = hyper::upgrade::on(&mut req);
    let tls = t.tls.clone();
    t.shaking
        .start("on the general port".into(), t.to.clone(), async move {
            let (s, key) = handshake(tls, TokioIo::new(on.await?)).await?;
            Ok((
                s,
                PhoneKey {
                    key,
                    outside: false,
                },
            ))
        });
    (
        StatusCode::SWITCHING_PROTOCOLS,
        [(header::UPGRADE, PROTOCOL), (header::CONNECTION, "Upgrade")],
    )
        .into_response()
}

// ---- what is served ----

/// What the app asks for, and nothing else: no sign-in, no accounts, settings, backups, share links
/// or web pages. A phone in the wrong hands can then at most do what its library can.
fn allowed(m: &Method, path: &str) -> bool {
    let (get, post) = (*m == Method::GET, *m == Method::POST);
    let Some(p) = path
        .strip_prefix("/api/")
        .map(|p| p.strip_suffix('/').unwrap_or(p))
    else {
        return false;
    };
    let parts: Vec<&str> = p.split('/').collect();
    let id = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match parts.as_slice() {
        ["documents" | "tasks" | "custom_fields" | "saved_views" | "storage_paths"] => get,
        ["tags" | "correspondents" | "document_types" | "trash"] => get || post,
        ["documents", "post_document" | "bulk_edit"] => post,
        ["documents", n] if id(n) => get || *m == Method::PATCH || *m == Method::DELETE,
        ["documents", n, "notes"] if id(n) => get || post,
        ["documents", n, "thumb" | "preview" | "download"] if id(n) => get,
        _ => false,
    }
}

/// For what must not be done with a phone from anywhere in the world: nothing that cannot be undone, and
/// nothing that gives documents to someone else.
pub fn only_inside(phone: &Option<Extension<PhoneKey>>, what: bool) -> Result<(), ApiError> {
    if phone.as_ref().is_some_and(|p| p.outside) && what {
        return Err(ApiError::Detail(
            StatusCode::FORBIDDEN,
            "This is not possible from a paired phone. Use the web page at home or over the VPN."
                .into(),
        ));
    }
    Ok(())
}

async fn guard(mut req: Request, next: Next) -> Response {
    // without the key of its connection a request would count as one from the general port
    let Some(ConnectInfo(key)) = req.extensions().get::<ConnectInfo<PhoneKey>>().cloned() else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if key.outside && !allowed(req.method(), req.uri().path()) {
        return ApiError::not_found().into_response();
    }
    req.extensions_mut().insert(key);
    next.run(req).await
}

/// `api` as served to phones: on the phone port what is `allowed`, on the general port all of it.
pub fn guarded(api: Router) -> Router {
    api.layer(middleware::from_fn(guard))
}

// ---- pairing ----

/// How long a phone may wait for its approval.
const WAIT: chrono::Duration = chrono::Duration::hours(1);

/// What both sides make of a pairing, each from what it sent and got. Had anything in between exchanged
/// a key or the token, the two would differ. The app has the same function (mobile/core/src/door.rs).
#[derive(Debug, PartialEq)]
pub struct Pairing {
    /// Shown by the phone, typed into the console: 100 bits, too many to find other keys for.
    pub code: String,
    /// The console's answer, typed into the phone. It proves that the console knew the code.
    pub answer: String,
}

/// Fingerprints of the keys, and the token's hash, all in hex.
pub fn pairing(server: &str, phone: &str, token: &str) -> Pairing {
    let d = Sha256::digest(format!(
        "whitepaper pairing 1\n{server}\n{phone}\n{token}\n"
    ));
    let code = data_encoding::BASE32_NOPAD.encode(&d[..15]);
    let n = u32::from_be_bytes([d[16], d[17], d[18], d[19]]) % 1_000_000;
    Pairing {
        code: code[..20].to_string(),
        answer: format!("{n:06}"),
    }
}

/// Register a phone for a user who just proved who they are; returns its token. For the phone port it is worth
/// nothing until the pairing is approved, and a phone paired before works on until then. `inside`: for the
/// general port, over a connection made with that key.
pub async fn pair(pool: &Pool, uid: i64, key: &str, name: &str, inside: bool) -> Result<String> {
    let token = crate::auth::new_token();
    let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    let now = chrono::Utc::now();
    let mut tx = pool.begin().await?;
    crate::sql::query(
        "DELETE FROM tokens WHERE phone_key IS NOT NULL
         AND ((user_id = ? AND phone_key = ? AND (phone_ok = 0 OR ?)) OR (phone_ok = 0 AND created < ?))",
    )
    .bind(uid)
    .bind(key)
    .bind(inside)
    .bind((now - WAIT).to_rfc3339())
    .execute(&mut *tx)
    .await?;
    crate::sql::query(
        "INSERT INTO tokens (key_hash, user_id, created, phone_key, phone_name, phone_ok) VALUES (?,?,?,?,?,?)",
    )
    .bind(token_hash(&token))
    .bind(uid)
    .bind(now.to_rfc3339())
    .bind(key)
    .bind(&name)
    .bind(if inside { state::INSIDE } else { state::WAITS })
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if inside {
        tracing::info!(target: "whitepaper::phone", "phone {name:?} of user {uid} signed in with its own key");
        return Ok(token);
    }
    tracing::warn!(target: "whitepaper::phone", "phone {name:?} of user {uid} waits to be approved with: whitepaper phone approve <code on the phone>");
    Ok(token)
}

/// Let the phone in that shows this code; returns its name, its user and the answer for the phone.
/// Only for the console: a web page could be changed by what stands in front of the server.
pub async fn approve(pool: &Pool, cfg: &Config, code: &str) -> Result<(String, String, String)> {
    let code: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let server = server_fingerprint(cfg)?;
    let rows = crate::sql::query(
        "SELECT t.key_hash, t.user_id, t.phone_key, t.phone_name, u.username FROM tokens t JOIN users u ON u.id = t.user_id
         WHERE t.phone_key IS NOT NULL AND t.phone_ok = 0 AND t.created > ?",
    )
    .bind((chrono::Utc::now() - WAIT).to_rfc3339())
    .fetch_all(pool)
    .await?;
    for r in rows {
        let (hash, key): (String, String) = (r.get("key_hash"), r.get("phone_key"));
        let p = pairing(&server, &key, &hash);
        if p.code != code {
            continue;
        }
        let mut tx = pool.begin().await?;
        crate::sql::query(
            "DELETE FROM tokens WHERE user_id = ? AND phone_key = ? AND key_hash != ?",
        )
        .bind(r.get::<i64, _>("user_id"))
        .bind(&key)
        .bind(&hash)
        .execute(&mut *tx)
        .await?;
        let n = crate::sql::query("UPDATE tokens SET phone_ok = 1 WHERE key_hash = ?")
            .bind(&hash)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        ensure!(n == 1, "the phone was removed meanwhile");
        tx.commit().await?;
        return Ok((r.get("phone_name"), r.get("username"), p.answer));
    }
    anyhow::bail!(
        "No phone that signed in within the last hour shows this code. Check the code. If it is right, something \
         between the phone and this server exchanged the keys: do not continue on the phone, and look at what \
         stands in front of the server."
    )
}

pub struct Phone {
    pub id: String,
    pub user: String,
    pub name: String,
    pub key: String,
    pub created: String,
    pub last_used: String,
    /// It is let in; one for the phone port was approved on the console.
    pub approved: bool,
}

/// The user and the last use of a phone's token, if it may be used on this connection.
pub async fn token(pool: &Pool, hash: &str, phone: &PhoneKey) -> Result<Option<crate::sql::Row>> {
    crate::sql::query(
        "SELECT user_id, last_used FROM tokens WHERE key_hash = ? AND phone_key = ?
         AND (phone_ok = ? OR (phone_ok = ? AND NOT ?)) AND max(created, last_used) > ?",
    )
    .bind(hash)
    .bind(&phone.key)
    .bind(state::APPROVED)
    .bind(state::INSIDE)
    .bind(phone.outside)
    .bind(forgotten_since())
    .fetch_optional(pool)
    .await
}

/// Paired phones, of one user or all.
pub async fn list(pool: &Pool, uid: Option<i64>) -> Result<Vec<Phone>> {
    Ok(crate::sql::query(
        "SELECT substr(t.key_hash, 1, 16) AS id, u.username, t.phone_name, t.phone_key, t.phone_ok, t.created, max(t.created, t.last_used) AS used
         FROM tokens t JOIN users u ON u.id = t.user_id
         WHERE t.phone_key IS NOT NULL AND (?1 IS NULL OR t.user_id = ?1) ORDER BY used DESC",
    )
    .bind(uid)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|r| Phone {
        id: r.get("id"),
        user: r.get("username"),
        name: r.get("phone_name"),
        key: r.get("phone_key"),
        created: r.get("created"),
        last_used: r.get("used"),
        approved: r.get::<i64, _>("phone_ok") != 0,
    })
    .collect())
}

/// Shut a phone (`None`: all of them) out, also from connections it has open: every request looks
/// for its token.
pub async fn remove(pool: &Pool, uid: Option<i64>, id: Option<&str>) -> Result<u64> {
    Ok(crate::sql::query(
        "DELETE FROM tokens WHERE phone_key IS NOT NULL AND (?1 IS NULL OR user_id = ?1)
         AND (?2 IS NULL OR substr(key_hash, 1, 16) = ?2)",
    )
    .bind(uid)
    .bind(id)
    .execute(pool)
    .await?
    .rows_affected())
}

#[cfg(test)]
#[path = "phone_tests.rs"]
mod tests;
