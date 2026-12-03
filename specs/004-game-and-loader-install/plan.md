# Implementation Plan: Minecraft, Java, and Mod Loader Installation

**Branch**: `004-game-and-loader-install` | **Date**: 2026-12-01 | **Spec**: [spec.md](spec.md)

**Input**: Feature 004 specification and the [installation prompt](../../prompts/04-game-and-loader-install.md).

## Summary

Add a core installation service that resolves a pinned Minecraft version and optional loader, builds a verified artifact inventory, and prepares the matching Mojang Java runtime, game, and loader. Reuse shared artifacts across instances. The same inventory drives progress, cancellation, durable resume, repair, and the launch handoff. Integrate headless Forge and NeoForge processors and handle legacy Forge installer metadata through a separate adapter. Use existing catalog selection for modpack targets and exercise vanilla through the core and validation harness. [Research](research.md)

## Technical Context

**Language/Version**: Rust stable, edition 2024, workspace minimum Rust 1.90. Existing Tauri 2 shell, React 19 and strict TypeScript. [Workspace](../../Cargo.toml), [UI manifest](../../ui/package.json)

**Primary Dependencies**: Reuse locked `reqwest` 0.13.5 with rustls, Tokio 1.54.1, `sha2` 0.11.3, serde, ts-rs, tempfile, fs4 and Wiremock. Add `sha1` 0.11.0, `tokio-util` 0.7.20, `zip` 9.9.0 with minimal features, and a direct reference to the already locked `regex` 1.13.2 for Mojang OS-version rules. Enable Tokio filesystem and process features. [Versions and rationale](research.md#r8-dependencies)

**Storage**: Shared `libraries/`, `assets/{indexes,objects}/`, `runtimes/<component>/<os-arch>/` and `versions/<id>/` below the configured data root, with relative inventory paths, verified artifact promotion, and resumable partials. [Data model](data-model.md)

**Testing**: Core TDD with recorded, attributable upstream JSON, Wiremock and isolated filesystem roots. CI executes the seven-case fixture matrix without external requests or player credentials. Native confinement is qualified separately with a benign write probe. The seven real-menu checks depend on feature 006 and use an entitled account. [Quickstart](quickstart.md)

**Target Platform**: Feature 001 desktop baseline. Target-aware resolution for Windows, Linux and macOS on x64 and ARM64 with explicit upstream availability and emulation handling. [Foundation platforms](../001-app-foundation/spec.md#clarifications), [Platform evidence](research.md#r2-mojang-java-and-platform-selection)

**Project Type**: Existing desktop application and reusable Rust core.

**Performance Goals**: Bound transfers and processor output. Reuse verified bytes across resume, repair, and equivalent installations. Report stage, file and byte counts, and transfer speed in MB/s. [Spec](spec.md#measurable-outcomes)

**Constraints**: Approved HTTPS endpoints by provider and artifact role, expected hashes, safe bounded ZIP handling, confined storage, no credentials in processors or installation IPC, player-data preservation, and no machine Java dependency. [Constitution](../../.specify/memory/constitution.md)

**Scale/Scope**: Vanilla and four loader families, including legacy Forge on 1.12.2 and 1.7.10. Feature 005 manages modpack payloads and the catalog's complete instance record. Feature 006 owns general game launch and consumes the typed launch handoff. [Spec](spec.md#assumptions)

## Constitution Check

| Principle | Before research | After design |
| --- | --- | --- |
| I · Architecture | Pass | Core resolves, downloads, executes install steps and validates. Tauri adapts typed commands and events. UI renders typed state. |
| II · Versions | Pass | Existing dependencies remain pinned. Proposed additions have registry, changelog and MSRV evidence in R8. |
| III · Security | Pass | Exact origin restrictions, mandatory expected hashes and OS-enforced processor write confinement. Processor-dependent installs fail closed when the platform boundary is unavailable. No account state crosses the installer boundary. |
| IV · Reliability | Pass | Verified partial reuse, atomic activation, a shared artifact lock, and exclusion between installation and a data-root move. An offline restart test proves the launch handoff makes no provider requests. Feature 006 verifies actual offline launch with a valid cached session. |
| V · Testing | Pass | Record upstream JSON and run the acceptance matrix against mock servers. Use small synthetic JARs and a fake process runner for automated processor cases. |
| VI · UX | Pass | Typed progress, cancel, retry and repair from Modpacks, with French text in i18n. Check supported WebViews. |
| VII · Distribution | Pass | Preserve feature 001 distribution targets and signed update pipeline. |
| VIII · Compliance | Pass | Fetch game, Java and loader content from original providers. Respect the existing entitlement flow. |
| IX · Language | Pass | Development artifacts in English. Localized player messages in UI resources. |

## Project Structure

### Documentation (this feature)

```text
specs/004-game-and-loader-install/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── contracts/
│   ├── installation.md
│   └── ipc.md
└── quickstart.md
```

### Source Code (repository root)

```text
crates/launcher-core/
├── src/
│   ├── install/            # targets, endpoints, resolution, downloader, staging, service
│   ├── install/loaders/    # Fabric, Quilt, Forge and NeoForge adapters
│   ├── catalog/            # resolve exact current pack release for game preparation
│   └── settings/           # shared data-root lease for install and relocation
└── tests/
    ├── fixtures/install/  # attributed upstream JSON and small local fixtures
    └── support/           # mock origins and processor runner
src-tauri/
├── src/                   # managed service, typed commands and events
├── build.rs
└── capabilities/main.json
ui/src/
├── pages/Modpacks.tsx
├── ipc/
└── i18n/fr.json
```

**Structure Decision**: Keep reusable downloading, metadata validation, archive handling, and launch preparation in `launcher-core`. Reuse the existing catalog, settings, atomic file writing, IPC errors, permissions and TypeScript generation.

## Complexity Tracking

No constitution exceptions requested. Processor execution requires a qualified platform backend with deny-by-default filesystem writes. Modern loader support remains unqualified on hosts without a proven backend. The Linux reference uses a private mount namespace with a writable stage. Windows and macOS need independent qualification on their native packaging paths. A test double can validate processor orchestration but cannot qualify a platform. [Installation contract](contracts/installation.md#archive-runtime-and-processor-boundary) · [Confinement research](research.md#r9-os-enforced-processor-confinement)
