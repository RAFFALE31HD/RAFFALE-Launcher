use std::fs;

use launcher_core::{
    error::ErrorCode,
    install::storage::Storage,
    modpacks::{model::InventoryStatus, progress::ModpackOperationState, store},
};

#[path = "support/modpack_workflow.rs"]
mod workflow;
use workflow::{PACK_ID, Workflow, run};

#[tokio::test]
async fn launch_keeps_the_installed_release_and_checks_its_active_files() {
    let fixture = Workflow::new().await;
    let events = fixture.service.subscribe();
    let started = fixture.install().await;
    let updates = run(events, started.operation_id).await;
    assert_eq!(
        updates.last().unwrap().state,
        ModpackOperationState::Succeeded
    );
    let guard = fixture
        .service
        .admit_launch(fixture.lease(), PACK_ID)
        .unwrap();
    let generation = fixture.view().await.generation.unwrap();
    fixture.publish_v2().await;
    let verified = fixture
        .service
        .verify_launch(&guard, generation)
        .await
        .unwrap();
    assert_eq!(verified.release.version(), "1");
    // A failed refresh leaves the last accepted signed publication authoritative.
    fixture.fixtures.server.reset().await;
    assert_eq!(
        fixture
            .service
            .verify_launch(&guard, generation)
            .await
            .unwrap()
            .release
            .version(),
        "1"
    );

    let storage = Storage::new(&fixture.root()).unwrap();
    let original = store::read_inventory(&storage, PACK_ID).unwrap().unwrap();
    let mut inventory = original.clone();
    let config = inventory
        .entries
        .iter()
        .find(|file| file.path.starts_with("config/"))
        .unwrap();
    fs::write(fixture.instance().join(&config.path), b"player edit").unwrap();
    fixture
        .service
        .verify_launch(&guard, generation)
        .await
        .unwrap();

    inventory.status = InventoryStatus::Incomplete;
    store::write_inventory(&storage, &inventory).unwrap();
    assert_eq!(
        fixture
            .service
            .verify_launch(&guard, generation)
            .await
            .unwrap_err()
            .code,
        ErrorCode::InstallTargetUnavailable
    );

    inventory = original.clone();
    inventory.release_evidence = None;
    store::write_inventory(&storage, &inventory).unwrap();
    assert_eq!(
        fixture
            .service
            .verify_launch(&guard, generation)
            .await
            .unwrap_err()
            .code,
        ErrorCode::InstallTargetUnavailable
    );

    inventory = original.clone();
    inventory.prepared_game_generation = Some("0".repeat(64));
    store::write_inventory(&storage, &inventory).unwrap();
    assert_eq!(
        fixture
            .service
            .verify_launch(&guard, generation)
            .await
            .unwrap_err()
            .code,
        ErrorCode::InstallTargetChanged
    );

    store::write_inventory(&storage, &original).unwrap();
    let required_mod = original
        .entries
        .iter()
        .find(|file| !file.optional && file.path.starts_with("mods/"))
        .unwrap();
    fs::write(fixture.instance().join(&required_mod.path), b"damaged mod").unwrap();
    assert_eq!(
        fixture
            .service
            .verify_launch(&guard, generation)
            .await
            .unwrap_err()
            .code,
        ErrorCode::InstallIntegrityFailed
    );
}
