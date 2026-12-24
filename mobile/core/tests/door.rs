//! Mutual TLS, on the ordinary address and on a port for paired phones: both keys must be the right ones, or
//! nothing is said.
mod key;

use ::aws_lc_rs as aws_lc_rs_direct;
use key::Key;
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, Error, RootCertStore, ServerConfig,
    ServerConnection, SignatureScheme, StreamOwned,
    client::danger::HandshakeSignatureValid,
    crypto::{CryptoProvider, SupportedKxGroup, aws_lc_rs, verify_tls13_signature_with_raw_key},
    pki_types::{CertificateDer, PrivateKeyDer, SubjectPublicKeyInfoDer, UnixTime},
    server::{
        AlwaysResolvesServerRawPublicKeys,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    sign::CertifiedKey,
};
use serde_json::Value;
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use whitepaper_mobile_core::{
    Engine,
    api::{Client, Knock, NetError},
    door::{PhoneKey, fingerprint},
    gate::Gate,
    sync::{Connection, Outcome, Trust},
    util,
};

#[derive(Debug)]
struct Only(String);
impl ClientCertVerifier for Only {
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        key: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        if fingerprint(key) == self.0 {
            Ok(ClientCertVerified::assertion())
        } else {
            Err(CertificateError::ApplicationVerificationFailure.into())
        }
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        unreachable!()
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature_with_raw_key(
            m,
            &SubjectPublicKeyInfoDer::from(c.as_ref()),
            d,
            &aws_lc_rs::default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ECDSA_NISTP256_SHA256]
    }
}

/// Answers every request with an empty list; counts them.
fn serve(cfg: ServerConfig) -> (String, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://localhost:{}", l.local_addr().unwrap().port());
    let (cfg, asked) = (Arc::new(cfg), Arc::new(AtomicUsize::new(0)));
    let n = asked.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut s = StreamOwned::new(ServerConnection::new(cfg.clone()).unwrap(), s);
            let mut b = [0u8; 4096];
            if s.read(&mut b).is_ok_and(|n| n > 0) {
                n.fetch_add(1, Ordering::SeqCst);
                let _ = s.write_all(b"HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]");
                s.conn.send_close_notify();
                let _ = s.flush();
            } else {
                // let the alert arrive before the connection is reset
                let _ = s.conn.write_tls(&mut s.sock);
                let _ = s.sock.shutdown(std::net::Shutdown::Write);
                let _ = s.sock.read_to_end(&mut vec![]);
            }
        }
    });
    (url, asked)
}

/// The server's key.
struct Mine(Arc<dyn rustls::sign::SigningKey>);
impl Mine {
    fn new(alg: &'static aws_lc_rs_direct::signature::PqdsaSigningAlgorithm) -> Mine {
        let k = aws_lc_rs_direct::signature::PqdsaKeyPair::generate(alg).unwrap();
        let der = k.to_pkcs8v1().unwrap().as_ref().to_vec();
        Mine(aws_lc_rs::sign::any_supported_type(&PrivateKeyDer::Pkcs8(der.into())).unwrap())
    }
    fn public(&self) -> Vec<u8> {
        self.0.public_key().unwrap().as_ref().to_vec()
    }
    fn fp(&self) -> String {
        fingerprint(&self.public())
    }
}

fn provider(kx: &'static dyn SupportedKxGroup) -> Arc<CryptoProvider> {
    Arc::new(CryptoProvider {
        kx_groups: vec![kx],
        ..aws_lc_rs::default_provider()
    })
}

fn door(server: &Mine, phone: &str) -> ServerConfig {
    ServerConfig::builder_with_provider(provider(aws_lc_rs::kx_group::SECP384R1MLKEM1024))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_client_cert_verifier(Arc::new(Only(phone.into())))
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(
            CertifiedKey::new(
                vec![CertificateDer::from(server.public())],
                server.0.clone(),
            ),
        ))))
}

