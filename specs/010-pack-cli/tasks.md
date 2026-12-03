---
description: "Implementation tasks for the Modpack Publishing CLI"
---

# Tasks for the Modpack Publishing CLI

**Input** — [Specification](spec.md), [plan](plan.md), [research](research.md), [data model](data-model.md), [CLI contract](contracts/cli.md), [publication contract](contracts/publication.md) and [quickstart](quickstart.md).

**Tests** — Write the listed tests first and reproduce the relevant failures before implementing. Use loopback responses, fake publication targets and dedicated test keys. Keep live credentials and calls out of CI.

**Format** — `[P]` means named tasks can run in parallel after their prerequisites are complete. `[USn]` identifies the owning story. Paths are repository-relative. Field citations use the entity and field names from the data model.

## Phase 1 — Setup

- [ ] T001 Register the `pack-cli` binary and its planned baseline dependencies in `Cargo.toml`, `Cargo.lock`, `crates/pack-cli/Cargo.toml`, `crates/pack-cli/src/main.rs` and `crates/pack-cli/src/lib.rs`. Inherit workspace lints and Rust baseline, confirm the resolved default dependency graph supports it and keep the AWS SDK out of the default graph.
- [ ] T002 [P] Create the fixture harness in `crates/pack-cli/tests/common/mod.rs` with per-test workspaces, controlled HTTP routes and generated disposable signing material. Provide helpers to capture stdout, stderr and output artifacts for secret-leak assertions.

## Phase 2 — Shared foundation

