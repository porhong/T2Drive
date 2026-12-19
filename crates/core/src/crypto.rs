//! Optional file encryption.
//!
//! A random master key encrypts files. The index stores that key wrapped by the user's password
//! (Argon2id + AES-256-GCM), so changing the password never touches the files. Each part gets its
//! own key (HKDF over a random salt) and is sealed in 64 KiB blocks, which allows reading from the
//! middle of a file and detects any change to the stored bytes.

use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Payload},
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Result, now_ms};

/// Original bytes per sealed block.
pub const BLOCK: usize = 64 * 1024;
const TAG: usize = 16;
/// Stored bytes per full block.
pub const SEALED_BLOCK: usize = BLOCK + TAG;
pub const MIN_PASSWORD: usize = 8;

const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
const WRAP_CONTEXT: &[u8] = b"t2drive master key v1";
const FILE_CONTEXT: &[u8] = b"t2drive file key v1";

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct MasterKey([u8; 32]);

impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MasterKey(..)")
    }
}

impl MasterKey {
    pub fn generate() -> Self {
        Self(random())
    }

    pub fn to_base64(&self) -> String {
        BASE64.encode(self.0)
    }

    pub fn from_base64(text: &str) -> Option<Self> {
        BASE64.decode(text).ok()?.try_into().ok().map(Self)
    }

    /// Short identifier that reveals nothing about the key.
    pub fn id(&self) -> String {
        let hash = Sha256::new().chain_update(b"t2drive key id").chain_update(self.0).finalize();
        BASE64.encode(&hash[..12])
    }
}

/// The master key, locked with a password. Safe to store next to the index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vault {
    pub key_id: String,
    /// When the password or the switch below last changed. The latest one wins a merge.
    pub changed: i64,
    /// Encrypt new files. Shared by every computer, so none of them uploads readable files by
    /// accident.
    pub active: bool,
    salt: String,
    nonce: String,
    wrapped: String,
    memory_kib: u32,
    passes: u32,
}

impl Vault {
    pub fn seal(key: &MasterKey, password: &str) -> Result<Self> {
        if password.chars().count() < MIN_PASSWORD {
            return Err(Error::Invalid(format!("Use at least {MIN_PASSWORD} characters.")));
        }
        let salt: [u8; 16] = random();
        let nonce: [u8; 12] = random();
        let wrapping = derive(password, &salt, MEMORY_KIB, PASSES)?;
        let wrapped = cipher(&wrapping)
            .encrypt(&nonce.into(), Payload { msg: &key.0, aad: WRAP_CONTEXT })
            .map_err(|_| Error::Corrupt)?;
        Ok(Self {
            key_id: key.id(),
            changed: now_ms(),
            active: true,
            salt: BASE64.encode(salt),
            nonce: BASE64.encode(nonce),
            wrapped: BASE64.encode(wrapped),
            memory_kib: MEMORY_KIB,
            passes: PASSES,
        })
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
        self.changed = now_ms();
    }

    /// Total order, so every computer keeps the same one.
    pub fn newer_than(&self, other: &Self) -> bool {
        (self.changed, &self.wrapped) > (other.changed, &other.wrapped)
    }

    pub fn open(&self, password: &str) -> Result<MasterKey> {
        // The parameters come from a file on Telegram, so keep them within sane limits.
        if self.memory_kib > 1024 * 1024 || self.passes > 20 {
            return Err(Error::Corrupt);
        }
        let salt = BASE64.decode(&self.salt).map_err(|_| Error::Corrupt)?;
        let nonce: [u8; 12] = BASE64
            .decode(&self.nonce)
            .ok()
            .and_then(|n| n.try_into().ok())
            .ok_or(Error::Corrupt)?;
        let wrapped = BASE64.decode(&self.wrapped).map_err(|_| Error::Corrupt)?;
        let wrapping = derive(password, &salt, self.memory_kib, self.passes)?;
        let plain = Zeroizing::new(
            cipher(&wrapping)
                .decrypt(&nonce.into(), Payload { msg: &wrapped, aad: WRAP_CONTEXT })
                .map_err(|_| Error::WrongPassword)?,
        );
        plain.as_slice().try_into().map(MasterKey).map_err(|_| Error::Corrupt)
    }
}

