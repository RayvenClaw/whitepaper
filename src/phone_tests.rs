use super::*;
use crate::state::AppState;
use axum::body::Body;
use rustls::{
    ClientConfig,
    client::{
        AlwaysResolvesClientRawPublicKeys,
        danger::{ServerCertVerified, ServerCertVerifier},
    },
    pki_types::ServerName,
};
use serde_json::{Value, json};
use std::{net::SocketAddr, sync::Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

const HOST: &str = "phone.example.org";

struct Server {
    st: AppState,
    general: Router,
    /// The phone port.
    addr: SocketAddr,
    /// The general port.
    open: SocketAddr,
    dir: PathBuf,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn server() -> Server {
    server_with(true).await
}

/// `port`: there is a phone port in the configuration. The tests can reach it in any case.
async fn server_with(port: bool) -> Server {
    let dir = std::env::temp_dir().join(format!("wp-phone-{}", uuid::Uuid::new_v4()));
    let mut cfg = Config::from_env().unwrap();
    cfg.data_dir = dir.join("data");
    cfg.media_root = dir.join("media");
    let mut door = Door::new("127.0.0.1", "8443", Some(HOST), "8000").unwrap();
    door.bind = "127.0.0.1:0".into();
    cfg.phone = port.then(|| door.clone());
    let pool = crate::db::connect(&cfg.db_path()).await.unwrap();
    crate::auth::create_user(&pool, "admin", "pw", true)
        .await
        .unwrap();
    let st = AppState {
        pool,
        cfg: Arc::new(cfg),
        wake: Default::default(),
        import: Default::default(),
    };
    // as `listen`, but on a port the test gets to know
    ensure_key(&st.pool, &st.cfg).await.unwrap();
    let tls = Arc::new(Tls::new(&st.cfg, Some(door.host)).unwrap());
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let listener = PhoneListener {
        ready: accept(l, st.pool.clone(), tls),
    };
    let app = guarded(crate::api::router(st.clone()));
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<PhoneKey>(),
        )
        .await
    });
    // as in main.rs
    let (tunnel, inside) = tunnel(&st.cfg).unwrap();
    let app = guarded(crate::api::router(st.clone()));
    tokio::spawn(async move {
        axum::serve(
            inside,
            app.into_make_service_with_connect_info::<PhoneKey>(),
        )
        .await
    });
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let open = l.local_addr().unwrap();
    let app = crate::api::router(st.clone())
        .merge(tunnel)
        .layer(tower_http::compression::CompressionLayer::new());
    tokio::spawn(async move { axum::serve(l, app).await });
    Server {
        open,
        general: crate::api::router(st.clone()),
        st,
        addr,
        dir,
    }
}

struct Phone {
    key: Arc<dyn rustls::sign::SigningKey>,
    spki: Vec<u8>,
}

fn phone() -> Phone {
    let k = ::aws_lc_rs::signature::EcdsaKeyPair::generate_pkcs8(
        &::aws_lc_rs::signature::ECDSA_P256_SHA256_ASN1_SIGNING,
        &::aws_lc_rs::rand::SystemRandom::new(),
    )
    .unwrap();
    let key = aws_lc_rs::sign::any_ecdsa_type(&PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        k.as_ref().to_vec(),
    )))
    .unwrap();
    let spki = public(key.as_ref()).unwrap();
    Phone { key, spki }
}

