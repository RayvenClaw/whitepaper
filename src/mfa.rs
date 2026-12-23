//! TOTP (RFC 6238) two-factor authentication with single-use recovery codes.
use anyhow::Result;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256};

const STEP: i64 = 30;
const DIGITS: u32 = 6;

pub fn new_secret() -> String {
    let mut bytes = [0u8; 20];
    bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..4]);
    data_encoding::BASE32_NOPAD.encode(&bytes)
}

fn code_at(secret: &str, step: i64) -> Option<u32> {
    let key = data_encoding::BASE32_NOPAD
        .decode(secret.trim().to_uppercase().as_bytes())
        .ok()?;
    let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(&key).ok()?;
    mac.update(&(step as u64).to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[h.len() - 1] & 0x0f) as usize;
    let bin = u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]);
    Some(bin % 10u32.pow(DIGITS))
}

pub fn now_step() -> i64 {
    chrono::Utc::now().timestamp() / STEP
}

/// Time step whose code matches (within ±1 step of clock drift), if any.
pub fn matching_step(secret: &str, code: &str, now: i64) -> Option<i64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if code.len() != DIGITS as usize || !code.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let want: u32 = code.parse().ok()?;
    (now - 1..=now + 1).find(|s| code_at(secret, *s) == Some(want))
}

pub fn otpauth_url(username: &str, secret: &str, issuer: &str) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect::<String>()
    };
    format!(
        "otpauth://totp/{}:{}?secret={secret}&issuer={}&algorithm=SHA1&digits={DIGITS}&period={STEP}",
        enc(issuer),
        enc(username),
        enc(issuer)
    )
}

pub fn qr_svg(data: &str) -> Result<String> {
    let code = qrcode::QrCode::new(data.as_bytes()).map_err(|e| anyhow::anyhow!("QR code: {e}"))?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .quiet_zone(true)
        .build())
}

fn hash_recovery(code: &str) -> String {
    crate::enc::hex(Sha256::digest(code.trim().to_lowercase().as_bytes()))
}

/// Ten single-use codes; only their hashes are stored.
pub fn new_recovery_codes() -> (Vec<String>, Vec<String>) {
    let codes: Vec<String> = (0..10)
        .map(|_| {
            let s = uuid::Uuid::new_v4().simple().to_string();
            format!("{}-{}", &s[..5], &s[5..10])
        })
        .collect();
    let hashes = codes.iter().map(|c| hash_recovery(c)).collect();
    (codes, hashes)
}

pub async fn is_enabled(pool: &crate::sql::Pool, user_id: i64) -> Result<bool> {
    Ok(
        crate::sql::scalar::<i64>("SELECT count(*) FROM mfa_totp WHERE user_id = ?")
            .bind(user_id)
            .fetch_one(pool)
            .await?
            > 0,
    )
}

pub async fn activate(
    pool: &crate::sql::Pool,
    user_id: i64,
    secret: &str,
    code: &str,
) -> Result<Option<Vec<String>>> {
    let Some(step) = matching_step(secret, code, now_step()) else {
        return Ok(None);
    };
    let (codes, hashes) = new_recovery_codes();
    crate::sql::query("INSERT INTO mfa_totp (user_id, secret, recovery_codes, last_step, created) VALUES (?,?,?,?,?) ON CONFLICT(user_id) DO UPDATE SET secret = excluded.secret, recovery_codes = excluded.recovery_codes, last_step = excluded.last_step")
        .bind(user_id).bind(secret).bind(serde_json::to_string(&hashes)?).bind(step).bind(chrono::Utc::now().to_rfc3339())
        .execute(pool).await?;
    Ok(Some(codes))
}

pub async fn deactivate(pool: &crate::sql::Pool, user_id: i64) -> Result<bool> {
    Ok(crate::sql::query("DELETE FROM mfa_totp WHERE user_id = ?")
        .bind(user_id)
        .execute(pool)
        .await?
        .rows_affected()
        > 0)
}

/// Check a login code: a TOTP code (each time step usable once) or an unused recovery code.
pub async fn verify_login(pool: &crate::sql::Pool, user_id: i64, code: &str) -> Result<bool> {
    let Some((secret, recovery, last)) = crate::sql::query_as::<(String, String, i64)>(
        "SELECT secret, recovery_codes, last_step FROM mfa_totp WHERE user_id = ?",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?
    else {
        return Ok(true); // MFA not enabled
    };
    if let Some(step) = matching_step(&secret, code, now_step()) {
        if step <= last {
            return Ok(false); // replay of an already used code
        }
        let n = crate::sql::query(
            "UPDATE mfa_totp SET last_step = ? WHERE user_id = ? AND last_step < ?",
        )
        .bind(step)
        .bind(user_id)
        .bind(step)
        .execute(pool)
        .await?
        .rows_affected();
        return Ok(n == 1);
    }
    let mut hashes: Vec<String> = serde_json::from_str(&recovery).unwrap_or_default();
    let h = hash_recovery(code);
    if let Some(pos) = hashes.iter().position(|x| *x == h) {
        hashes.remove(pos);
        // only if nobody used a code in the meantime: two requests at once must not both succeed with one code
        let n = crate::sql::query(
            "UPDATE mfa_totp SET recovery_codes = ? WHERE user_id = ? AND recovery_codes = ?",
        )
        .bind(serde_json::to_string(&hashes)?)
        .bind(user_id)
        .bind(&recovery)
        .execute(pool)
        .await?
        .rows_affected();
        return Ok(n == 1);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_sha1_vectors() {
        // RFC 6238 appendix B, secret "12345678901234567890", 8 digits there; the 6-digit code is the last 6
        let secret = data_encoding::BASE32_NOPAD.encode(b"12345678901234567890");
        assert_eq!(code_at(&secret, 59 / 30), Some(287082));
        assert_eq!(code_at(&secret, 1111111109 / 30), Some(81804));
        assert_eq!(code_at(&secret, 20000000000 / 30), Some(353130));
    }

    #[test]
    fn drift_window_and_garbage() {
        let s = new_secret();
        let now = 1_000_000;
        let c = format!("{:06}", code_at(&s, now).unwrap());
        assert_eq!(matching_step(&s, &c, now), Some(now));
        assert_eq!(matching_step(&s, &c, now + 1), Some(now));
        assert_eq!(matching_step(&s, &c, now + 5), None);
        assert_eq!(matching_step(&s, "abcdef", now), None);
        assert_eq!(matching_step(&s, "12345", now), None);
    }

    #[test]
    fn qr_and_url() {
        let url = otpauth_url("a b", "ABC", "white paper");
        assert!(url.starts_with("otpauth://totp/white%20paper:a%20b?secret=ABC"));
        assert!(qr_svg(&url).unwrap().contains("<svg"));
    }
}
