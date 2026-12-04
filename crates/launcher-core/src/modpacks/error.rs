//! Stable diagnostics for modpack operations.

use std::{collections::BTreeMap, io};

use crate::{
    error::{CatalogIssue, ErrorCode, IpcError},
    install::error::InstallFailure,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}")]
pub struct ModpackError {
    pub code: ErrorCode,
    params: BTreeMap<String, String>,
}

impl ModpackError {
    pub fn to_ipc(self) -> IpcError {
        IpcError {
            code: self.code,
            params: self.params,
        }
    }

    pub(super) fn conflict(path: &str) -> Self {
        let mut error = Self::from(ErrorCode::ModpackUnmanagedConflict);
        if let Ok(relative) = super::store::managed_destination(path) {
            error.params.insert("relativePath".to_owned(), relative);
        }
        error
    }

    pub fn storage(error: &io::Error) -> Self {
        InstallFailure::storage(error).into()
    }

    pub fn acquisition(error: &io::Error) -> Self {
        InstallFailure::acquisition(error).into()
    }
}

impl From<ErrorCode> for ModpackError {
    fn from(code: ErrorCode) -> Self {
        Self {
            code,
            params: BTreeMap::new(),
        }
    }
}

impl From<InstallFailure> for ModpackError {
    fn from(error: InstallFailure) -> Self {
        let IpcError { code, params } = error.to_ipc();
        Self { code, params }
    }
}

impl From<CatalogIssue> for ModpackError {
    fn from(error: CatalogIssue) -> Self {
        let IpcError { code, params } = error.to_ipc();
        Self { code, params }
    }
}

impl From<io::Error> for ModpackError {
    fn from(error: io::Error) -> Self {
        Self::storage(&error)
    }
}
