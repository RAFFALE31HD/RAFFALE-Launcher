# Quickstart: Validate Game Launch

[Specification](spec.md) · [Plan](plan.md) · [Launch contract](contracts/launch.md)

Run the automated checks after implementation. Build from locked dependencies and use the existing [desktop prerequisites](../001-app-foundation/quickstart.md). Use disposable profiles for desktop trials, a signed test publication, a dedicated entitled test account, and a test server that the maintainer controls. Prepare releases as described in [feature 005](../005-modpack-installation/quickstart.md).

## Automated gate

From the repository root:

```bash
pnpm -C ui build
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
git diff --exit-code -- ui/src/ipc/generated
pnpm -C ui typecheck
pnpm -C ui lint
pnpm -C ui test
```

Run the existing CI matrix for Windows, Linux and macOS. Use the recorded [feature 004 fixtures](../../crates/launcher-core/tests/fixtures/install/README.md), synthetic account values, mock local HTTP services and a controlled child process. Commit only token-free snapshots. Exercise the generation and selection race tests without real credentials.

| Scenario | Expected result |
| --- | --- |
| Launch arguments | Snapshot every feature 004 compatibility case. Check managed executable, working directory, exact loader identity, main-class ordering, memory precedence, platform rule selection, and no unresolved native paths or tokens in snapshots. |
| Auto-join boundary | Stable pre-1.20 and 1.20 clients use their documented respective argument forms. Host-only and explicit-port cases work. No-server and local-play cases omit auto-join. An available update cannot replace the installed release's destination. |
| Account and readiness | Valid or renewed sessions launch. Missing files, incomplete packs, invalid memory, stale account selection, expiry, and known denial leave the game unspawned and expose recovery. A warm valid cached session starts locally during transport failure. A cold offline start or unqualified release policy needs reconnection. An accepted signed withdrawal during renewal starts zero children. |
| Launch and mutation admission | Simultaneous Play requests create one child for the instance. Update, repair, option changes, removal and root relocation cannot mutate the admitted instance or move its root. Exercise spawn failure, child exit, PID reuse, both sides of the restart uncertainty window, and recovery after a conclusively different boot. Change data roots with the same pack ID and generation and reject requests and events from the previous root. Exercise account or inventory changes during a launch-view read, session events before the Play response and during window reopen, and delayed replies after a newer session is adopted. |
| Diagnostics | Emit split credential canaries from both streams and in a simulated report while testing oversized and invalid output. Inspect retained data, IPC, console, report, copy and launcher logs for no exposed canary. Exceed the aggregate diagnostic budget across instances and verify explicit gaps and preservation of the latest session descriptors. An abnormal exit shows crash guidance. An older, linked or ambiguous report remains unavailable. |

## Native qualification

1. Start the launcher with `cargo tauri dev` from the repository root or use a desktop package configured for the signed test publication. Use the available targets in the [feature 004 compatibility matrix](../004-game-and-loader-install/quickstart.md#compatibility-matrix). For the vanilla qualification case, run the same launch pipeline against a verified prepared vanilla target through the feature's controlled validation entry point.
2. Sign in with an entitled account. Install the test release, play it and observe its natural entry point. For a release with a test server, confirm actual automatic arrival. Repeat with a distinct advertised update to prove the installed release's server is still used. Test the global memory and instance override cases.
3. Repeat with keep-visible, minimize and close-window preferences. Reopen the launcher while the game is running. Confirm it shows the existing session, rejects a duplicate launch, and restores the window after exit where applicable.
4. Run the controlled abnormal-exit case with and without an associated report. Verify French guidance, live and copied sanitized logs, and scoped report display. A normal exit does not show a crash message.
5. Qualify the authenticated network-disconnected path only after recording the approval evidence in [R2](research.md#r2-account-credentials-offline-policy-and-approval). Disconnect after establishing a usable cached game session and check local play with no auto-join. Reconnect to resolve expiry or a cold start.

Record launcher revision, package, OS, execution architecture, exact game and loader versions, compatibility mode, the expected action and observed outcome. Record unavailable hardware, suppressed cases and pending approval explicitly. Use fixture values in any shared command output. Keep native validation results and the CI results separate.
