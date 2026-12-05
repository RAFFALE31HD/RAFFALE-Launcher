use launcher_core::{
    error::ErrorCode,
    modpacks::progress::{
        ModpackConfirmation, ModpackOperationState, ModpackPhase, ModpackProgress,
    },
};
use serde_json::{Value, json};
use tauri::{Listener, Manager};

use crate::{commands::emit_modpack_progress, modpack_ipc_tests::Shell};

#[test]
fn update_and_confirmation_use_exact_selectors_and_a_boolean_decision() {
    let shell = Shell::new();
    shell.assert_missing(
        "modpack_update",
        json!({"packId": "fixture-pack", "packVersion": "2"}),
        "publicationRevision",
    );
    shell.assert_missing(
        "modpack_confirm_overwrite",
        json!({"operationId": 7, "confirmationId": 9}),
        "accept",
    );
    for accept in [true, false] {
        shell.assert_code(
            "modpack_confirm_overwrite",
            json!({"operationId": 7, "confirmationId": 9, "accept": accept}),
            ErrorCode::ModpackConfirmationExpired,
        );
    }
    shell.assert_missing("modpack_repair", json!({}), "packId");
}

#[test]
fn progress_and_instance_changes_keep_operation_identity_and_confirmation() {
    use ModpackOperationState::{AwaitingConfirmation, Cancelled, Running};
    use ModpackPhase::{Acquiring, Planning, PreparingGame};

    let shell = Shell::new();
    let (progress_send, progress_recv) = std::sync::mpsc::channel();
    let (changed_send, changed_recv) = std::sync::mpsc::channel();
    shell
        .window
        .listen("modpack-operation-progress", move |event| {
            progress_send
                .send(serde_json::from_str::<Value>(event.payload()).unwrap())
                .unwrap();
        });
    shell
        .window
        .listen("modpack-instance-changed", move |event| {
            changed_send
                .send(serde_json::from_str::<Value>(event.payload()).unwrap())
                .unwrap();
        });

    for (revision, state, phase, changed) in [
        (1, Running, Planning, false),
        (2, AwaitingConfirmation, Acquiring, true),
        (3, Running, PreparingGame, true),
        (4, Cancelled, PreparingGame, true),
    ] {
        let confirmation =
            (state == ModpackOperationState::AwaitingConfirmation).then(|| ModpackConfirmation {
                confirmation_id: 11,
                affected_paths: vec!["config/forced.properties".to_owned()],
            });
        emit_modpack_progress(
            shell.window.app_handle(),
            ModpackProgress {
                operation_id: 7,
                pack_id: "fixture-pack".to_owned(),
                snapshot_revision: revision,
                phase,
                state,
                completed_files: 0,
                total_files: None,
                completed_bytes: 0,
                total_bytes: None,
                bytes_per_second: 0,
                confirmation,
                issue: None,
            },
        );
        let progress = progress_recv.try_recv().unwrap();
        assert_eq!(progress["operationId"], 7);
        assert_eq!(progress["packId"], "fixture-pack");
        assert_eq!(progress["snapshotRevision"], revision);
        assert_eq!(progress["state"], json!(state));
        if changed {
            assert_eq!(changed_recv.try_recv().unwrap(), progress);
        } else {
            assert!(changed_recv.try_recv().is_err());
        }
        if state == ModpackOperationState::AwaitingConfirmation {
            assert_eq!(
                progress["confirmation"],
                json!({"confirmationId": 11, "affectedPaths": ["config/forced.properties"]}),
            );
        }
    }
}
