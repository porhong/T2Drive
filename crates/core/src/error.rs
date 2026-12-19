use serde::{Serialize, Serializer, ser::SerializeStruct};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Errors carry a message a person can act on. The UI shows `message` and branches on `code`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Sign in to Telegram first.")]
    NotSignedIn,
    #[error("Add your Telegram API key first.")]
    MissingApiKey,
    #[error("{0}")]
    Invalid(String),
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("{0} already exists.")]
    Exists(String),
    #[error("This file is encrypted. Enter your encryption password in Settings to open it.")]
    Locked,
    #[error("That encryption password is not correct.")]
    WrongPassword,
    #[error("The file is damaged or was changed outside T2Drive.")]
    Corrupt,
    #[error("WinFsp is not installed. Install it to mount the drive.")]
    WinFspMissing,
    #[error("Telegram could not be reached: {0}")]
    Network(String),
    #[error("Telegram asked to wait {0} seconds before trying again.")]
    FloodWait(u32),
    #[error("{0}")]
    Telegram(String),
    #[error("{0}")]
    Mount(String),
    #[error("File error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Saved data could not be read: {0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotSignedIn => "notSignedIn",
            Self::MissingApiKey => "missingApiKey",
            Self::Invalid(_) => "invalid",
            Self::NotFound(_) => "notFound",
            Self::Exists(_) => "exists",
            Self::Locked => "locked",
            Self::WrongPassword => "wrongPassword",
            Self::Corrupt => "corrupt",
            Self::WinFspMissing => "winfspMissing",
            Self::Network(_) => "network",
            Self::FloodWait(_) => "floodWait",
            Self::Telegram(_) => "telegram",
            Self::Mount(_) => "mount",
            Self::Io(_) => "io",
            Self::Json(_) => "json",
        }
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut out = s.serialize_struct("Error", 2)?;
        out.serialize_field("code", self.code())?;
        out.serialize_field("message", &self.to_string())?;
        out.end()
    }
}
