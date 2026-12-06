use launcher_core::{
    error::{CoreError, ErrorCode},
    launch::{
        error::LaunchError,
        state::{
            DataRootRevision, DiagnosticsAvailability, GameSession, InstanceMemoryView,
            InstanceSelector, LaunchAvailability, LaunchStage, LaunchView, PlaySelector, SessionId,
            SessionTransition,
        },
    },
    memory::MemoryBounds,
};
use serde_json::{from_value, json, to_value};

fn instance() -> InstanceSelector {
    InstanceSelector {
        pack_id: "fixture-pack".into(),
        data_root_revision: DataRootRevision::new(),
        generation: 3,
    }
}

fn running(instance: &InstanceSelector) -> GameSession {
    let mut session = GameSession::new(instance);
    for transition in [
        SessionTransition::CheckingAccount,
        SessionTransition::Starting,
        SessionTransition::Running,
    ] {
        assert!(session.transition(transition));
    }
    session
}

#[test]
fn selectors_are_root_bound_and_round_trip_without_native_details() {
    let first_root = instance();
    let reopened_root = instance();
    assert_ne!(first_root, reopened_root);
    let play = PlaySelector {
        instance: first_root.clone(),
        account_selection_revision: 5,
    };
    let wire = to_value(&play).unwrap();
    assert_eq!(
        wire,
        json!({
            "instance": {
                "packId": "fixture-pack",
                "dataRootRevision": first_root.data_root_revision.as_str(),
                "generation": 3,
            },
            "accountSelectionRevision": 5,
        })
    );
    assert_eq!(from_value::<PlaySelector>(wire).unwrap(), play);
    assert_ne!(
        PlaySelector {
            account_selection_revision: play.account_selection_revision + 1,
            ..play.clone()
        },
        play
    );
    for invalid in [
        "",
        "/home/player/root",
        "../fixture",
        "https://example.test/",
    ] {
        assert!(from_value::<DataRootRevision>(json!(invalid)).is_err());
        assert!(from_value::<SessionId>(json!(invalid)).is_err());
    }
}

#[test]
fn revisions_advance_only_on_changes_within_one_session() {
    let instance = instance();
    let mut session = GameSession::new(&instance);
    let accepted = session.snapshot();
    assert_eq!(accepted.stage, LaunchStage::CheckingInstallation);
    assert!(!session.transition(SessionTransition::Running));
    assert_eq!(session.snapshot(), accepted);

    for (transition, stage) in [
        (
            SessionTransition::CheckingAccount,
            LaunchStage::CheckingAccount,
        ),
        (SessionTransition::Starting, LaunchStage::Starting),
        (SessionTransition::Running, LaunchStage::Running),
        (
            SessionTransition::ExitedNormally,
            LaunchStage::ExitedNormally,
        ),
    ] {
        let previous = session.snapshot();
        assert!(session.transition(transition));
        let current = session.snapshot();
        assert_eq!(current.stage, stage);
        assert!(current.revision > previous.revision);
        assert_eq!(current.session_id, accepted.session_id);
        assert_eq!(current.data_root_revision, instance.data_root_revision);
    }
    let exited = session.snapshot();
    assert!(exited.stage.is_terminal());
    assert!(exited.issue.is_none());
    assert!(!session.transition(SessionTransition::Crashed));
    assert_eq!(session.snapshot(), exited);

    let next = GameSession::new(&instance).snapshot();
    assert_ne!(next.session_id, accepted.session_id);
    assert_eq!(next.revision, accepted.revision);
}