/// An authority, and the reverse proxies it gives certificates to.
struct Authority {
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
    roots: Arc<RootCertStore>,
}
impl Authority {
    fn new() -> Authority {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(vec![]).unwrap();
        p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let cert = p.self_signed(&key).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(cert.der().clone()).unwrap();
        Authority {
            issuer: rcgen::Issuer::new(p, key),
            roots: Arc::new(roots),
        }
    }
    /// Ends TLS and passes what is inside on to `to`; everything it saw of it is in the list.
    fn proxy(
        &self,
        name: &str,
        kx: &'static dyn SupportedKxGroup,
        to: &str,
    ) -> (String, Arc<Mutex<Vec<u8>>>) {
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::new(vec![name.to_string()])
            .unwrap()
            .signed_by(&key, &self.issuer)
            .unwrap();
        let cfg = ServerConfig::builder_with_provider(provider(kx))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
            )
            .unwrap();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let url = format!("https://localhost:{}", l.local_addr().unwrap().port());
        let (to, seen) = (
            to.trim_start_matches("https://").to_string(),
            Arc::new(Mutex::new(vec![])),
        );
        let log = seen.clone();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let l = tokio::net::TcpListener::from_std(l).unwrap();
                let tls = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
                loop {
                    let (c, _) = l.accept().await.unwrap();
                    let Ok(c) = tls.accept(c).await else { continue };
                    let Ok(s) = tokio::net::TcpStream::connect(&to).await else {
                        continue;
                    };
                    let ((mut cr, mut cw), (mut sr, mut sw)) =
                        (tokio::io::split(c), tokio::io::split(s));
                    let log = log.clone();
                    tokio::spawn(async move {
                        let mut b = [0u8; 4096];
                        while let Ok(n @ 1..) = cr.read(&mut b).await {
                            log.lock().unwrap().extend(&b[..n]);
                            if sw.write_all(&b[..n]).await.is_err() {
                                break;
                            }
                        }
                        let _ = sw.shutdown().await;
                    });
                    tokio::spawn(async move {
                        let _ = tokio::io::copy(&mut sr, &mut cw).await;
                        let _ = cw.shutdown().await;
                    });
                }
            });
        });
        (url, seen)
    }
}

fn ask(address: &str, key: String, phone: &Arc<Key>, ca: &Authority) -> Result<Value, NetError> {
    let gate = Gate::trusting(address, &std::env::temp_dir(), ca.roots.clone())?;
    let token = Some("very-secret-token".into());
    Client::through(gate, address, Some(key), token, phone.clone())?.get("/api/tasks/", &[])
}

/// The server's ordinary address: answers the request to go on with another protocol with `status`, and with 101
/// leads to `inside`. What it was asked is in the list.
fn front(status: u16, inside: &str) -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://localhost:{}", l.local_addr().unwrap().port());
    let (heads, inside) = (
        Arc::new(Mutex::new(vec![])),
        inside.trim_start_matches("https://").to_string(),
    );
    let log = heads.clone();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut head = vec![];
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && c.read_exact(&mut b).is_ok() {
                head.push(b[0]);
            }
            log.lock().unwrap().push(String::from_utf8(head).unwrap());
            let more = if status == 101 {
                ""
            } else {
                "Content-Length: 2\r\n"
            };
            let _ = c.write_all(
                format!("HTTP/1.1 {status} X\r\nUpgrade: whitepaper-mtls\r\n{more}\r\n").as_bytes(),
            );
            if status != 101 {
                let _ = c.write_all(b"{}");
                continue;
            }
            let mut s = std::net::TcpStream::connect(&inside).unwrap();
            let (mut c2, mut s2) = (c.try_clone().unwrap(), s.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut c2, &mut s2);
                let _ = s2.shutdown(std::net::Shutdown::Write);
            });
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut s, &mut c);
                let _ = c.shutdown(std::net::Shutdown::Write);
            });
        }
    });
    (url, heads)
}

