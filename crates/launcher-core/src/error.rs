//! Core errors and their stable IPC representation (contracts/ipc.md "Error codes").

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::launch::error::LaunchError;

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
    MinecraftJavaNotOwned,
    MinecraftProfileMissing,
    XboxParentalConsentRequired,
    XboxRegionUnavailable,
    XboxProfileMissing,
    AppNotApproved,
    NetworkUnavailable,
    ClientIdMissing,
    CredentialStoreUnavailable,
    CredentialStoreRestartRequired,
    AccountRegistryUnavailable,
    ReauthenticationRequired,
    AccountMismatch,
    AccountUnknown,
    AccountRemovalPending,
    AuthAttemptBusy,
    AuthAttemptUnknown,
    AuthDeviceFlowUnavailable,
    AuthCodeExpired,
    AuthProviderDenied,
    AuthProviderUnavailable,
    XboxAgeVerificationRequired,
    XboxCurfew,
    CatalogNotConfigured,
    CatalogUnreachable,
    CatalogSignatureInvalid,
    CatalogInvalid,
    CatalogRevisionConflict,
    CatalogCacheUnavailable,
    CatalogSchemaUnsupported,
    ManifestSchemaUnsupported,
    ManifestUnreachable,
    ManifestHashMismatch,
    ManifestIdentityMismatch,
    ManifestInvalid,
    ManifestHashMissing,
    ManifestHashInvalid,
    ManifestUnsafePath,
    ManifestDisallowedOrigin,
    CatalogRestrictedContent,
    ManifestRestrictedContent,
    CatalogPackUnknown,
    CatalogPublicationChanged,
    CatalogOptionInvalid,
    CatalogPreferencesUnavailable,
    InstallTargetChanged,
    InstallTargetUnavailable,
    InstallPlatformUnsupported,
    InstallJavaUnavailable,
    InstallProcessorIsolationUnavailable,
    InstallReferenceUnavailable,
    InstallNetworkUnavailable,
    InstallSourceUnavailable,
    InstallDiskFull,
    InstallDataUnavailable,
    InstallBusy,
    InstallOperationUnknown,
    InstallIntegrityFailed,
    InstallMetadataInvalid,
    InstallProcessorFailed,
    ModpackRetentionFailed,
    ModpackConfirmationExpired,
    ModpackUnmanagedConflict,
    LaunchSelectionStale,
    LaunchBusy,
    LaunchRecoveryBlocked,
    LaunchXuidUnavailable,
    LaunchConfigurationInvalid,
    LaunchSpawnFailed,
    LaunchAbnormalExit,
    LaunchDiagnosticUnavailable,
    AccessOriginInvalid,
    AccessSessionRequired,
    AccessProofInvalid,
    AccessResourceUnavailable,
    AccessViewChanged,
    AccessRateLimited,
    AccessServiceUnavailable,
}

/// Safe core failures for restricted access. The desktop integration maps these to IPC errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AccessError {
    #[error("{}", .0.as_str())]
    Account(ErrorCode),
    #[error("access_origin_invalid")]
    OriginInvalid,
    #[error("access_session_required")]
    SessionRequired,
    #[error("access_proof_invalid")]
    ProofInvalid,
    #[error("access_resource_unavailable")]
    ResourceUnavailable,
    #[error("access_view_changed")]
    ViewChanged,
    #[error("access_rate_limited")]
    RateLimited,
    #[error("access_service_unavailable")]
    ServiceUnavailable,
}

impl From<ErrorCode> for AccessError {
    fn from(code: ErrorCode) -> Self {
        Self::Account(code)
    }
}

impl AccessError {
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::Account(code) => code,
            Self::OriginInvalid => ErrorCode::AccessOriginInvalid,
            Self::SessionRequired => ErrorCode::AccessSessionRequired,
            Self::ProofInvalid => ErrorCode::AccessProofInvalid,
            Self::ResourceUnavailable => ErrorCode::AccessResourceUnavailable,
            Self::ViewChanged => ErrorCode::AccessViewChanged,
            Self::RateLimited => ErrorCode::AccessRateLimited,
            Self::ServiceUnavailable => ErrorCode::AccessServiceUnavailable,
        }
    }

    pub fn as_str(self) -> &'static str {
        self.code().as_str()
    }
}

