mod support;

use access_api::catalog::{ProtectedRequest, ProtectedRoute};
use access_contract::{DeliveryRequest, SignedVariant, TargetKind};
use support::protected::{FixtureStore, service};

const KEY: &str = include_str!("fixtures/supplement/public-key.txt");
const INDEX: &[u8] = include_bytes!("fixtures/supplement/index.json");
const SIGNATURE: &str = include_str!("fixtures/supplement/index.minisig");
const VARIANT: &str = include_str!("fixtures/supplement/variant.json");
const PUBLIC: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const NEXT: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn store(public_digest: &'static str) -> FixtureStore {
    FixtureStore {
        publication: 1,
        index: INDEX,
        signature: SIGNATURE,
        variant: VARIANT,
        card: None,
        public_digest: Some(public_digest),
    }
}

fn supplement<'a>(digest: &'a str, bearer: &'a str) -> ProtectedRequest<'a> {
    ProtectedRequest {
        bearer: Some(bearer),
        route: ProtectedRoute::Pack {
            kind: TargetKind::Supplement,
            pack_id: "fixture-public-pack",
            version: "1.0",
            installed_digest: None,
            public_digest: Some(digest),
        },
    }
}

#[tokio::test]
async fn exact_public_binding_controls_supplement_and_empty_reply_discloses_nothing() {
    let gateway = service(KEY, store(PUBLIC));
    let allowed = gateway
        .handle(supplement(PUBLIC, support::BEARER_CANARY))
        .await;
    assert_eq!(allowed.status, 200);
    let signed: SignedVariant = serde_json::from_slice(&allowed.body).unwrap();
    assert_eq!(
        signed.binding.public_manifest_digest.as_deref(),
        Some(PUBLIC)
    );
    assert!(allowed.binding_digest.is_some() && allowed.revisions.is_some());

    let empty = gateway
        .handle(supplement(PUBLIC, "fixture-other-bearer"))
        .await;
    assert_eq!(empty.status, 204);
    assert!(empty.body.is_empty() && empty.binding_digest.is_none() && empty.revisions.is_none());
    let unknown = gateway
        .handle(supplement(NEXT, support::BEARER_CANARY))
        .await;
    assert_eq!(unknown.status, 404);
    assert!(unknown.binding_digest.is_none() && unknown.revisions.is_none());
}

#[tokio::test]
async fn private_delivery_checks_the_public_digest_again_after_the_publication_moves() {
    let gateway = service(KEY, store(NEXT));
    let signed: SignedVariant = serde_json::from_str(VARIANT).unwrap();
    let reply = gateway
        .handle(ProtectedRequest {
            bearer: Some(support::BEARER_CANARY),
            route: ProtectedRoute::Delivery(DeliveryRequest {
                binding_digest: signed.binding.binding_digest().unwrap(),
                file_id: "fixture-file".into(),
            }),
        })
        .await;
    assert_eq!(reply.status, 404);
    assert!(reply.binding_digest.is_none() && reply.revisions.is_none());
}
