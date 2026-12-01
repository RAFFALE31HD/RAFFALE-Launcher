# Implementation Plan: Catalog and Modpack Manifests

**Branch**: `003-catalog-manifests` | **Date**: 2026-11-30 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification, [feature prompt](../../prompts/03-catalog-manifests.md), [project context](../../docs/project-context.md) and [ADRs](../../docs/decisions.md).

## Summary

Replace the Modpacks placeholder with the public RAFFALE catalog. Validate the detached catalog signature, cache the last complete verified publication, and fetch release manifests and cover images on demand with their signed integrity references. Provide a versioned public manifest format with portable destinations and durable optional-content preferences. Payload delivery, game installation, restricted access, and publishing automation remain with features 04, 05, 07 and 10.

## Technical Context

**Language/Version**: Rust stable, edition 2024, and the workspace's existing Tauri 2, React 19, strict TypeScript and Vite baseline. Use the repository's stable toolchain and existing CI matrix. The workspace version declaration and selected dependency metadata are recorded in [Cargo.toml](../../Cargo.toml) and [research R6](research.md#r6-dependencies).

**Primary Dependencies**: Add verification-only `minisign-verify 0.3.0` and the test-only `jsonschema 0.64.0` with default features disabled. Reuse the workspace HTTP, async, serialization, SHA-2, PNG, testing and IPC binding crates. Adopt the verified compatible SHA-2 patch for the manifest digest usage. No new frontend package. [Dependency evidence](research.md#r6-dependencies)

**Storage**: One atomic cache envelope in `<config_local_dir>/<identifier>/cache/catalog/` and a separate atomically written optional-preference document in the same application config root. Read instance state under the current data root. Keep validated release views and sanitized covers in a bounded in-memory cache. [Data model](data-model.md)

**Testing**: Core TDD with injected sources, public test keys, Wiremock and isolated filesystem fixtures. Check both JSON Schemas with an offline Draft 2020-12 validator. Verify UI through existing Vitest IPC mocks. Exercise the three-platform CI matrix and targeted WebKitGTK/WKWebView smoke checks. [Quickstart](quickstart.md)

**Target Platform**: Existing desktop support set from [feature 001](../001-app-foundation/spec.md).

**Project Type**: Desktop app, pure Rust core, shared publication contract for later tooling.

**Performance Goals**: Zero catalog calls on Home startup. Use one conditional catalog request for an unchanged publication, with no catalog body or signature download. Keep the last verified list responsive during refresh. Fetch manifests and covers on demand under the [publication budgets](contracts/publication.md#bounds).

**Constraints**: Only embedded keys and exact approved origins authorize trusted publication fetches. No authentication cookies, account tokens, provider secrets or remote URLs cross the catalog IPC. Persist only accepted cache records. Modpack payload and instance writes are out of scope. Keep the existing WebView CSP and project language policy.

**Scale/Scope**: Public curated catalog bounded by the [v1 publication contract](contracts/publication.md#bounds). Display the three requested loader families in acceptance fixtures. Playback, runtime compatibility and version reconciliation are owned by downstream features.

## Constitution Check

*GATE: Initial plan reviewed before research. Rechecked against Phase 1 contracts.*

| Principle | Initial gate | Post-design evidence |
| --- | --- | --- |
| I · Core / Shell / UI | Pass | Core verifies, caches and validates. Tauri adapts typed commands and generated outputs. React renders and localizes. The format is shared with future tooling. |
| II · Frozen stack | Pass | Dependencies researched with registry metadata and source references. Schema validation is test-only. Existing manifests and toolchains are unchanged in this planning phase. |
| III · Secure by default | Pass | Embedded catalog key, exact-byte verification, manifest and cover digests, portable path validation, origin boundaries, private-supplement boundary, sanitized IPC and config-root writes. Installer confinement remains a downstream requirement. |
| IV · Reliability | Pass | Conditional retrieval, bounded retry and concurrency, atomic cache activation, explicit stale status and config-root persistence independent of a data-directory move. |
| V · Testing | Pass | TDD, signed fixture coverage, isolated mock HTTP and explicit cross-OS CI gates. |
| VI · UX | Pass | French messages with retry or update guidance, progress steps, actionable scoped errors and placeholder images on all supported WebViews. |
| VII · Distribution | Pass | Inject the distinct catalog public key from an optional repository variable into the bundle build. Validate a configured artifact before enabling hosted delivery. |
| VIII · Compliance | Pass | Public browsing is separate from session authorization. Only authorized distribution sources may be published. |
| IX · Language | Pass | English code and contracts. French launcher-local strings in i18n, with publisher-provided French card descriptions rendered as plain text. |

## Project Structure

### Documentation (this feature)

```text
specs/003-catalog-manifests/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
└── contracts/
    ├── publication.md
    └── ipc.md
```

### Source Code (repository root)

```text
schemas/                         # Runtime-era canonical publisher schemas
crates/launcher-core/
├── src/catalog/                 # Types, validation, source, cache, preferences and service
├── src/error.rs
├── src/ipc_types.rs
└── tests/                       # Catalog fixtures, schema parity and HTTP integration
src-tauri/
├── build.rs
├── capabilities/main.json
└── src/                         # State and command/event adapters
ui/src/
├── pages/Modpacks.tsx
├── i18n/fr.json
└── ipc/                         # Typed wrappers, events, errors and generated bindings
```

**Structure Decision**: Extend the current workspace without a new crate or frontend service. Maintain the two canonical publisher schemas in `schemas/`. Export publication model and validation from the core for the future publisher. No production DNS, bucket or key changes are part of this plan.

## Complexity Tracking

No constitution exception is required.
