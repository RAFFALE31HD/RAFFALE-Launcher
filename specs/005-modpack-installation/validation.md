# Modpack Installation Validation

## Automated checks

The test environment was Arch Linux x86-64 on the `05-modpack-installation` working tree, based on `5275e14`. The platform matrix for CI is defined in [.github/workflows/ci.yml](../../.github/workflows/ci.yml).

| Check | Local result |
| --- | --- |
| Cargo format and whitespace | Passed |
| Workspace Clippy, all targets, warnings denied | Passed with Rust 1.100.0 |
| Workspace nextest | 303 passed, 2 skipped with Rust 1.100.0 |
| Generated IPC bindings | Passed. TypeScript file hashes were identical before and after the Rust gate. |
| UI typecheck and lint | Passed |
| UI tests | 68 passed in 17 files |
| UI production build | Passed |

The Rust scenarios use the [signed fixture releases](../../crates/launcher-core/tests/fixtures/modpacks/README.md), temporary roots and mock loopback origins. The fixture download routes preserve logical origin validation. The suite requires no production catalog, game payload, account or signing key. The generated IPC comparison takes a baseline of the current working-tree bindings, including new files, then verifies that regeneration changes none of those files.

## Requirement coverage

| Requirements | Evidence |
| --- | --- |
| FR-001, FR-002 | Clean v1 install through the core service. Exact publisher selection, verified game preparation before pack changes, client-side selection, declared ZIP members and separate game readiness. |
| FR-003 | Digest and signed-size checks, both supported digest forms, mirror and redirect rules, resumable transfer, poisoned cache checks, declared ZIP member verification, portable collision checks and path confinement. |
| FR-004, FR-005 | Signed v1 to v2 update with two direct transfers, one separate ZIP transfer, removal of the obsolete managed mod and reuse of intact content. The catalog updates its local state without a new publication. |
| FR-006, FR-007 | World, screenshot, options and custom files survive the update. Unmanaged collisions preserve the occupied file. Edited and dropped configs remain intact unless a current confirmation authorizes the signed forced change. |
| FR-008 | Applied choices persist across a fresh service and v2. An occupied adjacent suffix is preserved. Disabled JARs and edited inactive configs return without another payload request. |
| FR-009 | IPC and UI exercise explicit confirmation, withdrawn instances and scoped folder selectors. Core checks retention of active and inactive player data, interrupted cleanup, other instances and shared files, and stale confirmations after reinstall. |
| FR-010, FR-011 | Pending and incomplete recovery, ready game generation checks, stale baseline rejection, signed withdrawal, cache-backed repair, idempotent cleanup, progress ordering and localized failures. The inventory controls the installed projection. |

Pack validation covers signed withdrawal before any live write during an active install or update, during the same active update between live writes, and on restart from a journal after a live write. The prior complete release remains intact if untouched. If a file was already changed, the instance stays incomplete and later writes are blocked.

## Desktop checks

| Platform | Result |
| --- | --- |
| Linux | Native desktop acceptance pending. Automated shell and core tests used loopback fixtures in isolated roots. |
| Windows | Pending native package and renderer checks. |
| macOS | Pending native package and renderer checks. |

The native runs require a signed test publication accessible to the desktop build and an isolated profile. No packaged application was used against a hosted fixture during this run.

## Maintainer hosted-pack follow-up

On December 5, 2026, the maintainer reported that the feature 005 CI packages on Windows and Ubuntu 22.04 Desktop (Debian and AppImage) installed and removed the hosted `test-fabric-263` release `1.0.0`, with the game shown as prepared. In a subsequent repair test, the maintainer deleted one managed mod and reported that repair downloaded only that mod. The platform and package used for that repair, exact CI revision, and complete desktop acceptance remain to be recorded.

The maintainer also reported that a test file in `mods/custom` remained unchanged after modpack repair on Windows and Ubuntu. Preservation across a modpack update remains to be verified separately.
