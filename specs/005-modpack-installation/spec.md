# Feature Specification: Modpack Installation and Updates

**Feature Branch**: `05-modpack-installation`

**Created**: 2026-12-02

**Status**: Ready

**Input**: Install a curated modpack in one click, apply published updates while preserving player data, manage optional files, and open or delete an instance.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Install a modpack (Priority: P1)

A player selects a published pack and installs it in one action. The launcher prepares Minecraft, Java and the specified loader, then places the pack files in an isolated game directory.

**Why this priority**: A player needs a complete instance before using the pack.

**Independent Test**: Install a verified release containing required client files, overrides, optional choices and a server-only file into an empty profile with no prepared game.

**Acceptance Scenarios**:

1. **Given** a verified release that the launcher can prepare, **When** the player selects Install, **Then** the launcher prepares the required game, Java and loader, installs the required and enabled client files and overrides, and shows the exact pack release as installed only after all of those steps succeed.
2. **Given** two different packs, **When** both are installed, **Then** each has its own game directory, including separate mods, configuration, saves and screenshots. A game already prepared for one pack does not make that pack appear installed.
3. **Given** preparation or a pack transfer fails, **When** the player returns to the instance, **Then** the launcher reports the incomplete work with an actionable recovery option and reuses verified files on retry.

---

### User Story 2 - Apply a published update and keep player content (Priority: P1)

A player sees that the team published a new release and chooses when to apply it. The update replaces changed pack files, removes obsolete managed files and preserves the player's content.

**Why this priority**: Players must be able to stay current without losing worlds or personal changes.

**Independent Test**: Start with a complete v1 instance, create a world and add player files. Publish v2 with one added mod, one removed mod, one changed mod and an unchanged control file.

**Acceptance Scenarios**:

1. **Given** complete v1 and a verified publication advertising v2, **When** the catalog refreshes, **Then** the instance shows Update available. When the player confirms the update, the managed files match the selected v2 inventory, the obsolete mod is gone and the unchanged file is reused.
2. **Given** a world created in v1, screenshots, changed game options and a player-added file, **When** the update completes, **Then** all four remain intact and the world is still in the instance's saves directory.
3. **Given** an edited managed configuration, **When** the new release changes or drops it without requiring overwrite, **Then** the player's copy survives. If the new release requires overwrite, the player sees which configurations will change and can confirm or decline before any existing pack files are changed.
4. **Given** an unmanaged file occupies a new managed destination, **When** an update is requested, **Then** the launcher preserves the existing file and explains the conflict without reporting the new release as installed.
5. **Given** an update is interrupted, **When** the player reopens the launcher, **Then** the instance shows the previous complete release if it remains intact or shows an incomplete update with a recovery action. The target release is shown as installed only after successful verification.

---

### User Story 3 - Manage optional files and the instance folder (Priority: P2)

A player adjusts optional content from the instance page, opens the game directory or removes the instance while keeping personal files.

**Why this priority**: Players need control over optional content and access to their local files.

**Independent Test**: Use a complete instance with an optional mod, a cached copy of that mod, a player-created save and a second instance.

**Acceptance Scenarios**:

1. **Given** an enabled optional mod, **When** the player disables it, **Then** it is no longer loadable from the instance's mods directory and the choice survives restart. Re-enabling restores the verified file without a download when a usable local copy exists.
2. **Given** an installed instance, **When** the player selects Open folder, **Then** the system file manager opens that instance's game directory without exposing unrelated directories through the action.
3. **Given** an instance with player data, **When** the player confirms deletion, **Then** the instance and its managed content are removed from active use, the player is told where retained personal files can be found, and the second instance and its dependencies remain usable. Cancelling leaves the instance intact.

### Edge Cases

