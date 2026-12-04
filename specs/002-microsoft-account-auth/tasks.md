---
description: "Dependency-ordered implementation tasks for Microsoft multi-account sign-in"
---

# Tasks: Microsoft Multi-Account Sign-In

**Input**: [spec.md](spec.md), [plan.md](plan.md), [research.md](research.md), [data-model.md](data-model.md), [IPC contract](contracts/ipc.md), and [quickstart.md](quickstart.md).

**Prerequisites**: Run `$speckit-analyze` before implementation. Resolve critical findings against the constitution before starting code changes. Complete the automated checks in quickstart.md at each story checkpoint.

**Tests**: Write and observe the failing core tests before implementing their behavior. Provider and vault integration tests use local fixtures, injected endpoints, and a fault-injectable vault. Run live validation separately after Mojang approves the RAFFALE application.

**Organization**: Tasks follow story priority and explicit dependencies. Paths are relative to the repository root. Field citations use the entity names in data-model.md and code-style names for the fields described there.

## Format: `[ID] [P?] [Story?] Description`

- **[P]** means the task can run concurrently with other ready tasks in its phase that touch different files.
- Story labels apply only to the user story phases.

## Phase 1: Setup (Shared Infrastructure)

- [X] T001 Verify the approved dependency versions and release notes in `specs/002-microsoft-account-auth/research.md` R6, then declare the runtime and test dependencies with their planned feature flags in `Cargo.toml` and `crates/launcher-core/Cargo.toml`, and regenerate `Cargo.lock`. Keep OAuth transport on the chosen reqwest version and Wiremock dev-only.
- [X] T002 Scaffold the accounts module in `crates/launcher-core/src/accounts/mod.rs` and declare it in `crates/launcher-core/src/lib.rs`. Declare the minimal `TokenStore` interface in `crates/launcher-core/src/accounts/token_store.rs`. Add the shared fake to `crates/launcher-core/tests/support/accounts.rs` alongside reusable loopback provider fixtures, a controllable clock and token canaries. Keep native adapter behavior in T007. Test overrides must remain explicit test injection points.

## Phase 2: Foundational (Blocking Prerequisites)

- [X] T003 [P] Write red tests in `crates/launcher-core/tests/account_registry.rs` for metadata format, corrupt or unsupported data, invalid selection, atomic replacement and absence of credential data. Add fixture coverage for interrupted registration before and after vault creation, authoritative vault absence, and vault unavailability during intent recovery.
- [X] T004 [P] Write red tests in `crates/launcher-core/tests/account_settings.rs` for runtime client ID precedence, the build-injected fallback, missing configuration, and separation of production endpoints from injected test endpoints.
- [X] T005 [P] Write red tests in `crates/launcher-core/tests/account_token_store.rs` using the T002 interface and fake for add, read, replace, delete, account and client isolation, and missing, locked, denied and unavailable storage. Include startup-vault unavailability and error sanitization.
- [X] T006 [P] Add the stable account error codes and sanitized IPC conversion in `crates/launcher-core/src/error.rs` and verify the code list against `specs/002-microsoft-account-auth/contracts/ipc.md`. Account errors and traces must exclude raw credentials, query values, headers, payloads and backend error strings.
- [X] T007 [P] Implement the credential namespace and native `TokenStore` adapter in `crates/launcher-core/src/accounts/token_store.rs` after T005 and T006. Implement the native keyring adapter with a blocking executor boundary, error classification, restart-required initialization handling and one-item replacement. Bind `CredentialStore.service`, `CredentialStore.accountLabel`, `CredentialStore.namespaceFingerprint` and `CredentialStore.refreshToken` to data-model.md, Credential Store. Run T005 using the fixture prepared in T002.
- [X] T008 [P] Implement versioned atomic metadata in `crates/launcher-core/src/accounts/store.rs` and the config path in `crates/launcher-core/src/paths.rs` after T003 and T006. Apply data-model.md, Persisted Account Registry, to `AccountRegistry.schemaVersion`, `AccountRegistry.registrations`, `AccountRegistry.activeUuid`, `AccountRegistry.recoveryState`, `RegisteredAccount.uuid` and `RegisteredAccount.username`. Preserve corrupt data and reserve a credential-free recovery record. Leave operation-specific recovery to the stories.
- [X] T009 [P] Implement the central provider endpoints and client ID resolution in `crates/launcher-core/src/accounts/endpoints.rs` after T004 and T006. Use the existing config convention and inject the compile-time value through `RAFFALE_MSA_CLIENT_ID` in `.github/workflows/ci.yml` for bundle builds. Keep CI test builds independent of the configured ID. Cover FR-010.
- [X] T010 Define the account service state, provider and browser interfaces, and safe snapshots in `crates/launcher-core/src/accounts/mod.rs` and `crates/launcher-core/src/ipc_types.rs` after T007–T009. Test validation and serialization before implementing. Apply data-model.md, In-Memory State, to `AccountSession.uuid`, `AccountSession.generation` and `AccountSession.state`. Keep secret-bearing types private to the core and preserve separately typed snapshot revisions.

