# Tasks: Game Launch

**Input**: [Specification](spec.md), [plan](plan.md), [research](research.md), [data model](data-model.md), [launch contract](contracts/launch.md), [IPC contract](contracts/ipc.md), and [quickstart](quickstart.md).

**Tests**: Use test-first development for the core and observe the failing behavior before implementing it. Use synthetic credentials, recorded upstream inputs, mock local services and a controlled child in CI.

## Format

`[ID] [P?] [Story?] Description`. A task marked `[P]` can run with other tasks in its listed wave after its prerequisites are satisfied.

## Path Conventions

Paths in task descriptions are repository-relative. Planned file names identify ownership for parallel work. Keep the existing dependency lockfiles.

## Phase 1: Setup (Shared Infrastructure)

- [ ] T001 [P] Create a controlled child fixture with portable spawn, output, crash-report and exit scenarios in `crates/launcher-core/tests/support/launch_child.rs`. Use the Rust test harness or an existing fixture entry point and ensure the child runs only under explicit fixture selection.
- [ ] T002 [P] Document the pinned launch inputs and expected coverage in `crates/launcher-core/tests/fixtures/launch/README.md` and add shared fixture builders in `crates/launcher-core/tests/support/launch.rs`. Reuse recorded feature 004 data, signed feature 005 inputs and loopback feature 002 account fixtures. Prepare synthetic account data and distinct installed and advertised server addresses. Record each affected XUID or client ID claim source, qualified omission, or pending status in `specs/006-game-launch/validation.md`.

## Phase 2: Foundational (Blocking Prerequisites)

