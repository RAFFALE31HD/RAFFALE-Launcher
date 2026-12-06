//! Root-scoped launch selectors, session transitions, and safe IPC projections.

use oauth2::CsrfToken;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    error::{ErrorCode, IpcError},
    memory::MemoryBounds,
};

use super::error::LaunchError;

/// Identifies one data-root activation, including when a previous root is selected again.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, TS)]
#[ts(export)]
pub struct DataRootRevision(String);

#[expect(
    clippy::new_without_default,
    reason = "root activation must explicitly issue a revision"
)]
impl DataRootRevision {
    pub fn new() -> Self {
        Self(CsrfToken::new_random().secret().clone())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for DataRootRevision {
    type Error = LaunchError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        validate_opaque_id(&value)?;
        Ok(Self(value))
    }
}

impl<'de> Deserialize<'de> for DataRootRevision {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

/// Identifies one game session, independently of the root, account and child.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, TS)]
#[ts(export)]
pub struct SessionId(String);

impl SessionId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SessionId {
    type Error = LaunchError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        validate_opaque_id(&value)?;
        Ok(Self(value))
    }
}

impl<'de> Deserialize<'de> for SessionId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

fn validate_opaque_id(value: &str) -> Result<(), LaunchError> {
    // Keep the same portable marker envelope as the launch recovery record.
    if !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        Ok(())
    } else {
        Err(ErrorCode::LaunchSelectionStale.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct InstanceSelector {
    pub pack_id: String,
    pub data_root_revision: DataRootRevision,
    #[ts(type = "number")]
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct PlaySelector {
    pub instance: InstanceSelector,
    #[ts(type = "number")]
    pub account_selection_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case", tag = "status")]
#[ts(export)]
pub enum LaunchAvailability {
    Available,
    Blocked { issue: IpcError },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InstanceMemoryView {
    pub instance_max_mib: Option<u32>,
    pub global_max_mib: u32,
    pub effective_max_mib: u32,
    pub bounds: MemoryBounds,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LaunchView {
    pub pack_id: String,
    pub data_root_revision: DataRootRevision,
    pub instance_selector: Option<InstanceSelector>,
    pub play_selector: Option<PlaySelector>,
    pub availability: LaunchAvailability,
    pub latest_session: Option<SessionSnapshot>,
    pub memory: Option<InstanceMemoryView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum LaunchStage {
    CheckingInstallation,
    CheckingAccount,
    Starting,
    Running,
    StartFailed,
    ExitedNormally,
    Crashed,
    RecoveryBlocked,
}

impl LaunchStage {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::StartFailed | Self::ExitedNormally | Self::Crashed
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagnosticsAvailability {
    pub console_available: bool,
    pub console_truncated: bool,
    pub report_available: bool,
}

/// The payload of game-launch-changed and the snapshot returned by launch reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SessionSnapshot {
    pub pack_id: String,
    pub data_root_revision: DataRootRevision,
    pub session_id: SessionId,
    pub revision: u32,
    pub stage: LaunchStage,
    pub issue: Option<IpcError>,
    pub diagnostics: DiagnosticsAvailability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionTransition {
    CheckingAccount,
    Starting,
    Running,
    StartFailed(LaunchError),
    ExitedNormally,
    Crashed,
}

/// Tracks one accepted attempt or an unresolved recovery record.
#[derive(Debug)]
pub struct GameSession {
    snapshot: SessionSnapshot,
}

impl GameSession {
    pub fn new(instance: &InstanceSelector) -> Self {
        Self {
            snapshot: SessionSnapshot {
                pack_id: instance.pack_id.clone(),
                data_root_revision: instance.data_root_revision.clone(),
                session_id: SessionId(CsrfToken::new_random().secret().clone()),
                revision: 1,
                stage: LaunchStage::CheckingInstallation,
                issue: None,
                diagnostics: DiagnosticsAvailability::default(),
            },
        }
    }

    /// Project recovered evidence on the current root activation after a restart.
    pub fn recovery_blocked(
        pack_id: String,
        data_root_revision: DataRootRevision,
        session_id: SessionId,
    ) -> Self {
        Self {
            snapshot: SessionSnapshot {
                pack_id,
                data_root_revision,
                session_id,
                revision: 1,
                stage: LaunchStage::RecoveryBlocked,
                issue: Some(LaunchError::from(ErrorCode::LaunchRecoveryBlocked).to_ipc()),
                diagnostics: DiagnosticsAvailability::default(),
            },
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        self.snapshot.clone()
    }

    /// Apply the transition and return whether a new revision should be published.
    pub fn transition(&mut self, transition: SessionTransition) -> bool {
        use LaunchStage as Stage;
        use SessionTransition as Transition;

        let (stage, issue) = match (self.snapshot.stage, transition) {
            (Stage::CheckingInstallation, Transition::CheckingAccount) => {
                (Stage::CheckingAccount, None)
            }
            (Stage::CheckingAccount, Transition::Starting) => (Stage::Starting, None),
            (Stage::Starting, Transition::Running) => (Stage::Running, None),
            (
                Stage::CheckingInstallation | Stage::CheckingAccount | Stage::Starting,
                Transition::StartFailed(error),
            ) => (Stage::StartFailed, Some(error)),
            (Stage::Running, Transition::ExitedNormally) => (Stage::ExitedNormally, None),
            (Stage::Running, Transition::Crashed) => {
                (Stage::Crashed, Some(ErrorCode::LaunchAbnormalExit.into()))
            }
            _ => return false,
        };
        let Some(revision) = self.snapshot.revision.checked_add(1) else {
            return false;
        };
        self.snapshot.stage = stage;
        self.snapshot.issue = issue.map(LaunchError::to_ipc);
        self.snapshot.revision = revision;
        true
    }

    /// Publish changed availability for a spawned session, including after its terminal outcome.
    pub fn update_diagnostics(&mut self, diagnostics: DiagnosticsAvailability) -> bool {
        let stage = self.snapshot.stage;
        if !matches!(
            stage,
            LaunchStage::Running | LaunchStage::ExitedNormally | LaunchStage::Crashed
        ) || (diagnostics.report_available && stage != LaunchStage::Crashed)
            || self.snapshot.diagnostics == diagnostics
        {
            return false;
        }
        let Some(revision) = self.snapshot.revision.checked_add(1) else {
            return false;
        };
        self.snapshot.diagnostics = diagnostics;
        self.snapshot.revision = revision;
        true
    }
}
