# Feature Specification: Restricted-Access Modpacks and Files

**Feature Branch**: `07-restricted-access`  
**Created**: 2026-12-08  
**Status**: Ready  
**Input**: [Restricted-access feature brief](../../prompts/07-restricted-access.md) and [project context](../../docs/project-context.md).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Discover and install a group-only modpack (Priority: P1)

A signed-in player sees and installs the modpacks granted to their active Minecraft account. Guests and non-members can browse the public catalog.

**Why this priority**: The team needs to distribute private projects without revealing them to the public.

**Independent Test**: Compare the same publication as a guest, a signed-in non-member, and a member. Install one restricted pack as the member and check that attempts without authorization fail.

**Acceptance Scenarios**:

1. **Given** a public pack and a staff-only pack are published, **When** an authorized staff player refreshes, **Then** both packs appear and the staff player can obtain the staff pack's release and install it.
2. **Given** the same publication, **When** a guest or non-member browses the catalog or requests an unauthorized pack by a known identifier, **Then** the restricted pack's identity, existence and contents are concealed. The denial is indistinguishable from a request for an unknown restricted pack.
3. **Given** a member installed a restricted pack, **When** the member presses Play, **Then** the launcher checks the active account's permission before starting it and continues through the existing launch flow if granted.
4. **Given** restricted access is enabled and the player is on a page other than Modpacks, **When** the active account completes online Microsoft/Minecraft sign-in, **Then** the launcher starts the RAFFALE session exchange in the background. If the access service is unavailable, sign-in still succeeds and public features remain available. If the active account changes before the response arrives, the launcher discards that response.

---

### User Story 2 - Install a public pack with the right files (Priority: P2)

Two players can install the same public release and receive different team-managed files according to their groups. The team can reserve a file within a public pack without exposing its name or location publicly.

**Why this priority**: Staff and event participants can use special files while the rest of the community receives the public pack.

**Independent Test**: Install one public pack for an authorized account and a non-member on the same machine, then inspect what the launcher activates for each account.

**Acceptance Scenarios**:

1. **Given** a public release with a staff-only file, **When** a staff member installs or updates it, **Then** the staff file is verified and made available alongside the public files.
2. **Given** the same release, **When** a guest or non-member installs it, **Then** installation completes with the public files and exposes no staff-file details or missing-file error.
3. **Given** a restricted file from an earlier install remains on the device, **When** an unauthorized active account plays that public pack, **Then** the launcher makes the restricted managed file inactive before starting the game. Worlds, settings and player-added files remain available.

---

### User Story 3 - Apply membership changes and account switches (Priority: P2)

The RAFFALE team grants or removes access by Minecraft profile identity. Players see changes when they refresh and can switch between their saved accounts without carrying privileges over.

**Why this priority**: Team access changes regularly, and multiple accounts may share a machine.

**Independent Test**: Grant and revoke one membership, switch accounts during a restricted download, and interrupt the authorization check. Confirm the view, protected operations and local player data behave as specified.

**Acceptance Scenarios**:

1. **Given** the team adds a Minecraft profile to a granting group, **When** that player next completes an online refresh, **Then** the applicable pack or files are offered in the existing launcher build.
2. **Given** a player previously installed a restricted pack and has now lost its last matching grant, **When** the launcher confirms the revocation on refresh, **Then** discovery, updates and new launches stop. The same account receives an access-revoked indication for its local instance, and its worlds remain intact.
3. **Given** a member switches to a non-member while a protected request or installation is pending, **When** the old account's response arrives, **Then** it cannot restore the previous account's view, activate protected changes, or start a game for the new account.
4. **Given** the authorization service is unavailable, **When** the player refreshes or attempts Play, **Then** public functions remain available under their existing rules. Protected actions require a successful check, and temporary unavailability remains distinguishable from confirmed revocation.

### Edge Cases

