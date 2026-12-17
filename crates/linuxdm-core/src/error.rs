use thiserror::Error;

#[derive(Debug, Error)]
pub enum LinuxDmError {
    #[error("Invalid URL: {0}")]
    InvalidUrl(String),

    #[error("HTTP error ({status}): {message}")]
    HttpStatus { status: u16, message: String },

    #[error("Network error: {0}")]
    Network(#[from] reqwest::Error),

    #[error("Remote file changed on server since last pause ({reason}); restart required")]
    FileChangedOnServer { reason: String },

    #[error("Insufficient disk space: need {required} bytes, only {available} bytes available")]
    InsufficientDiskSpace { required: u64, available: u64 },

    #[error("Disk full while writing download")]
    DiskFull,

    #[error("Checksum mismatch ({algorithm}): expected {expected}, got {actual}")]
    ChecksumMismatch {
        algorithm: String,
        expected: String,
        actual: String,
    },

    #[error("Unsupported checksum algorithm: {0}")]
    UnsupportedChecksum(String),

    #[error("Download not found: {0}")]
    NotFound(i64),

    #[error("Queue not found: {0}")]
    QueueNotFound(i64),

    #[error("Invalid state transition: {0}")]
    InvalidState(String),

    #[error("Path escapes destination directory: {0}")]
    PathTraversal(String),

    #[error("File already exists: {0}")]
    FileAlreadyExists(String),

    #[error("Download paused")]
    Paused,

    #[error("Download cancelled")]
    Cancelled,

    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("IPC error: {0}")]
    Ipc(String),

    #[error("{0}")]
    Unsupported(String),

    #[error("Internal error: {0}")]
    Internal(String),
}

pub type Result<T> = std::result::Result<T, LinuxDmError>;

/// Return true if an OS I/O error represents an out-of-disk-space condition.
pub fn is_disk_full_io(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        e.raw_os_error() == Some(libc::ENOSPC)
    }
    #[cfg(windows)]
    {
        // ERROR_DISK_FULL (112) | ERROR_HANDLE_DISK_FULL (39)
        matches!(e.raw_os_error(), Some(112) | Some(39))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = e;
        false
    }
}

impl LinuxDmError {
    pub fn is_disk_full(&self) -> bool {
        match self {
            LinuxDmError::DiskFull | LinuxDmError::InsufficientDiskSpace { .. } => true,
            LinuxDmError::Io(e) => is_disk_full_io(e),
            _ => false,
        }
    }
}
