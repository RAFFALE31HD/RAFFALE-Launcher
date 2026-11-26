# Data Model: Application Foundation (001)

All entities live in `crates/launcher-core`. Persisted formats are JSON, camelCase keys,
with an integer `schemaVersion`.

## Settings (persisted)

File: `<config_local_dir>/fr.raffale.launcher/settings.json` (research R8). Never stored in the
data directory (FR-015).

| Field | Type | Rule |
|-------|------|------|
| `schemaVersion` | u32 | `1`. Higher than supported → file ignored, defaults used, warning logged. |
| `dataDir` | path \| null | `null` = default location (R8). Absolute path when set. |
| `maxMemoryMib` | u32 \| null | `null` = computed default (follows RAM changes). When set, clamped into `MemoryBounds` on load (warning logged). |

- Write: serialize → temp file in the same directory → `fsync` → atomic rename (R18, `tempfile`).
- Load failures (missing, unreadable, invalid JSON) → defaults + warning log event
  `settings.load_failed` (a log event name, not an IPC `ErrorCode`),
  launcher continues (spec edge case). A corrupt file is renamed `settings.json.corrupt-<ts>`
  for diagnosis, not deleted.

## MemoryBounds (derived, not persisted)

Computed from total physical RAM (`sysinfo`, R9). All values in MiB, multiples of 512 (FR-013).

| Field | Derivation |
|-------|------------|
| `totalMib` | total RAM, rounded down to 512 |
| `reserveMib` | 2048 if `totalMib >= 4096`, else 1024 |
| `maxMib` | `max(1024, totalMib - reserveMib)` |
| `minMib` | 1024, or `maxMib` when `maxMib == 1024` (fixed value) |
| `stepMib` | 512 |
| `defaultMib` | `clamp(floor512(totalMib / 4), 2048, 8192)`, then `min(·, maxMib)` |
| `belowRecommended` | `totalMib < 4096` (FR-014 warning) |

Invariant (property-tested): `minMib <= defaultMib <= maxMib`, all multiples of 512.
Examples: 2048 → 1024/1024/1024; 3072 → 1024..2048, default 2048; 8192 → 1024..6144, default
2048; 32768 → 1024..30720, default 8192.

## SocialLink (embedded configuration)

Source: `crates/launcher-core/config/social-links.json`, embedded at compile time; maintained by
the team (FR-006). Schema: [contracts/social-links.schema.json](contracts/social-links.schema.json).

| Field | Type | Rule |
|-------|------|------|
| `id` | string | `^[a-z0-9-]{1,32}$`, unique |
| `network` | enum | `twitch \| youtube \| discord \| instagram \| other` (icon selection) |
| `labelKey` | string | i18n key under `social.` in `fr.json`; must exist (UI test) |
| `url` | string | absolute `https://` URL; host equal to, or a subdomain (label boundary) of, an entry of `ALLOWED_LINK_DOMAINS` = `twitch.tv`, `youtube.com`, `instagram.com`, `raffale.fr` (team domain; `discord.raffale.fr` redirects to the Discord invite); unused networks are not allowed; no userinfo, no explicit port; anything else → entry ignored + warning (FR-008). Re-checked at open time. |

Order of the array = display order. A unit test fails the build if the embedded file contains an
invalid entry, so invalid entries can only come from future remote sources (feature 08).
`url` never crosses IPC (research R11).

## DataDirectory (runtime state)

| State | Meaning | UI |
|-------|---------|----|
| `ready` | exists, writable | normal |
| `unavailable` | missing or not writable at startup; logs fall back to `<default data dir>/logs/` | banner: choose another folder, or use default (adopt without move) |
| `moving` | a move is in progress | progress view, Settings locked |

## DataDirMoveJournal (persisted while a move runs)

File: `<config_local_dir>/fr.raffale.launcher/data-dir-move.json` (research R10).

| Field | Type |
|-------|------|
| `schemaVersion` | u32 (`1`) |
| `from`, `to` | absolute paths |
| `startedAt` | RFC 3339 timestamp |
| `phase` | `copying \| switched` |

State transitions:

```text
(idle) --preflight ok + confirm--> copying --all files copied & verified--> [settings.dataDir := to]
       --> switched --source deleted--> (idle, journal removed)

copying  --failure--> delete partial `to` content --> (idle, journal removed, error data_dir_move_failed)
startup with journal.phase = copying  --> rollback as above, notify player
startup with journal.phase = switched --> finish deleting `from`, (idle)
```

Preflight errors (no journal written): `data_dir_same`, `data_dir_nested`,
`data_dir_not_empty`, `data_dir_not_writable`, `data_dir_insufficient_space`.

## LogFile (on disk)

Directory: `<data dir>/logs/`. Name: `launcher.<YYYY-MM-DD>.<n>.log` (UTC date: the standard library cannot read the local time zone and the `time` crate refuses local offsets in multithreaded processes on Linux). Rotation: UTC date change
or file ≥ 10 MiB; at most 7 files kept, oldest deleted (spec Assumptions). Each line: RFC 3339
timestamp, level, target, English message, optional `code=<error_code>`; home directory replaced
by `~` (FR-018a).

## ErrorCode (IPC)

Stable snake_case English identifiers, serialized as `{ code, params }`; full list in
[contracts/ipc.md](contracts/ipc.md#error-codes). Each code maps to exactly one French message
key `errors.<code>` in `ui/src/i18n/fr.json` (FR-010, FR-010a).
