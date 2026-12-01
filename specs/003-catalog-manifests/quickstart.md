# Quickstart: Verify the Catalog and Modpack Manifests

Run these checks after implementation. Use the existing Rust toolchain, desktop prerequisites, pnpm install and isolated test directories from the [foundation quickstart](../001-app-foundation/quickstart.md). Public catalog validation needs neither an authenticated Minecraft session nor Mojang application approval.

## Automated Validation

Run from the repository root:

```bash
pnpm -C ui build
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
git diff --exit-code -- ui/src/ipc/generated
pnpm -C ui typecheck
pnpm -C ui lint
pnpm -C ui test
```

Match the generated-binding check against the implementation commit that includes the regenerated outputs. The three-platform CI workflow is the integration gate.

Use signed fixture catalogs with immutable, stable logical URLs and a fixture public key. Inject a fixture-only transport that maps their logical origin to the Wiremock server, leaving production origin validation active for the original references. Keep fixture generation signing keys temporary and outside the repository. Commit the resulting public key, signed fixture bodies and detached signatures. Make separate signed matching-digest fixtures for malformed manifests so their tests reach structural and business checks. Build tests must not fetch or require live signed publications.

| Case | Setup and expected result |
| --- | --- |
| Public browsing (SC-001, FR-001–002) | Open Modpacks using the reference publication. Show Fabric, Forge and NeoForge, all three ordinary local states and the expected localized card metadata. A missing or rejected cover shows the placeholder. A valid empty array shows the public-empty message. |
| Publication update and confirmed cache (SC-002, FR-003–004) | Serve a newer signed revision with one addition and one withdrawal. Confirm the new list without rebuilding, preserve local files, and retain the new list across an offline restart. A valid `304` uses one conditional catalog request and transfers neither its body nor a signature. |
| Failures and interrupted cache activation (SC-002–003, FR-003–004) | After accepting a valid pair, simulate an outage, byte mutation, wrong key, missing signature, mismatched CDN pair, failed cache write, corrupt cache and older signed publication. Serve a conditional `304` with a weakly matching ETag, then with a conflicting or malformed tag. Confirm that conflicts trigger one unconditional retry, and that a failed retry preserves the previous verified publication and validator with a stale notice. Confirm cache preservation and the correct French notice or error. Also run network and trust failures with no valid cache, and an unsolicited `304`. |
| Manifest integrity and contract (SC-004, FR-003, FR-005–008, FR-010, FR-012–013) | Verify both JSON Schemas and shared semantic rules. Test a mismatched manifest digest, signed release identity mismatch, missing and malformed hashes, unsafe path forms and Windows device names as pack IDs on every host, case and ancestor collisions, managed files that would occupy directories needed by protected player paths, forbidden origins, and optional or override inconsistencies. Other published cards remain browseable. |
| Future document versions (SC-004, FR-005) | Serve an authentic future catalog and an independently referenced future manifest. Confirm the update message in each case while preserving the last good catalog when appropriate. |
| Optional items and stale operations (SC-005, FR-007, FR-009) | Disable an optional shader, restart with the same configuration, then refresh to a new release that keeps the option path. The choice persists. A required or server-only item cannot change. Delayed options, cover and preference operations from a withdrawn publication cannot modify or replace the current view. |
| Local data availability (FR-002, FR-004, FR-010) | Exercise missing, complete, incomplete and malformed installation records and a data-directory move. Catalog metadata and choices remain accessible. Card state follows the ready destination rather than a stale source path. Confirm the catalog feature performs no writes to any instance directory. |
| Restricted boundary (SC-006, FR-011) | Reject a catalog with a restricted pack and a manifest with a restricted direct file, archive or member. Inspect IPC and outgoing requests for restricted identities, paths, links and account or provider credentials. |
| No payload downloads (SC-005, FR-006–010) | Run discovery, refresh, covers and option editing with the mock server. Confirm the only remote requests are for catalog metadata, detached signatures, manifests and cover images. |

## Desktop Smoke Test

Use an isolated user profile. With a staged public publication and its matching embedded public key, start the desktop app and open Modpacks.

```bash
cargo tauri dev
```

Check keyboard navigation, loading and retry, card image or placeholder, French cache and errors, durable optional choices, and cache browsing after a disconnect. Run on the foundation's supported WebViews, in particular WebKitGTK and WKWebView. Confirm that a build without a configured catalog key keeps Home and Settings usable and explains the issue on Modpacks.

## Release Prerequisites

The maintainer provisions the HTTPS publication endpoint and a dedicated catalog signing key per [release key custody](../../docs/release-keys.md). Set the optional GitHub Actions repository variable `RAFFALE_CATALOG_PUBLIC_KEY` to the one-line Minisign public key for package builds. Supply the same build-time variable for a local configured build. Fixture validation runs independently of this variable. The private key stays outside the launcher and repository. The checked-in CI tests use fixtures. Before enabling live catalog delivery, install an artifact from the configured CI bundle job. Use it to verify the serving hostname, conditional GET and cache behavior during rollout. Record the artifact and results in `validation.md`. See the [publication contract](contracts/publication.md).
