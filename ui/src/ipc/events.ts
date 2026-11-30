import { type UnlistenFn, listen } from "@tauri-apps/api/event";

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