#[test]
fn start_failure_crash_and_recovery_project_distinct_safe_outcomes() {
    let instance = instance();
    for transitions in [
        &[][..],
        &[SessionTransition::CheckingAccount][..],
        &[
            SessionTransition::CheckingAccount,
            SessionTransition::Starting,
        ][..],
    ] {
        let mut session = GameSession::new(&instance);
        for transition in transitions {
            assert!(session.transition(*transition));
        }
        assert!(session.transition(SessionTransition::StartFailed(
            ErrorCode::LaunchSpawnFailed.into(),
        )));
        let failed = session.snapshot();
        assert_eq!(failed.stage, LaunchStage::StartFailed);
        assert!(failed.stage.is_terminal());
        assert_eq!(
            to_value(failed.issue).unwrap(),
            json!({"code": "launch_spawn_failed", "params": {}})
        );
        assert!(!session.transition(SessionTransition::Running));
    }

    let mut session = running(&instance);
    assert!(!session.transition(SessionTransition::StartFailed(
        ErrorCode::LaunchSpawnFailed.into(),
    )));
    assert!(session.transition(SessionTransition::Crashed));
    let crashed = session.snapshot();
    assert_eq!(crashed.stage, LaunchStage::Crashed);
    assert!(crashed.stage.is_terminal());
    assert_eq!(crashed.issue.unwrap().code, ErrorCode::LaunchAbnormalExit);

    let mut blocked = GameSession::recovery_blocked(
        instance.pack_id,
        DataRootRevision::new(),
        crashed.session_id.clone(),
    );
    let snapshot = blocked.snapshot();
    assert_eq!(snapshot.session_id, crashed.session_id);
    assert_ne!(snapshot.data_root_revision, crashed.data_root_revision);
    assert_eq!(snapshot.stage, LaunchStage::RecoveryBlocked);
    assert!(!snapshot.stage.is_terminal());
    assert_eq!(
        snapshot.issue.unwrap().code,
        ErrorCode::LaunchRecoveryBlocked
    );
    assert!(!blocked.transition(SessionTransition::Running));
}

#[test]
fn recovery_admission_keeps_its_stable_code_through_core_error() {
    let error = CoreError::from(LaunchError::from(ErrorCode::LaunchRecoveryBlocked));
    assert_eq!(error.code(), ErrorCode::LaunchRecoveryBlocked);
    assert_eq!(
        to_value(error.to_ipc()).unwrap(),
        json!({ "code": "launch_recovery_blocked", "params": {} })
    );
}

#[test]
fn final_and_reclaimed_diagnostics_publish_new_safe_revisions() {
    let instance = instance();
    let available = DiagnosticsAvailability {
        console_available: true,
        console_truncated: false,
        report_available: true,
    };
    let mut session = running(&instance);
    assert!(!session.update_diagnostics(available));
    assert!(session.transition(SessionTransition::Crashed));
    let terminal = session.snapshot();
    assert_eq!(terminal.diagnostics, DiagnosticsAvailability::default());
    assert!(session.update_diagnostics(available));
    assert!(!session.update_diagnostics(available));
    let diagnosed = session.snapshot();
    assert_eq!(diagnosed.session_id, terminal.session_id);
    assert_eq!(diagnosed.stage, terminal.stage);
    assert!(diagnosed.revision > terminal.revision);

    let reclaimed = DiagnosticsAvailability {
        console_available: false,
        console_truncated: true,
        report_available: false,
    };
    assert!(session.update_diagnostics(reclaimed));
    let snapshot = session.snapshot();
    assert!(snapshot.revision > diagnosed.revision);
    assert_eq!(
        to_value(&snapshot).unwrap(),
        json!({
            "packId": "fixture-pack",
            "dataRootRevision": instance.data_root_revision.as_str(),
            "sessionId": terminal.session_id.as_str(),
            "revision": snapshot.revision,
            "stage": "crashed",
            "issue": {"code": "launch_abnormal_exit", "params": {}},
            "diagnostics": {
                "consoleAvailable": false,
                "consoleTruncated": true,
                "reportAvailable": false,
            },
        })
    );
}

#[test]
fn blocked_view_keeps_instance_memory_selector_without_an_account() {
    let instance = instance();
    let bounds = MemoryBounds::from_total_mib(8_192);
    let view = LaunchView {
        pack_id: instance.pack_id.clone(),
        data_root_revision: instance.data_root_revision.clone(),
        instance_selector: Some(instance.clone()),
        play_selector: None,
        availability: LaunchAvailability::Blocked {
            issue: LaunchError::from(ErrorCode::ReauthenticationRequired).to_ipc(),
        },
        latest_session: None,
        memory: Some(InstanceMemoryView {
            instance_max_mib: None,
            global_max_mib: bounds.default_mib,
            effective_max_mib: bounds.default_mib,
            bounds,
        }),
    };
    assert_eq!(
        to_value(view).unwrap(),
        json!({
            "packId": instance.pack_id,
            "dataRootRevision": instance.data_root_revision,
            "instanceSelector": instance,
            "playSelector": null,
            "availability": {
                "status": "blocked",
                "issue": {"code": "reauthentication_required", "params": {}},
            },
            "latestSession": null,
            "memory": {
                "instanceMaxMib": null,
                "globalMaxMib": bounds.default_mib,
                "effectiveMaxMib": bounds.default_mib,
                "bounds": bounds,
            },
        })
    );
}
