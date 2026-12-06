use std::collections::BTreeMap;

use launcher_core::modpacks::model::InventoryStatus;
use serde_json::{Value, json};

use crate::modpack_ipc_tests::Shell;

#[test]
fn play_and_memory_selectors_cannot_be_reused_for_a_previous_root() {
    let shell = Shell::new();
    shell.seed_inventory("fixture", InventoryStatus::Complete, BTreeMap::new());
    let view = shell
        .invoke("game_launch_get", json!({ "packId": "fixture" }))
        .unwrap();
    assert_eq!(view["instanceSelector"]["packId"], "fixture");
    assert_eq!(
        view["instanceSelector"]["dataRootRevision"],
        view["dataRootRevision"]
    );
    assert_eq!(view["playSelector"], Value::Null);
    assert!(
        !view
            .to_string()
            .contains(&shell.data.to_string_lossy().to_string())
    );

    let stale =
        json!({ "packId": "fixture", "dataRootRevision": "previous-root", "generation": 1 });
    let memory = shell
        .invoke(
            "game_launch_set_instance_memory",
            json!({
                "selection": stale, "maxMemoryMib": null
            }),
        )
        .unwrap_err();
    assert_eq!(memory["code"], "launch_selection_stale");
    let play = shell
        .invoke(
            "game_launch_start",
            json!({
                "selection": { "instance": stale, "accountSelectionRevision": 1 }
            }),
        )
        .unwrap_err();
    assert_eq!(play["code"], "launch_selection_stale");
}

#[test]
fn window_mode_is_persisted_and_checked_by_the_command() {
    let shell = Shell::new();
    let value = shell
        .invoke(
            "settings_set_game_window_behavior",
            json!({ "behavior": "minimize" }),
        )
        .unwrap();
    assert_eq!(value["gameWindowBehavior"], "minimize");
    assert_eq!(
        shell.invoke("settings_get", json!({})).unwrap()["gameWindowBehavior"],
        "minimize"
    );
    assert!(
        shell
            .invoke(
                "settings_set_game_window_behavior",
                json!({ "behavior": "exit" })
            )
            .is_err()
    );
}

#[test]
fn diagnostic_reads_reject_unrecognized_sessions_and_previous_roots() {
    let shell = Shell::new();
    let view = shell
        .invoke("game_launch_get", json!({ "packId": "fixture" }))
        .unwrap();
    for root in [&view["dataRootRevision"], &json!("previous-root")] {
        for command in ["game_launch_console", "game_launch_report"] {
            let result = shell
                .invoke(
                    command,
                    json!({
                        "packId": "fixture", "dataRootRevision": root, "sessionId": "unrecognized",
                    }),
                )
                .unwrap_err();
            assert_eq!(
                result,
                json!({ "code": "launch_selection_stale", "params": {} })
            );
        }
    }
}
