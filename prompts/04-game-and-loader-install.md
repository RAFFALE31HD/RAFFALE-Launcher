# 04 — Installing Minecraft, Java and mod loaders

## /speckit-specify

The launcher installs everything needed to play, without the player installing Java or a mod loader themselves.

Requirements:
- For a given Minecraft version: download the client, the libraries, the OS- and architecture-specific native libraries (x64, ARM64 including Apple Silicon), and the assets.
- Automatically install the Mojang-provided Java version matching that game version, isolated from the system Java.
- Install the loader required by the modpack: Fabric, Quilt, Forge or NeoForge, in the specified version.
- Shared files (libraries, assets, Java runtimes) are shared between instances to save disk space.
- Detailed visible progress (step, files, MB/s); cancellation possible.
- An interrupted installation resumes without re-downloading everything.
- A "Repair instance" check revalidates every file by hash.

Acceptance criteria:
- Successful installation and launch (in CI, up to building the command line; manually, up to the game menu) for: latest vanilla, Fabric, Quilt, Forge and NeoForge on a recent version, and Forge on 1.12.2 and 1.7.10 (legacy formats).
- Cut the network midway then restart: only missing files are downloaded.
- A manually corrupted file is detected and replaced by "Repair".

## /speckit-plan

- Mojang sources (verify current URLs at plan time): `piston-meta.mojang.com/mc/game/version_manifest_v2.json`, version JSON, `resources.download.minecraft.net` for assets, Java runtime manifest (`launchermeta.mojang.com/v1/products/java-runtime/.../all.json`) — components `java-runtime-*`, `jre-legacy`.
- Library rules: evaluate `rules` (OS, arch, features), `natives` (legacy formats) and classifiers; extract natives honoring `extract.exclude`.
- Fabric: meta `meta.fabricmc.net/v2/versions/loader/<mc>/<loader>/profile/json`. Quilt: the `meta.quiltmc.org` equivalent. Merge the profile through `inheritsFrom`.
- Forge / NeoForge (modern): download the installer, read `install_profile.json` and `version.json`, run the *processors* with the runtime's Java, honoring `data`, `sides` (client) and output verification (`outputs`). Never run the installer in GUI mode. Legacy Forge (≤ 1.12.2): handle the `versionInfo` / `install` formats separately. Document the sources consulted for these formats (Prism Launcher or HMCL code, Forge documentation) and their license; do not copy GPL code into a non-GPL project without an explicit decision.
- Generic downloader in the core: `reqwest` (rustls), bounded concurrency (`tokio::sync::Semaphore`), exponential retries, HTTP Range resume (RFC 9110 §14), `.part` write then `rename`, streaming hash (`sha1`, `sha2`), cancellation through `CancellationToken`.
- Shared storage: `libraries/` (Maven paths), `assets/{indexes,objects}`, `runtimes/<component>/<os-arch>/`, `versions/<id>/`.
- Architecture: detect `aarch64` on macOS/Windows/Linux; documented fallback when an ARM runtime is missing (e.g. old versions).
- Tests: recorded real JSON fixtures (under `tests/fixtures/`), mock server; per-OS rule resolution tests without network.
