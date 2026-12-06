# Game Launch IPC Contract

[Specification](../spec.md) · [Data model](../data-model.md) · [Launch behavior](launch.md)

## Commands

| Command | Request | Successful result |
| --- | --- | --- |
| `game_launch_get` | Pack ID | One coherent launch view with the current opaque data-root revision, the instance selector when installed, the Play selector when launch can be requested, launch availability, the latest public session snapshot if any, and instance memory settings. |
| `game_launch_start` | The Play selector returned by `game_launch_get`. | Accepted session snapshot with opaque ID and data-root revision. Lengthy validation and startup report updates on the same session. |
| `game_launch_console` | Pack ID, opaque data-root revision, opaque session ID, optional last output sequence | Bounded sanitized output tail or subsequent lines, output cursor and truncation state. Omit the cursor to begin reading the retained tail. Return a tail high-water sequence so copy can assemble bounded pages for one snapshot, reporting any retention gaps. |
| `game_launch_report` | Pack ID, opaque data-root revision, opaque session ID and optional report cursor | Bounded sanitized page of the report associated with that session. Include a continuation cursor if more text is available. The UI opens it in an in-app view. |
| `game_launch_set_instance_memory` | The instance selector returned by `game_launch_get` and a nullable requested maximum in the existing memory unit | Effective memory settings after validation. Null clears the override. |
| `settings_set_game_window_behavior` | `keep_visible`, `minimize` or `close_window` | Updated settings view. Existing settings reads include the field. |

The core resolves all paths, runtime material and account credentials. IPC accepts only selectors and supported preferences. Shell adapters register commands and their narrowly scoped capabilities and regenerate TypeScript bindings. Explicitly validate root revision, generation and session selectors even when the UI has already disabled an action. Preserve the existing package/player permission boundary. Clipboard copy operates on the sanitized tail obtained through the same scoped command.

### Selector consistency

- The instance selector contains pack ID, opaque data-root revision and installed generation. The Play selector contains the same instance selector and the active account selection revision. The instance selector remains usable for memory settings without an active account, subject to the existing instance admission rules.
- Capture the root, installed generation and current account selection together in core. Hold the root lease for that read and revalidate the selection inputs before returning them. Retry or return a recoverable stale-view result if they changed during collection. Resolve all components again at command admission. The renderer forwards the selector unchanged from the current launch view.

## Session and console updates

- `game-launch-changed` carries pack ID, opaque data-root revision, session ID, revision, stage, safe outcome and diagnostic availability. Stages cover installation, account verification or renewal, spawn, running and terminal outcome. Terminal states distinguish start failure, normal exit and crash. A guarded recovery state blocks Play and conflicting operations.
- `game-launch-console-changed` carries pack ID, opaque data-root revision, session ID and the latest sanitized output sequence. It is a coalesced invalidation signal. Retrieve content through the bounded console command and mark gaps when the cursor predates the retained tail.
- Subscribe before reading initial snapshots. Merge updates for the current root, instance and known session using monotonic session revisions or console sequences. Ignore previous-root events even when pack IDs and installed generations match. Treat an unfamiliar session ID on the current root as a signal to coalesce a new `game_launch_get` read. This applies to both event types, including events received before the Play response or while reopening the window. Adopt a new session from the authoritative launch view. Scope reads and Play responses to the current renderer context and discard superseded responses without regressing the adopted session or revision. Re-query after a subscription gap, window reopen or a data root change.
- Public projections contain no command, executable, file path, raw output, runtime process identity, or account secret. Only sanitized diagnostic content appears in the respective scoped reads.
- The shell consumes core state directly for window changes. START acceptance or a renderer event does not imply that a child exists. Only successful spawn triggers minimize or close-window behavior.

## Failure mapping

Use stable English codes and safe parameters, reusing the existing account and installation codes when the recovery action is the same. Introduce launch-specific codes for a stale selection, a busy or unresolved previous launch, an invalid launch configuration, a spawn failure, an abnormal exit and a missing diagnostic when needed. Translate every launcher-generated message through the French i18n resources. Console and report contents remain sanitized game output.