#[test]
fn the_ordinary_address_will_do() {
    let (server, phone) = (Mine::new(BEST), Key::new());
    let (inside, asked) = serve(door(&server, &fingerprint(&phone.public().unwrap())));
    let own = [("X-Own".to_string(), "for the gate".to_string())];
    let client = |base: &str, key: Option<String>, token: Option<&str>, pin: Option<String>| {
        let token = token.map(str::to_string);
        let dir = std::env::temp_dir();
        Client::inside(base, key, token, phone.clone(), pin, &own, &dir).unwrap()
    };
    let secret = Some("very-secret-token");
    let (address, heads) = front(101, &inside);
    let base = format!("{address}/paper");

    // who is it? before anything is sent
    let c = client(&base, None, None, None);
    assert_eq!(c.knock(), Ok(Knock::Key(server.fp())));
    assert!(c.with_keys() && c.shown() == Some(server.fp()));
    // the right one: ask
    let c = client(&base, Some(server.fp()), secret, None);
    assert!(c.get("/api/tasks/", &[]).is_ok());
    let n = asked.load(Ordering::SeqCst);
    // another one: nothing
    let c = client(&base, Some(Mine::new(BEST).fp()), secret, None);
    assert_eq!(c.get("/api/tasks/", &[]), Err(NetError::WrongServer));
    assert_eq!(asked.load(Ordering::SeqCst), n);
    for h in heads.lock().unwrap().iter() {
        assert!(
            h.starts_with("GET /paper/api/mtls/ HTTP/1.1\r\nHost: localhost:"),
            "{h}"
        );
        assert!(h.contains("Connection: Upgrade\r\nUpgrade: whitepaper-mtls\r\n"));
        assert!(h.contains("x-own: for the gate\r\n") && !h.contains("very-secret"));
    }

    // with a certificate around it that the phone does not know: only once the user accepted that
    let ca = Authority::new();
    let (tls, _) = ca.proxy(
        "localhost",
        aws_lc_rs::kx_group::X25519,
        &address.replace("http:", "https:"),
    );
    let c = client(&tls, Some(server.fp()), secret, None);
    let Err(NetError::Certificate(fp)) = c.get("/api/tasks/", &[]) else {
        panic!("believed a stranger's certificate")
    };
    let c = client(&tls, Some(server.fp()), secret, Some(fp));
    assert!(c.get("/api/tasks/", &[]).is_ok());

    // a server that does not know this, or something in front of it that keeps it out
    for (status, later) in [
        (404, false),
        (426, false),
        (403, false),
        (502, true),
        (429, true),
    ] {
        let (address, _) = front(status, &inside);
        let c = client(&address, None, None, None);
        assert_eq!(c.knock(), Ok(Knock::No(status)));
        // once signed in, there is no way around it
        let c = client(&address, Some(server.fp()), secret, None);
        let e = c.get("/api/tasks/", &[]).unwrap_err();
        assert_eq!(e.temporary(), later, "{status}: {e:?}");
    }
    let c = client("http://localhost:9", None, None, None);
    assert!(matches!(c.knock(), Err(NetError::Offline(_))));
}

#[test]
fn a_port_for_phones_works_without_a_proxy_if_it_says_so() {
    let (server, phone, ca) = (Mine::new(BEST), Key::new(), Authority::new());
    let (inside, asked) = serve(door(&server, &fingerprint(&phone.public().unwrap())));
    let direct = inside.replace("https://", "mtls://");
    assert!(ask(&direct, server.fp(), &phone, &ca).is_ok());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let r = ask(&direct, Mine::new(BEST).fp(), &phone, &ca);
    assert_eq!(r, Err(NetError::WrongServer));
    let r = ask(&direct, server.fp(), &Key::new(), &ca);
    assert!(matches!(r, Err(NetError::SignIn(_))), "{r:?}");
}

const PQ: &dyn SupportedKxGroup = aws_lc_rs::kx_group::X25519MLKEM768;
const BEST: &aws_lc_rs_direct::signature::PqdsaSigningAlgorithm =
    &aws_lc_rs_direct::signature::ML_DSA_87_SIGNING;

