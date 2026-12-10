import { type InvokeArgs, invoke } from "@tauri-apps/api/core";

import { toLauncherError } from "./errors";
import type { GameWindowBehavior } from "./generated/GameWindowBehavior";
import type { InstanceMemoryView } from "./generated/InstanceMemoryView";
import type { InstanceSelector } from "./generated/InstanceSelector";
import type { LaunchView } from "./generated/LaunchView";
import type { PlaySelector } from "./generated/PlaySelector";
import type { SessionSnapshot } from "./generated/SessionSnapshot";
import type { ConsolePage } from "./generated/ConsolePage";
import type { ReportPage } from "./generated/ReportPage";
import type { SessionId } from "./generated/SessionId";
import type { CompatibilityMode } from "./generated/CompatibilityMode";
import type { InstallProgress } from "./generated/InstallProgress";
import type { ModpackInstanceOptions } from "./generated/ModpackInstanceOptions";
import type { ModpackInstances } from "./generated/ModpackInstances";
import type { ModpackProgress } from "./generated/ModpackProgress";
import type { ModpackRetainedFolder } from "./generated/ModpackRetainedFolder";
import type { InstallView } from "./generated/InstallView";
import type { CatalogView } from "./generated/CatalogView";
import type { RestrictedCatalog } from "./generated/RestrictedCatalog";
import type { PackOptionsView } from "./generated/PackOptionsView";
import type { AccountsView } from "./generated/AccountsView";
import type { CurrentAttemptView } from "./generated/CurrentAttemptView";
import type { AppInfo } from "./generated/AppInfo";
import type { DataDirCandidate } from "./generated/DataDirCandidate";
import type { SettingsView } from "./generated/SettingsView";
import type { SocialLinkView } from "./generated/SocialLinkView";

/** Typed `invoke`: rejects only with LauncherError. One thin wrapper per command (contracts/ipc.md). */
export async function call<T>(command: string, args?: InvokeArgs): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (raw) {
    throw toLauncherError(raw);
  }
}

export const appReady = (): Promise<null> => call<null>("app_ready");
export const appInfo = (): Promise<AppInfo> => call<AppInfo>("app_info");

export const socialLinksList = (): Promise<SocialLinkView[]> => call<SocialLinkView[]>("social_links_list");
export const socialLinkOpen = (id: string): Promise<null> => call<null>("social_link_open", { id });

export const settingsGet = (): Promise<SettingsView> => call<SettingsView>("settings_get");
export const settingsSetMaxMemory = (mib: number): Promise<SettingsView> =>
  call<SettingsView>("settings_set_max_memory", { mib });
export const settingsSetGameWindowBehavior = (behavior: GameWindowBehavior): Promise<SettingsView> =>
  call("settings_set_game_window_behavior", { behavior });
export const dataDirPick = (): Promise<DataDirCandidate | null> => call<DataDirCandidate | null>("data_dir_pick");
export const dataDirMove = (to: string): Promise<SettingsView> => call<SettingsView>("data_dir_move", { to });
export const dataDirAdopt = (to: string | null): Promise<SettingsView> => call<SettingsView>("data_dir_adopt", { to });

export const logsOpenFolder = (): Promise<null> => call<null>("logs_open_folder");

export const accountsList = (): Promise<AccountsView> => call("accounts_list");
export const accountsAdd = (targetUuid?: string): Promise<CurrentAttemptView> =>
  call("accounts_add", targetUuid === undefined ? {} : { targetUuid });
export const accountsAttempt = (id?: string): Promise<CurrentAttemptView> =>
  call("accounts_attempt", id === undefined ? {} : { id });
export const accountsUseDeviceCode = (id: string): Promise<CurrentAttemptView> =>
  call("accounts_use_device_code", { id });
export const accountsCancel = (id: string): Promise<CurrentAttemptView> => call("accounts_cancel", { id });
export const accountsAvatar = (uuid: string): Promise<ArrayBuffer> => call("accounts_avatar", { uuid });
export const accountsSelect = (uuid: string): Promise<AccountsView> => call("accounts_select", { uuid });
export const accountsRemove = (uuid: string): Promise<AccountsView> => call("accounts_remove", { uuid });
export const accountsRetry = (uuid: string): Promise<AccountsView> => call("accounts_retry", { uuid });

export const catalogGet = (): Promise<CatalogView> => call("catalog_get");
export const catalogRefresh = (): Promise<CatalogView> => call("catalog_refresh");
export const catalogCover = (packId: string, publicationRevision: number): Promise<ArrayBuffer> =>
  call("catalog_cover", { packId, publicationRevision });
export const catalogPackOptions = (packId: string, publicationRevision: number): Promise<PackOptionsView> =>
  call("catalog_pack_options", { packId, publicationRevision });
export const catalogSetOptional = (packId: string, publicationRevision: number, itemId: string, enabled: boolean): Promise<PackOptionsView> =>
  call("catalog_set_optional", { packId, publicationRevision, itemId, enabled });

export const restrictedCatalogGet = (): Promise<RestrictedCatalog | null> => call("restricted_catalog_get");
export const restrictedCatalogRefresh = (): Promise<RestrictedCatalog | null> => call("restricted_catalog_refresh");
export const restrictedCatalogCover = (selectionRevision: number, packId: string, revision: number): Promise<ArrayBuffer> =>
  call("restricted_catalog_cover", { selectionRevision, packId, revision });
