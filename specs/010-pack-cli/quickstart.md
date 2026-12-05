# Quickstart: Validate pack-cli

[Spec](spec.md) · [CLI contract](contracts/cli.md) · [Publication contract](contracts/publication.md)

Run this guide after implementation. Use fixture catalogs, disposable publisher workspaces and dedicated test signing keys. Use existing [catalog key custody](../../docs/release-keys.md#catalog-signing-key-minisign) and the [feature 003 publication fixtures](../003-catalog-manifests/quickstart.md). Live author and provider credentials are optional for local fixture tests and never required by launcher CI.

## Automated gate

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
cargo clippy -p pack-cli --features s3 --all-targets --locked -- -D warnings
cargo nextest run -p pack-cli --features s3 --locked
```

Use the stable SDK-compatible Rust toolchain for the last two commands. The CLI tests run with loopback transports or test adapters. Exercise the launcher's standard Rust and UI gate for any changes to shared validation.

## Public MVP

Use authored v1 and v2 fixture descriptions under `PACK_FIXTURES`. Set `PACK_ORIGIN` to the approved publication URL and `PACK_WORK` to a disposable authorized workspace. Supply the external test signing and public key paths in `PACK_TEST_KEY` and `PACK_TEST_PUBKEY`. Set `PACK_BASELINE` to an existing test publication bundle signed under that test key. Apply the same explicit trust override to all commands that check signatures. External file URLs in the interactive test are approved, authorized test sources. Automated tests map logical origins to their mock responses.

```bash
cargo run --locked -p pack-cli -- --test-public-key "$PACK_TEST_PUBKEY" build --input "$PACK_FIXTURES/v1.toml" --out "$PACK_WORK/v1" --origin "$PACK_ORIGIN" --baseline "$PACK_BASELINE"
cargo run --locked -p pack-cli -- --test-public-key "$PACK_TEST_PUBKEY" verify --bundle "$PACK_WORK/v1" --mode local
cargo run --locked -p pack-cli -- --test-public-key "$PACK_TEST_PUBKEY" sign --bundle "$PACK_WORK/v1" --key-file "$PACK_TEST_KEY"

cargo run --locked -p pack-cli -- --test-public-key "$PACK_TEST_PUBKEY" build --input "$PACK_FIXTURES/v2.toml" --out "$PACK_WORK/v2" --origin "$PACK_ORIGIN" --baseline "$PACK_WORK/v1"
cargo run --locked -p pack-cli -- diff --from "$PACK_WORK/v1" --to "$PACK_WORK/v2"
cargo run --locked -p pack-cli -- --test-public-key "$PACK_TEST_PUBKEY" verify --bundle "$PACK_WORK/v2" --mode local
cargo run --locked -p pack-cli -- --test-public-key "$PACK_TEST_PUBKEY" sign --bundle "$PACK_WORK/v2" --key-file "$PACK_TEST_KEY"
```

Verify that v2 identifies the expected mod additions, changes and removals. Check that dead URLs and wrong hashes fail with a non-zero exit and safe English output. Confirm no fixture secret appears in captured output or generated files. Deploy the public fixture bundles through the existing test hosting workflow, preserving prior immutable files, and verify the launcher accepts each signed catalog. Once feature 005 is available, install v1 and update to v2 with the desktop packages.

### Authoring and bundle layout

Use the [v1 fixture](../../crates/pack-cli/tests/fixtures/public/v1.toml) as the TOML template. Set `pack_id`, `release_version`, `minecraft_version`, `loader`, `loader_version`, `name` and `description`. Declare each destination in `[[files]]` with exactly one source: `local`, `url`, `modrinth` or `curseforge`. Local paths are relative to the TOML file unless supplied as explicit absolute paths. For local files, covers and explicit CurseForge CDN URLs, record redistribution permission with `redistribution_evidence`. A cover uses `[cover]` with `local` and `redistribution_evidence`. Set `default_enabled` for optional entries and use `force_overwrite` only under `config/`.

Pass the complete approved HTTPS `catalog.json` URL to `--origin`. Choose a new output directory inside the publisher workspace. Upload only the declared artifacts under `public/`. Keep `control/` and publisher-private resolution receipts out of deployment packages. Use an explicit empty `--bootstrap` for the first release, or use the prior signed bundle as `--baseline`.

Modrinth IDs use the public API and need no token. CurseForge IDs require authorized API access through `PACK_CLI_CURSEFORGE_API_KEY`. The exact file must be eligible for third-party distribution and carry a provider-issued URL. A denied flag or a withheld URL cannot be worked around by deriving a CDN link. An explicit CurseForge CDN URL requires independently recorded permission. For provider entries, rebuild into another output directory under the same publisher parent to reuse the exact release lock under `.pack-cli-resolutions/`. Use `--refresh-resolution` only after reviewing the authoring changes. For `.mrpack` imports, specify `--mrpack` or `mrpack` in TOML, choose an exact matching runtime and loader, and supply `override_redistribution_evidence` for bundled overrides. Imported optional files default to disabled.

Load the catalog signing key from `PACK_CLI_SIGNING_KEY` or a file outside any checkout. Use the no-echo prompt locally. In CI use `--non-interactive` with the passphrase supplied via the protected `PACK_CLI_SIGNING_PASSPHRASE` environment variable. [Key custody](../../docs/release-keys.md#catalog-signing-key-minisign)

## Providers, import and publication

| Scenario | Expected observation |
| --- | --- |
| 20 Modrinth mods | Controlled results resolve to exact compatible releases and verify bytes. Rebuild from the same resolution without changing versions. Install the emitted release using feature 005 when that path is available. |
| CurseForge IDs and direct fallback | Authorized available files resolve. Denied or missing permission, missing API approval and withheld URLs produce actionable errors. Explicit authorized CDN sources work without API credentials and generate verified SHA-512. |
| Import | Build from a supported `.mrpack` plus a maintainer description. Compare normalized side, optional state and overrides. Reject traversal, duplicate members, unsupported metadata and ambiguous overlays. |
| GitHub | Stage immutable files, deploy them, verify public readback and activate the signed pair. Inject a branch update, missing served object or delayed deployment and verify safe retry. |
| S3 | Stage with conditional creates and activate under one writer lease. Exercise an immutable conflict, a concurrent writer, a signature-only partial write and a lost response after activation. Verify the pair through the serving origin. |
| S3 bootstrap recovery | Interrupt after writing the first signature. Resume the journaled candidate with the catalog still absent. In a separate fixture, use `--phase abort-bootstrap` to conditionally remove the exact observed signature. An unexpected signature leaves the target untouched. With the pair already committed, an activation retry succeeds after readback and abort returns non-zero without any writes. |
| Restricted output | Until feature 007 is available, a mixed candidate fails safely. After integration, use a synthetic restricted pack and independently test authorized retrieval, anonymous denial and an exhaustive scan of public artifacts for private fixture markers. Change only a protected access assignment after review, keeping the public catalog unchanged, and verify that activation rejects the stale private review. |

Use a disposable target serving the v1 baseline and matching the v2 bundle's configured serving origin. Build `pack-cli` separately with the dedicated test catalog public key in the build-time `RAFFALE_CATALOG_PUBLIC_KEY` variable. Use credentials scoped to the disposable repository or bucket and prefix. Real hosted publishers reject `--test-public-key`. Set `PACK_PUBLISH_CLI` to the path of this binary with the appropriate features, `PACK_TARGET` to `github` or `s3`, and `PACK_TARGET_CONFIG` to the test target configuration. Review the baseline, destination and changes printed by the first command, then set `PACK_REVIEWED_DIGEST` to the publication review digest it prints. For GitHub Pages, explicitly deploy each commit before checking its public readback. [Hosted trust boundary](contracts/publication.md#hosted-trust-boundary)

```bash
"$PACK_PUBLISH_CLI" diff --from "$PACK_WORK/v1" --to "$PACK_WORK/v2" --target "$PACK_TARGET" --target-config "$PACK_TARGET_CONFIG"
"$PACK_PUBLISH_CLI" publish --bundle "$PACK_WORK/v2" --target "$PACK_TARGET" --target-config "$PACK_TARGET_CONFIG" --phase stage
"$PACK_PUBLISH_CLI" verify --bundle "$PACK_WORK/v2" --mode hosted
"$PACK_PUBLISH_CLI" publish --bundle "$PACK_WORK/v2" --target "$PACK_TARGET" --target-config "$PACK_TARGET_CONFIG" --phase activate --reviewed-digest "$PACK_REVIEWED_DIGEST"
```

For GitHub Actions, keep pack inputs in the modpacks repository, run a pinned pack-cli build, use a protected publishing environment, and grant only the target permissions required. Use short-lived AWS credentials through the [standard chain](https://docs.aws.amazon.com/sdk-for-rust/latest/dg/credproviders.html), with [OIDC for Actions](https://docs.github.com/en/actions/how-tos/secure-your-work/security-harden-deployments/oidc-in-aws) where configured. Use secret environment inputs for noninteractive signing and omit private staging from shared artifacts.

Keep the same bundle and its control files while retrying an incomplete publication. For GitHub, deploy the exact reported commit and retry activation if the serving origin is still behind. For S3, exclude `__raffale_control/` from public delivery and preserve the publisher's lease and receipt until public readback completes. Retry the exact previously reviewed candidate or follow the [S3 conditional recovery rules](contracts/publication.md#s3) when the observed state is unexpected. An abort of an already-committed bootstrap leaves the active release in place.
