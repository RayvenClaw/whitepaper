//! The way to the port for paired phones leads through a reverse proxy with a certificate of its own.
//!
//! The phone first makes a TLS connection to the proxy and checks that certificate. Only through it
//! does it speak to the server, in a second TLS connection inside the first (`door`), which the proxy
//! passes on without being able to read it. Both must be right; neither end can vouch for the other.
//!
//! The HTTP client makes the inner connection over a socket file in the app's private directory; this
//! puts the outer one around it.
use crate::{
    api::{Net, NetError},
    tls, util,
};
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
    net::{TcpStream, UnixListener, UnixStream},
    sync::oneshot,
};

/// For one address of the proxy, and for all of it until the certificate was checked.
const ONE: Duration = Duration::from_secs(5);
pub const ALL: Duration = Duration::from_secs(15);
/// What the directories of the socket files are called; leftovers are swept at the start.
pub const DIR: &str = "gate-";

type Trouble = Arc<Mutex<Option<NetError>>>;

/// Open until dropped.
pub struct Gate {
    dir: PathBuf,
    trouble: Trouble,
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
    name: ServerName<'static>,
    tls: tokio_rustls::TlsConnector,
}

/// TLS 1.3 with a key exchange that also a quantum computer could not undo later, or none at all.
fn config(roots: Arc<RootCertStore>) -> anyhow::Result<ClientConfig> {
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

impl Gate {
    /// `address` as in `Door`. Nothing is connected yet.
    pub fn open(address: &str, data_dir: &Path) -> Net<Gate> {
        Gate::trusting(address, data_dir, tls::system_roots(data_dir))
    }

    pub fn trusting(address: &str, data_dir: &Path, roots: Arc<RootCertStore>) -> Net<Gate> {
        let bad = || NetError::Local("The address of the phone port is not valid.".into());
        let u = reqwest::Url::parse(address).map_err(|_| bad())?;
        let host = u
            .host_str()
            .ok_or_else(bad)?
            .trim_matches(['[', ']'])
            .to_string();
        let way = Way {
            port: u.port_or_known_default().ok_or_else(bad)?,
            name: ServerName::try_from(host.clone()).map_err(|_| bad())?,
            host,
            tls: Arc::new(config(roots)?).into(),
        };
        let dir = data_dir.join(format!("{DIR}{}", util::unique()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let trouble = Trouble::default();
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

    /// Why the last connection did not even get past the proxy.
    pub fn trouble(&self) -> Option<NetError> {
        self.trouble
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

async fn serve(l: UnixListener, way: Arc<Way>, trouble: Trouble) {
    loop {
        let Ok((inner, _)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let (way, trouble) = (way.clone(), trouble.clone());
        tokio::spawn(async move {
            if let Err(e) = pass(inner, &way, &trouble).await {
                // the inner connection reports what it noticed of it
                let _ = e;
            }
        });
    }
}

async fn pass(mut inner: UnixStream, way: &Way, trouble: &Trouble) -> io::Result<()> {
    let connected = tokio::time::timeout(ALL, async {
        let tcp = way.reach().await?;
        tcp.set_nodelay(true)?;
        way.tls.connect(way.name.clone(), tcp).await
    })
    .await
    .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
    match connected {
        // from here on: the certificate was right
        Ok(mut outer) => {
            tokio::io::copy_bidirectional(&mut inner, &mut outer).await?;
        }
        Err(e) => {
            // noted before `inner` is closed, so whoever waits there finds it
            *trouble.lock().unwrap_or_else(|e| e.into_inner()) = Some(way.explain(&e));
        }
    }
    Ok(())
}

impl Way {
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
        match e.get_ref().and_then(|e| e.downcast_ref::<Error>()) {
            Some(Error::InvalidCertificate(why)) => NetError::Gate(format!(
                "The certificate of {host} is not right ({why:?}). Nothing was sent. Either the reverse proxy is not set up correctly, or someone is in between."
            )),
            Some(
                Error::PeerIncompatible(_)
                | Error::AlertReceived(
                    AlertDescription::HandshakeFailure | AlertDescription::ProtocolVersion,
                ),
            ) => NetError::Gate(format!(
                "The reverse proxy at {host} does not offer TLS 1.3 with post-quantum key exchange (X25519MLKEM768) for this name. Nothing was sent."
            )),
            _ if e.kind() == io::ErrorKind::TimedOut => {
                NetError::Offline("The server did not answer in time.".into())
            }
            _ => NetError::Offline(format!("No connection to the server ({e}).")),
        }
    }
}