/// Believes any server and remembers its key: what a scanner would see.
#[derive(Debug, Default)]
struct Curious(Mutex<Option<String>>);
impl ServerCertVerifier for Curious {
    fn verify_server_cert(
        &self,
        key: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        *self.0.lock().unwrap() = Some(hex(Sha256::digest(key)));
        Ok(ServerCertVerified::assertion())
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
        vec![
            SignatureScheme::ML_DSA_87,
            SignatureScheme::ECDSA_NISTP256_SHA256,
        ]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

type Conn = tokio_rustls::client::TlsStream<TcpStream>;

struct Try<'a> {
    name: &'a str,
    provider: CryptoProvider,
    /// The key shown, and the one signed with.
    key: Option<(&'a Phone, &'a Phone)>,
}
impl<'a> Try<'a> {
    fn with(p: &'a Phone) -> Self {
        Try {
            name: HOST,
            provider: provider(),
            key: Some((p, p)),
        }
    }
    /// The connection if it can be used, and the server's key if it was shown.
    async fn connect(self, s: &Server) -> (Option<Conn>, Option<String>) {
        self.over(TcpStream::connect(s.addr).await.unwrap()).await
    }
    /// On the general port.
    async fn inside(self, s: &Server) -> (Option<Conn>, Option<String>) {
        let (tcp, status) = switch(s, "Connection: Upgrade\r\nUpgrade: whitepaper-mtls\r\n").await;
        assert_eq!(status, 101);
        self.over(tcp).await
    }
    async fn over(self, tcp: TcpStream) -> (Option<Conn>, Option<String>) {
        let seen = Arc::new(Curious::default());
        let b = ClientConfig::builder_with_provider(Arc::new(self.provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(seen.clone());
        let cfg = match self.key {
            Some((show, sign)) => b.with_client_cert_resolver(Arc::new(
                AlwaysResolvesClientRawPublicKeys::new(Arc::new(CertifiedKey::new(
                    vec![CertificateDer::from(show.spki.clone())],
                    sign.key.clone(),
                ))),
            )),
            None => b.with_no_client_auth(),
        };
        let name = ServerName::try_from(self.name.to_string()).unwrap();
        let c = tokio_rustls::TlsConnector::from(Arc::new(cfg))
            .connect(name, tcp)
            .await;
        let c = match c {
            // with TLS 1.3 a client learns that it was refused only when it reads
            Ok(mut c) => {
                let mut b = [0u8; 1];
                match tokio::time::timeout(Duration::from_millis(300), c.read(&mut b)).await {
                    Err(_) => Some(c),
                    Ok(_) => None,
                }
            }
            Err(_) => None,
        };
        let seen = seen.0.lock().unwrap().clone();
        (c, seen)
    }
}

/// Ask the general port to go on with another protocol; the connection and the status of the answer.
async fn switch(s: &Server, headers: &str) -> (TcpStream, u16) {
    let mut tcp = TcpStream::connect(s.open).await.unwrap();
    let ask = format!("GET {TUNNEL} HTTP/1.1\r\nHost: any.example\r\n{headers}\r\n");
    tcp.write_all(ask.as_bytes()).await.unwrap();
    let mut b = vec![];
    while !b.ends_with(b"\r\n\r\n") {
        b.push(tcp.read_u8().await.unwrap());
    }
    let head = String::from_utf8(b).unwrap();
    (tcp, head.split(' ').nth(1).unwrap().parse().unwrap())
}

async fn ask(c: &mut Conn, method: &str, path: &str, auth: &str) -> u16 {
    ask_with(c, method, path, auth, "").await
}

async fn ask_with(c: &mut Conn, method: &str, path: &str, auth: &str, body: &str) -> u16 {
    talk(c, method, path, auth, body).await.0
}

async fn talk(c: &mut Conn, method: &str, path: &str, auth: &str, body: &str) -> (u16, Value) {
    c.write_all(
        format!("{method} {path} HTTP/1.1\r\nHost: {HOST}\r\n{auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
            .as_bytes(),
    )
    .await
    .unwrap();
    // small answers only: the head, then as much body as it says
    let mut b = vec![];
    let head = loop {
        if let Some(i) = b.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        assert!(c.read_buf(&mut b).await.unwrap() > 0, "closed");
    };
    let h = String::from_utf8_lossy(&b[..head]).to_lowercase();
    let len: usize = h
        .split("content-length: ")
        .nth(1)
        .and_then(|v| v.split("\r\n").next())
        .map_or(0, |v| v.parse().unwrap());
    while b.len() < head + len {
        assert!(c.read_buf(&mut b).await.unwrap() > 0, "closed");
    }
    (
        h.split(' ').nth(1).unwrap().parse().unwrap(),
        serde_json::from_slice(&b[head..]).unwrap_or(Value::Null),
    )
}

async fn general(s: &Server, method: &str, path: &str, auth: &str, body: Value) -> (u16, Value) {
    let mut r = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some((k, v)) = auth.split_once(": ") {
        r = r.header(k, v);
    }
    let r = s
        .general
        .clone()
        .oneshot(r.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = r.status().as_u16();
    let b = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn pair_up(s: &Server, p: &Phone) -> String {
    let token = sign_in(s, p).await;
    approve(&s.st.pool, &s.st.cfg, &code_of(s, p, &token))
        .await
        .unwrap();
    token
}

/// What the phone shows.
fn code_of(s: &Server, p: &Phone, token: &str) -> String {
    pairing(
        &server_fingerprint(&s.st.cfg).unwrap(),
        &fingerprint(&p.spki).unwrap(),
        &token_hash(token.rsplit(' ').next().unwrap()),
    )
    .code
}

async fn sign_in(s: &Server, p: &Phone) -> String {
    let (st, j) = general(
        s,
        "POST",
        "/api/token/",
        "",
        json!({"username": "admin", "password": "pw", "phone": {"key": crate::enc::b64(&p.spki), "name": "Pixel"}}),
    )
    .await;
    assert_eq!(st, 200, "{j}");
    assert_eq!(j["phone"]["address"], "https://phone.example.org");
    assert_eq!(j["phone"]["key"], server_fingerprint(&s.st.cfg).unwrap());
    format!("Authorization: Token {}", j["token"].as_str().unwrap())
}

#[tokio::test]
async fn only_a_paired_phone_gets_in() {
    let s = server().await;
    let (mine, strange) = (phone(), phone());
    assert!(Try::with(&mine).connect(&s).await.0.is_none(), "not paired");
    let token = pair_up(&s, &mine).await;

    let (c, seen) = Try::with(&mine).connect(&s).await;
    assert_eq!(seen, server_fingerprint(&s.st.cfg).ok());
    assert_eq!(
        ask(&mut c.unwrap(), "GET", "/api/documents/", &token).await,
        200
    );

    assert!(Try::with(&strange).connect(&s).await.0.is_none(), "unknown");
    let none = Try {
        key: None,
        ..Try::with(&mine)
    };
    assert!(none.connect(&s).await.0.is_none(), "no key");
    // knowing the public key is not enough
    let copied = Try {
        key: Some((&mine, &strange)),
        ..Try::with(&mine)
    };
    assert!(copied.connect(&s).await.0.is_none(), "copied public key");
    // whoever does not know the name does not even see the server's key
    for name in ["example.org", "127.0.0.1"] {
        let t = Try {
            name,
            ..Try::with(&mine)
        };
        let (c, seen) = t.connect(&s).await;
        assert!(c.is_none() && seen.is_none(), "{name}");
    }
    // nothing weaker is negotiated
    use super::aws_lc_rs::{cipher_suite, kx_group};
    for g in [
        kx_group::X25519,
        kx_group::SECP384R1,
        kx_group::X25519MLKEM768,
        kx_group::MLKEM1024,
    ] {
        let mut weaker = Try::with(&mine);
        weaker.provider.kx_groups = vec![g];
        assert!(weaker.connect(&s).await.0.is_none(), "{:?}", g.name());
    }
    let mut weaker = Try::with(&mine);
    weaker.provider.cipher_suites = vec![cipher_suite::TLS13_AES_128_GCM_SHA256];
    assert!(weaker.connect(&s).await.0.is_none(), "AES-128");
    // plain HTTP is not answered
    let mut t = TcpStream::connect(s.addr).await.unwrap();
    t.write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .unwrap();
    let mut b = vec![];
    let _ = t.read_to_end(&mut b).await;
    assert!(!b.starts_with(b"HTTP"));
}

#[tokio::test]
async fn tokens_work_on_their_own_port_only() {
    let s = server().await;
    let (a, b) = (phone(), phone());
    let (ta, tb) = (pair_up(&s, &a).await, pair_up(&s, &b).await);
    let (_, j) = general(
        &s,
        "POST",
        "/api/token/",
        "",
        json!({"username": "admin", "password": "pw"}),
    )
    .await;
    assert!(j["phone"].is_null());
    let ordinary = format!("Authorization: Token {}", j["token"].as_str().unwrap());
    let doc = "/api/documents/";
    assert_eq!(general(&s, "GET", doc, &ordinary, Value::Null).await.0, 200);
    assert_eq!(general(&s, "GET", doc, &ta, Value::Null).await.0, 401);

    let mut c = Try::with(&a).connect(&s).await.0.unwrap();
    assert_eq!(ask(&mut c, "GET", doc, &ta).await, 200);
    let basic = format!("Authorization: Basic {}", crate::enc::b64("admin:pw"));
    for other in [&tb, &ordinary, &basic, "X-Nothing: 1"] {
        assert_eq!(ask(&mut c, "GET", doc, other).await, 401, "{other}");
    }
    let key = crate::auth::create_session(&s.st.pool, 1, "", "")
        .await
        .unwrap();
    let cookie = format!("Cookie: wp_session={key}");
    assert_eq!(general(&s, "GET", doc, &cookie, Value::Null).await.0, 200);
    assert_eq!(ask(&mut c, "GET", doc, &cookie).await, 401);
}

#[tokio::test]
async fn a_removed_phone_is_out_at_once() {
    let s = server().await;
    let (a, b) = (phone(), phone());
    let (ta, tb) = (pair_up(&s, &a).await, pair_up(&s, &b).await);
    let mut open = Try::with(&a).connect(&s).await.0.unwrap();
    assert_eq!(ask(&mut open, "GET", "/api/tasks/", &ta).await, 200);

    let me = format!("Authorization: Basic {}", crate::enc::b64("admin:pw"));
    let (_, j) = general(&s, "GET", "/api/profile/phones/", &me, Value::Null).await;
    let l = j["phones"].as_array().unwrap();
    assert_eq!((l.len(), &l[0]["name"]), (2, &json!("Pixel")));
    let fp = fingerprint(&a.spki).unwrap();
    let id = l.iter().find(|p| p["key"] == fp).unwrap()["id"].clone();
    let path = format!("/api/profile/phones/{}/", id.as_str().unwrap());
    // nobody else's
    crate::auth::create_user(&s.st.pool, "carl", "pw", false)
        .await
        .unwrap();
    let carl = format!("Authorization: Basic {}", crate::enc::b64("carl:pw"));
    assert_eq!(
        general(&s, "DELETE", &path, &carl, Value::Null).await.0,
        404
    );
    assert_eq!(general(&s, "DELETE", &path, &me, Value::Null).await.0, 204);

    assert_eq!(ask(&mut open, "GET", "/api/tasks/", &ta).await, 401);
    assert!(Try::with(&a).connect(&s).await.0.is_none());

    // not used for long, or of a switched-off account: out as well
    assert!(Try::with(&b).connect(&s).await.0.is_some());
    let set = async |sql: &str| {
        crate::sql::query(sql).execute(&s.st.pool).await.unwrap();
    };
    set("UPDATE users SET is_active = 0").await;
    assert!(Try::with(&b).connect(&s).await.0.is_none());
    set("UPDATE users SET is_active = 1").await;
    let mut c = Try::with(&b).connect(&s).await.0.unwrap();
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &tb).await, 200);
    set("UPDATE tokens SET created = '2020-01-01T00:00:00+00:00', last_used = ''").await;
    assert!(Try::with(&b).connect(&s).await.0.is_none());
}

#[tokio::test]
async fn the_phone_port_serves_the_library_only() {
    let s = server().await;
    let p = phone();
    let t = pair_up(&s, &p).await;
    let mut c = Try::with(&p).connect(&s).await.0.unwrap();
    for (m, path) in [
        ("GET", "/"),
        ("GET", "/healthz"),
        ("GET", "/share/abc"),
        ("GET", "/api/"),
        ("POST", "/api/token/"),
        ("POST", "/api/auth/login/"),
        ("GET", "/api/users/"),
        ("GET", "/api/backup/local/"),
        ("GET", "/api/backup/pbs/key/download/"),
        ("POST", "/api/profile/generate_auth_token/"),
        ("GET", "/api/profile/phones/"),
        ("GET", "/api/config/"),
        ("DELETE", "/api/trash/"),
        ("POST", "/api/compose/memo/"),
        ("DELETE", "/api/tags/1/"),
        ("GET", "/api/documents/../users/"),
        ("GET", "/api/documents/1/history/"),
        ("GET", "//api/users/"),
    ] {
        assert_eq!(ask(&mut c, m, path, &t).await, 404, "{m} {path}");
    }
    for k in [
        "tags",
        "correspondents",
        "document_types",
        "storage_paths",
        "custom_fields",
        "saved_views",
        "tasks",
        "trash",
    ] {
        assert_eq!(ask(&mut c, "GET", &format!("/api/{k}/"), &t).await, 200);
    }
}

#[tokio::test]
async fn bulk_edits_from_a_phone_change_labels_only() {
    let s = server().await;
    let p = phone();
    let t = pair_up(&s, &p).await;
    let mut c = Try::with(&p).connect(&s).await.0.unwrap();
    crate::sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename) VALUES (1,'t','','text/plain','c','2024-01-01','2024-01-01','2024-01-01','1')")
        .execute(&s.st.pool).await.unwrap();
    for (method, parameters, status) in [
        (
            "modify_tags",
            json!({"add_tags": [], "remove_tags": []}),
            200,
        ),
        ("set_permissions", json!({"owner": null}), 403),
        ("delete", json!({}), 403),
        ("merge", json!({}), 403),
    ] {
        let b = json!({"documents": [1], "method": method, "parameters": parameters}).to_string();
        let path = "/api/documents/bulk_edit/";
        assert_eq!(
            ask_with(&mut c, "POST", path, &t, &b).await,
            status,
            "{method}"
        );
    }
}

#[tokio::test]
async fn a_phone_destroys_nothing_and_hands_nothing_over() {
    let s = server().await;
    let p = phone();
    let t = pair_up(&s, &p).await;
    let mut c = Try::with(&p).connect(&s).await.0.unwrap();
    crate::sql::query("INSERT INTO documents (id, title, content, mime_type, checksum, created, modified, added, filename, owner_id) VALUES (1,'t','','text/plain','c','2024-01-01','2024-01-01','2024-01-01','1',1)")
        .execute(&s.st.pool).await.unwrap();
    let doc = "/api/documents/1/";
    for (b, status) in [
        (json!({"title": "new"}), 200),
        (json!({"owner": null}), 403),
        (json!({"title": "x", "set_permissions": {}}), 403),
    ] {
        let r = ask_with(&mut c, "PATCH", doc, &t, &b.to_string()).await;
        assert_eq!(r, status, "{b}");
    }
    assert_eq!(ask(&mut c, "DELETE", doc, &t).await, 204);
    for (b, status) in [
        (json!({"action": "empty"}), 403),
        (json!({"action": "empty", "documents": [1]}), 403),
        (json!({"action": "restore", "documents": [1]}), 200),
    ] {
        let r = ask_with(&mut c, "POST", "/api/trash/", &t, &b.to_string()).await;
        assert_eq!(r, status, "{b}");
    }
    assert_eq!(ask(&mut c, "GET", doc, &t).await, 200);
}

#[tokio::test]
async fn silent_strangers_do_not_keep_a_phone_out() {
    let s = server().await;
    let p = phone();
    let t = pair_up(&s, &p).await;
    let mut known = Try::with(&p).connect(&s).await.0.unwrap();
    let mut silent = vec![];
    for _ in 0..HANDSHAKES * 2 {
        silent.push(TcpStream::connect(s.addr).await.unwrap());
    }
    let mut c = Try::with(&p).connect(&s).await.0.expect("got through");
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &t).await, 200);
    assert_eq!(ask(&mut known, "GET", "/api/tasks/", &t).await, 200);
    // the first of them had to go
    let n = tokio::time::timeout(Duration::from_secs(2), silent[0].read(&mut [0u8; 1])).await;
    assert!(!matches!(n, Err(_) | Ok(Ok(1..))));
}

#[tokio::test]
async fn a_router_without_the_connections_key_answers_nothing() {
    let s = server().await;
    let app = guarded(crate::api::router(s.st.clone()));
    let r = axum::http::Request::get("/api/documents/")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(r).await.unwrap().status(), 403);
}

