use std::fs;

use launcher_core::{
    error::ErrorCode,
    install::platform::CompatibilityMode,
    modpacks::progress::{ModpackOperationState, ModpackProgress},
};
use tokio::sync::broadcast;

#[path = "support/modpack_workflow.rs"]
mod workflow;
use workflow::{PACK_ID, TIMEOUT, Workflow, payload, run};

async fn confirmable_update(
    fixture: &Workflow,
) -> (broadcast::Receiver<ModpackProgress>, ModpackProgress) {
    let mut events = fixture.service.subscribe();
    let initial = fixture
        .service
        .update(fixture.lease(), PACK_ID, "2", 2, CompatibilityMode::Native)
        .await
        .unwrap();
    let proposal = tokio::time::timeout(TIMEOUT, async {
        loop {
            let event = events.recv().await.unwrap();
            if event.operation_id == initial.operation_id
                && (event.confirmation.is_some() || !event.state.active())
            {
                return event;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(proposal.state, ModpackOperationState::AwaitingConfirmation);
    (events, proposal)
}

#[tokio::test]
async fn decline_and_stale_approval_preserve_files_and_a_current_approval_replaces_only_the_forced_config()
 {
    let fixture = Workflow::new().await;
    let events = fixture.service.subscribe();
    let initial = fixture.install().await;
    assert_eq!(
        run(events, initial.operation_id)
            .await
            .last()
            .unwrap()
            .state,
        ModpackOperationState::Succeeded
    );

    let config = fixture.instance().join("config");
    for (path, bytes) in [
        ("forced.properties", b"forced player content".as_slice()),
        ("preserved.properties", b"preserved content".as_slice()),
        ("dropped.properties", b"orphaned content".as_slice()),
    ] {
        fs::write(config.join(path), bytes).unwrap();
    }
    let inventory = fixture.instance().join("instance.json");
    let original = fs::read(&inventory).unwrap();
    fixture.publish_v2().await;

    let (events, proposal) = confirmable_update(&fixture).await;
    let approval = proposal.confirmation.unwrap();
    assert_eq!(approval.affected_paths, ["config/forced.properties"]);
    fixture
        .service
        .confirm(proposal.operation_id, approval.confirmation_id, false)
        .unwrap();
    assert_eq!(
        run(events, proposal.operation_id)
            .await
            .last()
            .unwrap()
            .state,
        ModpackOperationState::Cancelled
    );
    assert_eq!(fs::read(&inventory).unwrap(), original);
    assert_eq!(
        fs::read(config.join("forced.properties")).unwrap(),
        b"forced player content"
    );

    let (events, second) = confirmable_update(&fixture).await;
    assert_eq!(
        fixture
            .service
            .confirm(proposal.operation_id, approval.confirmation_id, true)
            .unwrap_err()
            .code,
        ErrorCode::ModpackConfirmationExpired,
    );
    fs::write(config.join("forced.properties"), b"new player edit").unwrap();
    fixture
        .service
        .confirm(
            second.operation_id,
            second.confirmation.unwrap().confirmation_id,
            true,
        )
        .unwrap();
    let progress = run(events, second.operation_id).await;
    assert_eq!(
        progress.last().unwrap().issue.as_ref().unwrap().code,
        ErrorCode::ModpackConfirmationExpired
    );
    assert_eq!(
        fs::read(config.join("forced.properties")).unwrap(),
        b"new player edit"
    );
    assert_eq!(fs::read(&inventory).unwrap(), original);

    let (events, current) = confirmable_update(&fixture).await;
    fixture
        .service
        .confirm(
            current.operation_id,
            current.confirmation.unwrap().confirmation_id,
            true,
        )
        .unwrap();
    let result = run(events, current.operation_id).await;
    assert_eq!(
        result.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{result:?}"
    );
    assert_eq!(
        fs::read(config.join("forced.properties")).unwrap(),
        payload("forced-v2.txt")
    );
    assert_eq!(
        fs::read(config.join("preserved.properties")).unwrap(),
        b"preserved content"
    );
    assert_eq!(
        fs::read(config.join("dropped.properties")).unwrap(),
        b"orphaned content"
    );
}
