# Implementation Plan: Application Foundation

**Branch**: `001-app-foundation` | **Date**: 2026-11-25 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `/specs/001-app-foundation/spec.md`

## Summary

Bootstrap the RAFFALE Launcher: a Cargo workspace (`launcher-core` + Tauri 2 shell) and a React 19
/ TypeScript 7 frontend in `ui/`, producing a single hardened window with four sections, a static
Home with team-maintained social links opened in the system browser, a Settings page (memory
bounds derived from RAM, crash-safe data directory move, version), a rotating and redacting
English diagnostic log, single-instance enforcement, and a three-OS CI producing installable
artifacts on every PR. All logic lives in the core; the shell only adapts IPC, window and
plugins; the UI only renders French strings from one catalog.

## Technical Context

**Language/Version**: Rust stable (local 1.98.1; MSRV floor 1.90 from `tauri` 2.12.7), edition
2024. TypeScript 7.0.2 (`strict`), React 19.3.1.

**Primary Dependencies**: `tauri` 2.12.7, `tauri-build` 2.7.6, `tauri-plugin-single-instance`
2.5.5, `tauri-plugin-opener` 2.7.3, `tauri-plugin-dialog` 2.8.4, `ts-rs` 12.0.1, `tracing`
0.1.44, `tracing-subscriber` 0.3.23, `tracing-appender` 0.2.5, `dirs` 7.0.0, `sysinfo` 0.40.4,
`fs4` 1.1.0, `sha2` 0.11.2, `serde` 1.0.229, `serde_json` 1.0.154, `thiserror` 2.0.21, `tempfile`
3.27.0, `url` 2.5.9, `tokio` 1.54.1; frontend `vite` 8.3.8, `@vitejs/plugin-react` 6.3.0,
`@tauri-apps/api` 2.12.5, `i18next` 27.2.9, `react-i18next` 18.0.3. Full justification:
[research.md](research.md).

**Storage**: JSON files — `settings.json` and `data-dir-move.json` in
`<config_local_dir>/fr.raffale.launcher/`; logs in `<data dir>/logs/` ([data-model.md](data-model.md)).

**Testing**: `cargo-nextest` 0.9.152, `tempfile`, `proptest` 1.12.0; `vitest` 5.1.2 + `jsdom`
31.0.1 + Testing Library; `@tauri-apps/api/mocks`; lint `oxlint` 1.95.0 + `oxlint-tsgolint`
7.0.2008.

**Target Platform**: Windows 10 22H2 / 11 (x64; ARM64 via emulation until feature 09), macOS 13+
(universal), Linux with WebKitGTK 4.1 (Ubuntu 22.04+, Debian 12+, Fedora 39+). Identifier
`fr.raffale.launcher`.

**Project Type**: desktop application (Tauri shell + Rust core library + web UI).

**Performance Goals**: Home usable < 2 s after warm start on the reference machine (SC-001);
second-instance focus < 1 s (SC-005); move progress events ≤ 10/s.

**Constraints**: no network access in this feature; no UI filesystem/shell/opener permission;
logs ≤ 7 × 10 MiB; no French text outside `ui/src/i18n/fr.json`.

**Scale/Scope**: 1 window, 4 sections, 10 IPC commands, 2 events, ~13 error codes.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Gate | Pre-research | Post-design |
|-----------|------|--------------|-------------|
| I. Core/Shell/UI | Business logic only in `launcher-core` (settings, bounds, move, links, log writer, navigation predicate); shell = IPC adapters + window/plugins; UI = rendering | PASS | PASS — every command in [contracts/ipc.md](contracts/ipc.md) delegates to a core function |
| II. Stack & versions | Tauri 2 stable, React 19, TS strict, Vite; versions resolved from registries; no pre-release; each dependency justified | PASS | PASS — Tauri 3 alpha and tauri-specta RC rejected (R1, R2); TS 7 kept, typescript-eslint replaced (R3) |
| III. Secure by default | No secrets; minimal capabilities; external links via opener with a domain allowlist; disk writes confined to the app's config and data directories (constitution v1.0.2); no tokens | PASS | PASS — UI never holds a URL and links are checked against `ALLOWED_LINK_DOMAINS` at load and open time (R11, FR-008); only app-command permissions + event listen (R12); writes only under config/data dirs |
| IV. Reliability | Atomic writes; interrupted operations never leave invalid state | PASS | PASS — atomic settings write, journaled move with recovery (R10) |
| V. Testing | TDD in core; no real network in CI; CI on 3 OSes with fmt/clippy/tests/tsc/lint | PASS | PASS — see [quickstart.md](quickstart.md) |
| VI. UX | Actionable French errors; progress for long operations; validated on WebKitGTK/WKWebView; no transparency | PASS | PASS — error code + copy (FR-010a), move progress event, CSS Modules (R5), opaque window |
| VII. Distribution | Ad-hoc macOS signing; identifier fixed once; signing pluggable | PASS | PASS — `fr.raffale.launcher`; updater key generated now, plugin in feature 09 |
| VIII. Compliance | No auth/offline mode in this feature | N/A | N/A |
| IX. Language | English artifacts/code/logs/codes; French only in UI catalog | PASS | PASS — enforced by `react/jsx-no-literals` (R4) and typed keys (R17) |

