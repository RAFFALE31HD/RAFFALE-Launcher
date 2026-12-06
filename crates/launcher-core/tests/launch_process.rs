use std::time::Duration;

use launcher_core::launch::process::{ChildOutcome, supervise_child};

#[path = "support/launch_child.rs"]
mod launch_child;
use launch_child::{Scenario, command};

#[tokio::test]
async fn supervision_drains_both_pipes_without_a_console_reader() {
    let directory = tempfile::tempdir().unwrap();
    let mut command = tokio::process::Command::from(command(directory.path(), Scenario::Flood));
    let child = command.spawn().unwrap();
    let result = tokio::time::timeout(Duration::from_secs(10), supervise_child(child, None))
        .await
        .unwrap();
    assert_eq!(result, ChildOutcome::Normal);
}

#[tokio::test]
async fn a_nonzero_exit_is_an_abnormal_outcome() {
    let directory = tempfile::tempdir().unwrap();
    let mut command = tokio::process::Command::from(command(directory.path(), Scenario::NonZero));
    let result = supervise_child(command.spawn().unwrap(), None).await;
    assert_eq!(result, ChildOutcome::Abnormal);
}

#[path = "support/launch.rs"]
mod fixture;

use launcher_core::{
    error::ErrorCode,
    launch::{
        service::LaunchService,
        state::{LaunchStage, SessionSnapshot},
    },
};
use tokio::sync::broadcast;

