# IPC Contract: Application Foundation (001)

Boundary between `ui/` and `src-tauri` (Tauri 2 `invoke` from `@tauri-apps/api/core`). Payload
types are defined in `launcher-core`, exported to `ui/src/ipc/generated/` by `ts-rs` (research
R2). Every command is an app command with a generated `allow-<command>` permission granted in
`src-tauri/capabilities/main.json` (research R12). Field names are camelCase.

## Commands

| Command | Args | Returns | Errors |
|---------|------|---------|--------|
| `app_ready` | — | `void` — shows the main window, logs `startup_ms` | — |
| `app_info` | — | `AppInfo` | — |
| `settings_get` | — | `SettingsView` | — |
| `settings_set_max_memory` | `{ mib: number }` | `SettingsView` | `memory_out_of_range` |
| `data_dir_pick` | — | `DataDirCandidate \| null` (null = dialog cancelled) | `data_dir_same`, `data_dir_nested`, `data_dir_not_empty`, `data_dir_not_writable`, `data_dir_insufficient_space` |
| `data_dir_move` | `{ to: string }` | `SettingsView` (after completion) | preflight errors above, `data_dir_move_failed`, `data_dir_move_in_progress` |
| `data_dir_adopt` | `{ to: string \| null }` | `SettingsView` — only allowed when state is `unavailable`; no move; `null` = default | `data_dir_not_writable`, `data_dir_state_invalid` |
| `social_links_list` | — | `SocialLinkView[]` | — |
| `social_link_open` | `{ id: string }` | `void` | `social_link_unknown`, `browser_open_failed` (params: `url`, so the UI can show it for copying — edge case "no default browser") |
| `logs_open_folder` | — | `void` | `logs_folder_open_failed` |

`data_dir_pick` runs the native folder picker from Rust and returns the preflighted candidate;
the UI then asks for confirmation and calls `data_dir_move`. The `to` path given to
`data_dir_move` is preflighted again in the core (never trusted from the UI).

## Types

```ts
type AppInfo = { version: string };

type SettingsView = {
  dataDir: string;            // displayed with the home directory shown as "~"
  dataDirIsDefault: boolean;
  dataDirState: "ready" | "unavailable" | "moving";
  maxMemoryMib: number;       // effective value
  memory: MemoryBounds;
};

type MemoryBounds = {
  totalMib: number; minMib: number; maxMib: number; stepMib: number;
  defaultMib: number; belowRecommended: boolean;
};

type DataDirCandidate = { path: string; contentBytes: number; availableBytes: number };

type SocialLinkView = { id: string; network: "twitch" | "youtube" | "x" | "discord" | "tiktok" | "other"; labelKey: string };

type IpcError = { code: ErrorCode; params: Record<string, string> };
```

## Events

| Event | Payload | Emitted |
|-------|---------|---------|
| `data-dir-move-progress` | `{ phase: "copying" \| "verifying" \| "cleaning", doneBytes: number, totalBytes: number, doneFiles: number, totalFiles: number }` | at most every 100 ms during `data_dir_move` |
| `data-dir-recovered` | `{ outcome: "rolled_back" \| "completed" }` | once at startup if a journal was found (UI shows a French notice) |

## Error codes

`memory_out_of_range`, `data_dir_same`, `data_dir_nested`, `data_dir_not_empty`,
`data_dir_not_writable`, `data_dir_insufficient_space` (params: `requiredBytes`,
`availableBytes`), `data_dir_move_failed` (params: `reason`), `data_dir_move_in_progress`,
`data_dir_state_invalid`, `social_link_unknown`, `browser_open_failed` (params: `url`),
`logs_folder_open_failed`, `internal` (unexpected; details only in the log).

Rules:
- Every code has a French message `errors.<code>` and is displayed with the code itself in a
  secondary style plus a "copy code" action (FR-010a). The copy action copies only the code.
- No payload or error ever contains a secret. Paths in payloads are shown to the local user only;
  in logs the home directory is redacted (FR-018a).

## Window and webview invariants (shell)

- Single window labelled `main`, `visible: false` until `app_ready` or the 3 s fallback.
- Minimum inner size 960 × 600 logical px (FR-021); resizable.
- `on_navigation`: allow only the app origin (`tauri://localhost`, `http://tauri.localhost` on
  Windows, and the Vite dev URL in debug builds); everything else is refused and logged.
- `on_new_window`: always `Deny`. Drag-and-drop handler disabled.
- CSP: `default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:;
  connect-src ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; frame-src 'none'`.
- Dev CSP (`app.security.devCsp`, used only by `cargo tauri dev`): same as above plus
  `http://localhost:5173 ws://localhost:5173` in `connect-src` and `script-src`, and
  `'unsafe-inline'` in `style-src` (Vite injects `<style>` tags for HMR). Never applied to release
  builds. Option verified in `tauri-utils` 2.10.4 (`SecurityConfig::dev_csp`).
