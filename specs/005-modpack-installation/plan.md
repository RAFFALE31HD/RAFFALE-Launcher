# Implementation Plan: Modpack Installation and Updates

**Branch**: `05-modpack-installation` | **Date**: 2026-12-02 | **Spec**: [spec.md](spec.md)

**Input**: [Feature specification](spec.md) and [planning prompt](../../prompts/05-modpack-install.md)

## Summary

Add a core modpack installer that resolves a verified public release, compares the installed inventory with the target and actual files, stages missing verified content, and applies a journaled update. It coordinates feature 004 preparation, preserves player files, applies optional choices, and publishes a compatible installed-state record to feature 003. The UI presents one install action, updates, recovery, optional controls, folder opening and confirmed deletion.

## Technical Context

**Language/Version**: Rust stable, edition 2024, workspace MSRV 1.90. Existing Tauri 2 and React/TypeScript shell. [Workspace](../../Cargo.toml) · [UI manifest](../../ui/package.json)

**Primary Dependencies**: Reuse the locked HTTP, async, ZIP, hashing, serialization and IPC libraries. No new dependency or version bump. [Dependency evidence](research.md#r7-dependencies-and-platforms)

**Storage**: Schema-1 instance inventory, a journal outside the active game tree, SHA-512 content cache, verified release evidence and retained player data under the selected data root. [Data model](data-model.md)

**Testing**: Pure planner tests without I/O. Filesystem and mock HTTP tests cover crash recovery, confinement, mixed mirrors, optional files and deletions. Shell and UI tests cover the supported IPC and French states. CI remains fixture-only.

**Target Platform**: Existing Windows, Linux and macOS desktop baseline. Feature 004 determines which game and loader targets are qualified. [Platform baseline](../001-app-foundation/spec.md) · [Feature 004 validation](../004-game-and-loader-install/validation.md)

**Project Type**: Existing desktop application with core, shell and presentation layers.

**Performance Goals**: The direct-file v1-to-v2 fixture transfers only the added and modified mods. Cached re-enable performs zero payload downloads. Reuse the bounded transport and extraction primitives with pack limits derived from the signed manifest. [Fixture targets](spec.md#measurable-outcomes) · [Budgets](research.md#r3-acquisition-and-cache)

**Constraints**: Public verified releases, confined writes, strong payload verification, explicit approval for forced configuration replacement, no player-data deletion, no false completion after interruption, and French UI from i18n.

**Scale/Scope**: One instance per public pack within the feature 003 catalog and manifest budgets. Feature 005 owns pack payload and instance lifecycle. Feature 004 owns the game and loader, feature 006 owns launch and feature 007 owns restricted content.

## Constitution Check

Both gates pass. Recheck during implementation if dependencies or storage boundaries change. [Constitution](../../.specify/memory/constitution.md)

| Principle | Before research | After design |
| --- | --- | --- |
| I. Core / shell / UI | Pass | Core owns planning, transfer, writes and recovery. Tauri adapts typed commands. |
| II. Frozen stack | Pass | Reuse exact locked versions, reviewed through registry metadata and existing changelogs. |
| III. Secure by default | Pass | Retain signed release binding, approved origins, strong hashes, confined writes and narrowly scoped IPC. |
| IV. Reliability | Pass | Use bounded transfer, resumable staging, atomic file writes and durable incomplete-state recovery. |
| V. Testing | Pass | Pure planner tests, mock HTTP and fault injection cover acceptance without live CI traffic. |
| VI. UX | Pass | One-click normal install, localized progress and recovery, explicit overwrite and deletion confirmation. |
| VII. Distribution | Pass | Existing app packaging and updater path remain in place. |
| VIII. Compliance | Pass | Payloads use approved publisher sources. Authenticated launch belongs to feature 006. |
| IX. Language | Pass | Development artifacts use English. Player-facing strings use the French resource. |

## Project Structure

### Documentation (this feature)

```text
specs/005-modpack-installation/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
└── contracts/
    ├── installation.md
    └── ipc.md
```

### Source Code (repository root)

```text
crates/launcher-core/src/
├── modpacks/                 # pure diff, inventory, cache, transaction and service
├── catalog/                  # verified release, option preferences and local status
├── install/                  # shared transfer, confinement, game preparation and coordination
└── ipc_types.rs
crates/launcher-core/tests/    # planner, mock acquisition, filesystem and restart tests
src-tauri/                    # commands, events, permissions and managed services
ui/src/                       # Modpacks controls, generated IPC types and French copy
```

**Structure Decision**: Keep modpack-specific policy in the core. Reuse feature 004 primitives through small role-aware interfaces and a shared root and instance coordinator. Preserve feature 003 catalog format and projection. [Research](research.md) · [Installation contract](contracts/installation.md) · [IPC contract](contracts/ipc.md)

## Complexity Tracking

No constitution exceptions. The transaction journal covers crash boundaries across multiple file replacements. The content cache decouples verified acquisition from destination writes and enables reuse without linking writable instance files to shared bytes.
