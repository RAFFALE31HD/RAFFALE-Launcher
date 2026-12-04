use std::fs;

use launcher_core::{
    error::ErrorCode, install::platform::CompatibilityMode,
    modpacks::progress::ModpackOperationState,
};
use wiremock::{
    Mock, ResponseTemplate,
    matchers::{method, path},
};

#[path = "support/modpack_workflow.rs"]
mod workflow;
use workflow::{PACK_ID, Publication, Workflow, payload, publication, run};

async fn install(fixture: &Workflow) {
    let events = fixture.service.subscribe();
    let initial = fixture.install().await;
    let result = run(events, initial.operation_id).await;
    assert_eq!(
        result.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{result:?}"
    );
}

#[tokio::test]
async fn restart_repairs_a_damaged_file_using_the_installed_release_and_verified_cache() {
    let fixture = Workflow::new().await;
    install(&fixture).await;
    let prior_requests = fixture.payload_requests().await;
    let instance = fixture.instance();
    let damaged = instance.join("mods/changed.jar");
    fs::write(&damaged, b"damaged mod").unwrap();
    let world = instance.join("saves/world.dat");
    fs::create_dir_all(world.parent().unwrap()).unwrap();
    fs::write(&world, b"player world").unwrap();
    fixture.publish_v2().await;

    let service = fixture.reopened_service();
    let events = service.subscribe();
    let operation = service.repair(fixture.lease(), PACK_ID).await.unwrap();
    let result = run(events, operation.operation_id).await;
    assert_eq!(
        result.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{result:?}"
    );
    assert_eq!(fs::read(&damaged).unwrap(), payload("changed-v1.txt"));
    assert_eq!(fs::read(&world).unwrap(), b"player world");
    assert_eq!(fixture.payload_requests().await, prior_requests);
    assert_eq!(fixture.view().await.installed_version.as_deref(), Some("1"));
}

#[tokio::test]
async fn a_withdrawn_staged_update_does_not_change_the_prior_complete_instance() {
    let fixture = Workflow::new().await;
    install(&fixture).await;
    fixture.publish_v2().await;
    let instance = fixture.instance();
    let inventory = fs::read(instance.join("instance.json")).unwrap();
    let game = fs::read(instance.join("game-install.json")).unwrap();

    Mock::given(method("GET"))
        .and(path("/modpack-fixtures/changed-v2.txt"))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .mount(&fixture.downloads)
        .await;
    let events = fixture.service.subscribe();
    let operation = fixture
        .service
        .update(fixture.lease(), PACK_ID, "2", 2, CompatibilityMode::Native)
        .await
        .unwrap();
    let result = run(events, operation.operation_id).await;
    assert_eq!(result.last().unwrap().state, ModpackOperationState::Failed);
    assert!(fixture.view().await.can_resume);
    assert_eq!(fs::read(instance.join("instance.json")).unwrap(), inventory);

    publication(&fixture.fixtures.server, Publication::Withdrawn.signed(), 1).await;
    let service = fixture.reopened_service();
    let events = service.subscribe();
    let operation = service.resume(fixture.lease(), PACK_ID).await.unwrap();
    let result = run(events, operation.operation_id).await;
    assert_eq!(
        result.last().unwrap().issue.as_ref().unwrap().code,
        ErrorCode::InstallTargetUnavailable
    );
    assert_eq!(fs::read(instance.join("instance.json")).unwrap(), inventory);
    assert_eq!(fs::read(instance.join("game-install.json")).unwrap(), game);
    assert_eq!(
        fs::read(instance.join("mods/changed.jar")).unwrap(),
        payload("changed-v1.txt")
    );
    assert!(!instance.join("mods/added.jar").exists());
}

async fn interrupted_update(
    fixture: &Workflow,
) -> launcher_core::modpacks::journal::Journal<launcher_core::modpacks::diff::Action> {
    use launcher_core::{
        install::storage::Storage,
        modpacks::{
            journal::{JournalPhase, read_journal, write_journal},
            model::InventoryStatus,
            store::{read_inventory, write_inventory},
        },
    };
    use workflow::TIMEOUT;

    install(fixture).await;
    fixture.publish_v2().await;
    let config = fixture.instance().join("config/forced.properties");
    fs::write(config, b"edited before update").unwrap();
    let mut events = fixture.service.subscribe();
    let operation = fixture
        .service
        .update(fixture.lease(), PACK_ID, "2", 2, CompatibilityMode::Native)
        .await
        .unwrap();
    let proposal = tokio::time::timeout(TIMEOUT, async {
        loop {
            let next = events.recv().await.unwrap();
            assert!(next.state.active(), "{next:?}");
            if let Some(confirmation) = next.confirmation {
                return confirmation;
            }
        }
    })
    .await
    .unwrap();
    let storage = Storage::new(&fixture.root()).unwrap();
    let mut journal = read_journal(&storage, PACK_ID, |_| Ok(()))
        .unwrap()
        .unwrap();

    // Stop the live task and seed the exact persisted state of a process that stopped
    // after writing a planned new file. Signed inputs and prior identities came from
    // the normal planner while it was awaiting approval.
    fixture
        .service
        .confirm(operation.operation_id, proposal.confirmation_id, false)
        .unwrap();
    assert_eq!(
        run(events, operation.operation_id)
            .await
            .last()
            .unwrap()
            .state,
        ModpackOperationState::Cancelled
    );
    journal.phase = JournalPhase::Applying;
    let mut inventory = read_inventory(&storage, PACK_ID).unwrap().unwrap();
    journal
        .prepared_game_generation
        .clone_from(&inventory.prepared_game_generation);
    write_journal(&storage, &journal, |_| Ok(())).unwrap();
    inventory.status = InventoryStatus::Incomplete;
    write_inventory(&storage, &inventory).unwrap();
    fs::write(
        fixture.instance().join("mods/added.jar"),
        payload("added.txt"),
    )
    .unwrap();
    journal
}

