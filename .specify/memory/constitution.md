<!--
Sync Impact Report
Version change: 1.0.2 → 2.0.0
Modified principles: IV (offline launch scope), VIII (authenticated cached sessions).
Added or removed sections: none.
Aligned feature: 007 restricted access.
Deferred follow-up: remove this temporary report before committing the amendment.
-->
# RAFFALE Launcher Constitution

## Product Context

Minecraft Java Edition launcher for the community of the streamer RAFFALE. It installs and
launches several modpacks curated by the team (Fabric, Quilt, Forge, NeoForge), authenticates
players with Microsoft accounts (multi-account), and can restrict some modpacks or files to
groups (staff, devs, guests). Targets: Windows (priority), Linux, macOS. Single developer,
assisted by an AI agent. The end-user interface is French-only, with all strings externalized
(see Principle IX).

## Core Principles

### I. Core / Shell / UI Separation

- `crates/launcher-core` MUST contain all business logic (auth, catalog, installation, launch).
  It MUST NOT depend on Tauri and MUST be testable in isolation.
- `src-tauri` is a thin Tauri shell. It exposes the core through typed IPC commands and progress
  events. It MUST NOT contain business logic.
- `ui/` (React + TypeScript) is presentation only. It MUST NOT make network calls to Microsoft,
  Mojang, Modrinth, CurseForge or the access backend.
- `crates/pack-cli` is the manifest publishing tool; it MUST reuse the core's types.
- `backend/access-api` is the isolated restricted-access service; it MUST share only the
  manifest types.

Rationale: keeps the logic testable without a webview and prevents security-relevant code from
leaking into the untrusted UI layer.

### II. Frozen Stack, Verified Versions

- Rust stable, edition 2024. Tauri 2 (current stable 2.x line). React 19, TypeScript `strict`,
  Vite.
- Version numbers MUST be resolved at `/speckit-plan` time with `cargo search`, `cargo info` or
  `npm view`, then recorded in the plan. A version recalled from model memory is never valid.
- Forbidden: Tauri v1 APIs (`@tauri-apps/api/tauri`, `allowlist`) — use Tauri 2
  capabilities/permissions; any deprecated API of any dependency; Electron; an embedded webview
  for authentication.
- No new dependency without a written justification in the plan (need, rejected alternative,
  crate maintenance status).

### III. Secure by Default

- No secret in the repository. The Azure client ID is public but MUST be injected at build time
  (CI variable) with an environment-variable override; a build without a client ID MUST display
  a clear error and MUST NOT crash.
- Microsoft, Xbox and Minecraft tokens MUST never be logged nor exposed to the UI. Only the
  username, UUID and account state cross the IPC boundary. Use `secrecy::SecretString` or an
  equivalent type.
- Refresh tokens are stored behind a `TokenStore` trait (OS keychain by default, documented
  encrypted-file fallback).
- Every downloaded file MUST be hash-verified (SHA-1 minimum for Mojang files, SHA-512 or
  SHA-256 for modpack files) before being moved to its final location. A missing hash in a
  manifest is an error, not a warning.
- The modpack catalog is signed (Ed25519/minisign); the public key is embedded in the launcher.
  A catalog with an invalid signature MUST be rejected.
- Disk writes only under the application's own directories: the per-user configuration directory
  (`<config_local_dir>/<identifier>/`) and the application data directory (default location or
  the one chosen by the player); paths coming from manifests MUST be normalized and confined to
  the data directory (reject `..`, absolute paths, symlinks pointing outside).
- Minimal Tauri capabilities: the UI has no filesystem or shell access. External links go
  through `tauri-plugin-opener` with a domain allowlist.
- Access control is never enforced client-side only: a restricted file MUST never be publicly
  downloadable.

### IV. Network and Disk Reliability

- Bounded parallel downloads, resume, retries with exponential backoff, atomic writes (temporary
  file then rename).
- An interrupted installation is never considered valid; state is recomputed from hashes.
- The launcher MUST support offline launch of an already-installed public instance with a
  valid cached authenticated Minecraft session when the release policy in Principle VIII
  permits it. A public instance MUST have its ineligible restricted files safely deactivated
  before offline launch. If deactivation cannot be verified, Play MUST be blocked for that
  instance. A restricted instance MUST receive live authorization for its exact installed
  release before each launch.

### V. Testing

