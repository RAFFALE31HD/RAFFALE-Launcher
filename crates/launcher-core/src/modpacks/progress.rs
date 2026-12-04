//! Snapshots shared with the launcher shell and presentation.

use serde::Serialize;
use ts_rs::TS;

use crate::error::IpcError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ModpackPhase {
    Planning,
    Acquiring,
    PreparingGame,
    Applying,
    Verifying,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ModpackOperationState {
    Running,
    AwaitingConfirmation,
    Cancelling,
    Succeeded,
    Cancelled,
    Failed,
}

impl ModpackOperationState {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Running | Self::AwaitingConfirmation | Self::Cancelling
        )
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModpackConfirmation {
    pub confirmation_id: u32,
    pub affected_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModpackProgress {
    pub operation_id: u32,
    pub pack_id: String,
    pub snapshot_revision: u32,
    pub phase: ModpackPhase,
    pub state: ModpackOperationState,
    pub completed_files: u32,
    pub total_files: Option<u32>,
    #[ts(type = "number")]
    pub completed_bytes: u64,
    #[ts(type = "number | null")]
    pub total_bytes: Option<u64>,
    #[ts(type = "number")]
    pub bytes_per_second: u64,
    pub confirmation: Option<ModpackConfirmation>,
    pub issue: Option<IpcError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ModpackInstanceState {
    Absent,
    Complete,
    Incomplete,
    Removing,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent IPC action permissions"
)]
pub struct ModpackInstanceView {
    pub pack_id: String,
    pub status: ModpackInstanceState,
    #[ts(type = "number | null")]
    pub generation: Option<u64>,
    pub installed_version: Option<String>,
    pub advertised_version: Option<String>,
    pub latest_eligible: bool,
    pub can_resume: bool,
    pub can_repair: bool,
    pub can_remove: bool,
    pub can_open: bool,
    pub operation: Option<ModpackProgress>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModpackOption {
    pub option_id: String,
    pub display_path: String,
    pub enabled: bool,
    pub pending_enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModpackInstanceOptions {
    pub pack_id: String,
    #[ts(type = "number")]
    pub generation: u64,
    pub items: Vec<ModpackOption>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModpackRetainedFolder {
    pub pack_id: String,
    pub retained_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModpackInstances {
    pub instances: Vec<ModpackInstanceView>,
    pub retained_folders: Vec<ModpackRetainedFolder>,
}