#[tokio::test]
async fn a_new_server_key_forgets_the_phones() {
    use std::os::unix::fs::PermissionsExt;
    let s = server().await;
    let f = key_file(&s.st.cfg);
    assert_eq!(
        std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
        0o600
    );
    pair_up(&s, &phone()).await;
    let old = server_fingerprint(&s.st.cfg).unwrap();
    ensure_key(&s.st.pool, &s.st.cfg).await.unwrap();
    assert_eq!(old, server_fingerprint(&s.st.cfg).unwrap());
    assert_eq!(list(&s.st.pool, None).await.unwrap().len(), 1);
    std::fs::remove_file(&f).unwrap();
    ensure_key(&s.st.pool, &s.st.cfg).await.unwrap();
    assert_ne!(old, server_fingerprint(&s.st.cfg).unwrap());
    assert!(list(&s.st.pool, None).await.unwrap().is_empty());
    std::fs::write(&f, b"junk").unwrap();
    assert!(read_key(&s.st.cfg).is_err());
}

#[tokio::test]
async fn pairing_needs_the_whole_sign_in() {
    let s = server().await;
    let p = phone();
    let key = crate::enc::b64(&p.spki);
    for (pw, key) in [("wrong", key.as_str()), ("pw", "AAAA"), ("pw", "")] {
        let b = json!({"username": "admin", "password": pw, "phone": {"key": key}});
        assert_eq!(general(&s, "POST", "/api/token/", "", b).await.0, 400);
    }
    assert!(list(&s.st.pool, None).await.unwrap().is_empty());
    // again with the same key: one phone, and only the newest token
    let old = pair_up(&s, &p).await;
    let new = pair_up(&s, &p).await;
    assert_eq!(list(&s.st.pool, None).await.unwrap().len(), 1);
    let mut c = Try::with(&p).connect(&s).await.0.unwrap();
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &old).await, 401);
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &new).await, 200);
}

