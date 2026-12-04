# Tasks: Modpack Installation and Updates

**Input**: [Specification](spec.md), [plan](plan.md), [research](research.md), [data model](data-model.md), [installation contract](contracts/installation.md), [IPC contract](contracts/ipc.md) and [quickstart](quickstart.md).

**Tests**: The constitution requires test-first core development. Write and observe failing behavior tests before implementing the associated code. Use synthetic files, signed fixture publications and loopback transport in CI.

## Format

`[ID] [P?] [Story?] Description`. A `[P]` task can run concurrently with other marked tasks in its wave after the listed prerequisites are complete.

## Path Conventions

Paths in task descriptions are repository-relative. Runtime storage paths are defined in the [data model](data-model.md#storage). Retain the existing dependency lockfiles.

## Phase 1: Setup (Shared Infrastructure)

- [X] T001 [P] Create synthetic v1 and v2 release inputs, payloads, override ZIP recipes and expected inventories in `crates/launcher-core/tests/fixtures/modpacks/README.md` and `crates/launcher-core/tests/fixtures/modpacks/`. Include direct files, optional choices, both supported digest forms, a withdrawn publication, one added mod, one removed mod and one modified mod.
- [X] T002 [P] Build reusable mock-origin, signed-publication, isolated-root and fault-injection fixture helpers in `crates/launcher-core/tests/support/modpacks.rs`. Reuse existing test signing and feature 004 fixture patterns. Define helper inputs independently of T001 so the fixture files and helpers can be prepared in parallel.

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Establish the planner, trustworthy acquisition, persistence and coordination before connecting player actions.

- [X] T003 [P] Add failing pure planner tests in `crates/launcher-core/tests/modpack_diff.rs` for managed and unmanaged destinations, digest comparison, direct and archive inputs, obsolete files, option placements and generation mismatch. Keep fixtures in memory and perform zero I/O.
- [X] T004 [P] Add failing local HTTP and filesystem tests in `crates/launcher-core/tests/modpack_acquisition.rs` for mirror ordering, redirect and digest rules, signed-length transfer, reuse from both digest forms, interrupted transfer, poisoned receipts, archive membership and size checks, safe publication and pinned-cache eviction.
- [X] T005 [P] Add failing tests in `crates/launcher-core/tests/modpack_inventory.rs` for signed evidence reload, incompatible and incomplete records, largest valid inventory projection, two-root isolation, path confinement, and a portable pack ID that matches a work-area namespace name.
- [X] T006 [P] Add failing tests in `crates/launcher-core/tests/modpack_coordination.rs` for same-pack exclusion in both feature 004 and feature 005, root relocation exclusion, pinned standalone game targets and stale baseline rejection. Through the standalone game entry point, request a different game target for an idle, complete pack. Assert that the request cannot change the pinned game generation, active game files or complete pack record outside the pack transaction. Also cover verification that preserves the existing generation.
- [X] T007 Register the core module in `crates/launcher-core/src/lib.rs` and `crates/launcher-core/src/modpacks/mod.rs`. Define the bounded schema-1 records in `crates/launcher-core/src/modpacks/model.rs` for [Instance inventory.schemaVersion, Instance inventory.packId, Instance inventory.installedVersion, Instance inventory.status, Instance inventory.generation, Instance inventory.manifest digest, Instance inventory.prepared game generation, Instance inventory.managed entries, Instance inventory.optional choices](data-model.md#records-and-relationships) and [Managed entry.Canonical destination, Managed entry.last installed hash, Managed entry.expected size and verified blob identity, Managed entry.kind, Managed entry.placement and optional state](data-model.md#records-and-relationships).
- [X] T008 Implement the schema-1 writer, confined inventory read path and shared serialized size bound in `crates/launcher-core/src/modpacks/store.rs`. Update `crates/launcher-core/src/catalog/installed.rs` to project complete and incomplete records using that bound. Share [Instance inventory.schemaVersion, Instance inventory.packId, Instance inventory.installedVersion, Instance inventory.status](data-model.md#records-and-relationships) with the catalog, and verify the largest valid inventory remains readable.
- [X] T009 Implement exact public target resolution, snapshots of signed release evidence, and revalidation for installed and pending releases in `crates/launcher-core/src/catalog/source.rs`, `crates/launcher-core/src/catalog/service.rs`, and `crates/launcher-core/src/modpacks/release.rs` per [R1](research.md#r1-release-authority-and-catalogue-projection). Apply [Verified release evidence.Pack ID, Verified release evidence.version, Verified release evidence.catalog revision, Verified release evidence.verified catalog bytes and signature, Verified release evidence.manifest digest and exact manifest bytes](data-model.md#records-and-relationships).
- [X] T010 Normalize client-applicable inputs, reserve feature 004 destinations, and read confined file observations without mutating the instance in `crates/launcher-core/src/modpacks/snapshot.rs`, reusing `crates/launcher-core/src/install/storage.rs` and `crates/launcher-core/src/catalog/portable_path.rs`. Apply [Observed file.Destination, Observed file.file kind, Observed file.absence or actual identity, Observed file.known ownership](data-model.md#records-and-relationships) before planning and when rechecking prior states.
- [X] T011 Implement the I/O-free plan in `crates/launcher-core/src/modpacks/diff.rs` for [Plan.Baseline generation, Plan.exact target, Plan.desired options, Plan.acquisition requirements, Plan.ordered actions, Plan.forced-config candidates](data-model.md#records-and-relationships). Encode keep, place, replace, remove and relocate actions with expected prior states and cover initial install and reusable update behavior.
- [X] T012 Extend the role-aware transfer in `crates/launcher-core/src/install/endpoints.rs`, `crates/launcher-core/src/install/download.rs` and `crates/launcher-core/src/install/transfer_journal.rs` to reuse the existing feature 003 payload policy from `crates/launcher-core/src/catalog/endpoints.rs` on initial requests, mirrors and redirects. Implement canonical cache publication, verified reuse, SHA-256 lookup, resumable partials and pressure-based collection in `crates/launcher-core/src/modpacks/cache.rs` for [Transfer or cache entry.Source identity, Transfer or cache entry.expected size and digests, Transfer or cache entry.canonical SHA-512, Transfer or cache entry.partial validator if applicable](data-model.md#records-and-relationships).
- [X] T013 Implement bounded archive verification and cache staging in `crates/launcher-core/src/modpacks/overrides.rs`, reusing path and archive primitives from `crates/launcher-core/src/install/archive.rs`. Follow [target and acquisition](contracts/installation.md#target-and-acquisition) and [Transfer or cache entry.expected size and digests, Transfer or cache entry.canonical SHA-512](data-model.md#records-and-relationships). Verify declared entries and expanded bounds before publishing usable selected content.
- [X] T014 Integrate a shared per-pack mutation coordinator in `crates/launcher-core/src/install/coordination.rs`, `crates/launcher-core/src/install/service.rs` and `crates/launcher-core/src/settings/service.rs`. Hold the root lease for the full mutation, share pack admission with standalone game work, and expose reuse of the pin without recursive locking. Enforce [Instance inventory.prepared game generation, Plan.Baseline generation, Transaction journal.pack](data-model.md#records-and-relationships). Under the shared pack lock, enforce the pinned game generation of every complete pack, even when it is idle. Require the pack transaction for any standalone action that would change that generation. Allow standalone verification only when it preserves the pinned generation. Follow the [apply contract](contracts/installation.md#apply-and-recover).
- [X] T015 Add localized failure plumbing for pack actions in `crates/launcher-core/src/error.rs`, `crates/launcher-core/src/modpacks/error.rs` and `ui/src/ipc/errors.ts`. Cover safe parameters for unavailable releases, busy state, unmanaged conflicts, expired confirmations, invalid content, storage and failed retention per the [failure mapping](contracts/ipc.md#failure-mapping).

**Checkpoint**: Planner tests run without I/O. The cache accepts both manifest digest forms, and inventory, catalog and standalone game coordination tests pass.

## Phase 3: User Story 1 - Install a modpack (Priority: P1)

**Goal**: Prepare the verified game and loader, place the selected client payload and publish one complete isolated instance.

**Independent Test**: Install v1 from the signed fixture with a clean profile. Exercise two distinct packs, client/server options, override members, game-prepared-only state and a staged failure followed by retry. [SC-001 and SC-005](spec.md#measurable-outcomes)

### Tests for User Story 1

- [X] T016 [P] [US1] Add failing tests for install order, exact target and optional defaults, separate folders, no false completion, staged retry and published state in `crates/launcher-core/tests/modpack_install.rs`. During an initial installation, deliver a verified withdrawal after staging and before live writes. Assert that no live instance files are written and the target is never reported complete.
- [X] T017 [P] [US1] Add failing contract and UI tests in `src-tauri/src/modpack_ipc_tests.rs` and `ui/src/pages/Modpacks.pack-install.test.tsx` for exact selectors, absent/incomplete/complete state, progress, cancellation and French recovery. Register the Rust test module in `src-tauri/src/lib.rs`. Start with the install, list, cancel and initial resume IPC subset.

### Implementation for User Story 1

- [X] T018 [US1] Implement the durable journal format and validated reads and writes in `crates/launcher-core/src/modpacks/journal.rs` for [Transaction journal.Operation ID and intent, Transaction journal.pack, Transaction journal.baseline, Transaction journal.pinned target, Transaction journal.expected prior states, Transaction journal.staged references, Transaction journal.phase, Transaction journal.last safe error, Transaction journal.completion marker if committed](data-model.md#records-and-relationships).
- [X] T019 [US1] Implement initial staging, pinned initial-install resume, incomplete publication, game preparation handoff, verified apply and complete publication in `crates/launcher-core/src/modpacks/transaction.rs`, `crates/launcher-core/src/modpacks/recovery.rs` and `crates/launcher-core/src/modpacks/service.rs`. Enforce [Instance inventory.status, Instance inventory.generation, Instance inventory.prepared game generation, Plan.ordered actions, Transaction journal.phase](data-model.md#records-and-relationships) and the [durable transitions](data-model.md#durable-transitions). Keep production progress and cancellation tied to the coordinated operation. Recheck pack eligibility against the latest verified catalog before starting each acquisition batch, after staging and before live game or pack writes, and at safe boundaries between live writes. Stop on a verified withdrawal and preserve the appropriate recoverable state. Keep the pinned release on a failed catalog refresh or publication of a newer release of the same pack.
- [X] T020 [US1] Add local instance discovery, recovery-facing snapshots and same-publication catalog invalidation in `crates/launcher-core/src/modpacks/service.rs`, `crates/launcher-core/src/catalog/service.rs` and `crates/launcher-core/src/ipc_types.rs`. Apply the [instance state](contracts/ipc.md#views-and-events) to [Instance inventory.installedVersion, Instance inventory.status, Transaction journal.phase](data-model.md#records-and-relationships).
- [X] T021 [US1] Expose `modpack_instances_get`, `modpack_install`, `modpack_cancel`, `modpack_resume` for initial install, and both modpack events in `src-tauri/src/commands.rs`, `src-tauri/src/state.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs`, and `src-tauri/capabilities/main.json`. Export Rust IPC types to `ui/src/ipc/generated/` and add wrappers in `ui/src/ipc/commands.ts` and `ui/src/ipc/events.ts`.
- [X] T022 [US1] Integrate the pack install action, status, cancellation, initial resume and event reconciliation in `ui/src/pages/Modpacks.tsx`, `ui/src/pages/Modpacks.module.css` and `ui/src/i18n/fr.json`. Keep game readiness and pack completion distinct, and prevent competing game-only buttons during pack operations.

**Checkpoint**: One click produces a verified complete v1 instance and catalog status updates without a publication refresh.

## Phase 4: User Story 2 - Apply a published update and keep player content (Priority: P1)

**Goal**: Apply a pinned differential update with ownership checks, approval for forced configs and restart-safe resume and repair.

**Independent Test**: Seed v1, publish signed v2 and assert exact transfers and file outcomes. Exercise forced approval and refusal, collision, cancellation and crashes before and after live mutations. [SC-002, SC-003 and SC-005](spec.md#measurable-outcomes)

### Tests for User Story 2

- [X] T023 [P] [US2] Add failing v1-to-v2 tests in `crates/launcher-core/tests/modpack_update.rs` for the exact direct-file requests, obsolete removal, version change, preserved worlds/screenshots/options/custom files, optional preference reuse and an unmanaged destination conflict.
- [X] T024 [P] [US2] Add failing tests for edited and dropped configs, forced and unforced updates, decline, outdated approval and changed destination hashes in `crates/launcher-core/tests/modpack_config_approval.rs`.
- [X] T025 [P] [US2] Add failing fault and restart tests in `crates/launcher-core/tests/modpack_recovery.rs` for aborted staging, incomplete game or pack apply, committed-before-cleanup, game generation mismatch, stale baseline, new publication, verified withdrawal and damaged managed files. Exercise withdrawal during an active update after staging and before live writes, then between journaled live writes. Assert that the first case preserves the intact prior release and the second stops further writes and retains recoverable incomplete state. Contrast both with a failed catalog refresh or a verified newer release of the same pack, where the operation stays pinned.
- [X] T026 [P] [US2] Add failing IPC and UI contract tests in `src-tauri/src/modpack_update_ipc_tests.rs` and `ui/src/pages/Modpacks.pack-update.test.tsx` for Update available, confirmation binding, cancel, resume and repair, including stable French error presentation. Register the Rust test module in `src-tauri/src/lib.rs`.

### Implementation for User Story 2

- [X] T027 [US2] Apply planner update preconditions, obsolete-file actions and protected config decisions in `crates/launcher-core/src/modpacks/transaction.rs` and `crates/launcher-core/src/modpacks/service.rs`. Apply [Managed entry.last installed hash, Observed file.known ownership, Plan.exact target, Plan.ordered actions](data-model.md#records-and-relationships) and complete-catalog invalidation. Apply the same eligibility checkpoints as T019 during updates, including after any approval wait and before live writes. On verified withdrawal, preserve the prior complete record if intact. Otherwise stop at the next safe boundary and retain the incomplete record and journal. Preserve the pinned target on a failed catalog refresh or a verified newer release of the same pack.
- [X] T028 [US2] Bind approval to exact baseline, release and observed hashes, distinguish decline and changed observations, and persist safe intent in `crates/launcher-core/src/modpacks/approval.rs`, `crates/launcher-core/src/modpacks/transaction.rs` and `crates/launcher-core/src/modpacks/service.rs`. Apply [Plan.Baseline generation, Plan.forced-config candidates, Transaction journal.expected prior states](data-model.md#records-and-relationships) and the [apply contract](contracts/installation.md#apply-and-recover).
- [X] T029 [US2] Implement restart reconciliation, pinned resume, inventory repair and idempotent cleanup in `crates/launcher-core/src/modpacks/recovery.rs`, `crates/launcher-core/src/modpacks/journal.rs` and `crates/launcher-core/src/modpacks/service.rs`. Revalidate evidence, actual files, approval and game generation before repeating any destructive step. Apply [Transaction journal.pinned target, Transaction journal.expected prior states, Transaction journal.staged references, Transaction journal.completion marker if committed, Instance inventory.prepared game generation](data-model.md#records-and-relationships).
- [X] T030 [US2] Wire `modpack_update`, `modpack_confirm_overwrite` and `modpack_repair` and extend `modpack_resume` for updates in `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/main.json` and `ui/src/ipc/commands.ts`. Add confirmation data and failure types to `crates/launcher-core/src/ipc_types.rs` as needed and regenerate `ui/src/ipc/generated/`.
- [X] T031 [US2] Add update, force approval, resume and repair flows in `ui/src/pages/Modpacks.tsx`, `ui/src/pages/Modpacks.module.css` and `ui/src/i18n/fr.json`. Render affected configurations, decline without mutation, show incomplete recovery and refresh pack state from the terminal snapshot.

**Checkpoint**: The v2 fixture transfers only the changed and added direct files. World and personal content survive. Restart recovery cannot publish a partially applied target.

## Phase 5: User Story 3 - Manage optional files and the instance folder (Priority: P2)

**Goal**: Manage effective optional content and safely open or remove an instance with retained personal data.

**Independent Test**: Seed a complete instance and a second unrelated instance. Disable and re-enable a cached optional mod, reopen after a restart, open the directory and confirm deletion with a player-created world. [SC-004 and SC-006](spec.md#measurable-outcomes)

### Tests for User Story 3

- [X] T032 [P] [US3] Add failing tests in `crates/launcher-core/tests/modpack_options.rs` for qualified suffix rename and off-tree placement, occupied suffix or regenerated file, edited config retention, cache reuse without transfer, stale installed generation and preference recovery.
- [X] T033 [P] [US3] Add failing tests in `crates/launcher-core/tests/modpack_remove.rs` for scoped open, cancelled deletion, inactive edited files, errors during retention, interrupted post-move cleanup, withdrawn packs and preservation of shared dependencies.
- [X] T034 [P] [US3] Add failing contract and UI tests in `src-tauri/src/modpack_manage_ipc_tests.rs` and `ui/src/pages/Modpacks.instance.test.tsx` for installed choices, confirmation and decline, retained-folder selectors, and recoverable removal. Register the Rust test module in `src-tauri/src/lib.rs`.

### Implementation for User Story 3

- [X] T035 [US3] Implement optional placement, preference reconciliation and guarded re-enable in `crates/launcher-core/src/modpacks/options.rs`, `crates/launcher-core/src/modpacks/service.rs` and `crates/launcher-core/src/catalog/preferences.rs`. Apply [Optional state.Canonical option identity, Optional state.effective enabled state applied to the installed release, Managed entry.placement and optional state](data-model.md#records-and-relationships) and the [options contract](contracts/installation.md#options-and-deletion).
- [X] T036 [US3] Implement confirmed removal, unique recovery destination, inactive-file retention, conservative cleanup, restart recovery and confined directory resolution in `crates/launcher-core/src/modpacks/remove.rs` and `crates/launcher-core/src/modpacks/service.rs`. Apply [Retained instance.Pack ID, Retained instance.unique recovery identity, Retained instance.retained root and deletion intent until complete](data-model.md#records-and-relationships) and invalidate local catalog state when the active instance disappears.
- [X] T037 [US3] Wire `modpack_instance_options`, `modpack_set_optional`, `modpack_open_folder` and `modpack_delete` in `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/main.json`, `crates/launcher-core/src/ipc_types.rs` and `ui/src/ipc/commands.ts`. Use the existing authorized folder opener and regenerate `ui/src/ipc/generated/`.
- [X] T038 [US3] Integrate installed options, folder opening, deletion confirmation and retained-folder feedback in `ui/src/pages/Modpacks.tsx`, `ui/src/pages/Modpacks.module.css` and `ui/src/i18n/fr.json`. Include locally installed withdrawn packs and attach destructive actions only to current local state.

**Checkpoint**: Optional choices affect the live instance, cache hits need no network, and confirmed deletion preserves personal files and keeps shared dependencies usable.

## Final Phase: Polish & Cross-Cutting Concerns

- [X] T039 Run the [automated gate](quickstart.md#automated-gate) using `.github/workflows/ci.yml` as the platform reference. Record results, generated-type drift and test coverage for FR-001 through FR-011 in `specs/005-modpack-installation/validation.md`. Verify safe diagnostics and fixture-only CI traffic.
- [ ] T040 Exercise the [desktop checks](quickstart.md#desktop-checks) with a signed test publication and isolated data roots on available platforms. Record build and pack identities, transfers, recovery, preservation and any unavailable package or renderer checks in `specs/005-modpack-installation/validation.md`. Game launch validation remains in feature 006.

## Dependencies & Execution Order

### Phase Dependencies

- Setup T001–T002 precedes the test waves that use the fixture inputs and helpers.
- Foundational test wave T003–T006 comes before its implementation. T007 supplies the records for T008, T009 and T011. T010 supplies safe observations for T011. T012 supplies verified storage for T013. T014 and T015 are required before story wiring.
- US1 tests T016–T017 precede T018–T022. Journal format precedes transaction orchestration. Local view and progress precede shell and UI integration.
- US2 tests T023–T026 precede T027–T031. Implement update and confirmation before fault recovery and wire the combined command surface before the UI.
- US3 tests T032–T034 precede T035–T038. Complete option and removal behavior before exposing the new commands. Run T039 and T040 on the integrated feature.

### User Story Dependencies

```text
Setup → Foundation → US1 install → US2 update and recovery → US3 options and lifecycle
                                                        US1 + US2 + US3 → Validation
```

US2 and US3 can be tested against independent preseeded complete instances. US3 uses US2 recovery primitives for changes that span multiple durable records. Shared shell and UI files are integrated serially.

### Within Each User Story

Write and run the failing core and contract tests. Implement domain behavior and recovery before command wiring. Verify the independent story scenario through its normal entry point.

### Parallel Opportunities

| Wave | Parallel tasks |
| --- | --- |
| Setup | T001 fixture inputs and T002 harness helpers |
| Foundation | T003 pure planner, T004 acquisition, T005 inventory and T006 coordination tests |
| US1 | T016 core install tests and T017 install IPC/UI tests |
| US2 | T023 update, T024 approval, T025 recovery and T026 update IPC/UI tests |
| US3 | T032 optional files, T033 removal and T034 management IPC/UI tests |

## Parallel Example: User Story 1

After the foundation, one contributor writes the install scenarios in `crates/launcher-core/tests/modpack_install.rs` while another writes the IPC and UI assertions in T017. Integrate storage, service, shell and UI in that order after the failing tests are observed.

## Implementation Strategy

### MVP First

Complete setup, foundation and US1. Demonstrate a clean one-click install with the required game generation, enabled client payload and complete catalog status.

### Incremental Delivery

Add US2 to serve published updates, preserve player data and reconcile interrupted work. Add US3 for installed options and the instance lifecycle. Close with the cross-platform automated and desktop checks and report pending environments separately.

## Notes

- [Data model](data-model.md) governs persisted field constraints. Preserve feature 003 public formats and existing feature 004 game behavior.
- Feature 005 consumes the qualified game targets from feature 004. Unsupported processor backends remain unavailable for packs that require them.
