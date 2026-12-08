//! HOTP (RFC 4226) and TOTP (RFC 6238) generation.

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Sha256, Sha512};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Algorithm {
    #[default]
    Sha1,
    Sha256,
    Sha512,
}

#[derive(Clone, Debug)]
pub struct OtpAccount {
    pub secret: Vec<u8>,
    pub digits: u32,
    pub period: u64,
    pub algorithm: Algorithm,
}

impl OtpAccount {
    pub fn from_base32(
        secret_base32: &str,
        digits: u32,
        period: u64,
        algorithm: Algorithm,
    ) -> Result<Self, String> {
        let cleaned: String = secret_base32
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect::<String>()
            .to_uppercase();
        let secret = base32::decode(base32::Alphabet::Rfc4648 { padding: false }, &cleaned)
            .or_else(|| {
                // Retry with padding restored.
                let mut p = cleaned.clone();
                while p.len() % 8 != 0 {
                    p.push('=');
                }
                base32::decode(base32::Alphabet::Rfc4648 { padding: true }, &p)
            })
            .ok_or_else(|| format!("invalid base32 secret: {secret_base32}"))?;
        if secret.is_empty() {
            return Err("empty secret".into());
        }
        Ok(Self { secret, digits: digits.clamp(6, 8), period: period.max(1), algorithm })
    }
}

fn truncate(bytes: &[u8], digits: u32) -> String {
    let offset = (bytes[bytes.len() - 1] & 0x0f) as usize;
    let binary = (((bytes[offset] & 0x7f) as u32) << 24)
        | ((bytes[offset + 1] as u32) << 16)
        | ((bytes[offset + 2] as u32) << 8)
        | (bytes[offset + 3] as u32);
    let modulus = 10u32.pow(digits);
    format!("{:0width$}", binary % modulus, width = digits as usize)
}

macro_rules! hotp_impl {
    ($digest:ty, $secret:expr, $counter:expr, $digits:expr) => {{
        let mut mac = <Hmac<$digest> as Mac>::new_from_slice($secret)
            .expect("hmac accepts any key size");
        mac.update(&$counter.to_be_bytes());
        truncate(&mac.finalize().into_bytes(), $digits)
    }};
}

pub fn hotp(account: &OtpAccount, counter: u64) -> String {
    match account.algorithm {
        Algorithm::Sha1 => hotp_impl!(Sha1, &account.secret, counter, account.digits),
        Algorithm::Sha256 => hotp_impl!(Sha256, &account.secret, counter, account.digits),
        Algorithm::Sha512 => hotp_impl!(Sha512, &account.secret, counter, account.digits),
    }
}

pub fn totp_at(account: &OtpAccount, unix_seconds: u64) -> String {
    hotp(account, unix_seconds / account.period)
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6238 Appendix B test vectors (seed = ASCII "12345678901234567890",
    // base32 GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ), 8 digits, SHA1.
    fn rfc_account() -> OtpAccount {
        OtpAccount::from_base32("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 8, 30, Algorithm::Sha1)
            .unwrap()
    }

    #[test]
    fn rfc6238_sha1_vectors() {
        let a = rfc_account();
        assert_eq!(totp_at(&a, 59), "94287082");
        assert_eq!(totp_at(&a, 1_111_111_109), "07081804");
        assert_eq!(totp_at(&a, 1_111_111_111), "14050471");
        assert_eq!(totp_at(&a, 1_234_567_890), "89005924");
        assert_eq!(totp_at(&a, 2_000_000_000), "69279037");
        assert_eq!(totp_at(&a, 20_000_000_000), "65353130");
    }

    #[test]
    fn six_digit_default_shape() {
        let a = OtpAccount::from_base32("JBSWY3DPEHPK3PXP", 6, 30, Algorithm::Sha1).unwrap();
        let code = totp_at(&a, 59);
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn bad_secret_rejected() {
        assert!(OtpAccount::from_base32("!!!not-base32!!!", 6, 30, Algorithm::Sha1).is_err());
    }
}