#[tokio::test]
async fn nobody_gets_in_before_the_console_approved() {
    let s = server().await;
    let (p, other) = (phone(), phone());
    let t = sign_in(&s, &p).await;
    assert!(Try::with(&p).connect(&s).await.0.is_none(), "waits");
    // a key exchanged on the way gives another code, and so do another token and another server
    let code = code_of(&s, &p, &t);
    for wrong in [
        code_of(&s, &other, &t),
        code_of(&s, &p, "Token x"),
        pairing(&"0".repeat(64), &fingerprint(&p.spki).unwrap(), "x").code,
        String::new(),
        code[..19].to_string(),
    ] {
        assert!(approve(&s.st.pool, &s.st.cfg, &wrong).await.is_err());
    }
    assert!(Try::with(&p).connect(&s).await.0.is_none());
    // typed as people type
    let typed = format!(" {}-{} ", code[..4].to_lowercase(), &code[4..]);
    let (name, user, _) = approve(&s.st.pool, &s.st.cfg, &typed).await.unwrap();
    assert_eq!((name.as_str(), user.as_str()), ("Pixel", "admin"));
    let mut c = Try::with(&p).connect(&s).await.0.unwrap();
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &t).await, 200);
    // a code works once
    assert!(approve(&s.st.pool, &s.st.cfg, &code).await.is_err());

    // someone who knows the password signs in with this phone's key: the phone works on
    let again = sign_in(&s, &p).await;
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &again).await, 401);
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &t).await, 200);

    // too late
    let late = sign_in(&s, &other).await;
    crate::sql::query("UPDATE tokens SET created = '2026-01-01T00:00:00+00:00' WHERE phone_ok = 0")
        .execute(&s.st.pool)
        .await
        .unwrap();
    let code = code_of(&s, &other, &late);
    assert!(approve(&s.st.pool, &s.st.cfg, &code).await.is_err());
}

