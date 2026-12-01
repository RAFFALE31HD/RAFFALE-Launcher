# Catalog IPC Contract

The shell registers these commands in the existing application manifest and grants only the main window the corresponding command permissions. Use the existing Rust-generated IPC types and error envelope. The core owns URL resolution from verified catalog references. The UI submits identities and choices.

## Commands

| Command | Arguments | Success |
| --- | --- | --- |
| `catalog_get` | None | Current `CatalogView`. Loads the local cache if needed. No network. |
| `catalog_refresh` | None | Starts or joins a single refresh and returns the resulting `CatalogView`. Expected refresh failures are represented by the view's issue, preserving verified cards. |
| `catalog_pack_options` | `packId`, `publicationRevision` | Loads and verifies the selected manifest and returns `PackOptionsView`. The absence of optional entries is a successful empty view. |
| `catalog_cover` | `packId`, `publicationRevision` | Returns sanitized PNG bytes through binary IPC or an empty byte response for a placeholder. |
| `catalog_set_optional` | `packId`, `publicationRevision`, `itemId`, `enabled` | Returns a new `PackOptionsView` after a durable explicit preference write. Validate against the currently verified release. Required and server-only items are immutable. |

All identifiers are validated in the core. A withdrawn pack, superseded publication or superseded pack option yields a safe error. No force-overwrite action or installment command is exposed here.

## Views and Events

- `CatalogView` carries `snapshotRevision`, nullable `publicationRevision`, `freshness` (`unavailable`, `cached` or `fresh`), `refreshing`, optional `issue` and `cards[]`. Cache initialization is `cached` until successful revalidation. A valid empty catalog is distinguished from unavailable by its publication revision. A valid newly verified view can be fresh with a cache persistence issue.
- `PackCard` carries `id`, `name`, `description`, `minecraftVersion`, `loader`, `currentVersion`, `hasCover`, and `localState` (`not_installed`, `up_to_date`, `update_available`, `unavailable`). The fourth state is for an unreadable or moving local data root. The view contains no absolute local paths.
- `PackOptionsView` carries `snapshotRevision`, `publicationRevision`, `packId`, `version`, and `items[]` of `itemId`, `displayPath` and `enabled`. Plain text only. The UI never sees remote source fields, raw publication content, hashes, response bodies or credentials.
- `catalog-changed` carries `snapshotRevision` as a safe invalidation. Emit after accepted publication, refresh failure, a material installation-state change or a durable preference update.
- `catalog-progress` carries `snapshotRevision`, `operation` (`refresh` or `pack_options`), nullable `packId`, and bounded `step` (`fetching`, `verifying`, `saving` or `finished`). Events carry no external URLs or raw input. Subscriptions are main-window scoped. The UI listens before the initial read, re-reads on invalidation and rejects stale replies. Pending cover bytes are keyed by the requested publication and discarded when that binding changes.

## Diagnostics

| Scope | Stable codes | French presentation intent |
| --- | --- | --- |
| Catalog source and trust | `catalog_not_configured`, `catalog_unreachable`, `catalog_signature_invalid`, `catalog_invalid`, `catalog_revision_conflict`, `catalog_cache_unavailable` | Explain the issue and offer retry or direct to RAFFALE support. Show a cached-data notice when a previously verified publication remains available after a failed refresh. |
| Both document types | `catalog_schema_unsupported`, `manifest_schema_unsupported` | For a future version, show UI copy « Mettez à jour le launcher ». Supply only a safe direction parameter indicating whether the format is newer or older. |
| Manifest source and validity | `manifest_unreachable`, `manifest_hash_mismatch`, `manifest_identity_mismatch`, `manifest_invalid` | Keep other cards visible and explain whether to retry or contact support. |
| Invalid inventory or access | `manifest_hash_missing`, `manifest_hash_invalid`, `manifest_unsafe_path`, `manifest_disallowed_origin`, `catalog_restricted_content`, `manifest_restricted_content` | Block the affected document, provide support guidance and expose the stable code for copying. A collision is an unsafe path. |
| Local and stale actions | `catalog_pack_unknown`, `catalog_publication_changed`, `catalog_option_invalid`, `catalog_preferences_unavailable` | Reload the current pack, or restore config-directory access and retry. |

Both missing and invalid signatures yield the signature code after the bounded retry. An unparseable or incomplete general document uses the scoped invalid code. URL, path and access failures retain their specific code on authenticated input. Decode trusted-version documents in a way that distinguishes deliberately absent hashes from malformed hashes before returning generic shape failures. Never provide raw provider or filesystem errors through the shell. All launcher-owned French copy lives in `ui/src/i18n/fr.json`.
