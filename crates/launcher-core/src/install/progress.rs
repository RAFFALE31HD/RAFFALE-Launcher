//! Install state snapshots shared by the shell and presentation layer.

use serde::Serialize;
use ts_rs::TS;

use crate::error::IpcError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum InstallPhase {
    Resolving,
    Downloading,
    Verifying,
    Extracting,
    Processing,
    Finalizing,
    Checking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum InstallState {
    Running,
    Cancelling,
    Succeeded,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum InstallReadiness {
    Absent,
    Incomplete,
    Ready,
    NeedsRepair,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InstallProgress {
    pub operation_id: u32,
    pub pack_id: String,
    pub snapshot_revision: u32,
    pub phase: InstallPhase,
    pub state: InstallState,
    pub completed_files: u32,
    pub total_files: Option<u32>,
    #[ts(type = "number")]
    pub completed_bytes: u64,
    #[ts(type = "number | null")]
    pub total_bytes: Option<u64>,
    #[ts(type = "number")]
    pub bytes_per_second: u64,
    pub issue: Option<IpcError>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InstallView {
    pub pack_id: String,
    pub pack_version: Option<String>,
    pub readiness: InstallReadiness,
    pub operation: Option<InstallProgress>,
}
