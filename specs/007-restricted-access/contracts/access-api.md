# Restricted Access HTTP Contract

[Plan](../plan.md) · [Research](../research.md) · [Data model](../data-model.md)

All production traffic uses HTTPS with a pinned configured origin and redirect rejection. Use versioned JSON, bounded request and response bodies, no CORS allowance, and `Cache-Control: no-store`. The session exchange uses the Minecraft access token in the authorization header. Protected requests use the RAFFALE session bearer. Credentials and private metadata stay out of gateway request tracing and error details. Service logs use only safe outcome codes and correlation IDs.

The release build sends real Minecraft credentials only to the exact RAFFALE HTTPS origin configured at build time. Runtime origin overrides are available only through explicit fixture construction with synthetic credentials. The launcher rejects an unapproved origin before sending a request. Both credential-bearing hops reject redirects. The backend forwards the Minecraft credential only to the fixed `GET https://api.minecraftservices.com/minecraft/profile` endpoint.

| Route | Request | Successful response |
| --- | --- | --- |
| `POST /v1/session` | Minecraft access token as `Authorization: Bearer …` and JSON `{ "uuid": "…" }` with the expected active Minecraft UUID | Verified UUID, opaque RAFFALE bearer and expiry after the authenticated Minecraft profile matches the expected UUID. |
| `GET /v1/catalog` | Active bearer | JSON array of filtered signed restricted card descriptors, each bound to its release. No public merge, group names or ungranted resources. |
| `GET /v1/packs/{id}/{version}` | Active bearer, exact protected release selector. Play supplies the installed signed manifest digest in `Raffale-Installed-Manifest-Digest`. | JSON envelope with the binding, signature and exact manifest text. For Play, the variant must match the installed digest. |
| `GET /v1/packs/{id}/{version}/supplement` | Active bearer and exact verified public manifest digest in `Raffale-Public-Manifest-Digest`. | JSON envelope with the authorized variant, or `204` for a valid public release with no eligible supplement. |
| `POST /v1/delivery` | Active bearer, binding digest and opaque file ID | Scoped GET URL, exact file ID and expiry. URL must be on the configured private origin. |
| `GET /v1/packs/{id}/{version}/cover` | Active bearer and authorized card selector | Bounded image for that visible card. |

The backend uses the Minecraft bearer only for a bounded request to `GET https://api.minecraftservices.com/minecraft/profile`. Both hops use HTTPS with redirects disabled. Compare the canonical profile UUID to the expected UUID, then issue the RAFFALE session using the UUID from the authenticated profile. Transport failures, timeouts and upstream outages return a safe temporary failure. Keep the Minecraft bearer in process memory for verification and exclude it from persistence, responses, traces and logs. The backend enforces its session expiry. The launcher checks the returned UUID and active account revision before adoption, and enforces the earlier of RAFFALE expiry and the Minecraft session expiry known locally. Subsequent protected requests derive the UUID from the RAFFALE session.

### Authorization decision metadata

- Evaluate membership and active publication from a coherent authoritative snapshot. If response assembly spans multiple operations, recheck both revisions before issuing the result. If they changed, reevaluate under one current snapshot or return a temporary failure.
- A successful response with protected content carries the revisions of the current authorization snapshot in the `Raffale-Membership-Revision` and `Raffale-Publication-Revision` headers. Catalog cards carry individual bindings in their signed descriptors. A single-target response carries the exact binding digest in `Raffale-Binding-Digest`. The launcher validates it against the requested selector and trusted descriptors or signed manifests as applicable. The binding's origin publication revision identifies where the immutable binding was first signed. An active index can authorize that binding at a later revision. Compare response revisions with prior decisions and check binding identity separately.
- An empty catalog, `204`, uniform `404`, and safe `409` carry no private revisions or bindings. An applicable outcome invalidates its captured target even if an overlapping request issued later has already succeeded. The [launcher contract](launcher.md) defines route scope and when a fresh check can authorize the target again. Keep the uniform `404` for unknown and denied resources.
- Discovery shows the currently advertised release. An older installed release remains playable if the active signed publication still authorizes its exact installed variant for the member. Use the uniform `404` if that variant is no longer eligible or has been withdrawn. A newer advertised release alone leaves the older release's eligibility unchanged. A temporary failure gives no Play authorization.

| Status | Wire code | Meaning |
| --- | --- | --- |
| 401 | `access_session_required` | Missing, expired or invalid RAFFALE bearer. |
| 401 | `access_proof_invalid` | Missing, invalid or expired Minecraft token, malformed profile identity, or UUID mismatch. |
| 404 | `access_resource_unavailable` | Same status and safe body for unknown and unauthorized protected resources. The desktop derives revoked status only from its own trusted previous entitlement. |
| 409 | `access_view_changed` | A still-authorized resource changed during the request. Return no new metadata and refresh. Unknown and denied resources use the uniform `404`. |
| 429 | `access_rate_limited` | Bounded retry with a safe retry hint when available. |
| 503 | `access_service_unavailable` | Temporary upstream or authorization-store failure. Never treat it as revocation. |

Missing or malformed public binding receives a generic error without a private lookup disclosure. Fail closed on invalid signatures, mismatched binding digests or stale authorization snapshots. Other contract failures return generic safe codes without identifiers. Apply rate limits as defined in [R2](../research.md#r2--session-issuance-and-current-authorization).
