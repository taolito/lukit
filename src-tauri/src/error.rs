use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LukitError {
    #[error("Failed to acquire internal state lock")]
    StateLock,

    #[error("Main launcher window not found")]
    WindowNotFound,

    #[error("Item not found: {0}")]
    ItemNotFound(String),

    #[error("Unable to resolve user home directory")]
    HomeDirNotFound,

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Cache serialization error: {0}")]
    CacheCodec(#[from] bincode::Error),

    #[error("Failed to launch application '{exec}': {reason}")]
    LaunchFailed { exec: String, reason: String },

    #[error("Window operation failed: {0}")]
    WindowOp(#[from] tauri::Error),
}

impl Serialize for LukitError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

pub type LukitResult<T> = Result<T, LukitError>;