No violations → Complexity Tracking empty.

## Project Structure

### Documentation (this feature)

```text
specs/001-app-foundation/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   ├── ipc.md
│   └── social-links.schema.json
├── checklists/requirements.md
└── tasks.md             # /speckit-tasks
```

### Source Code (repository root)

```text
Cargo.toml                      # workspace: crates/launcher-core, src-tauri; edition 2024
rust-toolchain.toml             # channel = "stable", components rustfmt + clippy
crates/launcher-core/
├── Cargo.toml
├── config/social-links.json    # team-maintained, embedded (FR-006)
├── src/
│   ├── lib.rs
│   ├── paths.rs                # config/data dir resolution, identifier constant (R8)
│   ├── settings/               # model, load/save (atomic), validation
│   ├── memory.rs               # MemoryBounds (FR-013/014)
│   ├── data_dir/               # preflight, mover, journal, recovery (FR-012)
│   ├── social_links.rs         # embedded config, validation (FR-006/008)
│   ├── navigation.rs           # is_app_origin predicate (FR-007)
│   ├── logging/                # RotatingWriter, home redaction, init (FR-017/018a)
│   ├── error.rs                # CoreError (thiserror) + ErrorCode
│   └── ipc_types.rs            # ts-rs exported view types
└── tests/                      # integration: persistence, move + failure injection, rotation
src-tauri/
├── Cargo.toml
├── build.rs                    # tauri_build + AppManifest::commands
├── tauri.conf.json             # identifier, window, CSP, bundle (NSIS currentUser, macOS "-", 13.0)
├── capabilities/main.json
├── icons/
└── src/
    ├── main.rs
    ├── lib.rs                  # builder: single-instance first, plugins, webview hardening
    └── commands.rs             # thin adapters → launcher-core
ui/
├── package.json                # scripts: dev, build, typecheck, lint, test
├── tsconfig.json, vite.config.ts, .oxlintrc.json
├── index.html
└── src/
    ├── main.tsx, App.tsx
    ├── components/             # Sidebar, ErrorNotice (message + code + copy), ProgressBar
    ├── pages/                  # Home, Modpacks, Accounts, Settings
    ├── i18n/                   # index.ts (typed), fr.json
    ├── ipc/                    # commands.ts, errors.ts, generated/ (ts-rs)
    ├── styles/tokens.css       # single design-token source (FR-004)
    └── test/                   # setup, IPC mocks
.github/workflows/ci.yml        # check matrix + bundle matrix (R16)
```

**Structure Decision**: workspace layout from `CLAUDE.md` (`crates/`, `src-tauri/`, `ui/`);
`crates/pack-cli` and `backend/access-api` are created by features 10 and 07, not here.

## Follow-ups outside this feature

- Done (2026-11-25): ADR-008 (identifier), ADR-009 (Linux glibc baseline, supersedes the runner
  guidance in `prompts/01-foundation.md`, now updated), ADR-010 (TS 7 + oxlint); `pnpm -C ui lint`
  added to the definition of done in `CLAUDE.md` and the constitution (v1.0.1, PATCH).
- Manual prerequisite: generate the updater key pair (`cargo tauri signer generate`), private key
  outside the repository; wiring in feature 09.

## Complexity Tracking

> **Fill ONLY if Constitution Check has violations that must be justified**

None.
