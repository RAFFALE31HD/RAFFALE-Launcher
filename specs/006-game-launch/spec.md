# Feature Specification: Game Launch

**Feature Branch**: `06-game-launch`

**Created**: 2026-12-05

**Status**: Ready

**Input**: [Game launch brief](../../prompts/06-game-launch.md) and [project context](../../docs/project-context.md).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Play an installed modpack (Priority: P1)

A player selects a complete instance and chooses Play. Minecraft uses their active Microsoft account and the instance's effective memory setting. If the installed release specifies a server and online play is available, the game attempts to join it automatically.

**Why this priority**: Starting the game from a completed installation is the launcher's primary player action.

**Independent Test**: Start a complete instance with an entitled account, first with a configured server and a memory override, then with neither.

**Acceptance Scenarios**:

1. **Given** a complete instance, an eligible active account, and an available server configured for the installed release, **When** the player chooses Play, **Then** the exact installed release starts and attempts to join that server without another player action.
2. **Given** a complete instance with no configured server, **When** the player chooses Play, **Then** the game starts at its normal entry point. A valid per-instance memory setting takes precedence when present, and the global setting applies otherwise.
3. **Given** that the active session needs renewal and renewal succeeds, **When** the player chooses Play, **Then** the game starts as the same account without prompting for sign-in.
4. **Given** an incomplete installation, an unusable active account, or invalid launch settings, **When** the player attempts to play, **Then** no game starts and French guidance identifies the relevant action.
5. **Given** no network and a complete locally playable instance with a still-valid cached game session for the entitled active account and cached-session play authorized for the build, **When** the player chooses Play, **Then** the game starts for local play without attempting to join the configured online server. If the session is unusable, the launcher offers a recovery action and does not start a game.
6. **Given** an instance is starting or already running, **When** the player requests another launch of that instance, **Then** only the first launch can start a game.

---

### User Story 2 - Keep the launcher out of the way during play (Priority: P2)

A player chooses whether the launcher stays visible, minimizes, or closes its window when the game starts. They can bring the launcher back during the session and see it again when the game exits.

**Why this priority**: Players can focus on the game and return to the launcher without restarting it manually.

**Independent Test**: Run a short game session with each window preference and observe launcher visibility during launch and after exit.

**Acceptance Scenarios**:

1. **Given** a minimize or close-window preference, **When** the game starts successfully, **Then** the launcher applies that preference and restores its window when the game exits.
2. **Given** the keep-visible preference or an unsuccessful launch, **When** launch processing ends, **Then** the launcher remains accessible and shows the current outcome.
3. **Given** the launcher window was minimized or closed for play, **When** the player opens it during the session, **Then** it shows the same running instance and gives access to its console.

---

### User Story 3 - Diagnose a failed game session (Priority: P2)

A player can inspect the game console while Minecraft runs. If Minecraft crashes, the launcher explains what happened and offers the available diagnostic actions.

**Why this priority**: Players can recover from a failed session and share diagnostics with support.

**Independent Test**: Run a simulated game that emits output and exits abnormally. Exercise both a session that produces a new crash report and a session that produces none.

**Acceptance Scenarios**:

1. **Given** a running game, **When** it emits standard or error output, **Then** the launcher console displays sanitized output as it arrives.
2. **Given** an abnormal game exit, **When** the launcher observes it, **Then** it displays an actionable French crash message, offers to copy the sanitized session log when available, and offers to open a sanitized crash report when one belongs to that session.
3. **Given** a normal game exit, **When** the game stops, **Then** the launcher returns the instance to a playable state without a crash message.
4. **Given** game output or a report contains a credential used for the session, **When** the player views or copies diagnostics, **Then** the credential is absent from the displayed and copied content and from launcher logs.

---

### Edge Cases

