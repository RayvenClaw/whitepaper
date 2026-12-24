//! Mutual TLS with the server (its `src/phone.rs`): inside of whatever leads there (`gate`), the phone speaks to
//! nobody but the holder of the server's key, whose fingerprint it got when it signed in. In TLS 1.3 it shows
//! its own key only after it checked the server's, and nothing is sent before both are done.
use crate::util::hex;
use anyhow::Result;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, PeerIncompatible,
    SignatureAlgorithm, SignatureScheme,
    client::{
        AlwaysResolvesClientRawPublicKeys, Resumption,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, aws_lc_rs, verify_tls13_signature_with_raw_key},
    pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime},
    sign::{CertifiedKey, Signer, SigningKey},
};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    sync::{Arc, Mutex},
};

/// This phone's key (P-256). Android keeps it in its key store, from where it never comes out.
pub trait PhoneKey: Send + Sync {
    /// The public half as SubjectPublicKeyInfo; the key is made if there is none yet.
    fn public(&self) -> Result<Vec<u8>>;
    /// ECDSA with SHA-256 over `message`, as DER.
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>>;
    /// Destroy it.
    fn forget(&self);
    /// What the phone is called, for the list of phones on the server.
    fn name(&self) -> String;
}

/// How the server is reached with this phone's key.
#[derive(Clone, Debug, PartialEq)]
pub struct Door {
    /// Its port for paired phones, `https://host[:port]` behind a reverse proxy or `mtls://host[:port]`. `None`: on
    /// the address where the phone signed in.
    pub address: Option<String>,
    /// SHA-256 of the server's public key, hex.
    pub key: String,
}

pub fn fingerprint(spki: &[u8]) -> String {
    hex(Sha256::digest(spki))
}

/// A server's key as people compare it. The server's web page and `whitepaper phone list` show it, too.
pub fn code_of(fingerprint: &str) -> String {
    let b = data_encoding::BASE32_NOPAD
        .encode(&Sha256::digest(format!("whitepaper key 1\n{fingerprint}\n"))[..15]);
    let four: Vec<&str> = (0..20).step_by(4).map(|i| &b[i..i + 4]).collect();
    four.join("-")
}

/// What both sides make of a pairing; see the same function on the server (`src/phone.rs`). The sign-in
/// went through whatever stands in front of the server's web page, which could have exchanged the keys;
/// then the code shown here is not the one the server knows.
#[derive(Debug, PartialEq)]
pub struct Pairing {
    /// To be typed into the server's console.
    pub code: String,
    /// What the console answers if the code was right.
    pub answer: String,
}

/// Fingerprints of the keys, and the token.
pub fn pairing(server: &str, phone: &str, token: &str) -> Pairing {
    let token = hex(Sha256::digest(token));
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

/// Who answered the last connection.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Met {
    #[default]
    Nobody,
    Server,
    Stranger,
}
pub type LastMet = Arc<Mutex<Met>>;
/// The fingerprint of the key the server proved to have.
pub type Shown = Arc<Mutex<Option<String>>>;

struct Key(Arc<dyn PhoneKey>);
impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Key")
    }
}
impl SigningKey for Key {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        offered
            .contains(&SignatureScheme::ECDSA_NISTP256_SHA256)
            .then(|| Box::new(Key(self.0.clone())) as Box<dyn Signer>)
    }
    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::ECDSA
    }
}
impl Signer for Key {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        self.0
            .sign(message)
            .map_err(|e| Error::General(format!("this phone's key cannot be used: {e:#}")))
    }
    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::ECDSA_NISTP256_SHA256
    }
}

#[derive(Debug)]
struct Exactly {
    /// `None` when signing in: it is not known yet, and the caller decides about it before anything is sent.
    key: Option<String>,
    met: LastMet,
    shown: Shown,
    provider: Arc<CryptoProvider>,
}
impl ServerCertVerifier for Exactly {
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
    fn verify_server_cert(
        &self,
        key: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if self.key.as_ref().is_none_or(|k| *k == fingerprint(key)) {
            return Ok(ServerCertVerified::assertion());
        }
        *self.met.lock().unwrap_or_else(|e| e.into_inner()) = Met::Stranger;
        Err(CertificateError::ApplicationVerificationFailure.into())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(PeerIncompatible::ServerDoesNotSupportTls12Or13.into())
    }
    /// Proves that the server holds the private half; anyone could show its public key.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let ok = verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(key.as_ref()),
            dss,
            &self.provider.signature_verification_algorithms,
        )?;
        *self.met.lock().unwrap_or_else(|e| e.into_inner()) = Met::Server;
        *self.shown.lock().unwrap_or_else(|e| e.into_inner()) = Some(fingerprint(key));
        Ok(ok)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ML_DSA_87]
    }
}

/// Exactly what the server does, of everything the strongest: ML-KEM-1024 together with P-384,
/// AES-256-GCM, and a server that signs with ML-DSA-87. `server` is the fingerprint of the only key to accept.
pub fn config(
    server: Option<String>,
    key: Arc<dyn PhoneKey>,
) -> Result<(ClientConfig, LastMet, Shown)> {
    let provider = Arc::new(CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::SECP384R1MLKEM1024],
        cipher_suites: vec![aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384],
        ..aws_lc_rs::default_provider()
    });
    let (met, shown) = (LastMet::default(), Shown::default());
    let public = CertificateDer::from(key.public()?);
    let mut cfg = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Exactly {
            key: server,
            met: met.clone(),
            shown: shown.clone(),
            provider,
        }))
        .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(Arc::new(
            CertifiedKey::new(vec![public], Arc::new(Key(key))),
        ))));
    cfg.resumption = Resumption::disabled();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok((cfg, met, shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The server makes the same of the same (src/phone_tests.rs has this test too).
    #[test]
    fn both_sides_agree_on_the_code() {
        let p = pairing(&"ab".repeat(32), &"cd".repeat(32), "tok");
        assert_eq!(
            (p.code.as_str(), p.answer.as_str()),
            ("4IE3UVUW3DX5X5PMLIQ3", "081795")
        );
    }

    /// The same as on the server's web page (src/phone_tests.rs has this test too).
    #[test]
    fn both_sides_show_the_key_alike() {
        assert_eq!(code_of(&"ab".repeat(32)), "EKG5-7BZR-CLTS-5UET-QWIT");
    }
}