- [ ] T003 [P] Add failing coordination and recovery tests in `crates/launcher-core/tests/launch_recovery.rs`. Cover same-instance contention, separate instances, stale and uncertain boot or process identity, PID reuse, same-boot blocking without a child identity, proven reboot recovery, pre-spawn and post-spawn interruption, normal cleanup and exclusion of installation, update, repair, option changes, removal and data relocation.
- [ ] T004 [P] Add failing state and projection tests in `crates/launcher-core/tests/launch_state.rs` for opaque selectors, per-session revision monotonicity, terminal outcomes, and safe diagnostics availability. Assert that public serialization excludes credentials, commands, native paths and process identity.
- [ ] T005 Register the launch module in `crates/launcher-core/src/lib.rs` and define the session state, revisioned safe projection and structured errors in `crates/launcher-core/src/launch/mod.rs`, `crates/launcher-core/src/launch/state.rs`, `crates/launcher-core/src/launch/error.rs` and `crates/launcher-core/src/error.rs`. Implement [Game session.Opaque session ID](data-model.md#records-and-relationships), [Game session.instance ID](data-model.md#records-and-relationships), [Game session.state](data-model.md#records-and-relationships), [Game session.revision](data-model.md#records-and-relationships), [Game session.stage](data-model.md#records-and-relationships), and [Game session.optional safe issue and diagnostics availability](data-model.md#records-and-relationships). Depends on T004.
- [ ] T006 Implement bounded, credential-free recovery records, confined atomic writes and conservative restart reconciliation in `crates/launcher-core/src/launch/recovery.rs`. Implement [Launch recovery record.Schema version](data-model.md#records-and-relationships), [Launch recovery record.opaque session ID](data-model.md#records-and-relationships), [Launch recovery record.instance ID](data-model.md#records-and-relationships), [Launch recovery record.spawn phase](data-model.md#records-and-relationships), [Launch recovery record.verified boot discriminator when available](data-model.md#records-and-relationships), and [Launch recovery record.verified platform process identity when available](data-model.md#records-and-relationships). Follow [R4](research.md#r4-spawn-preferences-and-supervision). Depends on T003 and T005.
- [ ] T007 Integrate recovery checks with the shared admission and settings leases in `crates/launcher-core/src/install/coordination.rs`, `crates/launcher-core/src/install/service.rs`, and `crates/launcher-core/src/settings/service.rs`. Apply [Launch selection.Canonical data root](data-model.md#records-and-relationships), [Launch selection.opaque data-root revision](data-model.md#records-and-relationships), and [Launch selection.portable instance ID](data-model.md#records-and-relationships). Reconcile unresolved launches before admitting Play or an affected mutation and before relocation under its exclusive lease. Keep launch-internal verification under the same guard. Depends on T006.

**Checkpoint**: State projections are safe and disputed instance liveness blocks conflicting launch and mutation work.

## Phase 3: User Story 1 - Play an installed modpack (Priority: P1)

**Goal**: Start the exact eligible installed release with the active entitled account, effective memory and optional installed server.

**Independent Test**: Run Play for a ready fixture, compare the managed process inputs for online and valid cached local sessions, and prove that stale or invalid state produces no child. [SC-001 through SC-003](spec.md#measurable-outcomes)

### Tests for User Story 1

- [ ] T008 [P] [US1] Add failing installed selection tests in `crates/launcher-core/tests/launch_selection.rs` for incomplete or damaged content, prepared-game mismatch, known withdrawal, failed refresh, available update, locally applicable edited configs and pre-feature installed records.
- [ ] T009 [P] [US1] Add failing account handoff tests in `crates/launcher-core/tests/launch_account.rs` for silent renewal, receipt-based expiry, entitlement or known denial, a warm offline cache, cold offline startup, an unqualified release with zero cached-session child spawns, reachability for server-bound play, missing required identity attributes, and account switch or removal before spawn.
- [ ] T010 [P] [US1] Add failing token-free launch snapshots and argument assertions in `crates/launcher-core/tests/launch_arguments.rs` and `crates/launcher-core/tests/fixtures/launch/expected/` for every feature 004 case, legacy and modern argument ordering, the stable Quick Play boundary, loader and platform rules, native paths, address formatting, global and instance memory, and unsupported substitutions.
- [ ] T011 [P] [US1] Add failing preference-storage tests in `crates/launcher-core/tests/launch_memory.rs` for bounds, absent and cleared overrides, stale generation, older profiles, pack update, data relocation and confirmed deletion followed by reinstall.
- [ ] T012 [P] [US1] Add failing service tests in `crates/launcher-core/tests/launch_process.rs` for distinct pre-spawn errors, signed withdrawal accepted during renewal, a failed refresh preserving an otherwise eligible selection, one child for repeated Play, lease lifetime through exit, bounded stream drainage before a console is attached and releasing admission after a spawn failure or exit. Use controlled processes only.
- [ ] T013 [P] [US1] Add failing command, event and UI tests in `src-tauri/src/game_launch_ipc_tests.rs` and `ui/src/pages/Modpacks.launch.test.tsx` for the coherent Play and memory selectors, account or inventory changes during the view read, stale-root requests and events with matching pack IDs and generations, unfamiliar-session events before the Play response or during reopen, delayed responses, progress reconciliation, actionable French errors, and blocked Play while unavailable or busy.

### Implementation for User Story 1

- [ ] T014 [US1] Resolve the verified installed selection in `crates/launcher-core/src/launch/selection.rs`, `crates/launcher-core/src/install/service.rs` and `crates/launcher-core/src/modpacks/service.rs` under shared admission. Implement [Launch selection.installed inventory generation](data-model.md#records-and-relationships), [Launch selection.release evidence and digest](data-model.md#records-and-relationships), and [Launch selection.prepared game generation](data-model.md#records-and-relationships). Expose a final check of locally accepted eligibility for T018 without refreshing. Apply [R1](research.md#r1-verified-launch-input). Depends on T008.
- [ ] T015 [US1] Provide core-only launch account acquisition and a synchronized pre-spawn recheck in `crates/launcher-core/src/accounts/mod.rs` and `crates/launcher-core/src/accounts/provider.rs`. Implement [Launch selection.active account selection revision](data-model.md#records-and-relationships), [Authorized launch identity.Verified profile UUID and name](data-model.md#records-and-relationships), [Authorized launch identity.account namespace](data-model.md#records-and-relationships), [Authorized launch identity.selection and credential revisions](data-model.md#records-and-relationships), [Authorized launch identity.expiry and connectivity mode](data-model.md#records-and-relationships), and [Authorized launch identity.optional profile-required attributes](data-model.md#records-and-relationships). Apply [R2](research.md#r2-account-credentials-offline-policy-and-approval) and the claim policy in [R3](research.md#r3-arguments-identity-and-server-addressing). Implement the default-disabled release policy in `crates/launcher-core/src/launch/policy.rs` and validate the affected profile claim evidence from T002. Synthetic tests can proceed for unresolved profiles. Depends on T002 and T009.
- [ ] T016 [US1] Persist and resolve launch memory in `crates/launcher-core/src/launch/preferences.rs` and connect its removal lifecycle in `crates/launcher-core/src/modpacks/remove.rs`. Implement [Effective preferences.Optional instance memory maximum](data-model.md#records-and-relationships), [Effective preferences.global maximum](data-model.md#records-and-relationships), and [Effective preferences.effective maximum](data-model.md#records-and-relationships). Apply [storage and lifecycle](data-model.md#storage-and-lifecycle). Depends on T011.
- [ ] T017 [US1] Build the separated JVM and game vectors in `crates/launcher-core/src/launch/arguments.rs`, reusing `crates/launcher-core/src/install/launch.rs` and adapting verified metadata access in `crates/launcher-core/src/install/mojang.rs` as needed. Implement [Launch command.Verified executable](data-model.md#records-and-relationships), [Launch command.instance working directory](data-model.md#records-and-relationships), [Launch command.ordered JVM arguments](data-model.md#records-and-relationships), [Launch command.main class](data-model.md#records-and-relationships), and [Launch command.ordered game arguments](data-model.md#records-and-relationships). Use the claim evidence from T002 and reject unresolved required attributes. Verify native and logging path resolution, safe placeholder expansion and the installed release's applicable join form. Apply [R3](research.md#r3-arguments-identity-and-server-addressing) and [R4](research.md#r4-spawn-preferences-and-supervision). Depends on T010 and T014–T016.
- [ ] T018 [US1] Orchestrate admission, checks, spawn and exit in `crates/launcher-core/src/launch/service.rs` and `crates/launcher-core/src/launch/process.rs`. Expose a coherent core launch view for T019. Record intent before child creation, integrate final guarded account and catalog eligibility checks immediately before spawn, supervise the direct child independently of the renderer, drain output without exposing it before diagnostics are integrated, and settle recovery after bounded cleanup. Use [session transitions](data-model.md#session-transitions) and the [launch contract](contracts/launch.md#admission-and-launch). Depends on T012 and T014–T017.
- [ ] T019 [US1] Register `game_launch_get`, `game_launch_start`, `game_launch_set_instance_memory` and `game-launch-changed` in `src-tauri/src/commands.rs`, `src-tauri/src/state.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs` and `src-tauri/capabilities/main.json`. Return the complete coherent instance and Play selectors from the core launch view. Include opaque root revision in snapshots and events and validate the returned selectors at admission. Register the test module and regenerate types under `ui/src/ipc/generated/`. Apply the [IPC contract](contracts/ipc.md). Depends on T013 and T018.
- [ ] T020 [US1] Add typed wrappers and selector-safe event reconciliation in `ui/src/ipc/commands.ts`, `ui/src/ipc/events.ts` and `ui/src/pages/Modpacks.launch.tsx`. Use launch-view selectors as returned. Subscribe before reading and refresh after gaps, data-root changes or window reopen. Coalesce a fresh read for an unfamiliar session on the current root. Ignore old-root events, late Play responses and superseded reads. Depends on T019.
- [ ] T021 [US1] Integrate Play, per-instance memory, pending states and translated recovery actions in `ui/src/pages/Modpacks.instances.tsx`, `ui/src/pages/Modpacks.tsx`, `ui/src/pages/Modpacks.module.css`, `ui/src/ipc/errors.ts` and `ui/src/i18n/fr.json`. Use the launch view as the selector authority. Confirm Play targets the installed generation even when a newer update is offered. Depends on T020.

**Checkpoint**: One Play action starts a ready fixture as the selected account and leaves the keep-visible launcher usable through exit.

## Phase 4: User Story 2 - Keep the launcher out of the way during play (Priority: P2)

**Goal**: Persist and apply the chosen visibility policy while supervision stays active.

**Independent Test**: Drive synthetic start and exit events with each preference, reopen the window during play, and exercise overlapping sessions. [SC-004](spec.md#measurable-outcomes)

### Tests for User Story 2

- [ ] T022 [P] [US2] Add failing default, persistence, validation and older-settings tests in `crates/launcher-core/tests/launch_window_settings.rs`.
- [ ] T023 [P] [US2] Add failing window lifecycle and settings IPC tests in `src-tauri/src/game_window_tests.rs` and renderer preference tests in `ui/src/pages/Settings.launch.test.tsx`. Cover spawn success versus acceptance, spawn failure, duplicate and overlapping events, reopening, abnormal exit, and ordinary quit while a child is supervised.

### Implementation for User Story 2

- [ ] T024 [US2] Add the defaulted persisted window mode to `crates/launcher-core/src/settings/mod.rs`, `crates/launcher-core/src/settings/service.rs`, `crates/launcher-core/src/launch/preferences.rs` and `crates/launcher-core/src/launch/service.rs`. Capture [Effective preferences.window behavior](data-model.md#records-and-relationships) at launch admission. Depends on T022 and T018.
- [ ] T025 [US2] Apply window behavior from supervised events in `src-tauri/src/window.rs` and `src-tauri/src/lib.rs`. Preserve the existing reopen path, restore once after the relevant group ends, and prevent ordinary exit while supervision is required. Apply [diagnostics and window behavior](contracts/launch.md#diagnostics-and-window-behavior). Depends on T023 and T024.
- [ ] T026 [US2] Add `settings_set_game_window_behavior` in `src-tauri/src/commands.rs`, `src-tauri/build.rs` and `src-tauri/capabilities/main.json`. Register the test module in `src-tauri/src/lib.rs`, add the wrapper in `ui/src/ipc/commands.ts` and regenerate settings bindings under `ui/src/ipc/generated/`. Apply the [IPC contract](contracts/ipc.md#commands). Depends on T025.
- [ ] T027 [US2] Add the localized selector in `ui/src/pages/Settings.tsx`, `ui/src/pages/Settings.module.css` and `ui/src/i18n/fr.json`. Reflect the stored selection, update errors and the saved preference for subsequent launches. Depends on T026.

**Checkpoint**: Visibility changes only after spawn, survives launcher restart as a preference and restores appropriately after an exit.

## Phase 5: User Story 3 - Diagnose a failed game session (Priority: P2)

**Goal**: Show bounded live output and safe, session-scoped crash diagnostics.

**Independent Test**: Use a controlled child to emit split credential canaries and exit abnormally with and without a report. Verify that the console, copy and report actions expose only sanitized content. [SC-005](spec.md#measurable-outcomes)

### Tests for User Story 3

- [ ] T028 [P] [US3] Add failing console tests in `crates/launcher-core/tests/launch_console.rs` for both streams, credential matches across chunks, control and invalid text, per-line, per-tail, response and multi-instance aggregate budget pressure, absent readers, cursor gaps, truncation and replacement of prior session diagnostics.
- [ ] T029 [P] [US3] Add failing crash attribution and exit tests in `crates/launcher-core/tests/launch_crash.rs` for normal and non-zero termination, supported signal outcomes, a pre-existing report, a new or changed report, ambiguous and linked files, read-time replacement, redacted content, report size and paging limits, and no eligible report.
- [ ] T030 [P] [US3] Add failing selector, event and player-action tests in `src-tauri/src/game_diagnostics_ipc_tests.rs` and `ui/src/pages/Modpacks.launch-diagnostics.test.tsx`. Verify French crash guidance, session and cursor matching, an unfamiliar current-root console event causing a fresh read, and delayed events or responses leaving the adopted session unchanged. Cover in-app report viewing, clipboard fallback, interval between terminal and final diagnostics, and no credential-bearing content or file paths.

### Implementation for User Story 3

- [ ] T031 [US3] Implement streaming sanitization, bounded tail retention and coalesced updates in `crates/launcher-core/src/launch/console.rs` and connect both output drains in `crates/launcher-core/src/launch/process.rs`. Implement [Session diagnostics.Session ID](data-model.md#records-and-relationships), [Session diagnostics.output sequence](data-model.md#records-and-relationships), [Session diagnostics.stream kind](data-model.md#records-and-relationships), [Session diagnostics.bounded sanitized text](data-model.md#records-and-relationships), and [Session diagnostics.truncation indication](data-model.md#records-and-relationships). Enforce per-session, IPC and aggregate budgets, preserving latest session descriptors and marking reclaimed text. Reuse home-path redaction and apply [R5](research.md#r5-output-reports-and-privacy). Depends on T028 and T018.
- [ ] T032 [US3] Implement confined report baseline and attribution in `crates/launcher-core/src/launch/crash.rs`. Implement [Session diagnostics.optional sanitized report](data-model.md#records-and-relationships). Verify file identity before returning a bounded, sanitized and pageable view, and leave the action unavailable for unsafe or ambiguous files. Depends on T029 and T031.
- [ ] T033 [US3] Integrate report attribution and terminal diagnostic readiness into `crates/launcher-core/src/launch/service.rs` and `crates/launcher-core/src/launch/state.rs`. Preserve the session ID across terminal and later availability revisions, and retire prior diagnostics on the next accepted launch for the same instance. Depends on T031–T032.
- [ ] T034 [US3] Expose `game_launch_console`, `game_launch_report` and `game-launch-console-changed` in `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs` and `src-tauri/capabilities/main.json`. Expose root-bound diagnostic paging without leaking the root path. Register tests, wire `ui/src/ipc/commands.ts` and `ui/src/ipc/events.ts`, and regenerate bindings under `ui/src/ipc/generated/`. Apply the [IPC contract](contracts/ipc.md). Depends on T030 and T033.
- [ ] T035 [US3] Render the live console, crash message, copy action and sanitized report view in `ui/src/pages/Modpacks.launch.tsx`, `ui/src/components/GameConsole.tsx`, `ui/src/pages/Modpacks.module.css` and `ui/src/i18n/fr.json`. Keep output inert, respect the retained session and cursor, handle missing reports and expose selectable sanitized output on clipboard failure. Depends on T034.

**Checkpoint**: A simulated crash yields actionable localized guidance and only safe diagnostics. A normal exit yields no crash message.

## Phase 6: Polish & Cross-Cutting Concerns

- [ ] T036 Run the [automated gate](quickstart.md#automated-gate) and record results in `specs/006-game-launch/validation.md`. Update the claim evidence created by T002. Cover each FR and SC, verify the generated IPC bindings and confirm fixture-only CI traffic and no credential canaries in exported diagnostics.
- [ ] T037 Record applicable project approval evidence for authenticated cached-session play in `specs/006-game-launch/validation.md` per [R2](research.md#r2-account-credentials-offline-policy-and-approval). Verify release builds deny fallback until reviewed build-time policy records applicable approval and constitutional eligibility. Leave native offline release qualification pending while evidence is unavailable. Retain synthetic test results and seek a spec and constitution decision if the applicable terms disallow the planned behavior.
- [ ] T038 Run [native qualification](quickstart.md#native-qualification) on available targets. Record game and loader pins, runtime, package, OS, architecture, menu or auto-join outcome, visibility and diagnostic actions in `specs/006-game-launch/validation.md`. Mark unavailable hosts pending. Execute offline native qualification only after T037 establishes admissibility.
- [ ] T039 Reconcile the manual menu checks deferred by feature 004 in `specs/004-game-and-loader-install/validation.md` with the results in `specs/006-game-launch/validation.md`. Carry over only observed native outcomes and leave unobserved checks pending.

## Dependencies & Execution Order

### Phase Dependencies

- Setup T001–T002 feeds tests across the feature. Foundation T003–T007 precedes production story integration.
- US1 T008–T013 precedes T014–T021. Verified sources, account acquisition and memory resolution precede command construction. The supervised child path precedes IPC and Play.
- US2 and US3 can begin their test waves once the supervised session behavior from T018 is available. Each can be exercised with controlled sessions independently of the other. Integrate shared shell and UI files in order, US2 first and US3 second.
- Final validation follows all stories. T037 can collect approval evidence independently of T036. T038 depends on the completed stories and observes the T037 gate for the offline case. T039 follows native observations from T038.

### Parallel Examples

| Wave | Independent work |
| --- | --- |
| Setup | T001 controlled child fixture and T002 recorded fixture composition |
| Foundation | T003 coordination and recovery tests and T004 session projection tests |
| US1 | T008 selection, T009 account, T010 arguments, T011 memory, T012 process and T013 IPC and UI tests |
| US2 | T022 settings persistence tests and T023 window, IPC and UI tests |
| US3 | T028 console, T029 crash attribution and T030 IPC and UI diagnostic tests |

## Implementation Strategy

### MVP First

Complete setup, foundation and US1. Demonstrate Play with the verified installed generation, correct memory, optional automatic join and same-instance exclusion. Use controlled local fixtures to validate warm authenticated offline behavior.

### Incremental Delivery

Add US2 window preferences and restoration. Add US3 live diagnostics and crash recovery actions. Finish with the integrated automated gate and record native acceptance and approval separately.
