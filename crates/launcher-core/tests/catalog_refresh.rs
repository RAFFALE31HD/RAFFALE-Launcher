#[path = "support/catalog.rs"]
mod support;

use launcher_core::{catalog::CatalogFreshness, error::ErrorCode};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path},
};

#[tokio::test]
async fn verifies_conditional_responses_before_confirming_freshness() {
    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    support::publication(&server, "baseline", 5).await;
    Mock::given(method("GET"))
        .and(path("/catalog.json"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"baseline\"")
                .set_body_bytes(support::fixture("baseline.json")),
        )
        .with_priority(4)
        .mount(&server)
        .await;
    assert_eq!(service.refresh().await.freshness, CatalogFreshness::Fresh);
    Mock::given(method("GET"))
        .and(path("/catalog.json"))
        .and(header("if-none-match", "\"baseline\""))
        .respond_with(ResponseTemplate::new(304).insert_header("etag", "W/\"baseline\""))
        .with_priority(3)
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(service.refresh().await.freshness, CatalogFreshness::Fresh);
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/catalog.json"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(5)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/catalog.json"))
        .and(header("if-none-match", "\"baseline\""))
        .respond_with(ResponseTemplate::new(304).insert_header("etag", "\"conflict\""))
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    let view = service.refresh().await;
    assert_eq!(view.freshness, CatalogFreshness::Cached);
    assert_eq!(view.publication_revision, Some(1));
    assert_eq!(view.issue.unwrap().code, ErrorCode::CatalogUnreachable);
}

#[tokio::test]
async fn rejects_tamper_future_and_rollback_without_replacing_the_verified_cache() {
    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    support::publication(&server, "baseline", 9).await;
    assert_eq!(service.refresh().await.publication_revision, Some(1));

    let mut altered = support::fixture("baseline.json");
    altered[0] ^= 1;
    support::response(&server, "/catalog.json", altered, 8).await;
    let tampered = service.refresh().await;
    assert_eq!(
        tampered.issue.unwrap().code,
        ErrorCode::CatalogSignatureInvalid
    );
    assert_eq!(tampered.cards.len(), 3);

    support::publication(&server, "future", 7).await;
    let issue = service.refresh().await.issue.unwrap();
    assert_eq!(issue.code, ErrorCode::CatalogSchemaUnsupported);
    assert_eq!(issue.params["direction"], "newer");

    support::publication(&server, "changed", 6).await;
    assert_eq!(service.refresh().await.publication_revision, Some(2));
    support::publication(&server, "baseline", 5).await;
    assert_eq!(
        service.refresh().await.issue.unwrap().code,
        ErrorCode::CatalogRevisionConflict
    );
    assert_eq!(
        support::service(&server, folder.path())
            .get()
            .await
            .publication_revision,
        Some(2)
    );
}

#[tokio::test]
async fn concurrent_refreshes_join_one_signed_publication_request() {
    use std::time::Duration;

    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    Mock::given(method("GET"))
        .and(path("/catalog.json"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(80))
                .set_body_bytes(support::fixture("baseline.json")),
        )
        .expect(1)
        .mount(&server)
        .await;
    support::response(
        &server,
        "/catalog.json.minisig",
        support::fixture("baseline.json.minisig"),
        4,
    )
    .await;
    let (first, second) = tokio::join!(service.refresh(), service.refresh());
    assert_eq!(first, second);
    assert_eq!(first.publication_revision, Some(1));
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}
