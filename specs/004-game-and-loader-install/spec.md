# Feature Specification: Minecraft, Java, and Mod Loader Installation

**Feature Branch**: `004-game-and-loader-install`

**Created**: 2026-12-01

**Status**: Ready for planning

**Input**: User-supplied installation requirements and acceptance criteria.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Install a playable game and loader (Priority: P1)

A player prepares the Minecraft release required by a modpack. The launcher installs the matching game files, Java runtime, and exact loader release. The same installation capability supports vanilla Minecraft.

**Why this priority**: Players need a complete, compatible game installation before they can play.

**Independent Test**: Start with an empty launcher data directory and a machine with no usable system Java. Prepare one vanilla release and one instance with a pinned loader. Verify both installations are ready and the launch command for each uses its launcher-managed runtime.

**Acceptance Scenarios**:

1. Given a supported vanilla Minecraft version and an empty data directory, when the player installs it, then the launcher prepares the client, libraries, platform-specific native libraries, assets, and matching Mojang Java runtime.
2. Given a verified modpack release that specifies a Minecraft version and a Fabric, Quilt, Forge, or NeoForge version, when the player prepares its game installation, then the launcher installs that exact combination and the resulting launch command uses it.
3. Given two instances with identical libraries, assets, or Java runtime files, when the second instance is prepared, then it reuses the verified shared files and keeps its own game and loader identity.
4. Given a compatible x64 or ARM64 target, when the launcher prepares an instance, then it selects native libraries and Java for that target. If required artifacts, verified loader outputs, or the required processor isolation are unavailable, it gives actionable guidance and leaves the instance unready.

---

### User Story 2 - Track, cancel, and resume an installation (Priority: P1)

A player sees what is being installed, how much work remains, and the current download speed. They can cancel the operation or resume after a connection failure without downloading verified files again.

**Why this priority**: Installation can involve many files, and restarting completed work costs time and bandwidth.

**Independent Test**: Start an installation with several files, interrupt it after at least one completed transfer, restart the launcher, and count which files are requested on resume. Repeat with player cancellation.

**Acceptance Scenarios**:

1. Given an active installation, when work advances, then the UI reports the current step, file counts, byte progress and speed in MB/s during downloads, and offers cancellation.
2. Given an interrupted or canceled installation, when the player restarts the launcher and resumes, then verified files are reused, recoverable partial transfers continue when the source permits, and the instance is marked ready only after all required files pass verification.
3. Given an installation that cannot continue because of unavailable content, insufficient disk space, or denied write access, when the operation stops, then verified files remain available for a later retry and the UI explains how to recover.

---

### User Story 3 - Repair a damaged installation (Priority: P2)

A player runs a repair check on a previously prepared instance. The launcher checks every managed file used by it and replaces or rebuilds damaged and missing files.

**Why this priority**: Players can recover an installation while keeping their saves, settings, and unrelated files.

**Independent Test**: Install an instance, corrupt a managed file, remove another, and add a save. Run repair, verify the resulting managed files, and compare the save with its original contents.

**Acceptance Scenarios**:

1. Given an instance with a corrupted managed file and a missing managed file, when the player runs repair, then both are restored and pass verification, intact managed files are reused, and player data is preserved.
2. Given the damaged file is shared with another instance, when repair runs, then the repaired shared file is available to both instances and their pinned releases are preserved.
3. Given a required repair source is temporarily unreachable, when repair cannot finish, then the launcher identifies the affected installation as needing repair and offers retry with actionable French guidance.

### Edge Cases