export const restrictedInstall = (selectionRevision: number, packId: string, revision: number, compatibility: CompatibilityMode): Promise<void> =>
  call("restricted_install", { selectionRevision, packId, revision, compatibility });
export const restrictedPlay = (selectionRevision: number, instance: InstanceSelector): Promise<SessionSnapshot> =>
  call("restricted_play", { selectionRevision, instance });
export const restrictedWorlds = (selectionRevision: number, instance: InstanceSelector): Promise<void> =>
  call("restricted_worlds", { selectionRevision, instance });
export const restrictedGameGet = (selectionRevision: number, instance: InstanceSelector): Promise<SessionSnapshot | null> =>
  call("restricted_game_get", { selectionRevision, instance });
export const restrictedGameConsole = (
  selectionRevision: number, instance: InstanceSelector, sessionId: SessionId, after?: number,
): Promise<ConsolePage> => call("restricted_game_console", { selectionRevision, instance, sessionId, after });
export const restrictedGameReport = (
  selectionRevision: number, instance: InstanceSelector, sessionId: SessionId, cursor?: number,
): Promise<ReportPage> => call("restricted_game_report", { selectionRevision, instance, sessionId, cursor });
export const restrictedInstanceOptions = (selectionRevision: number, packId: string): Promise<ModpackInstanceOptions> =>
  call("restricted_instance_options", { selectionRevision, packId });
export const restrictedSetOptional = (
  selectionRevision: number, packId: string, generation: number, optionId: string, enabled: boolean,
): Promise<void> => call("restricted_set_optional", { selectionRevision, packId, generation, optionId, enabled });

export const gameInstallGet = (packId: string): Promise<InstallView> =>
  call("game_install_get", { packId });
export const gameInstallStart = (
  packId: string, packVersion: string, publicationRevision: number, compatibilityMode?: CompatibilityMode,
): Promise<InstallProgress> =>
  call("game_install_start", { packId, packVersion, publicationRevision, ...(compatibilityMode === undefined ? {} : { compatibilityMode }) });
export const gameInstallResume = (packId: string): Promise<InstallProgress> =>
  call("game_install_resume", { packId });
export const gameInstallRepair = (packId: string): Promise<InstallProgress> =>
  call("game_install_repair", { packId });
export const gameInstallCancel = (operationId: number): Promise<InstallProgress> =>
  call("game_install_cancel", { operationId });

export const modpackInstancesGet = (): Promise<ModpackInstances> =>
  call("modpack_instances_get");
export const modpackInstall = (
  packId: string, packVersion: string, publicationRevision: number, compatibilityMode?: CompatibilityMode,
): Promise<ModpackProgress> =>
  call("modpack_install", { packId, packVersion, publicationRevision, ...(compatibilityMode === undefined ? {} : { compatibilityMode }) });
export const modpackUpdate = (
  packId: string, packVersion: string, publicationRevision: number, compatibilityMode?: CompatibilityMode,
): Promise<ModpackProgress> =>
  call("modpack_update", { packId, packVersion, publicationRevision, ...(compatibilityMode === undefined ? {} : { compatibilityMode }) });
export const modpackConfirmOverwrite = (
  operationId: number, confirmationId: number, accept: boolean,
): Promise<ModpackProgress> =>
  call("modpack_confirm_overwrite", { operationId, confirmationId, accept });
export const modpackResume = (packId: string): Promise<ModpackProgress> =>
  call("modpack_resume", { packId });
export const modpackRepair = (packId: string): Promise<ModpackProgress> =>
  call("modpack_repair", { packId });
export const modpackCancel = (operationId: number): Promise<ModpackProgress> =>
  call("modpack_cancel", { operationId });
export const modpackInstanceOptions = (packId: string): Promise<ModpackInstanceOptions> =>
  call("modpack_instance_options", { packId });
export const modpackSetOptional = (
  packId: string, generation: number, optionId: string, enabled: boolean,
): Promise<ModpackProgress> =>
  call("modpack_set_optional", { packId, generation, optionId, enabled });
export const modpackOpenFolder = (packId?: string | null, retainedId?: string | null): Promise<null> =>
  call("modpack_open_folder", {
    ...(typeof packId === "string" ? { packId } : {}),
    ...(typeof retainedId === "string" ? { retainedId } : {}),
  });
export const modpackDelete = (packId: string, expectedGeneration: number): Promise<ModpackRetainedFolder> =>
  call("modpack_delete", { packId, expectedGeneration });

export const gameLaunchGet = (packId: string): Promise<LaunchView> =>
  call("game_launch_get", { packId });
export const gameLaunchStart = (selection: PlaySelector): Promise<SessionSnapshot> =>
  call("game_launch_start", { selection });
export const gameLaunchSetInstanceMemory = (selection: InstanceSelector, maxMemoryMib: number | null): Promise<InstanceMemoryView> =>
  call("game_launch_set_instance_memory", { selection, maxMemoryMib });

export type LaunchDiagnosticSelector = Pick<SessionSnapshot, "packId" | "dataRootRevision" | "sessionId">;

export const gameLaunchConsole = (
  selection: LaunchDiagnosticSelector, after: number | null, through: number | null,
): Promise<ConsolePage> => call("game_launch_console", { ...selection, after, through });

export const gameLaunchReport = (
  selection: LaunchDiagnosticSelector, cursor: number | null,
): Promise<ReportPage> => call("game_launch_report", { ...selection, cursor });
