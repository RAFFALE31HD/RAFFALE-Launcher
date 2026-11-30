//! Types crossing the IPC boundary. Each one derives `ts_rs::TS` with `#[ts(export)]`; running
//! the core tests writes them to `ui/src/ipc/generated/` (`.cargo/config.toml`, research R2).

use serde::Serialize;
use ts_rs::TS;

pub use crate::error::{ErrorCode, IpcError};

/// `app_info` result (contracts/ipc.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppInfo {
    pub version: String,
}

impl AppInfo {
    pub fn new(version: &str) -> Self {
        Self {
            version: version.to_owned(),
        }
    }
}
