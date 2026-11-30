---

description: "Task list for feature 001 — Application Foundation"
---

# Tasks: Application Foundation

**Input**: Design documents from `/specs/001-app-foundation/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/ipc.md,
contracts/social-links.schema.json, quickstart.md

**Tests**: Included. The constitution (Principle V) mandates TDD in `launcher-core`: every core
test task MUST be written first and MUST fail before its implementation task starts. UI tests
cover IPC usage and French rendering.

**Organization**: Tasks are grouped by user story (spec.md) for independent delivery.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependency on an incomplete task)
- **[Story]**: US1–US5 from spec.md
- Paths follow plan.md "Source Code": `crates/launcher-core/`, `src-tauri/`, `ui/`

## Conventions for every task

- Dependency versions come from research.md (R1–R18); none may be changed without re-running the
  registry check (CLAUDE.md rule 2).
- Every new app command MUST be added to the `AppManifest::commands` list in
  `src-tauri/build.rs` and its `allow-<command>` permission to `src-tauri/capabilities/main.json`
  (research R12) in the same task that adds the command.
- Every new player-visible string goes to `ui/src/i18n/fr.json`; every new `ErrorCode` gets an
  `errors.<code>` French message (contracts/ipc.md "Error codes").
- English only in code, comments, logs, test names (constitution, Principle IX).

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Workspace, toolchains, empty but building projects, CI skeleton.

- [X] T001 Create the Cargo workspace in `Cargo.toml` (members `crates/launcher-core`, `src-tauri`; `edition = "2024"`, `rust-version = "1.90"`, shared `[workspace.dependencies]` with versions from research.md R1/R7/R8/R9/R18, `[workspace.lints]` denying `unsafe_code` and warnings for `clippy::pedantic` selected groups) and `rust-toolchain.toml` (`channel = "stable"`, components `rustfmt`, `clippy`)
- [X] T002 [P] Create `crates/launcher-core/Cargo.toml` (deps: serde, serde_json, thiserror, tracing, tracing-subscriber, tracing-appender, dirs, sysinfo with `default-features = false, features = ["system"]`, fs4, sha2, tempfile, url, tokio, ts-rs; dev-deps: tempfile, proptest) and `crates/launcher-core/src/lib.rs` declaring modules `paths`, `error`, `logging`, `settings`, `memory`, `data_dir`, `social_links`, `navigation`, `ipc_types` (empty stubs) — no Tauri dependency (Principle I)
- [X] T003 [P] Scaffold the shell: `src-tauri/Cargo.toml` (tauri 2.12.7, tauri-build 2.7.6, tauri-plugin-opener 2.7.3, tauri-plugin-dialog 2.8.4, tauri-plugin-single-instance 2.5.5, launcher-core path dep), `src-tauri/build.rs` (`tauri_build::try_build` with empty `AppManifest::commands(&[])`), `src-tauri/src/main.rs` (`windows_subsystem = "windows"` in release, calls `lib::run`), `src-tauri/src/lib.rs` (empty builder), and placeholder icons in `src-tauri/icons/` via `cargo tauri icon`
- [X] T004 [P] Create `src-tauri/tauri.conf.json` per contracts/ipc.md "Window and webview invariants": `identifier` `fr.raffale.launcher`, `productName` "RAFFALE Launcher", no window declared in config (created in code, T022), `app.security.csp` and `app.security.devCsp` exactly as in the contract, `build.frontendDist` `../ui/dist`, `build.devUrl` `http://localhost:5173`, `build.beforeDevCommand`/`beforeBuildCommand` running `pnpm -C ../ui dev|build`, `bundle.windows.nsis.installMode` `currentUser`, `bundle.macOS.signingIdentity` `"-"`, `bundle.macOS.minimumSystemVersion` `"13.0"`, `bundle.linux` targets deb + appimage
- [X] T005 [P] Scaffold `ui/`: `ui/package.json` (`"packageManager": "pnpm@12.23.0"`, deps/devDeps at versions from research.md R3/R15/R17, scripts `dev`, `build`, `typecheck` = `tsc --noEmit`, `lint` = `oxlint --type-aware src`, `test` = `vitest run`), `ui/tsconfig.json` (`strict`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `jsx: react-jsx`, `moduleResolution: bundler`), `ui/vite.config.ts` (React plugin, `server.strictPort` 5173, `test.environment` jsdom, `test.setupFiles` `src/test/setup.ts`), `ui/index.html`, `ui/src/main.tsx`; commit `ui/pnpm-lock.yaml`
- [X] T006 [P] Create `ui/.oxlintrc.json`: plugins `react`, `typescript`; `react/jsx-no-literals` as error with `{ "noStrings": true }` on `src/**/*.tsx` excluding `*.test.tsx` (research R4, SC-004); `typescript/no-floating-promises` error; `ignorePatterns` `src/ipc/generated/**`
- [X] T007 [P] Create `.github/workflows/ci.yml` job `check` (matrix `windows-latest`, `ubuntu-22.04`, `macos-latest`; actions pinned by SHA from research.md R16; Linux packages from quickstart.md "Prerequisites"; Node 26, pnpm 12.23.0; `taiki-e/install-action` for `cargo-nextest`; steps exactly as quickstart.md "Automated checks")

