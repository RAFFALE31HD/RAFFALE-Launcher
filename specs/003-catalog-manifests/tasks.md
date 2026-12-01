---
description: "Dependency-ordered implementation tasks for the public catalog and modpack manifests"
---

# Tasks: Catalog and Modpack Manifests

**Input**: [Specification](spec.md), [plan](plan.md), [research](research.md), [data model](data-model.md), [publication contract](contracts/publication.md), [IPC contract](contracts/ipc.md) and [quickstart](quickstart.md).

**Prerequisites**: Complete `$speckit-analyze` before implementation and resolve any critical constitution findings.

**Tests**: Follow constitution Principle V. Observe failing core tests before writing the corresponding behavior. Use signed fixtures, local HTTP mocks and isolated storage. The quickstart defines the full acceptance matrix.

**Organization**: Each story has a separately runnable acceptance scenario. Later stories reuse the trusted publication boundary and can be tested from fixtures without exercising the preceding UI journeys.

## Format: `[ID] [P?] [Story] Description`

- `[P]` marks work that can overlap the adjacent parallel tasks after their shared prerequisites.
- Story labels apply to the user story phases. Paths in task descriptions are repository-relative. A citation to a named entity and field in [data-model.md](data-model.md) applies the canonical constraints for that field.

## Path Conventions

- Rust domain, storage and transport live in `crates/launcher-core/src/catalog/`. Test doubles and fixtures belong under `crates/launcher-core/tests/`.
- Tauri adapters live in `src-tauri/`. React, French copy and generated IPC live in `ui/src/`.
- Move the canonical publication schemas to `schemas/` during setup. Use feature-relative links in the design documents.

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Prepare dependencies, schema locations and reusable signed test data.

- [X] T001 [P] Verify the registry versions documented in research R6 and declare the planned SHA-2 update, runtime Minisign verifier and offline dev-only JSON Schema validator in `Cargo.toml` and `crates/launcher-core/Cargo.toml`, then regenerate `Cargo.lock`.
- [X] T002 [P] Promote `specs/003-catalog-manifests/contracts/catalog.schema.json` and `specs/003-catalog-manifests/contracts/manifest.schema.json` into `schemas/catalog.schema.json` and `schemas/manifest.schema.json`. Update the links and layout in `specs/003-catalog-manifests/contracts/publication.md` and `specs/003-catalog-manifests/plan.md` to resolve to the single maintained schema copies.
- [X] T003 [P] Prepare public verification material and immutable signed fixture publications in `crates/launcher-core/tests/fixtures/catalog/`. Include the three-loader baseline, changed and empty revisions, future versions and matching-digest invalid manifests. Use stable logical URLs and keep temporary signing keys outside the repository as described in the quickstart.

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Establish the shared publication trust boundary and safe diagnostics.

- [X] T004 [P] Write failing catalog format and schema-conformance tests in `crates/launcher-core/tests/catalog_contract.rs` for representative documents, duplicate keys and pack IDs, Windows device names as pack IDs on every host, strict versioned fields, stable identity, public access, and structural versus semantic failures.
- [X] T005 [P] Write failing source and signature tests in `crates/launcher-core/tests/catalog_source.rs` with explicit fixture mapping in `crates/launcher-core/tests/support/catalog.rs`. Check exact bytes, a one-byte change, missing or wrong-key signatures, legacy signatures, missing build configuration, authentic future versions, URL bindings, refused redirects, response bounds and bounded request concurrency. Keep production origin checks on the logical URLs before test mapping.
- [X] T006 [P] Write failing IPC diagnostic tests in `crates/launcher-core/tests/catalog_diagnostics.rs` and write French diagnostic contract tests in `ui/src/ipc/errors.test.ts` for stable English codes, safe version-direction parameters and omission of raw bodies, origins, local absolute paths and secrets.
- [X] T007 Implement the catalog and manifest diagnostic codes and sanitized IPC conversion in `crates/launcher-core/src/error.rs` after T006. Regenerate `ui/src/ipc/generated/ErrorCode.ts` through Rust and wire the exhaustive French error mapping in `ui/src/ipc/errors.ts` and `ui/src/i18n/fr.json` so the frontend builds at the foundation checkpoint.
- [X] T008 [P] Implement strict catalog decoding and reusable publication validation in `crates/launcher-core/src/catalog/publication.rs` after T004 and T007. Apply the `data-model.md` definitions for `Catalog.schemaVersion`, `Catalog.revision`, `Catalog.packs`, `Pack entry.id`, `Pack entry.name`, `Pack entry.description`, `Pack entry.currentVersion`, `Pack entry.minecraftVersion`, `Pack entry.loader`, `Pack entry.manifest`, `Pack entry.image` and `Pack entry.access`, including `Pack entry.manifest.url`, `Pack entry.manifest.sha256`, `Pack entry.image.url` and `Pack entry.image.sha256`. Enforce catalog field bounds and the public-only `Access metadata` rule in `data-model.md`.
- [X] T009 [P] Implement the catalog source policy, bounded HTTP access and exact-byte signature verifier in `crates/launcher-core/src/catalog/endpoints.rs` and `crates/launcher-core/src/catalog/source.rs` after T005 and T007. Apply R1–R2 and the publication URL bindings to the references defined for `Pack entry.manifest` and `Pack entry.image` in `data-model.md`. Wire the build-time public key and a debug/test fixture source. Keep Microsoft session data and provider secrets out of these requests.
- [X] T010 Integrate the shared modules in `crates/launcher-core/src/catalog/mod.rs` and `crates/launcher-core/src/lib.rs` after T008–T009. Verify the detached signature before passing exact catalog bytes to the versioned decoder. Export the reusable types and validation interface for later publishing tooling, and run T004–T006.

