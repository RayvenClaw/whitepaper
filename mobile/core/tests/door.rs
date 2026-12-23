//! The port for paired phones: both keys must be the right ones, or nothing is said.
mod key;

use key::Key;
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, Error, ServerConfig,
    ServerConnection, SignatureScheme, StreamOwned,
    client::danger::HandshakeSignatureValid,
    crypto::{aws_lc_rs, verify_tls13_signature_with_raw_key},
    pki_types::{CertificateDer, PrivateKeyDer, SubjectPublicKeyInfoDer, UnixTime},
    server::{
        AlwaysResolvesServerRawPublicKeys,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    sign::CertifiedKey,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use whitepaper_mobile_core::{
    Engine,
    api::{Client, NetError},
    door::{Door, PhoneKey, fingerprint},
    sync::{Connection, Outcome},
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

fn door(server: &Key, phone: &str) -> ServerConfig {
    ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_client_cert_verifier(Arc::new(Only(phone.into())))
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(
            CertifiedKey::new(
                vec![CertificateDer::from(server.public().unwrap())],
                server.rustls(),
            ),
        ))))
}

#[test]
fn both_keys_must_be_right() {
    let (server, phone) = (Key::new(), Key::new());
    let fp = |k: &Key| fingerprint(&k.public().unwrap());
    let (address, asked) = serve(door(&server, &fp(&phone)));
    let ask = |address: &str, key: String, phone: &Arc<Key>| {
        let d = Door {
            address: address.into(),
            key,
        };
        Client::paired(&d, "tok".into(), phone.clone())
            .unwrap()
            .get("/api/tasks/", &[])
    };
    assert!(ask(&address, fp(&server), &phone).is_ok());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // someone else answers at the address
    assert_eq!(
        ask(&address, fp(&Key::new()), &phone),
        Err(NetError::WrongServer)
    );
    // removed on the server
    let r = ask(&address, fp(&server), &Key::new());
    assert!(matches!(r, Err(NetError::SignIn(_))), "{r:?}");
    // a certificate, however good, is not that key
    let c = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let web = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![c.cert.der().clone()],
            PrivateKeyDer::try_from(c.signing_key.serialize_der()).unwrap(),
        )
        .unwrap();
    let (web, web_asked) = serve(web);
    assert!(ask(&web, fingerprint(c.cert.der()), &phone).is_err());
    assert_eq!(
        (
            asked.load(Ordering::SeqCst),
            web_asked.load(Ordering::SeqCst)
        ),
        (1, 0),
        "nothing was sent to a stranger"
    );
    // unencrypted never, whatever the store says
    assert!(ask("http://localhost:1", fp(&server), &phone).is_err());
}

/// Needs a server with PAPERLESS_MTLS_PORT and PAPERLESS_MTLS_ADDRESS=localhost:<that port>.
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
    e.sign_in(&url, "admin", &password, None, None).unwrap();
    let mut s = e.store().unwrap();
    let (token, address) = (s.get("token").unwrap(), s.get("door").unwrap());
    assert_eq!(s.get("server").as_deref(), Some(url.as_str()));

    // everything the app does, through that port
    let up = s
        .enqueue(
            &mut format!("Paired {}", util::unique()).as_bytes(),
            "Notiz.txt",
            "text/plain",
            None,
            &[],
        )
        .unwrap();
    let sync = || e.sync(Connection { free: true }).unwrap();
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

    // the token is worth nothing at the other port or with another key
    let c = Client::new(&url, Some(token.clone()), None, &dir).unwrap();
    assert!(matches!(
        c.get("/api/tasks/", &[]),
        Err(NetError::SignIn(_))
    ));
    let there = Door {
        address,
        key: s.get("door_key").unwrap(),
    };
    let c = Client::paired(&there, token, Key::new()).unwrap();
    let r = c.get("/api/tasks/", &[]);
    assert!(
        matches!(r, Err(NetError::SignIn(_) | NetError::Offline(_))),
        "{r:?}"
    );

    s.delete_doc(id).unwrap();
    assert_eq!(sync(), Outcome::Done);
    e.sign_out().unwrap();
    assert_eq!(e.store().unwrap().get("door"), None);
    let _ = std::fs::remove_dir_all(&dir);
}
