//! The server's port for phones with their own key (the server's `src/phone.rs`), reached through a
//! reverse proxy (`gate`). The phone speaks to nobody but the holder of the server's key, whose
//! fingerprint it got when it was paired. In TLS 1.3 it shows its own key only after it checked the
//! server's, and nothing is sent before both are done.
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

/// Where the phone was paired.
#[derive(Clone, Debug, PartialEq)]
pub struct Door {
    /// `https://host[:port]`
    pub address: String,
    /// SHA-256 of the server's public key, hex.
    pub key: String,
}

pub fn fingerprint(spki: &[u8]) -> String {
    hex(Sha256::digest(spki))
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
    key: String,
    met: LastMet,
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
        if fingerprint(key) == self.key {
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
        Ok(ok)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ML_DSA_87]
    }
}

/// Exactly what the server does, of everything the strongest: ML-KEM-1024 together with P-384,
/// AES-256-GCM, and a server that signs with ML-DSA-87.
pub fn config(door: &Door, key: Arc<dyn PhoneKey>) -> Result<(ClientConfig, LastMet)> {
    let provider = Arc::new(CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::SECP384R1MLKEM1024],
        cipher_suites: vec![aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384],
        ..aws_lc_rs::default_provider()
    });
    let met = LastMet::default();
    let public = CertificateDer::from(key.public()?);
    let mut cfg = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Exactly {
            key: door.key.clone(),
            met: met.clone(),
            provider,
        }))
        .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(Arc::new(
            CertifiedKey::new(vec![public], Arc::new(Key(key))),
        ))));
    cfg.resumption = Resumption::disabled();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok((cfg, met))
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
}
