# Data Model: Game Launch

## Records and relationships

| Entity | Fields | Validation and ownership |
| --- | --- | --- |
| Launch selection | Canonical data root, opaque data-root revision, portable instance ID, installed inventory generation, release evidence and digest, prepared game generation, active account selection revision | A curated launch binds the installed complete pack to its revalidated signed release and ready game record. Project one coherent selector in the launch view from the root revision, instance ID, installed generation and active account selection revision. Compare the supplied selection with current state under admission. The instance-only fields also form the memory selector and do not require an active account. Issue a fresh opaque revision for each configured root activation, including switching back to an earlier root, and never expose the root path. Bind any server metadata to that same release. Vanilla qualification uses a ready vanilla target in the test harness. |
| Effective preferences | Optional instance memory maximum, global maximum, effective maximum, window behavior | Reuse the existing memory units and bounds. An unset override follows the global setting. Explicit invalid settings produce guidance before spawn. Window choices are `keep_visible`, `minimize`, and `close_window`. Default to `keep_visible`. Changes apply to the next launch. |
| Authorized launch identity | Verified profile UUID and name, account namespace, selection and credential revisions, expiry and connectivity mode, optional profile-required attributes | Core-only. Match the original active account and require verified entitlement and a usable game credential at spawn. A positive denial invalidates eligibility. Keep credentials in secret-bearing ephemeral types. |
| Launch command | Verified executable, instance working directory, ordered JVM arguments, main class, ordered game arguments | Core-only and transient. Validate each resolved path against the installation and root. Use separate sensitive values and produce test previews from synthetic data. For local play omit automatic server connection. |
| Game session | Opaque session ID, instance ID, state, revision, stage, optional safe issue and diagnostics availability | The session owns the child and admission through cleanup. Only safe projections cross IPC. Revisions increase within a session. Track the latest session per instance for queries after an event gap or window reopen. |
| Launch recovery record | Schema version, opaque session ID, instance ID, spawn phase, verified boot discriminator when available, verified platform process identity when available | Persist only enough information to prevent duplicate Play and mutation after a launcher failure. Use confined atomic storage. Missing, mismatched or inconclusive process identity must be classified explicitly. Never store arguments, tokens or an account identifier. |
| Session diagnostics | Session ID, output sequence, stream kind, bounded sanitized text, truncation indication, optional sanitized report | The latest descriptor remains available until the next accepted launch for this instance in the current launcher run. Text follows the per-item and aggregate budgets in [R5](research.md#r5-output-reports-and-privacy). Reclaimed output or reports leave an explicit truncation or availability state and never redirect to another session. Use a pre-spawn report inventory and confined current-session report selection. The UI cannot request an arbitrary file path. |

## Storage and lifecycle

- Store the window preference with existing global settings and default it when absent in older profiles. Store the RAM override in launcher-owned per-instance work metadata under `modpack-work/instances/<packId>/`. Preserve it across pack updates and relocate it with the data root. Remove or retain it with the old instance during confirmed removal so a new instance does not inherit an obsolete override.
- Store launch recovery records under a reserved launcher-owned directory in the data root, separate from files installed by manifests. Root relocation must inspect unresolved records under its exclusive lease. The settings and operation APIs preserve the existing lock order.
- Keep Minecraft access credentials, console output and sanitized report content in bounded process memory. Keep refresh credentials in feature 002's existing secure store. The launcher does not write a raw transcript or persist a new access-token cache.
- Keep the original game-written report within the instance. Expose only an in-app sanitized view. Normalize and validate report references before opening and recheck file identity when reading.

## Session transitions

| From | Condition | To |
| --- | --- | --- |
| Idle or terminal | Instance admitted and selectors accepted | Checking installation |
| Checking installation | Pack and game verification succeed | Checking account |
| Checking account | Session and effective preferences validated | Starting |
| Any pre-spawn stage | Validation, renewal, recording or spawn fails | Start failed |
| Starting | Child spawned and adopted by the supervisor | Running |
| Running | Child exits and bounded cleanup finishes | Exited normally or crashed |
| After launcher failure | Previous launch still live or liveness inconclusive | Recovery blocked |
| Recovery blocked | Process identity is conclusively stale or the old boot is conclusively gone | Idle |

An event can report a terminal state before diagnostics are available only if later revisions can supply the final availability. Ordinary failed checks leave the installed generation intact. On app restart, a still-live process can be shown as blocking a new launch without promising that a lost pipe or exit event can be recovered.
