# Validation: Catalog and Modpack Manifests

**Branch**: `003-catalog-manifests`

## Automated Verification

| Check | Result |
| --- | --- |
| Rust formatting, workspace Clippy and locked workspace Nextest | Passed on Linux. Nextest ran 183 tests with no failures. |
| Frontend typecheck, lint, Vitest and production build | Passed. Vitest ran 57 tests with no failures. |
| Publication schemas and signed integrity fixtures | Passed in the Rust suite. This includes invalid paths and hashes, future schema handling, protected content, exact-byte catalog signatures, conditional cache refresh and manifest identity checks on cache hits. |
| Generated TypeScript IPC | Regeneration left all outputs byte-identical. The quickstart diff check passed against an isolated index seeded with the candidate bindings. |
| Package workflow | Reviewed the Windows, Ubuntu and macOS matrix and the optional public-key variable on the bundle step. The remote run for this branch remains pending. |

## Native Linux Smoke Test

An isolated WebKitGTK session loaded the launcher with no compiled catalog key. Modpacks displayed the localized configuration error, while the launcher remained usable.

A second debug build embedded the fixture public key and received a signed catalog through an isolated loopback server. The WebView displayed Fabric, Forge and NeoForge, requested the verified PNG cover, and durably saved a disabled shader option through native IPC. After stopping the fixture server, a refresh retained the catalog and displayed the French cached-data notice.

The initial smoke test reproduced a launcher startup panic when the OS delivered a resume event ahead of application state registration. The shell now checks that the state exists before resuming account work. The repeated native checks above passed.

## Remaining Release Verification

T045 remains open for the staged HTTPS publication and its catalog public key, an artifact from the configured CI bundle job, and the outstanding Windows and macOS desktop checks. Verify hosted discovery, conditional revalidation and cached browsing with that artifact, and append the results here.