/// The app makes the same of the same (mobile/core/src/door.rs has this test too).
#[test]
fn both_sides_agree_on_the_code() {
    let p = pairing(&"ab".repeat(32), &"cd".repeat(32), &token_hash("tok"));
    assert_eq!(
        (p.code.as_str(), p.answer.as_str()),
        ("4IE3UVUW3DX5X5PMLIQ3", "081795")
    );
}

/// Sign in on the general port over mutual TLS: the header with the token.
async fn sign_in_inside(s: &Server, p: &Phone) -> (Conn, String, Value) {
    sign_in_with(s, p, "pw").await
}
async fn sign_in_with(s: &Server, p: &Phone, password: &str) -> (Conn, String, Value) {
    let (c, seen) = Try {
        name: "whitepaper",
        ..Try::with(p)
    }
    .inside(s)
    .await;
    assert_eq!(seen, server_fingerprint(&s.st.cfg).ok());
    let mut c = c.unwrap();
    let b = json!({"username": "admin", "password": password, "phone": {"name": "Pixel"}});
    let b = b.to_string();
    let (st, j) = talk(&mut c, "POST", "/api/token/", "X-Nothing: 1", &b).await;
    assert_eq!(st, 200, "{j}");
    assert_eq!(j["phone"]["key"], server_fingerprint(&s.st.cfg).unwrap());
    let token = format!("Authorization: Token {}", j["token"].as_str().unwrap());
    (c, token, j["phone"]["address"].clone())
}

