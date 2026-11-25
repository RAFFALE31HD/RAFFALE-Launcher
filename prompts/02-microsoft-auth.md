# 02 — Microsoft multi-account authentication

## /speckit-specify

Let players sign in with a Microsoft account that owns Minecraft Java Edition, register several accounts and switch between them.

Requirements:
- "Add account" button: the player signs in with their usual browser (not an embedded window). Two flows: automatic browser opening with automatic return to the launcher; device-code fallback (the launcher shows a code and the address to visit) if the first one fails.
- After sign-in, the account appears with its Minecraft username and skin head.
- The player can have several accounts, choose an active one, and remove one (which erases its local tokens).
- The session stays valid across restarts without asking to sign in again for as long as Microsoft allows it (about 90 days of inactivity); renewal is silent.
- Clear, actionable French messages for the player (UI copy defined in the i18n resources) for: account without Minecraft Java, Minecraft profile not created, minor account without Xbox parental consent, Xbox Live unavailable in the country, account without an Xbox profile, application not approved by Mojang, no network.
- No password is ever typed into the launcher.

Acceptance criteria:
- Each listed error maps to a stable error code, a French message and a test.
- Restarting the launcher with a registered account requires no action.
- Removing an account erases its tokens from secure storage.
- Tokens appear in no log (a test inspects the logs).

## /speckit-plan

- Chain (documented on minecraft.wiki "Microsoft authentication"): MSA OAuth 2.0 → Xbox Live `user.auth.xboxlive.com/user/authenticate` → XSTS `xsts.auth.xboxlive.com/xsts/authorize` (RelyingParty `rp://api.minecraftservices.com/`) → `api.minecraftservices.com/authentication/login_with_xbox` → ownership check (`/entitlements/mcstore`) → profile (`/minecraft/profile`). Validate each endpoint against the docs at plan time.
- OAuth: `consumers` endpoint, scopes `XboxLive.signin offline_access`, public client without secret.
  - Main flow: authorization code + PKCE (RFC 7636), system browser, loopback redirect `http://localhost:<random port>` (RFC 8252 §7.3; ephemeral single-request HTTP server in the core, with timeout).
  - Fallback: device authorization grant (RFC 8628).
  - OAuth crate: evaluate `oauth2` (latest version) vs a direct `reqwest` implementation; justify.
- XSTS codes to map: 2148916233, 2148916235, 2148916236, 2148916237, 2148916238; 403 "Invalid app registration" response → error `app_not_approved`. Profile 404 → `profile_missing`.
- Storage: `TokenStore` trait; default implementation `keyring` (latest version, verify Linux Secret Service and macOS support); encrypted-file fallback (key derived from a locally stored secret) enabled when the keychain fails, with a warning log containing no sensitive data.
- Persist only the MSA refresh token; Xbox and Minecraft tokens are recomputed and kept in memory with their expiry.
- Rotate the refresh token on every renewal (persist the new one).
- Client ID: `option_env!("RAFFALE_MSA_CLIENT_ID")` at build time, runtime override through the environment variable; missing → error `client_id_missing`.
- Cargo feature `dev-offline` (debug only, rejected by `compile_error!` in release): offline account with UUID v3 `OfflinePlayer:<username>` to develop before Mojang approval.
- Tests: `wiremock` for each step, including every XSTS code and the unapproved-app 403. Injectable endpoints.
- IPC: `accounts_list`, `accounts_add` (emits progress events and, in fallback, the device code), `accounts_select`, `accounts_remove`. No command returns a token.
