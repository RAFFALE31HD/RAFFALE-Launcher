# Feature Specification: Microsoft Multi-Account Sign-In

**Feature Branch**: `002-microsoft-account-auth`

**Created**: 2026-11-29

**Status**: Ready for planning

**Input**: Players can sign in to Minecraft Java Edition with Microsoft, register multiple accounts, switch the active account, and resume authorized sessions across launcher restarts.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Add a Minecraft Java account (Priority: P1)

A player selects the add-account action, signs in through the usual browser, and returns to the launcher. When the account qualifies, it appears with its Minecraft username and skin head.

**Why this priority**: Players need a registered Minecraft identity to use account-dependent features.

**Independent Test**: Start with an empty account list and use an eligible test account to complete the browser flow.

**Acceptance Scenarios**:

1. **Given** an empty account list, **When** a player completes browser sign-in with a Microsoft account that owns Minecraft Java Edition and has a Minecraft profile, **Then** the launcher receives the result automatically, shows the username and skin head, and selects the account.
2. **Given** a primary flow that cannot open the browser or receive the result, **When** the player completes the device-code fallback using the displayed code and address, **Then** the launcher registers the account without requiring the player to enter a password in the launcher or transfer credentials back to it.
3. **Given** an attempted sign-in that reaches a known failure, **When** the launcher reports it, **Then** the player sees the corresponding actionable French message and the registered account list and selection are preserved.

### User Story 2 - Switch or remove accounts (Priority: P2)

A player keeps multiple Minecraft identities in the launcher and can switch or remove them.

**Why this priority**: Players with multiple accounts can change identity without signing in again for each switch.

**Independent Test**: Register two distinct eligible accounts, switch between them, and remove one while checking that the other remains usable.

**Acceptance Scenarios**:

1. **Given** one registered account, **When** the player adds a different eligible account, **Then** both identities remain listed and the existing active selection is preserved.
2. **Given** multiple registered accounts, **When** the player chooses a different active account, **Then** the launcher displays it as active and restores that choice on restart.
3. **Given** a registered account, **When** the player removes it successfully, **Then** its local tokens are erased and the account does not reappear after restarting. Removing one account preserves the other accounts and their sessions.

### User Story 3 - Resume an authorized session (Priority: P2)

A returning player can use their registered account after restarting the launcher while Microsoft still permits silent renewal.

**Why this priority**: Routine restarts should not interrupt the player with another sign-in.

**Independent Test**: Restart with valid, renewable, and revoked sessions in separate cases.

**Acceptance Scenarios**:

1. **Given** a registered active account with a valid or silently renewable session, **When** the launcher restarts with the needed services available, **Then** the account is usable without player action.
2. **Given** Microsoft has revoked the session or requires interactive sign-in, **When** the launcher attempts to resume the account, **Then** it retains the registration and offers a clear French reauthentication action.
3. **Given** a registered account and a temporary network outage, **When** renewal cannot complete, **Then** the registration and active choice remain intact and the player can retry after reconnecting.
4. **Given** an active account stays selected while the launcher remains open past session expiry, **When** Microsoft permits silent renewal, **Then** the launcher renews without prompting the player or requiring another selection.

### Edge Cases

