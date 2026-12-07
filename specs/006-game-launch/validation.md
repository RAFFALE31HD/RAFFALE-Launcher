# Feature 006 Validation

## Profile claim evidence

The rows record the argument requests in the pinned metadata and its loader inheritance. The `--clientId ${clientid}` source is the project's configured Microsoft application ID. The feature 002 maintainer report records Mojang allowlisting for the submitted ID. The Xbox user ID requested by `--xuid ${auth_xuid}` needs a verified source in the approved account flow. The existing XSTS exchange uses `DisplayClaims.xui[].uhs` as a user hash. The launcher now retains a valid `xid` from the same XSTS user entry when returned by the existing Minecraft relying party. Live availability for the registered application remains pending. A fixture confirms that the identity reaches launch authorization and that the user hash never supplies a missing XUID. [Comparable XSTS response handling](https://github.com/millida/launcher/blob/main/src-tauri/src/engine/accounts/microsoft.rs) [Argument policy](research.md#r3-arguments-identity-and-server-addressing) · [Project client ID configuration](../../crates/launcher-core/src/accounts/endpoints.rs) · [Feature 002 approval report](../002-microsoft-account-auth/validation.md) · [Current XSTS exchange](../../crates/launcher-core/src/accounts/provider.rs) · [Microsoft Xbox token claims](https://learn.microsoft.com/en-us/gaming/gdk/docs/services/fundamentals/s2s-auth-calls/service-authentication/security-tokens/live-token-claims)

| Pinned profile | Claim requests and recorded source | Qualified omission | Native launch |
| --- | --- | --- | --- |
| Vanilla 26.3 | `clientid` from project registration. Live `auth_xuid` availability pending. [Base metadata](../../crates/launcher-core/tests/fixtures/install/minecraft-26.3.json) | Pending for both fields. | Pending. |
| Fabric 0.20.1 / Minecraft 1.21.1 | Both inherited. `clientid` from project registration. Live `auth_xuid` availability pending. [Base](../../crates/launcher-core/tests/fixtures/install/minecraft-1.21.1.json) · [Loader](../../crates/launcher-core/tests/fixtures/install/fabric-profile.json) | Pending for both fields. | Pending. |
| Quilt 0.28.1 / Minecraft 1.20.1 | Both inherited. `clientid` from project registration. Live `auth_xuid` availability pending. [Base](../../crates/launcher-core/tests/fixtures/install/minecraft-1.20.1.json) · [Loader](../../crates/launcher-core/tests/fixtures/install/quilt-profile.json) | Pending for both fields. | Pending. |
| Forge 52.1.20 / Minecraft 1.21.1 | Both inherited. `clientid` from project registration. Live `auth_xuid` availability pending. [Base](../../crates/launcher-core/tests/fixtures/install/minecraft-1.21.1.json) · [Loader](../../crates/launcher-core/tests/fixtures/install/forge-modern-version.json) | Pending for both fields. | Pending. |
| NeoForge 21.1.172 / Minecraft 1.21.1 | Both inherited. `clientid` from project registration. Live `auth_xuid` availability pending. [Base](../../crates/launcher-core/tests/fixtures/install/minecraft-1.21.1.json) · [Loader](../../crates/launcher-core/tests/fixtures/install/neoforge-version.json) | Pending for both fields. | Pending. |

The pinned legacy Minecraft 1.12.2 and 1.7.10 profiles and recorded Forge overlays have zero requests for either field. The synthetic feature 005 workflow supplies its own minimal game vectors. Its results establish fixture behavior only. Keep native qualification pending until each affected profile has a verified XUID source or qualified omission, and an observed entitled launch result. [Recorded legacy and modern inputs](../../crates/launcher-core/tests/fixtures/launch/README.md#pinned-inputs) · [Feature 005 fixture game](../../crates/launcher-core/tests/support/modpack_workflow.rs) · [Feature 004 native status](../004-game-and-loader-install/validation.md#live-linux-x64-installation)

## Cached-session release policy

Applicable approval evidence for authenticated cached-session play and native offline qualification remain pending. The release policy defaults to denying fallback under [R2](research.md#r2-account-credentials-offline-policy-and-approval). The allowlist report records online account approval. [Feature 002 validation](../002-microsoft-account-auth/validation.md)

## Automated gate

The local Linux x64 gate passed `cargo fmt --all --check`, strict workspace Clippy with Rust 1.100.0, and locked workspace Nextest. Nextest reported 459 passing tests and four skipped cases. UI type checks, lint, all 76 Vitest tests, and the production UI build passed. Hashes of the generated TypeScript IPC bindings matched before and after Nextest. The maintainer reported a green GitHub Actions matrix before the XUID correction below. After the correction, local strict Clippy, locked Nextest (460 passed, four skipped), UI type checks, lint, Vitest (77 passed), and the production UI build passed.

| Scenario | Observed on Linux x64 |
| --- | --- |
| Launch arguments | Token-free vectors match the recorded feature 004 pins, including the additional classic Forge profile. Tests exercise memory precedence, native directory confinement, platform rules and the stable Quick Play boundary. |
| Installed selection | The original signed release remains selected after an update is advertised or a refresh fails. Damaged and incomplete installs are blocked. The launch fixture receives the installed server address and explicit port. A signed withdrawal accepted during renewal prevents a child from starting. |
| Account authorization | Loopback fixtures exercise silent renewal, receipt-based expiry, account changes and known entitlement denial. The synthetic cached policy reached local play without server arguments. The default release policy rejected the disconnected launch before spawn. |
| Process admission | A controlled child holds the data-root lease. Another Play request for the same pack is rejected. An invalid executable releases admission and stale root selectors fail. Persisted-intent tests exercise same-boot blocking and conclusively different boot evidence. |
| Window lifecycle | Window preferences persisted through settings IPC. Reducer tests cover automatic visibility, overlapping launches and user reopen. Native window actions remain pending. |
| Diagnostics | A controlled process produced an abnormal exit, redacted console on both streams and a sanitized report. Fixture canaries were absent from the exported diagnostics and captured launcher logs. UI tests exercised inert report text, copied sanitized output, clipboard failure and obsolete session events. |

[Core launch tests](../../crates/launcher-core/tests/launch_process.rs) · [Argument snapshots](../../crates/launcher-core/tests/fixtures/launch/expected/) · [Desktop IPC tests](../../src-tauri/src/game_launch_ipc_tests.rs) · [Renderer diagnostics tests](../../ui/src/pages/Modpacks.launch-diagnostics.test.tsx)

## Native qualification

| Platform | Status |
| --- | --- |
| Ubuntu | The maintainer reported that the Microsoft account appears after sign-in and Play returns `auth_provider_unavailable`. Game menu validation remains pending. |
| Windows | The maintainer reported the same Play failure after successful Microsoft sign-in. Game menu validation remains pending. Confirmed children can be queried through a process handle. The implementation has no verified Windows boot discriminator for an interrupted spawn intent that lacks child identity. |
| macOS and ARM64 | Native checks pending. |

The December 7, 2026 reports do not identify the selected pack or loader version. The former generic error also covered a missing XUID during launch argument assembly. A missing or invalid XUID for a profile that requests it now yields `launch_xuid_unavailable`. Native tests after the correction remain pending. Modern profiles requiring `auth_xuid` need verified claim sourcing or an approved omission. The build keeps the offline fallback disabled until T037 records applicable approval and constitutional eligibility. The existing feature 004 Linux results remain installation and inert command checks. [Feature 004 validation](../004-game-and-loader-install/validation.md#live-linux-x64-installation) · [Native procedure](quickstart.md#native-qualification)
