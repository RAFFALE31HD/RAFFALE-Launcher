# Implementation Plan: Microsoft Multi-Account Sign-In

**Branch**: `002-microsoft-account-auth` | **Date**: 2026-11-29 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/002-microsoft-account-auth/spec.md`

## Summary

Add Microsoft sign-in, Minecraft eligibility checks, and durable account selection to the existing launcher. Use an external browser with PKCE and a loopback callback, with a user-initiated device-code recovery path. Keep identity-provider exchanges and credentials in Rust. React presents account summaries, progress, and translated recovery actions.

## Technical Context

**Language/Version**: Rust stable, edition 2024, workspace MSRV 1.90, and the existing Tauri 2, React 19, strict TypeScript and Vite baseline from the foundation feature and repository manifests.

**Primary Dependencies**: Reuse existing serde, tracing, thiserror, url, and ts-rs. New direct dependencies and rejected alternatives are recorded in [research.md](research.md). No new frontend dependency.

**Storage**: Versioned atomic account metadata in the app config directory. The OS credential store retains Microsoft refresh tokens. Short-lived session credentials and pending sign-in secrets remain in core memory.

**Testing**: Test-first Rust unit and integration tests, Wiremock provider fixtures, an in-memory failure-injectable token store, and Vitest tests using the existing mocked Tauri boundary. Run the existing Windows, Linux, and macOS CI matrix. Verify real sign-in independently with the approved app registration.

**Target Platform**: Existing desktop support matrix in [feature 001](../001-app-foundation/spec.md), with a usable OS credential store for persistent authentication.

**Project Type**: Existing desktop app and Rust core library.

**Performance Goals**: Account metadata loads independently of provider responses. Startup and account navigation stay responsive during renewal, browser sign-in, and credential-store operations. The existing foundation startup criterion remains in force.

**Constraints**: Provider URLs are centralized and injectable only by tests. No live provider calls in CI. Scrub secrets before logging or creating IPC errors. No embedded browser or app password field. Production account registration always requires provider-confirmed eligibility.

**Scale/Scope**: Local registrations for multiple accounts, one nullable active account, one cancellable interactive flow at a time, and at most one renewal per account. Game launch and external revocation are outside this feature.

## Constitution Check

*Gate evaluated before research and rechecked after design.*

| Principle | Gate and disposition |
| --- | --- |
| I | Provider, storage, cancellation and account rules are in the core. Tauri adapts the system browser and typed IPC. React displays state. |
| II | Keep the existing stack. Verify dependencies and alternatives in research. |
| III | Enforce secret isolation, allowlisted opener calls and app-owned paths. Narrow exceptions for the sign-in presentation payload and unavailable secure storage are recorded below. |
| IV | Use cancellable, bounded IO, serialized refresh, and atomic metadata. Keep local account metadata during outages. Installed-game offline policies remain owned by the launch feature. |
| V | Run provider fixtures without network access beyond local mock servers. Test negative paths, secret leakage and credential mutations before implementing core behavior. |
| VII–VIII | Existing distribution, legal and project constraints carry forward. Mojang approval is a prerequisite to live acceptance. |
| VI | Publish safe progress phases over IPC for sign-in, renewal and removal. Read transient device instructions from the authorized attempt snapshot. |
| IX | English implementation and artifacts. All player-facing text comes from French i18n resources, including the fixed, localized loopback completion response supplied to the core as data. |

**Post-design result**: Pass with the justified Principle III exceptions in Complexity Tracking. Provider discrepancies and live approval are tracked as validation prerequisites in research and quickstart.

## Project Structure

### Documentation (this feature)

```text
specs/002-microsoft-account-auth/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   └── ipc.md
└── checklists/
    └── requirements.md
```

### Source Code (repository root)

```text
crates/launcher-core/
├── src/accounts/
│   ├── mod.rs
│   ├── endpoints.rs
│   ├── provider.rs
│   ├── loopback.rs
│   ├── store.rs
│   ├── token_store.rs
│   └── avatar.rs
└── tests/
src-tauri/
├── build.rs
├── capabilities/main.json
└── src/{commands,lib,state}.rs
ui/src/
├── pages/Accounts.tsx
├── ipc/
├── i18n/fr.json
└── test/
```

**Structure Decision**: The app account service owns the workflow and token lifetimes. Export only safe response types with ts-rs. Extend existing error and command registration conventions. Reuse the UI error component and existing test runners.

## Complexity Tracking

| Violation | Why Needed | Simpler Alternative Rejected Because |
| --- | --- | --- |
| Principle III account IPC data limit | FR-002 requires the official verification address and public user code to reach the Accounts UI. Principle VI requires safe progress via IPC, so events carry only opaque identity, revision, operation and step metadata as applicable. FR-004 requires a skin head, supplied as bounded, re-encoded PNG bytes by a dedicated registered-account command. | An unrestricted browser or remote image load would widen the WebView trust boundary. Existing account summaries retain only UUID, username, and state. The user code is short-lived, visible only for the active attempt, and separate from the private device code. Binary skin data contains no original response metadata. |
| Principle III encrypted-file fallback deferred | Secure persistent fallback needs an independent key source that remains available after restart. Ship the native credential-store adapter and fail closed if the store is unavailable or locked. | A locally readable key stored alongside the ciphertext does not provide meaningful independent protection. A user-unlocked vault would change the silent-restart contract and needs its own recovery and UX design. |
