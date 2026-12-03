# Feature Specification: Modpack Publishing CLI

**Feature Branch**: `10-pack-cli`

**Created**: 2026-12-02

**Status**: Ready

**Input**: Give the RAFFALE team a command-line workflow to create, update, verify, compare, sign and publish modpack releases and the catalog.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Prepare and sign a public test release (Priority: P1)

A maintainer describes a public pack in a readable TOML file, lists approved direct sources or local files, and generates a release for the existing catalog. They compare releases, verify the payloads and sign the updated catalog before publishing the artifacts through the existing hosting workflow.

**Why this priority**: The team can prepare reproducible v1 and v2 packs for launcher testing before automating provider access or deployment.

**Independent Test**: Build two public fixture releases with an explicit game and loader target, direct files, local files and an optional file. Verify each release, compare them and sign the resulting catalog using a dedicated test key.

**Acceptance Scenarios**:

1. **Given** a valid authoring file, **When** the maintainer builds the release, **Then** the tool produces a launcher-compatible manifest with exact file sizes and hashes, plus the public catalog entry that binds its pack, release and game target.
2. **Given** v1 and v2, **When** the maintainer compares them, **Then** the output identifies additions, removals, content changes and changes in the game target or optional and overwrite policy before any publication.
3. **Given** a dead URL, wrong digest, conflicting destination or unauthorized download origin, **When** the maintainer runs verification, **Then** the tool exits non-zero and identifies the failing entry and cause in English.
4. **Given** a valid catalog and an authorized catalog signing key, **When** the maintainer signs it, **Then** the launcher accepts the exact signed catalog bytes and the key and its passphrase appear in no generated file or diagnostic.

---

### User Story 2 - Resolve mods and import packs (Priority: P2)

A maintainer lists mods by provider ID or imports an existing Modrinth pack. The tool selects and records compatible releases and produces an inventory that the launcher can install.

**Why this priority**: Provider resolution and import eliminate repeated manual work once the public release format has been exercised.

**Independent Test**: Use controlled provider responses for a TOML fixture containing 20 Modrinth mods, a separate authorized CurseForge ID fixture and a supported `.mrpack` fixture with optional and side-specific files and overrides.

**Acceptance Scenarios**:

1. **Given** a game version, loader and 20 Modrinth IDs, **When** the maintainer builds the pack, **Then** all 20 entries resolve to exact compatible releases and the launcher installs every selected fixture mod from the generated manifest.
2. **Given** a CurseForge ID and authorized provider access, **When** a compatible file can be distributed to the launcher, **Then** the tool records its exact release and integrity evidence. An inaccessible or ineligible file produces a diagnostic identifying the entry.
3. **Given** a supported `.mrpack`, **When** it is imported, **Then** compatible game and loader information, portable destinations, side applicability, optional settings and supported overrides are represented. Ambiguous mappings are reported for a maintainer decision.

---

### User Story 3 - Publish a verified release (Priority: P2)

A maintainer publishes the reviewed release to a configured destination and exposes it through the signed catalog. If a step fails, they can see what happened and retry safely.

**Why this priority**: Correct catalog and artifact ordering protects players from broken releases and preserves existing installs during rollout.

**Independent Test**: Publish to a controlled target. Inject a failed upload, a stale publication baseline and an interruption after immutable artifacts are staged.

**Acceptance Scenarios**:

1. **Given** verified immutable release artifacts and a reviewed catalog update, **When** the maintainer publishes, **Then** release artifacts are accessible and verified before the signed catalog advertises them, and previous immutable releases remain available.
2. **Given** a failed artifact upload or a concurrently changed catalog, **When** publication runs, **Then** it reports failure without overwriting a conflicting release or making an incomplete release discoverable. A retry reuses verified staged objects.

---

### User Story 4 - Publish restricted content safely (Priority: P3)

An authorized maintainer assigns files to access groups. The tool prepares a public release and a separate protected supplement and delivers restricted files to private storage.

**Why this priority**: Access controls must apply to the files themselves and to the metadata that locates them.

**Independent Test**: With the feature 007 contract available, prepare a mixed release containing direct and archived private files. Inspect both output sets and attempt to access the protected artifacts without membership.

**Acceptance Scenarios**:

1. **Given** a mixed pack and valid access groups, **When** the maintainer builds and publishes, **Then** the public release omits restricted content and access metadata. The protected supplement identifies the matching pack and release and contains the authorized restricted inventory. Anonymous or unauthorized users cannot retrieve private artifacts.
2. **Given** missing private configuration, an invalid access group or an archive whose access boundaries cannot be enforced, **When** the maintainer requests publication, **Then** the tool fails safely before any restricted bytes or metadata reach public output or storage.

### Edge Cases

