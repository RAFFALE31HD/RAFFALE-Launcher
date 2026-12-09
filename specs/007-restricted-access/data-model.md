# Data Model: Restricted Access

## Records

| Record | Fields | Invariants |
| --- | --- | --- |
| Identity challenge | Random ID, service-issued Mojang challenge value, initiating client verifier digest, expiry, state | Pending → consumed under a conditional write after verifier and expiry checks. Consumed is terminal, including proof failure and timeout. The clock check governs admission, TTL governs cleanup. |
| Access session | Bearer digest, verified Minecraft UUID, issued and expiration timestamps | Raw bearer returned once over TLS. It exists only in launcher memory and carries no groups. The service enforces its own expiry. Desktop reuse ends at the earlier of service expiry and the Minecraft session expiry captured at proof. Re-authentication creates a new session. |
| Membership | Minecraft UUID, set of group IDs, monotonic revision | One regional authoritative record per UUID. Empty or missing means no group. Compare revisions on edits. Group IDs are private operator data. |
| Private publication index | Monotonic revision, signature, immutable releases, group rules, approved variants and predecessor digest | Verified before activation. Active pointer changes conditionally. Release IDs cannot collide with public pack IDs. |
| Protected release binding | Target kind, pack ID, release version, signed manifest digest, origin publication revision, exact public manifest digest for a supplement | The origin revision is the first signed publication revision for the immutable binding. Later active indexes can retain that binding and authorize it without changing any of its fields. A supplement requires the same pack, version and public digest. Switching public releases cannot retarget an in-flight supplement. |
| Protected document variant | Binding, signed payload, entitled file set, content digest | Variants are immutable. Signed client-visible documents contain no group rules, object keys, or files above the selected entitlement. |
| Protected file | Opaque file ID, normalized logical destination, size, strong content digest, side and optional state | Private server mapping binds file ID to immutable object and policy. Apply existing portable path, hash, asset and size rules. Reject public and unmanaged collisions. |
| Delivery grant | File ID, immutable object identity, GET URL, expiry | Memory only. Authorize current membership and exact binding before issuance. Verify bytes before reuse or activation. Store neither URL nor its query in the journal. |
| Client access scope | Verified UUID, selection revision, request generation, accepted membership and publication revisions | An outcome can update only its captured scope and affected targets. Selection revisions prevent A → B → A replay. Protected successes carry both current service decision revisions. Applicable empty or denied outcomes advance local invalidation even after a later-issued success. Only a fresh check started after invalidation can restore the affected decision. |
| Local protected ownership | Account scope, release binding, managed path and digest, placement, transaction state | Persist only private core metadata needed for recovery under existing local roots. Use isolated protected content cache and prevent public projection from enumerating protected records. |

## Relationships and boundaries

- A proof can create at most one access session. A session authenticates a single Minecraft identity. Membership and publication form a current authorization decision independent of that session.
- A publication selects one signed variant for each permitted combination of grants. A file ID resolves only within that binding and authorized file set.
- Restricted pack instance histories stay associated with the installing account. Shared public pack instances may contain account-bound protected files, with explicit inactive and retained placements.
- A protected transaction binds root and pack admission, installation generation, active account revision and signed target. Persist stable identifiers and hashes for resume. On account drift or denial, discard or quarantine staging. Recovery never completes a protected change under a different scope.

## Transitions

| Trigger | State or effect |
| --- | --- |
| Sign-in or switch | Retire old view and session immediately, cancel protected work, require current account proof. |
| Valid access refresh | Publish only the active account's accepted filtered view and the exact authorization outcomes for its installed restricted bindings. Preserve optional choices within that scope and exact release. |
| Known revocation | Hide protected discovery, record a scoped revoked state for previously installed restricted packs, and disable new protected operations. |
| Timeout or service error | Mark unavailable. Keep player files and durable state. Allow public Play only after verifying protected files inactive. |
| Protected reconciliation | Move modified protected content to confined inactive retention if safe. Confirm loader-visible absence before Play. If cleanup cannot be verified, keep Play blocked for that instance. |
| Confirmed current authorization | Reuse verified eligible bytes or request renewed delivery grants. Commit under the guard and rebuild the authorized view. |
