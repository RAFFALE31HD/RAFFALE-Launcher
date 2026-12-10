# Implementation Plan: Restricted-Access Modpacks and Files

**Branch**: `07-restricted-access` | **Date**: 2026-12-08 | **Spec**: [spec.md](spec.md)

**Input**: [Feature specification](spec.md), [feature prompt](../../prompts/07-restricted-access.md), and [project context](../../docs/project-context.md).

## Summary

Keep public catalogs and manifests public-only. Add an isolated authorization service for Minecraft identity proofs, live group checks, separately signed protected releases and supplements, and short-lived private delivery. Reuse the existing desktop account, installation, launch and publisher boundaries. Establish RAFFALE sessions with a backend lookup of the authenticated Minecraft profile. Develop the revised proof with mocked providers and gate the live adapter on recorded coverage for that lookup.

## Technical Context

**Language/Version**: Rust edition 2024 with the existing CI stable toolchain, Tauri 2, React and strict TypeScript. Use the current workspace manifest as the baseline. [Workspace](../../Cargo.toml)  
**Primary Dependencies**: Existing core libraries and isolated AWS service dependencies from [R6](research.md#r6--dependencies-and-operating-estimate).  
**Storage**: Private S3 for immutable protected metadata and payloads, regional DynamoDB for live access state, and account-scoped launcher state under existing local roots.  
**Testing**: Rust unit and mock integration tests, desktop IPC and Vitest tests, and disposable hosted validation after the provider approval gate.  
**Target Platform**: Existing Windows, Linux and macOS desktops, plus Linux Lambda.  
**Project Type**: Desktop launcher, restricted HTTP service, and publisher integration.  
**Performance Goals**: The first successful online refresh after a membership edit reflects that edit. Public browsing and unaffected public operations proceed independently of access-service health.  
**Constraints**: Bounded profile lookup, access sessions at most one hour, delivery grants at most 15 minutes, per the [feature prompt](../../prompts/07-restricted-access.md). Preserve player data and protect all credential material.
**Scale/Scope**: Initial manually managed RAFFALE groups and one regional private deployment. The [cost scenario](research.md#r6--dependencies-and-operating-estimate) is a planning assumption.

## Constitution Check

| Principle | Design gate |
| --- | --- |
| I | Core owns access, transactions and launch decisions. Tauri exposes safe views. The service shares only transport types and validation. |
| II | Retain the existing stack. Registry versions and justifications appear in R6. Lockfile and service MSRV must pass CI before adoption. |
| III | Allow the Minecraft access token only on the configured HTTPS session exchange and the fixed Minecraft profile lookup. Keep it transient and exclude secrets and signed URLs from logs and IPC. Block public access to private storage and verify signatures and hashes. |
| IV | Retain bounded retries, verified resume, durable reconciliation and player preservation. Verify live access for each restricted Play against the installed digest. Before public cached-session Play, verify that ineligible protected files are inactive and apply the feature 006 release policy. |
| V–VII | Test core and service first with mocks, add French recovery messages, use the existing desktop matrix and validate the isolated service separately. |
| VIII | Record coverage for the backend's authenticated Minecraft profile lookup before live qualification or production enablement. Existing app-ID allowlisting is recorded separately. |
| IX | Development artifacts and safe machine errors use English. Player text lives in the French i18n resources. |

The design uses mocked providers for implementation and validation before live qualification. The production proof gate remains open. The desktop binds protected responses to the active account and target and applies the decision ordering defined in the [HTTP](contracts/access-api.md) and [launcher](contracts/launcher.md) contracts.

Trigger session establishment from the core when the enabled restricted-access integration observes a verified online session for the active account. Run the exchange independently of sign-in completion and renderer navigation. Capture the account selection before sending the request and discard any result from a superseded selection.

## Project Structure

### Documentation (this feature)

```text
specs/007-restricted-access/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── contracts/
│   ├── access-api.md
│   ├── publication.md
│   └── launcher.md
└── quickstart.md
```

### Source Code (repository root)

```text
backend/access-api/                 # isolated gateway, proof, authorization and private delivery
crates/access-contract/             # shared wire records and pure validation
crates/launcher-core/src/access/    # account-scoped service client and safe projections
crates/launcher-core/src/catalog/   # private overlay alongside the public publication
crates/launcher-core/src/modpacks/  # protected ownership, cache scope and reconciliation
crates/launcher-core/src/launch/    # final access checks before spawn
crates/pack-cli/src/               # private staging, review, activation and readback
src-tauri/                          # IPC adapters and capabilities
ui/src/                             # projection, French status and recovery actions
docs/                               # membership procedure and deployment cost record
```

**Structure Decision**: Keep service infrastructure and AWS dependencies outside the desktop. Share only pure protected wire validation via a small contract crate. Keep public parser behavior and public publisher defaults strict. Native tests, the operator runbook, and guarded deployment are implementation work.

## Delivery Sequence

1. Implement the isolated proof and authorization service against fakes, typed wire contracts and private artifact validation.
2. Add private publication staging, review and reconciliation. Exercise hosted publisher adapters with mocks and an isolated target.
3. Integrate protected discovery, downloads, durable inventory and Play admission. Exercise account switch, refresh, revocation and recovery end to end.
4. Implement and validate the exchange with synthetic credentials and a mock profile provider in T042.
5. After T040 and T042, wire the live profile adapter, authorization and storage providers, gateway routes, and desktop opt-in for the [disposable qualification](quickstart.md#disposable-hosted-qualification) in T041.

## Complexity Tracking

No exception is requested. The production gate in Principle VIII and the public versus restricted authorization boundary must be retained in the task breakdown.
