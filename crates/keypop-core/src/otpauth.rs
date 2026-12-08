//! Parsing of `otpauth://totp/...` URIs (Google Authenticator format).

use crate::{Account, Algorithm};

fn pct_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_otpauth(uri: &str) -> Result<Account, String> {
    let rest = uri
        .trim()
        .strip_prefix("otpauth://totp/")
        .ok_or("only otpauth://totp/ URIs are supported in v1")?;
    let (label, query) = match rest.split_once('?') {
        Some((l, q)) => (l, q),
        None => (rest, ""),
    };
    let label = pct_decode(label);
    let (mut issuer, mut account_name) = match label.split_once(':') {
        Some((i, a)) => (i.trim().to_string(), a.trim().to_string()),
        None => (String::new(), label.clone()),
    };
    let mut secret = String::new();
    let mut digits = 6u32;
    let mut period = 30u64;
    let mut algorithm = Algorithm::Sha1;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = pct_decode(v);
        match k {
            "secret" => secret = v,
            "issuer" => issuer = v,
            "digits" => digits = v.parse().map_err(|_| "bad digits")?,
            "period" => period = v.parse().map_err(|_| "bad period")?,
            "algorithm" => {
                algorithm = match v.to_uppercase().as_str() {
                    "SHA1" => Algorithm::Sha1,
                    "SHA256" => Algorithm::Sha256,
                    "SHA512" => Algorithm::Sha512,
                    other => return Err(format!("unsupported algorithm {other}")),
                }
            }
            _ => {}
        }
    }
    if secret.is_empty() {
        return Err("otpauth URI has no secret".into());
    }
    if issuer.is_empty() {
        issuer = account_name.clone();
    }
    let mut acc = Account::new(&issuer, &account_name, &secret);
    acc.digits = digits;
    acc.period = period;
    acc.algorithm = algorithm;
    Ok(acc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_typical_uri() {
        let a = parse_otpauth(
            "otpauth://totp/GitHub:kien%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub",
        )
        .unwrap();
        assert_eq!(a.issuer, "GitHub");
        assert_eq!(a.account, "kien@example.com");
        assert_eq!(a.secret_base32, "JBSWY3DPEHPK3PXP");
        assert_eq!(a.id, "github-kien-example-com");
    }

    #[test]
    fn rejects_missing_secret_and_wrong_scheme() {
        assert!(parse_otpauth("otpauth://totp/X:y").is_err());
        assert!(parse_otpauth("https://example.com").is_err());
    }
}
