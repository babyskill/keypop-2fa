//! Encrypted vault: Argon2id KDF + XChaCha20-Poly1305 AEAD.
//! On-disk envelope is JSON { version, salt, nonce, ciphertext } (base64).
//! The plaintext payload is a `VaultData` JSON object; vaults written
//! before sync carry a bare account array and are upgraded on open.
//!
//! Sync model (the file may live in iCloud Drive and be written by
//! several machines): every save first re-reads the file when it changed
//! since load and merges — per account the newest `updated_at` wins,
//! deletions are kept as tombstones so a stale machine cannot resurrect
//! a deleted account, and an account re-added after deletion survives
//! because its `updated_at` is newer than the tombstone.

use crate::Account;
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroize;

const AAD: &[u8] = b"keypop-vault-v1";
/// Tombstones older than this are pruned on merge (seconds).
const TOMBSTONE_TTL: u64 = 90 * 24 * 3600;

#[derive(Serialize, Deserialize)]
struct Envelope {
    version: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}

/// A deletion record: account `id` was deleted at `deleted_at`. Kept in
/// the encrypted payload so other machines learn about the deletion
/// instead of re-uploading their stale copy of the account.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tombstone {
    pub id: String,
    pub deleted_at: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct VaultData {
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub tombstones: Vec<Tombstone>,
}

pub struct Vault {
    pub path: PathBuf,
    key: [u8; 32],
    salt: Vec<u8>,
    pub accounts: Vec<Account>,
    pub tombstones: Vec<Tombstone>,
    /// Fingerprint of the file bytes as last loaded/saved by us; a
    /// different fingerprint on disk means another writer (sync peer)
    /// touched the vault.
    fingerprint: u64,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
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

/// Decrypt an envelope with an already-derived key. Fails when the file
/// was written under a different salt (i.e. a different vault/password).
fn decrypt_payload(key: &[u8; 32], raw: &[u8]) -> Result<VaultData, String> {
    let env: Envelope = serde_json::from_slice(raw).map_err(|e| format!("bad vault file: {e}"))?;
    if env.version != 1 {
        return Err(format!("unsupported vault version {}", env.version));
    }
    let nonce = B64.decode(&env.nonce).map_err(|e| e.to_string())?;
    let ciphertext = B64.decode(&env.ciphertext).map_err(|e| e.to_string())?;
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|e| e.to_string())?;
    let mut plaintext = cipher
        .decrypt(XNonce::from_slice(&nonce), Payload { msg: &ciphertext, aad: AAD })
        .map_err(|_| "wrong password or corrupted vault".to_string())?;
    // New payload shape first, then the pre-sync bare account array.
    let data = serde_json::from_slice::<VaultData>(&plaintext)
        .or_else(|_| {
            serde_json::from_slice::<Vec<Account>>(&plaintext)
                .map(|accounts| VaultData { accounts, tombstones: Vec::new() })
        })
        .map_err(|e| format!("bad vault payload: {e}"))?;
    plaintext.zeroize();
    Ok(data)
}