#[test]
fn both_keys_must_be_right() {
    let (server, phone, ca) = (Mine::new(BEST), Key::new(), Authority::new());
    let (inside, asked) = serve(door(&server, &fingerprint(&phone.public().unwrap())));
    let (address, seen) = ca.proxy("localhost", PQ, &inside);
    assert!(ask(&address, server.fp(), &phone, &ca).is_ok());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // what the proxy passed on tells it nothing: not the token, not even which phone it was
    let public = phone.public().unwrap();
    let saw = |what: &[u8]| seen.lock().unwrap().windows(what.len()).any(|w| w == what);
    assert!(!saw(b"very-secret-token") && !saw(b"HTTP") && !saw(&public));
    assert!(seen.lock().unwrap().len() > 1000);

    // the proxy (or whoever took it over) puts another server behind it
    let r = ask(&address, Mine::new(BEST).fp(), &phone, &ca);
    assert_eq!(r, Err(NetError::WrongServer));
    // a server with a weaker key, even if that is the one known
    let weak = Mine::new(&aws_lc_rs_direct::signature::ML_DSA_44_SIGNING);
    let (inside, weak_asked) = serve(door(&weak, &fingerprint(&public)));
    let (weak_address, _) = ca.proxy("localhost", PQ, &inside);
    assert!(ask(&weak_address, weak.fp(), &phone, &ca).is_err());
    // removed on the server
    let r = ask(&address, server.fp(), &Key::new(), &ca);
    assert!(matches!(r, Err(NetError::SignIn(_))), "{r:?}");
    assert_eq!(
        (
            asked.load(Ordering::SeqCst),
            weak_asked.load(Ordering::SeqCst)
        ),
        (1, 0),
        "nothing was asked of a stranger"
    );
    // unencrypted never, whatever the store says
    assert!(ask("http://localhost:1", server.fp(), &phone, &ca).is_err());
}

#[test]
fn the_proxy_must_be_right_before_anything_goes_through_it() {
    let (server, phone, ca) = (Mine::new(BEST), Key::new(), Authority::new());
    let (inside, asked) = serve(door(&server, &fingerprint(&phone.public().unwrap())));
    // the right server behind the wrong proxy: of an unknown authority, with another name, too weak
    for (what, (address, seen)) in [
        (
            "authority",
            Authority::new().proxy("localhost", PQ, &inside),
        ),
        ("name", ca.proxy("other.example", PQ, &inside)),
        (
            "key exchange",
            ca.proxy("localhost", aws_lc_rs::kx_group::X25519, &inside),
        ),
    ] {
        let r = ask(&address, server.fp(), &phone, &ca);
        assert!(matches!(r, Err(NetError::Gate(_))), "{what}: {r:?}");
        assert!(seen.lock().unwrap().is_empty(), "{what}");
    }
    // straight to the server, without a proxy
    let r = ask(&inside, server.fp(), &phone, &ca);
    assert!(r.is_err(), "{r:?}");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    // nobody there
    let r = ask("https://localhost:9", server.fp(), &phone, &ca);
    assert!(matches!(r, Err(NetError::Offline(_))), "{r:?}");
}