**Checkpoint**: The core accepts only authentic, supported public catalog records from the configured source and can report safe diagnostics.

## Phase 3: User Story 1 - Browse the public modpack catalog (Priority: P1)

**Goal**: Show RAFFALE's public releases, verified covers and local installation state. A new verified publication can change the visible catalog in the same launcher build.

**Independent Test**: Use a clean config root and the signed Fabric, Forge and NeoForge fixture. Seed a matching complete instance, a different complete release and one absent instance. Verify the cards and cover fallback, then serve a valid catalog with one addition and one withdrawal and confirm local files remain intact. Include a valid empty catalog (SC-001 and the online portion of SC-002).

### Tests for User Story 1

- [X] T011 [P] [US1] Write failing service and presentation-boundary tests in `crates/launcher-core/tests/catalog_browsing.rs` for the signed three-card fixture, empty list, added and withdrawn packs, missing or invalid cover, stale cover replies, safe progress and snapshots, and lazy network access. Assert that service initialization performs no HTTP request and that cover requests are on demand.
- [X] T012 [P] [US1] Write failing projection tests in `crates/launcher-core/tests/catalog_installation_state.rs` for complete, missing, incomplete, malformed, wrong-pack and unavailable-root records, plus a move with an obsolete source lookup. Verify that a nonportable pack ID is rejected before any instance lookup and that the catalog performs no instance writes.
- [X] T013 [P] [US1] Write failing mocked Tauri tests in `ui/src/pages/Modpacks.browse.test.tsx` for listener registration before reads, zero catalog commands before visiting Modpacks, loading and empty states, French card labels, local status, placeholder and binary cover handling, revision ordering, and a valid refresh that removes a card.

### Implementation for User Story 1

