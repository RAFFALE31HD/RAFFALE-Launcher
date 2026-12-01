# IPC Contract: Microsoft Multi-Account Sign-In

Use the existing IPC error envelope and capability registration. Only the main local webview may call these commands. Rust is the source of exported TypeScript response types.

## Commands

| Command | Input | Success |
| --- | --- | --- |
| `accounts_list` | None | Account summaries, snapshot revision and nullable active UUID. Each summary carries Minecraft UUID, username and session state. Rows in `removal_pending` can retry removal and cannot be selected. |
| `accounts_add` | Optional target Minecraft UUID for reauthentication | Attempt snapshot. Starts the browser path and delegates system opening to the shell. Browser or listener failure transitions to fallback available. |
| `accounts_attempt` | Optional attempt ID | Return the revisioned current-attempt view. With an ID, return `auth_attempt_unknown` if it does not match the current attempt. With the ID omitted, the view may contain a null attempt. Retain the latest terminal outcome until the next attempt. If startup recovery leaves an unresolved add, expose a pending snapshot without device instructions. |
| `accounts_use_device_code` | Attempt ID | Updated snapshot. Only allowed from fallback available. Cancels the primary path before starting the device path. |
| `accounts_cancel` | Attempt ID | Cancels the attempt before its serialized transition to `committing`. After that boundary, return its current committing, recovery, or terminal outcome. The same rule applies to new registration and credential replacement. |
| `accounts_select` | Registered Minecraft UUID | Updated account list and selection. Background renewal is independent of the selection write. |
| `accounts_remove` | Registered Minecraft UUID | Updated account list after successful credential erasure. A missing entry after a completed removal is idempotent. |
| `accounts_retry` | Registered Minecraft UUID | Updated account snapshot and queued retry of silent renewal or pending removal. Provider-required interactive sign-in uses targeted `accounts_add`. |
| `accounts_avatar` | Registered Minecraft UUID | Validated, re-encoded PNG as a bounded binary reply, or an empty reply indicating bundled placeholder. No string URL. |

All successful attempt commands return a current-attempt view with a process-scoped `revision` and an `attempt` field. When present, the attempt snapshot contains an opaque ID, safe phase, optional device instructions (`userCode`, `verificationUri`, `expiresAt`), and optional sanitized terminal error code. The existing IPC conventions apply to field casing. Listen before initial reads. On entering or returning to Accounts, call `accounts_attempt` with the ID omitted. Compare the shared revision before applying any reply or event, including a reply with a null attempt. Reject lower revisions across attempt IDs. At the same revision, use the matching snapshot to supply fields omitted from the event. A newer event for a different attempt or for a cleared attempt drops the previous attempt details immediately. Fetch device instructions only through the pending attempt snapshot. Clear the rendered code at expiry and on terminal transitions. The built-in system browser opener accepts only a URL assembled by the core for the exact Microsoft authorize endpoint. Device fallback displays the provider's allowlisted HTTPS address as copyable text and lets the user open it manually. Never accept an arbitrary URL from the UI.

## Main-window events

| Event | Payload and emission |
| --- | --- |
| `accounts-attempt-changed` | Shared revision and a nullable attempt summary containing ID and safe phase. Publish the new summary on every attempt view change, including replacement, clearing, terminal outcomes and registration recovery. |
| `accounts-operation-progress` | Account UUID, snapshot revision, operation (`renewal` or `removal`) and a bounded step code. Renewal publishes `checking`, `contacting_provider`, `saving_session` and a terminal `ready`, `offline`, `reauthentication_required` or `unavailable`. Removal publishes `removing` and terminal `removed` or `removal_pending`. Emit only executed steps. |
| `accounts-changed` | List invalidation after registry or account-state changes. |

Translate phase and step codes in the French resources. Events carry no device instructions, grant results, credential data, raw provider errors or URLs. `registration_pending` is a phase, with French guidance to restore secure storage if needed and restart the launcher for reconciliation. It is not a success or terminal error.

## Stable error codes

| FR-009 condition | Code |
| --- | --- |
| Missing Java ownership | `minecraft_java_not_owned` |
| Missing Minecraft profile | `minecraft_profile_missing` |
| Xbox parental or family action required | `xbox_parental_consent_required` |
| Xbox unavailable in the account country | `xbox_region_unavailable` |
| Missing Xbox profile | `xbox_profile_missing` |
| Mojang app registration rejected | `app_not_approved` |
| Network unavailable | `network_unavailable` |

Additional command outcomes cover `client_id_missing`, `credential_store_unavailable`, `credential_store_restart_required`, `account_registry_unavailable`, `reauthentication_required`, `account_mismatch`, `account_unknown`, `account_removal_pending`, `auth_attempt_busy`, `auth_attempt_unknown`, `auth_device_flow_unavailable`, `auth_code_expired`, `auth_provider_denied`, `auth_provider_unavailable`, `xbox_age_verification_required`, and `xbox_curfew`. The UI resolves the code through French resources. Diagnostics may record a safe stage, allowlisted code and status class. They omit credentials, authorization headers, callback query parameters, both device codes, raw provider bodies, and raw transport or vault errors.
