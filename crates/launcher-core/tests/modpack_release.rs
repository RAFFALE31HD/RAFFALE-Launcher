#[path = "support/catalog.rs"]
mod support;

use std::fs;

use launcher_core::{
    catalog::{CatalogEvent, CatalogService, CatalogSource, LocalState},
    error::ErrorCode,
};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

#[tokio::test]
async fn pins_exact_signed_bytes_and_reloads_with_configured_trust_offline() {
    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let catalog = support::service(&server, root.path());
    support::publication(&server, "baseline", 5).await;
    support::response(
        &server,
        "/packs/fabric/1.json",
        support::fixture("fabric-1.json"),
        5,
    )
    .await;
    catalog.refresh().await;

    for (revision, version) in [(2, "1"), (1, "2")] {
        assert_eq!(
            catalog
                .pin_release("fabric", revision, version)
                .await
                .unwrap_err()
                .code,
            ErrorCode::CatalogPublicationChanged
        );
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
    catalog.options("fabric", 1).await.unwrap();
    let pinned = catalog.pin_release("fabric", 1, "1").await.unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
    assert_eq!(pinned.pack_id(), "fabric");
    assert_eq!(pinned.version(), "1");
    assert_eq!(pinned.catalog_revision(), 1);
    assert_eq!(pinned.manifest_bytes(), support::fixture("fabric-1.json"));
    assert_eq!(pinned.catalog_bytes(), support::fixture("baseline.json"));
    assert_eq!(
        pinned.catalog_signature(),
        support::fixture("baseline.json.minisig")
    );
    let id = pinned.persist(root.path()).unwrap();
    assert_eq!(pinned.persist(root.path()).unwrap(), id);

    support::publication(&server, "changed", 4).await;
    catalog.refresh().await;
    let restarted = support::service(&server, root.path());
    let request_count = server.received_requests().await.unwrap().len();
    let loaded = restarted
        .load_release_evidence(root.path(), &id)
        .await
        .unwrap();
    assert_eq!(loaded.manifest().version, "1");
    assert_eq!(loaded.catalog_revision(), 1);
    assert_eq!(loaded.manifest_digest(), pinned.manifest_digest());
    assert_eq!(loaded.manifest_bytes(), pinned.manifest_bytes());
    assert_eq!(loaded.catalog_bytes(), pinned.catalog_bytes());
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        request_count
    );

    let wrong_key = String::from_utf8(support::fixture("different.pub")).unwrap();
    let untrusted = CatalogService::new(
        CatalogSource::fixture(support::ORIGIN, &wrong_key, server.uri().parse().unwrap()),
        root.path().to_owned(),
        Some(root.path().to_owned()),
    );
    assert_eq!(
        untrusted
            .load_release_evidence(root.path(), &id)
            .await
            .unwrap_err()
            .code,
        ErrorCode::CatalogSignatureInvalid
    );

    let path = root
        .path()
        .join("modpack-work/releases")
        .join(format!("{id}.json"));
    let mut stored = fs::read(&path).unwrap();
    stored.push(b' ');
    fs::write(path, stored).unwrap();
    assert_eq!(
        restarted
            .load_release_evidence(root.path(), &id)
            .await
            .unwrap_err()
            .code,
        ErrorCode::InstallIntegrityFailed
    );
}

#[tokio::test]
async fn distinguishes_supersession_withdrawal_and_failed_refresh() {
    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let catalog = support::service(&server, root.path());
    support::publication(&server, "baseline", 5).await;
    for pack in ["fabric", "forge"] {
        support::response(
            &server,
            &format!("/packs/{pack}/1.json"),
            support::fixture(&format!("{pack}-1.json")),
            5,
        )
        .await;
    }
    catalog.refresh().await;
    let fabric = catalog.pin_release("fabric", 1, "1").await.unwrap();
    let forge = catalog.pin_release("forge", 1, "1").await.unwrap();

    support::publication(&server, "changed", 4).await;
    catalog.check_eligible(&fabric).await.unwrap();
    assert_eq!(fabric.manifest().version, "1");
    assert_eq!(
        catalog.check_eligible(&forge).await.unwrap_err().code,
        ErrorCode::InstallTargetUnavailable
    );

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/catalog.json"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    assert_eq!(
        catalog.check_eligible(&fabric).await.unwrap_err().code,
        ErrorCode::CatalogUnreachable
    );
    assert_eq!(
        catalog.check_eligible(&forge).await.unwrap_err().code,
        ErrorCode::InstallTargetUnavailable
    );

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/catalog.json"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    assert_eq!(
        catalog.check_eligible(&fabric).await.unwrap_err().code,
        ErrorCode::InstallTargetUnavailable
    );
}

#[cfg(unix)]
#[tokio::test]
async fn rejects_redirected_evidence_storage() {
    use std::os::unix::fs::symlink;

    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let catalog = support::service(&server, root.path());
    support::publication(&server, "baseline", 5).await;
    support::response(
        &server,
        "/packs/fabric/1.json",
        support::fixture("fabric-1.json"),
        5,
    )
    .await;
    catalog.refresh().await;
    let pinned = catalog.pin_release("fabric", 1, "1").await.unwrap();
    let id = pinned.persist(outside.path()).unwrap();
    symlink(
        outside.path().join("modpack-work"),
        root.path().join("modpack-work"),
    )
    .unwrap();
    assert_eq!(
        pinned.persist(root.path()).unwrap_err().code,
        ErrorCode::InstallDataUnavailable
    );
    assert_eq!(
        catalog
            .load_release_evidence(root.path(), &id)
            .await
            .unwrap_err()
            .code,
        ErrorCode::InstallDataUnavailable
    );
}

#[tokio::test]
async fn invalidates_local_cards_without_fetching_a_publication() {
    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let catalog = support::service(&server, root.path());
    support::publication(&server, "baseline", 5).await;
    let before = catalog.refresh().await;
    assert_eq!(before.cards[0].local_state, LocalState::NotInstalled);
    let mut events = catalog.subscribe();
    let instance = root.path().join("instances/fabric");
    fs::create_dir_all(&instance).unwrap();
    fs::write(
        instance.join("instance.json"),
        br#"{"schemaVersion":1,"packId":"fabric","installedVersion":"1","status":"complete"}"#,
    )
    .unwrap();

    catalog.invalidate_local_projection().await;
    let after = catalog.get().await;
    assert_eq!(after.publication_revision, before.publication_revision);
    assert_eq!(after.cards[0].local_state, LocalState::UpToDate);
    assert!(after.snapshot_revision > before.snapshot_revision);
    let CatalogEvent::Changed(event) = events.try_recv().unwrap() else {
        panic!("expected catalog invalidation");
    };
    assert_eq!(event.snapshot_revision, after.snapshot_revision);
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}
