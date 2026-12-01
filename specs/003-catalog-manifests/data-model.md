# Data Model: Catalog and Modpack Manifests

Published field names are camelCase. The [publication contract](contracts/publication.md) defines structural constraints and limit budgets. Keep wire documents, validated core models, local storage and presentation views separate.

## Publication Entities

| Entity | Fields | Relationships and invariants |
| --- | --- | --- |
| Catalog | `schemaVersion`, `revision`, `packs[]` | A verified signature covers the whole document. Pack IDs are unique. A strictly newer revision may replace the last accepted body. The same revision is reusable only for the same exact body. |
| Pack entry | `id`, `name`, `description`, `currentVersion`, `minecraftVersion`, `loader`, `manifest`, optional `image`, optional `access` | Identity survives renames. The `id` is a portable lowercase slug under the publication contract, including the case-independent device-name exclusion. The catalog supplies card metadata independently of the manifest. `manifest` and `image` carry `url` and `sha256`. A missing image uses the placeholder. |
| Release manifest | `schemaVersion`, `packId`, `version`, `minecraftVersion`, `loader`, `files[]`, optional `overrides`, `javaMajor`, `recommendedMemoryMiB`, `serverAddress`, `access` | Must agree with the signed pack binding. The `packId` follows the same portable slug rule as `Pack entry.id`. The manifest represents a single immutable release. The loader fields are defined below. Runtime and launch hints have no execution effect in this feature. |
| Managed file | `path`, `downloads[]`, `size`, `hashes`, `side`, `optional`, conditional `defaultEnabled`, optional `forceOverwrite`, optional `access` | Ordered mirror URLs refer to the same raw bytes. `side` is `client`, `server`, or `both`. Effective client selection includes required client and both-side entries and the enabled subset of optional client and both-side entries. |
| Override set | Optional `files[]` and `archives[]` | An individual override has the managed-file shape. Each archive has `downloads`, compressed byte `size`, `hashes`, optional `access` and required `entries` of archive members. |
| Access metadata | Optional literal `public` | Omission means public. Restricted declarations fail public catalog or manifest validation. Feature 07 owns separately authorized representations and supplements. |

### Nested Publication Fields

| Field | Constraints |
| --- | --- |
| `Release manifest.loader.id` | Required loader identifier from the v1 supported set. Must match the signed pack entry's loader. |
| `Release manifest.loader.version` | Required opaque portable version identifier. |
| `Release manifest.serverAddress.host` | Required when `serverAddress` is present. DNS name or IP address, validated without resolution. |
| `Release manifest.serverAddress.port` | Optional valid transport port when `serverAddress` is present. A missing port is preserved for the launch feature. |
| `Override set.archives.entries.path` | Required portable instance-relative destination, also the exact ZIP member name. Apply the shared inventory collision and protected-path rules. |
| `Override set.archives.entries.size` | Required uncompressed member byte size. Apply the managed-file size bounds. |
| `Override set.archives.entries.hashes` | Required member digests under the managed-file hash policy. |
| `Override set.archives.entries.side` | Required `client`, `server` or `both`. |
| `Override set.archives.entries.optional` | Required Boolean declared separately for each member. |
| `Override set.archives.entries.defaultEnabled` | Required when the member is optional. Omitted for required members. |
| `Override set.archives.entries.forceOverwrite` | Optional Boolean. A true value is valid only for a managed configuration under `config/`. |
| `Override set.archives.entries.access` | Optional literal `public`. Omission denotes public access. |

## Local and Presentation Entities

| Entity | Storage or lifetime | Invariants |
| --- | --- | --- |
| Verified catalog envelope | `<app-config>/cache/catalog/publication.json` | Local schema version, exact source URL, key fingerprint, raw UTF-8 catalog and signature strings, optional ETag. Restore exact bytes and reverify on load before using catalog metadata or a cached ETag. Save using the existing atomic writer. Cache write failure retains the old durable cache and allows the newly verified in-memory view with a persistence warning. |
| Optional preferences | `<app-config>/modpack-preferences.json` | Local schema version and explicit boolean overrides keyed by pack ID and canonical lowercase destination path. No record means use `defaultEnabled`. Same destination retains the choice across releases. Inactive choices do not affect current output. A write failure keeps the prior visible choice. |
| Installed release projection | Read-only `<effective-data>/instances/<packId>/instance.json` | Reserve a feature 05 compatibility projection of `schemaVersion: 1`, `packId`, `installedVersion`, `status: complete\|incomplete`. Additional installer fields are allowed. Validate the requested ID as a portable pack ID before resolving the path. Compare only a complete record of the requested pack. No such record yields `not_installed`. An unreadable or unavailable data root makes local status temporarily unavailable rather than asserting absence. |
| Catalog snapshot | Process memory | A monotonically increasing local `snapshotRevision` orders responses and invalidation events. `publicationRevision` comes from the signed body and ties pack-scoped requests to a publication. Only sanitized cards, state and stable issue codes leave the core. |
| Verified release and cover caches | Process memory | Key by verified digest and bind use to a current catalog reference. Bounded eviction never changes the verified publication. Recheck the publication binding after I/O before returning release details or storing choices. |
| Optional item view | IPC only | Opaque-to-UI item ID derived from the canonical path, safe display path and effective enabled state. Only client-applicable optional items are mutable. UI supplies pack ID, publication revision, item ID and explicit target boolean. |

## Transitions

1. Load and reverify the cache off the UI thread. Modpacks opens with the verified cache when available and starts a refresh. A valid new pair becomes current. A valid conditional `304` confirms freshness of the same pair. Apply the publication contract's ETag check before changing freshness. Network, signature, format and stale-revision failures preserve the last verified view and record the reason.
2. Changing the active publication invalidates obsolete pack operations. Responses from a previous publication cannot replace current cards, update a removed pack or save an optional choice against an obsolete manifest.
3. While the data root moves, derive no new instance state from that root. Preserve the catalog and preferences. Recompute card states after the active root becomes ready and discard old-root lookup results. The feature performs no instance mutation.
4. Opening options validates the signed manifest binding, schema and full inventory before deriving optional controls. Save an explicit choice atomically, then publish a new snapshot for that pack. A release with an invalid manifest remains unavailable while other cards remain visible.
