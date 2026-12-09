# Game launch fixtures

Feature 006 tests use recorded metadata, signed synthetic releases, a loopback account provider and a controlled Rust child. Real provider downloads and entitled game execution belong to [native qualification](../../../../../specs/006-game-launch/quickstart.md#native-qualification).

## Pinned inputs

Use `launch::recorded_metadata(filename)` to load the original JSON bytes from the [feature 004 inventory](../install/README.md). That inventory records the upstream URLs and hashes. The expected launch coverage follows the [feature 004 compatibility matrix](../../../../../specs/004-game-and-loader-install/quickstart.md#compatibility-matrix).

| Minecraft | Loader | Metadata files under `../install/` | Expected launch coverage |
| --- | --- | --- | --- |
| 26.3 | Vanilla | `minecraft-26.3.json` | Modern JVM and game vectors, conditional Quick Play, Mojang runtime |
| 1.21.1 | Fabric 0.20.1 | `minecraft-1.21.1.json`, `fabric-profile.json` | Inherited arguments, loader main class and classpath |
| 1.20.1 | Quilt 0.28.1 | `minecraft-1.20.1.json`, `quilt-profile.json` | Inherited arguments, Quick Play and host-only addressing |
| 1.21.1 | Forge 52.1.20 | `minecraft-1.21.1.json`, `forge-modern-version.json`, `forge-modern-install_profile.json` | Merged loader arguments and verified processor outputs |
| 1.21.1 | NeoForge 21.1.172 | `minecraft-1.21.1.json`, `neoforge-version.json`, `neoforge-install_profile.json` | Merged loader arguments and reference-qualified processor outputs |
| 1.12.2 | Forge 14.23.5.2859 | `minecraft-1.12.2.json`, `forge-1.12.2-version.json`, `forge-1.12.2-install_profile.json` | Legacy game arguments, Java 8, `--server` and optional `--port` |
| 1.7.10 | Forge 10.13.4.1614 | `minecraft-1.7.10.json`, `forge-1.7.10-install_profile.json` | Original installer profile, legacy argument ordering and native paths |

Forge 14.23.5.2847 is a supplemental original-profile fixture for Minecraft 1.12.2. Use `forge-1.12.2-classic-install_profile.json` to cover that form. For the stable Quick Play boundary, use the documented argument contract and a synthetic stable 1.20 vector alongside the recorded 1.20.1 and legacy vectors. Include platform rules, logging paths, memory precedence and unknown placeholder rejection in argument tests. Keep snapshots credential-free. [Feature 004 inventory](../install/README.md) · [Game launch argument policy](../../../../../specs/006-game-launch/research.md#r3-arguments-identity-and-server-addressing)

## Shared builders

Include `#[path = "support/launch.rs"] mod launch;` in a core integration test.

- `installed_workflow().await` waits for release `1` of `fixture-pack` to finish installing. It uses the original signed publication and synthetic game files from the feature 005 workflow. Use `workflow.publish_v2().await` to advertise release `2`, or mount `Publication::Withdrawn.signed()` with `publication` to exercise withdrawal. [Feature 005 fixture inventory](../modpacks/README.md)
- `server_workflow().await` installs release `1` with `installed.invalid:42424`. `advertise_server_update(&workflow).await` offers release `2` with host-only `advertised.invalid` while release `1` remains installed. The port is an arbitrary fixture input. The reserved names are argument inputs for the controlled child. [Fixture builders](../../support/launch.rs) · [RFC 2606](https://www.rfc-editor.org/rfc/rfc2606.html#section-2)
- The server publications derive their manifests from the original feature 005 bytes by inserting `serverAddress` before `files`. They replace the corresponding SHA-256 in each catalog and verify against the dedicated fixture public key and signatures in the builder. If the underlying bytes change, regenerate both signatures with a disposable key and update the public key alongside them. [Fixture builders](../../support/launch.rs)
- `account_fixture().await` prepares a registered active profile with the feature 002 in-memory vault, a synthetic refresh credential and a loopback provider. Call `warm().await` to complete silent renewal and populate the game session. `AccountFixture::with_lifetime(seconds)` lets expiry tests supply their own game token lifetime. The fixture exposes the provider and vault for denial and failure injection. Its baseline Xbox claims include a user hash. Tests needing a verified XUID can inject a separate synthetic claim after the account implementation supports it. [Feature 002 account fixture](../../support/accounts.rs) · [Claim evidence](../../../../../specs/006-game-launch/validation.md#profile-claim-evidence)

The installed workflow and recorded metadata helpers serve different test entry points. The former exercises signed pack installation and selection with synthetic downloadable bytes. The latter supplies exact profile inputs for the launch argument matrix.

## Controlled child

Include `#[path = "support/launch_child.rs"] mod launch_child;`. Pass an existing disposable instance directory to `command(instance_dir, scenario)`. The returned `std::process::Command` uses the current test executable, an exact ignored-test selector, and a per-command scenario variable. It runs with null stdin and piped stdout and stderr. All selected scenarios flush `READY_LINE` to stdout. [Child implementation](../../support/launch_child.rs)

| Scenario | Expected fixture behavior |
| --- | --- |
| `Success` | Writes stderr and exits successfully. |
| `NonZero` | Writes stderr and exits with `ABNORMAL_EXIT`. |
| `CrashReport` | Creates or overwrites `REPORT_PATH` under the instance and exits with `ABNORMAL_EXIT`. The file contains the synthetic Minecraft credential canary. |
| `Hold` | Remains alive until `release(instance_dir)` or the fixture timeout. Use a fresh instance directory for each test. A parent can terminate and reap the held child to test platform exit handling. |
| `SplitOutput` | Writes the credential canary in separate flushed writes to both streams, followed by an ANSI escape sequence and invalid UTF-8. Pipe readers can observe coalesced writes. Use direct byte-chunk tests for deterministic split boundaries. |
| `Flood` | Writes an oversized line and enough short lines to exceed a session's diagnostic tail budget on both streams. Both streams end with identifiable tail markers. |

To exercise a real spawn error, try a missing executable or working directory. Crash-attribution tests can seed existing, linked or ambiguous reports in the disposable directory before selecting the scenario. [Diagnostics acceptance scenarios](../../../../../specs/006-game-launch/quickstart.md#automated-gate) · [Diagnostic budgets](../../../../../specs/006-game-launch/research.md#r5-output-reports-and-privacy)
