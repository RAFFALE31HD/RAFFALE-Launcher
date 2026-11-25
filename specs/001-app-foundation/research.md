# Research: Application Foundation (001)

All versions below were resolved on 2026-11-25 from the registries (crates.io API
`max_stable_version`, `npm view <pkg> version`, GitHub Releases API), never from memory
(constitution, Principle II). Pre-releases are excluded.

## R1 — Tauri line: 2.x stable, not 3.0 alpha

- **Decision**: `tauri` 2.12.7, `tauri-build` 2.7.6, `tauri-cli` 2.12.6, `@tauri-apps/api` 2.12.5,
  `tauri-plugin-opener` 2.7.3, `tauri-plugin-single-instance` 2.5.5, `tauri-plugin-dialog` 2.8.4.
- **Rationale**: `cargo search tauri` returns `3.0.0-alpha.6`; crates.io `max_stable_version` is
  2.12.7 and the npm `latest` dist-tag of `@tauri-apps/api` is 2.12.5 (`next` = 3.0.0-alpha.3).
  The constitution mandates the current stable 2.x line. `tauri` 2.12.7 declares
  `rust-version = "1.90"` (crate manifest); the local toolchain is 1.98.1.
- **Alternatives considered**: Tauri 3 alpha — rejected (pre-release, unstable API).

## R2 — IPC type generation: `ts-rs`, not `tauri-specta`

- **Decision**: `ts-rs` 12.0.1 generates TypeScript types for every IPC payload, error and event
  from the core's Rust types; command wrappers are hand-written thin typed functions in
  `ui/src/ipc/commands.ts` (one line per command).
- **Rationale**: `tauri-specta` stable is 1.0.2 (Tauri 1 era); the Tauri 2 compatible line is
  `2.0.0-rc.29` with `specta 2.0.0-rc.28` — release candidates, forbidden by Principle II.
  `ts-rs` is stable, has no Tauri coupling (types live in `launcher-core`, which must not depend
  on Tauri — Principle I), and drift is caught by CI (`git diff --exit-code` after export).
- **Alternatives considered**: `tauri-specta` RC (rejected, pre-release); hand-written TS types
  (rejected, silent drift).

## R3 — TypeScript 7 and linting: `oxlint` + `oxlint-tsgolint`, not ESLint + typescript-eslint

- **Decision**: `typescript` 7.0.2 (`tsc --noEmit` for type checking), `oxlint` 1.95.0 with
  `oxlint-tsgolint` 7.0.2008 for type-aware rules (`--type-aware`).
- **Rationale**: TypeScript 7.0.2 is npm `latest`. `typescript-eslint` 8.74.0 (latest) declares
  peer `typescript: ">=4.8.4 <6.1.0"`, so ESLint + typescript-eslint would force TypeScript 6.0.3
  (an outdated major). `oxlint-tsgolint` is built on typescript-go (TS 7). Verified locally:
  `oxlint --rules` lists `typescript/no-floating-promises` and `react/jsx-no-literals`.
- **Alternatives considered**: TypeScript 6.0.3 + ESLint 10 + typescript-eslint (rejected:
  legacy major for tooling's sake); TS 7 for `tsc` + TS 6 aliased for ESLint (rejected: two
  compilers, divergent diagnostics).

## R4 — Enforcing "no displayed literal outside the resource catalog" (SC-004)

- **Decision**: oxlint native rule `react/jsx-no-literals` with `{ "noStrings": true }` on
  `ui/src/**/*.tsx`, as a CI error.
- **Rationale**: verified locally on oxlint 1.95.0: it reports JSX text children, string
  attributes and `{"x"}` expressions. No extra dependency.
- **Alternatives considered**: `eslint-plugin-i18next` 6.1.5 through oxlint `jsPlugins` —
  rejected: tested locally, it produced no diagnostics.

## R5 — Styling: CSS Modules + CSS custom properties

- **Decision**: Vite's built-in CSS Modules; design tokens as CSS custom properties in a single
  file `ui/src/styles/tokens.css` (FR-004; feature 08 swaps values only).
- **Rationale**: zero dependency; no browser-baseline risk on the oldest supported engines
  (WebKitGTK on Ubuntu 22.04, WKWebView on macOS 13). Tailwind CSS 4.3.5 relies on recent CSS
  features (cascade layers, `@property`, `color-mix()`), adding risk on those engines for no
  functional gain at this scope. Matches feature 08's "tokens as CSS variables, single file".
- **Alternatives considered**: Tailwind CSS 4.3.5 + `@tailwindcss/vite` (rejected, see above).

## R6 — Navigation inside the shell: React state, no router

- **Decision**: the four sections are a discriminated union in React state; no URL routing.
- **Rationale**: there are no deep links, no history, and only four static sections; a router
  dependency would add surface without need (Principle II: every dependency justified).
- **Alternatives considered**: `react-router` (rejected, unneeded).

## R7 — Diagnostic log: `tracing` + own rotating, redacting writer

