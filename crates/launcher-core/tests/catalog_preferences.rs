#[path = "support/catalog.rs"]
mod support;

use launcher_core::error::ErrorCode;
use wiremock::MockServer;

#[tokio::test]
async fn updates_only_optional_client_items_and_reopens_the_saved_choice() {
    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    support::publication(&server, "baseline", 5).await;
    support::response(
        &server,
        "/packs/fabric/1.json",
        support::fixture("fabric-1.json"),
        5,
    )
    .await;
    service.refresh().await;
    let options = service.options("fabric", 1).await.unwrap();
    assert!(options.items[0].enabled);
    let item = &options.items[0].item_id;
    assert!(
        !service
            .set_optional("fabric", 1, item, false)
            .await
            .unwrap()
            .items[0]
            .enabled
    );
    assert_eq!(
        service
            .set_optional("fabric", 1, "required", false)
            .await
            .unwrap_err()
            .code,
        ErrorCode::CatalogOptionInvalid
    );
    let reopened = support::service(&server, folder.path());
    assert!(!reopened.options("fabric", 1).await.unwrap().items[0].enabled);
    assert_eq!(
        reopened
            .set_optional("fabric", 2, item, true)
            .await
            .unwrap_err()
            .code,
        ErrorCode::CatalogPublicationChanged
    );
}

#[tokio::test]
async fn retains_the_path_choice_across_releases_and_preserves_a_failed_write() {
    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    support::publication(&server, "baseline", 5).await;
    support::response(
        &server,
        "/packs/fabric/1.json",
        support::fixture("fabric-1.json"),
        5,
    )
    .await;
    support::response(
        &server,
        "/packs/fabric/2.json",
        support::fixture("fabric-2.json"),
        5,
    )
    .await;
    service.refresh().await;
    let item = service.options("fabric", 1).await.unwrap().items[0]
        .item_id
        .clone();
    service
        .set_optional("fabric", 1, &item, false)
        .await
        .unwrap();
    support::publication(&server, "changed", 4).await;
    service.refresh().await;
    assert!(service.options("fabric", 1).await.is_err());
    assert!(!service.options("fabric", 2).await.unwrap().items[0].enabled);

    let preferences = folder.path().join("modpack-preferences.json");
    let backup = folder.path().join("choices-backup.json");
    std::fs::rename(&preferences, &backup).unwrap();
    std::fs::create_dir(&preferences).unwrap();
    let failure = service
        .set_optional("fabric", 2, &item, true)
        .await
        .unwrap_err();
    assert_eq!(failure.code, ErrorCode::CatalogPreferencesUnavailable);
    std::fs::remove_dir(&preferences).unwrap();
    std::fs::rename(&backup, &preferences).unwrap();
    assert!(!service.options("fabric", 2).await.unwrap().items[0].enabled);
}