**Checkpoint**: Core metadata, native credential-store boundary, test doubles, error mapping shape and configuration are ready.

## Phase 3: User Story 1 - Add a Minecraft Java account (Priority: P1)

**Goal**: Register an eligible account and show its identity through the browser flow or device-code fallback.

**Independent Test**: With an empty registry and mocked Microsoft, Xbox, Minecraft and vault fixtures, complete each sign-in path in a separate run. Assert the correct active account, skin or placeholder, localized failure matrix and cancellation behavior without using US2 or US3.

### Tests for User Story 1

- [X] T011 [P] [US1] Write failing browser callback tests in `crates/launcher-core/tests/account_loopback.rs` for port allocation, exact redirect URI reuse, correct state, unrelated requests, duplicate replies, terminal errors, timeout, and cancellation (FR-001, FR-003, SC-001).
- [X] T012 [P] [US1] Write failing provider-chain and device-authorization tests in `crates/launcher-core/tests/account_provider.rs` for the planned grant, eligibility and profile checks, polling deadlines and cancellation, all FR-009 outcomes, and ambiguous or malformed responses (SC-001, SC-004). Assert generic denial remains distinct from app-registration rejection and use the ownership policy in research R2.
- [X] T013 [P] [US1] Write failing sign-in service tests in `crates/launcher-core/tests/account_sign_in.rs` for both paths, first selection, repeat sign-in, target mismatch, abandoned or stale attempts, cancellation immediately before and after committing begins for new registration, same-client replacement and a namespace change, an injected failure at each durable write, pending versus terminal outcomes, and restart recovery with present, missing and unavailable vault items. Use canary credentials and assert safe snapshots, errors and logs (FR-001–FR-005, FR-008, FR-010, SC-005).
- [X] T014 [P] [US1] Write failing avatar verification tests in `crates/launcher-core/tests/account_avatar.rs` for a valid fixture, invalid hash, rejected origin, oversized input and crop or decode failure (FR-004).
- [X] T015 [P] [US1] Write failing mocked IPC/UI tests in `ui/src/pages/Accounts.sign-in.test.tsx` and `ui/src/ipc/errors.test.ts` for add, list, attempt read, fallback, cancellation, avatar and safe progress events. Cover rediscovery after leaving and returning to Accounts, an older attempt reply after a newer attempt event, a delayed empty reply after a newer event, equal-revision snapshot enrichment, and French restart guidance for pending registration, device instruction expiry, missing client ID and all FR-009 French messages.

### Implementation for User Story 1

