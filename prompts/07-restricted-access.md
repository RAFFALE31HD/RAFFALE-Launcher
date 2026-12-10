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
- **Proof of identity**: The launcher sends the Minecraft access token to the RAFFALE HTTPS session endpoint after Microsoft/Xbox/Minecraft sign-in. The backend verifies it via the authenticated `GET https://api.minecraftservices.com/minecraft/profile` endpoint and obtains the authoritative UUID. It issues an opaque RAFFALE session token for that UUID with a lifetime of at most one hour. Keep the Minecraft credential transient and out of storage, logs and IPC. Confirm coverage for the backend lookup before live qualification.
- **Groups**: staff add or remove Minecraft UUIDs using the private membership operator. DynamoDB stores the current groups and revision per UUID.
- **Authenticated endpoints**:
  - `GET /catalog` → restricted catalog entries accessible to the player (merged launcher-side with the public catalog).
  - `GET /packs/{id}/{version}` → restricted manifest, or a "supplement" of a public pack containing only the accessible restricted files.
  - Restricted file URLs are S3 presigned URLs (or CloudFront signed URLs), expiry ≤ 15 min, generated on demand.
- **Restricted files in a public pack**: keep private metadata and supplement hints out of the public manifest. The launcher requests eligible supplements from the service after sign-in.
- **Launcher side**: The core keeps the session token in memory and invalidates it on account switch. An exact denial for a previously authorized installed pack shows owner-only revocation and world recovery.
- **Service security**: rate limiting per IP and per UUID, bounded profile lookups, logging without tokens, closed CORS, and managed infrastructure credentials. Error responses use stable English codes.
- **Tests**: mocked profile endpoint; authorization tests (member, non-member, UUID mismatch, expired credential, expired presigned URL).
- Document the estimated AWS cost and the member-addition procedure in `docs/` (English).
