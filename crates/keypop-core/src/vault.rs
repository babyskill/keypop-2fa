//! Encrypted vault: Argon2id KDF + XChaCha20-Poly1305 AEAD.
//! On-disk envelope is JSON { version, salt, nonce, ciphertext } (base64).
//! The plaintext payload is the JSON list of accounts.

use crate::Account;
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use zeroize::Zeroize;

const AAD: &[u8] = b"keypop-vault-v1";

#[derive(Serialize, Deserialize)]
struct Envelope {
    version: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}

pub struct Vault {
    pub path: PathBuf,
    key: [u8; 32],
    pub accounts: Vec<Account>,
}

fn derive_key(password: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let params = Params::new(64 * 1024, 3, 2, Some(32)).map_err(|e| e.to_string())?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    argon
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| e.to_string())?;
    Ok(key)
}

impl Vault {
    /// Create a brand-new empty vault file protected by `password`.
    pub fn create(path: &Path, password: &str) -> Result<Self, String> {
        if path.exists() {
            return Err(format!("vault already exists at {}", path.display()));
        }
        let mut salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut salt);
        let key = derive_key(password, &salt)?;
        let vault = Self { path: path.to_path_buf(), key, accounts: Vec::new() };
        vault.save_with_salt(&salt)?;
        Ok(vault)
    }

    pub fn open(path: &Path, password: &str) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read vault {}: {e}", path.display()))?;
        let env: Envelope = serde_json::from_str(&raw).map_err(|e| format!("bad vault file: {e}"))?;
        if env.version != 1 {
            return Err(format!("unsupported vault version {}", env.version));
        }
        let salt = B64.decode(&env.salt).map_err(|e| e.to_string())?;
        let nonce = B64.decode(&env.nonce).map_err(|e| e.to_string())?;
        let ciphertext = B64.decode(&env.ciphertext).map_err(|e| e.to_string())?;
        let key = derive_key(password, &salt)?;
        let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
        let nonce = XNonce::from_slice(&nonce);
        let mut plaintext = cipher
            .decrypt(nonce, Payload { msg: &ciphertext, aad: AAD })
            .map_err(|_| "wrong password or corrupted vault".to_string())?;
        let accounts: Vec<Account> =
            serde_json::from_slice(&plaintext).map_err(|e| format!("bad vault payload: {e}"))?;
        plaintext.zeroize();
        Ok(Self { path: path.to_path_buf(), key, accounts })
    }

    fn save_with_salt(&self, salt: &[u8]) -> Result<(), String> {
        let mut nonce = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut nonce);
        let cipher = XChaCha20Poly1305::new_from_slice(&self.key).map_err(|e| e.to_string())?;
        let plaintext = serde_json::to_vec(&self.accounts).map_err(|e| e.to_string())?;
        let ciphertext = cipher
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: &plaintext, aad: AAD })
            .map_err(|e| e.to_string())?;
        let env = Envelope {
            version: 1,
            salt: B64.encode(salt),
            nonce: B64.encode(nonce),
            ciphertext: B64.encode(ciphertext),
        };
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(&env).map_err(|e| e.to_string())?;
        std::fs::write(&self.path, json).map_err(|e| e.to_string())
    }

    /// Re-encrypt with the salt already implied by the stored key.
    /// We keep the salt beside the key in memory by re-deriving on save:
    /// simpler and safe approach — store salt in the envelope on create and
    /// re-read it here.
    pub fn save(&self) -> Result<(), String> {
        let raw = std::fs::read_to_string(&self.path).map_err(|e| e.to_string())?;
        let env: Envelope = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let salt = B64.decode(&env.salt).map_err(|e| e.to_string())?;
        self.save_with_salt(&salt)
    }

    pub fn upsert(&mut self, account: Account) -> String {
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.id == account.id) {
            let id = existing.id.clone();
            *existing = account;
            return id;
        }
        let id = account.id.clone();
        self.accounts.push(account);
        id
    }

    pub fn find(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// Remove an account by id. Returns true when one was removed.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.id != id);
        self.accounts.len() != before
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_vault(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("keypop-test-{name}-{}.enc", std::process::id()))
    }

    #[test]
    fn create_add_reopen_round_trip() {
        let path = tmp_vault("roundtrip");
        let _ = std::fs::remove_file(&path);
        {
            let mut v = Vault::create(&path, "correct horse").unwrap();
            v.upsert(Account::new("GitHub", "kien@example.com", "JBSWY3DPEHPK3PXP"));
            v.save().unwrap();
        }
        let v = Vault::open(&path, "correct horse").unwrap();
        assert_eq!(v.accounts.len(), 1);
        assert_eq!(v.accounts[0].issuer, "GitHub");
        let (code, _) = v.accounts[0].current_code(59).unwrap();
        assert_eq!(code.len(), 6);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn wrong_password_rejected() {
        let path = tmp_vault("wrongpw");
        let _ = std::fs::remove_file(&path);
        {
            let v = Vault::create(&path, "right").unwrap();
            drop(v);
        }
        assert!(Vault::open(&path, "wrong").is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn vault_file_does_not_contain_secret() {
        let path = tmp_vault("leak");
        let _ = std::fs::remove_file(&path);
        {
            let mut v = Vault::create(&path, "pw").unwrap();
            v.upsert(Account::new("GitHub", "a@b.c", "JBSWY3DPEHPK3PXP"));
            v.save().unwrap();
        }
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("JBSWY3DPEHPK3PXP"));
        let _ = std::fs::remove_file(&path);
    }
}
