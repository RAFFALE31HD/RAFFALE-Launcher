//! Launch failures projected as stable IPC issues.

use std::collections::BTreeMap;

use crate::error::{ErrorCode, IpcError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{code}")]
pub struct LaunchError {
    pub code: ErrorCode,
}

impl LaunchError {
    pub fn to_ipc(self) -> IpcError {
        IpcError {
            code: self.code,
            params: BTreeMap::new(),
        }
    }
}

impl From<ErrorCode> for LaunchError {
    fn from(code: ErrorCode) -> Self {
        Self { code }
    }
}
