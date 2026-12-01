# Feature Specification: Catalog and Modpack Manifests

**Feature Branch**: `003-catalog-manifests`

**Created**: 2026-11-30

**Status**: Ready for planning

**Input**: [Catalog and modpack manifest prompt](../../prompts/03-catalog-manifests.md) and [project context](../../docs/project-context.md).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Browse the public modpack catalog (Priority: P1)

A player opens Modpacks to see what RAFFALE offers and which packs are installed or have a new release. The RAFFALE team can add, update or withdraw a pack through an online publication without releasing a new launcher.

**Why this priority**: Pack discovery gives players a starting point for installation and gives the team control over the current offering.

**Independent Test**: Publish a signed fixture with three packs using Fabric, Forge and NeoForge. Provide local installation records for two of the packs to exercise all card states without installing game files.

**Acceptance Scenarios**:

1. **Given** the three-pack fixture, **When** the player opens Modpacks, **Then** each card shows its name, image, short description, Minecraft version, loader and local state. The fixture shows one card each for not installed, up to date and update available.
2. **Given** a launcher showing an earlier publication, **When** the team publishes and the launcher refreshes a valid catalog that adds one pack and withdraws another, **Then** the visible list reflects those changes in the same launcher build and the withdrawn pack's local files are preserved.
3. **Given** a valid empty catalog, **When** the player opens Modpacks, **Then** the page explains in French that no public modpacks are available.

---

### User Story 2 - Browse safely when the catalog cannot be refreshed (Priority: P1)

A player can still see the last verified list during a connection outage. The launcher explains when the list is cached and warns the player when it rejects an untrusted or incompatible publication.

**Why this priority**: A remote catalog controls which pack releases the launcher can trust. A failed refresh must preserve the previous good publication.

**Independent Test**: Load a valid catalog and restart the launcher with the source unavailable, then repeat with a catalog changed by one byte after signing and with a correctly signed catalog using an unsupported schema version. Repeat each failure with an empty cache.

**Acceptance Scenarios**:

1. **Given** a cached verified catalog, **When** the source is unreachable, **Then** the cached list remains visible with a French notice that it may be out of date. With no verified cache, the page explains the outage and offers retry.
2. **Given** a catalog changed after signing, **When** the launcher refreshes, **Then** it rejects the publication, never presents its entries, preserves any verified cache and displays an actionable French integrity error.
3. **Given** a correctly signed catalog that requires a newer launcher, **When** the launcher refreshes, **Then** it preserves any usable cached list and displays UI copy « Mettez à jour le launcher ».
4. **Given** a verified cached catalog, **When** the source confirms that the publication is unchanged, **Then** the launcher keeps the current list without reacquiring the catalog contents or displaying a stale-data warning.

---

### User Story 3 - Validate a pack release and choose optional content (Priority: P2)

The RAFFALE team publishes a precise release description for each pack. A player can review the optional client content in a verified release and disable items such as shaders before installation is introduced.

**Why this priority**: The next installation features need a complete, trusted release description and the player's optional-file choices.

**Independent Test**: Use a signed catalog with one referenced release and optional client content. Exercise a valid manifest and separate fixtures for altered content, missing hashes, unsafe paths, disallowed sources and a future schema. For structural validation failures, publish a matching manifest digest in the signed test catalog so the test reaches the intended check.

**Acceptance Scenarios**:

