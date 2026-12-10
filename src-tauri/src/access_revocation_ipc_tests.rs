use std::collections::BTreeMap;

use launcher_core::modpacks::model::InventoryStatus;
use serde_json::json;

use crate::modpack_ipc_tests::Shell;

#[test]
fn retired_protected_selectors_do_not_resolve_to_a_public_instance() {
    let shell = Shell::new();
    shell.seed_inventory("shared-pack", InventoryStatus::Complete, BTreeMap::new());
    let previous = json!({
        "selectionRevision": 1,
        "instance": {"packId":"shared-pack", "dataRootRevision":"retired-root", "generation":1},
        "sessionId": "retired-session"
    });

    for command in [
        "restricted_game_get",
        "restricted_game_console",
        "restricted_game_report",
        "restricted_worlds",
    ] {
        assert_eq!(
            shell.invoke(command, previous.clone()).unwrap_err(),
            json!({"code":"access_resource_unavailable","params":{}})
        );
    }
    let public = shell.invoke("modpack_instances_get", json!({})).unwrap();
    assert_eq!(public["instances"][0]["packId"], "shared-pack");
}