/// Needs a server with a phone port, straight or behind a proxy whose authority this machine trusts, and in
/// WHITEPAPER_E2E_APPROVE a command that runs `whitepaper phone approve` there.
#[test]
fn pairing_with_a_real_server() {
    let Ok(url) = std::env::var("WHITEPAPER_E2E_MTLS_URL") else {
        eprintln!("skipped: WHITEPAPER_E2E_MTLS_URL is not set");
        return;
    };
    let password = std::env::var("WHITEPAPER_E2E_PASSWORD").unwrap();
    let dir = std::env::temp_dir().join(format!("wp-door-{}", util::unique()));
    let phone = Key::new();
    let mut e = Engine::new(&dir, Box::new(|_| {}));
    e.task_wait = Duration::from_secs(120);
    e.key = Some(phone.clone());
    let mut trust = Trust::default();
    if let Err(NetError::Key(k)) = e.sign_in(&url, "admin", &password, None, &trust) {
        trust.key = Some(k);
    }
    e.sign_in(&url, "admin", &password, None, &trust).unwrap();
    // nothing happens before both sides confirmed
    let sync = || e.sync(Connection { free: true }).unwrap();
    assert_eq!(sync(), Outcome::NoServer);
    let approve = |code: &str| {
        let cmd = std::env::var("WHITEPAPER_E2E_APPROVE").unwrap();
        let o = std::process::Command::new("sh")
            .args(["-c", &format!("{cmd} {code}")])
            .output()
            .unwrap();
        String::from_utf8(o.stdout).unwrap()
    };
    assert_eq!(approve("AAAA-BBBB-CCCC-DDDD-EEEE"), "");
    let said = approve(&e.pairing_code().unwrap());
    let number = said.trim().lines().last().unwrap();
    assert!(!e.finish_pairing("000 00").unwrap());
    assert!(e.finish_pairing(number).unwrap(), "{said}");
    let mut s = e.store().unwrap();
    let (token, address) = (s.get("token").unwrap(), s.get("door").unwrap());
    assert_eq!(s.get("server").as_deref(), Some(url.as_str()));

    everything(&e, &mut s);

    // What the public port does not serve is still possible from the phone, at the server's own address: with the
    // same key and token, and never by way of the public port.
    for path in [
        "/api/users/",
        "/api/config/1/",
        "/api/backup/",
        "/api/profile/",
    ] {
        let out = e.ask(|c| c.get(path, &[]));
        assert!(
            matches!(out, Err(NetError::Refused(404, _))),
            "{path}: {out:?}"
        );
        assert!(e.ask_home(|c| c.get(path, &[])).is_ok(), "{path}");
    }
    let tag = serde_json::json!({"name": format!("home {}", util::unique())});
    let tag = e
        .ask_home(|c| c.call("POST", "/api/tags/", Some(&tag)))
        .unwrap()["id"]
        .clone();
    let gone = format!("/api/tags/{tag}/");
    assert!(e.ask(|c| c.call("DELETE", &gone, None)).is_err());
    e.ask_home(|c| c.call("DELETE", &gone, None)).unwrap();
    // away from home: said so, and everything else goes on
    s.set("server", "http://localhost:9").unwrap();
    let r = e.ask_home(|c| c.get("/api/users/", &[]));
    assert!(
        r.unwrap_err()
            .to_string()
            .contains("at home or over the VPN")
    );
    assert_eq!(sync(), Outcome::Done);
    s.set("server", &url).unwrap();

    // the token is worth nothing at the other port or with another key
    let c = Client::new(&url, Some(token.clone()), None, &dir).unwrap();
    assert!(matches!(
        c.get("/api/tasks/", &[]),
        Err(NetError::SignIn(_))
    ));
    let server = s.get("door_key").unwrap();
    let c = Client::paired(&address, server, token, Key::new(), &dir).unwrap();
    let r = c.get("/api/tasks/", &[]);
    assert!(
        matches!(r, Err(NetError::SignIn(_) | NetError::Offline(_))),
        "{r:?}"
    );
    e.sign_out().unwrap();
    assert_eq!(e.store().unwrap().get("door"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Needs a server without a phone port at WHITEPAPER_E2E_URL, straight or behind any reverse proxy.
#[test]
fn keys_with_a_real_server_and_nothing_to_set_up() {
    let Ok(url) = std::env::var("WHITEPAPER_E2E_URL") else {
        eprintln!("skipped: WHITEPAPER_E2E_URL is not set");
        return;
    };
    let password = std::env::var("WHITEPAPER_E2E_PASSWORD").unwrap();
    let dir = std::env::temp_dir().join(format!("wp-inside-{}", util::unique()));
    let mut e = Engine::new(&dir, Box::new(|_| {}));
    e.task_wait = Duration::from_secs(120);
    e.key = Some(Key::new());
    let mut trust = Trust::default();
    let sign_in = |t: &Trust, pw: &str| e.sign_in(&url, "admin", pw, None, t);
    if let Err(NetError::Certificate(fp)) = sign_in(&trust, &password) {
        trust.certificate = Some(fp);
    }
    let pin = trust.certificate.clone();
    if url.starts_with("http://") {
        // nothing vouches for the server's key: the user has to, before the password is sent
        let Err(NetError::Key(k)) = sign_in(&trust, &password) else {
            panic!("signed in without a question")
        };
        trust.key = Some("00".repeat(32));
        assert_eq!(sign_in(&trust, &password), Err(NetError::Key(k.clone())));
        trust.key = Some(k);
    }
    assert!(matches!(sign_in(&trust, "wrong"), Err(NetError::SignIn(_))));
    sign_in(&trust, &password).unwrap();
    let mut s = e.store().unwrap();
    assert_eq!((s.get("door"), s.get("door_note")), (None, None));
    assert_eq!(e.pairing_code(), None);
    everything(&e, &mut s);
    // more than the port for phones allows: this is the ordinary one
    let tag = e
        .create("tags", &format!("gone {}", util::unique()))
        .unwrap();
    e.connect()
        .unwrap()
        .delete(&format!("/api/tags/{tag}/"))
        .unwrap();

    // the token is worth nothing without the key
    let (token, server) = (s.get("token").unwrap(), s.get("door_key").unwrap());
    let c = Client::new(&url, Some(token.clone()), pin.clone(), &dir).unwrap();
    let r = c.get("/api/tasks/", &[]);
    assert!(matches!(r, Err(NetError::SignIn(_))), "{r:?}");
    let other = Key::new();
    let c = Client::inside(&url, Some(server), Some(token), other, pin, &[], &dir).unwrap();
    let r = c.get("/api/tasks/", &[]);
    assert!(matches!(r, Err(NetError::SignIn(_))), "{r:?}");
    // signing in again needs no question: the phone knows the server's key
    trust.key = None;
    sign_in(&trust, &password).unwrap();
    let sync = || e.sync(Connection { free: true }).unwrap();
    assert_eq!(sync(), Outcome::Done);
    // somebody else answers there now
    s.set("door_key", &"00".repeat(32)).unwrap();
    assert_eq!(sync(), Outcome::Failed(NetError::WrongServer));
    e.sign_out().unwrap();
    assert_eq!(e.store().unwrap().get("door_key"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the app does all day.
fn everything(e: &Engine, s: &mut whitepaper_mobile_core::Store) {
    let sync = || e.sync(Connection { free: true }).unwrap();
    let up = s
        .enqueue(
            &mut format!("Paired {}", util::unique()).as_bytes(),
            "Notiz.txt",
            "text/plain",
            None,
            &[],
        )
        .unwrap();
    assert_eq!(sync(), Outcome::Done);
    let u = s.upload(up).unwrap().unwrap();
    assert_eq!(u.state, "done", "{:?}", u.message);
    let id = u.doc.unwrap();
    assert!(s.file(id, "view").is_some() && s.file(id, "thumb").is_some());
    let tag = e.create("tags", &format!("t{}", util::unique())).unwrap();
    s.edit_fields(
        id,
        serde_json::json!({"title": "Renamed"})
            .as_object()
            .unwrap()
            .clone(),
    )
    .unwrap();
    s.edit_tags(id, &[tag]).unwrap();
    s.add_note(id, "a note").unwrap();
    assert_eq!(sync(), Outcome::Done);
    let d = s.detail(id).unwrap().unwrap();
    assert_eq!((d.doc.title.as_str(), &d.doc.tags), ("Renamed", &vec![tag]));
    assert_eq!(d.notes.len(), 1);
    assert!(s.notices().unwrap().is_empty());
    s.delete_doc(id).unwrap();
    assert_eq!(sync(), Outcome::Done);
}