- [X] T016 [P] [US1] Implement the bounded callback listener in `crates/launcher-core/src/accounts/loopback.rs` after T011 and T013. Apply data-model.md, In-Memory State, to `BrowserCallback.redirectUri`, `BrowserCallback.verifier`, `BrowserCallback.state`, `BrowserCallback.listener` and `BrowserCallback.consumed`. Return fixed localized text supplied by the shell and keep response content independent of callback parameters.
- [X] T017 [P] [US1] Implement the browser exchange, device authorization and Xbox/Minecraft eligibility chain in `crates/launcher-core/src/accounts/provider.rs` after T012. Apply data-model.md, In-Memory State, to `DeviceAuthorization.deviceCode`, `DeviceAuthorization.pollingTimer`, `DeviceAuthorization.userCode`, `DeviceAuthorization.verificationUri` and `DeviceAuthorization.expiresAt`. Use the R1–R3 grant, polling and error rules, bounded requests and isolated typed DTOs.
- [X] T018 [P] [US1] Implement verified skin retrieval, head and overlay extraction, bounded re-encoding and placeholder handling in `crates/launcher-core/src/accounts/avatar.rs` after T014. Apply data-model.md, In-Memory State, to `Avatar.uuid` and `Avatar.png`. Use the fixed texture endpoint from T009 and research R5.
- [X] T019 [US1] Implement attempt coordination in `crates/launcher-core/src/accounts/mod.rs` after T013 and T016–T018. Apply data-model.md, In-Memory State, to `SignInAttempt.id`, `SignInAttempt.targetUuid`, `SignInAttempt.method`, `SignInAttempt.phase` and `SignInAttempt.deadlines`. Apply data-model.md, Canonical Field Constraints, to `CurrentAttemptView.revision` and `CurrentAttemptView.attempt`. Gate final writes on the current attempt and account generation, publish safe phase updates and expose a discoverable current snapshot, and use bounded avatar fetching independently of session readiness.
- [X] T020 [US1] Implement durable registration, interrupted-add recovery and existing-account replacement in `crates/launcher-core/src/accounts/store.rs` and `crates/launcher-core/src/accounts/mod.rs` after T019. Apply data-model.md, Mutation and Crash Recovery, to `RegistrationIntent.accountMetadata`, `RegistrationIntent.vaultLocation`, `CredentialReplacement.oldVaultLocation` and `CredentialReplacement.newVaultLocation`. Run T003 and T013 against the completion and recovery paths, including the serialized cancellation cutoff before the first durable write, startup-only reconciliation, pending versus terminal results, orphan intent discard, and old-client cleanup.
- [X] T021 [P] [US1] Add the French sign-in, fallback, expiry, avatar, callback, recovery-pending, progress and error strings to `ui/src/i18n/fr.json` after T015. Keep all provider content out of localization and include actionable recovery text for FR-009 and FR-010.
- [X] T022 [US1] Wire account service state, trusted system-browser handoff, callback copy, command registration and main-window capabilities in `src-tauri/src/state.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`, `src-tauri/build.rs` and `src-tauri/capabilities/main.json` after T020–T021. Implement `accounts_list`, `accounts_add`, `accounts_attempt`, `accounts_use_device_code`, `accounts_cancel` and `accounts_avatar` with safe phase events for sign-in and list invalidation on registry changes. Support omitted attempt ID for rediscovery and return the shared revision even when the current attempt is null.
- [X] T023 [US1] Integrate typed wrappers, progress listeners, current attempt rediscovery, cross-attempt revision ordering, stable error lookups and the first-sign-in Accounts view in `ui/src/ipc/commands.ts`, `ui/src/ipc/events.ts`, `ui/src/ipc/errors.ts` and `ui/src/pages/Accounts.tsx` after T021–T022. Regenerate bindings in `ui/src/ipc/generated/` from Rust and run T015. Render only sanitized PNG replies or the bundled placeholder.

**Checkpoint**: US1 passes with both mocked sign-in flows. The application can show a durable registration and a safe error state.

## Phase 4: User Story 2 - Switch or remove accounts (Priority: P2)

**Goal**: Persist account selection and safely remove only the chosen account.

**Independent Test**: Seed two registered accounts and two vault entries. Select the second account, reopen the registry, remove the selected account, and confirm the remaining registration and vault item are intact. Repeat with an injected deletion failure and retry.

### Tests for User Story 2

- [X] T024 [P] [US2] Write failing core tests in `crates/launcher-core/tests/account_management.rs` for persisted selection, active and inactive removal, tombstone recovery, account-scoped cleanup, authoritative absence, concurrent stale sign-in or renewal completions, and token canary logs (FR-005, FR-006, FR-008, SC-002, SC-005).
- [X] T025 [P] [US2] Write failing mocked contract tests in `ui/src/pages/Accounts.management.test.tsx` for `accounts_select`, `accounts_remove` and the removal branch of `accounts_retry`. Cover accepted selection, idempotent removal, pending deletion, French recovery copy, removal steps and out-of-order snapshots.