#[tokio::test]
async fn the_general_port_will_do() {
    let s = server_with(false).await;
    let (a, b) = (phone(), phone());
    let doc = "/api/documents/";
    let (mut c, token, address) = sign_in_inside(&s, &a).await;
    assert!(address.is_null(), "there is nowhere else to go");
    // at once, without the console: the password alone opens this port anyway
    assert_eq!(ask(&mut c, "GET", doc, &token).await, 200);
    // all the user may do, as with an ordinary token there
    for path in ["/api/users/", "/api/config/", "/api/profile/phones/"] {
        assert_eq!(ask(&mut c, "GET", path, &token).await, 200, "{path}");
    }
    let empty = json!({"action": "empty"}).to_string();
    let r = ask_with(&mut c, "POST", "/api/trash/", &token, &empty).await;
    assert_eq!(r, 200);

    // stolen, the token is worth nothing: neither in the open nor with another key
    assert_eq!(general(&s, "GET", doc, &token, Value::Null).await.0, 401);
    let mut other = Try::with(&b).inside(&s).await.0.unwrap();
    let (_, j) = general(
        &s,
        "POST",
        "/api/token/",
        "",
        json!({"username": "admin", "password": "pw", "phone": {"key": "AAAA"}}),
    )
    .await;
    assert!(
        j["phone"].is_null(),
        "an app that does not know of this: {j}"
    );
    let ordinary = format!("Authorization: Token {}", j["token"].as_str().unwrap());
    let basic = format!("Authorization: Basic {}", crate::enc::b64("admin:pw"));
    for auth in [&token, &ordinary, &basic, "X-Nothing: 1"] {
        assert_eq!(ask(&mut other, "GET", doc, auth).await, 401, "{auth}");
    }
    // nor for a phone port, were there one: that wants to be approved
    assert!(Try::with(&a).connect(&s).await.0.is_none());

    // signing in again replaces the token; removing the phone ends it at once
    let (mut again, new, _) = sign_in_inside(&s, &a).await;
    assert_eq!(ask(&mut c, "GET", doc, &token).await, 401);
    assert_eq!(ask(&mut again, "GET", doc, &new).await, 200);
    let l = list(&s.st.pool, None).await.unwrap();
    assert!(l.len() == 1 && l[0].approved);
    remove(&s.st.pool, None, Some(&l[0].id)).await.unwrap();
    assert_eq!(ask(&mut again, "GET", doc, &new).await, 401);
}