#[tokio::test]
async fn withdrawal_after_a_live_write_retains_an_incomplete_recoverable_instance() {
    use launcher_core::modpacks::progress::ModpackInstanceState;

    let fixture = Workflow::new().await;
    interrupted_update(&fixture).await;
    publication(&fixture.fixtures.server, Publication::Withdrawn.signed(), 1).await;
    let service = fixture.reopened_service();
    let events = service.subscribe();
    let operation = service.resume(fixture.lease(), PACK_ID).await.unwrap();
    let terminal = run(events, operation.operation_id).await.pop().unwrap();
    assert_eq!(
        terminal.issue.unwrap().code,
        ErrorCode::InstallTargetUnavailable
    );
    let instance = fixture.instance();
    assert_eq!(
        fs::read(instance.join("mods/added.jar")).unwrap(),
        payload("added.txt")
    );
    assert_eq!(
        fs::read(instance.join("mods/changed.jar")).unwrap(),
        payload("changed-v1.txt")
    );
    assert_eq!(
        fixture.view().await.status,
        ModpackInstanceState::Incomplete
    );
    assert!(
        fixture
            .root()
            .join("modpack-work/instances/fixture-pack/journal.json")
            .exists()
    );
}

#[tokio::test]
async fn interrupted_writes_and_committed_journal_cleanup_are_idempotent() {
    use launcher_core::{
        install::storage::Storage,
        modpacks::journal::{JournalPhase, write_journal},
    };

    let fixture = Workflow::new().await;
    let mut journal = interrupted_update(&fixture).await;
    let requested = fixture.payload_requests().await;
    let service = fixture.reopened_service();
    let events = service.subscribe();
    let operation = service.resume(fixture.lease(), PACK_ID).await.unwrap();
    let terminal = run(events, operation.operation_id).await.pop().unwrap();
    assert_eq!(
        terminal.state,
        ModpackOperationState::Succeeded,
        "{terminal:?}"
    );
    assert_eq!(fixture.payload_requests().await, requested);

    let instance = fixture.instance();
    let inventory = fs::read(instance.join("instance.json")).unwrap();
    journal.phase = JournalPhase::Committed;
    journal.committed_generation = fixture.view().await.generation;
    write_journal(
        &Storage::new(&fixture.root()).unwrap(),
        &journal,
        |_| Ok(()),
    )
    .unwrap();

    let service = fixture.reopened_service();
    let events = service.subscribe();
    let operation = service.resume(fixture.lease(), PACK_ID).await.unwrap();
    let terminal = run(events, operation.operation_id).await.pop().unwrap();
    assert_eq!(
        terminal.state,
        ModpackOperationState::Succeeded,
        "{terminal:?}"
    );
    assert_eq!(fs::read(instance.join("instance.json")).unwrap(), inventory);
    assert_eq!(fixture.payload_requests().await, requested);
    assert!(
        !fixture
            .root()
            .join("modpack-work/instances/fixture-pack/journal.json")
            .exists()
    );
}

#[tokio::test]
async fn stale_baselines_and_game_generation_mismatches_stop_replay() {
    use launcher_core::{install::storage::Storage, modpacks::journal::write_journal};

    let fixture = Workflow::new().await;
    let journal = interrupted_update(&fixture).await;
    let storage = Storage::new(&fixture.root()).unwrap();
    let stale_baseline = launcher_core::modpacks::journal::Journal {
        baseline_generation: Some(10),
        ..journal.clone()
    };
    let wrong_game = launcher_core::modpacks::journal::Journal {
        prepared_game_generation: Some("a".repeat(64)),
        ..journal
    };
    for stale in [stale_baseline, wrong_game] {
        write_journal(&storage, &stale, |_| Ok(())).unwrap();
        let service = fixture.reopened_service();
        let events = service.subscribe();
        let operation = service.resume(fixture.lease(), PACK_ID).await.unwrap();
        let terminal = run(events, operation.operation_id).await.pop().unwrap();
        assert_eq!(
            terminal.issue.unwrap().code,
            ErrorCode::InstallTargetChanged
        );
        assert_eq!(
            fs::read(fixture.instance().join("mods/changed.jar")).unwrap(),
            payload("changed-v1.txt")
        );
    }
}

