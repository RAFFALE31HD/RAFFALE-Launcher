//! Core errors and their stable IPC representation (contracts/ipc.md "Error codes").

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Stable, English, `snake_case` identifier of an error shown to the player (FR-010, FR-010a).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ErrorCode {
    MemoryOutOfRange,
    DataDirSame,
    DataDirNested,
    DataDirNotEmpty,
    DataDirNotWritable,
    DataDirInsufficientSpace,
    DataDirMoveFailed,
    DataDirMoveInProgress,
    DataDirStateInvalid,
    SocialLinkUnknown,
    BrowserOpenFailed,
    LogsFolderOpenFailed,
    Internal,
}

/// Serializable error crossing the IPC boundary: `{ code, params }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct IpcError {
    pub code: ErrorCode,
    pub params: BTreeMap<String, String>,
}

/// Every failure of the core. Messages are English and go to the log only; the player sees the
/// French text mapped from [`ErrorCode`] by the UI.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("memory value {requested_mib} MiB is outside [{min_mib}, {max_mib}] MiB")]
    MemoryOutOfRange {
        requested_mib: u32,
        min_mib: u32,
        max_mib: u32,
    },
    #[error("target data directory is the current one")]
    DataDirSame,
    #[error("target data directory and current one are nested")]
    DataDirNested,
    #[error("target data directory exists and is not empty")]
    DataDirNotEmpty,
    #[error("data directory is not writable: {reason}")]
    DataDirNotWritable { reason: String },
    #[error("not enough free space: {required_bytes} bytes required, {available_bytes} available")]
    DataDirInsufficientSpace {
        required_bytes: u64,
        available_bytes: u64,
    },
    #[error("data directory move failed: {reason}")]
    DataDirMoveFailed { reason: String },
    #[error("a data directory move is already in progress")]
    DataDirMoveInProgress,
    #[error("operation not allowed in the current data directory state")]
    DataDirStateInvalid,
    #[error("unknown social link id {id:?}")]
    SocialLinkUnknown { id: String },
    #[error("could not open {url} in the system browser: {reason}")]
    BrowserOpenFailed { url: String, reason: String },
    #[error("could not open the logs folder: {reason}")]
    LogsFolderOpenFailed { reason: String },
    #[error("operating-system base directories are unavailable")]
    PathsUnavailable,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

