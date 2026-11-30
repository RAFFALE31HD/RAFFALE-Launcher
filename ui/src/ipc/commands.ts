import { type InvokeArgs, invoke } from "@tauri-apps/api/core";

import { toLauncherError } from "./errors";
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
export const dataDirPick = (): Promise<DataDirCandidate | null> => call<DataDirCandidate | null>("data_dir_pick");
export const dataDirMove = (to: string): Promise<SettingsView> => call<SettingsView>("data_dir_move", { to });
export const dataDirAdopt = (to: string | null): Promise<SettingsView> => call<SettingsView>("data_dir_adopt", { to });

export const logsOpenFolder = (): Promise<null> => call<null>("logs_open_folder");
