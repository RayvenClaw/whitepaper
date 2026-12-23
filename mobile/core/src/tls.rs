//! Which servers to believe: those the phone trusts, or exactly the certificate the user confirmed.
use crate::util::hex;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject},
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

/// Where certificate authorities are found: Android's (updatable, then built in), and a Linux host's for tests.
const SYSTEM: [&str; 3] = [
    "/apex/com.android.conscrypt/cacerts",
    "/system/etc/security/cacerts",
    "/etc/ssl/certs",
];

/// `/data/user/<n>/<package>/…` tells which of the phone's users we run as.
fn user_store(data_dir: &Path) -> PathBuf {
    let user = data_dir
        .strip_prefix("/data/user")
        .ok()
        .and_then(|p| p.components().next())
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .unwrap_or_else(|| "0".into());
    PathBuf::from("/data/misc/user").join(user)
}

fn load_dir(roots: &mut RootCertStore, dir: &Path, skip: &BTreeSet<std::ffi::OsString>) -> usize {
    let mut n = 0;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if skip.contains(&e.file_name()) || !e.path().is_file() {
            continue;
        }
        let Ok(b) = std::fs::read(e.path()) else {
            continue;
        };
        // the system's are PEM with a readable part, those the user added are plain DER
        let pem: Vec<_> = CertificateDer::pem_slice_iter(&b).flatten().collect();
        let certs = if pem.is_empty() && b.first() == Some(&0x30) {
            vec![CertificateDer::from(b)]
        } else {
            pem
        };
        n += roots.add_parsable_certificates(certs).0;
    }
    n
}

/// Read once per process: there are about 150 files.
pub(crate) fn system_roots(data_dir: &Path) -> Arc<RootCertStore> {
    static ROOTS: OnceLock<Arc<RootCertStore>> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let mut roots = RootCertStore::empty();
            let user = user_store(data_dir);
            // authorities the user switched off
            let removed = std::fs::read_dir(user.join("cacerts-removed"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name())
                .collect();
            for d in SYSTEM {
                if load_dir(&mut roots, Path::new(d), &removed) > 0 {
                    break;
                }
            }
            load_dir(&mut roots, &user.join("cacerts-added"), &BTreeSet::new());
            Arc::new(roots)
        })
        .clone()
}

/// The fingerprint of the certificate the last connection was refused for.
pub type Refused = Arc<Mutex<Option<String>>>;

#[derive(Debug)]
struct Verifier {
    /// None if the phone has no certificate authorities at all.
    system: Option<Arc<WebPkiServerVerifier>>,
    pin: Option<String>,
    refused: Refused,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let err = match &self.system {
            Some(s) => match s.verify_server_cert(cert, chain, name, ocsp, now) {
                Ok(v) => return Ok(v),
                Err(e) => e,
            },
            None => Error::InvalidCertificate(CertificateError::UnknownIssuer),
        };
        let fp = hex(Sha256::digest(cert.as_ref()));
        if self.pin.as_ref() == Some(&fp) {
            return Ok(ServerCertVerified::assertion());
        }
        *self.refused.lock().unwrap_or_else(|e| e.into_inner()) = Some(fp);
        Err(err)
    }

    // the handshake proves the server holds the key of that certificate; never skipped, pin or not
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub fn config(data_dir: &Path, pin: Option<String>) -> anyhow::Result<(ClientConfig, Refused)> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let refused = Refused::default();
    let system =
        WebPkiServerVerifier::builder_with_provider(system_roots(data_dir), provider.clone())
            .build()
            .ok();
    let cfg = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Verifier {
            system,
            pin,
            refused: refused.clone(),
            provider,
        }))
        .with_no_client_auth();
    Ok((cfg, refused))
}

/// `ab12…` as `AB:12:…`, the way other programs show fingerprints.
pub fn pretty(fp: &str) -> String {
    fp.as_bytes()
        .chunks(2)
        .map(|c| String::from_utf8_lossy(c).to_uppercase())
        .collect::<Vec<_>>()
        .join(":")
}