**Checkpoint**: `cargo build`, `pnpm -C ui build`, `pnpm -C ui lint` succeed; CI `check` green on an empty app.

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Error model, paths, logging, IPC typing, UI infrastructure used by every story.

**⚠️ CRITICAL**: No user story work begins before this phase is complete.

### Tests (write first, must fail)

- [X] T008 [P] Write tests for `ErrorCode` serialization (snake_case, `{ code, params }` shape of `IpcError`, one test asserting the full code list equals contracts/ipc.md "Error codes") in `crates/launcher-core/src/error.rs` (`#[cfg(test)]`)
- [X] T009 [P] Write tests for path resolution with injectable base dirs (settings path `<config_local>/fr.raffale.launcher/settings.json`, default data dir `<data_local>/fr.raffale.launcher`, logs `<data dir>/logs`; research R8) in `crates/launcher-core/src/paths.rs` (`#[cfg(test)]`)
- [X] T010 [P] Write integration tests for the rotating writer per data-model.md `LogFile` (file name pattern, rotation on UTC-date change via an injected clock, rotation at 10 MiB, at most 7 files with oldest deleted, `retarget(dir)` buffering then flushing into the new directory, write failure → writer disables itself without panicking) in `crates/launcher-core/tests/logging_rotation.rs`
- [X] T011 [P] Write tests for home-directory redaction (FR-018a: home path replaced by `~` incl. Windows case-insensitive and both separators, paths below home kept relative, text without home untouched) in `crates/launcher-core/src/logging/redact.rs` (`#[cfg(test)]`)

### Implementation