- **Decision**: `tracing` 0.1.44 + `tracing-subscriber` 0.3.23 (fmt layer, English messages)
  writing through `tracing-appender` 0.2.5 `non_blocking` into a core-owned `RotatingWriter`
  (implements `std::io::Write`): rotates at local-day change or at 10 MiB, keeps 7 files, replaces
  the user's home directory with `~` (FR-018a), and can be re-targeted to a new directory
  (needed by the data directory move, R10).
- **Rationale**: `tracing-appender` 0.2.5 `Builder` exposes only `rotation`, `filename_prefix`,
  `filename_suffix`, `max_log_files` (time-based only; checked in `src/rolling/builder.rs`).
  `file-rotate` 0.9.0 `ContentLimit` is a single criterion (`Bytes | Lines | Time |
  BytesSurpassed | None`, checked in `src/lib.rs`), so "daily OR 10 MiB" needs custom code
  anyway. A ~150-line writer in the core is TDD-testable and owns redaction in one place.
- **Alternatives considered**: `tauri-plugin-log` 2.10.2 (rejected: puts logging in the shell,
  Principle I); `file-rotate`, `logroller` 0.1.12 (rejected: single criterion / pre-1.0).

## R8 — Paths and identifier

- **Decision**: application identifier `fr.raffale.launcher` (user decision 2026-11-25). Core
  paths computed with `dirs` 7.0.0, mirroring Tauri's own resolver (`<base>/<identifier>`):
  - Settings file: `dirs::config_local_dir()/fr.raffale.launcher/settings.json`.
  - Default data directory: `dirs::data_local_dir()/fr.raffale.launcher/`.
  - Logs: `<data dir>/logs/`.
- **Rationale**: "local" variants avoid `%APPDATA%\Roaming` on Windows: game data will reach
  several GB and settings are machine-specific (memory bounds depend on RAM, paths on drives).
  On Linux/macOS local and non-local resolve to the same locations. `directories::ProjectDirs`
  was rejected because on Linux it would yield a folder named only after the application name,
  not the identifier.
- **Alternatives considered**: Tauri `PathResolver` (rejected: core must not depend on Tauri);
  `directories` 6.0.0 (rejected, above).

## R9 — Total RAM and free disk space

- **Decision**: `sysinfo` 0.40.4 with `default-features = false, features = ["system"]` for total
  physical memory; `fs4` 1.1.0 (`fs4::available_space(path)`) for free space at the destination.
- **Rationale**: both cross-platform, maintained; `fs4::available_space` verified in
  `src/lib.rs`. Feature-trimmed `sysinfo` avoids pulling disk/network/process code.
- **Alternatives considered**: direct OS calls via `windows-sys`/`libc` (rejected: three
  platform code paths to maintain for one number).

## R10 — Data directory move (FR-012)

- **Decision**: core `DataDirMover`: preflight (same dir, nested either way, destination exists
  and non-empty, not writable, free space < max(size × 1.1, size + 100 MiB)) → journal written
  to `<config>/data-dir-move.json` → copy every file → verify each with SHA-256 (`sha2` 0.11.2)
  and size → atomically switch `settings.json` → delete source → delete journal. The log writer
  is re-targeted during the move (buffers in memory, closes the file, reopens in the destination),
  so no restart is needed and open-file locks on Windows do not block deletion.
  Startup recovery reads the journal: settings not yet switched → delete the partial copy, keep
  source; settings switched → finish deleting the source.
- **Rationale**: crash-safe at every step (SC-008); SHA-256 is already required for modpack
  integrity (Principle III), so no extra hash crate. Copy-then-delete is used even on the same
  volume to keep one tested code path; a same-volume `rename` fast path is deferred to feature 05,
  when the directory first holds multi-GB content.
- **Alternatives considered**: perform the move at next startup before logging starts (rejected:
  no UI for progress at that point); `blake3` 1.8.7 (rejected: faster, but a second hash crate).

## R11 — External links and in-app navigation (FR-007, FR-008)

- **Decision**:
  - Social links are embedded in the core (`include_str!` of a team-maintained JSON file),
    validated (HTTPS only, unique ids, host in the `ALLOWED_LINK_DOMAINS` allowlist — constitution
    Principle III). The UI receives ids and label keys only and calls `social_link_open(id)`; the
    core resolves the URL, re-checks it against the allowlist, and the shell opens it through
    `tauri_plugin_opener::OpenerExt`. The UI never holds an openable URL and has no opener
    permission. The allowlist stays mandatory when feature 08 makes the list remote.
  - Webview hardening in `src-tauri`: `on_navigation` allows only the app origin (decided by a
    pure, unit-tested predicate in the core); `on_new_window` returns `Deny`;
    `disable_drag_drop_handler()` prevents dropped URLs from navigating; strict CSP.
- **Rationale**: removes the "arbitrary URL from UI" vector entirely instead of filtering it.
  APIs verified in `tauri` 2.12.7 `src/webview/webview_window.rs` (`on_navigation`,
  `on_new_window`, `disable_drag_drop_handler`).