/// Serializable error crossing the IPC boundary: `{ code, params }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct IpcError {
    pub code: ErrorCode,
    pub params: BTreeMap<String, String>,
}

/// Whether the authored format predates or postdates this launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatDirection {
    Older,
    Newer,
}

/// A catalog failure carries only stable diagnostic data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{code}")]
pub struct CatalogIssue {
    pub code: ErrorCode,
    direction: Option<FormatDirection>,
}

impl CatalogIssue {
    pub fn unsupported(code: ErrorCode, direction: FormatDirection) -> Self {
        Self {
            code,
            direction: Some(direction),
        }
    }

    pub fn to_ipc(self) -> IpcError {
        let mut params = BTreeMap::new();
        if let Some(direction) = self.direction {
            let value = match direction {
                FormatDirection::Older => "older",
                FormatDirection::Newer => "newer",
            };
            params.insert("direction".into(), value.into());
        }
        IpcError {
            code: self.code,
            params,
        }
    }
}

impl From<ErrorCode> for CatalogIssue {
    fn from(code: ErrorCode) -> Self {
        Self {
            code,
            direction: None,
        }
    }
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
    #[error("account operation failed: {0}")]
    Account(ErrorCode),
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

impl ErrorCode {
    pub const ALL: [Self; 91] = [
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
        Self::MinecraftJavaNotOwned,
        Self::MinecraftProfileMissing,
        Self::XboxParentalConsentRequired,
        Self::XboxRegionUnavailable,
        Self::XboxProfileMissing,
        Self::AppNotApproved,
        Self::NetworkUnavailable,
        Self::ClientIdMissing,
        Self::CredentialStoreUnavailable,
        Self::CredentialStoreRestartRequired,
        Self::AccountRegistryUnavailable,
        Self::ReauthenticationRequired,
        Self::AccountMismatch,
        Self::AccountUnknown,
        Self::AccountRemovalPending,
        Self::AuthAttemptBusy,
        Self::AuthAttemptUnknown,
        Self::AuthDeviceFlowUnavailable,
        Self::AuthCodeExpired,
        Self::AuthProviderDenied,
        Self::AuthProviderUnavailable,
        Self::XboxAgeVerificationRequired,
        Self::XboxCurfew,
        Self::CatalogNotConfigured,
        Self::CatalogUnreachable,
        Self::CatalogSignatureInvalid,
        Self::CatalogInvalid,
        Self::CatalogRevisionConflict,
        Self::CatalogCacheUnavailable,
        Self::CatalogSchemaUnsupported,
        Self::ManifestSchemaUnsupported,
        Self::ManifestUnreachable,
        Self::ManifestHashMismatch,
        Self::ManifestIdentityMismatch,
        Self::ManifestInvalid,
        Self::ManifestHashMissing,
        Self::ManifestHashInvalid,
        Self::ManifestUnsafePath,
        Self::ManifestDisallowedOrigin,
        Self::CatalogRestrictedContent,
        Self::ManifestRestrictedContent,
        Self::CatalogPackUnknown,
        Self::CatalogPublicationChanged,
        Self::CatalogOptionInvalid,
        Self::CatalogPreferencesUnavailable,
        Self::InstallTargetChanged,
        Self::InstallTargetUnavailable,
        Self::InstallPlatformUnsupported,
        Self::InstallJavaUnavailable,
        Self::InstallProcessorIsolationUnavailable,
        Self::InstallReferenceUnavailable,
        Self::InstallNetworkUnavailable,
        Self::InstallSourceUnavailable,
        Self::InstallDiskFull,
        Self::InstallDataUnavailable,
        Self::InstallBusy,
        Self::InstallOperationUnknown,
        Self::InstallIntegrityFailed,
        Self::InstallMetadataInvalid,
        Self::InstallProcessorFailed,
        Self::ModpackRetentionFailed,
        Self::ModpackConfirmationExpired,
        Self::ModpackUnmanagedConflict,
        Self::LaunchSelectionStale,
        Self::LaunchBusy,
        Self::LaunchRecoveryBlocked,
        Self::LaunchXuidUnavailable,
        Self::LaunchConfigurationInvalid,
        Self::LaunchSpawnFailed,
        Self::LaunchAbnormalExit,
        Self::LaunchDiagnosticUnavailable,
        Self::AccessOriginInvalid,
        Self::AccessSessionRequired,
        Self::AccessProofInvalid,
        Self::AccessResourceUnavailable,
        Self::AccessViewChanged,
        Self::AccessRateLimited,
        Self::AccessServiceUnavailable,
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
            Self::MinecraftJavaNotOwned => "minecraft_java_not_owned",
            Self::MinecraftProfileMissing => "minecraft_profile_missing",
            Self::XboxParentalConsentRequired => "xbox_parental_consent_required",
            Self::XboxRegionUnavailable => "xbox_region_unavailable",
            Self::XboxProfileMissing => "xbox_profile_missing",
            Self::AppNotApproved => "app_not_approved",
            Self::NetworkUnavailable => "network_unavailable",
            Self::ClientIdMissing => "client_id_missing",
            Self::CredentialStoreUnavailable => "credential_store_unavailable",
            Self::CredentialStoreRestartRequired => "credential_store_restart_required",
            Self::AccountRegistryUnavailable => "account_registry_unavailable",
            Self::ReauthenticationRequired => "reauthentication_required",
            Self::AccountMismatch => "account_mismatch",
            Self::AccountUnknown => "account_unknown",
            Self::AccountRemovalPending => "account_removal_pending",
            Self::AuthAttemptBusy => "auth_attempt_busy",
            Self::AuthAttemptUnknown => "auth_attempt_unknown",
            Self::AuthDeviceFlowUnavailable => "auth_device_flow_unavailable",
            Self::AuthCodeExpired => "auth_code_expired",
            Self::AuthProviderDenied => "auth_provider_denied",
            Self::AuthProviderUnavailable => "auth_provider_unavailable",
            Self::XboxAgeVerificationRequired => "xbox_age_verification_required",
            Self::XboxCurfew => "xbox_curfew",
            Self::CatalogNotConfigured => "catalog_not_configured",
            Self::CatalogUnreachable => "catalog_unreachable",
            Self::CatalogSignatureInvalid => "catalog_signature_invalid",
            Self::CatalogInvalid => "catalog_invalid",
            Self::CatalogRevisionConflict => "catalog_revision_conflict",
            Self::CatalogCacheUnavailable => "catalog_cache_unavailable",
            Self::CatalogSchemaUnsupported => "catalog_schema_unsupported",
            Self::ManifestSchemaUnsupported => "manifest_schema_unsupported",
            Self::ManifestUnreachable => "manifest_unreachable",
            Self::ManifestHashMismatch => "manifest_hash_mismatch",
            Self::ManifestIdentityMismatch => "manifest_identity_mismatch",
            Self::ManifestInvalid => "manifest_invalid",
            Self::ManifestHashMissing => "manifest_hash_missing",
            Self::ManifestHashInvalid => "manifest_hash_invalid",
            Self::ManifestUnsafePath => "manifest_unsafe_path",
            Self::ManifestDisallowedOrigin => "manifest_disallowed_origin",
            Self::CatalogRestrictedContent => "catalog_restricted_content",
            Self::ManifestRestrictedContent => "manifest_restricted_content",
            Self::CatalogPackUnknown => "catalog_pack_unknown",
            Self::CatalogPublicationChanged => "catalog_publication_changed",
            Self::CatalogOptionInvalid => "catalog_option_invalid",
            Self::CatalogPreferencesUnavailable => "catalog_preferences_unavailable",
            Self::InstallTargetChanged => "install_target_changed",
            Self::InstallTargetUnavailable => "install_target_unavailable",
            Self::InstallPlatformUnsupported => "install_platform_unsupported",
            Self::InstallJavaUnavailable => "install_java_unavailable",
            Self::InstallProcessorIsolationUnavailable => "install_processor_isolation_unavailable",
            Self::InstallReferenceUnavailable => "install_reference_unavailable",
            Self::InstallNetworkUnavailable => "install_network_unavailable",
            Self::InstallSourceUnavailable => "install_source_unavailable",
            Self::InstallDiskFull => "install_disk_full",
            Self::InstallDataUnavailable => "install_data_unavailable",
            Self::InstallBusy => "install_busy",
            Self::InstallOperationUnknown => "install_operation_unknown",
            Self::InstallIntegrityFailed => "install_integrity_failed",
            Self::InstallMetadataInvalid => "install_metadata_invalid",
            Self::InstallProcessorFailed => "install_processor_failed",
            Self::ModpackRetentionFailed => "modpack_retention_failed",
            Self::ModpackConfirmationExpired => "modpack_confirmation_expired",
            Self::ModpackUnmanagedConflict => "modpack_unmanaged_conflict",
            Self::LaunchSelectionStale => "launch_selection_stale",
            Self::LaunchBusy => "launch_busy",
            Self::LaunchRecoveryBlocked => "launch_recovery_blocked",
            Self::LaunchXuidUnavailable => "launch_xuid_unavailable",
            Self::LaunchConfigurationInvalid => "launch_configuration_invalid",
            Self::LaunchSpawnFailed => "launch_spawn_failed",
            Self::LaunchAbnormalExit => "launch_abnormal_exit",
            Self::LaunchDiagnosticUnavailable => "launch_diagnostic_unavailable",
            Self::AccessOriginInvalid => "access_origin_invalid",
            Self::AccessSessionRequired => "access_session_required",
            Self::AccessProofInvalid => "access_proof_invalid",
            Self::AccessResourceUnavailable => "access_resource_unavailable",
            Self::AccessViewChanged => "access_view_changed",
            Self::AccessRateLimited => "access_rate_limited",
            Self::AccessServiceUnavailable => "access_service_unavailable",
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
            Self::Account(code) => *code,
            Self::Launch(error) => error.code,
            Self::PathsUnavailable | Self::Io(_) | Self::Json(_) => ErrorCode::Internal,
        }
    }