- [X] T014 [P] [US1] Implement the read-only installation projection in `crates/launcher-core/src/catalog/installed.rs` and expose a consistent data-root observation from `crates/launcher-core/src/settings/service.rs` after T012. Apply `Installed release projection.schemaVersion`, `Installed release projection.packId`, `Installed release projection.installedVersion` and `Installed release projection.status` from `data-model.md`. Validate the requested pack ID before joining any local path, resolve only the requested pack's record and prevent obsolete-root results from changing card state.
- [X] T015 [P] [US1] Implement digest verification, bounded PNG normalization and placeholder results in `crates/launcher-core/src/catalog/cover.rs` after T011. Apply `Pack entry.image` and the cover portion of `Verified release and cover caches` from `data-model.md`, including the verified digest key, publication binding and bounded eviction.
- [X] T016 [US1] Define safe catalog card, snapshot and event types and export their TypeScript bindings from `crates/launcher-core/src/ipc_types.rs` after T011. Apply `Catalog snapshot.snapshotRevision` and `Catalog snapshot.publicationRevision` from `data-model.md` and the fields in the IPC contract.
- [X] T017 [US1] Implement live publication snapshots, on-demand discovery, single-flight refresh and revision-safe cover and installed-state projection in `crates/launcher-core/src/catalog/service.rs` and register the story modules in `crates/launcher-core/src/catalog/mod.rs` after T014–T016. Apply `Catalog.revision`, `Catalog snapshot.snapshotRevision`, `Catalog snapshot.publicationRevision` and the cover cache publication binding from `data-model.md`. Use the existing verified publication as the online baseline, preserve instance files on withdrawal and emit safe invalidations and executed progress steps.
- [X] T018 [US1] Register and adapt `catalog_get`, `catalog_refresh`, `catalog_cover`, `catalog-changed` and `catalog-progress` after T017 in `src-tauri/src/commands.rs`, `src-tauri/src/state.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs` and `src-tauri/capabilities/main.json`. Connect local card invalidation to settings-root move start, completion or rollback, and adoption. Scope the catalog commands and events to the main window.
- [X] T019 [US1] Replace the Modpacks placeholder with the catalog page after T013 and T018 in `ui/src/pages/Modpacks.tsx` and `ui/src/pages/Modpacks.module.css`. Wire typed commands and listeners in `ui/src/ipc/commands.ts` and `ui/src/ipc/events.ts`, with French page strings in `ui/src/i18n/fr.json`. Update the existing navigation smoke test in `ui/src/App.test.tsx` for the new Modpacks page. Use sanitized cover bytes and apply the contract's snapshot and publication ordering rules.
- [X] T020 [US1] Verify the three-card, valid-empty and online publication-change checkpoints from `specs/003-catalog-manifests/quickstart.md` with `crates/launcher-core/tests/catalog_browsing.rs`, `crates/launcher-core/tests/catalog_installation_state.rs` and `ui/src/pages/Modpacks.browse.test.tsx`.

**Checkpoint**: The online public catalog is browsable without signing in or downloading pack content.

## Phase 4: User Story 2 - Browse safely when the catalog cannot be refreshed (Priority: P1)

**Goal**: Preserve the last verified catalog across restarts and distinguish stale, rejected, updated and confirmed-unchanged publications.

**Independent Test**: Seed a verified publication, restart against an unreachable source, then exercise one-byte tampering and a properly signed future catalog. Repeat failure cases with an empty cache, and confirm conditional reuse with a valid `304` (SC-002, SC-003 and the catalog portion of SC-004).

### Tests for User Story 2

- [X] T021 [P] [US2] Write failing atomic cache tests in `crates/launcher-core/tests/catalog_cache.rs` for exact-byte restoration, source and key mismatch, corrupt or unsupported cache, failed replacement and restart. Include an invalid cached signature and a fixture that verifies the old durable cache survives a failed write.
- [X] T022 [P] [US2] Write failing HTTP refresh tests in `crates/launcher-core/tests/catalog_refresh.rs` for exact validator reuse, valid and unsolicited `304`, weakly matching and conflicting returned tags, a malformed returned tag, an omitted returned tag, no saved ETag, out-of-sync signature/body, bounded retry, outage, older or conflicting revision, and a signed future version. Verify that a conflicting or malformed `304` cannot make the view fresh, triggers one unconditional retry, and retains the last verified list and validator if recovery fails. Cover both empty and populated cache states.
- [X] T023 [P] [US2] Write failing UI contract tests in `ui/src/pages/Modpacks.cache.test.tsx` for the cached notice, distinct signature error, future-schema guidance, recovery without a cache, cache write warning and unchanged confirmation.

### Implementation for User Story 2

