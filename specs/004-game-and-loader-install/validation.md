# Feature 004 Validation

Observed on December 1, 2026 with the implementation working tree based on `d56b5af`. Live installation ran on Arch Linux x86_64 with kernel `7.3.6-zen1-2-zen`, Bubblewrap `0.13.1`, native architecture selection and fresh launcher data roots. These host values come from `/etc/os-release`, `uname -srm` and `bwrap --version`.

## Automated validation

- Rust formatting, workspace Clippy with warnings denied and 224 Nextest workspace tests passed. Nextest ran with local fixtures and preserved the generated IPC bindings byte for byte.
- Frontend type checking, linting, 64 Vitest tests and the production build passed.
- Local fixtures covered provider scope and redirect rejection, integrity and shared-path conflicts, range restart with a persisted strong validator, archive path rejection, game readiness after local reopen, and repair of a corrupt client while preserving a sentinel save. The catalog continues to verify the exact selected release. Feature 005 owns modpack payloads. Feature 006 owns authenticated game execution.
- A full seven-case installation matrix in fixture-only CI remains pending. Resolver fixture coverage and the live installation matrix below are recorded independently.

## Live Linux x64 installation

Each row reached readiness with official provider downloads and the launcher-managed Mojang runtime. A separate invocation verified the local hashes and constructed the launch command using inert credentials without a provider request. File counts come from the completed acquisition snapshots and recipe inventories. Java versions come from the installed runtimes' `release` files. Provider pins and digest sources are listed in [the fixture inventory](../../crates/launcher-core/tests/fixtures/install/README.md) and [the research](research.md).

| Case | Minecraft | Loader | Managed Java | Files verified | Local launch command | Entitled game menu |
| --- | --- | --- | --- | ---: | --- | --- |
| Vanilla | 26.3 | — | 25.0.5.1 | 5,368 | Pass | Pending feature 006 |
| Fabric | 1.21.1 | 0.20.1 | 21.0.13.1 | 4,096 | Pass | Pending feature 006 |
| Quilt | 1.20.1 | 0.28.1 | 17.0.21.1 | 3,779 | Pass | Pending feature 006 |
| Forge | 1.21.1 | 52.1.20 | 21.0.13.1 | 4,143 | Pass | Pending feature 006 |
| NeoForge | 1.21.1 | 21.1.172 | 21.0.13.1 | 4,148 | Pass | Pending feature 006 |
| Forge, spec 0 | 1.12.2 | 14.23.5.2859 | 1.8.0_202 | 1,650 | Pass | Pending feature 006 |
| Forge, original profile | 1.7.10 | 10.13.4.1614 | 1.8.0_202 | 1,025 | Pass | Pending feature 006 |

Feature 006 compared launch arguments for the installed compatibility cases using synthetic credentials. The entitled menu outcomes above remain pending until native tests run. [Feature 006 validation](../006-game-launch/validation.md#native-qualification)

## NeoForge reference qualification

The process in [the quickstart](quickstart.md#manual-validation-record) produced identical JSON in two independent, fresh data roots with separate Bubblewrap stages. The Minecraft and NeoForge pins, installer and every processor input digest, managed Java runtime path with its manifest digest, and the seven output SHA-256 values are recorded in [the embedded inventory](../../crates/launcher-core/src/install/loaders/neoforge-output-inventory.json). Both candidate JSON files had SHA-256 `62753fec515692f1659069b3a880e67231e7247e95610e06a026b13e18ee69d7`. Neither reference-only run wrote an activation record. A third run used the normal installation path, matched the embedded reference and activated the ready record. The exact installer SHA-256 was `3fd19389ffc21d528ce5411a7e650d09201c9d7c911578362a17fa94559eb894`.

## Platform and release checks

### Maintainer desktop smoke tests reported December 2, 2026

| Platform | Observed result |
| --- | --- |
| Windows 11 | The Modpacks section displayed “Aucun modpack public n’est disponible.” The launcher showed no error. |
| Ubuntu 22.04 Desktop | Both the `.deb` and the AppImage ran successfully. The Modpacks section showed the same empty state, and the launcher showed no error. |
| macOS | Desktop testing is pending. The maintainer plans to test with a contact after the first public release. |

The empty catalog covered launcher startup and the Modpacks empty state.

### Maintainer installation follow-up

| Scenario | Windows 11 | Ubuntu 22.04 Desktop |
| --- | --- | --- |
| Fabric preparation | Reached “Jeu préparé” and offered “Réparer l’installation”. | Same result. |
| NeoForge preparation | Downloads progressed and the launcher returned `install_processor_isolation_unavailable`. The Windows processor backend is unqualified. | Downloads progressed and the launcher returned the same code. The installed `/usr/bin/bwrap` help did not list the required `--disable-userns` option. |

The maintainer reinstalled the launcher and confirmed that continuing and resuming installation work. After preparation, the launcher showed “Jeu préparé”, “Non installé” and a repair button. The catalog now labels the separate pack state “Modpack non installé”. A ready game offers “Vérifier les fichiers du jeu”. The repair service verifies those files and restores missing or corrupt files. The complete modpack installation belongs to feature 005.

Resume and repair dispatch on Tauri's async runtime. A Tauri IPC regression test exercises both commands with disposable stored records and checks terminal success. CI builds record the revision at startup. Packaged repair with a deliberately corrupted file still needs a recorded result. The positive Ubuntu confinement case also needs a compatible Bubblewrap installation. Keep T040 open for these checks and record the build revision and which Linux package is used for each result.

### Maintainer public-pack follow-up, December 5, 2026

The maintainer reported that the feature 005 CI packages on Windows and Ubuntu 22.04 Desktop (both Debian and AppImage) displayed the published Fabric test pack as installed and the game as prepared. Modpack removal was also reported successful. The report does not identify the CI revision or independently establish processor isolation, interrupted-download recovery, or repair of corrupted files. Those checks remain open.

### Qualification status

| Check | Observed status |
| --- | --- |
| Linux native Bubblewrap write boundary | Pass with the Arch host's `/usr/bin/bwrap`. The probe allowed a write inside the owned stage and denied both direct and symlink-mediated writes to an outside sentinel. Modern Forge and NeoForge completed through this runner. A separate native test confirmed a cancelled runner left no child able to write to the stage. |
| Linux package creation | Tauri built the x64 Debian and AppImage bundles. The Debian control record declares `Recommends: bubblewrap`. The AppImage uses the host Bubblewrap installation. |
| Packaged Linux processor qualification | Pending desktop runs for both bundles with and without usable Bubblewrap, including package-level descendant cancellation and the no-processor path. |
| Windows and macOS processor qualification | Pending native backend implementation and qualification. Processor execution fails closed on both platforms. |
| ARM64 | Pending physical Windows, macOS and Linux validation. A mocked IPC test verified player confirmation after the core advertises a known-compatible x64 target. |
| Interruption and repair | Persisted-range restart and shared repair passed with local fixtures. A live repair of the Forge 1.7.10 profile restored the original digests of a corrupted client and a missing runtime file. The sentinel save digest stayed unchanged. Live network interruption remains pending. |
| Public automated Forge access | Pending confirmation with Forge as required by [R5](research.md#r5-legacy-forge-and-licensing). |
| Offline entitled game launch | Pending feature 006 and an already-installed instance with a valid cached session. |
