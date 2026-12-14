//! Hex and base64 helpers on top of `data-encoding` (already needed for TOTP's base32).
use data_encoding::{BASE64, HEXLOWER};

pub fn hex(bytes: impl AsRef<[u8]>) -> String {
    HEXLOWER.encode(bytes.as_ref())
}

pub fn b64(bytes: impl AsRef<[u8]>) -> String {
    BASE64.encode(bytes.as_ref())
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    BASE64.decode(s.as_bytes()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_base64_round_trip() {
        assert_eq!(hex([0xde, 0xad, 0xbe, 0xef]), "deadbeef");
        assert_eq!(b64("admin:pw"), "YWRtaW46cHc=");
        assert_eq!(b64_decode("YWRtaW46cHc=").unwrap(), b"admin:pw");
        assert!(b64_decode("not base64!").is_none());
    }
}