- [X] T024 [P] [US2] Implement the config-local atomic envelope in `crates/launcher-core/src/catalog/cache.rs` and `crates/launcher-core/src/paths.rs` after T021. Apply the `data-model.md` fields `Verified catalog envelope.local schema version`, `Verified catalog envelope.exact source URL`, `Verified catalog envelope.key fingerprint`, `Verified catalog envelope.raw UTF-8 catalog and signature strings` and `Verified catalog envelope.ETag`. Keep disk I/O off the UI thread and revalidate before reuse.
- [X] T025 [P] [US2] Implement conditional HTTP and bounded unconditional revalidation in `crates/launcher-core/src/catalog/source.rs` after T022. Apply `Verified catalog envelope.ETag` and `Verified catalog envelope.exact source URL` from `data-model.md` and R2. Preserve the accepted opaque validator. Apply the publication contract's conditional `304` check, including weak comparison when the response supplies an ETag. Reject conflicts before marking the view fresh. Acquire and verify a matching signature for a changed body.
- [X] T026 [US2] Integrate lazy cache loading, atomic replacement, same-source revision checks, retained verified views and refresh diagnostics in `crates/launcher-core/src/catalog/service.rs` and register the cache module in `crates/launcher-core/src/catalog/mod.rs` after T024–T025. Apply the `data-model.md` definitions of `Catalog.revision`, `Verified catalog envelope` and `Catalog snapshot.snapshotRevision` and `Catalog snapshot.publicationRevision`. Exercise cache activation and persistence failure with T021–T022.
- [X] T027 [US2] Render cache notices, actionable retry, distinct trust failures and the future-version prompt in `ui/src/pages/Modpacks.tsx` and `ui/src/i18n/fr.json` after T023 and T026. Retain verified cards on failure and distinguish a successful confirmation from a stale fallback.
- [X] T028 [US2] Verify the offline restart, cache-confirmation, tamper and future-catalog checkpoints in `specs/003-catalog-manifests/quickstart.md` with `crates/launcher-core/tests/catalog_refresh.rs` and `ui/src/pages/Modpacks.cache.test.tsx`.

**Checkpoint**: A failed refresh always preserves any usable last-good list, with the appropriate localized reason.

## Phase 5: User Story 3 - Validate a pack release and choose optional content (Priority: P2)

**Goal**: Bind a full validated release to its signed catalog entry and persist configurable client file choices.

**Independent Test**: Seed a verified catalog reference, open an eligible release, disable its optional shader and restart. Use signed references for future, malformed and restricted manifests and separate fixtures for digest mismatch. Verify errors, preservation of other cards and zero payload transfers (SC-004, SC-005 and SC-006).

### Tests for User Story 3

- [X] T029 [P] [US3] Write failing structural and semantic contract tests in `crates/launcher-core/tests/manifest_contract.rs` for canonical schemas, required and malformed hashes, ordered approved mirrors, Windows device names as pack IDs, path portability and collisions, destinations above, at or inside protected paths, archive members, overwrite rules, override precedence and restricted markers. Include the Modrinth compatibility digest pair and unsupported manifest versions.
- [X] T030 [P] [US3] Write failing release and integrity tests in `crates/launcher-core/tests/catalog_release.rs` for lazy request and digest binding, identity mismatch, future version, precise field diagnostics, manifest-cache eviction and stale publications. Assert scoped errors, zero payload requests and no restriction metadata across IPC. Assert that a manifest cache hit still validates the requested pack ID and release version, and returns `manifest_identity_mismatch` if the cached manifest belongs to a different pack or release.
- [X] T031 [P] [US3] Write failing optional preference and mutation tests in `crates/launcher-core/tests/catalog_preferences.rs` for defaults, restart persistence, path continuity across releases, server-only and required entries, write failure, and a delayed action against a withdrawn or superseded pack.
- [X] T032 [P] [US3] Write failing mocked option tests in `ui/src/pages/Modpacks.options.test.tsx` for option loading, empty options, durable toggle results, stale replies, a failed write and the exact future-version message. Other cards remain browseable.

### Implementation for User Story 3