- [X] T012 Implement `CoreError` (`thiserror`) and `ErrorCode` + `IpcError` (serde, `ts-rs` export) per data-model.md `ErrorCode` and contracts/ipc.md in `crates/launcher-core/src/error.rs` (makes T008 pass)
- [X] T013 [P] Implement `paths` with the `IDENTIFIER = "fr.raffale.launcher"` constant and a `BaseDirs` trait (real impl via `dirs::config_local_dir`/`data_local_dir`, test impl via temp dirs) in `crates/launcher-core/src/paths.rs` (makes T009 pass)
- [X] T014 [P] Implement home redaction in `crates/launcher-core/src/logging/redact.rs` (makes T011 pass)
- [X] T015 Implement `RotatingWriter` (`std::io::Write`, injectable clock, size/day rotation, retention, `retarget`) per data-model.md `LogFile` in `crates/launcher-core/src/logging/writer.rs`, applying redaction from T014 to every written line (makes T010 pass)
- [X] T016 Implement logging initialization (`tracing-subscriber` fmt layer, RFC 3339 timestamps, `tracing-appender::non_blocking` over `RotatingWriter`, returns a guard and a `LogHandle` exposing `retarget` and `dir`) in `crates/launcher-core/src/logging/mod.rs`
- [X] T017 Configure `ts-rs` export to `ui/src/ipc/generated/` (`crates/launcher-core/.cargo/config.toml` or `TS_RS_EXPORT_DIR` in workspace `.cargo/config.toml`), export `IpcError`/`ErrorCode` from `crates/launcher-core/src/ipc_types.rs`, and add `ui/src/ipc/generated/` to the repo
- [X] T018 Implement shell foundation in `src-tauri/src/lib.rs` and `src-tauri/src/commands.rs`: initialize logging via T016 before anything else, in the **default** log directory (`paths`, T013) — the settings-driven location is wired in T044, hold an `AppState` (managed state) with core services, `From<CoreError> for` serializable IPC error, structured logging of every command failure with its code
- [X] T019 [P] Implement UI infrastructure: typed i18next setup with `CustomTypeOptions` over `ui/src/i18n/fr.json` in `ui/src/i18n/index.ts`; `invoke` wrapper and IPC error parsing in `ui/src/ipc/commands.ts` and `ui/src/ipc/errors.ts` where `errors.ts` declares `Record<ErrorCode, TranslationKey>` so a missing French message fails `tsc` (FR-010)
- [X] T020 [P] Implement `ErrorNotice` (French message first, code in secondary style, "copy code" button copying only the code — FR-010a) in `ui/src/components/ErrorNotice.tsx` with `ui/src/components/ErrorNotice.module.css`, test in `ui/src/components/ErrorNotice.test.tsx`, IPC mock setup in `ui/src/test/setup.ts` (`mockIPC`, `clearMocks`), placeholder design tokens in `ui/src/styles/tokens.css` (FR-004)

**Checkpoint**: core tests green; generated TS types present; app starts and logs to `<data dir>/logs`.

---

## Phase 3: User Story 1 — Open the launcher and find my way around (Priority: P1) 🎯 MVP

**Goal**: A single window with sidebar (Home, Modpacks, Accounts, Settings), Home by default, all text French, fast startup without white flash.

**Independent Test**: Start the app on each OS; Home shown; each sidebar entry switches the content; Modpacks/Accounts show the placeholder (quickstart.md checks 1, 2, 12).

### Tests for User Story 1

- [X] T021 [P] [US1] Write `App` tests: Home rendered by default, each of the 4 sidebar entries switches section and sets `aria-current`, Modpacks/Accounts show the French "coming soon" placeholder, `app_ready` invoked once after first render, version from `app_info` not required here — in `ui/src/App.test.tsx`

### Implementation for User Story 1

- [X] T022 [US1] Create the `main` window in code in `src-tauri/src/lib.rs` (`WebviewWindowBuilder`, `visible(false)`, `min_inner_size(960.0, 600.0)`, resizable, title from `productName`) and add commands `app_ready` (shows + focuses the window, logs `startup_ms` measured from process start) and `app_info` (`AppInfo.version` = shell `CARGO_PKG_VERSION`) in `src-tauri/src/commands.rs`, plus a 3 s fallback that shows the window if `app_ready` never arrives (research R14); register both commands per Conventions
- [X] T023 [P] [US1] Implement `Sidebar` (4 entries in FR-002 order, keyboard-focusable buttons, active state) in `ui/src/components/Sidebar.tsx` + `Sidebar.module.css`
- [X] T024 [P] [US1] Implement placeholder pages `ui/src/pages/Modpacks.tsx` and `ui/src/pages/Accounts.tsx` (FR-003) and the static part of `ui/src/pages/Home.tsx` (title, placeholder logo in `ui/src/assets/logo-placeholder.svg`)
- [X] T025 [US1] Implement `ui/src/App.tsx` (section state as a discriminated union — research R6, layout sidebar + content, calls `app_ready` after first paint) and `ui/src/App.module.css`; add navigation/placeholder strings to `ui/src/i18n/fr.json` (makes T021 pass)

**Checkpoint**: MVP — window opens on all OSes, navigation works, `react/jsx-no-literals` clean.

---

