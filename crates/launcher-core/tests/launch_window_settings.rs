//! Spec 006 window behavior settings compatibility.

use std::fs;

use launcher_core::{
    memory::MemoryBounds,
    paths::AppPaths,
    settings::{GameWindowBehavior, service::SettingsService},
};

fn paths(root: &tempfile::TempDir) -> AppPaths {
    AppPaths::from_parts(root.path().join("config"), root.path().join("data"), None)
}

fn start(paths: &AppPaths) -> SettingsService {
    SettingsService::start(paths.clone(), MemoryBounds::from_total_mib(8192), None).0
}

#[test]
fn fresh_and_older_settings_keep_the_launcher_visible() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(&root);
    assert_eq!(
        start(&paths).view().game_window_behavior,
        GameWindowBehavior::KeepVisible
    );

    fs::create_dir_all(paths.config_dir()).unwrap();
    fs::write(
        paths.settings_file(),
        br#"{"schemaVersion":1,"dataDir":null,"maxMemoryMib":3072}"#,
    )
    .unwrap();
    let view = start(&paths).view();
    assert_eq!(view.game_window_behavior, GameWindowBehavior::KeepVisible);
    assert_eq!(view.max_memory_mib, 3072);
}

#[test]
fn all_window_choices_round_trip_through_the_settings_service_and_wire_format() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(&root);
    for (choice, wire_name) in [
        (GameWindowBehavior::Minimize, "minimize"),
        (GameWindowBehavior::CloseWindow, "close_window"),
        (GameWindowBehavior::KeepVisible, "keep_visible"),
    ] {
        let view = start(&paths).set_game_window_behavior(choice).unwrap();
        assert_eq!(view.game_window_behavior, choice);
        assert_eq!(start(&paths).view().game_window_behavior, choice);
        let persisted: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.settings_file()).unwrap()).unwrap();
        assert_eq!(persisted["gameWindowBehavior"], wire_name);
        assert_eq!(
            serde_json::to_value(view).unwrap()["gameWindowBehavior"],
            wire_name
        );
    }
}

#[test]
fn unknown_and_non_string_window_choices_are_rejected() {
    for invalid in [r#""hide""#, r#""closeWindow""#, "true", "null", "{}"] {
        assert!(serde_json::from_str::<GameWindowBehavior>(invalid).is_err());
    }
}