- An update is available, or the current catalog cannot be refreshed. Use the eligible installed release and its recorded server while it remains authorized. Retain existing denial handling.
- Required game files, the managed runtime, or a complete pack record are missing or inconsistent. Block launch and direct the player to the available installation or repair action.
- The account selection or installed release changes during launch checks. Require a fresh Play action if the pending selection is no longer current.
- The configured server is unreachable or rejects the connection. The game retains its normal connection failure behavior, and the launcher treats a running game as running.
- The game exits before reaching its menu. Distinguish a failure to start from an abnormal exit after the game started. Release launch admission in both cases.
- A report from an earlier session exists, or the current report is outside the instance's crash-report location. Leave the report action unavailable for that file.
- Game output is lengthy, malformed, or contains control sequences. Keep the console responsive and render the available diagnostics as inert text.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The launcher MUST offer Play for the selected instance and verify that the exact installed pack and its associated game, loader, and managed runtime are ready before launching. Prepared game files alone are insufficient for a curated pack.
- **FR-002**: The launcher MUST use the active registered Microsoft account with verified Minecraft Java entitlement and a usable game session. It MUST attempt silent renewal when renewal is needed and services are available. It MUST block a launch that requires interactive reauthentication, lacks verified entitlement, or has been denied, and present an actionable French error.
- **FR-003**: When authentication services are unreachable, the launcher MUST support local play of a complete instance using a still-valid cached game session for the same previously verified account. It MUST honor any known revocation or denial and MUST avoid automatic online server connection in this path. A release build MUST keep cached-session fallback disabled until the applicable project approval and constitution requirements are satisfied. While disabled, the launcher MUST give actionable guidance to reconnect.
- **FR-004**: The game MUST run in the selected instance's game directory with the installed game, loader, and launcher-managed runtime. It MUST use the valid per-instance memory override when configured and the valid global setting otherwise. The player MUST be able to set or clear the per-instance override.
- **FR-005**: For online play, the launcher MUST direct the game to the server declared by the verified installed release when present. Without a server, the game MUST follow its normal startup behavior.
- **FR-006**: The launcher MUST admit at most one starting or running game per instance. It MUST prevent installation, update, repair, optional-file changes, removal, and data relocation from changing the running instance's files or moving its data root. Admission MUST be released after start failure or exit.
- **FR-007**: The launcher MUST persist the player's choice to keep its window visible, minimize it, or close it while the game runs. It MUST apply the chosen behavior after a successful start, remain able to monitor the game, and restore the window on exit if this launch hid it.
- **FR-008**: The player MUST be able to view a live, bounded game console from the launcher. The launcher MUST keep the latest session's diagnostic state available until the next accepted launch for that instance during the current launcher run. Output remains subject to per-session and shared memory limits. The launcher MUST indicate when retained content was truncated or reclaimed.
- **FR-009**: The launcher MUST distinguish start failure, running, normal exit, and abnormal exit. On abnormal exit, it MUST show actionable French guidance, offer to copy the available sanitized log, and offer to open an associated sanitized crash report when available. An old or unrelated report MUST NOT be offered as the current session's report.
- **FR-010**: Microsoft, Xbox, and Minecraft credentials MUST NOT appear in launcher logs, player-facing console or diagnostics, copied output, or recorded launch previews and test expectations. Diagnostic file actions MUST stay scoped to the selected instance, and game output MUST be treated as data.
- **FR-011**: The launcher MUST show launch progress and actionable French guidance for missing installation data, account or network failures, invalid memory settings, duplicate launches, and game startup or exit failures.

### Key Entities

- **Launch selection** — The selected instance, its verified installed release and game readiness, and the active registered account selected for the attempt.
- **Launch preferences** — The global memory setting, any per-instance override, and the launcher window behavior during play.
- **Game session** — A launch attempt linked to one instance and account, including its running state and exit outcome.
- **Session diagnostics** — Bounded, sanitized game output and any associated report available to the player for the same session.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Every case in the [feature 004 compatibility matrix](../004-game-and-loader-install/quickstart.md#compatibility-matrix) matches a token-free snapshot of the generated launch command using synthetic account data. Native acceptance reaches the game menu with an entitled account for each case on a qualified target. Record any unavailable checks as pending.
- **SC-002**: The online scenario reaches the fixture's configured server with one Play action and no additional prompt when the session is usable or silently renewable. The no-server case reaches the normal entry point, and both memory-precedence cases use the selected amount.
- **SC-003**: Across the invalid account, incomplete instance, and duplicate-request cases, zero unauthorized or duplicate games start. An authorized cached-session case starts with the network disconnected and makes zero automatic online join attempts. The unqualified release configuration starts zero children through cached-session fallback.
- **SC-004**: Each of the three window preferences produces its expected behavior, and every successful session restores the launcher window if it was minimized or closed by the launcher.
- **SC-005**: A simulated non-zero exit shows the French crash message. The report and no-report cases offer exactly the relevant diagnostic actions. The normal-exit case shows no crash message. Credential checks find zero occurrences of fixture credentials across launcher logs, console, report views, clipboard output, and launch-command snapshots.

## Assumptions

- [Feature 002](../002-microsoft-account-auth/spec.md) provides account registration and renewal. [Feature 003](../003-catalog-manifests/spec.md) provides signed release metadata, [feature 004](../004-game-and-loader-install/spec.md) provides prepared game targets, and [feature 005](../005-modpack-installation/spec.md) provides curated instance completion. Vanilla is a compatibility qualification case. Authoring and managing custom packs remain outside this feature.
- The offline path follows Principles IV and VIII of the [constitution](../../.specify/memory/constitution.md). It uses a still-valid cached authenticated game session for local play. Invented identities, expired sessions, and authorizing new accounts offline are outside scope. The public Microsoft and Minecraft sources describe licensing and session renewal. The project's approval terms govern the release acceptance of cached-session behavior, which must be recorded before release enablement. Synthetic tests can exercise both policies independently of release enablement. [Minecraft EULA](https://www.minecraft.net/en-us/eula) · [Minecraft launcher account guidance](https://help.minecraft.net/hc/en-us/articles/23431742854413-Troubleshooting-Installing-the-Minecraft-Launcher) · [Microsoft session renewal and revocation](https://learn.microsoft.com/en-us/entra/identity-platform/refresh-tokens)
- The launcher stays visible by default. Closing during play means closing the window while session monitoring remains active. A full launcher shutdown policy is outside this feature.
- Initial scope covers eligible public packs. Restricted-pack access, entitlement and serving rules belong to [feature 007](../../prompts/07-restricted-access.md). Server authentication and multiplayer permission checks remain with the game and its services.
