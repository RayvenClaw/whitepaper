//! What lies between the phone and the server on the way to a connection with mutual TLS (`door`), which goes
//! through all of it as it is:
//!
//! * On the server's ordinary address: that address, plain or with TLS, and behind it maybe a reverse proxy.
//!   The phone asks it to go on with another protocol, as browsers do for WebSockets.
//! * On a port of its own for paired phones, behind a reverse proxy with a certificate: a TLS connection to that
//!   proxy. The phone checks the certificate first, and only through it does it speak to the server.
//!   Both must be right; neither end can vouch for the other.
//! * On such a port without a proxy: nothing.
//!
//! The HTTP client makes the inner connection over a socket file in the app's private directory; this
//! puts everything else around it.
use crate::{
    api::{Net, NetError},
    tls, util,
};
use reqwest::header::HeaderMap;
use rustls::{
    AlertDescription, ClientConfig, Error, RootCertStore,
    client::{Resumption, WebPkiServerVerifier},
    crypto::{CryptoProvider, aws_lc_rs},
    pki_types::ServerName,
};
use std::{
    io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpStream, UnixListener, UnixStream},
    sync::oneshot,
};

/// For one address of the server, and for all of it until the inner connection can begin.
const ONE: Duration = Duration::from_secs(5);
pub const ALL: Duration = Duration::from_secs(15);
/// What the directories of the socket files are called; leftovers are swept at the start.
pub const DIR: &str = "gate-";

/// The server's address for asking, and the protocol asked for (the server's `src/phone.rs`).
const TUNNEL: &str = "/api/mtls/";
const PROTOCOL: &str = "whitepaper-mtls";
/// An answer longer than that is none of the server's.
const MAX_ANSWER: usize = 32 * 1024;

/// Why a connection did not get as far as the server's key.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Net(NetError),
    /// Instead of going on with mutual TLS, whoever answered at the ordinary address said this.
    Answer(u16),
}

impl From<Trouble> for NetError {
    fn from(t: Trouble) -> NetError {
        match t {
            Trouble::Net(e) => e,
            // the server is being restarted, or there is too much to do
            Trouble::Answer(s) if s >= 500 || s == 408 || s == 429 => {
                NetError::Offline(format!("The server did not answer properly ({s})."))
            }
            Trouble::Answer(426) => NetError::Gate(PROXY_DROPS_IT.into()),
            Trouble::Answer(s) => NetError::Gate(format!(
                "The server did not accept this phone's protected connection ({s}). Nothing was sent. Something in front of it may keep the app out, or this is not the server any more."
            )),
        }
    }
}

pub const PROXY_DROPS_IT: &str = "The reverse proxy in front of the server does not pass on the headers “Upgrade” and “Connection”, which this phone's protected connection needs. Allow them there, as for WebSockets.";

type Last = Arc<Mutex<Option<Trouble>>>;

/// Open until dropped.
pub struct Gate {
    dir: PathBuf,
    trouble: Last,
    _stop: oneshot::Sender<()>,
}

impl Drop for Gate {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Way {
    host: String,
    port: u16,
    outer: Option<Outer>,
    /// Sent first, to be allowed to go on with mutual TLS.
    ask: Option<Vec<u8>>,
}

/// TLS around everything.
struct Outer {
    name: ServerName<'static>,
    tls: tokio_rustls::TlsConnector,
    /// Only on the ordinary address: a certificate the user might accept.
    refused: Option<tls::Refused>,
}

/// TLS 1.3 with a key exchange that also a quantum computer could not undo later, or none at all.
fn strict(roots: Arc<RootCertStore>) -> anyhow::Result<ClientConfig> {
    use aws_lc_rs::{cipher_suite as c, kx_group as k};
    let provider = Arc::new(CryptoProvider {
        // the first is what proxies have; the others for those that were told to do more
        kx_groups: vec![
            k::X25519MLKEM768,
            k::SECP384R1MLKEM1024,
            k::SECP256R1MLKEM768,
        ],
        cipher_suites: vec![
            c::TLS13_AES_256_GCM_SHA384,
            c::TLS13_CHACHA20_POLY1305_SHA256,
        ],
        ..aws_lc_rs::default_provider()
    });
    let verifier = WebPkiServerVerifier::builder_with_provider(roots, provider.clone()).build()?;
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_webpki_verifier(verifier)
        .with_no_client_auth();
    // a ticket would let the proxy recognise the phone
    cfg.resumption = Resumption::disabled();
    Ok(cfg)
}

fn parse(address: &str) -> Net<(reqwest::Url, String, u16)> {
    let bad = || NetError::Local("The address of the server is not valid.".into());
    let u = reqwest::Url::parse(address).map_err(|_| bad())?;
    let host = u
        .host_str()
        .ok_or_else(bad)?
        .trim_matches(['[', ']'])
        .to_string();
    let port = u.port_or_known_default().unwrap_or(443);
    Ok((u, host, port))
}

fn name(host: &str) -> Net<ServerName<'static>> {
    ServerName::try_from(host.to_string())
        .map_err(|_| NetError::Local("The address of the server is not valid.".into()))
}

