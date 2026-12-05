use std::{collections::BTreeMap, fs, sync::mpsc};

use launcher_core::{
    error::ErrorCode,
    ipc_types::LocalState,
    modpacks::progress::{ModpackInstanceState, ModpackOperationState, ModpackPhase},
};
use sha2::{Digest as _, Sha512};
use tokio::sync::oneshot;
use wiremock::{
    Mock, ResponseTemplate,
    matchers::{method, path},
};

#[path = "support/modpack_workflow.rs"]
mod workflow;
use workflow::{
    GAME_INDEX, PACK_ID, Publication, TIMEOUT, Workflow, fixture as fixture_bytes, payload,
    publication, response, run,
};

#[tokio::test]
async fn initial_install_pins_exact_target_and_publishes_only_after_game_and_pack_are_ready() {
    let fixture = Workflow::new().await;
    let sibling = fixture.root().join("instances/other-pack/saves/world");
    fs::create_dir_all(sibling.parent().unwrap()).unwrap();
    fs::write(&sibling, b"other instance").unwrap();

    for (version, revision) in [("2", 1), ("1", 2)] {
        assert_eq!(
            fixture
                .service
                .install(
                    fixture.lease(),
                    PACK_ID,
                    version,
                    revision,
                    launcher_core::install::platform::CompatibilityMode::Native
                )
                .await
                .unwrap_err()
                .code,
            ErrorCode::InstallTargetChanged,
        );
    }
    assert!(!fixture.instance().exists());
    assert_eq!(fixture.payload_requests().await, Vec::<String>::new());

    let events = fixture.service.subscribe();
    let initial = fixture.install().await;
    assert_eq!(initial.phase, ModpackPhase::Planning);
    assert_eq!(initial.state, ModpackOperationState::Running);
    let progress = run(events, initial.operation_id).await;
    assert_eq!(
        progress.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{progress:?}"
    );
    let phase = |phase| {
        progress
            .iter()
            .position(|event| event.phase == phase)
            .unwrap()
    };
    assert!(phase(ModpackPhase::Acquiring) < phase(ModpackPhase::PreparingGame));
    assert!(phase(ModpackPhase::PreparingGame) < phase(ModpackPhase::Applying));

    let expected: BTreeMap<String, String> =
        serde_json::from_slice(&fixture_bytes("expected-v1.json")).unwrap();
    for (relative, source) in expected {
        assert_eq!(
            fs::read(fixture.instance().join(relative)).unwrap(),
            payload(&source)
        );
    }
    for excluded in [
        "mods/server.jar",
        "config/server.properties",
        "shaderpacks/optional.zip",
    ] {
        assert!(!fixture.instance().join(excluded).exists());
    }
    assert!(fixture.instance().join("game-install.json").is_file());
    assert_eq!(fs::read(sibling).unwrap(), b"other instance");
    assert!(!fixture.root().join("instances/other-pack/mods").exists());
    assert_eq!(fixture.view().await.status, ModpackInstanceState::Complete);
    assert_eq!(fixture.view().await.installed_version.as_deref(), Some("1"));
    assert_eq!(
        fixture.catalog.get().await.cards[0].local_state,
        LocalState::UpToDate
    );
}

#[tokio::test]
async fn failed_game_preparation_never_reports_complete_and_resume_reuses_staged_payloads() {
    let fixture = Workflow::new().await;
    Mock::given(method("GET"))
        .and(path(GAME_INDEX))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&fixture.downloads)
        .await;

    let events = fixture.service.subscribe();
    let initial = fixture.install().await;
    let progress = run(events, initial.operation_id).await;
    assert_eq!(
        progress.last().unwrap().state,
        ModpackOperationState::Failed,
        "{progress:?}"
    );
    let view = fixture.view().await;
    assert_eq!(view.status, ModpackInstanceState::Incomplete);
    assert!(view.installed_version.is_none());
    assert!(view.can_resume);
    assert_ne!(
        fixture.catalog.get().await.cards[0].local_state,
        LocalState::UpToDate
    );
    assert!(!fixture.instance().join("mods/stable.jar").exists());

    let before = fixture.payload_requests().await;
    assert_ne!(before, Vec::<String>::new());
    let events = fixture.service.subscribe();
    let initial = fixture
        .service
        .resume(fixture.lease(), PACK_ID)
        .await
        .unwrap();
    let progress = run(events, initial.operation_id).await;
    assert_eq!(
        progress.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{progress:?}"
    );
    assert_eq!(fixture.payload_requests().await, before);
    assert_eq!(fixture.view().await.installed_version.as_deref(), Some("1"));
}

#[tokio::test]
async fn withdrawal_while_finishing_staging_prevents_all_live_writes() {
    let fixture = Workflow::new().await;
    let (arrived_tx, arrived_rx) = oneshot::channel();
    let arrived = std::sync::Mutex::new(Some(arrived_tx));
    let (release_tx, release_rx) = mpsc::channel();
    let release = std::sync::Mutex::new(release_rx);
    let body = payload("stable.txt");
    let blob = launcher_core::install::model::hex(&Sha512::digest(&body));

    response(
        &fixture.downloads,
        "/modpack-fixtures/stable.txt",
        move |_: &wiremock::Request| {
            if let Some(arrived) = arrived.lock().unwrap().take() {
                let _ = arrived.send(());
                if release.lock().unwrap().recv_timeout(TIMEOUT).is_err() {
                    return ResponseTemplate::new(503);
                }
            }
            ResponseTemplate::new(200).set_body_bytes(body.clone())
        },
        1,
    )
    .await;

    let events = fixture.service.subscribe();
    let initial = fixture.install().await;
    tokio::time::timeout(TIMEOUT, arrived_rx)
        .await
        .unwrap()
        .unwrap();
    assert!(!fixture.instance().exists());
    publication(&fixture.fixtures.server, Publication::Withdrawn.signed(), 1).await;
    let withdrawn = fixture.catalog.refresh().await;
    assert_eq!(withdrawn.publication_revision, Some(3));
    assert_eq!(withdrawn.cards, []);
    release_tx.send(()).unwrap();

    let progress = run(events, initial.operation_id).await;
    assert_eq!(
        progress.last().unwrap().state,
        ModpackOperationState::Failed,
        "{progress:?}"
    );
    assert!(progress.iter().all(|event| matches!(
        event.phase,
        ModpackPhase::Planning | ModpackPhase::Acquiring
    )));
    assert!(fixture.root().join("cache/files").join(blob).is_file());
    assert!(!fixture.instance().exists());
    assert_ne!(fixture.view().await.status, ModpackInstanceState::Complete);
}
