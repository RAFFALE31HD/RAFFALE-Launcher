---

description: "Implementation tasks for Minecraft, Java, and mod loader installation"
---

# Tasks: Minecraft, Java, and Mod Loader Installation

**Input**: Design documents from `/specs/004-game-and-loader-install/`

**Prerequisites**: plan.md (required), spec.md (required for user stories), research.md, data-model.md, contracts/

**Tests**: Follow [Constitution V](../../.specify/memory/constitution.md#v-testing). Write and observe failing core tests before implementing the corresponding behavior. CI uses recorded metadata, mock servers and synthetic payloads.

**Organization**: Each story has an independent acceptance checkpoint. The progress and repair stories reuse the verified installation pipeline.

## Format

- **[P]** identifies independent tasks with disjoint file ownership within a listed work wave.
- **[US1]**, **[US2]**, and **[US3]** identify the three user stories in [spec.md](spec.md).
- Task paths are relative to the repository root. Field references point to the canonical [data model](data-model.md#installation-identity-and-inventory).

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Prepare feature dependencies and reusable, offline test inputs.

- [ ] T001 Wire the approved Rust dependencies and features into `Cargo.toml` and `crates/launcher-core/Cargo.toml`. Update `Cargo.lock` and verify the selected features and workspace MSRV against [R8](research.md#r8-dependencies).
- [ ] T002 Capture the [seven-case matrix](quickstart.md#compatibility-matrix) metadata and checksum provenance in `crates/launcher-core/tests/fixtures/install/` with a `README.md` naming sources, retrieval dates, and substitutions. Include both legacy Forge archive shapes, Mojang platform and legacy native cases, and NeoForge without declared output hashes. Use synthetic payloads and no upstream game or loader binaries in the repository.
- [ ] T003 Build isolated mock-origin, fixture archive, processor and filesystem helpers in `crates/launcher-core/tests/support/install.rs` for deterministic fixture use, transport request counts and controlled processor outcomes.

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Enforce provider, filesystem, storage and concurrency invariants before any installation path can write files.

- [ ] T004 [P] Write failing provider and transfer tests in `crates/launcher-core/tests/install_transport.rs` for logical HTTPS origin policy, redirect rejection, credential isolation, streaming digest and size checks, bounded concurrency, transient retry, shared-path verification and atomic promotion.
- [ ] T005 [P] Write failing confinement tests in `crates/launcher-core/tests/install_confinement.rs` for archive entry kinds, path and link escapes, case and ancestor conflicts, limits and rollback on a failed staged write.
- [ ] T006 [P] Write failing persistence and root lease tests in `crates/launcher-core/tests/install_storage.rs` for schema and path rejection on reload, readiness activation, same-path conflicts, relocatable inventories and exclusion between an active write operation and the existing settings move or adoption.
- [ ] T007 Define serializable installation identities, artifact inventory and durable state in `crates/launcher-core/src/install/model.rs` and register `install` in `crates/launcher-core/src/lib.rs`. Use [Artifact.Role, Artifact.normalized relative destination, Artifact.source reference or reproducible derivation, Artifact.expected hashes, Artifact.size when known, Artifact.applicability, Artifact.optional shared key, Installation record.Schema version, Installation record.target, Installation record.verified inventory identity, Installation record.ready generation, Installation record.durable state, and Installation record.last failure category when relevant](data-model.md#installation-identity-and-inventory).
- [ ] T008 Implement exact provider and artifact-role origin rules, validated redirects and the test-only logical origin mapping in `crates/launcher-core/src/install/endpoints.rs` after T004. Apply [Artifact.Role and Artifact.source reference or reproducible derivation](data-model.md#installation-identity-and-inventory).
- [ ] T009 Implement confined relative paths, bounded ZIP/JAR reads and extraction, runtime link validation and staged asset projection in `crates/launcher-core/src/install/archive.rs` after T005. Apply [Artifact.normalized relative destination and Artifact.expected hashes](data-model.md#installation-identity-and-inventory).
- [ ] T010 Implement shared storage paths, per-destination leases, atomic record activation and validation of persisted inventories in `crates/launcher-core/src/install/storage.rs`. Add the shared data-root lease to `crates/launcher-core/src/settings/service.rs` after T006. Apply [Installation record.Schema version, Installation record.target, Installation record.verified inventory identity, Installation record.ready generation, Installation record.durable state, and Installation record.last failure category when relevant](data-model.md#installation-identity-and-inventory).
- [ ] T011 Implement the bounded downloader, retry policy, hash and length verification, stage cleanup and atomic promotion in `crates/launcher-core/src/install/download.rs` after T004, T008 and T010. Bind its verification to [Artifact.source reference or reproducible derivation, Artifact.expected hashes, Artifact.size when known, and Artifact.optional shared key](data-model.md#installation-identity-and-inventory).
- [ ] T012 Define stable installation errors and safe structured parameters in `crates/launcher-core/src/error.rs` and `crates/launcher-core/src/install/error.rs`, covering the [IPC failure contract](contracts/ipc.md#failure-categories). Keep processor output, credentials, and private paths out of error payloads.

**Checkpoint**: Approved mock-origin artifacts can be downloaded, verified, reused and promoted safely. A writer and a settings relocation cannot use the same data root concurrently.

## Phase 3: User Story 1 - Install a playable game and loader (Priority: P1)

**Goal**: Prepare vanilla or an exact catalog-selected loader with the matching managed Java, native libraries and shared artifacts. Expose a credential-free launch handoff.

**Independent Test**: Install the [matrix](quickstart.md#compatibility-matrix) using recorded provider inputs and synthetic binaries. Verify the exact loader, Java and launch command for each target, then prepare a second compatible instance with zero repeated verified shared downloads. Covers FR-001–FR-004, FR-007, FR-009–FR-010 and SC-001, SC-002, SC-005.

### Tests for User Story 1

- [ ] T013 [P] [US1] Write failing Mojang and platform resolver tests in `crates/launcher-core/tests/install_mojang.rs` for ordered rules, feature flags, modern and legacy arguments, native classifier selection and exclusions, asset and logging metadata, runtime identity, links, architecture detection and explicit fallback.
- [ ] T014 [P] [US1] Write failing loader and processor tests in `crates/launcher-core/tests/install_loaders.rs` for pinned profiles, merged arguments, competing libraries, both legacy Forge shapes, modern installer ordering and side filters, qualified-runner selection, fail-closed behavior without spawning Java, declared digest checks, and missing, mismatching or wrong-release NeoForge references.
- [ ] T015 [P] [US1] Write failing installation matrix and core contract tests in `crates/launcher-core/tests/install_prepare.rs` for exact verified pack targets, stale publication, ready activation, independent inventory, launch command construction with inert arguments, shared artifact reuse, and reconstruction from a ready inventory after an offline restart with zero provider requests.
- [ ] T016 [P] [US1] Write failing installation IPC and Modpacks interaction tests in `crates/launcher-core/tests/install_contract.rs` and `ui/src/pages/Modpacks.install.test.tsx` for safe request and response types, initial state, platform fallback confirmation, game-ready status and actionable French errors.

### Implementation for User Story 1

- [ ] T017 [US1] Implement target normalization, OS and execution architecture detection, compatibility mode, and Mojang rule evaluation in `crates/launcher-core/src/install/platform.rs` after T013. Apply [Installation target.OS, Installation target.execution architecture, and Installation target.compatibility mode](data-model.md#installation-identity-and-inventory).
- [ ] T018 [US1] Resolve Mojang version, client, libraries, native classifiers, assets, logging and Java manifests in `crates/launcher-core/src/install/mojang.rs` after T013 and T017. Implement [Installation target.Minecraft version, Runtime selection.Mojang component, Runtime selection.required Java major, Runtime selection.platform key, Runtime selection.selected runtime version, Runtime selection.manifest hash, Runtime selection.relative Java executable, Resolved installation.source metadata hashes, Resolved installation.native extraction plan, Resolved installation.asset projection, and Resolved installation.runtime selection](data-model.md#installation-identity-and-inventory).
- [ ] T019 [US1] Implement exact Fabric and Quilt provider profiles and checked Mojang inheritance in `crates/launcher-core/src/install/loaders/fabric.rs`, `crates/launcher-core/src/install/loaders/quilt.rs` and `crates/launcher-core/src/install/loaders/profile.rs` after T014. Resolve exact Maven artifacts, compatible overrides and ordered arguments. Apply [Installation target.optional loader family and exact version, Resolved installation.normalized library order, and Resolved installation.artifact inventory](data-model.md#installation-identity-and-inventory).
- [ ] T020 [US1] Implement Forge and NeoForge installer coordinate and metadata adapters in `crates/launcher-core/src/install/loaders/forge.rs` and `crates/launcher-core/src/install/loaders/neoforge.rs` after T014 and T019. Cover exact modern pins, both legacy Forge archive shapes, embedded artifact verification, and the distinction between remote and derived libraries. Apply [Installation target.optional loader family and exact version, Resolved installation.optional ordered processor plan, and Resolved installation.artifact inventory](data-model.md#installation-identity-and-inventory).
- [ ] T021 [US1] Implement the client processor runner in `crates/launcher-core/src/install/processors.rs` after T014 and T020. Verify inputs and classpaths, resolve approved arguments, then require the qualified OS supervisor in `crates/launcher-core/src/install/processor_isolation.rs`. Implement the Linux reference and qualify native platform backends under [R9](research.md#r9-os-enforced-processor-confinement). Require fail-closed startup and owned process-tree cleanup. Add the native probe in `crates/launcher-core/tests/install_processor_isolation.rs` before enabling a backend. Declare Bubblewrap as a recommended dependency for the Linux `.deb` in `src-tauri/tauri.conf.json`. For the AppImage, document the host Bubblewrap requirement in `specs/004-game-and-loader-install/quickstart.md` and resolve it through the same trusted absolute-path policy. Check declared or reviewed canonical outputs before activation. Apply [Resolved installation.optional ordered processor plan, Artifact.source reference or reproducible derivation, and Artifact.expected hashes](data-model.md#installation-identity-and-inventory).
- [ ] T022 [US1] Generate candidate output hashes through two independent clean runs of the pinned NeoForge recipe using a qualified OS backend, verified inputs, and separate disposable staging directories. Record the Minecraft and loader versions, installer digest, processor input digests, managed Java runtime, platform, and output hashes in `specs/004-game-and-loader-install/validation.md`. Compare results using the byte or canonical JAR checks in [R4](research.md#r4-modern-forge-and-neoforge), then review and embed the matching inventory in `crates/launcher-core/src/install/loaders/neoforge-output-inventory.json`. Keep this procedure separate from player installation and leave both staging runs unactivated. Exercise the reference and rejection paths after T021. Key the reusable qualification process by exact release, installer digest and relevant inputs. Return `install_reference_unavailable` for later unqualified releases without removing the catalog card. Keep the pinned live case pending until its reference is qualified.
- [ ] T023 [US1] Add exact catalog release resolution in `crates/launcher-core/src/catalog/service.rs` and assemble the versioned inventory and structured launch handoff in `crates/launcher-core/src/install/resolve.rs` and `crates/launcher-core/src/install/launch.rs` after T015 and T017–T021. Use [Installation target.Instance ID, Installation target.verified pack ID and release if applicable, Resolved installation.Target, and Resolved installation.launch handoff](data-model.md#installation-identity-and-inventory). Test modern and legacy command construction without spawning a game or handling account material. Reopen a verified installation offline and build the same launch handoff without contacting providers.
- [ ] T024 [US1] Implement installation orchestration in `crates/launcher-core/src/install/service.rs` after T015, T021 and T023. Hold the root lease, reuse shared artifacts, assemble managed files, and activate only a verified generation. Bind [Resolved installation.artifact inventory and Installation record.ready generation](data-model.md#installation-identity-and-inventory). The mock matrix can validate synthetic outputs independently of T022.
- [ ] T025 [US1] Expose `game_install_get` and `game_install_start` after T016 and T024 via `crates/launcher-core/src/ipc_types.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/state.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs`, and `src-tauri/capabilities/main.json). Regenerate bindings into `ui/src/ipc/generated/`. Restrict request fields and keep the install state independent of the complete modpack record.
- [ ] T026 [US1] Add Modpacks game preparation and readiness controls after T016 and T025 in `ui/src/pages/Modpacks.tsx`, `ui/src/pages/Modpacks.module.css`, `ui/src/ipc/commands.ts`, `ui/src/ipc/errors.ts`, and `ui/src/i18n/fr.json`. Offer x64 compatibility only for a supported core response with player confirmation.

**Checkpoint**: The fixture matrix builds launch commands with verified artifacts and the correct managed Java. Staged live qualification of the NeoForge case uses the reviewed expected-output inventory from T022.

## Phase 4: User Story 2 - Track, cancel, and resume an installation (Priority: P1)

**Goal**: Provide observable progress and reliable cancellation and recovery across launcher restarts.

**Independent Test**: Start a fixture install, disconnect mid-transfer, restart against the same root and inspect request offsets and verification. Repeat after cancellation during transfer, backoff and processing. Covers FR-005–FR-007, FR-009 and SC-003.

### Tests for User Story 2

- [ ] T027 [P] [US2] Write failing transfer recovery tests in `crates/launcher-core/tests/install_resume.rs` for interrupted streams, strong validator and offset matching, ignored or invalid ranges, changed identity, `416`, retry and zero requests for previously verified files.
- [ ] T028 [P] [US2] Write failing workflow tests in `crates/launcher-core/tests/install_progress.rs` for cancellation while queued, downloading, retrying, hashing, extracting or running a processor, journal recovery, lease release, previous ready generation preservation, authoritative progress counters, and separate injected disk-full and write-denied failures that preserve verified files.
- [ ] T029 [P] [US2] Write failing event and UI contract tests in `ui/src/pages/Modpacks.install-progress.test.tsx` for snapshot reconciliation, stale event rejection, file and byte progress, localized MB/s, cancel and resume. Assert distinct French guidance for `install_disk_full` and `install_data_unavailable` after denied writes.

### Implementation for User Story 2

- [ ] T030 [US2] Implement transfer journals, compatible partial reuse and validated HTTP ranges in `crates/launcher-core/src/install/transfer_journal.rs` and `crates/launcher-core/src/install/download.rs` after T027. Apply [Partial transfer.Artifact fingerprint, Partial transfer.source URL, Partial transfer.strong ETag when available, Partial transfer.expected total size when known, and Partial transfer.partial bytes](data-model.md#installation-identity-and-inventory).
- [ ] T031 [US2] Implement durable restart discovery, operation cancellation, managed child termination and reaping, and monotonic progress snapshots in `crates/launcher-core/src/install/service.rs`, `crates/launcher-core/src/install/progress.rs`, and `crates/launcher-core/src/install/processors.rs` after T028 and T030. Apply [Active operation.Operation ID, Active operation.instance ID, Active operation.intent, Active operation.stage, Active operation.state, Active operation.snapshot revision, Active operation.file and byte counters, Active operation.transfer rate, and Active operation.cancellation](data-model.md#installation-identity-and-inventory).
- [ ] T032 [US2] Wire `game_install_resume`, `game_install_cancel`, `game-install-progress`, and `game-install-changed` after T031 in `crates/launcher-core/src/ipc_types.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs` and `src-tauri/capabilities/main.json`. Regenerate `ui/src/ipc/generated/` from Rust.
- [ ] T033 [US2] Integrate progress subscriptions, cancel, resume and recovery messages after T029 and T032 in `ui/src/pages/Modpacks.tsx`, `ui/src/pages/Modpacks.module.css`, `ui/src/ipc/commands.ts`, `ui/src/ipc/events.ts` and `ui/src/i18n/fr.json`. Subscribe before initial state, reconcile snapshots and report the correct operation state through cancellation or retry, and expose separate French recovery actions for insufficient space and denied writes.

**Checkpoint**: A player can cancel, restart and resume. Verified files are reused and the UI presents consistent progress and actionable failure messages.

## Phase 5: User Story 3 - Repair a damaged installation (Priority: P2)

**Goal**: Verify and restore the complete managed inventory while preserving player-owned data and sharing intact artifacts.

**Independent Test**: Seed a verified installation, corrupt a shared file, remove a derived file and retain a sentinel save. Repair should restore hashes and shared readiness without touching the save. Covers FR-005, FR-007–FR-009 and SC-004.

### Tests for User Story 3

- [ ] T034 [P] [US3] Write failing repair contract and workflow tests in `crates/launcher-core/tests/install_repair.rs` for full inventory revalidation, verified file reuse, derived rebuilds, shared readiness, sentinel files, unreachable sources, cancellation, and rollback.
- [ ] T035 [P] [US3] Write failing repair UI tests in `ui/src/pages/Modpacks.install-repair.test.tsx` for entering repair from a stored target, displaying checking progress, cancellation and safe retry in French.

### Implementation for User Story 3

- [ ] T036 [US3] Implement full verification, managed replacement or reproducible rebuild, and shared readiness reassessment after T034 in `crates/launcher-core/src/install/repair.rs`, `crates/launcher-core/src/install/service.rs` and `crates/launcher-core/src/install/storage.rs`. Apply [Artifact.expected hashes, Artifact.source reference or reproducible derivation, Installation record.verified inventory identity, Installation record.durable state, and Active operation.intent](data-model.md#installation-identity-and-inventory). Reuse the cancellation and progress pipeline.
- [ ] T037 [US3] Wire `game_install_repair` and render checking, retry and repair controls after T035 and T036 in `src-tauri/src/commands.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/main.json`, `ui/src/ipc/commands.ts`, `ui/src/pages/Modpacks.tsx` and `ui/src/i18n/fr.json`. Regenerate `ui/src/ipc/generated/` if the Rust IPC surface changed.

**Checkpoint**: A damaged shared or derived artifact can be repaired without replacing verified files or altering player data. A failed repair retains correct readiness and recovery guidance.

## Phase 6: Polish & Cross-Cutting Concerns

- [ ] T038 Add a development-only validation entry point in `crates/launcher-core/examples/install_validation.rs` with an isolated profile, typed vanilla or pinned fixture target and launch handoff. Document the exact harness invocation in `specs/004-game-and-loader-install/quickstart.md`. Reuse the same service and keep real account material out of command dumps, fixtures and logs. Leave actual game invocation to the entitled launch path from feature 006.
- [ ] T039 Run the [automated gate](quickstart.md#automated-validation) with fixture-only network traffic and record the results in `specs/004-game-and-loader-install/validation.md`. Check the regenerated `ui/src/ipc/generated/` outputs and confirm safe diagnostics, exact allowlist enforcement and the scope boundary for features 005 and 006.
- [ ] T040 Run the [desktop and platform checks](quickstart.md#recovery-and-platform-checks), including the native processor confinement probe, live installation without system Java, and interruption/repair smoke tests. Test the Linux `.deb` and AppImage with a qualified Bubblewrap setup and with Bubblewrap missing or unavailable. Confirm that the qualified setup passes the confinement probe and that the unavailable setup returns `install_processor_isolation_unavailable` before Java starts, while installations that require no processors remain usable. Confirm the automated Forge access path before public enablement under [R5](research.md#r5-legacy-forge-and-licensing). Record the packaged backend, probe results and platform prerequisites in `specs/004-game-and-loader-install/validation.md`. Keep any unavailable or unqualified backend pending and disable processor execution on that platform.
- [ ] T041 After feature 006 provides the entitled launch path, run all seven [game-menu checks](quickstart.md#manual-validation-record), including offline launch with a valid cached session for an already-installed instance. Record pass or pending for each case in `specs/004-game-and-loader-install/validation.md` and link the feature 006 validation run. Never mark this task complete from command construction alone.

## Dependencies & Execution Order

### Phase dependencies

```text
Setup → Foundation → US1 prepare and activate → US2 observe, cancel and resume
                           │                            │
                           └────────────────────────────┴→ US3 repair → Final gate
```

- **Setup (T001–T003)** precedes foundation. T004–T006 must fail before their implementation. Complete T007–T012 before the story-specific implementation.
- **US1 (T013–T026)** builds the testable installation slice. T019–T021 supply the loader paths. T022 can start after T021 alongside T023 and T024 because the automated matrix uses a synthetic reference. Complete review of the real reference inventory before claiming the pinned live NeoForge case.
- **US2 (T027–T033)** can design its test wave against the foundation contracts. Resume integration requires the US1 storage and preparation path. T032 and T033 follow the completed operation service.
- **US3 (T034–T037)** can write tests against a preseeded inventory without running the catalog or performing a fresh installation. Implementation uses US1's inventory and US2's operation lifecycle.
- **Final gate (T038–T041)** follows the integrated story checkpoints. T039 has a fixture-only gate, T040 qualifies native installation and isolation, and T041 depends on the feature 006 launch path and an entitled test account. A passing fixture gate cannot close either manual task.

### Parallel examples by story

| Story | Independent work wave | Integration point |
| --- | --- | --- |
| US1 | T013 Mojang tests, T014 loader tests, T015 preparation tests, T016 IPC and Modpacks tests | T023–T026 assemble and expose the verified paths. |
| US2 | T027 transport tests, T028 operation tests, T029 UI event tests | T030 and T031 implement the shared lifecycle before wiring IPC and presentation. |
| US3 | T034 core repair tests and T035 UI repair tests | T036 implements verified repair before T037 exposes it. |

T004, T005 and T006 also form a parallel foundation test wave. Tasks touching `install/service.rs`, Modpacks, IPC registration or generated bindings are serialized at their integration points.

## Implementation Strategy

### MVP first (User Story 1)

Complete setup and foundation, then prove the vanilla path from a clean data root. Add the pinned loader adapters and run the seven-case fixture matrix before handing the game-ready slice to the other stories.

### Incremental delivery

Add restart-safe resume and cancellation first, then repair through the same verified inventory and operation lifecycle. Finish with the automated gate and record observed live checks separately.

### Parallel team strategy

Run the documented test waves against the shared fixtures and contracts. Integrate through the core orchestration, then the Tauri adapters and Modpacks UI.

## Notes

- Keep checked-in inputs attributable and CI independent of live services. Use the [quickstart](quickstart.md) as the acceptance source and leave external checks open until observed.
- Generate IPC bindings from Rust and keep all player-visible strings in the French UI resources.