- Membership in multiple granting groups confers access if any one group still grants it.
- A guest or another account on the same device receives no restricted discovery details from the previous account's cached data or local instance list.
- An invalid or expired Minecraft credential, or a profile UUID mismatch, grants no session. Expired delivery permission cannot be renewed without checking current access.
- Switching accounts or recording revocation during an operation stops protected activation. An already-running game may finish, and the launcher cannot recover bytes previously delivered to a member.
- If a protected file cannot be deactivated safely, the launcher blocks Play for the affected instance and preserves player files.
- A newer advertised release leaves the installed restricted release playable while that exact release remains authorized. Withdrawal blocks Play and preserves local recovery for the previously entitled account.
- If a public refresh introduces a restricted pack ID collision, the public entry remains visible. The conflicting restricted projection is suppressed and its files remain isolated.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The team MUST be able to grant and revoke group membership by stable Minecraft profile identity (UUID) without publishing a launcher update. A player MUST be able to prove control of their existing Minecraft account without creating a separate account.
- **FR-002**: Restricted discovery and delivery MUST be authorized by a service. After sign-in, the launcher MUST exchange the Minecraft access token with the configured RAFFALE backend over HTTPS. The backend MUST derive the UUID from the authenticated Minecraft profile and match it to the expected active UUID before issuing a RAFFALE session. The Minecraft access token MUST remain transient and excluded from storage, logging and IPC. Microsoft and Xbox credentials MUST stay in the desktop authentication flow. The service MUST check the verified UUID's current group entitlement on every protected request.
- **FR-003**: Public publications MUST contain zero restricted pack entries or restricted file details, including names, paths, hashes, group identities and download locations. A public release may indicate that additional eligible content can exist without identifying it.
- **FR-004**: The launcher MUST present authorized restricted packs alongside public packs. Guests, non-members and unrelated accounts MUST receive no restricted pack details through discovery, direct lookup, cached views or local projections.
- **FR-005**: A public pack MUST install and update for guests and non-members using its public files. Eligible restricted files MUST be presented and delivered only to the authorized active account. A denied optional supplement MUST NOT cause an otherwise valid public installation to fail.
- **FR-006**: Knowing a restricted storage location MUST grant no direct access. Each protected delivery grant MUST be scoped to the requested file and expire within 15 minutes of issue, as required by the [feature brief](../../prompts/07-restricted-access.md). Expired grants and authenticated requests lacking current permission MUST be refused.
- **FR-007**: The launcher MUST set protected views and authorizations aside as soon as the active account changes. In-flight work MUST remain bound to its original account and MUST NOT expose or activate its protected result in the new account's context.
- **FR-008**: A confirmed loss of the last grant MUST remove protected content from discovery and prevent new restricted downloads, updates, repairs and launches. A previously entitled account MUST see an access-revoked state for its own installed restricted instance and retain access to its local worlds.
- **FR-009**: Before Play, the launcher MUST verify live access for the exact installed restricted release, including its signed manifest digest. For public packs, the launcher MUST ensure ineligible protected files cannot load. If safe reconciliation fails, Play MUST be blocked for that instance. Reconciliation MUST preserve worlds, player-created content, and the existing modpack preservation guarantees.
- **FR-010**: During service unavailability, the launcher MUST fail closed for restricted operations, preserve known local player data, and continue unaffected public workflows. A temporary service failure MUST have distinct, actionable French guidance from confirmed revocation.
- **FR-011**: Restricted releases and supplements MUST satisfy the same authenticity, file verification and destination-safety guarantees as public releases. A supplement MUST be bound to the exact pack release and MUST NOT replace public or player-owned files implicitly. Launcher and service diagnostics MUST exclude credentials, private download grants, and restricted metadata unavailable to the current audience.

### Key Entities *(include if feature involves data)*

- **Minecraft identity** — The verified active account, identified by its Minecraft profile UUID.
- **Access group** — A team-managed set of Minecraft identities linked to restricted packs or individual files.
- **Restricted pack release** — A versioned pack whose details and files require a matching group grant.
- **Restricted supplement** — A set of authorized files associated with one exact public release.
- **Delivery grant** — Short-lived permission to receive one protected file.
- **Local access state** — Account-scoped knowledge of an installation and its entitlement, separate from player-owned files.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: For the tested public publication, guest, non-member and guessed-identifier cases return zero restricted pack entries or file details. An authorized member can discover and install the expected restricted pack.
- **SC-002**: The same public release installs for both a member and a non-member. The member receives exactly the applicable protected files and the non-member receives zero protected files or missing-file errors.
- **SC-003**: After a restricted delivery grant expires, the expired grant authorizes zero new requests, including range resumes. A transfer accepted before expiry may finish. A request with only a known storage location grants zero bytes. Grants expire within 15 minutes of issue. [Feature brief](../../prompts/07-restricted-access.md) · [Delivery rationale](research.md#r3--hosting-and-bounded-private-delivery)
- **SC-004**: A group grant or revocation is visible by the next successful online refresh, with zero launcher updates required. The revoked account can still recover its local worlds.
- **SC-005**: In account-switch, revocation and service-outage tests, zero stale protected results are activated and all sentinel player saves remain unchanged. The tested public workflows continue.

## Assumptions

- Feature [002](../002-microsoft-account-auth/spec.md) supplies the active Minecraft account and its verified profile. Its recorded Mojang allowlisting covers that application ID. Record whether the approval covers the backend's authenticated profile lookup before enabling live proof. [Feature 002 validation](../002-microsoft-account-auth/validation.md)
- Features [003](../003-catalog-manifests/spec.md), [005](../005-modpack-installation/spec.md) and [006](../006-game-launch/spec.md) supply verified publications, managed file preservation and the launch flow. Principles IV and VIII of the [constitution](../../.specify/memory/constitution.md) govern cached authenticated Play for public instances and require live authorization for restricted instances.
- The initial membership workflow is team-operated. Self-service enrollment and a player-facing group editor are out of scope.
- A temporary delivery grant is delegated access. If it is shared, it can remain usable within its scope until expiry. The expiry limit bounds that exposure. A known storage address without such a grant confers no rights.
- A confirmed revocation affects new launcher-controlled actions. This feature does not promise remote deletion of already delivered files or termination of a running game.
