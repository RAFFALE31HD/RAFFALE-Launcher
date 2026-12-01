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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CatalogFreshness {
    Unavailable,
    Cached,
    Fresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum LocalState {
    NotInstalled,
    UpToDate,
    UpdateAvailable,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PackCard {
    pub id: String,
    pub name: String,
    pub description: String,
    pub minecraft_version: String,
    pub loader: String,
    pub current_version: String,
    pub has_cover: bool,
    pub local_state: LocalState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CatalogView {
    #[ts(type = "number")]
    pub snapshot_revision: u64,
    #[ts(type = "number | null")]
    pub publication_revision: Option<u64>,
    pub freshness: CatalogFreshness,
    pub refreshing: bool,
    pub issue: Option<IpcError>,
    pub cards: Vec<PackCard>,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CatalogChanged {
    #[ts(type = "number")]
    pub snapshot_revision: u64,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CatalogOperation {
    Refresh,
    PackOptions,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CatalogStep {
    Fetching,
    Verifying,
    Saving,
    Finished,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CatalogProgress {
    #[ts(type = "number")]
    pub snapshot_revision: u64,
    pub operation: CatalogOperation,
    pub pack_id: Option<String>,
    pub step: CatalogStep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PackOption {
    pub item_id: String,
    pub display_path: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PackOptionsView {
    #[ts(type = "number")]
    pub snapshot_revision: u64,
    #[ts(type = "number")]
    pub publication_revision: u64,
    pub pack_id: String,
    pub version: String,
    pub items: Vec<PackOption>,
}