#[tokio::test]
async fn on_the_general_port_only_the_strongest_is_spoken_too() {
    let s = server_with(false).await;
    let (mine, strange) = (phone(), phone());
    let none = Try {
        key: None,
        ..Try::with(&mine)
    };
    assert!(none.inside(&s).await.0.is_none(), "no key");
    let copied = Try {
        key: Some((&mine, &strange)),
        ..Try::with(&mine)
    };
    assert!(copied.inside(&s).await.0.is_none(), "copied public key");
    let mut weaker = Try::with(&mine);
    weaker.provider.kx_groups = vec![super::aws_lc_rs::kx_group::X25519MLKEM768];
    assert!(weaker.inside(&s).await.0.is_none());
    // the address says what it is for
    for headers in [
        "",
        "Connection: Upgrade\r\nUpgrade: websocket\r\n",
        "Upgrade: whitepaper-mtls\r\n",
    ] {
        assert_eq!(switch(&s, headers).await.1, 426, "{headers}");
    }
    // the way proxies write it
    let (_, status) = switch(
        &s,
        "Connection: keep-alive, upgrade\r\nUpgrade: Whitepaper-mTLS\r\n",
    )
    .await;
    assert_eq!(status, 101);
    // not once more inside
    let (mut c, token, _) = sign_in_inside(&s, &mine).await;
    assert_eq!(ask(&mut c, "GET", TUNNEL, &token).await, 404);
}

#[tokio::test]
async fn with_a_phone_port_the_console_still_decides() {
    let s = server().await;
    let p = phone();
    let (mut c, token, address) = sign_in_inside(&s, &p).await;
    assert_eq!(address, "https://phone.example.org");
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &token).await, 401);
    let code = code_of(&s, &p, &token);
    approve(&s.st.pool, &s.st.cfg, &code).await.unwrap();
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &token).await, 200);
    let mut out = Try::with(&p).connect(&s).await.0.unwrap();
    assert_eq!(ask(&mut out, "GET", "/api/tasks/", &token).await, 200);
    assert_eq!(ask(&mut out, "GET", "/api/users/", &token).await, 404);
}

