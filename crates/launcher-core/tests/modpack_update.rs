use std::{collections::BTreeMap, fs};

use launcher_core::{
    error::ErrorCode,
    ipc_types::LocalState,
    modpacks::progress::{ModpackInstanceState, ModpackOperationState},
};

#[path = "support/modpack_workflow.rs"]
mod workflow;
use workflow::{PACK_ID, Workflow, fixture as fixture_bytes, payload, run};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end differential and preservation assertions"
)]
async fn update_transfers_only_changed_content_and_preserves_player_files_and_optional_choice() {
    let fixture = Workflow::new().await;
    install_initial(&fixture).await;

    let optional_view = fixture
        .service
        .options(&fixture.root(), PACK_ID)
        .await
        .unwrap();
    let option = optional_view
        .items
        .iter()
        .find(|option| option.display_path == "mods/optional.jar")
        .unwrap();
    assert!(option.enabled);
    let events = fixture.service.subscribe();
    let initial = fixture
        .service
        .set_optional(
            fixture.lease(),
            PACK_ID,
            optional_view.generation,
            &option.option_id,
            false,
        )
        .await
        .unwrap();
    let progress = run(events, initial.operation_id).await;
    assert_eq!(
        progress.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{progress:?}"
    );
    assert!(!fixture.instance().join("mods/optional.jar").exists());

    let player_files = [
        ("saves/my-world/level.dat", b"player world".as_slice()),
        ("screenshots/player.png", b"player screenshot".as_slice()),
        ("options.txt", b"player settings".as_slice()),
        ("mods/custom.jar", b"player-added mod".as_slice()),
        ("mods/custom/other.jar", b"player custom folder".as_slice()),
    ];
    for (relative, bytes) in player_files {
        let path = fixture.instance().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    let version_one = fixture.view().await;
    fixture.publish_v2().await;
    assert_eq!(
        fixture.catalog.get().await.cards[0].local_state,
        LocalState::UpdateAvailable
    );
    let prior_requests = fixture.payload_requests().await;
    let events = fixture.service.subscribe();
    let initial = fixture
        .service
        .update(
            fixture.lease(),
            PACK_ID,
            "2",
            2,
            launcher_core::install::platform::CompatibilityMode::Native,
        )
        .await
        .unwrap();
    let progress = run(events, initial.operation_id).await;
    assert_eq!(
        progress.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{progress:?}"
    );

    let mut new_requests = fixture.payload_requests().await;
    for request in prior_requests {
        let index = new_requests.binary_search(&request).unwrap();
        new_requests.remove(index);
    }
    assert_eq!(
        new_requests,
        ["added.txt", "changed-v2.txt", "overrides-v2.zip"]
    );
    let expected: BTreeMap<String, String> =
        serde_json::from_slice(&fixture_bytes("expected-v2.json")).unwrap();
    for (relative, source) in expected {
        if relative != "mods/optional.jar" {
            assert_eq!(
                fs::read(fixture.instance().join(relative)).unwrap(),
                payload(&source)
            );
        }
    }
    for removed in [
        "mods/retired.jar",
        "config/dropped.properties",
        "mods/optional.jar",
    ] {
        assert!(!fixture.instance().join(removed).exists());
    }
    for (relative, bytes) in player_files {
        assert_eq!(fs::read(fixture.instance().join(relative)).unwrap(), bytes);
    }
    let version_two = fixture.view().await;
    assert_eq!(version_two.status, ModpackInstanceState::Complete);
    assert!(version_two.generation.unwrap() > version_one.generation.unwrap());
    assert_eq!(version_two.installed_version.as_deref(), Some("2"));
    let options = fixture
        .service
        .options(&fixture.root(), PACK_ID)
        .await
        .unwrap();
    assert!(
        !options
            .items
            .iter()
            .find(|item| item.option_id == option.option_id)
            .unwrap()
            .enabled
    );
    assert_eq!(
        fixture.catalog.get().await.cards[0].local_state,
        LocalState::UpToDate
    );
}

#[tokio::test]
async fn update_conflict_preserves_unmanaged_bytes_and_prior_complete_version() {
    let fixture = Workflow::new().await;
    install_initial(&fixture).await;
    let path = fixture.instance().join("mods/added.jar");
    fs::write(&path, payload("added.txt")).unwrap();
    let inventory = fixture.instance().join("instance.json");
    let original_inventory = fs::read(&inventory).unwrap();
    let game_record = fixture.instance().join("game-install.json");
    let original_game_record = fs::read(&game_record).unwrap();

    fixture.publish_v2().await;
    let prior_requests = fixture.payload_requests().await;
    let events = fixture.service.subscribe();
    let initial = fixture
        .service
        .update(
            fixture.lease(),
            PACK_ID,
            "2",
            2,
            launcher_core::install::platform::CompatibilityMode::Native,
        )
        .await
        .unwrap();
    let progress = run(events, initial.operation_id).await;
    let terminal = progress.last().unwrap();
    assert_eq!(
        terminal.state,
        ModpackOperationState::Failed,
        "{progress:?}"
    );
    assert_eq!(
        terminal.issue.as_ref().unwrap().code,
        ErrorCode::ModpackUnmanagedConflict
    );
    assert_eq!(fixture.payload_requests().await, prior_requests);
    assert_eq!(fs::read(path).unwrap(), payload("added.txt"));
    assert_eq!(fs::read(inventory).unwrap(), original_inventory);
    assert_eq!(fs::read(game_record).unwrap(), original_game_record);
    assert_eq!(
        fs::read(fixture.instance().join("mods/changed.jar")).unwrap(),
        payload("changed-v1.txt")
    );
    assert_eq!(
        fs::read(fixture.instance().join("mods/retired.jar")).unwrap(),
        payload("retired.txt")
    );
    let view = fixture.view().await;
    assert_eq!(view.status, ModpackInstanceState::Complete);
    assert_eq!(view.installed_version.as_deref(), Some("1"));
    assert_eq!(
        fixture.catalog.get().await.cards[0].local_state,
        LocalState::UpdateAvailable
    );
}

async fn install_initial(fixture: &Workflow) {
    let events = fixture.service.subscribe();
    let initial = fixture.install().await;
    let progress = run(events, initial.operation_id).await;
    assert_eq!(
        progress.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{progress:?}"
    );
}
