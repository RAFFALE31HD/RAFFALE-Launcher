# Data Model: Microsoft Multi-Account Sign-In

## Persisted Account Registry

The versioned `accounts.json` document lives beside `settings.json` in app config. It contains schema version, registrations keyed by canonical Minecraft UUID, and nullable `activeUuid`. Every entry stores UUID and last validated username. Persist selection and credential-operation recovery state atomically with account metadata. Token expiry, provider responses and tokens never enter this file. On unsupported schema or unrecoverable corruption, preserve the original file and block writes until recovery.

A selected UUID must reference a registered, non-removing account. Adding the first account selects it. Additional registrations preserve selection, including an intentional empty selection. A repeat sign-in updates the same UUID. A targeted reauthentication must match the original UUID before changing that registration.

## Credential Store

One service and account label namespaced by app identifier, Microsoft client ID and Minecraft UUID identifies each retained Microsoft refresh credential. The client ID used for an entry is public metadata and is represented in account storage by a deterministic namespace fingerprint so change of configuration cannot silently reuse the previous credentials. Preserve enough namespace data to delete credentials for an old configuration. Distinguish missing credentials from locked, denied or unavailable storage. The adapter must replace the credential as a single platform item. Network renewal and removal must not modify another account's item.

Minecraft access tokens, Microsoft access tokens, Xbox tokens and user hashes stay only in core memory, with expiry where provided. Request and response DTOs holding secrets have redacted debug representations or no debug output. Commit a newly issued refresh token after checking the operation's generation and before depending on it for future restarts. If persistence fails, surface a storage failure and do not report durable renewal. Treat a response with no replacement refresh token according to the provider's grant response, preserving the existing credential for a renewal only.

## Mutation and Crash Recovery

- Serialize account mutations and final credential writes. Network IO runs outside the mutation lock. Track the per-account generation so stale renewal and reauthentication results cannot write after removal.
- For a new registration, persist an intent containing only its metadata and vault location, then create the vault item and finalize the registry. On restart, complete an intent only when the expected vault item exists. Leave the intent pending if vault access fails. A failed add never appears as successful until both stores are durable.
- For removal, persist a tombstone before deleting the exact vault item. Make the row nonselectable, invalidate pending work, and clear in-memory credentials. Delete the vault item and finalize registry removal. If a call fails after the tombstone, show a nonselectable row with a retry action and resume deletion on restart before renewal. Treat prior deletion as success only when the vault authoritatively reports missing.
- Existing-account sign-in replaces the credential in its existing namespace for the same client. After a client ID change, replacement must also clean the old item. Record both references during recovery and consider the move complete only once the old item is gone. No token is copied between namespaces.

## In-Memory State

| Entity | Fields and transitions |
| --- | --- |
| Account session | UUID and generation alongside `checking`, `ready`, `offline`, `reauthentication_required`, `unavailable`, or `removal_pending`. A transient error preserves the registry and selection. Provider-confirmed interactive consent, expiry with rejected renewal, or a missing credential marks reauthentication required. Vault unavailability marks a retryable unavailable state. `removal_pending` exposes only removal recovery actions. |
| Sign-in attempt | Opaque ID, optional target UUID, method, phase, and deadlines. Valid phases are browser pending, fallback available, device pending, verifying, and terminal success, failure, expiry, or cancellation. At most one attempt is current. Cancelled and superseded completions are ignored before credential writes. |
| Browser callback | Pending only inside core. Holds the exact redirect URI, verifier and state, temporary listener and consumed flag. Invalidate on success, cancel or timeout. |
| Device authorization | Private device code and polling timer stay in core. The public user code, validated address and expiry are transient presentation data. Clear them at completion, cancellation, or expiry. |
| Avatar | Optional in-memory re-encoded head PNG keyed by UUID. Download independently of session readiness. Missing, rejected, or failed skin data yields a bundled placeholder. Evict on removal. |