- Core logic is developed test-first (TDD). HTTP integration tests run against mock servers
  (`wiremock` or equivalent); no test contacts a real service in CI.
- Every spec contains verifiable acceptance criteria, translated into tests.
- CI on Windows, Linux (Ubuntu LTS) and macOS on every PR: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, Rust tests, `tsc --noEmit`, frontend lint and
  tests.

### VI. User Experience

- Non-technical audience: every displayed error MUST tell the player what to do (e.g. the
  French equivalents of "This account does not own Minecraft Java", "The Minecraft profile has
  not been created yet"). XSTS codes are translated into actionable messages.
- Every long-running operation publishes progress (bytes, files, step) through an IPC event.
- Rendering validated on WebKitGTK (Linux) and WKWebView (macOS), not only WebView2. No
  `backdrop-filter` on large surfaces, no transparent window.

### VII. Distribution

- Updates through `tauri-plugin-updater`, signed (minisign key kept out of the repository).
- OS code signing is absent for now but MUST be pluggable without changing pipeline logic: CI
  signs if and only if the secrets exist. macOS: ad-hoc signing (`signingIdentity: "-"`) by
  default.
- The application `identifier` is defined once and never changed.
- Every release publishes the SHA-256 hashes of its artifacts.

### VIII. Minecraft / Microsoft Compliance

- Only the project's own client ID is used; never another launcher's.
- Release builds MUST require a genuine authenticated Minecraft account. A still-valid cached
  authenticated session MAY be used for offline Play under Principle IV only when the project's
  recorded Mojang approval covers that behavior. Development-only offline accounts are
  restricted to debug builds using the `dev-offline` Cargo feature.
- Redistribution rules are respected: third-party mod files are downloaded from their original
  source (Modrinth, CurseForge) and never re-hosted without the author's permission.

### IX. Language Policy (NON-NEGOTIABLE)

English is the only language of development. French is reserved for text shown to end users.

- MUST be English: source code, identifiers, code comments and doc comments, log messages,
  error types and error codes, test names, commit messages, branch names, PR titles and
  descriptions, CI configuration, JSON Schema titles/descriptions, CLI output of internal tools
  (`pack-cli`), API responses of `backend/access-api`, and every developer-facing document
  (`README.md`, `CLAUDE.md`, `docs/`, ADRs, `prompts/`).
- MUST be English: every Spec Kit artifact — this constitution, `spec.md`, `plan.md`,
  `research.md`, `data-model.md`, `contracts/`, `quickstart.md`, `tasks.md`, checklists and
  analysis reports. Spec Kit commands MUST be fed English input.
- MUST be French: strings displayed to the player in the launcher UI (labels, user-facing error
  and progress messages, notifications) and player-facing published content (download page,
  SmartScreen/Gatekeeper instructions, news).
- French UI strings live only in the i18n resource files under `ui/`; they MUST NOT be
  hard-coded in components or produced by the core. The core and IPC layer return stable
  English error codes plus parameters; the UI maps them to French text.
- Inside English documents, French appears only as quoted, verbatim end-user copy when the exact
  wording matters (e.g. an acceptance criterion asserting a displayed message), always marked as
  UI copy.

Rationale: a single development language keeps the codebase, specs and agent context
consistent and reviewable, while players get a fully French product.

## Development Workflow

- No code outside a task from a feature's `tasks.md`. One branch per Spec Kit feature.
- Commits follow Conventional Commits.
- Rust errors: `thiserror` in the core, converted to serializable IPC errors carrying a stable
  code that the UI translates.
- Before a task is declared done: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`,
  `cargo nextest run` (or `cargo test`), `pnpm -C ui typecheck && pnpm -C ui lint && pnpm -C ui test`.

## Governance

- This constitution supersedes any other practice. `CLAUDE.md` is an operational reminder only.
- Any exception to a principle MUST be recorded in the feature plan's "Complexity Tracking"
  section with its justification and the simpler alternative that was rejected.
- `/speckit-analyze` MUST be run before every `/speckit-implement`; a CRITICAL finding against
  this constitution blocks implementation.
- Amendments go through `/speckit-constitution`, are versioned with SemVer (MAJOR: principle
  removed or redefined; MINOR: principle or section added or materially expanded; PATCH:
  wording), and update `Last Amended`.
- Every PR review verifies compliance, including Principle IX for all changed files.

**Version**: 2.0.0 | **Ratified**: 2026-11-25 | **Last Amended**: 2026-12-08
