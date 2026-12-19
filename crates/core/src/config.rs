//! Settings (plain JSON) and account secrets (encrypted by Windows for the current user).

use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::{Error, Result, index::write_atomic, remote::ChatRef, telegram::SavedSession};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub letter: char,
    pub auto_mount: bool,
    /// Copy to local disk first and upload in the background. Needed to edit files in place.
    pub disk_cache: bool,
    pub disk_cache_gb: u32,
    pub preview_cache_mb: u32,
    /// Give every top-level folder its own private channel.
    pub folder_channels: bool,
    /// `None` imports only when asked.
    pub import_every_minutes: Option<u32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            letter: 'T',
            auto_mount: true,
            disk_cache: false,
            disk_cache_gb: 10,
            preview_cache_mb: 512,
            folder_channels: true,
            import_every_minutes: Some(30),
        }
    }
}

impl Settings {
    pub fn validated(mut self) -> Result<Self> {
        self.letter = self.letter.to_ascii_uppercase();
        if !('D'..='Z').contains(&self.letter) {
            return Err(Error::Invalid("Choose a drive letter from D to Z.".into()));
        }
        self.disk_cache_gb = self.disk_cache_gb.clamp(1, 500);
        self.preview_cache_mb = self.preview_cache_mb.min(10 * 1024);
        self.import_every_minutes = self.import_every_minutes.map(|m| m.clamp(5, 24 * 60));
        Ok(self)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ApiKey {
    pub id: i32,
    pub hash: String,
}

impl ApiKey {
    pub fn parse(id: &str, hash: &str) -> Result<Self> {
        let id =
            id.trim().parse::<i32>().ok().filter(|id| *id > 0).ok_or_else(|| {
                Error::Invalid("The API ID is a number, for example 1234567.".into())
            })?;
        let hash = hash.trim().to_ascii_lowercase();
        if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Invalid(
                "The API hash is 32 characters long and uses only 0-9 and a-f.".into(),
            ));
        }
        Ok(Self { id, hash })
    }
}

/// Everything that must not be readable by other users of this computer.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub api: Option<ApiKey>,
    /// Whose index is stored on this computer.
    pub user_id: Option<i64>,
    pub session: Option<SavedSession>,
    pub master_key: Option<String>,
    pub main_channel: Option<ChatRef>,
    /// Message id of the newest index this computer has seen.
    pub index_msg: i32,
    /// The local index has changes that were not uploaded yet.
    pub index_dirty: bool,
}

pub struct Store {
    settings_file: PathBuf,
    account_file: PathBuf,
    settings: Mutex<Settings>,
    account: Mutex<Account>,
}

impl Store {
    pub fn open(dir: &Path) -> Self {
        let settings_file = dir.join("settings.json");
        let account_file = dir.join("account.bin");
        let settings = std::fs::read(&settings_file)
            .ok()
            .and_then(|data| serde_json::from_slice::<Settings>(&data).ok())
            .and_then(|s| s.validated().ok())
            .unwrap_or_default();
        let account = load_account(&account_file);
        Self {
            settings_file,
            account_file,
            settings: Mutex::new(settings),
            account: Mutex::new(account),
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().clone()
    }

    pub fn set_settings(&self, new: Settings) -> Result<Settings> {
        let new = new.validated()?;
        write_atomic(&self.settings_file, &serde_json::to_vec_pretty(&new)?)?;
        *self.settings.lock() = new.clone();
        Ok(new)
    }

    pub fn account(&self) -> Account {
        self.account.lock().clone()
    }

    /// Keeps only the API key. Writes twice so that the backup holds no old session either.
    pub fn forget_account(&self, api: &ApiKey) -> Result<()> {
        for _ in 0..2 {
            self.update_account(|a| {
                *a = Account { api: Some(api.clone()), ..Account::default() };
            })?;
        }
        Ok(())
    }

    /// Deletes everything and returns to the defaults. A file that cannot be deleted is left for
    /// the caller, who removes the whole folder.
    pub fn reset(&self) {
        let (mut settings, mut account) = (self.settings.lock(), self.account.lock());
        for file in [&self.settings_file, &self.account_file] {
            for path in [file.clone(), file.with_extension("bak"), file.with_extension("tmp")] {
                let _ = std::fs::remove_file(path);
            }
        }
        *settings = Settings::default();
        *account = Account::default();
    }

    pub fn update_account(&self, change: impl FnOnce(&mut Account)) -> Result<()> {
        let mut account = self.account.lock();
        change(&mut account);
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(&*account)?);
        write_atomic(&self.account_file, &protect::seal(&plain)?)
    }
}