async fn reach(
    events: &mut broadcast::Receiver<SessionSnapshot>,
    stage: LaunchStage,
) -> SessionSnapshot {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.stage == stage {
                return event;
            }
            assert!(
                !event.stage.is_terminal(),
                "unexpected terminal event: {event:?}"
            );
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn a_spawn_failure_releases_the_instance_and_rejects_an_old_root() {
    let workflow = fixture::installed_workflow().await;
    let accounts = fixture::account_fixture().await;
    let launcher = LaunchService::new(
        workflow.settings.clone(),
        workflow.service.clone(),
        workflow.catalog.clone(),
        Ok(accounts.service),
        None,
    );
    std::fs::create_dir_all(workflow.root().join("libraries")).unwrap();
    let selection = launcher
        .view(fixture::PACK_ID)
        .await
        .unwrap()
        .play_selector
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        // Preserve the verified bytes and force a permission error from spawn.
        // macOS can run executable text through a shell after a format error.
        let guard = workflow
            .service
            .admit_launch(workflow.lease(), fixture::PACK_ID)
            .unwrap();
        let verified = workflow
            .service
            .verify_launch(&guard, selection.instance.generation)
            .await
            .unwrap();
        let java = guard.root().join(verified.handoff.java.as_str());
        std::fs::set_permissions(java, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let mut events = launcher.subscribe();
    launcher.start(selection.clone()).await.unwrap();
    let terminal = reach(&mut events, LaunchStage::StartFailed).await;
    assert_eq!(terminal.issue.unwrap().code, ErrorCode::LaunchSpawnFailed);
    assert!(!launcher.requires_supervision());
    let next = workflow.fixtures.config.path().join("relocated");
    std::fs::create_dir(&next).unwrap();
    workflow.settings.move_data_dir(&next, &mut |_| {}).unwrap();
    assert_eq!(
        launcher.start(selection).await.unwrap_err().code,
        ErrorCode::LaunchSelectionStale
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_supervised_crash_releases_the_root_and_exports_only_sanitized_text() {
    let logs = tempfile::tempdir().unwrap();
    let (log_guard, _) = launcher_core::logging::init(logs.path(), None);
    let script = br#"#!/bin/sh
previous=""
for value in "$@"; do
  if [ "$previous" = "--accessToken" ]; then
    printf '%s\n' "$value"
    printf '%s\n' "$value" >&2
    mkdir -p crash-reports
    printf 'Game stopped\n%s\n' "$value" > crash-reports/crash-fixture.txt
  fi
  previous="$value"
done
count=0
while [ ! -e .launch-fixture-release ]; do
  [ "$count" -lt 500 ] || exit 24
  count=$((count + 1))
  sleep 0.02
done
exit 23
"#;
    let workflow =
        fixture::Workflow::with_java(script, &["--accessToken", "${auth_access_token}"]).await;
    fixture::install_initial(&workflow).await;
    std::fs::create_dir_all(workflow.root().join("libraries")).unwrap();
    let accounts = fixture::account_fixture().await;
    let launcher = LaunchService::new(
        workflow.settings.clone(),
        workflow.service.clone(),
        workflow.catalog.clone(),
        Ok(accounts.service),
        None,
    );
    let selection = launcher
        .view(fixture::PACK_ID)
        .await
        .unwrap()
        .play_selector
        .unwrap();
    let mut events = launcher.subscribe();
    let accepted = launcher.start(selection.clone()).await.unwrap();
    let running = reach(&mut events, LaunchStage::Running).await;
    assert_eq!(running.session_id, accepted.session_id);
    assert_eq!(
        launcher.start(selection).await.unwrap_err().code,
        ErrorCode::LaunchBusy
    );
    assert_eq!(
        workflow
            .settings
            .move_data_dir(&workflow.root(), &mut |_| {})
            .unwrap_err()
            .code(),
        ErrorCode::DataDirMoveInProgress
    );

    launch_child::release(workflow.instance()).unwrap();
    reach(&mut events, LaunchStage::Crashed).await;
    let view = launcher.view(fixture::PACK_ID).await.unwrap();
    let session = view.latest_session.unwrap();
    assert_eq!(session.session_id, accepted.session_id);
    let tail = launcher
        .console(
            fixture::PACK_ID,
            &view.data_root_revision,
            &session.session_id,
            None,
            None,
        )
        .unwrap();
    assert_eq!(tail.lines.len(), 2);
    assert!(tail.lines.iter().all(|line| line.text == "[REDACTED]"));
    let report = launcher
        .report(
            fixture::PACK_ID,
            &view.data_root_revision,
            &session.session_id,
            None,
        )
        .unwrap();
    assert!(report.text.contains("Game stopped\n[REDACTED]"));
    assert!(!launcher.requires_supervision());

    tracing::info!("controlled game launch completed");
    drop(log_guard);
    let captured: String = std::fs::read_dir(logs.path())
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(captured.contains("controlled game launch completed"));
    for credential in [
        launch_child::MINECRAFT_CANARY,
        fixture::REFRESH_CANARY,
        "fixture-msa-canary",
        "fixture-xbox-canary",
        "fixture-xsts-canary",
    ] {
        assert!(
            !captured.contains(credential),
            "a credential reached the game launch log"
        );
    }
}

#[tokio::test]
async fn signed_withdrawal_accepted_during_renewal_blocks_spawn() {
    let workflow = fixture::installed_workflow().await;
    let (accounts, waiting, release) = fixture::paused_account_fixture().await;
    let launcher = LaunchService::new(
        workflow.settings.clone(),
        workflow.service.clone(),
        workflow.catalog.clone(),
        Ok(accounts.service),
        None,
    );
    let selection = launcher
        .view(fixture::PACK_ID)
        .await
        .unwrap()
        .play_selector
        .unwrap();
    let mut events = launcher.subscribe();
    launcher.start(selection).await.unwrap();
    reach(&mut events, LaunchStage::CheckingAccount).await;
    tokio::time::timeout(Duration::from_secs(15), waiting)
        .await
        .unwrap()
        .unwrap();
    fixture::publication(
        &workflow.fixtures.server,
        fixture::Publication::Withdrawn.signed(),
        3,
    )
    .await;
    let latest = workflow.catalog.refresh().await;
    assert_eq!(latest.cards, []);
    release.send(()).unwrap();
    let failed = reach(&mut events, LaunchStage::StartFailed).await;
    assert_eq!(
        failed.issue.unwrap().code,
        ErrorCode::InstallTargetUnavailable
    );
    assert!(!launcher.requires_supervision());
}

#[cfg(unix)]
#[tokio::test]
async fn cached_fixture_play_suppresses_join_and_release_policy_denies_spawn() {
    use launcher_core::launch::policy::CachedSessionPolicy;

    let java = br#"#!/bin/sh
for value in "$@"; do
  if [ "$value" = "--quickPlayMultiplayer" ]; then
    shift
    for arg do
      case "$arg" in
        *.invalid*) printf '%s\n' "$arg" ;;
      esac
    done
    exit 0
  fi
done
printf 'local game\n'
"#;
    let workflow = fixture::server_workflow_with_java(java).await;
    fixture::advertise_server_update(&workflow).await;
    std::fs::create_dir_all(workflow.root().join("libraries")).unwrap();
    let accounts = fixture::account_fixture().await;
    let authorized = LaunchService::with_cached_session_policy(
        workflow.settings.clone(),
        workflow.service.clone(),
        workflow.catalog.clone(),
        Ok(accounts.service.clone()),
        None,
        CachedSessionPolicy::local_fixture(),
    );

    let run = async |launcher: &LaunchService, expecting: LaunchStage| {
        let selection = launcher
            .view(fixture::PACK_ID)
            .await
            .unwrap()
            .play_selector
            .unwrap();
        let mut events = launcher.subscribe();
        launcher.start(selection).await.unwrap();
        reach(&mut events, expecting).await
    };
    let online = run(&authorized, LaunchStage::ExitedNormally).await;
    let text = |session: &SessionSnapshot| {
        authorized
            .console(
                fixture::PACK_ID,
                &session.data_root_revision,
                &session.session_id,
                None,
                None,
            )
            .unwrap()
            .lines
            .into_iter()
            .map(|line| line.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(text(&online), ["installed.invalid:42424"]);

    let release = LaunchService::new(
        workflow.settings.clone(),
        workflow.service.clone(),
        workflow.catalog.clone(),
        Ok(accounts.service),
        None,
    );
    let address = *accounts.provider.address();
    drop(accounts.provider);
    fixture::eventually(async || tokio::net::TcpStream::connect(address).await.is_err()).await;

    let failure = run(&release, LaunchStage::StartFailed).await;
    assert_eq!(failure.issue.unwrap().code, ErrorCode::NetworkUnavailable);
    let offline = run(&authorized, LaunchStage::ExitedNormally).await;
    assert_eq!(text(&offline), ["local game"]);
}

#[tokio::test]
async fn unresolved_spawn_intent_blocks_all_modpack_mutations() {
    use launcher_core::{install::platform::CompatibilityMode, launch::recovery::RecoveryRecord};

    let workflow = fixture::installed_workflow().await;
    let service = &workflow.service;
    let pack = fixture::PACK_ID;
    let generation = workflow.view().await.generation.unwrap();
    RecoveryRecord::intent(pack, "interrupted-launch", None)
        .save(&workflow.root())
        .unwrap();
    let mode = CompatibilityMode::Native;
    let errors = [
        service
            .install(workflow.lease(), pack, "1", 1, mode)
            .await
            .unwrap_err(),
        service
            .update(workflow.lease(), pack, "2", 2, mode)
            .await
            .unwrap_err(),
        service.resume(workflow.lease(), pack).await.unwrap_err(),
        service.repair(workflow.lease(), pack).await.unwrap_err(),
        service
            .set_optional(workflow.lease(), pack, generation, "fixture-option", false)
            .await
            .unwrap_err(),
        service
            .remove(workflow.lease(), pack, generation)
            .await
            .unwrap_err(),
    ];
    for error in errors {
        assert_eq!(error.code, ErrorCode::LaunchRecoveryBlocked);
    }
}