impl ErrorCode {
    pub const ALL: [Self; 13] = [
        Self::MemoryOutOfRange,
        Self::DataDirSame,
        Self::DataDirNested,
        Self::DataDirNotEmpty,
        Self::DataDirNotWritable,
        Self::DataDirInsufficientSpace,
        Self::DataDirMoveFailed,
        Self::DataDirMoveInProgress,
        Self::DataDirStateInvalid,
        Self::SocialLinkUnknown,
        Self::BrowserOpenFailed,
        Self::LogsFolderOpenFailed,
        Self::Internal,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::MemoryOutOfRange => "memory_out_of_range",
            Self::DataDirSame => "data_dir_same",
            Self::DataDirNested => "data_dir_nested",
            Self::DataDirNotEmpty => "data_dir_not_empty",
            Self::DataDirNotWritable => "data_dir_not_writable",
            Self::DataDirInsufficientSpace => "data_dir_insufficient_space",
            Self::DataDirMoveFailed => "data_dir_move_failed",
            Self::DataDirMoveInProgress => "data_dir_move_in_progress",
            Self::DataDirStateInvalid => "data_dir_state_invalid",
            Self::SocialLinkUnknown => "social_link_unknown",
            Self::BrowserOpenFailed => "browser_open_failed",
            Self::LogsFolderOpenFailed => "logs_folder_open_failed",
            Self::Internal => "internal",
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl CoreError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::MemoryOutOfRange { .. } => ErrorCode::MemoryOutOfRange,
            Self::DataDirSame => ErrorCode::DataDirSame,
            Self::DataDirNested => ErrorCode::DataDirNested,
            Self::DataDirNotEmpty => ErrorCode::DataDirNotEmpty,
            Self::DataDirNotWritable { .. } => ErrorCode::DataDirNotWritable,
            Self::DataDirInsufficientSpace { .. } => ErrorCode::DataDirInsufficientSpace,
            Self::DataDirMoveFailed { .. } => ErrorCode::DataDirMoveFailed,
            Self::DataDirMoveInProgress => ErrorCode::DataDirMoveInProgress,
            Self::DataDirStateInvalid => ErrorCode::DataDirStateInvalid,
            Self::SocialLinkUnknown { .. } => ErrorCode::SocialLinkUnknown,
            Self::BrowserOpenFailed { .. } => ErrorCode::BrowserOpenFailed,
            Self::LogsFolderOpenFailed { .. } => ErrorCode::LogsFolderOpenFailed,
            Self::PathsUnavailable | Self::Io(_) | Self::Json(_) => ErrorCode::Internal,
        }
    }

    /// IPC form: only parameters the UI needs (contracts/ipc.md); details stay in the log.
    pub fn to_ipc(&self) -> IpcError {
        let mut params = BTreeMap::new();
        match self {
            Self::DataDirInsufficientSpace {
                required_bytes,
                available_bytes,
            } => {
                params.insert("requiredBytes".into(), required_bytes.to_string());
                params.insert("availableBytes".into(), available_bytes.to_string());
            }
            Self::DataDirMoveFailed { reason } => {
                params.insert("reason".into(), reason.clone());
            }
            Self::BrowserOpenFailed { url, .. } => {
                params.insert("url".into(), url.clone());
            }
            _ => {}
        }
        IpcError {
            code: self.code(),
            params,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Must match contracts/ipc.md "Error codes" exactly.
    const CONTRACT_CODES: [&str; 13] = [
        "memory_out_of_range",
        "data_dir_same",
        "data_dir_nested",
        "data_dir_not_empty",
        "data_dir_not_writable",
        "data_dir_insufficient_space",
        "data_dir_move_failed",
        "data_dir_move_in_progress",
        "data_dir_state_invalid",
        "social_link_unknown",
        "browser_open_failed",
        "logs_folder_open_failed",
        "internal",
    ];

    #[test]
    fn code_list_matches_contract() {
        let codes: Vec<&str> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(codes, CONTRACT_CODES);
    }

    #[test]
    fn codes_serialize_as_snake_case_strings() {
        for (code, expected) in ErrorCode::ALL.iter().zip(CONTRACT_CODES) {
            assert_eq!(
                serde_json::to_string(code).unwrap(),
                format!("\"{expected}\"")
            );
        }
    }

    #[test]
    fn insufficient_space_exposes_byte_params() {
        let err = CoreError::DataDirInsufficientSpace {
            required_bytes: 2_000,
            available_bytes: 1_000,
        };
        let json = serde_json::to_value(err.to_ipc()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "code": "data_dir_insufficient_space",
                "params": { "availableBytes": "1000", "requiredBytes": "2000" }
            })
        );
    }

    #[test]
    fn browser_open_failed_exposes_url_only() {
        let err = CoreError::BrowserOpenFailed {
            url: "https://twitch.tv/x".into(),
            reason: "no handler".into(),
        };
        let ipc = err.to_ipc();
        assert_eq!(ipc.code, ErrorCode::BrowserOpenFailed);
        assert_eq!(ipc.params.len(), 1);
        assert_eq!(ipc.params["url"], "https://twitch.tv/x");
    }

    #[test]
    fn io_errors_are_internal_without_details() {
        let err = CoreError::from(std::io::Error::other("disk on fire at /home/jean"));
        let ipc = err.to_ipc();
        assert_eq!(ipc.code, ErrorCode::Internal);
        assert!(ipc.params.is_empty());
    }
}