## Phase 4: User Story 2 — Follow RAFFALE on social networks (Priority: P1)

**Goal**: Social links from the team configuration open in the system browser; the window can never navigate externally.

**Independent Test**: Click each link → system browser opens; drag/drop or new-window attempts do nothing (quickstart.md checks 3, 4).

### Tests for User Story 2

- [X] T026 [P] [US2] Write tests for social link validation per data-model.md `SocialLink.id`, `SocialLink.network`, `SocialLink.labelKey`, `SocialLink.url` (invalid entries ignored with a warning, duplicate ids rejected, order preserved, non-HTTPS rejected; allowlist cases — exact domain and subdomain accepted, look-alikes such as `twitch.tv.evil.com` and `eviltwitch.tv` rejected, userinfo and explicit port rejected; `resolve_url` re-check refuses a URL outside the allowlist — FR-008) and a test asserting the embedded `config/social-links.json` contains zero invalid entries, in `crates/launcher-core/src/social_links.rs` (`#[cfg(test)]`)
- [X] T027 [P] [US2] Write tests for `is_app_origin(url, mode)` (allows `tauri://localhost`, `http://tauri.localhost`, `https://tauri.localhost`, dev URL only in dev mode; rejects any other scheme/host/port, `file:`, `data:`, `javascript:`, look-alike hosts) in `crates/launcher-core/src/navigation.rs` (`#[cfg(test)]`)
- [X] T028 [P] [US2] Write UI tests: Home lists links from `social_links_list` with French labels; click invokes `social_link_open` with the id only; `browser_open_failed` shows an `ErrorNotice` with the URL from `params.url` selectable for copying; an empty list hides the whole social section (no heading, no placeholder); plus a test that every `labelKey` in `crates/launcher-core/config/social-links.json` exists in `ui/src/i18n/fr.json` — in `ui/src/pages/Home.test.tsx`

### Implementation for User Story 2

- [X] T029 [US2] Create `crates/launcher-core/config/social-links.json` conforming to `contracts/social-links.schema.json` with `"links": []` (allowed by the schema) until the team provides the official URLs (filled in by T056); do not guess account names
- [X] T030 [US2] Implement `social_links` (embedded via `include_str!`, validation per data-model.md `SocialLink.id`/`.network`/`.labelKey`/`.url` including the `ALLOWED_LINK_DOMAINS` constant, `SocialLinkView` without `url` exported with `ts-rs`, `resolve_url(id)` re-checking the allowlist before returning) in `crates/launcher-core/src/social_links.rs` (makes T026 pass)
- [X] T031 [P] [US2] Implement `navigation::is_app_origin` in `crates/launcher-core/src/navigation.rs` (makes T027 pass)
- [X] T032 [US2] Add commands `social_links_list` and `social_link_open` (resolves URL in core, opens via `tauri_plugin_opener::OpenerExt::opener().open_url`, maps failure to `browser_open_failed` with `params.url`) in `src-tauri/src/commands.rs`; register `tauri-plugin-opener` without granting any opener permission to the UI; register commands per Conventions
- [X] T033 [US2] Harden the `main` webview in `src-tauri/src/lib.rs`: `on_navigation` using `navigation::is_app_origin` (log refused URLs at `warn`, host only), `on_new_window` → `NewWindowResponse::Deny`, `disable_drag_drop_handler()` (research R11; FR-007)
- [X] T034 [US2] Implement the social links section of `ui/src/pages/Home.tsx` (labels via `labelKey`, section hidden when the list is empty; brand icons deferred to feature 08 — no brand artwork reproduced without the official assets) and add `social.*` strings to `ui/src/i18n/fr.json` (makes T028 pass)

**Checkpoint**: US1 + US2 deliver the full Home experience.

---

## Phase 5: User Story 3 — Adjust my settings and keep them (Priority: P2)

**Goal**: Memory setting with RAM-derived bounds, crash-safe data directory move, version display, persistence.

**Independent Test**: Change memory and data directory, restart, values kept; failed/killed move leaves the old directory intact (quickstart.md checks 5–8, 11).

