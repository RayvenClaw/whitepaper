//! Certificates: refused with their fingerprint, accepted once pinned, refused again when changed.
use rustls::{ServerConfig, ServerConnection, StreamOwned, pki_types::PrivateKeyDer};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::Arc,
};
use whitepaper_mobile_core::api::{Client, NetError};

fn serve(names: &[&str]) -> (String, String) {
    use sha2::Digest;
    let c =
        rcgen::generate_simple_self_signed(names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
            .unwrap();
    let der = c.cert.der().clone();
    let fp = data_encoding::HEXLOWER.encode(&sha2::Sha256::digest(&der));
    let key = PrivateKeyDer::try_from(c.signing_key.serialize_der()).unwrap();
    let cfg = Arc::new(
        ServerConfig::builder_with_provider(
            Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        )
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![der], key)
        .unwrap(),
    );
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://localhost:{}", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut s = StreamOwned::new(ServerConnection::new(cfg.clone()).unwrap(), s);
            let mut b = [0u8; 4096];
            if s.read(&mut b).is_ok() {
                let _ = s.write_all(b"HTTP/1.1 401 X\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
                s.conn.send_close_notify();
                let _ = s.flush();
            }
        }
    });
    (url, fp)
}

#[test]
fn only_the_confirmed_certificate() {
    let dir = std::env::temp_dir();
    let (url, fp) = serve(&["localhost"]);
    let connect = |url: &str, pin: Option<&str>| {
        Client::new(url, None, pin.map(str::to_string), &dir)
            .unwrap()
            .locate()
    };
    assert_eq!(connect(&url, None), Err(NetError::Certificate(fp.clone())));
    assert_eq!(connect(&url, Some(&fp)), Ok(()));
    // the name in the certificate does not matter once it is confirmed: home servers are reached by address
    let (other, other_fp) = serve(&["somewhere.else"]);
    assert_eq!(
        connect(&other, Some(&fp)),
        Err(NetError::Certificate(other_fp.clone()))
    );
    assert_eq!(connect(&other, Some(&other_fp)), Ok(()));
}
