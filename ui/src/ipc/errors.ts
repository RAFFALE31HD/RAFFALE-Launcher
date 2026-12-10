import type { TFunction } from "i18next";

import type { ErrorCode } from "./generated/ErrorCode";
import type { IpcError } from "./generated/IpcError";

const ERROR_CODES = [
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
  "access_origin_invalid",
  "access_session_required",
  "access_proof_invalid",
  "access_resource_unavailable",
  "access_view_changed",
  "access_rate_limited",
  "access_service_unavailable",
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
  "modpack_unmanaged_conflict",
  "modpack_confirmation_expired",
  "modpack_retention_failed",
  "launch_selection_stale",
  "launch_busy",
  "launch_recovery_blocked",
  "launch_xuid_unavailable",
  "launch_configuration_invalid",
  "launch_spawn_failed",
  "launch_abnormal_exit",
  "launch_diagnostic_unavailable",
] as const satisfies readonly ErrorCode[];

// Compile-time guard: a code added in the core but missing above fails `tsc`.
type MissingCodes = Exclude<ErrorCode, (typeof ERROR_CODES)[number]>;
export const ALL_ERROR_CODES_LISTED: [MissingCodes] extends [never] ? true : never = true;

/** French message of an IPC error (FR-010). The switch is exhaustive: a new code fails `tsc`. */
export function errorMessage(t: TFunction, error: IpcError, params: Record<string, string>): string {
  switch (error.code) {
    case "memory_out_of_range":
      return t("errors.memory_out_of_range");
    case "data_dir_same":
      return t("errors.data_dir_same");
    case "data_dir_nested":
      return t("errors.data_dir_nested");
    case "data_dir_not_empty":
      return t("errors.data_dir_not_empty");
    case "data_dir_not_writable":
      return t("errors.data_dir_not_writable");
    case "data_dir_insufficient_space":
      return t("errors.data_dir_insufficient_space", {
        requiredBytes: params["requiredBytes"] ?? "?",
        availableBytes: params["availableBytes"] ?? "?",
      });
    case "data_dir_move_failed":
      return t("errors.data_dir_move_failed");
    case "data_dir_move_in_progress":
      return t("errors.data_dir_move_in_progress");
    case "data_dir_state_invalid":
      return t("errors.data_dir_state_invalid");
    case "social_link_unknown":
      return t("errors.social_link_unknown");
    case "browser_open_failed":
      return t("errors.browser_open_failed");
    case "logs_folder_open_failed":
      return t("errors.logs_folder_open_failed");
    case "internal":
      return t("errors.internal");
    case "minecraft_java_not_owned":
      return t("errors.minecraft_java_not_owned");
    case "minecraft_profile_missing":
      return t("errors.minecraft_profile_missing");
    case "xbox_parental_consent_required":
      return t("errors.xbox_parental_consent_required");
    case "xbox_region_unavailable":
      return t("errors.xbox_region_unavailable");
    case "xbox_profile_missing":
      return t("errors.xbox_profile_missing");
    case "app_not_approved":
      return t("errors.app_not_approved");
    case "network_unavailable":
      return t("errors.network_unavailable");
    case "client_id_missing":
      return t("errors.client_id_missing");
    case "credential_store_unavailable":
      return t("errors.credential_store_unavailable");
    case "credential_store_restart_required":
      return t("errors.credential_store_restart_required");
    case "account_registry_unavailable":
      return t("errors.account_registry_unavailable");
    case "reauthentication_required":
      return t("errors.reauthentication_required");
    case "account_mismatch":
      return t("errors.account_mismatch");
    case "account_unknown":
      return t("errors.account_unknown");
    case "account_removal_pending":
      return t("errors.account_removal_pending");
    case "auth_attempt_busy":
      return t("errors.auth_attempt_busy");
    case "auth_attempt_unknown":
      return t("errors.auth_attempt_unknown");
    case "auth_device_flow_unavailable":
      return t("errors.auth_device_flow_unavailable");
    case "auth_code_expired":
      return t("errors.auth_code_expired");
    case "auth_provider_denied":
      return t("errors.auth_provider_denied");
    case "auth_provider_unavailable":
      return t("errors.auth_provider_unavailable");
    case "xbox_age_verification_required":
      return t("errors.xbox_age_verification_required");
    case "xbox_curfew":
      return t("errors.xbox_curfew");
    case "catalog_not_configured":
      return t("errors.catalog_not_configured");
    case "catalog_unreachable":
      return t("errors.catalog_unreachable");
    case "catalog_signature_invalid":
      return t("errors.catalog_signature_invalid");
    case "catalog_invalid":
      return t("errors.catalog_invalid");
    case "catalog_revision_conflict":
      return t("errors.catalog_revision_conflict");
    case "catalog_cache_unavailable":
      return t("errors.catalog_cache_unavailable");
    case "catalog_schema_unsupported":
      return params["direction"] === "newer" ? t("errors.catalog_update_required") : t("errors.catalog_schema_unsupported");
    case "manifest_schema_unsupported":
      return params["direction"] === "newer" ? t("errors.catalog_update_required") : t("errors.manifest_schema_unsupported");
    case "manifest_unreachable":
      return t("errors.manifest_unreachable");
    case "manifest_hash_mismatch":
      return t("errors.manifest_hash_mismatch");
    case "manifest_identity_mismatch":
      return t("errors.manifest_identity_mismatch");
    case "manifest_invalid":
      return t("errors.manifest_invalid");
    case "manifest_hash_missing":
      return t("errors.manifest_hash_missing");
    case "manifest_hash_invalid":
      return t("errors.manifest_hash_invalid");
    case "manifest_unsafe_path":
      return t("errors.manifest_unsafe_path");
    case "manifest_disallowed_origin":
      return t("errors.manifest_disallowed_origin");
    case "catalog_restricted_content":
      return t("errors.catalog_restricted_content");
    case "manifest_restricted_content":
      return t("errors.manifest_restricted_content");
    case "catalog_pack_unknown":
      return t("errors.catalog_pack_unknown");
    case "catalog_publication_changed":
      return t("errors.catalog_publication_changed");
    case "catalog_option_invalid":
      return t("errors.catalog_option_invalid");
    case "catalog_preferences_unavailable":
      return t("errors.catalog_preferences_unavailable");
    case "access_origin_invalid":
    case "access_session_required":
    case "access_proof_invalid":
    case "access_resource_unavailable":
    case "access_view_changed":
    case "access_rate_limited":
    case "access_service_unavailable":
      return t(`errors.${error.code}`);
    case "install_target_changed":
      return t("errors.install_target_changed");
    case "install_target_unavailable":
      return t("errors.install_target_unavailable");
    case "install_platform_unsupported":
      return t("errors.install_platform_unsupported");
    case "install_java_unavailable":
      return t("errors.install_java_unavailable");
    case "install_processor_isolation_unavailable":
      return t("errors.install_processor_isolation_unavailable");
    case "install_reference_unavailable":
      return t("errors.install_reference_unavailable");
    case "install_network_unavailable":
      return t("errors.install_network_unavailable");
    case "install_source_unavailable":
      return t("errors.install_source_unavailable");
    case "install_disk_full":
      return t("errors.install_disk_full");
    case "install_data_unavailable":
      return t("errors.install_data_unavailable");
    case "install_busy":
      return t("errors.install_busy");
    case "install_operation_unknown":
      return t("errors.install_operation_unknown");
    case "install_integrity_failed":
      return t("errors.install_integrity_failed");
    case "install_metadata_invalid":
      return t("errors.install_metadata_invalid");
    case "install_processor_failed":
      return t("errors.install_processor_failed");
    case "modpack_unmanaged_conflict":
      return params.relativePath
        ? t("errors.modpack_unmanaged_conflict_path", { path: params.relativePath })
        : t("errors.modpack_unmanaged_conflict");
    case "modpack_confirmation_expired":
      return t("errors.modpack_confirmation_expired");
    case "modpack_retention_failed":
      return t("errors.modpack_retention_failed");
    case "launch_selection_stale":
    case "launch_busy":
    case "launch_recovery_blocked":
    case "launch_xuid_unavailable":
      return t("errors.launch_xuid_unavailable");
    case "launch_configuration_invalid":
    case "launch_spawn_failed":
    case "launch_abnormal_exit":
    case "launch_diagnostic_unavailable":
      return t(`errors.${error.code}`);
    default: {
      const unreachable: never = error.code;
      return unreachable;
    }
  }
}

/** Error thrown by every IPC wrapper; carries the stable `{ code, params }` from the core. */
export class LauncherError extends Error {
  readonly ipc: IpcError;

  constructor(ipc: IpcError) {
    super(ipc.code);
    this.name = "LauncherError";
    this.ipc = ipc;
  }
}

function isErrorCode(value: unknown): value is ErrorCode {
  return typeof value === "string" && (ERROR_CODES as readonly string[]).includes(value);
}

/** Normalize anything rejected by `invoke` into a LauncherError (unknown shapes → `internal`). */
export function toLauncherError(raw: unknown): LauncherError {
  if (raw instanceof LauncherError) {
    return raw;
  }
  if (typeof raw === "object" && raw !== null && "code" in raw && isErrorCode(raw.code)) {
    const params: Record<string, string> = {};
    if ("params" in raw && typeof raw.params === "object" && raw.params !== null) {
      for (const [key, value] of Object.entries(raw.params)) {
        if (typeof value === "string") {
          params[key] = value;
        }
      }
    }
    return new LauncherError({ code: raw.code, params });
  }
  return new LauncherError({ code: "internal", params: {} });
}
