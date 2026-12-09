# Implementation Plan: Game Launch

**Branch**: `06-game-launch` | **Date**: 2026-12-05 | **Spec**: [Game Launch](spec.md)

**Input**: [Feature specification](spec.md), [game launch brief](../../prompts/06-game-launch.md), and [project context](../../docs/project-context.md).

## Summary

Start the exact installed instance with the active entitled Microsoft account, the verified Mojang runtime, effective memory and the installed release's optional server. Reuse the prepared game handoff and account renewal. Supervise one launch per instance, keep diagnostics sanitized, and recover the native launcher window on exit. A valid cached account may play locally during a transport outage under the release qualification in [R2](research.md#r2-account-credentials-offline-policy-and-approval).

## Technical Context

**Language/Version**: Rust stable, edition 2024, and strict TypeScript. The planning host reports Rust 1.98.1. The workspace declares 1.90, and the existing sysinfo 0.40.4 dependency declares Rust 1.95. Use the existing CI toolchain policy. [Workspace manifest](../../Cargo.toml) · [CI configuration](../../.github/workflows/ci.yml) · [sysinfo registry metadata](https://crates.io/crates/sysinfo/0.40.4)

**Primary Dependencies**: Existing locked Tokio 1.54.1, Tauri 2.12.7, secrecy 0.10.3, sysinfo 0.40.4, ts-rs 12.0.1, React 19.3.1, TypeScript 7.0.2, Vite 8.3.8, Vitest 5.1.2 and Tauri JS API 2.12.5. Rust versions checked with `cargo info --offline` and frontend versions with `npm view <name>@<version> version` on the plan date. Reuse the existing lockfiles. [Cargo lockfile](../../Cargo.lock) · [Frontend manifest](../../ui/package.json) · [Frontend lockfile](../../ui/pnpm-lock.yaml)

**Storage**: Existing settings and secure account store, per-instance memory preferences in launcher work storage, credential-free launch recovery records, and in-memory sanitized diagnostics. [Data model](data-model.md)

**Testing**: Test-first core logic, feature 004 recorded inputs, loopback account transport and a controlled child process. Validate generated type drift, IPC selectors, French presentation, native window behavior and the existing platform matrix. [Quickstart](quickstart.md)

**Target Platform**: Windows, Linux and macOS as qualified by features 001 and 004. Test x64 and ARM64 against the existing compatibility matrix wherever the selected game, loader and runtime are qualified. [Desktop baseline](../001-app-foundation/spec.md) · [Game compatibility matrix](../004-game-and-loader-install/quickstart.md#compatibility-matrix)

**Project Type**: Existing desktop launcher with core, shell and UI separation.

**Performance Goals**: Responsive validation and console during a launch. Bound per-session and aggregate diagnostic memory under R5, transfer only bounded diagnostic pages, and coalesce console notifications. Keep filesystem verification and process waiting off the renderer.

**Constraints**: Credential-free diagnostics, verified local files, isolated instance roots, shared launch and mutation admission, narrow IPC, and actionable French UI. Cached-session fallback is disabled in release builds until reviewed build policy records the applicable approval and constitutional eligibility. [Launch contract](contracts/launch.md) · [Approval decision](research.md#r2-account-credentials-offline-policy-and-approval)

**Scale/Scope**: Local desktop sessions for eligible public installed packs. Vanilla is a compatibility qualification case. Restricted entitlements belong to feature 007.

## Constitution Check

| Principle | Pre-design and post-design result |
| --- | --- |
| I. Core / Shell / UI | Core owns eligibility, command preparation, child state, and sanitization. Shell adapts native window and IPC. UI displays safe data. |
| II. Frozen stack | Reuse locked dependencies and documented APIs. No new dependencies planned. |
| III. Secure by default | Use the existing account vault. Bind signed installed metadata and verified artifacts. Confine launcher-owned writes and reports. Raw credentials, commands, and paths are withheld from IPC. |
| IV. Reliability | Retain the lease until the child is reaped and use atomic recovery records. Support an eligible cached authenticated session for local play. |
| V. Testing | Use synthetic account data, recorded metadata and mock transports in CI. Native entitled launch stays in the manual matrix. |
| VI. UX | Show progress stages, actionable French errors, bounded live output and a recoverable window state. |
| VII. Distribution | Preserve the application identity, signing and updater workflow. Ordinary application exit waits for supervised sessions. |
| VIII. Compliance | Use the project's client registration and existing verified entitlement. Cached local play reuses an authenticated session. Synthetic or offline identities remain excluded. Approval qualification is a release gate. |
| IX. Language | Technical artifacts and stable identifiers are English. Launcher-generated user copy is French through i18n resources. |

## Project Structure

### Documentation (this feature)

```text
specs/006-game-launch/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── contracts/
│   ├── ipc.md
│   └── launch.md
└── quickstart.md
```

### Source Code (repository root)

```text
crates/launcher-core/
├── src/
│   ├── accounts/       # Account-bound secure launch acquisition
│   ├── install/        # Verified handoff and shared admission
│   ├── launch/         # Selection, command, process, recovery and diagnostics
│   ├── modpacks/       # Installed inventory and signed release selection
│   └── settings/       # Effective memory and window preference
└── tests/              # Launch fixtures, snapshots and controlled-child coverage
src-tauri/              # Command registration, events and window lifecycle
ui/src/                 # Modpacks, Settings, console, IPC and French i18n
```

**Structure Decision**: Extend the existing core, shell and UI. Keep launch state independent of the WebView and use the existing account, catalog, installation and settings services as authorities.

## Implementation Sequence

1. Establish fixture coverage for installed generation checks, account selection races, both metadata formats and the feature 004 snapshots. Wire eligibility, command preparation and spawn through core.
2. Implement child supervision, shared admission and restart reconciliation. Expose scoped state and preferences. Connect the Play action and French progress and errors.
3. Integrate native window preferences and restore behavior. Add bounded output, safe crash attribution, and copy and report actions.
4. Run the local and CI gates, then record native outcomes for the pinned feature 004 cases. Keep external approval and unavailable desktop checks visible in the validation record.

## Complexity Tracking

No constitutional exceptions are planned. Record any required change to credential handoff or release policy before implementation diverges from this plan.