### Tests for User Story 3

- [X] T035 [P] [US3] Write tests for memory bounds per data-model.md `MemoryBounds.totalMib`, `.reserveMib`, `.maxMib`, `.minMib`, `.stepMib`, `.defaultMib`, `.belowRecommended`: the four documented examples, plus a `proptest` invariant (`minMib <= defaultMib <= maxMib`, all multiples of 512) over 512 MiB–1 TiB, in `crates/launcher-core/src/memory.rs` (`#[cfg(test)]`)
- [X] T036 [P] [US3] Write settings tests per data-model.md `Settings.schemaVersion`, `Settings.dataDir`, `Settings.maxMemoryMib`: defaults when missing; round-trip persistence across two store instances (SC-003); atomic write leaves the previous file intact if writing fails; corrupt file renamed `settings.json.corrupt-<ts>` and defaults used; higher `schemaVersion` ignored with warning; out-of-range `maxMemoryMib` clamped on load; invalid set refused with `memory_out_of_range` and previous value kept (FR-016) — in `crates/launcher-core/tests/settings_persistence.rs`
- [X] T037 [P] [US3] Write data directory preflight tests (each error: `data_dir_same`, `data_dir_nested` both directions, `data_dir_not_empty`, `data_dir_not_writable`, `data_dir_insufficient_space` with `requiredBytes`/`availableBytes` params and the margin rule from research R10; free space via an injectable provider) in `crates/launcher-core/tests/data_dir_preflight.rs`
- [X] T038 [P] [US3] Write data directory move tests per data-model.md `DataDirMoveJournal.phase` and its state transitions: successful move (content identical, source removed, settings switched, journal removed); injected copy failure → rollback, source intact, `data_dir_move_failed`; simulated crash with journal in `copying` → startup recovery rolls back (SC-008); journal in `switched` → recovery finishes source deletion; progress callback monotonic and throttled; concurrent move refused with `data_dir_move_in_progress` — in `crates/launcher-core/tests/data_dir_move.rs`

### Implementation for User Story 3

- [X] T039 [P] [US3] Implement `MemoryBounds` per data-model.md `MemoryBounds.totalMib`, `MemoryBounds.reserveMib`, `MemoryBounds.maxMib`, `MemoryBounds.minMib`, `MemoryBounds.stepMib`, `MemoryBounds.defaultMib`, `MemoryBounds.belowRecommended` with total RAM from `sysinfo` behind a `MemoryProbe` trait in `crates/launcher-core/src/memory.rs` (makes T035 pass)
- [X] T040 [US3] Implement the settings store per data-model.md `Settings.schemaVersion`, `Settings.dataDir`, `Settings.maxMemoryMib` (atomic write via `tempfile::NamedTempFile::persist` in the same directory + `sync_all`) in `crates/launcher-core/src/settings/mod.rs` and `crates/launcher-core/src/settings/store.rs` (makes T036 pass)
- [X] T041 [US3] Implement preflight per research R10 (`fs4::available_space`, writability probe with a temp file) in `crates/launcher-core/src/data_dir/preflight.rs` (makes T037 pass)
- [X] T042 [US3] Implement the mover, journal and startup recovery per data-model.md `DataDirMoveJournal.schemaVersion`, `.from`, `.to`, `.startedAt`, `.phase` (copy, SHA-256 verify with `sha2`, settings switch, source deletion, `LogHandle::retarget` around the switch) in `crates/launcher-core/src/data_dir/mover.rs` and `crates/launcher-core/src/data_dir/journal.rs` (makes T038 pass)
- [X] T043 [US3] Implement the settings facade (`SettingsView` and `DataDirCandidate` with `ts-rs` export; data directory state `ready | unavailable | moving` per data-model.md `DataDirectory`; `set_max_memory`, `adopt_data_dir` allowed only when `unavailable`) in `crates/launcher-core/src/settings/service.rs`
- [X] T044 [US3] Wire the startup sequence in `src-tauri/src/lib.rs` in this order: load settings (T040) → run journal recovery (T042) → `LogHandle::retarget` to the effective data directory's `logs/` (to the default `logs/` while the data directory is `unavailable`, per data-model.md `DataDirectory`) → show the window; emit `data-dir-recovered` when recovery found a journal; grant `core:event:allow-listen` / `core:event:allow-unlisten` in `src-tauri/capabilities/main.json`
- [X] T045 [US3] Add commands `settings_get`, `settings_set_max_memory`, `data_dir_pick` (folder picker via `tauri_plugin_dialog` Rust API, then preflight), `data_dir_move` (emits `data-dir-move-progress`, ≤ 1 event / 100 ms), `data_dir_adopt` in `src-tauri/src/commands.rs`; register `tauri-plugin-dialog` in `src-tauri/src/lib.rs` and the commands per Conventions
- [X] T046 [P] [US3] Write Settings page tests: memory control bounded by `memory` (min/max/step), French warning when `belowRecommended`, version shown, change data dir flow (pick → French confirmation → progress → success), each preflight error rendered with `ErrorNotice`, `unavailable` banner with "choose another folder" / "use default" — in `ui/src/pages/Settings.test.tsx`; the `data-dir-recovered` notice is app-wide (shown even if Settings is never opened) and tested in `ui/src/App.test.tsx`
- [X] T047 [US3] Implement `ui/src/pages/Settings.tsx` (+ `Settings.module.css`, `ui/src/components/ProgressBar.tsx`, `ui/src/components/ConfirmDialog.tsx`) and add `settings.*` and `errors.*` strings for every code in contracts/ipc.md to `ui/src/i18n/fr.json` (makes T046 pass)