fn load_account(file: &Path) -> Account {
    for path in [file.to_path_buf(), file.with_extension("bak")] {
        let Ok(sealed) = std::fs::read(&path) else { continue };
        match protect::open(&sealed).and_then(|plain| Ok(serde_json::from_slice(&plain)?)) {
            Ok(account) => return account,
            Err(e) => tracing::warn!("{} could not be opened: {e}", path.display()),
        }
    }
    Account::default()
}

/// Windows Data Protection API: only the same Windows user can open the result.
#[cfg(windows)]
mod protect {
    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
            },
        },
        core::PCWSTR,
    };
    use zeroize::Zeroizing;

    use crate::{Error, Result};

    pub fn seal(plain: &[u8]) -> Result<Vec<u8>> {
        let input = blob(plain);
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `input` points at `plain`, which outlives the call; Windows allocates `output`.
        unsafe {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(failed)?;
        Ok(take(output))
    }

    pub fn open(sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let input = blob(sealed);
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as in `seal`.
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(failed)?;
        Ok(Zeroizing::new(take(output)))
    }

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() }
    }

    fn take(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: called only with a blob Windows just filled in, and freed exactly once.
        unsafe {
            let data = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(blob.pbData.cast())));
            data
        }
    }

    fn failed(e: windows::core::Error) -> Error {
        Error::Io(std::io::Error::other(e))
    }
}

#[cfg(not(windows))]
mod protect {
    use zeroize::Zeroizing;

    use crate::{Error, Result};

    pub fn seal(_: &[u8]) -> Result<Vec<u8>> {
        Err(Error::Invalid("T2Drive can only store accounts on Windows.".into()))
    }

    pub fn open(_: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        Err(Error::Invalid("T2Drive can only store accounts on Windows.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_keys_are_checked_before_use() {
        assert!(ApiKey::parse(" 12345 ", &"AB".repeat(16)).is_ok());
        assert!(ApiKey::parse("12x", &"ab".repeat(16)).is_err());
        assert!(ApiKey::parse("12345", "abc").is_err());
    }

    #[test]
    fn settings_are_kept_within_limits() {
        let odd = Settings { letter: 't', disk_cache_gb: 0, ..Settings::default() };
        let fixed = odd.validated().unwrap();
        assert_eq!((fixed.letter, fixed.disk_cache_gb), ('T', 1));
        assert!(Settings { letter: 'C', ..Settings::default() }.validated().is_err());
    }

    #[cfg(windows)]
    #[test]
    fn secrets_are_unreadable_on_disk_and_survive_damage() {
        let dir = tempfile::tempdir().unwrap();
        let hash = "ab".repeat(16);
        let store = Store::open(dir.path());
        let api = Some(ApiKey { id: 7, hash: hash.clone() });
        store.update_account(|a| a.api = api).unwrap();
        store.update_account(|a| a.index_msg = 5).unwrap();

        let file = dir.path().join("account.bin");
        let raw = std::fs::read(&file).unwrap();
        assert!(!raw.windows(hash.len()).any(|w| w == hash.as_bytes()));
        assert_eq!(Store::open(dir.path()).account().index_msg, 5);

        std::fs::write(&file, b"damaged").unwrap();
        assert_eq!(Store::open(dir.path()).account().api.unwrap().id, 7);
    }
}
