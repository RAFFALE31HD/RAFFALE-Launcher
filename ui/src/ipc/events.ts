import { type UnlistenFn, listen } from "@tauri-apps/api/event";

import type { SessionSnapshot } from "./generated/SessionSnapshot";
import type { ConsoleChanged } from "./generated/ConsoleChanged";
import type { ModpackProgress } from "./generated/ModpackProgress";
import type { InstallProgress } from "./generated/InstallProgress";
import type { CatalogChanged } from "./generated/CatalogChanged";
import type { CatalogProgress } from "./generated/CatalogProgress";
import type { AccountProgress } from "./generated/AccountProgress";
import type { AttemptProgress } from "./generated/AttemptProgress";
import type { DataDirRecovered } from "./generated/DataDirRecovered";
import type { MoveProgress } from "./generated/MoveProgress";

/** Event names from contracts/ipc.md "Events". */
export const onMoveProgress = (handler: (progress: MoveProgress) => void): Promise<UnlistenFn> =>
  listen<MoveProgress>("data-dir-move-progress", (event) => handler(event.payload));

export const onDataDirRecovered = (handler: (payload: DataDirRecovered) => void): Promise<UnlistenFn> =>
  listen<DataDirRecovered>("data-dir-recovered", (event) => handler(event.payload));

export const onAccountsChanged = (handler: () => void): Promise<UnlistenFn> =>
  listen("accounts-changed", handler);

export const onAccountAttemptChanged = (handler: (progress: AttemptProgress) => void): Promise<UnlistenFn> =>
  listen<AttemptProgress>("accounts-attempt-changed", ({ payload }) => handler(payload));

export const onAccountOperationProgress = (handler: (progress: AccountProgress) => void): Promise<UnlistenFn> =>
  listen<AccountProgress>("accounts-operation-progress", ({ payload }) => handler(payload));

export const onCatalogChanged = (handler: (change: CatalogChanged) => void): Promise<UnlistenFn> =>
  listen<CatalogChanged>("catalog-changed", (event) => handler(event.payload));

export const onCatalogProgress = (handler: (progress: CatalogProgress) => void): Promise<UnlistenFn> =>
  listen<CatalogProgress>("catalog-progress", (event) => handler(event.payload));

export const onGameInstallProgress = (handler: (progress: InstallProgress) => void): Promise<UnlistenFn> =>
  listen<InstallProgress>("game-install-progress", (event) => handler(event.payload));

export const onGameInstallChanged = (handler: (progress: InstallProgress) => void): Promise<UnlistenFn> =>
  listen<InstallProgress>("game-install-changed", (event) => handler(event.payload));

export const onModpackOperationProgress = (handler: (progress: ModpackProgress) => void): Promise<UnlistenFn> =>
  listen<ModpackProgress>("modpack-operation-progress", ({ payload }) => handler(payload));

export const onModpackInstanceChanged = (handler: (change: ModpackProgress) => void): Promise<UnlistenFn> =>
  listen<ModpackProgress>("modpack-instance-changed", ({ payload }) => handler(payload));

export const onGameLaunchChanged = (handler: (snapshot: SessionSnapshot) => void): Promise<UnlistenFn> =>
  listen<SessionSnapshot>("game-launch-changed", ({ payload }) => handler(payload));

export const onGameLaunchConsoleChanged = (handler: (change: ConsoleChanged) => void): Promise<UnlistenFn> =>
  listen<ConsoleChanged>("game-launch-console-changed", ({ payload }) => handler(payload));

export const onRestrictedGameChanged = (handler: (selectionRevision: number) => void): Promise<UnlistenFn> =>
  listen<number>("restricted-game-changed", ({ payload }) => handler(payload));