    /// IPC form: only parameters the UI needs (contracts/ipc.md); details stay in the log.
    pub fn to_ipc(&self) -> IpcError {
        let mut params = BTreeMap::new();
        match self {
            Self::Launch(error) => return error.to_ipc(),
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

    /// Stable error codes in feature IPC contracts, in declaration order.
    const CONTRACT_CODES: [&str; 91] = [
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
        "minecraft_java_not_owned",
        "minecraft_profile_missing",
        "xbox_parental_consent_required",
        "xbox_region_unavailable",
        "xbox_profile_missing",
        "app_not_approved",
        "network_unavailable",
        "client_id_missing",
        "credential_store_unavailable",
        "credential_store_restart_required",
        "account_registry_unavailable",
        "reauthentication_required",
        "account_mismatch",
        "account_unknown",
        "account_removal_pending",
        "auth_attempt_busy",
        "auth_attempt_unknown",
        "auth_device_flow_unavailable",
        "auth_code_expired",
        "auth_provider_denied",
        "auth_provider_unavailable",
        "xbox_age_verification_required",
        "xbox_curfew",
        "catalog_not_configured",
        "catalog_unreachable",
        "catalog_signature_invalid",
        "catalog_invalid",
        "catalog_revision_conflict",
        "catalog_cache_unavailable",
        "catalog_schema_unsupported",
        "manifest_schema_unsupported",
        "manifest_unreachable",
        "manifest_hash_mismatch",
        "manifest_identity_mismatch",
        "manifest_invalid",
        "manifest_hash_missing",
        "manifest_hash_invalid",
        "manifest_unsafe_path",
        "manifest_disallowed_origin",
        "catalog_restricted_content",
        "manifest_restricted_content",
        "catalog_pack_unknown",
        "catalog_publication_changed",
        "catalog_option_invalid",
        "catalog_preferences_unavailable",
        "install_target_changed",
        "install_target_unavailable",
        "install_platform_unsupported",
        "install_java_unavailable",
        "install_processor_isolation_unavailable",
        "install_reference_unavailable",
        "install_network_unavailable",
        "install_source_unavailable",
        "install_disk_full",
        "install_data_unavailable",
        "install_busy",
        "install_operation_unknown",
        "install_integrity_failed",
        "install_metadata_invalid",
        "install_processor_failed",
        "modpack_retention_failed",
        "modpack_confirmation_expired",
        "modpack_unmanaged_conflict",
        "launch_selection_stale",
        "launch_busy",
        "launch_recovery_blocked",
        "launch_xuid_unavailable",
        "launch_configuration_invalid",
        "launch_spawn_failed",
        "launch_abnormal_exit",
        "launch_diagnostic_unavailable",
        "access_origin_invalid",
        "access_session_required",
        "access_proof_invalid",
        "access_resource_unavailable",
        "access_view_changed",
        "access_rate_limited",
        "access_service_unavailable",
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