1. **Given** a verified release with a required mod and optional shaders, **When** the player opens its options and disables the shaders, **Then** the required mod remains selected, the shader choice is retained after restart and neither file is downloaded by this feature.
2. **Given** a manifest whose content does not match the integrity reference in the verified catalog, **When** the launcher loads it, **Then** the release is unavailable and the player sees an actionable French error.
3. **Given** a manifest that omits a file's integrity hash, targets an absolute or escaping path, or points to a disallowed download origin, **When** the launcher validates it, **Then** the release is unavailable and each failure category produces its own stable error code and French guidance.
4. **Given** an otherwise authentic manifest with an unsupported schema version, **When** the player opens the pack's options, **Then** the release remains unavailable and the page shows UI copy « Mettez à jour le launcher ». Other valid packs remain browseable.
5. **Given** a release fixture containing the supported file categories, runtime requirements, a server address and override rules, **When** the team validates it against the published format, **Then** it describes one unambiguous release. Every entry identifies its source, integrity evidence, applicability and destination, and the override rules preserve player-owned mods and locally modified configs by default.
6. **Given** a signed public catalog containing a pack explicitly marked restricted, or a referenced public manifest containing a file marked restricted, **When** the launcher validates the document, **Then** it rejects the affected document without exposing that content in the modpack list or options.

### Edge Cases

- Switching from a verified catalog to a newer valid one replaces the cached list. A withdrawn pack stays withdrawn on the next offline visit.
- An unchanged publication keeps the current verified list. The launcher distinguishes this successful check from serving a cached list after a failed refresh.
- A corrupt or incompatible cached catalog is unusable. If the source is also unavailable, the launcher uses the same recovery flow as for an empty cache.
- If a card image is missing or cannot be loaded, a placeholder keeps the pack discoverable.
- The public catalog may be browsed without signing in. A cached catalog does not confer access to restricted content or change account, offline launch or entitlement rules.
- An unreadable release manifest affects its pack. The rest of the verified catalog remains browseable.
- An unsafe destination includes parent traversal, an absolute path on any supported platform, a reference outside the instance, or two entries resolving to the same destination. A managed file must also leave room for protected player paths, including when its destination would replace a directory containing one of those paths. Installers must also verify confinement against the actual filesystem when placing content.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The launcher MUST list the public packs from the current verified online catalog. A valid publication MUST be able to add, update or withdraw a pack without a new launcher release. A withdrawal MUST leave local instances untouched.
- **FR-002**: Each pack card MUST show its name, image or placeholder, French short description, Minecraft version, loader and local state. The launcher MUST derive local state by comparing the advertised release with the valid installed record for the same pack identity.
- **FR-003**: The launcher MUST verify a catalog's publisher signature against the launcher-trusted key before accepting it. A missing or invalid signature MUST reject the publication in full. The launcher MUST verify each manifest against its integrity reference in a verified catalog and confirm the manifest belongs to the advertised pack and release before treating the release as usable.
- **FR-004**: The launcher MUST retain the last verified, supported catalog across restarts and replace it only after accepting a complete valid publication. When refresh fails, it MUST show the usable cached catalog with a notice and retain the cause of rejection or unavailability. With no usable cache, it MUST show a recoverable empty state with retry. An unchanged response MUST retain the verified catalog without requiring a fresh copy of the catalog contents.
- **FR-005**: The catalog and manifests MUST identify their format version. The launcher MUST reject unsupported versions. An authentic document that requires a newer launcher MUST provide the update guidance in French.
- **FR-006**: Every release manifest MUST identify the pack and release, Minecraft version, loader and loader version, file inventory, and any pack-specific Java requirement, recommended memory and server address for automatic join. These fields describe the desired instance and future launch behavior.
- **FR-007**: Each managed file MUST specify its relative instance destination, ordered direct download sources, size, mandatory integrity hash information, client or server applicability, and whether it is optional. The manifest MUST cover mods, configuration files, resource packs, shaders and other managed files. It MUST also describe any overrides and their overwrite policy.
- **FR-008**: The launcher MUST reject manifests with missing or invalid file hashes, unsafe or conflicting destinations, or a download source outside the approved origins. Future file delivery MUST preserve the origin restriction through redirects and verify file integrity before placement. Third-party content MUST use its authorized distribution source.
- **FR-009**: A player MUST be able to change the inclusion choice of each optional file applicable to the client. The manifest MUST provide an initial choice for each optional file. The launcher MUST retain an explicit player choice across restarts while that option remains identifiable for the same pack. Required files MUST remain selected.
- **FR-010**: The release format MUST enable later installers to distinguish managed content from player-owned content. Player-added mods in the designated custom folder MUST remain outside the managed inventory. A locally modified configuration MUST be preserved by default and MAY be replaced only when the manifest explicitly requires overwrite. Override destinations MUST follow the same confinement rules as regular files.
- **FR-011**: Public catalog entries and public release manifests MUST describe only publicly available packs and files. Public artifacts MUST exclude identities, names, destinations and download links for restricted content. The launcher MUST reject a public catalog containing a pack explicitly marked restricted and reject a public manifest containing a file explicitly marked restricted. The reserved access metadata MUST grant no permissions in this feature.
- **FR-012**: The launcher MUST expose stable English error codes for invalid catalog signatures, unverified manifests, missing or invalid file hashes, unsafe destinations, disallowed origins, unreachable sources and unsupported format versions. The player MUST see French guidance appropriate to each failure. Pack-level failures MUST leave other verified entries available to browse.
- **FR-013**: The team MUST have a documented, versioned format and shared validation contract for publishing and consuming catalogs and manifests. The format MUST represent the file inventory and optional defaults needed for future import from Modrinth packs, with differences documented for the publishing tool.