- A missing compatible provider release, unavailable provider access or unconfirmed redistribution permission yields a precise failure. An explicitly pinned source is checked against the information available about its intended use.
- Unsupported import formats, conflicting overlays, duplicate destinations, unsafe paths and entries that cannot be mapped without a policy decision block the affected build.
- A configured mirror redirect must satisfy the same origin rules as its initial URL. For a staged local artifact, verification checks the bytes locally and checks its published source before catalog activation.
- A failed signature, stale catalog revision or conflicting immutable release blocks publication. The retry message identifies the affected release or stage.
- Public artifacts and ordinary diagnostics exclude private file identifiers, access membership, storage locations, private download links and secret material.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The tool MUST accept a readable TOML pack description containing a selected Minecraft version and loader, Modrinth and CurseForge IDs, direct URLs, local files, optional-file choices and access-group assignments as applicable.
- **FR-002**: The tool MUST resolve provider IDs to exact compatible releases for the selected game and loader, obtaining the authorized source, size and required hashes for each file. It MUST record the chosen release and fail with a precise diagnostic when no eligible file is available.
- **FR-003**: The tool MUST import supported `.mrpack` files and preserve supported dependencies, destinations, file applicability, optional settings and bundled overrides. Unsupported or conflicting data MUST be reported before a release is generated.
- **FR-004**: The tool MUST generate public manifests and catalog entries that conform to the [public publication contract](../003-catalog-manifests/contracts/publication.md), including the exact runtime target, managed destinations, sizes, digests and policy fields. It MUST respect publisher distribution permissions for any uploaded content.
- **FR-005**: Verification MUST check each payload source, its response, size and required hashes, and reject invalid destinations, unauthorized origins and redirects or conflicting content. An unreachable source or integrity failure MUST produce a non-zero exit status and a precise, safe English diagnostic.
- **FR-006**: The tool MUST show a readable diff between releases before publication, including file additions, deletions, replacements and relevant runtime, optional, overwrite and access changes. A public diff MUST preserve the private-content boundary.
- **FR-007**: The tool MUST produce a signature the launcher accepts for the exact catalog bytes under the configured catalog trust key. It MUST exclude private keys, passphrases and provider credentials from generated output, help diagnostics and logs.
- **FR-008**: The tool MUST publish to a configured destination, verify immutable artifacts before updating the signed catalog, preserve prior immutable releases, and reject conflicts with existing immutable content or a changed publication baseline. It MUST report an incomplete publication and support a safe retry.
- **FR-009**: The tool MUST separate the public release from the protected supplement for restricted entries. It MUST send restricted content only to authorized private storage, publish the protected supplement through the feature 007 contract and prevent any public artifact or ordinary diagnostic from revealing restricted files, group metadata or private links. It MUST reject restricted publication when that contract or configuration is unavailable.
- **FR-010**: All internal CLI output, help, progress and errors MUST be in English. Publication, verification and access failures MUST identify the affected stage or safe entry identifier and indicate the outcome through the exit status.

### Key Entities

- **Pack description** — Maintainer input for a pack identity, game target, source references, local files and file policies.
- **Resolved file** — An exact authorized payload with a destination, source, size, integrity evidence, applicability and optional or access policy.
- **Public release manifest and catalog entry** — The launcher-compatible inventory and its signed catalog binding.
- **Protected supplement** — Authorized inventory and download references for restricted content bound to the same pack and release.
- **Release comparison** — Reviewable changes between two exact release inventories and targets.
- **Publication attempt** — The selected destination, current catalog baseline, reviewed candidate and stage outcome.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The public MVP prepares, verifies, compares and signs two fixture releases from explicit sources. The launcher accepts the signed catalog without manual edits to generated hashes, manifest or catalog files.
- **SC-002**: The supplied 20-Modrinth-mod TOML fixture resolves all 20 mods to compatible exact releases. The launcher installs all 20 selected files from the emitted manifest.
- **SC-003**: A dead-URL fixture and a wrong-hash fixture each produce a non-zero verification result and an English diagnostic identifying the affected file and cause.
- **SC-004**: A signing exercise with identifiable test secrets produces zero occurrences of the key, passphrase or credentials in generated artifacts and captured diagnostics. The launcher accepts the original signed catalog and rejects a one-byte alteration.
- **SC-005**: A fixture import preserves every supported applicable entry and override. An unsupported or ambiguous entry results in a diagnostic rather than silent loss.
- **SC-006**: A failed artifact upload leaves zero new catalog references to that incomplete release. Retrying from the same verified baseline produces the expected signed release without changing older immutable files.
- **SC-007**: A mixed fixture exposes zero restricted bytes, identifying metadata or download links in public artifacts. Protected retrieval succeeds for the entitled fixture and is denied for unauthorized and anonymous fixtures.

## Assumptions

- The first public increment covers explicit sources, local files, manifest build and verification, release diff and catalog signing. Maintainers can deploy its artifacts through the current hosting workflow while provider resolution, import and automated deployment are developed.
- Feature 003 owns the public trust, manifest and catalog contracts. Feature 005 supplies installation for the full launcher acceptance exercise. Feature 007 supplies the protected format and authorization and storage policies needed for restricted publication.
- Unpinned provider IDs select the newest eligible published compatible release according to provider metadata. Conflicting or insufficient compatibility or permission evidence requires maintainer action. An explicit pin remains exact.
- A maintainer provides catalog signing material through the approved custody process and provider or deployment credentials where required. Re-hosting local or third-party files requires distribution rights.