/// Seals and opens the blocks of one stored part.
pub struct PartCipher {
    cipher: Aes256Gcm,
}

impl PartCipher {
    /// New cipher with a fresh salt, returned in the form the index stores.
    pub fn create(key: &MasterKey) -> (Self, String) {
        let salt: [u8; 32] = random();
        (Self::with_salt(key, &salt), BASE64.encode(salt))
    }

    pub fn open(key: &MasterKey, salt: &str) -> Result<Self> {
        let salt = BASE64.decode(salt).map_err(|_| Error::Corrupt)?;
        Ok(Self::with_salt(key, &salt))
    }

    fn with_salt(key: &MasterKey, salt: &[u8]) -> Self {
        let mut part_key = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(Some(salt), &key.0)
            .expand(FILE_CONTEXT, part_key.as_mut_slice())
            .expect("32 bytes is a valid HKDF output length");
        Self { cipher: cipher(&part_key) }
    }

    /// `index` is the block's position in the part. A part key is never reused, so neither is a
    /// nonce.
    pub fn seal_block(&self, index: u64, plain: &[u8]) -> Vec<u8> {
        debug_assert!(plain.len() <= BLOCK);
        self.cipher
            .encrypt(&nonce(index).into(), plain)
            .expect("a block is far below the GCM limit")
    }

    pub fn open_block(&self, index: u64, sealed: &[u8]) -> Result<Vec<u8>> {
        self.cipher.decrypt(&nonce(index).into(), sealed).map_err(|_| Error::Corrupt)
    }
}

/// Stored size of an encrypted part that holds `plain` bytes.
pub fn sealed_size(plain: u64) -> u64 {
    plain + plain.div_ceil(BLOCK as u64) * TAG as u64
}

fn nonce(index: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[4..].copy_from_slice(&index.to_be_bytes());
    out
}

fn cipher(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(key.into())
}

fn derive(password: &str, salt: &[u8], memory: u32, passes: u32) -> Result<Zeroizing<[u8; 32]>> {
    let params = Params::new(memory, passes, 1, Some(32)).map_err(|_| Error::Corrupt)?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, out.as_mut_slice())
        .map_err(|_| Error::Corrupt)?;
    Ok(out)
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("the operating system provides randomness");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_opens_only_with_the_right_password() {
        let key = MasterKey::generate();
        let vault = Vault::seal(&key, "correct horse").unwrap();
        assert_eq!(vault.open("correct horse").unwrap().id(), key.id());
        assert!(matches!(vault.open("wrong horse"), Err(Error::WrongPassword)));
        assert!(matches!(Vault::seal(&key, "short"), Err(Error::Invalid(_))));
    }

    #[test]
    fn blocks_cannot_be_changed_or_reordered() {
        let key = MasterKey::generate();
        let (sealer, salt) = PartCipher::create(&key);
        let mut sealed = sealer.seal_block(3, b"hello");
        let opener = PartCipher::open(&key, &salt).unwrap();
        assert_eq!(opener.open_block(3, &sealed).unwrap(), b"hello");
        assert!(matches!(opener.open_block(4, &sealed), Err(Error::Corrupt)));
        sealed[0] ^= 1;
        assert!(matches!(opener.open_block(3, &sealed), Err(Error::Corrupt)));
    }

    #[test]
    fn sealed_size_counts_one_tag_per_block() {
        assert_eq!(sealed_size(0), 0);
        assert_eq!(sealed_size(1), 17);
        assert_eq!(sealed_size(BLOCK as u64), SEALED_BLOCK as u64);
        assert_eq!(sealed_size(BLOCK as u64 + 1), SEALED_BLOCK as u64 + 17);
    }
}
