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

    #[error("Invalid plugin identifier: {0}")]
    InvalidPluginId(String),

    #[error("Plugin not found or not enabled: {0}")]
    PluginNotEnabled(String),

    #[error("Permission denied: plugin '{plugin_id}' lacks declared permission '{permission}'")]
    PermissionDenied {
        plugin_id: String,
        permission: String,
    },

    #[error("Unsupported or invalid plugin action: {0}")]
    InvalidPluginAction(String),

    #[error("Clipboard error: {0}")]
    Clipboard(String),

    #[error("Invalid store URL: {0}")]
    InvalidStoreUrl(String),

    #[error("Store source not found: {0}")]
    StoreNotFound(String),

    #[error("SHA-256 checksum mismatch (expected {expected}, actual {actual})")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("Invalid plugin package: {0}")]
    InvalidPluginPackage(String),

    #[error("Invalid hotkey: {0}")]
    InvalidHotkey(String),

    #[error("Crypto error: {0}")]
    CryptoError(String),

    #[error("Plugin '{plugin_id}' sync data ({size} bytes) exceeds max limit ({limit} bytes)")]
    SyncQuotaExceeded {
        plugin_id: String,
        size: usize,
        limit: usize,
    },

    #[error("WebDAV sync error: {0}")]
    SyncError(String),

    #[error("Network request failed: {0}")]
    Network(#[from] reqwest::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Zip extraction error: {0}")]
    Zip(#[from] zip::result::ZipError),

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
