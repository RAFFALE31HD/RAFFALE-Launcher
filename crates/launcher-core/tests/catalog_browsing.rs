#[path = "support/catalog.rs"]
mod support;

use launcher_core::catalog::CatalogFreshness;
use wiremock::MockServer;

#[tokio::test]
async fn browses_the_signed_fixture_and_updates_without_payload_downloads() {
    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    support::publication(&server, "baseline", 5).await;
    assert_eq!(service.get().await.cards, Vec::new());
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
    let current = service.refresh().await;
    assert_eq!(current.freshness, CatalogFreshness::Fresh);
    assert_eq!(
        current
            .cards
            .iter()
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>(),
        ["fabric", "forge", "neoforge"]
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
    assert_eq!(service.cover("forge", 1).await.unwrap().len(), 0);
    support::publication(&server, "changed", 4).await;
    assert_eq!(service.refresh().await.cards[2].id, "new-pack");
    support::publication(&server, "empty", 3).await;
    let empty = service.refresh().await;
    assert_eq!(empty.cards, Vec::new());
    assert_eq!(empty.publication_revision, Some(3));
}

#[tokio::test]
async fn only_verified_covers_are_served_and_old_publications_are_refused() {
    use launcher_core::error::ErrorCode;

    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    let doc: serde_json::Value =
        serde_json::from_slice(&support::fixture("baseline.json")).unwrap();
    let url: url::Url = doc["packs"][0]["image"]["url"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    support::publication(&server, "baseline", 5).await;
    support::response(&server, url.path(), b"invalid".to_vec(), 5).await;
    service.refresh().await;
    assert_eq!(service.cover("fabric", 1).await.unwrap(), Vec::<u8>::new());
    support::response(&server, url.path(), support::fixture("cover.png"), 4).await;
    assert!(
        service
            .cover("fabric", 1)
            .await
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    let checked = server.received_requests().await.unwrap().len();
    service.cover("fabric", 1).await.unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), checked);
    support::publication(&server, "changed", 4).await;
    service.refresh().await;
    assert_eq!(
        service.cover("fabric", 1).await.unwrap_err().code,
        ErrorCode::CatalogPublicationChanged
    );
}

#[tokio::test]
async fn local_projection_tracks_the_ready_root_without_touching_a_withdrawn_instance() {
    use launcher_core::catalog::LocalState;

    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let moved = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    let instance = folder.path().join("instances/forge");
    let new_instance = moved.path().join("instances/forge");
    for (path, version) in [(&instance, "1"), (&new_instance, "different")] {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(
            path.join("instance.json"),
            serde_json::to_vec(&serde_json::json!({
                "schemaVersion":1, "packId":"forge", "installedVersion":version, "status":"complete"
            }))
            .unwrap(),
        )
        .unwrap();
    }
    support::publication(&server, "baseline", 5).await;
    assert_eq!(
        service.refresh().await.cards[1].local_state,
        LocalState::UpToDate
    );
    service.observe_data_root(|| None).await;
    assert_eq!(
        service.get().await.cards[1].local_state,
        LocalState::Unavailable
    );
    service
        .observe_data_root(|| Some(moved.path().to_owned()))
        .await;
    assert_eq!(
        service.get().await.cards[1].local_state,
        LocalState::UpdateAvailable
    );
    support::publication(&server, "changed", 4).await;
    let cards = service.refresh().await.cards;
    assert!(cards.iter().all(|card| card.id != "forge"));
    assert!(instance.join("instance.json").is_file());
    assert!(new_instance.join("instance.json").is_file());
}