/// The app does everything the web page can do. What the phone port does not serve it asks for at the server's
/// ordinary address, with the same key and token (`Engine::home` in mobile/core/src/sync.rs).
#[tokio::test]
async fn a_paired_phone_does_the_rest_at_home() {
    let s = server().await;
    let p = phone();
    let (mut home, token, _) = sign_in_inside(&s, &p).await;
    let code = code_of(&s, &p, &token);
    approve(&s.st.pool, &s.st.cfg, &code).await.unwrap();
    let mut out = Try::with(&p).connect(&s).await.0.unwrap();
    for path in [
        "/api/users/",
        "/api/groups/",
        "/api/config/1/",
        "/api/backup/",
        "/api/status/",
        "/api/statistics/",
        "/api/import/",
        "/api/profile/",
        "/api/profile/sessions/",
        "/api/share_links/",
        "/api/ui_settings/",
    ] {
        assert_eq!(ask(&mut home, "GET", path, &token).await, 200, "{path}");
        assert_eq!(ask(&mut out, "GET", path, &token).await, 404, "{path}");
    }
    // a password that is sent along must be right, although a token need not send one
    let path = "/api/profile/";
    let change =
        |now: &str| json!({"password": "a new one 1", "current_password": now}).to_string();
    let wrong = ask_with(&mut home, "PATCH", path, &token, &change("nonsense")).await;
    assert_eq!(wrong, 400);
    assert_eq!(
        ask_with(&mut home, "PATCH", path, &token, &change("pw")).await,
        200
    );
    // new token, and the other phones and scripts are out; the one that asked is not
    let q = phone();
    let (mut other, others, _) = sign_in_with(&s, &q, "a new one 1").await;
    approve(&s.st.pool, &s.st.cfg, &code_of(&s, &q, &others))
        .await
        .unwrap();
    assert_eq!(ask(&mut other, "GET", path, &others).await, 200);
    let new = "/api/profile/generate_auth_token/";
    assert_eq!(ask(&mut home, "POST", new, &token).await, 200);
    assert_eq!(ask(&mut home, "GET", path, &token).await, 200);
    assert_eq!(ask(&mut other, "GET", path, &others).await, 401);
}

#[tokio::test]
async fn silent_strangers_do_not_block_the_general_port() {
    let s = server_with(false).await;
    let mut silent = vec![];
    for _ in 0..HANDSHAKES + 20 {
        silent.push(switch(&s, "Connection: Upgrade\r\nUpgrade: whitepaper-mtls\r\n").await);
    }
    let (mut c, token, _) = sign_in_inside(&s, &phone()).await;
    assert_eq!(ask(&mut c, "GET", "/api/tasks/", &token).await, 200);
}

/// The app makes the same of the same (mobile/core/src/door.rs has this test too).
#[test]
fn both_sides_show_the_key_alike() {
    assert_eq!(super::code_of(&"ab".repeat(32)), "EKG5-7BZR-CLTS-5UET-QWIT");
}

#[test]
fn half_a_configuration_is_refused() {
    let d = |p: &str, a: Option<&str>| Door::new("0.0.0.0", p, a, "8000");
    let ok = d("8443", Some("Phone.example.org")).unwrap();
    assert_eq!(
        (ok.bind.as_str(), ok.host.as_str(), ok.url.as_str()),
        ("0.0.0.0:8443", HOST, "https://phone.example.org")
    );
    assert_eq!(d("8443", Some("a.b:9443")).unwrap().url, "https://a.b:9443");
    assert_eq!(d("8443", Some("a.b:443")).unwrap().url, "https://a.b");
    assert!(d("8443", Some("[2001:db8::1]:9443")).is_ok());
    // without a reverse proxy
    let direct = d("8443", Some("mtls://a.b:8443")).unwrap();
    assert_eq!(
        (direct.host.as_str(), direct.url.as_str()),
        ("a.b", "mtls://a.b:8443")
    );
    assert_eq!(d("8443", Some("mtls://a.b")).unwrap().url, "mtls://a.b");
    for (p, a) in [
        ("8443", None),
        ("8000", Some("a.b")),
        ("0", Some("a.b")),
        ("x", Some("a.b")),
        ("8443", Some("https://a.b")),
        ("8443", Some("a.b/x")),
        ("8443", Some("me@a.b")),
        ("8443", Some("a.b:99999")),
    ] {
        assert!(d(p, a).is_err(), "{p} {a:?}");
    }
}
