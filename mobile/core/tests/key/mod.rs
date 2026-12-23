//! A phone's key without a phone: in memory.
use aws_lc_rs::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair},
};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use std::sync::{Arc, Mutex};
use whitepaper_mobile_core::door::PhoneKey;

pub struct Key(Mutex<Vec<u8>>);

impl Key {
    pub fn new() -> Arc<Key> {
        Arc::new(Key(Mutex::new(Self::make())))
    }
    fn make() -> Vec<u8> {
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new())
            .unwrap()
            .as_ref()
            .to_vec()
    }
    pub fn rustls(&self) -> Arc<dyn rustls::sign::SigningKey> {
        let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.0.lock().unwrap().clone()));
        rustls::crypto::aws_lc_rs::sign::any_ecdsa_type(&der).unwrap()
    }
}

impl PhoneKey for Key {
    fn public(&self) -> anyhow::Result<Vec<u8>> {
        Ok(self.rustls().public_key().unwrap().as_ref().to_vec())
    }
    fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        let k = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &self.0.lock().unwrap())?;
        Ok(k.sign(&SystemRandom::new(), message)?.as_ref().to_vec())
    }
    fn forget(&self) {
        *self.0.lock().unwrap() = Self::make();
    }
    fn name(&self) -> String {
        "Test phone".into()
    }
}
