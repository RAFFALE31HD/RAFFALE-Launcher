# Quickstart: Validate Restricted Access

[Plan](plan.md) · [HTTP contract](contracts/access-api.md) · [Publication contract](contracts/publication.md) · [Desktop contract](contracts/launcher.md)

## Prerequisites

Use the repository desktop prerequisites and a disposable data root. Prepare synthetic UUIDs for a member, a non-member and a previously authorized account, a public pack, a restricted release, and a public pack with a protected supplement. Give the public and private fixtures separate publication output roots and use only disposable fixture keys. Seed a world, edited config, and player-added mod in the local fixture. The new service and test entry points below are planned deliverables.

## Automated gate

From the repository root after implementation:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
cargo fmt --manifest-path backend/access-api/Cargo.toml --check
cargo clippy --manifest-path backend/access-api/Cargo.toml --all-targets --locked -- -D warnings
cargo nextest run --manifest-path backend/access-api/Cargo.toml --locked
pnpm -C ui typecheck
pnpm -C ui lint
pnpm -C ui test
git diff --exit-code -- ui/src/ipc/generated
```

Use loopback mocks with an injectable clock. Deny external calls in fixture tests. Run the existing desktop CI matrix and a Linux service job. Verify both the feature 010 public and private publisher paths.

| Scenario | Expected result |
| --- | --- |
| Proof | One successful exchange for a valid challenge. Wrong verifier, expired challenge, mismatched identity and concurrent replay fail. A Mojang timeout returns unavailable. The desktop stops using the access bearer when either credential expires. |
| Publication review | A public diff cannot reveal protected metadata. A missing or stale private review prevents activation. A partially published pair is retried from the journal and becomes successful only after both readbacks. |
| Discovery | Guests and non-members get public packs only. Current members get only their matching private cards and variants. Unknown and denied protected lookups return the same response. A later public catalog collision preserves the public row and isolates the conflicting private instance. |
| Delivery | A bare object location is denied. An authorized grant verifies the expected bytes. After clock expiry, both a new GET and a range resume with the old grant fail. A transfer accepted before expiry may finish. An authorized member can renew. |
| Update and revoke | A membership edit takes effect at the next successful refresh. A → B → A and an applicable denial or empty result in the same account fence affected work in both response orders. This includes a denial from an earlier-issued request after a later-issued success. Require a check issued after invalidation before reactivation. The account that previously installed the restricted pack sees its revoked state while another account sees no restricted row. |
| Installed bindings on refresh | Refresh without pressing Play. An installed binding absent from discovery stays available if the exact check succeeds. An exact denial shows revoked and world recovery to the owner. A temporary failure shows retry and preserves the world. Another account sees no private row, and public browsing continues. |
| Recovery and Play | Interrupt protected application, renew or deny access, and replay. Verify that zero stale protected files become active and zero protected launches pass after denial. Confirm unchanged saves, edited config bytes retained safely, and player-added files. Verify Play for the advertised installed binding. Advertise an update while retaining the old binding and verify Play still checks the same installed digest and origin revision under the new decision revision. Withdraw the binding and verify Play is blocked. |
| Service outage | Public discovery and unaffected public installs and Play still work. An affected public instance only launches after safe deactivation. Airplane-mode Play also requires a valid cached authenticated session and an enabled public offline policy. The restricted instance offers retry and preserves player data. |
| Disclosure | Scan public artifacts, CLI output, launcher logs, API logs, IPC and journals for fixture credentials, query-string grant canaries and unauthorized protected metadata. |

## Disposable hosted qualification

1. Record the maintainer's applicable Mojang permission and the approved challenge format before sending real credentials to Mojang for this workflow. A missing permission record leaves the live provider disabled.
2. Deploy the service with the [Cargo Lambda workflow](https://www.cargo-lambda.info/commands/deploy.html) to a disposable private target using the implementation's infrastructure definition. Use a dedicated private bucket/prefix, table, least-privilege execution role and test catalog key configured for that build. Do not use production groups or keys.
3. Stage the public and private candidates, approve the scoped reviews and activate through the [publisher contract](contracts/publication.md). Require authorized readback of both results. Scope IAM write access to the test workspace and verify S3 public access is blocked.
4. Run the launcher with `cargo tauri dev` and the disposable catalog and access endpoints set as documented by the implementation. Sign in with an entitled test account and repeat member, non-member, group-change, switch and expiry scenarios above.
5. Record versions, environment, verdicts, latency and transfer observations, dates and any skipped cases. Check the AWS spending report against the assumptions in [R6](research.md#r6--dependencies-and-operating-estimate). Remove test memberships and disable the disposable endpoint when finished.
