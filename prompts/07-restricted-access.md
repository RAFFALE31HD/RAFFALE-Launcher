# 07 — Restricted-access modpacks and files

> Key architectural point: a publicly hosted catalog (GitHub, public S3) can **not** protect anything. If the launcher merely hides a modpack or a file based on a group, anyone can read the JSON and download the URLs. Access control must therefore be enforced by a server-side service, with restricted files stored in a private location.

## /speckit-specify

Some modpacks are visible and installable only by groups of players (staff, devs, event guests). Within a public modpack, some files can also be reserved for a group (e.g. a debug mod for devs).

Requirements:
- Groups and their members are managed by the RAFFALE team and identified by the Minecraft account (UUID), with no extra account creation for the player.
- A signed-in player sees, in addition to public modpacks, those their groups grant access to. Other players see neither their name nor their existence.
- Within a modpack, reserved files are downloaded only for authorized members; for others they are simply absent, without error.
- If a player loses access, the restricted modpack is no longer updated and shows as "access revoked"; its worlds are not deleted.
- If the player switches the active account, the list and files are recomputed for the new account.
- The team can add or remove a group member without publishing a new launcher release, and the change is visible at the next refresh at the latest.
- A restricted file is never downloadable without a valid proof of identity, even when its location is known.

Acceptance criteria:
- A non-member who knows the public catalog URL finds no trace of restricted packs in it.
- A non-member replaying a restricted download URL obtained by a member fails once the expiry has passed (≤ 15 min).
- Adding a UUID to the `staff` group makes the staff pack visible to that player at the next refresh.

## /speckit-plan

Proposed architecture (to be validated or challenged in the plan):
- **Storage**: private S3 bucket for restricted manifests and files; the public catalog and public files stay on GitHub/public S3.
- **Access service**: `backend/access-api`, AWS Lambda in Rust (`cargo-lambda`, `lambda_http`), behind a Function URL or API Gateway. Near-zero cost at this volume (estimate in the plan from the current AWS Lambda pricing page).
- **Proof of identity without sending the Minecraft token**: reuse the Minecraft server authentication protocol.
  1. The launcher requests a challenge: `POST /challenge` → `{ challengeId, serverId }` (random, single use, 60 s TTL).
  2. The launcher calls `POST https://sessionserver.mojang.com/session/minecraft/join` with its token, the profile UUID and `serverId` (exactly like a client joining a server).
  3. The launcher calls `POST /session { challengeId, username }`. The service calls `GET https://sessionserver.mojang.com/session/minecraft/hasJoined?username=…&serverId=…`; a 200 response proves the identity and returns the UUID.
  4. The service issues a short session token (JWT, RFC 7519, signed with Ed25519 / `EdDSA` per RFC 8037, ≤ 1 h) containing the UUID and groups.
  Verify these endpoints on minecraft.wiki at plan time. Benefit: the Minecraft token never leaves the client toward a third party.
- **Groups**: private `groups.json` file (S3) or DynamoDB table `{ group, uuids[] }`; start simple (file), migrate if needed.
- **Authenticated endpoints**:
  - `GET /catalog` → restricted catalog entries accessible to the player (merged launcher-side with the public catalog).
  - `GET /packs/{id}/{version}` → restricted manifest, or a "supplement" of a public pack containing only the accessible restricted files.
  - Restricted file URLs are S3 presigned URLs (or CloudFront signed URLs), expiry ≤ 15 min, generated on demand.
- **Restricted files in a public pack**: never list them in the public manifest. The public manifest only declares `restrictedSupplement: true`; the launcher requests the supplement from the service when the player is signed in. The file name does not leak.
- **Launcher side**: `access` module in the core, session token in memory only, invalidated on account switch; "access revoked" state if the service returns 403 for an installed pack.
- **Service security**: rate limiting per IP and per UUID, single-use challenges (TTL storage), logging without tokens, closed CORS, no secret in the code (AWS Secrets Manager or SSM parameters for the JWT signing key). Error responses use stable English codes.
- **Tests**: mocked sessionserver; authorization tests (member, non-member, replayed challenge, expired challenge, expired presigned URL).
- Document the estimated AWS cost and the member-addition procedure in `docs/` (English).