- [ ] T003 [P] Add core regression tests for the existing catalog and manifest decoders, exact signature verification, catalog-to-manifest binding, and payload-origin policy in `crates/launcher-core/tests/catalog_authoring.rs`.
- [ ] T004 [P] Write workspace confinement, atomic staging, bounded concurrent transfers, exponential retry, interrupted range resume, unsafe range restart, redirect policy and safe diagnostic tests in `crates/pack-cli/tests/foundation.rs`.
- [ ] T005 Expose the minimal reusable catalog binding, signature and payload-source checks through `crates/launcher-core/src/catalog/mod.rs`, `crates/launcher-core/src/catalog/service.rs`, `crates/launcher-core/src/catalog/source.rs` and `crates/launcher-core/src/catalog/manifest.rs`. Reuse the consumer's existing paths and its production catalog trust key. Keep core checks independent of CLI credentials. Depends on T003.
- [ ] T006 [P] Implement safe English stage and entry diagnostics and exit handling in `crates/pack-cli/src/error.rs`. Map foreign errors to bounded, safe details. Cite [data-model.md](data-model.md#entities) `Verification result.safe entry identifier`, `Verification result.observed safe size/digest mismatch when relevant` and `Verification result.outcome`. Depends on T004.
- [ ] T007 [P] Implement confined workspace paths, separate public and control areas, safe explicit input reads, atomic staged writes and declared-artifact iteration in `crates/pack-cli/src/workspace.rs`. Prevent links and aliases from escaping the publisher roots. Depends on T004.
- [ ] T008 Centralize service endpoints and implement bounded streamed reads and concurrency, exponential retries for transient failures, and validated range resume for downloads retained in staging. Reuse the feature 004 downloader mechanics where policies fit. Verify the full staged digest and size before atomic placement. Separate no-redirect publication-object requests from per-hop payload-origin checks and scope credentials to their configured origin in `crates/pack-cli/src/endpoints.rs` and `crates/pack-cli/src/transfer.rs`. Test provider and payload transports against logical origins mapped to loopback. Depends on T005–T007.

## Phase 3 — US1 Prepare and sign a public test release (P1, MVP)

**Goal** — Build, verify, compare and sign launcher-compatible public v1 and v2 fixture bundles.

**Independent test** — Run `build`, `verify`, `diff` and `sign` against direct and local fixture files with optional policy. Confirm deterministic output, actionable non-zero failures, launcher acceptance of the exact signed bytes and absence of test secrets in program output and generated files.

### Tests first

- [ ] T009 [P] [US1] Add fixture TOML and build tests for explicit direct and local sources, declared covers, optional inputs, stable bytes, changed and no-op revisions, verified baseline and explicit bootstrap in `crates/pack-cli/tests/build.rs` and `crates/pack-cli/tests/fixtures/public/v1.toml` and `crates/pack-cli/tests/fixtures/public/v2.toml`.
- [ ] T010 [P] [US1] Test every mirror, dead URL, mismatched size or digest, invalid or conflicting destination, forbidden redirect and staged local versus hosted verification. Cover same-origin redirects on publication objects and a local pair signed by an untrusted key in `crates/pack-cli/tests/verify.rs`.
- [ ] T011 [P] [US1] Test deterministic diff, publication review digest and changes to file contents, runtime target, applicability, optional and overwrite policy. Confirm ordinary diffs emit no approval digest and check baseline and target binding for publication reviews in `crates/pack-cli/tests/diff.rs`.
- [ ] T012 [P] [US1] Exercise external-file and environment key paths, interactive prompt boundary and missing CI passphrase, wrong key, tamper rejection by the core and secret canary scans in `crates/pack-cli/tests/sign.rs`.
- [ ] T013 [P] [US1] Test command help, conflicting options, English progress and exit status through the built binary in `crates/pack-cli/tests/cli_public.rs`. Cover restricted annotations failing without public output while feature 007 is unavailable. Test the shared production trust default, explicit fixture-key precedence, invalid explicit keys without fallback, and rejection of bundle-supplied trust.

### Implementation

- [ ] T014 [US1] Parse the strict TOML pack description and authored entries in `crates/pack-cli/src/authoring.rs`. Validate portable paths and source alternatives before requests. Parse provider, import and restricted declarations and return actionable unavailable errors until their increments are implemented. Cite [data-model.md](data-model.md#entities) `Pack description.Schema version`, `Pack description.pack ID`, `Pack description.release version`, `Pack description.client game version`, `Pack description.loader family and exact version`, `Pack description.card metadata`, `Pack description.input entries`, `Pack description.optional import binding`, `Authoring entry.Destination`, `Authoring entry.source kind and locator`, `Authoring entry.optional version or file pin`, `Authoring entry.side`, `Authoring entry.optional flag and default`, `Authoring entry.force-overwrite flag`, `Authoring entry.access assignment` and `Authoring entry.redistribution evidence reference`.
- [ ] T015 [US1] Normalize explicit direct and local inputs, validate redistribution and stage only approved immutable payloads and covers in `crates/pack-cli/src/resolve.rs`. Implement authorized direct CurseForge CDN inputs with independently recorded permission. Cite [data-model.md](data-model.md#entities) `Resolved file.canonical destination`, `Resolved file.authorized ordered sources`, `Resolved file.byte size`, `Resolved file.required digests`, `Resolved file.applicability`, `Resolved file.optional and overwrite policy`, `Resolved file.visibility` and `Resolved file.staged content identity if local`.
- [ ] T016 [US1] Emit deterministic shared manifest and catalog objects with exact binding and immutable artifact inventory in `crates/pack-cli/src/bundle.rs` and `crates/pack-cli/src/build.rs`. Require a verified baseline or explicit bootstrap, preserve unchanged entries and apply the no-op and changed-revision rules. Verify the prior pair with the shared effective catalog trust key and reject an otherwise valid pair signed by another key. Cite [data-model.md](data-model.md#entities) `Public release.Pack ID`, `Public release.release version`, `Public release.exact game and loader target`, `Public release.immutable manifest bytes`, `Public release.manifest SHA-256`, `Public release.public immutable objects`, `Catalog baseline and candidate.Verified previous bytes and signature or explicit empty bootstrap`, `Catalog baseline and candidate.baseline revision and digest` and `Catalog baseline and candidate.candidate bytes and digest`.
- [ ] T017 [P] [US1] Implement candidate-bound local and hosted verification in `crates/pack-cli/src/verify.rs`. Apply the source checks to all mirrors, substitute only eligible staged local files in local mode and report pending readback distinctly. Verify the local signature when present. Cite [data-model.md](data-model.md#entities) `Verification result.Candidate identity`, `Verification result.per-source result` and `Verification result.outcome`. Start with T018 after T016.
- [ ] T018 [P] [US1] Implement stable release diff and the shared target-aware publication review digest in `crates/pack-cli/src/diff.rs`. Parse the canonical destination independently of hosted adapters in `crates/pack-cli/src/target.rs`. Bind approval to the exact candidate, verified baseline or explicit bootstrap, and canonical target. Project only the authorized public fields. Cite [data-model.md](data-model.md#entities) `Release comparison.Old and new release identities`, `Release comparison.additions`, `Release comparison.removals`, `Release comparison.replacements and policy or target changes` and `Release comparison.publication review digest`. Start with T017 after T016.
- [ ] T019 [US1] Implement signing of exact catalog bytes and independent core verification in `crates/pack-cli/src/sign.rs`. Read an encrypted external key or explicit environment input. Use no-echo prompting or explicit noninteractive secret input, then write only the detached signature verified against the shared effective trust key. Cite [data-model.md](data-model.md#entities) `Catalog baseline and candidate.detached signature when signed`.
- [ ] T020 [US1] Wire the public commands from the [CLI contract](contracts/cli.md) through `crates/pack-cli/src/cli.rs`, `crates/pack-cli/src/lib.rs` and `crates/pack-cli/src/main.rs`. Resolve the production key or explicit global fixture override in `crates/pack-cli/src/trust.rs` and use the same trust source in every signature-checking command. Run the US1 tests and the public quickstart fixture flow. Confirm emitted bytes pass the launcher's catalog verification without editing the bundle.

## Phase 4 — US2 Resolve mods and import packs (P2)

**Goal** — Resolve exact provider files reproducibly and import supported Modrinth packs into the same build path.

**Independent test** — Build a controlled 20-Modrinth-ID fixture, an authorized CurseForge fixture and a supported `.mrpack`. Verify exact selection and lock reuse, authorized downloads and correct side, optional and override handling. Run the full installer exercise after feature 005 is available.

### Tests first

- [ ] T021 [P] [US2] Test 20 Modrinth project responses, URL filters and User-Agent, deterministic tie-breaking, pins, primary and ambiguous files, missing dependencies and lock rebuild/refresh in `crates/pack-cli/tests/modrinth.rs` and `crates/pack-cli/tests/fixtures/providers/modrinth-20.toml`.
- [ ] T022 [P] [US2] Exercise authorized CurseForge ID resolution, pagination, file pinning, missing access, withheld URL, denied or absent permission, incompatible files, digest mismatch and credential origin isolation in `crates/pack-cli/tests/curseforge.rs`.
- [ ] T023 [P] [US2] Exercise supported index, pins, side policy and overrides, plus ambiguous overlays, duplicates, invalid paths, oversized archives and unsupported metadata in `crates/pack-cli/tests/mrpack.rs`.

### Implementation

- [ ] T024 [P] [US2] Implement the Modrinth v2 adapter in `crates/pack-cli/src/providers/modrinth.rs`. Apply the query filters and response rechecks, select deterministically, honor pins and report missing required dependencies. Cite [data-model.md](data-model.md#entities) `Resolved file.Provider project/version/file identity when applicable` and `Resolved file.authorized ordered sources`.
- [ ] T025 [P] [US2] Implement the authorized CurseForge API adapter in `crates/pack-cli/src/providers/curseforge.rs`. Require allowed redistribution and provider-issued URL, check matching file metadata and advertised integrity, then compute the launcher digest. Never derive a CDN link from a refusal. Cite [data-model.md](data-model.md#entities) `Resolved file.Provider project/version/file identity when applicable`, `Resolved file.byte size` and `Resolved file.required digests`.
- [ ] T026 [P] [US2] Implement bounded `.mrpack` index and override import using the feature 003 mapping in `crates/pack-cli/src/import.rs`. Verify destinations, exact target, archive membership and overlay conflicts before extraction or staging. Cite [data-model.md](data-model.md#entities) `Pack description.optional import binding`, `Authoring entry.Destination`, `Authoring entry.side` and `Authoring entry.optional flag and default`.
- [ ] T027 [US2] Persist the publisher-private resolution lock in `crates/pack-cli/src/release_lock.rs`. Verify exact selection and inventory before reuse, reject input mismatches and support explicit refresh. Cite [data-model.md](data-model.md#entities) `Release lock.Source description digest`, `Release lock.exact locator and file selection`, `Release lock.provider evidence`, `Release lock.effective option policy` and `Release lock.normalized inventory digest`.
- [ ] T028 [US2] Integrate provider resolution and `--mrpack` / `--refresh-resolution` with the common build and verification path in `crates/pack-cli/src/providers/mod.rs`, `crates/pack-cli/src/build.rs` and `crates/pack-cli/src/cli.rs`. Run the US2 fixtures and verify the emitted manifests with the core. Depends on T024–T027.

## Phase 5 — US3 Publish a verified release (P2)

**Goal** — Stage immutable artifacts and activate the reviewed signed catalog safely on GitHub or S3.

**Independent test** — Use a signed fixture with a test target and inject upload failure, concurrent publication and interruption between staging and activation. Confirm that prior immutable content survives, only matching objects are reused and success requires public readback.

### Tests first

- [ ] T029 [P] [US3] Test staged versus active CLI exit behavior, exact reviewed digest, signed baseline and candidate, bootstrap conflicts, immutable mismatch, failed upload, pending readback and safe retry in `crates/pack-cli/tests/publish.rs`. Reject changed candidate, baseline or target, valid signatures under untrusted keys and same-origin publication-object redirects without activation. Check that every real hosted mutation phase rejects the runtime fixture-key override before adapter invocation, including GitHub and S3 stage and activate, and S3 abort. Exercise an alternate URL pointing to the same write destination.
- [ ] T030 [P] [US3] Test expected-head GitHub commits, atomic catalog-pair commit, stale and superseded deployments, delayed serving and lost responses in `crates/pack-cli/tests/publish_github.rs`.
- [ ] T031 [P] [US3] Test S3 create/compare, lease contention and abandoned lease reconciliation, conditional pair writes, signature-only interruption, lost response and permitted recovery states in `crates/pack-cli/tests/publish_s3.rs`. Exercise bootstrap resume, conditional abort, an unexpected signature and already-committed readback. Check that an already-committed activation retry succeeds after readback without rewriting the pair. An abort against that pair must exit non-zero with an actionable error and zero writes, including lease writes. Exercise activation racing an abort preflight.

### Implementation

- [ ] T032 [US3] Implement the shared hosted phase coordinator and private attempt journal in `crates/pack-cli/src/publish/mod.rs` and `crates/pack-cli/src/publish/receipt.rs`. Reject the runtime fixture-key override for every phase before invoking a real hosted adapter. Recompute the target-bound review digest before activation, verify both pairs under the shared trust key where a baseline exists, and stage only declared artifacts. Require no-redirect readback for publication objects and per-hop authorization for payload mirrors. Reconcile remote state before retry. Cite [data-model.md](data-model.md#entities) `Publication attempt.Target identity`, `Publication attempt.attempt ID`, `Publication attempt.reviewed candidate and baseline digests`, `Publication attempt.publication review digest`, `Publication attempt.expected branch or per-object state`, `Publication attempt.immutable progress`, `Publication attempt.phase`, `Publication attempt.observed remote receipts` and `Publication attempt.last safe error`. Depends on T029 and the trust and review logic from T018–T020.
- [ ] T033 [US3] Add base64 and the optional S3 SDK and credential chain in `crates/pack-cli/Cargo.toml` and `Cargo.lock` using the dependency review in [research.md](research.md#r7-dependencies-and-toolchains). Confirm the resolved S3 graph on the SDK-compatible toolchain and the unchanged baseline of the default graph.
- [ ] T034 [P] [US3] Implement the GitHub publisher with exact-head stage and activation commits, paired mutable writes, serialized deployment and public convergence checks in `crates/pack-cli/src/publish/github.rs`. Reconcile branch and served state after a lost response. Depends on T030 and T032–T033.
- [ ] T035 [P] [US3] Implement the S3 credential chain, immutable conditional creates and publisher lease in `crates/pack-cli/src/publish/s3.rs`. Use S3 origin validators and write signature then catalog, recover only recognized states and release the owner lease conditionally. Handle the recognized journaled bootstrap signature and absent catalog under the reconciled lease. Resume with conditional catalog creation or conditionally delete only the observed signature for explicit abort before any possible activation. Reject unexpected content and unsupported delete conditions. Split already-committed activation retry from abort. Detect the committed pair in read-only preflight and reject abort with no writes. Recheck both objects under the lease before any abort deletion. Restore the old signature only in the pre-activation case, and require a new higher signed revision to restore old catalog content after possible activation. Depends on T031–T033.
- [ ] T036 [US3] Wire publication stage and activation, the required activation `--reviewed-digest` and S3-only `--phase abort-bootstrap` in `crates/pack-cli/src/cli.rs`. Reuse the target parser shared with `diff`. Exercise real-adapter rejection of the fixture-key override through the CLI without network requests. Confirm pending deployment is actionable and non-zero. Run the US3 tests with both target adapters. Depends on T034–T035.

## Phase 6 — US4 Publish restricted content safely (P3)

**Goal** — Split public artifacts from authorized private storage and deliver the matching protected supplement.

**Independent test** — With the feature 007 contract, publish a synthetic mixed pack. Scan all served public artifacts and ordinary output for private canaries and verify entitled retrieval, unauthorized and anonymous denial, and no activation if private staging fails.

**External prerequisite** — T038–T040 require the feature 007 supplement, authorization and private storage contract. Keep the rejection from T013–T014 active until all protected checks are in place.

### Tests first

- [ ] T037 [US4] Test mixed direct and archived restricted inputs, privacy canaries in public artifacts and output, entitlement and denial, invalid groups, unavailable private routing and failed private staging in `crates/pack-cli/tests/publish_restricted.rs`. Use synthetic inputs. Change only a protected access assignment with the public catalog unchanged after review. Check that activation fails for a stale or missing private review and that public artifacts and ordinary output expose no private record, digest or identifiers. Test an activation retry where the served public pair already matches the candidate, but the approved protected change is still pending. Assert that the retry reports a non-zero pending outcome while the old protected state is served. Once authorized readback confirms the exact approved protected state, including confirmed absence for a removal, assert that the retry succeeds without rewriting the public pair. Run contract-dependent cases when feature 007 is available.

### Implementation

- [ ] T038 [US4] Classify authoring entries and archive members before producing public artifacts in `crates/pack-cli/src/restricted.rs` and `crates/pack-cli/src/build.rs`. Use feature 007 types for the protected supplement, validate group assignments, segregate archives or reject unsplittable inputs, and bind the supplement to the public release. Cite [data-model.md](data-model.md#entities) `Protected supplement.Pack ID`, `Protected supplement.release version`, `Protected supplement.authorized group references`, `Protected supplement.protected inventory and private object references` and `Resolved file.visibility`.
- [ ] T039 [US4] Stage and verify restricted artifacts and deliver the supplement through the feature 007 private profile in `crates/pack-cli/src/publish/private.rs` and `crates/pack-cli/src/publish/mod.rs`. Keep staged files and supplements outside active delivery. Require private verification and revalidate the approved record against the exact protected state before either activation. Fail closed on configuration, authorization, stale approval or readback failure. Cite [data-model.md](data-model.md#entities) `Protected supplement.protected inventory and private object references` and `Publication attempt.phase` and `Publication attempt.private review binding`.
- [ ] T040 [US4] Integrate privacy-safe review, command handling and output projection in `crates/pack-cli/src/diff.rs`, `crates/pack-cli/src/cli.rs` and `crates/pack-cli/src/bundle.rs`. Add `--private-review-out` and `--private-review`. Store the review and authorized comparison in the protected workspace. Bind the exact protected baseline, supplement, inventory and private profile to the public review digest. Keep private identifiers, access metadata, links, review records and protected digests out of public inventories, public diffs and ordinary output. Run T037 against the complete path. Cite [data-model.md](data-model.md#entities) `Release comparison.replacements and policy or target changes`, `Release comparison.private review record` and `Public release.public immutable objects`.

## Phase 7 — Cross-cutting validation and documentation

- [ ] T041 [P] Document provider permission constraints, safe secret input, and the separate modpacks repository workflow with protected environments, explicit GitHub deployments and the AWS standard credential chain in `specs/010-pack-cli/quickstart.md` and `docs/release-keys.md`. Include stage, recovery and public readback instructions.
- [ ] T042 [P] Add the isolated SDK-enabled toolchain job to `.github/workflows/ci.yml`, retaining the default launcher matrix and fixture-only networking. Depends on T036.
- [ ] T043 Validate the completed increments against `specs/010-pack-cli/quickstart.md` and record evidence and pending external checks in `specs/010-pack-cli/validation.md`. Run the constitution's Rust and UI checks and the S3 lane when applicable. Use disposable hosted targets if available and record which targets were tested.
- [ ] T044 After feature 005 is available, install the generated public MVP v1 fixture in the launcher and update it to v2 using the existing test hosting workflow. Record the observed desktop results in `specs/010-pack-cli/validation.md`. Depends on T020.
- [ ] T045 After feature 005 is available, install all 20 emitted Modrinth fixture files from the generated manifest using the existing test hosting workflow. Record the observed desktop results in `specs/010-pack-cli/validation.md`. Depends on T028.

## Dependencies and execution order

- Setup → Foundation → US1. US1 delivers the local public MVP and can publish manually through the existing hosting workflow.
- US1 → US2 and US3. Both consume the US1 bundle format. US3 can be tested with an explicit-source fixture and does not require US2. Coordinate edits to `cli.rs` if both stories are active.
- US1 + US3 + feature 007 → US4. Run the fixture import and provider validation from US2 before claiming restricted classification also works through those authoring paths.
- Feature 005 gates T044 and T045. Both can use the existing test hosting workflow without waiting for the new hosted publishers. Missing desktop, live provider or hosted target access leaves the affected validation pending and does not invalidate local fixture results.
- Tests precede each affected implementation. Run validation as each increment closes and revisit T043 after later increments.

## Parallel execution examples

| Story | Parallel work after shared prerequisites |
| --- | --- |
| US1 | T009–T013 cover independent command tests. After T016, run T017 and T018 together. |
| US2 | T021–T023 develop different fixture suites. After those tests, T024–T026 implement separate adapters before T028. |
| US3 | T029–T031 cover separate test targets. After T032 and T033, T034 and T035 implement separate adapters before T036. |
| US4 | Design the synthetic test cases in T037 while the public work proceeds. Implement the protected path in T038–T040 in sequence once the external contract is available. |

## Implementation strategy

1. Deliver T001–T020 as the first increment. Validate the public fixture bundles with the existing launcher consumer.
2. Add provider selection and import, and exercise hosted publication independently using the signed public fixture.
3. Integrate restricted delivery when feature 007 is available. Record independent desktop install evidence when feature 005 is available.
