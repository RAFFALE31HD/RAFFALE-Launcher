# Data Model: Game and Loader Installation

[Specification](spec.md) · [Plan](plan.md) · [Installation contract](contracts/installation.md)

## Installation identity and inventory

| Entity | Fields and relationships | Invariants |
| --- | --- | --- |
| Installation target | Instance ID, verified pack ID and release if applicable, Minecraft version, optional loader family and exact version, OS, execution architecture, compatibility mode. | Resolve a public pack through feature 003 first. Normalize architecture aliases before selecting any assets. Keep a pinned target through resume and repair. |
| Runtime selection | Mojang component, required Java major, platform key, selected runtime version, manifest hash, relative Java executable. | Match the version metadata and pack Java constraint. Include runtime identity in the shared key so switching versions does not invalidate another instance. |
| Resolved installation | Target, source metadata hashes, normalized library order, native extraction plan, asset projection, runtime selection, optional ordered processor plan, artifact inventory, launch handoff. | Persist a schema-versioned, credential-free inventory. Untrusted input paths, source hosts, Maven coordinates and processor arguments are checked before use. |
| Artifact | Role, normalized relative destination, source reference or reproducible derivation, expected hashes, size when known, applicability, optional shared key. | Downloaded files require expected integrity evidence. Identical destinations must agree on verified content. Required processor outputs match an upstream digest or a reviewed reference inventory bound to the exact release and inputs before activation. |
| Partial transfer | Artifact fingerprint, source URL, strong ETag when available, expected total size when known, partial bytes. | The fingerprint binds URL, destination, integrity and any expected size. Inspect actual length on restart. Incompatible or unbound partials restart from zero. |
| Installation record | Schema version, target, verified inventory identity, ready generation, durable state, last failure category when relevant. | Store relative paths. Publish readiness after verification. Keep previous verified generations intact during replacement; reassess any generation affected by damaged shared files. |
| Active operation | Operation ID, instance ID, intent, stage, state, snapshot revision, file and byte counters, transfer rate, cancellation. | Persist the target and transfer journal. Keep transient progress in memory and offer an authoritative snapshot. Reject overlapping operations for the same target and serialize writes to a shared artifact. |

## Storage

Paths below are relative to the selected data root. See the [shared-storage requirement](../../prompts/04-game-and-loader-install.md) and [constitution](../../.specify/memory/constitution.md#iii-secure-by-default).

| Path | Contents |
| --- | --- |
| `libraries/<maven-path>` | Verified classpath and native archives. A conflicting expected hash for the same coordinate fails closed. |
| `assets/indexes/<index-id>.json`, `assets/objects/<hash-prefix>/<hash>` | Verified asset indexes and shared content-addressed assets. Legacy logical layouts are derived from verified objects where required. |
| `runtimes/<component>/<os-arch>/<runtime-id>/` | Versioned Mojang raw files, directories and validated in-tree links. |
| `versions/<minecraft-version>/` | Verified base version metadata and client JAR, with loader-specific generated data isolated by loader identity. |
| `install-work/` under the data root | Same-filesystem partial transfers, owned processor staging and operation journals. Every target is confined and versioned. |
| `instances/<id>/game-install.json` and owned generation paths | Durable game/loader inventory pointer, per-instance native projection and any legacy assets that must exist in the game directory. Feature 005 owns the separate `instance.json` recognized by catalog cards. |

## Lifecycle

- `absent → preparing → ready` covers initial install. Cancellation, failure or interruption before verification leaves `incomplete`; a new operation resumes from the verified inventory and supported partial transfers.
- `ready → checking → ready` covers a clean repair. Detection of a corrupt or missing managed file changes effective readiness to `needs_repair` until all managed artifacts verify again.
- Each attempt ends as `succeeded`, `cancelled` or `failed`. Persist enough information to rediscover interrupted work after process exit. Completed shared files remain reusable in every terminal state.
- An installation or repair holds a data-root lease until its worker, child process and publication step have stopped. Relocation takes the exclusive lease. A relocation between attempts preserves relative inventories and partials beneath the new root.
