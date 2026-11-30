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

#[cfg(test)]
mod account_tests {
    use super::*;

    #[test]
    fn empty_attempt_retains_revision() {
        let view = CurrentAttemptView {
            revision: 4,
            attempt: None,
        };
        assert_eq!(
            serde_json::to_value(view).unwrap(),
            serde_json::json!({"revision":4,"attempt":null})
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AccountSessionState {
    Checking,
    Ready,
    Offline,
    ReauthenticationRequired,
    Unavailable,
    RemovalPending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountSummary {
    pub uuid: String,
    pub username: String,
    pub state: AccountSessionState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountsView {
    #[ts(type = "number")]
    pub revision: u64,
    pub active_uuid: Option<String>,
    pub accounts: Vec<AccountSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AttemptPhase {
    BrowserPending,
    FallbackAvailable,
    DevicePending,
    Verifying,
    Committing,
    RegistrationPending,
    Success,
    Failure,
    Expired,
    Cancelled,
}

#[derive(Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DeviceInstructions {
    pub user_code: String,
    pub verification_uri: String,
    #[ts(type = "number")]
    pub expires_at: u64,
}

impl std::fmt::Debug for DeviceInstructions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceInstructions").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AttemptSnapshot {
    pub id: String,
    pub phase: AttemptPhase,
    pub device: Option<DeviceInstructions>,
    pub error: Option<ErrorCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CurrentAttemptView {
    #[ts(type = "number")]
    pub revision: u64,
    pub attempt: Option<AttemptSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AttemptSummary {
    pub id: String,
    pub phase: AttemptPhase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AttemptProgress {
    #[ts(type = "number")]
    pub revision: u64,
    pub attempt: Option<AttemptSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AccountOperation {
    Renewal,
    Removal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AccountStep {
    Checking,
    ContactingProvider,
    SavingSession,
    Ready,
    Offline,
    ReauthenticationRequired,
    Unavailable,
    Removing,
    Removed,
    RemovalPending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AccountProgress {
    pub uuid: String,
    #[ts(type = "number")]
    pub revision: u64,
    pub operation: AccountOperation,
    pub step: AccountStep,
}