/// Merge two vault snapshots (ours in memory, theirs on disk).
/// Per account id the newest `updated_at` wins; a tombstone removes an
/// account whose newest version is not newer than the deletion.
fn merge_data(local: &VaultData, disk: &VaultData, now: u64) -> VaultData {
    let mut tombs: HashMap<String, u64> = HashMap::new();
    for t in disk.tombstones.iter().chain(local.tombstones.iter()) {
        let e = tombs.entry(t.id.clone()).or_insert(0);
        *e = (*e).max(t.deleted_at);
    }
    let mut accs: HashMap<String, Account> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for a in disk.accounts.iter().chain(local.accounts.iter()) {
        match accs.get(&a.id) {
            Some(existing) if existing.updated_at > a.updated_at => {}
            _ => {
                if !accs.contains_key(&a.id) {
                    order.push(a.id.clone());
                }
                accs.insert(a.id.clone(), a.clone());
            }
        }
    }
    let mut accounts: Vec<Account> = Vec::new();
    for id in order {
        let a = accs.remove(&id).unwrap();
        if let Some(&deleted_at) = tombs.get(&id) {
            if deleted_at >= a.updated_at {
                continue; // deleted, and not re-added since
            }
        }
        accounts.push(a);
    }
    let cutoff = now.saturating_sub(TOMBSTONE_TTL);
    let tombstones = tombs
        .into_iter()
        .filter(|(_, deleted_at)| *deleted_at >= cutoff)
        .map(|(id, deleted_at)| Tombstone { id, deleted_at })
        .collect();
    VaultData { accounts, tombstones }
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
        let mut vault = Self {
            path: path.to_path_buf(),
            key,
            salt: salt.to_vec(),
            accounts: Vec::new(),
            tombstones: Vec::new(),
            fingerprint: 0,
        };
        vault.write_file()?;
        Ok(vault)
    }

    pub fn open(path: &Path, password: &str) -> Result<Self, String> {
        let raw = std::fs::read(path)
            .map_err(|e| format!("cannot read vault {}: {e}", path.display()))?;
        let env: Envelope =
            serde_json::from_slice(&raw).map_err(|e| format!("bad vault file: {e}"))?;
        let salt = B64.decode(&env.salt).map_err(|e| e.to_string())?;
        let key = derive_key(password, &salt)?;
        let data = decrypt_payload(&key, &raw)?;
        Ok(Self {
            path: path.to_path_buf(),
            key,
            salt,
            accounts: data.accounts,
            tombstones: data.tombstones,
            fingerprint: fingerprint(&raw),
        })
    }

    fn data(&self) -> VaultData {
        VaultData { accounts: self.accounts.clone(), tombstones: self.tombstones.clone() }
    }

    /// Encrypt the current state and write it atomically (temp file +
    /// rename, so a sync peer never reads a half-written vault).
    fn write_file(&mut self) -> Result<(), String> {
        let mut nonce = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut nonce);
        let cipher = XChaCha20Poly1305::new_from_slice(&self.key).map_err(|e| e.to_string())?;
        let plaintext = serde_json::to_vec(&self.data()).map_err(|e| e.to_string())?;
        let ciphertext = cipher
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: &plaintext, aad: AAD })
            .map_err(|e| e.to_string())?;
        let env = Envelope {
            version: 1,
            salt: B64.encode(&self.salt),
            nonce: B64.encode(nonce),
            ciphertext: B64.encode(ciphertext),
        };
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(&env).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension(format!("enc.tmp-{}", std::process::id()));
        std::fs::write(&tmp, &json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())?;
        self.fingerprint = fingerprint(json.as_bytes());
        Ok(())
    }

    /// Persist. When the file changed on disk since we loaded it (a sync
    /// peer saved meanwhile), merge their data into ours first so neither
    /// side loses accounts.
    pub fn save(&mut self) -> Result<(), String> {
        if let Ok(raw) = std::fs::read(&self.path) {
            if fingerprint(&raw) != self.fingerprint {
                if let Ok(disk) = decrypt_payload(&self.key, &raw) {
                    let merged = merge_data(&self.data(), &disk, now_unix());
                    self.accounts = merged.accounts;
                    self.tombstones = merged.tombstones;
                }
            }
        }
        self.write_file()
    }

    /// Reload accounts from disk when another writer changed the file.
    /// Returns true when the in-memory state was replaced. Safe to call
    /// before serving a request: mutations are always saved immediately,
    /// so there is no unsaved state to clobber.
    pub fn reload_if_changed(&mut self) -> bool {
        let Ok(raw) = std::fs::read(&self.path) else { return false };
        if fingerprint(&raw) == self.fingerprint {
            return false;
        }
        match decrypt_payload(&self.key, &raw) {
            Ok(data) => {
                self.accounts = data.accounts;
                self.tombstones = data.tombstones;
                self.fingerprint = fingerprint(&raw);
                true
            }
            Err(_) => false,
        }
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

    /// Remove an account by id and record a tombstone at `now` so sync
    /// peers drop it too. Returns true when one was removed.
    pub fn remove(&mut self, id: &str, now: u64) -> bool {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.id != id);
        let removed = self.accounts.len() != before;
        if removed {
            self.tombstones.retain(|t| t.id != id);
            self.tombstones.push(Tombstone { id: id.to_string(), deleted_at: now });
        }
        removed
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

    fn stamped(issuer: &str, account: &str, secret: &str, at: u64) -> Account {
        let mut a = Account::new(issuer, account, secret);
        a.updated_at = at;
        a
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

    #[test]
    fn two_writers_merge_without_losing_accounts() {
        let path = tmp_vault("merge");
        let _ = std::fs::remove_file(&path);
        let mut a = Vault::create(&path, "pw").unwrap();
        let mut b = Vault::open(&path, "pw").unwrap();
        a.upsert(stamped("GitHub", "a@b.c", "JBSWY3DPEHPK3PXP", 100));
        a.save().unwrap();
        // b still holds the empty snapshot; its save must merge, not clobber.
        b.upsert(stamped("Google", "a@b.c", "JBSWY3DPEHPK3PXQ", 100));
        b.save().unwrap();
        let v = Vault::open(&path, "pw").unwrap();
        assert_eq!(v.accounts.len(), 2);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn deletion_tombstone_beats_stale_copy() {
        let path = tmp_vault("tombstone");
        let _ = std::fs::remove_file(&path);
        let mut a = Vault::create(&path, "pw").unwrap();
        a.upsert(stamped("GitHub", "a@b.c", "JBSWY3DPEHPK3PXP", 100));
        a.save().unwrap();
        let mut stale = Vault::open(&path, "pw").unwrap();
        assert!(a.remove("github-a-b-c", 200));
        a.save().unwrap();
        // The stale writer saves an unrelated change; GitHub must stay gone.
        stale.upsert(stamped("Google", "a@b.c", "JBSWY3DPEHPK3PXQ", 150));
        stale.save().unwrap();
        let v = Vault::open(&path, "pw").unwrap();
        assert_eq!(v.accounts.len(), 1);
        assert_eq!(v.accounts[0].issuer, "Google");
        // Re-adding after the deletion (newer updated_at) revives the id.
        let mut c = Vault::open(&path, "pw").unwrap();
        c.upsert(stamped("GitHub", "a@b.c", "JBSWY3DPEHPK3PXP", 300));
        c.save().unwrap();
        let v = Vault::open(&path, "pw").unwrap();
        assert_eq!(v.accounts.len(), 2);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reload_picks_up_peer_writes() {
        let path = tmp_vault("reload");
        let _ = std::fs::remove_file(&path);
        let mut a = Vault::create(&path, "pw").unwrap();
        let mut b = Vault::open(&path, "pw").unwrap();
        assert!(!b.reload_if_changed());
        a.upsert(stamped("GitHub", "a@b.c", "JBSWY3DPEHPK3PXP", 100));
        a.save().unwrap();
        assert!(b.reload_if_changed());
        assert_eq!(b.accounts.len(), 1);
        assert!(!b.reload_if_changed());
        let _ = std::fs::remove_file(&path);
    }
}