#[tokio::test]
async fn replay_requires_fresh_confirmation_for_a_config_edited_after_interruption() {
    let fixture = Workflow::new().await;
    interrupted_update(&fixture).await;
    let config = fixture.instance().join("config/forced.properties");
    fs::write(&config, b"edited after disruption").unwrap();
    let service = fixture.reopened_service();
    let mut events = service.subscribe();
    let operation = service.resume(fixture.lease(), PACK_ID).await.unwrap();
    let proposal = tokio::time::timeout(workflow::TIMEOUT, async {
        loop {
            let next = events.recv().await.unwrap();
            assert!(next.state.active(), "{next:?}");
            if let Some(proposal) = next.confirmation {
                return proposal;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(proposal.affected_paths, ["config/forced.properties"]);
    assert_eq!(fs::read(&config).unwrap(), b"edited after disruption");
    service
        .confirm(operation.operation_id, proposal.confirmation_id, true)
        .unwrap();
    let terminal = run(events, operation.operation_id).await.pop().unwrap();
    assert_eq!(
        terminal.state,
        ModpackOperationState::Succeeded,
        "{terminal:?}"
    );
    assert_eq!(fs::read(config).unwrap(), payload("forced-v2.txt"));
}

#[tokio::test]
async fn a_signed_withdrawal_during_active_update_staging_preserves_the_complete_release() {
    let fixture = Workflow::new().await;
    install(&fixture).await;
    fixture.publish_v2().await;
    let instance = fixture.instance();
    let config = instance.join("config/forced.properties");
    fs::write(&config, b"edited before approval").unwrap();
    let original = fs::read(instance.join("instance.json")).unwrap();
    let mut events = fixture.service.subscribe();
    let operation = fixture
        .service
        .update(fixture.lease(), PACK_ID, "2", 2, CompatibilityMode::Native)
        .await
        .unwrap();
    let proposal = tokio::time::timeout(workflow::TIMEOUT, async {
        loop {
            let next = events.recv().await.unwrap();
            assert!(next.state.active(), "{next:?}");
            if let Some(proposal) = next.confirmation {
                return proposal;
            }
        }
    })
    .await
    .unwrap();

    publication(&fixture.fixtures.server, Publication::Withdrawn.signed(), 1).await;
    assert_eq!(
        fixture.catalog.refresh().await.publication_revision,
        Some(3)
    );
    fixture
        .service
        .confirm(operation.operation_id, proposal.confirmation_id, true)
        .unwrap();
    let terminal = run(events, operation.operation_id).await.pop().unwrap();
    assert_eq!(
        terminal.issue.unwrap().code,
        ErrorCode::InstallTargetUnavailable
    );
    assert_eq!(fs::read(&config).unwrap(), b"edited before approval");
    assert_eq!(fs::read(instance.join("instance.json")).unwrap(), original);
    assert!(!instance.join("mods/added.jar").exists());
}

#[tokio::test]
async fn a_signed_withdrawal_between_live_writes_stops_the_same_active_update() {
    use launcher_core::modpacks::progress::ModpackInstanceState;
    use workflow::response;

    let fixture = Workflow::new().await;
    install(&fixture).await;
    fixture.publish_v2().await;
    let instance = fixture.instance();
    let first_mutation = instance.join("config/dropped.properties");
    assert!(first_mutation.is_file());

    let current = Publication::V2.signed();
    let withdrawn = Publication::Withdrawn.signed();
    for (route, before, after) in [
        ("/catalog.json", current.catalog, withdrawn.catalog),
        (
            "/catalog.json.minisig",
            current.signature,
            withdrawn.signature,
        ),
    ] {
        let first_mutation = first_mutation.clone();
        response(
            &fixture.fixtures.server,
            route,
            move |_: &wiremock::Request| {
                let body = if first_mutation.exists() {
                    before
                } else {
                    after
                };
                ResponseTemplate::new(200).set_body_bytes(body)
            },
            1,
        )
        .await;
    }

    let events = fixture.service.subscribe();
    let operation = fixture
        .service
        .update(fixture.lease(), PACK_ID, "2", 2, CompatibilityMode::Native)
        .await
        .unwrap();
    let terminal = run(events, operation.operation_id).await.pop().unwrap();
    assert_eq!(
        terminal.issue.unwrap().code,
        ErrorCode::InstallTargetUnavailable
    );
    assert!(!first_mutation.exists());
    assert!(!instance.join("mods/added.jar").exists());
    assert_eq!(
        fs::read(instance.join("mods/changed.jar")).unwrap(),
        payload("changed-v1.txt")
    );
    assert_eq!(
        fixture.view().await.status,
        ModpackInstanceState::Incomplete
    );
    assert!(
        fixture
            .root()
            .join("modpack-work/instances/fixture-pack/journal.json")
            .exists()
    );
}