- A requested Minecraft, loader, operating system, and architecture combination can lack compatible upstream Java or native artifacts. Surface the specific compatibility issue and avoid a silent version or architecture substitution.
- An interrupted transfer can contain an incomplete file, or the source can change before resume. Reuse verified files, resume a partial transfer only when its remote identity can be confirmed, and verify the complete file before use.
- Invalid or missing expected hashes, unsafe destinations, and files that fail verification prevent the affected installation from becoming ready.
- A failed or canceled repair can leave shared material incomplete. An instance that depends on affected files is eligible for launch only after those files are verified again.
- Concurrent preparations can request the same shared artifact. Both must observe a consistent verified file once it becomes available.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The launcher MUST prepare the requested Minecraft version by acquiring its client, required libraries, platform-specific native libraries, and assets. It MUST select artifacts for the target OS and x64 or ARM64 architecture, including Apple Silicon, wherever the upstream combination is available.
- **FR-002**: The launcher MUST acquire and use the Mojang-provided Java runtime matching the selected game version and platform. It MUST keep that runtime under launcher management and work with no Java installed on the system.
- **FR-003**: For an eligible verified modpack release, the launcher MUST prepare the exact Fabric, Quilt, Forge, or NeoForge release specified for its Minecraft version. If a loader requires processor execution, eligibility requires OS-enforced write confinement on the selected platform and independently verifiable expected outputs for the exact release. Unqualified releases remain browseable with actionable installation guidance. The launcher MUST support vanilla and the legacy Forge cases in SC-001.
- **FR-004**: Identical verified libraries, assets, and Java runtimes MUST be shared across instances. Instances requiring different artifacts MUST retain the correct versions independently.
- **FR-005**: During installation and repair, the launcher MUST report the current step, completed and total files and bytes when known, and the current speed in MB/s during transfers. The player MUST be able to cancel either operation.
- **FR-006**: After cancellation, connection loss, or a launcher restart, the next attempt MUST reuse files that pass verification and download only missing or invalid content. It MUST resume an incomplete transfer when the missing range can be identified and safely retrieved.
- **FR-007**: The launcher MUST verify downloaded files against their expected hashes before use, keep all installation writes within the authorized launcher directories, and mark an installation ready only when all required managed files have been verified. Missing integrity evidence or incompatible required files MUST result in an actionable failure.
- **FR-008**: When the player requests repair, the launcher MUST verify the hash of every managed file required by that installation, including shared files. It MUST replace or rebuild missing or invalid files, preserve verified files and player-owned data, and confirm readiness only after successful verification.
- **FR-009**: The launcher MUST display actionable French progress and error text for installation, resume, and repair. Errors MUST distinguish compatibility, network, disk or access, and integrity failures using stable error codes.
- **FR-010**: The prepared installation MUST expose the exact game version, loader, and managed Java required to build the launch command for the selected instance. The existing account ownership and sign-in rules MUST apply when running the game.

### Key Entities *(include if feature involves data)*

- **Game installation** — The selected Minecraft version, target platform, optional exact loader release, required managed files, and readiness state for an instance.
- **Managed file** — A required game, runtime, or loader file with an expected hash and a designated launcher-controlled location. It may be reused by multiple installations.
- **Managed Java runtime** — The Mojang-provided Java distribution selected for a game version and platform, shared by compatible installations.
- **Installation operation** — A preparation or repair attempt with a current step, progress, outcome, and verifiable work available for reuse after interruption.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: All seven required cases install successfully: the latest stable vanilla release at validation time, Fabric, Quilt, Forge and NeoForge on recent compatible releases, and legacy Forge on Minecraft 1.12.2 and 1.7.10. Feature 004 CI checks complete installation and build the launch command for each case using recorded upstream inputs. The manual acceptance check reaches the game menu for each case with an entitled account after feature 006 provides the launch path. Keep that check pending until observed. Record the exact validated game and loader releases.
- **SC-002**: A clean-install validation on supported x64 and ARM64 targets, including Apple Silicon, selects compatible native libraries and starts with the launcher-managed Mojang Java on a profile without a usable system Java. Record any unsupported upstream version and platform combinations.
- **SC-003**: After a network cut and launcher restart, the resumed installation downloads zero already-verified files and reaches ready once missing content is restored. Repeat with player cancellation and check that the UI reports the step, file progress and download speed while work is active.
- **SC-004**: After one managed file is corrupted and another is removed, repair restores both to their expected hashes. All intact managed files and player saves retain their original contents.
- **SC-005**: Preparing a second instance with the same verified libraries, assets, and runtime downloads zero copies of those files and stores one shared copy of each.

## Assumptions

- The platform baseline comes from [feature 001](../001-app-foundation/spec.md). The x64 and ARM64 requirement applies where the selected game, runtime, and loader have compatible upstream artifacts. The acceptance matrix requires the listed legacy Forge cases on a compatible target. Unsupported combinations must be recorded with their reason.
- The validated catalog and release manifests from [feature 003](../003-catalog-manifests/spec.md) supply the selected game and loader versions for modpacks. This feature prepares game, Java, and loader files. Managed modpack payload installation and the general launch workflow are follow-up features.
- Manual launch validation uses an entitled account under [feature 002](../002-microsoft-account-auth/spec.md). CI uses recorded fixtures and simulated providers so it can exercise installation and command construction without live services or player credentials.
- Repair covers the files managed by this feature. Saves, player configurations and manually added content are outside its repair inventory.
- The [feature 004 project prompt](../../prompts/04-game-and-loader-install.md) defines the validation matrix, supported loader families, architecture expectations, and MB/s display unit.
