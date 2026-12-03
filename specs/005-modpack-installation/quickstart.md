# Quickstart: Validate Modpack Installation and Updates

[Spec](spec.md) · [Installation contract](contracts/installation.md) · [IPC contract](contracts/ipc.md)

Run this guide after the feature is implemented. Use the [desktop prerequisites](../001-app-foundation/quickstart.md), [feature 003 signed fixture setup](../003-catalog-manifests/quickstart.md) and [qualified game targets](../004-game-and-loader-install/quickstart.md#compatibility-matrix). Use an isolated app profile and data root. CI uses synthetic payloads and mock HTTP origins only. Use an eligible Fabric pair for the first packaged check on hosts with limited processor support.

## Automated gate

From the repository root after installing the locked frontend dependencies:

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

## Acceptance fixtures

| Fixture | Exercise | Expected outcome |
| --- | --- | --- |
| Clean install | Publish v1 with direct files, declared ZIP overrides, enabled and disabled options and a server-only member. Select Install on a clean profile. | Game readiness alone leaves the pack absent. After full verification the exact release is complete. Only selected, client-applicable contents appear in the active tree. |
| Differential v2 | Start with v1, prepare an empty reusable store for the new contents, then publish v2 with one added mod, one dropped mod, one modified mod and one unchanged control file. Add a world, screenshot, options change and custom file before updating. | Update available appears after refresh. The direct-file request log shows exactly two payload transfers. The obsolete managed mod is absent and all four player artifacts are unchanged. |
| Preserved and forced configs | Edit existing configs. Publish a release that changes one without force, drops another and declares a forced replacement for a third. Decline, then accept on a new attempt. Edit the third again while a proposal is open. | Decline leaves the prior instance intact. A stale proposal cannot replace the newly edited copy. After valid approval only the explicitly forced config is replaced. |
| Optional files and cache | Disable and enable a JAR, shaders and a player-edited optional config. Restart between actions. Include an occupied adjacent suffix, and test reuse across two pack instances. | Disabled contents are inactive and the choice survives restart. The occupied file is preserved. Re-enable uses zero payload transfers with a verified local copy. The player's edited config is restored. |
| Manifest and transfer safety | Exercise stale revisions, a withdrawal, malformed hash data, invalid redirects or mirrors, poisoned cache, unsafe paths and mismatched or oversized ZIP entries. | Unsafe work cannot change a complete instance or activate an invalid one. Updated paths remain confined and safe recoveries stay available. |
| Crash and recovery | Inject cancellation, an interrupted stream, a disk-full or write-denied error, or a process stop before mutation, during game preparation, during pack apply and after publication. Attempt simultaneous game and pack mutations and settings relocation. | Preserve the prior complete state while untouched. After mutation show incomplete until repair succeeds. Reuse intact bytes, reject stale work and reconcile a committed record with uncleaned journal. |
| Removal | Place player files in a test instance and add a second instance with shared dependencies. Cancel deletion, confirm it, then exercise a forced interruption during cleanup. | Cancel preserves all files. Confirm moves personal content to a unique retained location. Retry leaves those files and the second instance intact. |

## Desktop checks

Start development validation with `cargo tauri dev` from the repository root, or use a package that trusts the test publication. Open Modpacks and complete install, update, optional-file toggle, folder opening and confirmed removal. Verify progress, cancellation, clear separation of pack completion from game readiness and actionable French recovery. Reopen the launcher using the same profile after an interruption. Repeat on the available target desktop platforms and record the build revision, package type, fixture release and outcomes. Game menu and entitled offline launch validation belong to feature 006.
