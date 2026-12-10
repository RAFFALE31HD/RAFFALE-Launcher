mod support;

use access_api::catalog::{ProtectedCatalog, ProtectedRequest, ProtectedRoute};
use access_contract::{DeliveryRequest, SignedCard, SignedVariant, TargetKind};
use support::protected::{FixedClock, FixtureStore};

const KEY: &str = include_str!("fixtures/restricted/public-key.txt");
const ADVERTISED: &[u8] = include_bytes!("fixtures/restricted/index.json");
const RETAINED: &[u8] = include_bytes!("fixtures/restricted/retained.json");
const CARD: &str = include_str!("fixtures/restricted/card.json");
const VARIANT: &str = include_str!("fixtures/restricted/variant.json");

fn service(retained: bool) -> ProtectedCatalog<FixtureStore, FixedClock> {
    let (publication, index, signature) = if retained {
        (
            2,
            RETAINED,
            include_str!("fixtures/restricted/retained.minisig"),
        )
    } else {
        (
            1,
            ADVERTISED,
            include_str!("fixtures/restricted/index.minisig"),
        )
    };
    support::protected::service(
        KEY,
        FixtureStore {
            publication,
            index,
            signature,
            variant: VARIANT,
            card: Some(CARD),
            public_digest: None,
        },
    )
}

fn pack<'a>(
    pack_id: &'a str,
    installed_digest: Option<&'a str>,
    bearer: &'a str,
) -> ProtectedRequest<'a> {
    ProtectedRequest {
        bearer: Some(bearer),
        route: ProtectedRoute::Pack {
            kind: TargetKind::Restricted,
            pack_id,
            version: "1.0",
            installed_digest,
            public_digest: None,
        },
    }
}

#[test]
fn routes_preserve_exact_selectors_and_reject_untrusted_shapes() {
    let installed = "a".repeat(128);
    let public = "b".repeat(64);
    assert!(matches!(
        ProtectedRequest::route("GET", "/v1/packs/fixture/1.0", Some(&installed), None, b"",),
        Ok(ProtectedRoute::Pack {
            kind: TargetKind::Restricted,
            pack_id: "fixture",
            version: "1.0",
            installed_digest: Some(_),
            public_digest: None
        })
    ));
    assert!(matches!(
        ProtectedRequest::route(
            "GET",
            "/v1/packs/fixture/1.0/supplement",
            None,
            Some(&public),
            b""
        ),
        Ok(ProtectedRoute::Pack {
            kind: TargetKind::Supplement,
            public_digest: Some(_),
            ..
        })
    ));
    assert!(
        ProtectedRequest::route("GET", "/v1/packs/fixture/1.0/supplement", None, None, b"")
            .is_err()
    );
    assert!(ProtectedRequest::route("GET", "/v1/packs/../1.0", None, None, b"").is_err());
    assert!(
        ProtectedRequest::route(
            "POST",
            "/v1/delivery",
            None,
            None,
            &serde_json::to_vec(&DeliveryRequest {
                binding_digest: "c".repeat(64),
                file_id: "file-id".into(),
            })
            .unwrap(),
        )
        .is_ok()
    );
}

#[tokio::test]
async fn sees_only_authorized_signed_cards_and_keeps_denials_uniform() {
    let server = service(false);
    let member = server
        .handle(ProtectedRequest {
            bearer: Some(support::BEARER_CANARY),
            route: ProtectedRoute::Catalog,
        })
        .await;
    assert_eq!(member.status, 200);
    assert_eq!(member.revisions.unwrap().membership, 4);
    assert_eq!(member.revisions.unwrap().publication, 1);
    let cards: Vec<SignedCard> = serde_json::from_slice(&member.body).unwrap();
    assert_eq!(
        cards[0].verify(KEY.trim()).unwrap().binding.pack_id,
        "fixture-pack"
    );
    let nonmember = server
        .handle(ProtectedRequest {
            bearer: Some("fixture-other-bearer"),
            route: ProtectedRoute::Catalog,
        })
        .await;
    assert_eq!(nonmember.body, b"[]");
    assert!(nonmember.revisions.is_none());
    let denied = server
        .handle(pack("fixture-pack", None, "fixture-other-bearer"))
        .await;
    let unknown = server
        .handle(pack("unknown", None, "fixture-other-bearer"))
        .await;
    assert_eq!(denied.status, 404);
    assert_eq!(denied.body, unknown.body);
    assert!(denied.revisions.is_none() && denied.binding_digest.is_none());
}

#[tokio::test]
async fn retained_installed_digest_uses_the_active_revision_and_exact_binding() {
    let server = service(true);
    let signed: SignedVariant = serde_json::from_str(VARIANT).unwrap();
    let exact_hash = &signed.binding.signed_manifest_digest;
    let accepted = server
        .handle(pack(
            "fixture-pack",
            Some(exact_hash),
            support::BEARER_CANARY,
        ))
        .await;
    assert_eq!(accepted.status, 200);
    assert_eq!(accepted.revisions.unwrap().publication, 2);
    assert_eq!(
        accepted.binding_digest,
        Some(signed.binding.binding_digest().unwrap())
    );
    let variant: SignedVariant = serde_json::from_slice(&accepted.body).unwrap();
    assert_eq!(variant.binding.origin_publication_revision, 1);
    let other_hash = "d".repeat(128);
    let denied = server
        .handle(pack(
            "fixture-pack",
            Some(&other_hash),
            support::BEARER_CANARY,
        ))
        .await;
    assert_eq!(denied.status, 404);
    assert!(denied.revisions.is_none());
}

#[tokio::test]
async fn cover_and_delivery_are_bound_and_grant_is_redacted_in_diagnostics() {
    let server = service(false);
    let cover = server
        .handle(ProtectedRequest {
            bearer: Some(support::BEARER_CANARY),
            route: ProtectedRoute::Cover {
                pack_id: "fixture-pack",
                version: "1.0",
            },
        })
        .await;
    assert_eq!(cover.status, 200);
    assert_eq!(cover.body, b"fixture-cover");
    let binding_digest = cover.binding_digest.unwrap();
    let grant = server
        .handle(ProtectedRequest {
            bearer: Some(support::BEARER_CANARY),
            route: ProtectedRoute::Delivery(DeliveryRequest {
                binding_digest: binding_digest.clone(),
                file_id: "fixture-file".into(),
            }),
        })
        .await;
    assert_eq!(grant.status, 200);
    assert_eq!(grant.binding_digest, Some(binding_digest));
    assert!(!format!("{grant:?}").contains(support::GRANT_CANARY));
    let grant: access_contract::DeliveryGrant = serde_json::from_slice(&grant.body).unwrap();
    assert_eq!(grant.expires_at, 101);
    assert_eq!(grant.url, support::GRANT_CANARY);
}