- [X] T033 [P] [US3] Implement portable inventory destination validation in `crates/launcher-core/src/catalog/portable_path.rs` after T029. Apply `Managed file.path` and `Override set.archives.entries.path` in `data-model.md` and the publication contract's path rules, including cross-platform aliases, player-owned paths and collisions across the effective inventory.
- [X] T034 [P] [US3] Implement the config-local preference store in `crates/launcher-core/src/catalog/preferences.rs` after T031. Apply `Optional preferences.local schema version` and `Optional preferences.explicit boolean overrides keyed by pack ID and canonical lowercase destination path` from `data-model.md`. Preserve inactive choices and commit atomically.
- [X] T035 [US3] Implement the strict release decoder and reusable publisher validation entry point in `crates/launcher-core/src/catalog/manifest.rs` after T029 and T033. Apply the `data-model.md` fields `Release manifest.schemaVersion`, `Release manifest.packId`, `Release manifest.version`, `Release manifest.minecraftVersion`, `Release manifest.loader`, `Release manifest.loader.id`, `Release manifest.loader.version`, `Release manifest.files`, `Release manifest.overrides`, `Release manifest.javaMajor`, `Release manifest.recommendedMemoryMiB`, `Release manifest.serverAddress`, `Release manifest.serverAddress.host`, `Release manifest.serverAddress.port` and `Release manifest.access`.
- [X] T036 [US3] Implement managed file, override and archive-member validation and inventory projection in `crates/launcher-core/src/catalog/manifest.rs` after T035. Apply the `data-model.md` fields `Managed file.path`, `Managed file.downloads`, `Managed file.size`, `Managed file.hashes`, `Managed file.side`, `Managed file.optional`, `Managed file.defaultEnabled`, `Managed file.forceOverwrite` and `Managed file.access`, plus `Override set.files`, `Override set.archives`, `Override set.archives.downloads`, `Override set.archives.size`, `Override set.archives.hashes`, `Override set.archives.access` and `Override set.archives.entries`. Apply the `data-model.md` constraints for `Override set.archives.entries.path`, `Override set.archives.entries.size`, `Override set.archives.entries.hashes`, `Override set.archives.entries.side`, `Override set.archives.entries.optional`, `Override set.archives.entries.defaultEnabled`, `Override set.archives.entries.forceOverwrite` and `Override set.archives.entries.access`. Preserve the distinct hash, path, origin and access diagnostics from the IPC contract.
- [X] T037 [US3] Bind on-demand manifest retrieval to the signed digest, ID, release and compatibility fields in `crates/launcher-core/src/catalog/source.rs` and `crates/launcher-core/src/catalog/service.rs` after T030 and T036. Register the manifest and portable path modules in `crates/launcher-core/src/catalog/mod.rs`. Apply `Pack entry.manifest`, `Release manifest.packId`, `Release manifest.version`, `Release manifest.minecraftVersion`, `Release manifest.loader` and the release portion of `Verified release and cover caches` from `data-model.md`. Verify bytes before decoding, bound the cache and recheck the current publication after I/O.
- [X] T038 [US3] Implement client option selection and atomic mutation in `crates/launcher-core/src/catalog/service.rs`, register the preference module in `crates/launcher-core/src/catalog/mod.rs` and define the safe option view and events in `crates/launcher-core/src/ipc_types.rs` after T034 and T037. Apply `Managed file.side`, `Managed file.optional`, `Managed file.defaultEnabled`, `Optional preferences`, `Optional item view.item ID`, `Optional item view.display path`, `Optional item view.enabled state`, `Catalog snapshot.snapshotRevision` and `Catalog snapshot.publicationRevision` from `data-model.md`. Serialize the publication recheck with the durable choice and invalidate retired results.
- [X] T039 [US3] Register and adapt `catalog_pack_options` and `catalog_set_optional` in `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/build.rs` and `src-tauri/capabilities/main.json` after T038. Preserve the main-window and typed diagnostics rules in `specs/003-catalog-manifests/contracts/ipc.md`.
- [X] T040 [US3] Integrate pack options in `ui/src/pages/Modpacks.tsx` and `ui/src/ipc/commands.ts`, with French copy in `ui/src/i18n/fr.json`, after T032 and T039. Guard against stale option reads or writes and update the displayed choice only after the durable reply.
- [X] T041 [US3] Verify the manifest matrix, restricted boundary, restart persistence and zero-payload scenarios from `specs/003-catalog-manifests/quickstart.md` with `crates/launcher-core/tests/catalog_release.rs`, `crates/launcher-core/tests/catalog_preferences.rs` and `ui/src/pages/Modpacks.options.test.tsx`.

**Checkpoint**: The launcher can validate a release and store player choices without affecting installed content.

## Phase 6: Polish & Cross-Cutting Concerns

**Purpose**: Close the contract, platform and release verification gates.