### Key Entities *(include if feature involves data)*

- **Public catalog**: A signed, versioned publication of the current public packs and their release references.
- **Pack entry**: A stable pack identity, display metadata, advertised release, game and loader information, and a manifest location and integrity reference.
- **Release manifest**: A versioned description of a single pack release, its compatibility requirements, managed inventory, overrides and launch recommendations.
- **Managed file or override**: A destination within the instance, approved download sources, size, integrity evidence, applicability and optional or overwrite policy as relevant.
- **Installed pack record**: Local evidence that an identified pack release was installed successfully. The card compares it with the advertised release.
- **Optional-content preference**: A player's explicit inclusion choice for an identifiable optional file within a pack.
- **Verified catalog cache**: The last supported and authentic publication available for browsing after a failed refresh or restart.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The reference publication shows all three expected cards, one each for Fabric, Forge and NeoForge, with all specified fields and all three local states represented.
- **SC-002**: In the same launcher build, the publication-change test shows the new pack and removes the withdrawn pack after refresh. A subsequent offline restart shows that refreshed list and the cached notice.
- **SC-003**: The one-byte tampering test exposes zero entries from the altered catalog, preserves the last good list when available and displays an integrity error.
- **SC-004**: Each invalid-manifest fixture fails at its intended check and produces the corresponding stable diagnostic. The authentic future-version fixtures for both document types display UI copy « Mettez à jour le launcher ».
- **SC-005**: The optional-file fixture preserves the player's choice after restart, keeps every required file selected and transfers zero modpack payload files.
- **SC-006**: All public publication fixtures that declare restricted content are rejected. Public fixtures used for discovery contain zero restricted pack or file references.

## Assumptions

- Feature 03 owns public catalog discovery, publication and release validation, display of existing local states, and optional-content choices. Game, loader and modpack payload downloads, instance installation, update execution and game launch belong to later features.
- The advertised release is the target for the card state. With a valid installed record, the same release is up to date and a different advertised release shows an update available. Feature 05 will produce real installed records. Feature 03 uses existing records where available and reports not installed when a record is absent. The installer owns version reconciliation, rollback and local file verification.
- Public catalog assets and metadata use approved publication sources. Publishing automation, hosting deployment, manifest import and signing workflows for maintainers belong to the publishing feature. The initial provider, release key provisioning and source allowlist details are planning decisions.
- Restricted catalog entries and file supplements belong to feature 07 and require server-side authorization and private delivery. Public catalog browsing uses no Microsoft credentials.
- The baseline format describes Fabric, Forge and NeoForge in acceptance fixtures. Exact loader and runtime installation support belongs to feature 04. Quilt support is outside this feature's acceptance baseline.
- The first release also needs to preserve custom mods and may migrate legacy worlds and settings. Feature 03 provides the distinctions needed for later updates. Migration, full custom modpacks and final brand assets are outside this specification.