### Implementation for User Story 2

- [X] T026 [US2] Implement atomic selection and account-scoped credential erasure in `crates/launcher-core/src/accounts/mod.rs` and `crates/launcher-core/src/accounts/store.rs` after T024. Apply data-model.md, Persisted Account Registry and Mutation and Crash Recovery, to `AccountRegistry.activeUuid`, `RemovalTombstone.uuid` and `RemovalTombstone.vaultLocation`. Invalidate generations, discard in-memory sessions and avatars, and finish pending removals before reusing affected accounts.
- [X] T027 [US2] Wire `accounts_select`, `accounts_remove` and retry of a pending removal through `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs` and `src-tauri/capabilities/main.json` after T026. Publish safe removal steps and emit the list invalidation for visible changes, including a transition into pending removal.
- [X] T028 [US2] Integrate account-management wrappers, selection, removal progress and retry states in `ui/src/ipc/commands.ts`, `ui/src/pages/Accounts.tsx` and `ui/src/i18n/fr.json` after T027. Run T025 and verify a removing row offers recovery actions without being selectable.

**Checkpoint**: US2 passes using seeded accounts with no live sign-in or renewal.

## Phase 5: User Story 3 - Resume an authorized session (Priority: P2)

**Goal**: Recover an authorized session silently and surface actionable states for revocation, unavailable storage or offline startup.

**Independent Test**: Start from a seeded registry and vault. Restart with valid, renewable, revoked, offline and storage-unavailable fixtures. Verify retained selection, appropriate state, no interactive prompt in valid cases, and generation-safe token rotation.

### Tests for User Story 3

- [X] T029 [P] [US3] Write failing renewal and restart tests in `crates/launcher-core/tests/account_renewal.rs` for active-account startup, renewal on selection, expiry while the same account stays active, overdue expiry after app resume, timer cancellation, single-flight refresh, replacement and missing refresh tokens, expiry, reauthentication, transient offline, vault write failure and concurrent removal during renewal. Inspect logs, snapshots and metadata for token canaries (FR-006–FR-008, SC-003, SC-005).
- [X] T030 [P] [US3] Write failing mocked contract tests in `ui/src/pages/Accounts.renewal.test.tsx` for background recovery, safe renewal steps, `accounts_retry` on a registered account, and targeted `accounts_add` when reauthentication is required. Assert the UI preserves the account during an outage and shows the correct French recovery action.

### Implementation for User Story 3

- [X] T031 [US3] Implement the refresh grant and provider-stage denial mapping in `crates/launcher-core/src/accounts/provider.rs` after T029, following research R3 and R4. Apply data-model.md, Credential Store, to `CredentialStore.refreshToken`, `SessionCredentials.microsoftAccessToken`, `SessionCredentials.xboxTokens`, `SessionCredentials.xboxUserHash`, `SessionCredentials.minecraftAccessToken` and `SessionCredentials.expiry`.
- [X] T032 [US3] Implement asynchronous startup and per-account renewal coordination in `crates/launcher-core/src/accounts/mod.rs` and `crates/launcher-core/src/accounts/token_store.rs` after T031. Apply data-model.md, In-Memory State, to the transitions of `AccountSession.generation` and `AccountSession.state`. Schedule active-account renewal at expiry and recheck overdue deadlines on resume. Apply data-model.md, In-Memory State and Canonical Field Constraints, to `AccountSession.renewalDeadline`. Finish pending storage recovery first, rotate under generation checks, reject writes after removal, and preserve metadata on transient failure.
- [X] T033 [US3] Connect nonblocking startup renewal, renewal on selection, reevaluation after app resume, safe progress events and the renewal branch of `accounts_retry` in `src-tauri/src/lib.rs`, `src-tauri/src/state.rs` and `src-tauri/src/commands.rs` after T032. Verify the main-window event and capability contract with T030.
- [X] T034 [US3] Render localized retry and reauthentication actions, session state, renewal steps and offline handling in `ui/src/pages/Accounts.tsx` and `ui/src/i18n/fr.json` after T033. Preserve the selection and run T030.

**Checkpoint**: US3 passes with seeded accounts and deterministic provider and vault responses.

