# Quickstart: Microsoft Multi-Account Sign-In

## Automated checks

Run once the feature is implemented, using the existing workspace toolchain. Tests use fake credentials with distinct canary values, loopback mock servers and a fault-injectable credential store.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
git diff --exit-code -- ui/src/ipc/generated
pnpm -C ui typecheck
pnpm -C ui lint
pnpm -C ui test
```

| Scenario | Expected evidence |
| --- | --- |
| Browser success and callback rejection | Match state and PKCE with the exact runtime redirect. Reject wrong host, path, state and replay. Cancellation or timeout releases the listener. |
| Browser handoff failure and device code | Offer fallback, display only public presentation fields, honor pending/slow-down/expiry outcomes and cancellation. Navigate away and back while pending and check that the attempt is restored with the newest revision. Deliver an older attempt reply and an older null reply after a newer event and verify both are ignored. |
| Progress events | Verify safe step updates for sign-in, renewal and removal, and assert that device instructions remain confined to the on-demand attempt snapshot. |
| FR-009 provider matrix | Each specified fixture reaches its stable code and local French message. Generic 403, malformed responses and unauthorized transport remain distinct. |
| Persistence and renewal | Two accounts survive restart. Selection persists. Rotate the refresh token once under simultaneous refresh requests. Revocation allows reauthentication. Transient offline preserves registration. Keep the active account selected through expiry and verify a single silent refresh with the controllable clock. |
| Failed storage and process interruption | Retry operation failures. Restart is requested if native backend initialization cached a failure. Interrupt an add after the intent write and before vault creation, then after vault creation and before registry finalization. Verify intent discard on authoritative absence, pending on vault unavailability, and finalization only when both stores agree. Retry pending add reconciliation by restoring the vault and restarting. Verify cancellation before the first durable write leaves credentials unchanged, and cancellation after writing starts returns current progress or outcome for registration and replacement. Recover interrupted removals. Deny stale refresh writes after removal. Distinguish authoritative absence from a vault outage. |
| Avatar | Valid skin hash produces only sanitized head bytes. Wrong hash, off-list host, oversized data and decode failure use the placeholder. |
| Secret inspection | Assert that successful and failed flows, including hostile provider bodies and storage errors, produce zero canary tokens in captured logs, IPC responses or account metadata. The public user code appears only in an active device attempt snapshot. |

## Live validation

1. Register the RAFFALE application as an Entra public desktop client for personal Microsoft accounts. Configure its loopback URI and public-client flows per [research R1](research.md#r1-native-browser-sign-in-and-device-authorization) and obtain [Mojang review](https://aka.ms/mce-reviewappid). Use approved test accounts and an isolated OS user profile.
2. Supply the registered app identifier locally, then start the launcher. Do not commit the value.

   ```bash
   read -r -p 'Microsoft application client ID: ' RAFFALE_MSA_CLIENT_ID
   export RAFFALE_MSA_CLIENT_ID
   cargo tauri dev
   ```

3. On each supported OS, add an eligible account using the browser and verify automatic return of the result, username and skin head. Confirm the Linux user session has Secret Service. Verify the configured redirect and scope set against the RAFFALE registration.
4. Add a second eligible account. To exercise fallback, leave the browser attempt incomplete until the launcher offers device authorization. Use a fresh official code and confirm success. Repeat and cancel to confirm that the account list is unaffected.
5. Change the active account and restart. Verify silent authorization with an accessible credential store. Disconnect and retry, then reconnect and confirm recovery. Remove an account and verify the exact credential item is absent without displaying its value.
6. Launch without the client ID in a build that has none injected. Verify the French configuration error when adding an account and that navigation still works.
7. Record the OS, observed outcome and tested licensing class. Keep OAuth URLs containing query data, codes, tokens, credentials and raw provider responses out of the validation record. Mocked acceptance can be verified before Mojang approval. Live validation remains pending until the RAFFALE registration completes the full provider chain.
