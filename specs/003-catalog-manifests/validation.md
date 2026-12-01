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
| Detached signature retrieval | **Passed.** The direct HTTPS GET returned HTTP 200 and a Minisign document with an `ED` payload and key ID `5e3e04a31d52effd`. See the configured Linux bundle results below for cryptographic verification. [Detached signature](https://catalog.launcher.raffale.fr/catalog.json.minisig) |
| HTTP conditional revalidation | **Passed.** A GET using the current ETag (`"783d249caeef70562c7f5d48a0b8e234"`) returned HTTP 304 with an empty body and the same ETag. A GET using a nonmatching ETag returned HTTP 200 with byte-identical catalog content. [Catalog](https://catalog.launcher.raffale.fr/catalog.json) |
| Previous CI run | The observed `develop` run at `736c1539` passed automated checks and built bundles on Windows, Ubuntu and macOS. Its source allowlists the previous catalog hostname. [CI run](https://github.com/RAFFALE31HD/RAFFALE-Launcher/actions/runs/46575788503) |
| Windows and macOS desktop checks | **Pending.** No native desktop checks were run on these platforms. |

The supplied `raffale-launcher-linux-x64.zip` (SHA-256 `2ae6d0a2f51288e134b676b5a393efcd87d61238647691070d62953dfc3b4fee`) contains a Debian package and an AppImage. Static inspection found `https://catalog.raffale.fr/catalog.json` in both launcher executables. Neither binary contained the new hostname or a recognizable Minisign public key matching the hosted signature's key ID. Both packages remain unsuitable for the hosted launcher checks.

The hostname migration changed the signed fixture bytes and invalidated their detached signatures. After rotating the fixture-only public keys and signing the updated bytes, all 183 Rust tests passed locally, including the catalog browsing tests and the wrong-key and legacy signature rejection checks.

### Configured Linux bundle

The replacement `raffale-launcher-linux-x64.zip` has SHA-256 `848103b44f8308e7c6058d3fc71fe7f30a298ed36dacd365320b701c1740bece`. The Debian package and AppImage both embed the current catalog URL and the same Minisign public key matching the hosted signature. Minisign verified the freshly downloaded catalog and detached signature using that embedded key.

| Check | Observed result |
| --- | --- |
| Hosted discovery in the launcher | **Passed.** The launcher extracted from the Debian package ran on WebKitGTK 2.54.3 in an isolated Linux profile. Opening Modpacks fetched and stored the signed publication. The cache recorded the current source URL and ETag, and its body and signature matched the direct HTTPS downloads byte for byte. Modpacks displayed “Aucun modpack public n’est disponible.” |
| Online restart and manual refresh | **Passed.** On reopening Modpacks and after selecting “Actualiser,” the launcher displayed the empty catalog without a cache warning. The cache file retained its inode, size, and modification time. A direct conditional GET with the cached ETag returned HTTP 304. |
| Offline restart | **Passed.** Restarting the same launcher with the same profile in a separate network namespace without a route reused the verified publication. Modpacks displayed the cached catalog notice and `catalog_unreachable` while keeping the empty catalog visible. The durable cache was unchanged. |
| Hosted content and revision rollout | **Pending.** The staged publication remains an empty revision 1. Pack cards, manifest and cover downloads, optional choices, and a hosted revision change still require suitable signed releases. |

The desktop checks used the extracted Debian executable. AppImage verification covered the embedded URL and key. T045 remains open for hosted content and native Windows and macOS checks.
