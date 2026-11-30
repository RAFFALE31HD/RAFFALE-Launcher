# IPC Contract: Microsoft Multi-Account Sign-In

Use the existing IPC error envelope and capability registration. Only the main local webview may call these commands. Rust is the source of exported TypeScript response types.

## Commands

| Command | Input | Success |
| --- | --- | --- |
| `accounts_list` | None | Account summaries, snapshot revision and nullable active UUID. Each summary carries Minecraft UUID, username and session state. Rows in `removal_pending` can retry removal and cannot be selected. |
| `accounts_add` | Optional target Minecraft UUID for reauthentication | Attempt snapshot. Starts the browser path and delegates system opening to the shell. Browser or listener failure transitions to fallback available. |
| `accounts_attempt` | Attempt ID | Latest attempt snapshot, including device instructions only while device authorization is pending. Retain terminal status for the active ID until the next attempt. |
| `accounts_use_device_code` | Attempt ID | Updated snapshot. Only allowed from fallback available. Cancels the primary path before starting the device path. |
| `accounts_cancel` | Attempt ID | Cancels the current attempt before successful commit. After commit, return the committed terminal outcome. |
| `accounts_select` | Registered Minecraft UUID | Updated account list and selection. Background renewal is independent of the selection write. |
| `accounts_remove` | Registered Minecraft UUID | Updated account list after successful credential erasure. A missing entry after a completed removal is idempotent. |
| `accounts_retry` | Registered Minecraft UUID | Updated account snapshot and queued retry of silent renewal or pending removal. Provider-required interactive sign-in uses targeted `accounts_add`. |
| `accounts_avatar` | Registered Minecraft UUID | Validated, re-encoded PNG as a bounded binary reply, or an empty reply indicating bundled placeholder. No string URL. |

An attempt snapshot includes an opaque ID, revision, safe phase, optional device instructions (`userCode`, `verificationUri`, `expiresAt`), and optional sanitized terminal error code. The existing IPC conventions apply to field casing. Emit `accounts-changed` and `accounts-attempt-changed` to the main window as invalidation signals only. Listen before initial reads and ignore stale revisions. Fetch current attempt snapshots through the command above so the user code is not broadcast. Clear the rendered code at expiry and on terminal transitions. The built-in system browser opener accepts only a URL assembled by the core for the exact Microsoft authorize endpoint. Device fallback displays the provider's allowlisted HTTPS address as copyable text and lets the user open it manually. Never accept an arbitrary URL from the UI.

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