impl Gate {
    /// To a port for paired phones, `https://…` through a reverse proxy or `mtls://…` straight to it.
    /// Nothing is connected yet.
    pub fn open(address: &str, data_dir: &Path) -> Net<Gate> {
        Gate::trusting(address, data_dir, tls::system_roots(data_dir))
    }

    pub fn trusting(address: &str, data_dir: &Path, roots: Arc<RootCertStore>) -> Net<Gate> {
        let (u, host, port) = parse(address)?;
        let outer = match u.scheme() {
            "https" => Some(Outer {
                name: name(&host)?,
                tls: Arc::new(strict(roots)?).into(),
                refused: None,
            }),
            "mtls" => None,
            _ => {
                return Err(NetError::Local(
                    "The address of the server is not valid.".into(),
                ));
            }
        };
        Gate::to(
            Way {
                host,
                port,
                outer,
                ask: None,
            },
            data_dir,
        )
    }

    /// To the server's ordinary address. Around the inner connection, that one is as good as it is
    /// for browsers: `pin` is a certificate the user accepted, `headers` are for a gate in front of the server.
    pub fn ordinary(
        base: &str,
        pin: Option<String>,
        headers: &HeaderMap,
        data_dir: &Path,
    ) -> Net<Gate> {
        let (u, host, port) = parse(base)?;
        let outer = match u.scheme() {
            "https" => {
                let (mut cfg, refused) = tls::config(data_dir, pin)?;
                // with HTTP/2 there is no going on with another protocol
                cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
                Some(Outer {
                    name: name(&host)?,
                    tls: Arc::new(cfg).into(),
                    refused: Some(refused),
                })
            }
            _ => None,
        };
        let at = u.origin().ascii_serialization();
        let at = at.split("://").nth(1).unwrap_or(&host);
        let path = u.path().trim_end_matches('/');
        let mut ask = format!(
            "GET {path}{TUNNEL} HTTP/1.1\r\nHost: {at}\r\nConnection: Upgrade\r\nUpgrade: {PROTOCOL}\r\nUser-Agent: {}\r\nAccept: application/json\r\n",
            crate::api::AGENT
        )
        .into_bytes();
        for (n, v) in headers {
            ask.extend(n.as_str().as_bytes());
            ask.extend(b": ");
            ask.extend(v.as_bytes());
            ask.extend(b"\r\n");
        }
        ask.extend(b"\r\n");
        Gate::to(
            Way {
                host,
                port,
                outer,
                ask: Some(ask),
            },
            data_dir,
        )
    }