- A superseded or withdrawn publication cannot silently retarget an operation. A withdrawn pack's local data remains available for folder access and deletion.
- A missing hash, a mismatched file, an unsafe destination or redirect, an undeclared archive member, or a path redirected outside the game directory blocks affected work and never activates an unverified release.
- An interrupted download, cancellation, insufficient disk space or a denied write leaves recoverable state and an actionable error. A partially applied update is not reported as complete.
- When an edited configuration disappears from the release, its copy becomes player-owned and remains in the instance. When the player disables an optional edited configuration, its player edits are retained outside active use.
- A simultaneous action on the same instance cannot interleave file changes. The player can retry once the conflicting operation ends.
- An incompatible Minecraft or loader release stays visible with an explanation when game preparation cannot complete. Files belonging to an already installed release remain protected.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The launcher MUST install the exact selected, verified public release in one player action under that pack's isolated game directory. It MUST complete or reuse compatible game and loader preparation from feature 004 before placing pack files.
- **FR-002**: The launcher MUST install all applicable required files and enabled optional files, including direct files and declared override contents. It MUST exclude server-only content and keep the instance's pack completion state distinct from game and loader readiness.
- **FR-003**: The launcher MUST take payloads from the approved sources of the verified release, apply the same origin rules to redirects, and verify required sizes and integrity hashes before placement. It MUST confine writes to authorized storage and reject conflicting paths, escaping links and undeclared or invalid archive contents.
- **FR-004**: The launcher MUST show Update available when a verified team publication advertises a release different from the complete installed release. It MUST apply updates only on player action, keep the selected release fixed throughout the operation and publish the new installed version only after all affected files are verified and applied.
- **FR-005**: Updates MUST acquire only new, changed, missing or damaged required content that is unavailable as a verified local copy. They MUST reuse intact files, remove obsolete files owned by the previous installation and enforce the new managed inventory subject to optional choices and documented player-content exceptions.
- **FR-006**: Installation, updates and optional changes MUST preserve worlds, screenshots, game options, custom mods and all files outside the managed inventory. The launcher MUST preserve an unmanaged file at a conflicting destination and identify the conflict before applying changes.
- **FR-007**: The launcher MUST distinguish an edited managed configuration from the last copy it installed. An update or removal MUST preserve the edited copy unless the verified target release explicitly requires overwrite for that managed configuration. For a forced overwrite, the launcher MUST name the affected configurations and obtain confirmation before changing the instance. Declining MUST preserve the existing state.
- **FR-008**: Players MUST be able to enable or disable each applicable optional file from the instance page. Their explicit choices MUST survive restart and compatible release changes. Disabling MUST remove the file from active use, and enabling MUST reuse a verified local copy when available. Required and server-only entries MUST remain outside these controls.
- **FR-009**: Players MUST be able to open the instance game directory in the system file manager and delete an instance after explicit confirmation. Deletion MUST preserve player-owned data in a location the player can find and MUST leave other instances and shared files they use intact. If the launcher cannot preserve that data, it MUST stop and explain the issue.
- **FR-010**: Long-running operations MUST expose current step, file and byte progress where totals are known, and cancellation. Failure or interruption MUST expose a safe retry or repair path with verified data reuse. The launcher MUST serialize conflicting changes to the same instance and present actionable errors in French.
- **FR-011**: The launcher MUST track the complete or incomplete pack release and which files it manages across restarts. The catalog MUST use that pack state when displaying whether an instance is installed or has an update.

### Key Entities

- **Published pack release** — The verified pack identity, release identifier, exact game and loader, applicable files, overrides and publisher overwrite rules.
- **Instance** — A pack's isolated game directory with its installed release, current operation state, managed inventory and player-owned content.
- **Managed file** — A pack-owned destination and the identity of its last installed contents, including its applicability, optional state and overwrite policy.
- **Player content** — Saves, screenshots, game options, custom mods, unmanaged files and locally modified configurations protected by the overwrite rules.
- **Optional-file preference** — An explicit enabled or disabled choice for an identifiable client option within a pack.
- **Verified local copy** — Previously verified bytes that can satisfy an unchanged or optional file without fetching it again.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: From a clean profile, one Install action produces an isolated, complete instance of the selected fixture release. Every required or enabled client file and override matches its published contents, and zero server-only or disabled entries are active.
- **SC-002**: On the v1-to-v2 fixture with an empty reusable store for changed content, the update transfers exactly the added and modified mods, keeps the unchanged control file without a transfer, removes the dropped mod and matches the v2 managed inventory. The world created in v1, its screenshots, game options and added files have unchanged contents.
- **SC-003**: In the configuration fixture, all edited, unforced files survive, including an edited file dropped from the pack. A forced change displays its warning before modification. Declining changes zero instance files, and confirming replaces only the authorized edited configuration.
- **SC-004**: Disabling the fixture's optional mod leaves zero active copies in the instance, including after restart. Re-enabling it restores the expected contents with zero payload downloads when a verified local copy is available.
- **SC-005**: An interrupted install or update never reports the unfinished target as installed. A retry uses the verified files already present and reaches the same managed result as a clean install of the target release.
- **SC-006**: The folder action opens the selected instance. Cancelling deletion changes zero files. Confirming removes the selected instance from the active list, keeps every player-owned fixture file accessible and leaves the second instance usable.

## Assumptions

- Each public pack has one managed local instance. Cloning, multiple profiles of the same pack, custom pack authoring and migration are outside this feature.
- Feature 003 provides verified public publications, manifests and preinstallation option choices. Feature 004 provides game and loader preparation for qualified targets. Feature 006 owns game launch, and feature 007 owns restricted content.
- The team publishes immutable release contents through the existing catalog. The player chooses when to update. An update that requires a new game or loader uses the feature 004 preparation path.
- Explicit deletion removes the active instance and its managed files while retaining player-owned files separately. Managed cache cleanup policy and the physical representation of disabled files are deferred to planning.
