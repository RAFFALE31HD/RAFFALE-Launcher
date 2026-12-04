# Pack CLI validation

## Local fixtures

The validation ran on Linux with the repository's stable toolchain. The test suite used local HTTP fixtures and in-memory publication targets. It did not use live publishing credentials.

| Scenario | Evidence |
| --- | --- |
| Public v1 and v2 | The CLI built, verified, compared and signed the two fixture releases. The core accepted the exact catalog bytes and detached signatures. Rebuilding identical input preserved the expected catalog bytes. [Build tests](../../crates/pack-cli/tests/build.rs) |
| Failure and signing paths | Verification failed on a dead mirror and a wrong digest with an English diagnostic. Signing tests exercised the external-file and environment paths, key mismatch, tamper rejection and secret canaries. [Verification tests](../../crates/pack-cli/tests/verify.rs) · [Signing tests](../../crates/pack-cli/tests/sign.rs) |
| Providers and import | The controlled Modrinth fixture emitted a validated manifest for all 20 entries and reused its locked selection. CurseForge fixtures covered pagination, permission, credential scoping and both advertised digest formats. The imported override was staged and verified through the CLI. [Build tests](../../crates/pack-cli/tests/build.rs) · [CurseForge tests](../../crates/pack-cli/tests/curseforge.rs) · [Import tests](../../crates/pack-cli/tests/mrpack.rs) |
| GitHub and S3 | Simulated publication covered immutable staging, update conflicts, conditional writes, bootstrap recovery, lost responses and fixture trust rejection. The coordinator requires readback of the exact public pair before reporting activation. [GitHub tests](../../crates/pack-cli/tests/publish_github.rs) · [S3 tests](../../crates/pack-cli/tests/publish_s3.rs) · [CLI guard tests](../../crates/pack-cli/tests/publish.rs) |

## Automated checks

| Check | Observed result |
| --- | --- |
| Rust formatting and workspace Clippy | Passed with warnings denied. |
| Workspace Rust tests | 310 passed and 3 skipped. The skipped entries were the two existing native Bubblewrap qualification tests and the CurseForge child-process helper invoked by its parent test. |
| CLI Clippy and Rust tests with the optional S3 SDK | Clippy passed with warnings denied. 87 tests passed and the child-process helper was skipped as a standalone test. |
| Release-profile CLI compilation check | Passed. |
| UI typecheck, lint and tests | Passed. 64 UI tests passed and the generated IPC bindings did not change. |
| CI workflow structure | Parsed successfully. The SDK job is separate from the launcher checks and bundle matrix. |

## Pending external validation

| Check | Prerequisite |
| --- | --- |
| Disposable hosted GitHub and S3 publication | A dedicated non-production repository or bucket and prefix, serving origin, test trust key and scoped publisher credentials. The simulated results above do not verify real origin deployment. |
| T037–T040 restricted publication | Feature 007 must supply the protected supplement, entitlement and authorized private storage contracts. The current CLI refuses restricted authoring. |
| T044 desktop install and update | Feature 005 is required to install the generated v1 and update to v2 in the launcher. |
| T045 desktop provider pack install | Feature 005 is required to install the emitted 20-mod fixture through the launcher. |

Use the [quickstart](quickstart.md) to reproduce these checks.

## Implementation bounds

- The `.mrpack` importer handles single-disk ZIP32 archives and rejects ZIP64 and split archives. [ZIP directory validation](../../crates/pack-cli/src/import.rs)
- GitHub publication requires an existing branch and caps the staged file bytes in one GraphQL commit at 64 MiB. Pages deployments remain explicit and activation waits for public readback. [GitHub adapter](../../crates/pack-cli/src/publish/github.rs)
- The workspace's declared Rust floor remains unchanged. The existing `sysinfo` dependency determines the higher effective floor for the resolved Linux graph. [Toolchain check](research.md#r7-dependencies-and-toolchains)
