use std::{collections::BTreeMap, fs};

use launcher_core::{error::ErrorCode, modpacks::model::InventoryStatus};
use serde_json::json;

use crate::modpack_ipc_tests::Shell;

#[test]
fn options_and_removal_have_distinct_generation_selectors() {
    let shell = Shell::new();
    shell.assert_missing("modpack_instance_options", json!({}), "packId");
    shell.assert_missing(
        "modpack_set_optional",
        json!({"packId": "fixture-pack", "optionId": "mods/optional.jar", "enabled": false}),
        "generation",
    );
    shell.assert_missing(
        "modpack_delete",
        json!({"packId": "fixture-pack", "generation": 1}),
        "expectedGeneration",
    );
}

#[test]
fn folder_command_rejects_ambiguous_and_unsafe_selectors() {
    let shell = Shell::new();
    for selectors in [
        json!({}),
        json!({"packId": "fixture-pack", "retainedId": "retained-fixture"}),
        json!({"packId": "../fixture-pack"}),
        json!({"retainedId": "../fixture-pack"}),
        json!({"path": shell.data}),
    ] {
        shell.assert_code(
            "modpack_open_folder",
            selectors,
            ErrorCode::InstallTargetUnavailable,
        );
    }
}

#[test]
fn installed_choices_and_retained_folder_survive_removal_retry() {
    let shell = Shell::new();
    let pack = "fixture-pack";
    shell.seed_inventory(
        pack,
        InventoryStatus::Complete,
        BTreeMap::from([("mods/optional.jar".to_owned(), false)]),
    );

    let options = shell
        .invoke("modpack_instance_options", json!({"packId": pack}))
        .unwrap();
    assert_eq!(options["packId"], pack);
    assert_eq!(options["generation"], 1);
    let items = options["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert!(items[0]["optionId"].as_str().is_some());
    assert_eq!(items[0]["displayPath"], "mods/optional.jar");
    assert_eq!(items[0]["enabled"], false);
    assert!(items[0]["pendingEnabled"].is_null());

    let active = shell.data.join("instances").join(pack);
    fs::write(active.join("player.txt"), b"kept").unwrap();
    shell.assert_code(
        "modpack_delete",
        json!({"packId": pack, "expectedGeneration": 2}),
        ErrorCode::ModpackConfirmationExpired,
    );
    assert!(active.join("player.txt").is_file());

    let request = json!({"packId": pack, "expectedGeneration": 1});
    let retained = shell.invoke("modpack_delete", request.clone()).unwrap();
    assert_eq!(retained["packId"], pack);
    let retained_id = retained["retainedId"].as_str().unwrap();
    assert!(!active.exists());
    assert_eq!(
        fs::read(
            shell
                .data
                .join("retained-instances")
                .join(retained_id)
                .join("game/player.txt")
        )
        .unwrap(),
        b"kept"
    );
    assert_eq!(shell.invoke("modpack_delete", request).unwrap(), retained);
    let view = shell.invoke("modpack_instances_get", json!({})).unwrap();
    assert_eq!(view["retainedFolders"], json!([retained]));
}
