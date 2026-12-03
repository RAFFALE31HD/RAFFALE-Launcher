# Modpack Instance IPC Contract

[Plan](../plan.md) · [Data model](../data-model.md) · [Installation](installation.md)

## Commands

| Command | Input | Result |
| --- | --- | --- |
| `modpack_instances_get` | None | Local instance list with status, installed release, eligible advertised release, operation snapshot and permitted actions. Include withdrawn local instances and recoverable removals. |
| `modpack_install` | Pack ID, publication revision, exact advertised release | Starts staging an absent instance. Complete instances use the update action. |
| `modpack_update` | Pack ID, publication revision, exact advertised release | Starts staging an eligible complete instance. A forced config conflict can pause the operation for confirmation. |
| `modpack_confirm_overwrite` | Operation ID, confirmation ID, decision | Accepts or declines one current proposal. Superseded proposals return a recoverable state and cannot apply changes. |
| `modpack_resume`, `modpack_repair` | Pack ID | Resume pinned pending work, or verify and repair the stored release. Reconcile existing pending work before starting a separate repair. |
| `modpack_cancel` | Operation ID | Requests cancellation. The operation reports its terminal state once safe. |
| `modpack_instance_options` | Pack ID | Installed revision and client option IDs with effective and pending choices. |
| `modpack_set_optional` | Pack ID, installed generation, option ID, enabled | Applies a choice to the exact installed release and reconciles prior preference intent. |
| `modpack_open_folder` | Pack ID or opaque retained-folder ID | Opens the authorized game or retained directory through the system file manager. |
| `modpack_delete` | Pack ID and expected local state identity | Initiates recoverable removal after player confirmation. Returns operation and scoped retained-folder identity when available. |

The shell validates identity and generation selectors through the core and uses dedicated Tauri permissions. The UI cannot provide paths, URLs, archive members, digests or a cleanup target. Confirmation proposals include an opaque ID and sanitized relative configuration destinations for display. Deletion confirmation identifies the instance and explains retention. Folder actions refer to pack or retained-folder identities.

## Views and events

- Instance state distinguishes absent, complete, incomplete and removing. An update badge reflects a different eligible advertised version against a complete record. During recovery the UI presents the incomplete state, even if an older catalog projection would treat it as absent.
- Operation state distinguishes running, awaiting confirmation, cancelling, succeeded, cancelled and failed. Progress phases cover planning, acquisition, game preparation, applying and verification. Include file and byte counters, nullable totals and transfer rate when available.
- `modpack-operation-progress` publishes operation and instance IDs, monotonic snapshot revision and progress. `modpack-instance-changed` reports material local changes and terminal outcomes. Subscribe before reading snapshots and reconcile by operation ID and revision. Local commit, incomplete transition and removal also invalidate the feature 003 catalog projection.
- The standard Modpacks flow uses pack actions and hides independent game mutations for the same instance while a pack transaction is active. Server authorization and core locking remain effective for direct or stale IPC calls. Feature 004 readiness stays distinct from pack completion.

## Failure mapping

Use stable English IPC codes with safe structured parameters. Reuse applicable installation errors. Add distinct mappings for an unmanaged path conflict, expired confirmation and data-retention failure as needed. Render all guidance through the French i18n resources. Integrity and unsafe-source failures show safe retry or support guidance. Storage and network failures distinguish freeing space, restoring access and retrying. A withdrawn pack remains available locally for folder access and deletion.
