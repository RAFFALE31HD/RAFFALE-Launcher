---
description: "Implementation tasks for restricted-access modpacks and files"
---

# Tasks: Restricted-Access Modpacks and Files

**Input**: Design documents in `specs/007-restricted-access/`  
**Prerequisites**: [Specification](spec.md), [plan](plan.md), [research](research.md), [data model](data-model.md), [HTTP contract](contracts/access-api.md), [publication contract](contracts/publication.md), [desktop contract](contracts/launcher.md), and [quickstart](quickstart.md).  
**Tests**: Write the listed tests before their corresponding behavior, per Constitution V and the plan.  
**Organization**: Shared setup and foundation, then one phase for each independently verifiable story.

## Format: `[ID] [P?] [Story] Description`

- **[P]** marks work that can run concurrently with the other marked work in its batch after the listed dependencies, using separate files.
- **[US1]**, **[US2]**, and **[US3]** identify story tasks.
- A field citation links to the exact record row in [the data model](data-model.md#records). Treat that row as canonical.

## Path Conventions

Paths are relative to the repository root. The desktop and publisher use the root workspace. The service has its own locked workspace. Cargo and package commands run from the repository root unless stated otherwise.

## Phase 1: Setup (Shared Infrastructure)

- [X] T001 Register the pure contract crate and isolated service workspace in `Cargo.toml`, `crates/access-contract/Cargo.toml`, and `backend/access-api/Cargo.toml`. Resolve the separate lockfiles, verify changelogs and transitive MSRVs per [R6](research.md#r6--dependencies-and-operating-estimate), and check that cloud SDKs do not enter the desktop dependency graph. Keep existing publisher AWS pins unless an optional S3 build requires a coordinated update and test.
- [X] T002 [P] Add the isolated Linux service job, locked build and fixture-only gate to `.github/workflows/ci.yml` after T001. Retain all desktop and publisher checks and use the repository's action pinning conventions.
- [X] T003 [P] Build synthetic account, public/private publication and controlled-clock fixture inputs in `crates/access-contract/tests/fixtures/README.md` and `backend/access-api/tests/support/mod.rs` after T001. Provide separate operators and player identities and include token, URL and hidden metadata canaries.

## Phase 2: Foundational (Blocking Prerequisites)

- [X] T004 [P] Add failing wire conformance and rejection tests for schema, signature, binding, metadata exposure and portable collision cases in `crates/access-contract/tests/wire.rs`.
- [X] T005 [P] Add failing challenge, access session, entitlement and rate-limit tests in `backend/access-api/tests/authorization.rs`. Cover wrong verifier, expired proof, concurrent redemption, malformed or unavailable proof, stale membership revisions, and timeout cleanup.
- [X] T006 [P] Add failing core tests for identity and origin isolation, stale results and safe errors in `crates/launcher-core/tests/access_session.rs`. Cover cancellation, wrong returned identity, rejected redirects and both expiry orders with an injected clock. Assert that Minecraft expiry prevents use of a still-valid RAFFALE bearer.
- [X] T007 Implement strict wire records, bounded validation and signed payload verification in `crates/access-contract/src/lib.rs`, `crates/access-contract/src/wire.rs` and `crates/access-contract/src/publication.rs`. Apply [Protected release binding.Target kind](data-model.md#records), [Protected release binding.pack ID](data-model.md#records), [Protected release binding.release version](data-model.md#records), [Protected release binding.signed manifest digest](data-model.md#records), [Protected release binding.origin publication revision](data-model.md#records), [Protected release binding.exact public manifest digest for a supplement](data-model.md#records), [Protected document variant.Binding](data-model.md#records), [Protected document variant.signed payload](data-model.md#records), [Protected document variant.entitled file set](data-model.md#records), [Protected document variant.content digest](data-model.md#records), and [Protected file.Opaque file ID](data-model.md#records), [Protected file.normalized logical destination](data-model.md#records), [Protected file.size](data-model.md#records), [Protected file.strong content digest](data-model.md#records), [Protected file.side and optional state](data-model.md#records). Define the separate revision and single-target binding headers from the HTTP contract. Depends on T004.
- [X] T008 Implement injected clock, entropy, proof-provider and storage boundaries and the original conditional challenge and session flow in `backend/access-api/src/proof.rs`, `backend/access-api/src/session.rs` and `backend/access-api/src/store.rs`. Keep production proof disabled while tests use a deterministic provider. T042 replaces the challenge flow and preserves the [Access session record](data-model.md#records). Depends on T005 and T007.
- [X] T009 Implement current membership and publication checks, conditional writes, and trusted-IP and authorized-UUID admission limits in `backend/access-api/src/authorization.rs`, `backend/access-api/src/dynamodb.rs` and `backend/access-api/src/rate_limit.rs`. Apply [Membership.Minecraft UUID](data-model.md#records), [Membership.set of group IDs](data-model.md#records), [Membership.monotonic revision](data-model.md#records) and [Private publication index.Monotonic revision](data-model.md#records), [Private publication index.signature](data-model.md#records), [Private publication index.immutable releases](data-model.md#records), [Private publication index.group rules](data-model.md#records), [Private publication index.approved variants and predecessor digest](data-model.md#records). Verify expiry by request time with TTL used for cleanup. Read a coherent membership and publication snapshot and revalidate it before issuing protected results assembled across operations. Depends on T008.
- [X] T010 Register the proof routes, safe response codes and request bounds in `backend/access-api/src/lib.rs`, `backend/access-api/src/main.rs` and `backend/access-api/src/http.rs`. Apply [HTTP contract](contracts/access-api.md), including no-store responses and sanitized logging. Depends on T008 and T009.
- [X] T011 Implement account-bound authorization acquisition, HTTPS origin validation and memory-only session handling in `crates/launcher-core/src/access/mod.rs`, `crates/launcher-core/src/access/client.rs`, `crates/launcher-core/src/accounts/launch.rs` and `crates/launcher-core/src/error.rs`. Register the module in `crates/launcher-core/src/lib.rs`. Apply [Client access scope.Verified UUID](data-model.md#records), [Client access scope.selection revision](data-model.md#records), [Client access scope.request generation](data-model.md#records), [Client access scope.accepted membership and publication revisions](data-model.md#records) and [Access session.verified Minecraft UUID](data-model.md#records), [Access session.issued and expiration timestamps](data-model.md#records). Keep bearer operations core-only and inject the proof client for offline fixture tests. Enforce the earlier desktop deadline and validate each decision's metadata and ordering using the HTTP and launcher contracts. Depends on T006, T007 and T010.

## Phase 3: User Story 1 - Discover and install a group-only modpack (Priority: P1)

**Goal**: The authorized active account discovers, installs and launches a complete restricted pack. Public discovery stays independent.

**Independent Test**: Read one publication as a guest, non-member and member. Only the member sees and can install and start the restricted pack. A guessed restricted identifier returns the same response as an unknown one.

### Tests for User Story 1

- [X] T012 [P] [US1] Add failing HTTP contract tests for catalog, exact protected pack and cover lookups, and delivery grants in `backend/access-api/tests/restricted_http.rs`. Assert uniform denial without private headers, separate decision revision headers on protected successes, per-result bindings, exact installed-digest Play authorization and no secrets in diagnostics.
- [X] T013 [P] [US1] Add failing publication contract tests for public/private separation, variant coverage, independent approvals, conditional activation and dual readback in `crates/pack-cli/tests/protected_publish.rs`. Include stale review and partial activation retries. Assert that the signed index can retain an eligible prior binding with its original bytes, digest and origin revision while advertising a new release.
- [X] T014 [P] [US1] Add failing core install and Play tests for the authorized pack and rejected guest/non-member in `crates/launcher-core/tests/restricted_pack.rs`. Include cache hits, unauthenticated direct selectors and stale scope before spawn. Test Play for the same installed binding while advertised, while retained under a newer active publication revision, after withdrawal, and during an outage. Verify that the origin revision and digest stay identical while the active decision revision advances. Test that a public refresh introducing a collision preserves the public card and isolates the prior restricted instance.
- [X] T015 [P] [US1] Add failing IPC and renderer tests for group-only visibility and safe details in `src-tauri/src/restricted_access_ipc_tests.rs` and `ui/src/pages/Modpacks.access.test.tsx`. Include covers, retained folders and direct folder selectors.

### Implementation for User Story 1

- [X] T016 [US1] Implement separate private candidate and object staging, signed card descriptors and authorized manifest variants in `crates/pack-cli/src/protected.rs`, `crates/pack-cli/src/build.rs`, `crates/pack-cli/src/sign.rs` and `crates/pack-cli/src/verify.rs`. Apply [Private publication index.immutable releases](data-model.md#records), [Private publication index.group rules](data-model.md#records), [Private publication index.approved variants and predecessor digest](data-model.md#records) and [Protected document variant.Binding](data-model.md#records), [Protected document variant.signed payload](data-model.md#records), [Protected document variant.entitled file set](data-model.md#records), [Protected document variant.content digest](data-model.md#records). Preserve strict public schemas and upload inventories. Sign the distinction between advertised releases and retained immutable bindings. Validate public and restricted pack ID collisions before staging. Depends on T007 and T013.
- [X] T017 [US1] Implement private diff, review, conditional activation and journaled dual readback in `crates/pack-cli/src/cli.rs`, `crates/pack-cli/src/diff.rs`, `crates/pack-cli/src/publish/protected.rs` and `crates/pack-cli/src/publish/mod.rs`. Reuse [feature 010's private review](../010-pack-cli/contracts/publication.md#private-publication-review) and [Private publication index.Monotonic revision](data-model.md#records), [Private publication index.approved variants and predecessor digest](data-model.md#records). Require both reviewed scopes before either write. Depends on T013 and T016.
- [X] T018 [US1] Serve protected discovery, release, cover and expiring object delivery in `backend/access-api/src/catalog.rs`, `backend/access-api/src/delivery.rs` and `backend/access-api/src/http.rs`. Apply [Delivery grant.File ID](data-model.md#records), [Delivery grant.immutable object identity](data-model.md#records), [Delivery grant.GET URL](data-model.md#records), [Delivery grant.expiry](data-model.md#records) and [Protected release binding.signed manifest digest](data-model.md#records), [Protected release binding.origin publication revision](data-model.md#records). Resolve file IDs only through the currently entitled verified variant. Implement exact installed-digest authorization against retained eligible bindings, with uniform denial on withdrawal. Return the current snapshot publication revision while preserving the immutable binding digest and origin revision. Enforce the HTTP contract's response metadata and coherent decision snapshot. Depends on T012 and T016.
- [X] T019 [US1] Merge authorized cards and scope protected lookups in `crates/launcher-core/src/catalog/service.rs` and `crates/launcher-core/src/access/catalog.rs`. Verify descriptor and manifest bindings, protect cache and cover reads, and leave public browsing usable without the service. Recheck restricted IDs whenever the public catalog changes. Preserve the public entry, suppress the conflicting restricted projection and prevent use of its directory as a public instance. Depends on T014 and T018.
- [X] T020 [US1] Stage, verify and activate a restricted pack under guarded admission in `crates/launcher-core/src/modpacks/service.rs`, `crates/launcher-core/src/modpacks/executor.rs`, `crates/launcher-core/src/modpacks/journal.rs` and `crates/launcher-core/src/access/download.rs`. Apply [Local protected ownership.Account scope](data-model.md#records), [Local protected ownership.release binding](data-model.md#records), [Local protected ownership.managed path and digest](data-model.md#records), [Local protected ownership.placement](data-model.md#records), [Local protected ownership.transaction state](data-model.md#records) and [Delivery grant.File ID](data-model.md#records), [Delivery grant.immutable object identity](data-model.md#records), [Delivery grant.GET URL](data-model.md#records), [Delivery grant.expiry](data-model.md#records). Isolate staging and cache, authorize cache hits, and use immutable identity and full hash verification for resumed ranges. Depends on T014 and T019.
- [X] T021 [US1] Integrate live restricted-pack authorization with final launch admission and scoped projections in `crates/launcher-core/src/launch/{service,selection}.rs` and `crates/launcher-core/src/modpacks/remove.rs`. Use the live decision for the exact installed version and digest before spawn, including when an update is offered. Check the final guard and account scope, authorize direct folder and diagnostic selectors, and preserve safe recovery for the rightful account. Depends on T014 and T020.
- [X] T022 [US1] Integrate stable access views, commands, capabilities, bindings and French messages in `src-tauri/src/{commands,state,lib}.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/main.json`, `ui/src/ipc/commands.ts`, `ui/src/ipc/generated/`, `ui/src/i18n/fr.json` and `ui/src/pages/Modpacks.tsx`. Use only safe core projections. Depends on T015 and T021.

## Phase 4: User Story 2 - Install a public pack with the right files (Priority: P2)

**Goal**: Select, deliver and reconcile entitled restricted files for one exact public release.

**Independent Test**: Install the same public release as a member and non-member on one machine. The member sees and receives only their eligible private files, and no ineligible protected file can load on the non-member's Play.

### Tests for User Story 2

- [X] T023 [P] [US2] Add failing publisher and HTTP contract cases for supplement variants, exact public digest, conflicts, and empty responses with no private revision or binding in `crates/pack-cli/tests/protected_supplements.rs` and `backend/access-api/tests/supplement_http.rs`.
- [X] T024 [P] [US2] Add failing install, update and Play cases in `crates/launcher-core/tests/restricted_supplement.rs` for entitled files, denied files, prior placements, edited bytes, optional choices, unsafe cleanup and preservation of saves and unmanaged content. Exercise offline public Play with an allowed cached session, and verify that safe deactivation is mandatory.
- [X] T025 [P] [US2] Add failing same-machine account cases for public pack options and French recovery in `ui/src/pages/Modpacks.supplements.test.tsx`.

### Implementation for User Story 2

- [X] T026 [US2] Compile and serve signed supplement variants and enforce the exact base-publication collision namespace in `crates/pack-cli/src/protected.rs`, `backend/access-api/src/catalog.rs` and `backend/access-api/src/http.rs`. Apply [Protected release binding.exact public manifest digest for a supplement](data-model.md#records) and [Protected file.normalized logical destination](data-model.md#records), [Protected file.side and optional state](data-model.md#records). Depends on T023 and the US1 checkpoint.
- [X] T027 [US2] Merge verified eligible files into public install, update and option operations in `crates/launcher-core/src/access/catalog.rs`, `crates/launcher-core/src/modpacks/{snapshot,diff,options,executor}.rs`. Preserve public and unmanaged ownership, scope optional choices and treat absence of an eligible supplement as a normal public install. Depends on T024 and T026.
- [X] T028 [US2] Reconcile prior protected placements before launching a public pack in `crates/launcher-core/src/access/reconcile.rs`, `crates/launcher-core/src/modpacks/journal.rs` and `crates/launcher-core/src/launch/{service,selection}.rs`. Apply [Local protected ownership.managed path and digest](data-model.md#records), [Local protected ownership.placement](data-model.md#records), [Local protected ownership.transaction state](data-model.md#records). Verify loader-visible absence, retain modified bytes safely, and block only the affected instance if cleanup is unsafe. Depends on T024 and T027.
- [X] T029 [US2] Present authorized optional files and safe public-install outcomes in `src-tauri/src/commands.rs`, `ui/src/pages/Modpacks.instances.tsx` and `ui/src/i18n/fr.json`. Depends on T025 and T028.

## Phase 5: User Story 3 - Apply membership changes and account switches (Priority: P2)

**Goal**: Apply group edits by the next successful refresh and prevent stale work after switching or revocation.

**Independent Test**: Grant and revoke an account, switch A → B → A during protected work, and simulate an outage. Verify views, delivery, activation and Play against each result and retain the original world files.

### Tests for User Story 3

- [X] T030 [P] [US3] Add failing service and operator cases for membership edits, concurrent writers, union grants, expired links and temporary failures in `backend/access-api/tests/membership.rs`. Use the controlled clock to check that an expired grant rejects fresh and range requests while a transfer accepted before expiry may finish.
- [X] T031 [P] [US3] Add failing end-to-end revision, interrupted apply, replay and supervision tests in `crates/launcher-core/tests/access_revocation.rs`. Cover logout and removal, stale cover and retained-folder lookups, old console events and unaffected public paths. Within one active account, test both response orders across routes sharing the affected authorization scope. Include a later-issued request that succeeds before revocation and an earlier-issued request that returns a denial afterward. Verify that an applicable denial or empty result fences the affected work until a new check issued after invalidation succeeds. Verify that independent targets and a fresh exact check for a retained binding still work. Refresh without pressing Play and assert retained eligibility, owner-only revocation with world recovery, and retry on temporary failure. Include an installed binding absent from discovery.
- [X] T032 [P] [US3] Add failing stale-event, account history, revocation and unavailable-state tests in `src-tauri/src/access_revocation_ipc_tests.rs` and `ui/src/pages/Modpacks.access-revocation.test.tsx`.

### Implementation for User Story 3

- [X] T033 [P] [US3] Implement least-privilege operator membership edits with expected revisions and safe auditing in `backend/access-api/src/bin/manage-membership.rs` and `backend/access-api/src/membership.rs`. Apply [Membership.Minecraft UUID](data-model.md#records), [Membership.set of group IDs](data-model.md#records), [Membership.monotonic revision](data-model.md#records). Verify a next-refresh effect without a launcher upgrade. Depends on T030 and the US2 checkpoint.
- [X] T034 [P] [US3] Invalidate outstanding reads, bearer and grants on switch, logout and account removal in `crates/launcher-core/src/access/scope.rs`, `crates/launcher-core/src/access/client.rs` and `crates/launcher-core/src/accounts/mod.rs`. Apply [Client access scope.Verified UUID](data-model.md#records), [Client access scope.selection revision](data-model.md#records), [Client access scope.request generation](data-model.md#records), [Client access scope.accepted membership and publication revisions](data-model.md#records). Fence responses by captured scope, route target, local invalidation state, request generation and accepted service decision revisions. Apply a relevant denial even after a later-issued success, then require a new check issued after invalidation. Depends on T031 and the US2 checkpoint.
- [X] T035 [US3] Add revocation and temporary-failure recovery to protected refresh, transaction, Play and diagnostic paths in `crates/launcher-core/src/catalog/service.rs`, `crates/launcher-core/src/access/reconcile.rs`, `crates/launcher-core/src/modpacks/{service,recovery,executor}.rs` and `crates/launcher-core/src/launch/service.rs`. Recheck the active account's exact installed restricted bindings during online access refresh, including ones absent from discovery. Publish retained eligibility, owner-only revocation or temporary unavailability under the existing scope guards, with public browsing independent. Check final guarded scope and eligibility, apply accepted denial and outage fences to every persistent activation path including recovery, cancel invalid grants, and preserve worlds and independent public workflows. Apply [Local protected ownership.Account scope](data-model.md#records), [Local protected ownership.release binding](data-model.md#records), [Local protected ownership.placement](data-model.md#records), [Local protected ownership.transaction state](data-model.md#records). Depends on T031, T033 and T034.
- [X] T036 [US3] Scope IPC events and visible errors by account and render localized revoked versus unavailable recovery states in `src-tauri/src/commands.rs`, `ui/src/ipc/events.ts`, `ui/src/ipc/errors.ts`, `ui/src/ipc/generated/`, `ui/src/pages/Modpacks.tsx` and `ui/src/i18n/fr.json`. Register the tests and regenerate bindings. Depends on T032 and T035.

## Phase 6: Polish & Cross-Cutting Concerns

- [X] T037 [P] Add the isolated, disabled-by-default deployment definition and least-privilege roles in `backend/access-api/template.yaml`. Verify private bucket access, immutable grant targets, retention, rate controls and safe logging on a disposable target only when authorized. Depends on T036.
- [X] T038 [P] Document UUID membership, access reviews, recovery, safe deployment and the sourced cost assumptions in `docs/restricted-access-operations.md`. State the grant-expiry and already-downloaded-file limits. Depends on T036.
- [X] T039 Run the mocked [automated gate](quickstart.md#automated-gate) and record desktop, service and publisher results in `specs/007-restricted-access/validation.md`. Confirm public inventories and logs exclude protected and secret canaries. Keep native and hosted results separate. Depends on T037 and T038.
- [ ] T040 Review the original submission, recorded app-ID approval and applicable terms for the backend's use of the Minecraft access token with `GET /minecraft/profile`. Record the evidence in `specs/007-restricted-access/validation.md`. Keep the live provider disabled while coverage is unresolved. This task does not block fixture work.
- [ ] T041 Implement the fixed HTTPS profile adapter in `backend/access-api/src/mojang.rs` through the provider boundary. Wire it into the Lambda entry point with the protected-route dispatcher, DynamoDB session and membership stores, private S3 delivery, and the signed public-catalog binding verifier. Configure the desktop to opt in explicitly to the approved disposable HTTPS origin. Run the [disposable hosted qualification](quickstart.md#disposable-hosted-qualification) from sign-in to an authorized private download and record the result in `specs/007-restricted-access/validation.md`. Keep production access disabled until the coverage and qualification gates pass. Depends on T040 and T042.
- [X] T042 Replace the original challenge flow with the authenticated profile exchange in `crates/access-contract`, `crates/launcher-core/src/access` and `backend/access-api/src`. Remove superseded routes, records and challenge-specific infrastructure permissions. Test with a mock profile provider, synthetic credentials and a fixed clock. Cover invalid or expired tokens, UUID mismatch, timeouts, rate limits, credential redaction and current group lookup. Verify that an unapproved origin receives zero requests, a credential-bearing redirect is rejected, sign-in initiates the exchange while another page is open, an outage preserves successful sign-in and public browsing, and a late result is discarded after an account switch. Apply [Access session.Bearer digest](data-model.md#records), [Access session.verified Minecraft UUID](data-model.md#records), and [Access session.issued and expiration timestamps](data-model.md#records). Inspect the persisted session record and logs for absence of the Minecraft token and the raw RAFFALE bearer. Keep the live provider disabled, rerun the [automated gate](quickstart.md#automated-gate), and record fresh results in `specs/007-restricted-access/validation.md`. Depends on T039.

## Dependencies & Execution Order

### Phase Dependencies

Setup (T001–T003) → foundation (T004–T011) → US1 (T012–T022) → US2 (T023–T029) → US3 (T030–T036) → automated gate (T037–T039). T042 revises the proof and reruns the fixture gate. T040 can be pursued separately. T041 joins T040 and T042.

### User Story Dependencies

- **US1 (P1)** uses the foundation to deliver group-only packs and exercise protected Play.
- **US2 (P2)** reuses protected publication, delivery and admission from US1. Test it independently using a public release and supplement fixture.
- **US3 (P2)** exercises lifecycle transitions for both kinds of protected content. Test it independently with preinstalled fixtures and changeable memberships.

### Within Each User Story

Run the contract and journey tests red first. Implement service and core behavior before IPC and UI. Preserve the existing lock order and reuse the public compatibility gates at each checkpoint.

### Parallel Opportunities

- After setup, T004–T006 can run together.
- US1 can run T012–T015 in parallel across the service, publisher, core and desktop suites.
- US2 can run T023–T025 in parallel across the same boundaries.
- US3 can run T030–T032 in parallel, then T033 and T034 after their respective test tasks.
- T037 and T038 can run together after T036.

## Implementation Strategy

The original fixture baseline and the verified T042 profile exchange are recorded in [validation.md](validation.md). The coverage review and disposable hosted qualification remain open.

### MVP First (User Story 1 Only)

Complete the foundation and US1. Demo an authorized member installing and starting a restricted test pack with simulated proof and delivery. Confirm guest and non-member denial and independent public browsing. Production onboarding requires the remaining stories and live qualification.

### Incremental Delivery

Add US2 for supplements, then US3 for membership changes and local reconciliation. Run the full mocked gate before provisioning disposable live validation. Record findings that affect release in the feature validation log.

### Parallel Team Strategy

Assign independent red-test batches to service, publisher, core and desktop owners. Integrate through the shared wire contract first. Serialize changes to overlapping service, transaction, and IPC files.
