//! Stable installer diagnostics without paths, process output, or source URLs.

use std::{collections::BTreeMap, io};

use crate::error::{ErrorCode, IpcError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{code}")]
pub struct InstallFailure {
    pub code: ErrorCode,
    retry_x64: bool,
}

impl InstallFailure {
    pub fn storage(error: &io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull => ErrorCode::InstallDiskFull,
            _ => ErrorCode::InstallDataUnavailable,
        }
        .into()
    }

    pub fn acquisition(error: &io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => ErrorCode::InstallSourceUnavailable,
            io::ErrorKind::TimedOut
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset => ErrorCode::InstallNetworkUnavailable,
            io::ErrorKind::InvalidData => ErrorCode::InstallIntegrityFailed,
            io::ErrorKind::StorageFull => ErrorCode::InstallDiskFull,
            _ => ErrorCode::InstallDataUnavailable,
        }
        .into()
    }

    pub(super) fn java_unavailable(retry_x64: bool) -> Self {
        Self {
            code: ErrorCode::InstallJavaUnavailable,
            retry_x64,
        }
    }

    pub fn to_ipc(self) -> IpcError {
        IpcError {
            code: self.code,
            params: if self.retry_x64 {
                BTreeMap::from([("compatibilityMode".into(), "x64_emulation".into())])
            } else {
                BTreeMap::new()
            },
        }
    }
}

impl From<ErrorCode> for InstallFailure {
    fn from(code: ErrorCode) -> Self {
        Self {
            code,
            retry_x64: false,
        }
    }
}