- [X] T042 [P] Audit the complete diagnostic and typed IPC surface in `crates/launcher-core/tests/catalog_diagnostics.rs`, `ui/src/ipc/errors.test.ts` and `src-tauri/capabilities/main.json`. Verify all scoped codes have actionable French messages and that snapshots, events and logs exclude raw publication data, restricted metadata and credentials.
- [X] T043 [P] Wire the optional repository variable `RAFFALE_CATALOG_PUBLIC_KEY` into the package build step in `.github/workflows/ci.yml`. Document the variable and custody boundary in `README.md` and `docs/release-keys.md`. Keep signing material outside the launcher build and keep fixture checks independent of the variable. Link the canonical schemas, authorized origin policy and Modrinth import notes in `specs/003-catalog-manifests/contracts/publication.md` for the feature 10 handoff.
- [X] T044 Verify all automated quickstart commands, the package build variable wiring and the checked-in CI matrix in `.github/workflows/ci.yml` and generated output under `ui/src/ipc/generated/`. Record evidence in `specs/003-catalog-manifests/validation.md`, including any operating systems still awaiting a CI run or desktop smoke test.
- [ ] T045 Run the desktop and hosted-publication checks from `specs/003-catalog-manifests/quickstart.md` and record results in `specs/003-catalog-manifests/validation.md`. Run the no-key startup check in an isolated profile. When the maintainer provides a staged HTTPS publication and its catalog public key, install an artifact from the configured CI bundle job and verify hosted discovery, refresh, revalidation and offline reuse. Keep externally blocked checks pending until observed.

Local and hosted HTTP checks are recorded in [validation.md](validation.md). T045 remains open for hosted signature and launcher verification and native Windows and macOS desktop checks.

## Dependencies & Execution Order

### Phase Dependencies

- Setup → Foundation → US1 → US2 → US3 → Polish is the default delivery order. Complete the foundation before starting story implementation.
- T042 and T043 require the three story checkpoints. T044 validates their combined result. T045 follows the automated gate, with staged hosting and key provisioning required only for its hosted checks.

### User Story Dependencies

- **US1 (P1)** depends on Foundation. It uses a verified live source and seeded installation records.
- **US2 (P1)** extends the US1 snapshot and refresh path. Its acceptance does not require browsing the three-pack fixture or fetching real images or manifests.
- **US3 (P2)** consumes a verified catalog reference from the shared boundary. Its acceptance can use a seeded publication and isolated preferences. It does not require the offline UI to be exercised.

### Within Each User Story

- Establish failing tests first. Implement models and semantic rules, then services, adapters and UI. Keep shell adapters thin.
- Perform signed fixture validation before moving to the story checkpoint. A signed matching-digest invalid document must fail at its intended validation layer.

### Parallel Opportunities

- T001–T003 are independent. After setup, T004–T006 can run together. T008 and T009 have disjoint implementation files after T007 and their respective red tests.
- US1 tests T011–T013 can run together. The projection and cover work in T014–T015 can overlap.
- US2 tests T021–T023 can run together. T024 and T025 can overlap because cache storage and HTTP revalidation are in separate files.
- US3 tests T029–T032 can run together. T033 and T034 can overlap. The shared service, shell and Modpacks page changes remain sequential.
- T042 and T043 can overlap after all story checkpoints.

## Parallel Example: User Story 1

- Run the signed browsing service tests (T011), read-only local projection tests (T012) and mocked page tests (T013) as independent test-writing tasks, then work on the projection (T014) and cover pipeline (T015).

## Parallel Example: User Story 2

- Develop the cache-envelope fixtures (T021), mock refresh scenarios (T022) and cached page tests (T023) independently. Implement envelope persistence (T024) while HTTP revalidation (T025) is being implemented.

## Parallel Example: User Story 3

- Write manifest schema tests (T029), signed release tests (T030), preference tests (T031) and mocked options tests (T032) in separate files. After the relevant red tests, implement the portable path validator (T033) and atomic preference storage (T034) in parallel.

## Implementation Strategy

### MVP First (User Story 1 Only)

Complete Setup, Foundation and US1 for an internal online-catalog demonstration. Verify the signed three-pack fixture and publication replacement before moving to cache behavior. Include both P1 stories for a player-facing catalog release.

### Incremental Delivery

Complete US2 for recoverable and secure cached browsing, then US3 for validated release descriptions and optional choices. Validate each increment using its fixture suite.

### Parallel Team Strategy

Divide fixture, core validation and UI test work at the marked batches. Sequence edits to the shared catalog service, IPC registration and Modpacks page by story.

## Notes

- Treat the public format and schema promotion as the handoff to tooling. Game and pack downloads, archive extraction, private delivery, publication automation and provisioning belong to later work or release operations.
- The product owner handles commits and pushes. Pending hosting, public key provisioning or cross-platform runner access does not block fixture-based implementation.