- **Alternatives considered**: opener permission with a URL scope in the capability (rejected:
  wider attack surface, two allowlists to keep in sync).

## R12 — Capabilities

- **Decision**: `tauri_build::Builder::new().app_manifest(AppManifest::new().commands(&[...]))`
  so every app command gets a generated `allow-<command>` permission;
  `src-tauri/capabilities/main.json` grants only those plus `core:event:allow-listen` and
  `core:event:allow-unlisten`. No `fs`, `shell`, `opener` or `dialog` permission for the UI; the
  folder picker is invoked from Rust (`tauri-plugin-dialog` Rust API).
- **Rationale**: least privilege (Principle III). `AppManifest::commands` verified in
  `tauri-build` 2.7.6 `src/acl.rs`.

## R13 — Single instance (FR-020)

- **Decision**: `tauri-plugin-single-instance` 2.5.5, registered first; callback unminimizes,
  shows and focuses the `main` window.
- **Rationale**: official plugin; on Linux it uses D-Bus (`zbus`, per its manifest) keyed on the
  identifier, which is now fixed (R8).

## R14 — Startup time (SC-001) and no white flash

- **Decision**: main window created with `visible: false`; the UI calls `app_ready` after its
  first render, which shows the window and logs `startup_ms` (process start → ready). A 3 s
  fallback timer in the shell shows the window anyway if the UI never reports ready.
- **Rationale**: measurable in logs on every run; avoids an empty white window on WebView2.

## R15 — Testing stack

- **Decision**: Rust: `cargo-nextest` 0.9.152, `tempfile` 3.27.0 (filesystem fixtures),
  `proptest` 1.12.0 (memory-bounds invariants). Frontend: `vitest` 5.1.2, `jsdom` 31.0.1,
  `@testing-library/react` 16.3.3, `@testing-library/user-event` 14.6.13, IPC mocked with
  `@tauri-apps/api/mocks` (`mockIPC`).
- **Rationale**: `vitest` 5.1.2 peer `vite ^6.4 || ^7 || ^8` matches Vite 8.3.8. No end-to-end
  WebDriver suite in this feature: `tauri-driver` has no macOS support; restart persistence,
  navigation predicate and single-instance logic are covered by core tests, and the window-level
  checks are in `quickstart.md`.

## R16 — CI runners and Linux glibc baseline

- **Decision**: lint/test matrix on `windows-latest`, `ubuntu-22.04`, `macos-latest`. Bundles:
  Windows NSIS x64 (`installMode: currentUser`), Linux `.deb` + AppImage built on `ubuntu-22.04`,
  macOS universal `.dmg` (`--target universal-apple-darwin`, `signingIdentity: "-"`,
  `minimumSystemVersion: "13.0"`). Actions pinned by commit SHA: `actions/checkout` v7.0.1,
  `actions/setup-node` v7.1.0, `pnpm/action-setup` v6.1.1, `Swatinem/rust-cache` v2.9.3,
  `taiki-e/install-action` v2.90.9 (installs `cargo-nextest`, `tauri-cli`),
  `actions/upload-artifact` v7.0.2. Node 26.13.1 (current LTS "Lithium"), pnpm 12.23.0.
- **Rationale**: Linux binaries must be built on the **oldest** supported glibc, otherwise they
  fail on Ubuntu 22.04 (FR-001a); this supersedes the earlier "latest LTS runner" guidance in
  `prompts/01-foundation.md`. Windows ARM64 runs the x64 build under emulation for PR artifacts;
  native ARM64 is produced in feature 09.
- **Risk**: GitHub retires runner images when their OS leaves standard support (Ubuntu 22.04:
  April 2027). Mitigation before then: build inside an `ubuntu:22.04` container on a newer runner.

## R17 — Frontend runtime dependencies

- **Decision**: `react` / `react-dom` 19.3.1, `i18next` 27.2.9, `react-i18next` 18.0.3 (peer
  `typescript ^5 || ^6 || ^7`, `i18next >= 27.0.1`), `vite` 8.3.8, `@vitejs/plugin-react` 6.3.0
  (peer `vite ^8`), `@types/react` 19.3.3, `@types/react-dom` 19.3.0, `@types/node` 26.6.10.
  Single `fr` locale; keys typed through `CustomTypeOptions` so a missing key fails `tsc`.

## R18 — Rust support crates

| Crate | Version | Need | Notes |
|-------|---------|------|-------|
| `serde` / `serde_json` | 1.0.229 / 1.0.154 | settings, social links, IPC | — |
| `thiserror` | 2.0.21 | core errors (constitution) | — |
| `tempfile` | 3.27.0 | atomic settings write (`NamedTempFile::persist`), tests | — |
| `url` | 2.5.9 | navigation predicate, link validation | already a transitive dep of `tauri` |
| `tokio` | 1.54.1 | async copy with progress, cancellation-free in this feature | already used by `tauri` |

`secrecy` is not needed in this feature (no secrets handled).
