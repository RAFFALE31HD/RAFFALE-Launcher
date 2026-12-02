# Quickstart: Validate Game and Loader Installation

This is the validation guide for after implementation. Use the [foundation setup](../001-app-foundation/quickstart.md), [installation contract](contracts/installation.md) and [CI workflow](../../.github/workflows/ci.yml). CI runs with local fixtures and no real account. Native installation and confinement use a clean launcher profile without system Java. Manual game-menu checks depend on the entitled launch path from feature 006.

## Automated validation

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

Record the official JSON, digest evidence, source URL, and retrieval date in `crates/launcher-core/tests/fixtures/install/`. Keep Mojang and loader binaries out of the repository. Use tiny synthetic content with corresponding test digests and substitute processor outputs through the explicit test runner. Route approved logical origins to the mock server.

## Compatibility matrix

| Case | Fixture candidate from research | Automated assertion | Manual assertion |
| --- | --- | --- | --- |
| Latest stable vanilla | Mojang latest release at validation time, observed as 26.3 during planning | Game, assets and matching Java verified; launch arguments point to installed artifacts. | Reach the main menu. |
| Fabric | Minecraft 1.21.1 / Fabric 0.20.1 | Exact profile installed; inherited arguments and classpath validate. | Reach the menu with Fabric active. |
| Quilt | Minecraft 1.20.1 / Quilt 0.28.1 | Exact v3 profile installed; inherited arguments and classpath validate. | Reach the menu with Quilt active. |
| Modern Forge | Minecraft 1.21.1 / Forge 52.1.20 | Client-only and unsided steps run in order; declared patched output verifies. | Run the real processor under qualified isolation, then reach the menu with Forge active through feature 006. |
| NeoForge | Minecraft 1.21.1 / NeoForge 21.1.172 | Checked reference output is required and exercised; missing or mismatched expectation prevents readiness. | Qualify output in independent, confined reference installs before reaching the menu with NeoForge active through feature 006. |
| Legacy Forge | Minecraft 1.12.2 / Forge 14.23.5.2859 | The spec 0 archive and empty processor list resolve; test original metadata as a separate 14.23.5.2847 fixture. | Reach the menu using Mojang Java 8 and Forge. |
| Legacy Forge | Minecraft 1.7.10 / Forge 10.13.4.1614 | Legacy inheritance, embedded universal JAR and dependency checksums resolve; build a legacy launch command. | Reach the menu using Mojang Java 8 and Forge. |

[Version, profile and release evidence](research.md#r1-mojang-game-metadata-libraries-and-assets)

## Recovery and platform checks

| Check | Expected outcome |
| --- | --- |
| Platform fixtures and physical smoke tests | Resolve x64 and ARM64 platform rules for each OS and exercise native packages and executable paths on available hosts, including Apple Silicon. Verify Windows architecture detection on native and emulated launchers. Record any unavailable hardware, missing upstream artifacts, and the explicitly selected compatibility mode if used. |
| Interruption and resume | Cut a mock download after at least one verified file. Restart with the same data root. Valid partials continue from the expected offset, verified files transfer zero bytes, and final bytes match. Exercise changed validators, ignored ranges, invalid `Content-Range`, `416`, timeout, and cancellation during download, backoff and a processor. |
| Corruption and repair | Corrupt a file, remove another, and place a sentinel save. Repair restores expected hashes and a ready state. Verified bytes and the sentinel survive. Repeat with a corrupt shared dependency and verify both instances after replacement. |
| Unsafe inputs and failed processing | Reject bad digests, invalid archive paths, unsafe runtime links, conflicting libraries, malformed processor arguments, denied redirects and writes outside the staging tree. Verify that no failed candidate becomes ready. |
| Native processor confinement | On every packaged backend proposed for enablement, run a benign probe through the actual runner. Confirm it can write inside the stage, cannot change an out-of-stage sentinel directly or through a link, and leaves no descendant after cancellation. If the backend cannot start, confirm Java never starts and readiness stays unchanged. Record the actual package, OS, architecture and result. |
| Offline launch handoff | Restart after preparation with provider requests disabled. Reconstruct the same verified handoff from the local inventory with zero provider requests. Actual offline game launch with valid cached authorization is covered by T041. |
| Disk and access failures | Inject disk-full and write-denied errors independently. Verified files remain available and the UI shows distinct French recovery actions. |
| Shared storage and root move | Prepare two compatible instances. Verify one physical copy per identical shared artifact, then exercise parallel requests and settings relocation during installation. After an allowed move, resume or repair in the new root. |
| UI and native WebViews | Open Modpacks in an isolated profile, prepare a verified pack release and check progress, cancel, retry, and repair in French. Verify the separate game-ready state and that ordinary pack installation remains feature 005's responsibility. |

For Linux processor qualification, the Debian bundle recommends Bubblewrap. The AppImage uses Bubblewrap installed by the host distribution. Run the confinement probe with the packaged application on a host that permits unprivileged user namespaces, then repeat without usable Bubblewrap. [Linux processor policy](research.md#r9-os-enforced-processor-confinement)

## Manual validation record

The debug harness accepts an isolated data root, a pinned Minecraft version and an optional exact loader pair. It prepares and verifies the local handoff without launching the game.

```bash
cargo run -p launcher-core --example install_validation -- /tmp/raffale-game-validation 1.21.1
cargo run -p launcher-core --example install_validation -- /tmp/raffale-fabric-validation 1.21.1 fabric 0.20.1
```

Use a fresh root for each clean-install case. The example pin comes from the [compatibility matrix](#compatibility-matrix). Reopen an existing profile without provider requests and construct the launch command with inert placeholders:

```bash
cargo run -p launcher-core --example install_validation -- --verify-only /tmp/raffale-fabric-validation
```

To exercise repair in a disposable copy, alter a managed file and rerun the same service against the saved target:

```bash
cargo run -p launcher-core --example install_validation -- --repair-only /tmp/raffale-fabric-validation
```

For a NeoForge release that needs an expected-output inventory, use two fresh roots on the qualified host. The development harness prints candidate evidence, verifies its inputs and leaves game activation untouched.

```bash
first=$(mktemp -d)
second=$(mktemp -d)
cargo run -p launcher-core --example install_validation -- --reference-only "$first" 1.21.1 neoforge 21.1.172 > "$first/reference.json"
cargo run -p launcher-core --example install_validation -- --reference-only "$second" 1.21.1 neoforge 21.1.172 > "$second/reference.json"
cmp "$first/reference.json" "$second/reference.json"
```

Review the exact input identities and the output comparison under [R4](research.md#r4-modern-forge-and-neoforge) before embedding candidate evidence.

Start the desktop app using `cargo tauri dev`. Use an isolated test catalog or the implementation's development validation harness for pinned inputs. The harness uses the same core installer and launch handoff. T040 records installation, platform and confinement outcomes. For T041, use feature 006's entitled launch path for all seven game-menu cases. Also start an already-installed instance with providers unreachable and a valid cached session. Keep any case pending if the feature 006 path, account, required platform, qualified backend, or approved live Forge access path is unavailable.

Record the launcher revision, exact Minecraft and loader versions, OS and execution architecture, runtime, compatibility mode, fixture or live provider, and the observed result for each case. Keep real account material outside logs, fixtures, and any saved launch command. Manual success requires seeing the game menu.