**Checkpoint**: Settings persist and the move is crash-safe on all three OSes.

---

## Phase 6: User Story 4 — Send diagnostics to support (Priority: P3)

**Goal**: Open the log folder from Settings; logs bounded and free of the home path.

**Independent Test**: Click "open logs" → file manager shows `<data dir>/logs`; log lines contain `~` (quickstart.md check 9).

### Implementation for User Story 4

- [X] T048 [US4] Add command `logs_open_folder` (opens `LogHandle::dir` via `tauri_plugin_opener::OpenerExt::opener().open_path`, failure → `logs_folder_open_failed`) in `src-tauri/src/commands.rs`; register per Conventions
- [X] T049 [US4] Add the "open logs folder" action to `ui/src/pages/Settings.tsx` with its test case in `ui/src/pages/Settings.test.tsx` and French strings in `ui/src/i18n/fr.json`

**Checkpoint**: support workflow usable.

---

## Phase 7: User Story 5 — Start the launcher twice by mistake (Priority: P3)

**Goal**: Only one instance; a second start restores and focuses the existing window.

**Independent Test**: Minimize, start again → same window in front within 1 s, one process (quickstart.md check 10).

### Implementation for User Story 5

- [X] T050 [US5] Register `tauri-plugin-single-instance` as the first plugin in `src-tauri/src/lib.rs`; its callback unminimizes, shows and focuses `main` and logs an `info` event (no arguments logged) — FR-020

**Checkpoint**: all stories functional.

---

## Phase 8: Polish & Cross-Cutting Concerns