## Phase 6: Polish & Cross-Cutting Concerns

- [X] T035 Verify cross-story diagnostics and IPC boundaries in `crates/launcher-core/tests/account_sign_in.rs`, `crates/launcher-core/tests/account_management.rs`, `crates/launcher-core/tests/account_renewal.rs` and `ui/src/ipc/errors.test.ts`. Run the hostile-response, raw credential error, stale attempt and concurrent removal cases and assert SC-005 with the captured log output.
- [ ] T036 Verify all automated commands in `specs/002-microsoft-account-auth/quickstart.md` and the existing three-OS CI workflow in `.github/workflows/ci.yml`. Confirm regenerated bindings in `ui/src/ipc/generated/` match the committed outputs and update the setup notes in `README.md` without app identifiers or secrets.
- [ ] T037 Run the live validation in `specs/002-microsoft-account-auth/quickstart.md` after Entra configuration and Mojang approval, and record results in `specs/002-microsoft-account-auth/validation.md`. Verify both grants, licensing class, profile and skin, OS vault behaviors, second-account switching, restart and removal. Keep this task pending until its external prerequisite and live checks are complete.


Local verification passed on Linux: Rust formatting, workspace Clippy, workspace Nextest, UI typecheck, UI lint, UI tests and frontend build. The generated IPC bindings are identical after a fresh test run.

- T036 remains open for the GitHub Actions matrix and the committed-binding comparison. The workflow configuration and local binding regeneration were verified.
- Mojang approved the submitted application ID. The maintainer confirmed the live browser sign-in and account persistence and removal. T037 remains open for the remaining checks in the [live validation record](validation.md).

## Dependencies & Execution Order

### Phase Dependencies

- Setup precedes Foundation. T002 supplies the vault interface and fake before T005. T005 precedes the native adapter in T007.
- Foundation precedes US1. Execute US1 before US2, then US3, to avoid concurrent edits to the shared service and UI. US2 and US3 acceptance suites seed their preconditions independently of live sign-in.
- The final phase follows all story checkpoints. Entra registration and Mojang application review can progress alongside mocked development. Only T037 depends on their completion.

### User Story Dependencies

```text
Setup -> Foundation -> US1 sign-in -> US2 account management -> US3 renewal -> automated validation
Entra registration -> Mojang approval -> live validation after automated validation
```

### Within Each User Story

- Write failing contracts and core tests first. Implement the core before shell integration and the UI.
- Run the named independent test at each checkpoint. Retain seeded fixtures as regression tests when adding later stories.
- Check off tasks only after their checks pass. Apply the constitution's repository-wide formatting, linting and testing gates.

### Parallel Opportunities

- Foundation tests T003–T005 can be authored separately. T007–T009 can proceed in parallel once their tests and T006 are ready.
- Tests for each story use separate files. Shared service, command and UI integration tasks remain ordered.

## Parallel Examples

- **US1**: Author T011–T015 in parallel. Once their prerequisites are ready, implement T016–T018 in separate core modules, then integrate in T019.
- **US2**: Author T024 and T025 in parallel once US1 passes, then implement T026–T028 in order.
- **US3**: Author T029 and T030 in parallel once US2 passes, then implement T031–T034 in order.

## Implementation Strategy

### MVP First (User Story 1 Only)

Complete Setup, Foundation and US1. Demonstrate browser sign-in, device-code fallback, eligibility errors and registered identity with mocks. Validate this slice on its own before extending the Accounts page.

### Incremental Delivery

Add persisted selection and removal, then silent renewal and recovery. Verify each increment against its fixtures and record real-provider acceptance only after live validation.

### Parallel Team Strategy

Separate fixture authorship, provider and avatar implementation during US1. Serialize edits to `crates/launcher-core/src/accounts/mod.rs`, `src-tauri/src/commands.rs` and `ui/src/pages/Accounts.tsx`.

## Notes

- R1–R6 refer to research.md. FR and SC identifiers refer to spec.md.
- Apply the exceptions already documented in plan.md. Keep the core credential store fail-closed when no secure backend is available.
- UI strings belong in the French translation catalog. Implementation, test names, diagnostics and developer artifacts use English.
