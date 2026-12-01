#[path = "support/catalog.rs"]
mod support;

use launcher_core::catalog::CatalogFreshness;
use wiremock::MockServer;

#[tokio::test]
async fn restarts_from_a_verified_pair_and_rejects_corrupt_cache() {
    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    support::publication(&server, "baseline", 5).await;
    let running = support::service(&server, folder.path());
    assert_eq!(running.refresh().await.publication_revision, Some(1));
    let restarted = support::service(&server, folder.path());
    assert_eq!(restarted.get().await.freshness, CatalogFreshness::Cached);
    let path = folder.path().join("cache/catalog/publication.json");
    let mut cache: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    cache["signature"] = serde_json::json!("bad");
    std::fs::write(&path, serde_json::to_vec(&cache).unwrap()).unwrap();
    assert_eq!(
        support::service(&server, folder.path()).get().await.cards,
        Vec::new()
    );
}