- [X] T051 Add the `bundle` job to `.github/workflows/ci.yml` (needs `check`; Windows NSIS x64, Linux deb + AppImage on `ubuntu-22.04`, macOS universal via `rustup target add aarch64-apple-darwin x86_64-apple-darwin` and `cargo tauri build --target universal-apple-darwin`; `taiki-e/install-action` installs `tauri-cli@2.12.6`; upload with `actions/upload-artifact` pinned SHA; artifacts unsigned — FR-022, research R16)
- [X] T052 [P] Add the ts-rs drift check (`cargo nextest run` then `git diff --exit-code ui/src/ipc/generated`) to the `check` job in `.github/workflows/ci.yml`
- [X] T053 [P] Update `README.md` (prerequisites: `cargo install tauri-cli --version 2.12.6 --locked`, `cargo-nextest`) and `CLAUDE.md` "Useful commands" to match quickstart.md
- [X] T054 [P] Record the updater public key fingerprint and the key custody procedure (no private material) in `docs/release-keys.md` after the maintainer generates the pair with `cargo tauri signer generate` (plan.md "Follow-ups")
- [X] T055 [P] Write an end-to-end core test running a full session (settings load/save, preflight errors, a data directory move, social link lookup) with logging into a temp data dir whose path contains the home directory, then asserting 0 occurrences of the home path or OS username in all log files (SC-009) — in `crates/launcher-core/tests/log_redaction_session.rs`
- [X] T056 Fill `crates/launcher-core/config/social-links.json` with the official RAFFALE URLs provided by the team (Twitch, Discord, YouTube, YouTube VOD, Instagram; allowlist reduced to the domains in use: `twitch.tv`, `youtube.com`, `instagram.com`, `raffale.fr`); each entry MUST pass the FR-008 allowlist (T026 test on the embedded file); blocks merge of this feature
- [ ] T057 Run every check in `specs/001-app-foundation/quickstart.md` on Windows, Ubuntu 22.04 and macOS 13+; record measured startup times (SC-001) and results in `specs/001-app-foundation/validation.md`

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: none. T001 before T002/T003; T003 before T004.
- **Foundational (Phase 2)**: after Setup; blocks every story. Tests T008–T011 before T012–T016; T012 before T017/T018; T016 before T018.
- **US1 (Phase 3)**: after Foundational.
- **US2 (Phase 4)**: after Foundational; T033 edits the window created in T022 (sequence T022 → T033 if both in flight).
- **US3 (Phase 5)**: after Foundational; uses `LogHandle::retarget` (T016).
- **US4 (Phase 6)**: after US3 — accepted dependency: T049 adds its action to the Settings page built in T047 (a separate temporary page would be throwaway work). The full-session redaction test T055 runs in Polish because it exercises US3 code paths.
- **US5 (Phase 7)**: after T022 (window exists).
- **Polish (Phase 8)**: after the stories to ship; T051 needs a building app (US1).

### Within Each User Story

- Core tests fail first → core implementation → shell command → UI test → UI implementation.

### Parallel Opportunities

- Setup: T002, T003, T005, T006, T007 in parallel after T001.
- Foundational: T008–T011 together; then T013, T014 together; T019, T020 alongside core work.
- US2: T026, T027, T028 together; T031 alongside T030.
- US3: T035–T038 together; T039 alongside T040; T046 once contracts are generated.
- US1 and US2 can proceed in parallel after Phase 2 except for the shared `lib.rs` window code.

---

## Parallel Example: User Story 3

```bash
# Tests first, all in parallel:
Task: "T035 memory bounds tests in crates/launcher-core/src/memory.rs"
Task: "T036 settings persistence tests in crates/launcher-core/tests/settings_persistence.rs"
Task: "T037 preflight tests in crates/launcher-core/tests/data_dir_preflight.rs"
Task: "T038 move + recovery tests in crates/launcher-core/tests/data_dir_move.rs"

# Then independent implementations:
Task: "T039 MemoryBounds in crates/launcher-core/src/memory.rs"
Task: "T040 settings store in crates/launcher-core/src/settings/store.rs"
```

---

## Implementation Strategy

### MVP First (User Story 1)

1. Phase 1 Setup → Phase 2 Foundational.
2. Phase 3 (US1) → validate quickstart checks 1, 2, 12 on all OSes; CI artifacts installable.

### Incremental Delivery

1. + US2 (social links, navigation hardening) — completes the Home experience.
2. + US3 (settings, data directory move) — largest increment; validate SC-008 with kill tests.
3. + US4, US5 — small, independent.
4. Polish: bundle job, docs, full quickstart validation.

---

## Notes

- 57 tasks. Commit after each task or logical group with Conventional Commits.
- T056 (official social URLs) is the only task blocked on an external input (RAFFALE team); it blocks merge, not implementation.
- Do not add a dependency not listed in research.md without updating it (Principle II).
