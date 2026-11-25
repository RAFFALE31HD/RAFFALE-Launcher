# 03 — Catalog and modpack manifest format

## /speckit-specify

The RAFFALE team publishes a list of curated modpacks. The launcher fetches and displays it.

Requirements:
- "Modpacks" page: cards with name, image, short description, Minecraft version, loader, local state (not installed, up to date, update available).
- The list comes from a catalog published online (GitHub or AWS S3/CloudFront). Changing the online catalog is enough to make a modpack appear or disappear, without a new launcher release.
- Each modpack precisely describes: Minecraft version, loader and its version, required Java version if different, list of files (mods, configs, resource packs, shaders, misc files) with direct download URL (Modrinth, CurseForge or RAFFALE server), size, hash, destination in the instance, side (client/server/both), optional flag, server address to join automatically, recommended memory.
- A file can be marked optional: the player can disable it (e.g. shaders).
- If the catalog is unreachable, the launcher shows the last known version and says so.
- If the catalog has been tampered with (invalid signature), it is rejected and the player sees an error message.

Out of scope: access control (feature 07), actual downloads (features 04 and 05).

Acceptance criteria:
- A valid test catalog with three modpacks (Fabric, Forge, NeoForge) is displayed.
- A catalog modified by one byte after signing is rejected.
- A manifest with a file lacking a hash or with a destination outside the instance (`../`, absolute path) is rejected with a precise error code.
- A manifest with an unsupported future schema version shows the "update the launcher" message (UI copy: « Mettez à jour le launcher »).

## /speckit-plan

- Two levels:
  - `catalog.json` + `catalog.json.minisig`: list of public modpacks (id, name, visuals, current version, manifest URL and its SHA-256).
  - `packs/<id>/<version>.json`: full manifest, integrity guaranteed by the SHA-256 referenced in the signed catalog (a single signature to manage).
- `schemaVersion` integer; the launcher refuses a higher major version.
- File fields: `path` (relative to the instance), `downloads[]` (ordered mirror URLs), `size`, `hashes.sha512` (mandatory, or `sha1` + `sha256` tolerated for Modrinth compatibility), `side`, `optional`, `defaultEnabled`, `access` (reserved for feature 07, ignored here except for validation).
- Overrides: archive or individual files; clear precedence rule between pack files and files modified by the player (configs: do not overwrite if modified locally, unless `forceOverwrite: true`).
- Compatibility: the format is inspired by `modrinth.index.json` (.mrpack) so that a .mrpack can be imported into `pack-cli`; document the differences.
- Provide a JSON Schema (`schemas/manifest.schema.json`, `schemas/catalog.schema.json`, English titles/descriptions) and validate in Rust with `serde` + business validation; the schema is also used by `pack-cli`.
- Signature: `minisign-verify` (or an equivalent maintained crate); public key embedded at build time.
- Cache: last valid catalog in `cache/`, ETag / `If-None-Match` (RFC 9110 §13.1.2) to avoid unnecessary downloads.
- Allowed download domains: allowlist (`cdn.modrinth.com`, `edge.forgecdn.net`, `mediafilez.forgecdn.net`, RAFFALE domains); any other domain rejects the manifest.
