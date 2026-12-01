#[path = "support/catalog.rs"]
mod support;

use launcher_core::error::ErrorCode;
use wiremock::MockServer;

#[tokio::test]
async fn checks_signed_pack_binding_on_manifest_cache_hits() {
    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    support::publication(&server, "alias", 5).await;
    support::response(
        &server,
        "/packs/fabric/1.json",
        support::fixture("fabric-1.json"),
        5,
    )
    .await;
    assert_eq!(service.refresh().await.publication_revision, Some(7));
    let options = service.options("fabric", 7).await.unwrap();
    assert_eq!(options.items.len(), 1);
    assert_eq!(
        service.options("alias", 7).await.unwrap_err().code,
        ErrorCode::ManifestIdentityMismatch
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn rejects_only_the_affected_release_and_sends_no_payload_request() {
    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    support::publication(&server, "bad-releases", 5).await;
    for id in ["future-pack", "invalid-pack", "restricted-pack"] {
        support::response(
            &server,
            &format!("/packs/{id}/1.json"),
            support::fixture(&format!("{id}-1.json")),
            5,
        )
        .await;
    }
    assert_eq!(service.refresh().await.cards.len(), 3);
    for (id, expected) in [
        ("future-pack", ErrorCode::ManifestSchemaUnsupported),
        ("invalid-pack", ErrorCode::ManifestHashMissing),
        ("restricted-pack", ErrorCode::ManifestRestrictedContent),
    ] {
        assert_eq!(service.options(id, 5).await.unwrap_err().code, expected);
    }
    assert_eq!(service.get().await.cards.len(), 3);
    assert_eq!(server.received_requests().await.unwrap().len(), 5);
}
