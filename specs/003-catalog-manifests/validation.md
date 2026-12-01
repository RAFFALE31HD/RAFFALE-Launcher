# Validation: Catalog and Modpack Manifests

**Branch**: `003-catalog-manifests`

## Automated Verification

| Check | Result |
| --- | --- |
| Rust formatting, workspace Clippy and locked workspace Nextest | Passed on Linux. Nextest ran 183 tests with no failures. |
| Frontend typecheck, lint, Vitest and production build | Passed. Vitest ran 57 tests with no failures. |
| Publication schemas and signed integrity fixtures | Passed in the Rust suite. This includes invalid paths and hashes, future schema handling, protected content, exact-byte catalog signatures, conditional cache refresh and manifest identity checks on cache hits. |
| Generated TypeScript IPC | Regeneration left all outputs byte-identical. The quickstart diff check passed against an isolated index seeded with the candidate bindings. |
| Package workflow | Reviewed the Windows, Ubuntu and macOS matrix and the optional public-key variable on the bundle step. See the hosted follow-up for the observed GitHub Actions results. |

## Native Linux Smoke Test

An isolated WebKitGTK session loaded the launcher with no compiled catalog key. Modpacks displayed the localized configuration error, while the launcher remained usable.

A second debug build embedded the fixture public key and received a signed catalog through an isolated loopback server. The WebView displayed Fabric, Forge and NeoForge, requested the verified PNG cover, and durably saved a disabled shader option through native IPC. After stopping the fixture server, a refresh retained the catalog and displayed the French cached-data notice.

The initial smoke test reproduced a launcher startup panic when the OS delivered a resume event ahead of application state registration. The shell now checks that the state exists before resuming account work. The repeated native checks above passed.

## Hosted Publication Follow-up, 2026-12-01

| Check | Observed result |
| --- | --- |
| HTTPS publication and catalog contents | **Passed.** TLS verification succeeded and the direct GET returned HTTP 200 with `application/json`. The body matches the empty-catalog shape in the [catalog schema](../../schemas/catalog.schema.json): schema version 1, revision 1, and an empty `packs` array. The observed SHA-256 was `a44b881896b39608d0cf9151c8f4ea8a5008645ac34caa08a59fd1c45b4306fd`. [Catalog](https://catalog.launcher.raffale.fr/catalog.json) |
| Detached signature retrieval | **Passed.** The direct HTTPS GET returned HTTP 200 and a Minisign document with an `ED` payload and key ID `5e3e04a31d52effd`. Cryptographic verification remains pending until the trusted catalog public key is available. [Detached signature](https://catalog.launcher.raffale.fr/catalog.json.minisig) |
| HTTP conditional revalidation | **Passed.** A GET using the current ETag (`"783d249caeef70562c7f5d48a0b8e234"`) returned HTTP 304 with an empty body and the same ETag. A GET using a nonmatching ETag returned HTTP 200 with byte-identical catalog content. [Catalog](https://catalog.launcher.raffale.fr/catalog.json) |
| Configured CI artifact | **Pending for the current origin.** The observed `develop` run at `736c1539` passed automated checks and built bundles on Windows, Ubuntu and macOS. Its source allowlists the previous catalog hostname. A bundle built with the new hostname and the trusted catalog key is required. [CI run](https://github.com/RAFFALE31HD/RAFFALE-Launcher/actions/runs/46575788503) |
| Launcher discovery, refresh, revalidation and offline reuse against the hosted publication | **Pending.** Requires the configured bundle. The hosted catalog has no entries, so the hosted pack, manifest and cover checks also require a signed publication with at least one pack. |
| Windows and macOS desktop checks | **Pending.** No native desktop checks were run on these platforms. |

The supplied `raffale-launcher-linux-x64.zip` (SHA-256 `2ae6d0a2f51288e134b676b5a393efcd87d61238647691070d62953dfc3b4fee`) contains a Debian package and an AppImage. Static inspection found `https://catalog.raffale.fr/catalog.json` in both launcher executables. Neither binary contained the new hostname or a recognizable Minisign public key matching the hosted signature's key ID. Both packages remain unsuitable for the hosted launcher checks.

The targeted Rust rerun against the hostname changes in the working tree passed five tests and failed `verifies_exact_bytes_and_rejects_wrong_or_legacy_signatures` with `CatalogSignatureInvalid`. The local catalog fixture bytes changed while their detached signatures remained unchanged. The fixture test and its signatures are independent of the hosted signature check.

T045 remains open for the pending checks above.
