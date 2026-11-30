import { type UnlistenFn, listen } from "@tauri-apps/api/event";

import type { DataDirRecovered } from "./generated/DataDirRecovered";
import type { MoveProgress } from "./generated/MoveProgress";

/** Event names from contracts/ipc.md "Events". */
export const onMoveProgress = (handler: (progress: MoveProgress) => void): Promise<UnlistenFn> =>
  listen<MoveProgress>("data-dir-move-progress", (event) => handler(event.payload));

export const onDataDirRecovered = (handler: (payload: DataDirRecovered) => void): Promise<UnlistenFn> =>
  listen<DataDirRecovered>("data-dir-recovered", (event) => handler(event.payload));