- An accepted sign-in cancellation, an expired device code, or a late result after accepted cancellation leaves the previous account state unchanged. The player can start a fresh attempt.
- Navigating away from Accounts and returning shows the current sign-in attempt and permits the appropriate next action.
- If the launcher cannot confirm that registration finished after starting the secure-storage update, show a pending result. Keep the account list and active selection unchanged until recovery confirms completion. A terminal failure must not later add an account. The launcher checks unresolved registration on restart. If secure storage is unavailable, prompt the player in French to restore it and restart.
- Cancellation leaves stored credentials unchanged if accepted before registration or credential replacement begins writing. Once writing begins, show the operation outcome and preserve recovery state as needed.
- Signing in again with the same Minecraft identity updates the existing registration without adding a duplicate.
- Removing the active account leaves the list with no active selection. The player may select another account if one remains.
- If skin retrieval fails, show a placeholder head and keep the registered account usable.
- If secure storage is unavailable, registration or removal MUST NOT report success unless the requested secure-storage change has completed. Offer a French retry action.
- An in-flight renewal MUST NOT recreate local credentials for an account after successful removal.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The launcher MUST provide an add-account action and open Microsoft's sign-in in the player's default browser. The result MUST return automatically to the launcher on the primary path.
- **FR-002**: When the primary path cannot open the browser or receive the result, the launcher MUST offer a device-code flow with the verification address and code. It MUST allow the player to cancel or restart an expired attempt.
- **FR-003**: The launcher MUST NOT ask for or collect a Microsoft password or embed the Microsoft sign-in page.
- **FR-004**: Successful registration MUST require a Microsoft account with Minecraft Java Edition ownership and a Minecraft profile. The account list MUST show each registered Minecraft username and skin head, with a placeholder when the head is unavailable.
- **FR-005**: Players MUST be able to retain multiple distinct registrations and choose the active account. The list and selection MUST persist across restarts. The first registration becomes active. Adding a different account preserves the active selection if one exists. An existing registration is identified independently of its displayed username.
- **FR-006**: Players MUST be able to remove any registered account. Successful removal MUST erase all locally held tokens for that account and MUST prevent ongoing renewal from restoring them. Other accounts MUST remain unaffected. Removing the active account clears the active selection.
- **FR-007**: The launcher MUST resume a valid session across restarts and renew it silently when Microsoft permits. When Microsoft requires interactive sign-in, the launcher MUST preserve the registration and provide a French reauthentication action. A transient connection failure MUST NOT erase a registration.
- **FR-008**: The launcher MUST protect retained session credentials in secure local storage. Microsoft, Xbox, and Minecraft tokens MUST NOT be visible in the launcher UI or appear in any launcher log, including diagnostic logs produced during failures.
- **FR-009**: Each condition below MUST have its own stable error code, an actionable French message from the UI translation resources, and a test checking its mapping.

  | Failure condition | Guidance conveyed to the player |
  | --- | --- |
  | Microsoft account does not own Minecraft Java Edition | Use an account that owns Java Edition or acquire the game. |
  | Minecraft profile has not been created | Create the Java Edition profile and retry. |
  | Minor account lacks Xbox parental consent | Ask a parent or guardian to grant consent through Xbox. |
  | Xbox Live is unavailable in the player's country | Explain regional unavailability and direct the player to Xbox support. |
  | Microsoft account has no Xbox profile | Create the Xbox profile and retry. |
  | Launcher application has not been approved by Mojang | Contact launcher support. |
  | Network is unavailable | Check the connection and retry. |

- **FR-010**: When the launcher is built without Microsoft sign-in configuration, attempting to add an account MUST present a clear French message and leave the launcher usable.

### Key Entities *(include if feature involves data)*

- **Registered account**: A distinct Minecraft identity with a stable identifier, displayed username, skin head, and session status.
- **Active account selection**: A persisted reference to one registered account, or an empty selection.
- **Sign-in attempt**: A cancellable browser or device-code journey that can succeed, fail, expire, or be cancelled without affecting existing registrations.
- **Session credentials**: Account-scoped secrets used to maintain authorization, subject to renewal, revocation, and secure erasure.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In the eligible-account acceptance tests, both sign-in journeys register the account and show its Minecraft identity. Neither requires password input in the launcher. The primary journey requires no manual transfer from the browser.
- **SC-002**: With two distinct eligible test accounts, the player can switch the active account, restart and retain the selection, and remove either account while retaining the other. Successful removal leaves zero local tokens for the removed account.
- **SC-003**: In all valid-session and silent-renewal restart cases and while an eligible account stays selected past expiry, the account becomes usable with zero interactive sign-in prompts. In the revoked-session case, the player is offered reauthentication.
- **SC-004**: All seven failure conditions in FR-009 map to distinct stable error codes and actionable French messages verified by tests.
- **SC-005**: Log inspection in the credential-handling tests finds zero token occurrences across registration, silent renewal, removal, and sign-in failure.

## Assumptions

- Real sign-in validation depends on a configured Microsoft application and the applicable Mojang approval. Test accounts and controlled service responses can cover the failure matrix independently of live availability.
- Microsoft controls session lifetime. Its documentation gives a default refresh-token lifetime of 90 days for the applicable general case and allows earlier revocation. The launcher relies on Microsoft's authorization decision for the actual session lifetime. [Microsoft identity platform refresh tokens](https://learn.microsoft.com/en-us/entra/identity-platform/refresh-tokens#token-lifetime).
- The first registration is selected automatically so returning players have a default account. When removing that selection, the player chooses a replacement explicitly.
- Account creation and password entry remain on the provider's side. Launching the game and revoking sessions outside this launcher are outside this feature's scope.