    fn to(way: Way, data_dir: &Path) -> Net<Gate> {
        let dir = data_dir.join(format!("{DIR}{}", util::unique()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let trouble = Last::default();
        let (stop, stopped) = oneshot::channel();
        let gate = Gate {
            dir,
            trouble: trouble.clone(),
            _stop: stop,
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let listener = {
            let _in = rt.enter();
            UnixListener::bind(gate.socket())?
        };
        std::thread::Builder::new()
            .name("gate".into())
            .spawn(move || {
                rt.block_on(async {
                    tokio::select! {
                        _ = stopped => {}
                        _ = serve(listener, Arc::new(way), trouble) => {}
                    }
                });
                // a name being looked up must not hold this up
                rt.shutdown_background();
            })?;
        Ok(gate)
    }

    pub fn socket(&self) -> PathBuf {
        self.dir.join("s")
    }

    /// Why the last connection did not even get as far as the server's key.
    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

async fn serve(l: UnixListener, way: Arc<Way>, trouble: Last) {
    loop {
        let Ok((inner, _)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let (way, trouble) = (way.clone(), trouble.clone());
        tokio::spawn(async move {
            // the inner connection reports what it noticed of a failure in the middle of it
            let _ = pass(inner, &way, &trouble).await;
        });
    }
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<S: AsyncRead + AsyncWrite + Unpin + Send> Stream for S {}

async fn pass(mut inner: UnixStream, way: &Way, trouble: &Last) -> io::Result<()> {
    let ready = tokio::time::timeout(ALL, way.open())
        .await
        .unwrap_or_else(|_| Err(Trouble::Net(late())));
    match ready {
        // from here on: whoever is at the other end is asked for the server's key
        Ok(mut outer) => {
            tokio::io::copy_bidirectional(&mut inner, &mut outer).await?;
        }
        Err(e) => {
            // noted before `inner` is closed, so whoever waits there finds it
            *trouble.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
        }
    }
    Ok(())
}

fn late() -> NetError {
    NetError::Offline("The server did not answer in time.".into())
}

impl Way {
    async fn open(&self) -> Result<Box<dyn Stream>, Trouble> {
        let connected = async {
            let tcp = self.reach().await?;
            tcp.set_nodelay(true)?;
            Ok(match &self.outer {
                Some(o) => Box::new(o.tls.connect(o.name.clone(), tcp).await?) as Box<dyn Stream>,
                None => Box::new(tcp),
            })
        };
        let mut s = connected
            .await
            .map_err(|e| Trouble::Net(self.explain(&e)))?;
        if let Some(ask) = &self.ask {
            let status = switch(&mut s, ask)
                .await
                .map_err(|e| Trouble::Net(self.explain(&e)))?;
            if status != 101 {
                return Err(Trouble::Answer(status));
            }
        }
        Ok(s)
    }

    /// One address after the other: with a broken IPv6 the first ones may never answer.
    async fn reach(&self) -> io::Result<TcpStream> {
        let mut last = io::Error::other("the name has no address");
        for a in tokio::net::lookup_host((self.host.as_str(), self.port)).await? {
            match tokio::time::timeout(ONE, TcpStream::connect(a)).await {
                Ok(Ok(s)) => return Ok(s),
                Ok(Err(e)) => last = e,
                Err(_) => last = io::ErrorKind::TimedOut.into(),
            }
        }
        Err(last)
    }

    fn explain(&self, e: &io::Error) -> NetError {
        let host = &self.host;
        let refused = self.outer.as_ref().and_then(|o| o.refused.as_ref());
        if let Some(fp) = refused.and_then(|r| r.lock().unwrap_or_else(|e| e.into_inner()).take()) {
            return NetError::Certificate(fp);
        }
        match e.get_ref().and_then(|e| e.downcast_ref::<Error>()) {
            Some(Error::InvalidCertificate(why)) => NetError::Gate(format!(
                "The certificate of {host} is not right ({why:?}). Nothing was sent. Either the reverse proxy is not set up correctly, or someone is in between."
            )),
            Some(
                Error::PeerIncompatible(_)
                | Error::AlertReceived(
                    AlertDescription::HandshakeFailure | AlertDescription::ProtocolVersion,
                ),
            ) if self.ask.is_none() => NetError::Gate(format!(
                "The reverse proxy at {host} does not offer TLS 1.3 with post-quantum key exchange (X25519MLKEM768) for this name. Nothing was sent."
            )),
            _ if e.kind() == io::ErrorKind::TimedOut => late(),
            _ => NetError::Offline(format!("No connection to the server ({e}).")),
        }
    }
}

/// Send the request and read the head of the answer: its status. With 101 the connection is free for what was
/// asked for. The server then waits for the phone to begin, so nothing of that is read here.
async fn switch(s: &mut Box<dyn Stream>, ask: &[u8]) -> io::Result<u16> {
    s.write_all(ask).await?;
    s.flush().await?;
    let mut head = vec![];
    let bad = || io::Error::other("the answer is not HTTP");
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > MAX_ANSWER {
            return Err(bad());
        }
        head.push(s.read_u8().await?);
    }
    let line = head.split(|b| *b == b'\r').next().unwrap_or_default();
    let line = std::str::from_utf8(line).map_err(|_| bad())?;
    let mut words = line.split(' ');
    match (words.next(), words.next().map(str::parse)) {
        (Some(v), Some(Ok(status))) if v.starts_with("HTTP/1.") => Ok(status),
        _ => Err(bad()),
    }
}
