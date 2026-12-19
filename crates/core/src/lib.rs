//! Everything T2Drive does that is not user interface.
//!
//! The crate has no Tauri dependency. Telegram sits behind the [`remote::Remote`] trait, so the
//! index, encryption, upload and WebDAV layers are all tested without an account.

pub mod cache;
pub mod config;
pub mod crypto;
pub mod drive;
pub mod engine;
pub mod error;
pub mod folders;
pub mod import;
pub mod index;
pub mod mount;
pub mod names;
pub mod reader;
pub mod remote;
pub mod telegram;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod transfers;
pub mod upload;
pub mod workspace;

pub use error::{Error, Result};

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
