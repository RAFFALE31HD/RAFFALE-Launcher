# Installation IPC Contract

[Plan](../plan.md) · [Installation contract](installation.md) · [Data model](../data-model.md)

## Commands

| Command | Input | Successful result |
| --- | --- | --- |
| `game_install_get` | `packId` | Latest installation snapshot, including effective readiness, pinned release if available and current operation, or an absent state. |
| `game_install_start` | `packId`, `packVersion`, `publicationRevision`, optional `compatibilityMode` | Accepted operation snapshot. Core resolves the exact verified public release and derives the instance and platform. Native is the default. The closed `x64_emulation` option is accepted only for a supported combination and a player-confirmed fallback. A changed release returns a localized retry path. |
| `game_install_resume` | `packId` | Accepted snapshot for the persisted incomplete target. Resolve any redownload through that target's verified inventory and provider policy. |
| `game_install_repair` | `packId` | Accepted snapshot for the stored target. Verify every managed dependency before reporting readiness. |
| `game_install_cancel` | `operationId` | Snapshot acknowledging the cancellation request. Terminal cancellation follows after the worker and any child are stopped. Repeating cancellation on the same terminal operation is harmless. |

Commands use dedicated Tauri permissions and generated TypeScript types. IPC accepts IDs and release selectors. It never carries arbitrary paths, URLs, Java arguments, processor configuration, or account credentials. Vanilla uses a typed core target in validation and the subsequent launch handoff.

## State and events

- `game-install-progress` carries a snapshot with operation ID, instance ID, snapshot revision, phase, state, file and byte counters, and bytes per second. Unknown totals are null. The UI formats speed in MB/s. Installation phases are resolving, downloading, verifying, extracting, processing and finalizing. Repair also exposes checking.
- `game-install-changed` reports readiness changes and terminal operation state. Subscribe before reading the initial snapshot. Ignore older revisions for the same instance and operation. Re-read state to reconcile after reconnection or window recreation.
- Status distinguishes absent, incomplete, ready and needs repair. Operation state separately indicates running, cancelling, succeeded, cancelled or failed. A ready snapshot means game and loader preparation completed. Catalog install status continues to depend on feature 005's complete modpack record.

## Failure categories

| Stable code | Player action |
| --- | --- |
| `install_target_changed`, `install_target_unavailable` | Refresh the catalog and select an available release. |
| `install_platform_unsupported`, `install_java_unavailable` | Use a supported version or platform. Where a tested x64 compatibility mode is available, explain how to select it. |
| `install_processor_isolation_unavailable` | Use a launcher platform or build with qualified processor isolation. |
| `install_reference_unavailable` | Select a qualified release when one is offered, or contact the pack maintainer. The selected release stays browseable. |
| `install_network_unavailable`, `install_source_unavailable` | Restore connectivity or retry when the publisher is available. |
| `install_disk_full`, `install_data_unavailable` | Free space or restore access to the configured data directory. |
| `install_busy`, `install_operation_unknown` | Wait for or cancel current work, then reload the installation state. |
| `install_integrity_failed`, `install_metadata_invalid`, `install_processor_failed` | Retry or contact support with the error code. |

Core returns safe parameters using the existing IPC error convention. An unavailable native Java runtime may include `compatibilityMode: "x64_emulation"` when the launcher observes a translated x64 process and can resolve the x64 game and Java metadata. The UI asks the player before requesting the alternative. UI text lives in the French translations. Processor output, user filesystem paths, and launch arguments stay out of these events and diagnostics.
