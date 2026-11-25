# 10 — Modpack publishing tool (pack-cli)

Do this early (right after feature 03): writing manifests by hand with SHA-512 hashes is a guaranteed source of errors.

## /speckit-specify

A command-line tool lets the team create, update, verify and publish modpacks and the catalog.

Requirements:
- Create a modpack from a simple description (readable TOML file: Minecraft version, loader, list of mods by Modrinth id, CurseForge id or direct URL, local files, optional files, access groups).
- Automatically resolve, for each mod, the version compatible with the Minecraft version and loader, its URL, size and hashes.
- Import an existing .mrpack file.
- Verify a manifest: every link responds, sizes and hashes match, no forbidden destination, no unauthorized domain.
- Generate the final manifest, update the catalog and sign it.
- Automatically split public and restricted files: restricted ones go to private storage and the supplement, never into the public manifest.
- Show a readable diff between two pack versions before publishing.
- Internal tool: all CLI output, help text and errors are in English.

Acceptance criteria:
- From a TOML with 20 Modrinth mods, the tool produces a manifest that installs in the launcher.
- A dead URL or a wrong hash makes `verify` fail with a non-zero exit code and a precise message.
- The signing key is never written to an output file nor to the logs.

## /speckit-plan

- Binary `crates/pack-cli`, `clap` (latest version, derive API), reuses the core's types and validation.
- Modrinth API v2 (`api.modrinth.com/v2`, no key, a `User-Agent` header identifying the project is mandatory per the Modrinth API docs): `project/{id}/version` filtered by `game_versions` and `loaders`.
- CurseForge: the official API requires a key; meanwhile, accept direct `edge.forgecdn.net`/`mediafilez.forgecdn.net` URLs with locally computed hashes; check that the author allows third-party distribution (`allowModDistribution`) once the API key is obtained. Document this constraint.
- Signing: `minisign` (crate); private key read from an environment variable or a file outside the repository, password prompted interactively.
- Publishing: subcommands `build`, `verify`, `diff`, `sign`, `publish --target github|s3` (S3 through `aws-sdk-s3`, standard AWS credentials).
- Can run in GitHub Actions on the modpacks repository (a repository separate from the launcher is recommended).
