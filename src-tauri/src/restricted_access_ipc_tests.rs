use launcher_core::{
    access::desktop::{RestrictedCard, RestrictedCatalog},
    ipc_types::{LocalState, PackCard},
};
use serde_json::{Value, json};

use crate::modpack_ipc_tests::Shell;

#[test]
fn disabled_access_has_no_discovery_and_refuses_guessed_routes() {
    let shell = Shell::new();
    for route in ["restricted_catalog_get", "restricted_catalog_refresh"] {
        assert_eq!(shell.invoke(route, json!({})).unwrap(), Value::Null);
    }
    for route in [
        "restricted_catalog_cover",
        "restricted_install",
        "restricted_worlds",
        "restricted_game_get",
        "restricted_game_console",
        "restricted_game_report",
        "restricted_instance_options",
        "restricted_set_optional",
    ] {
        let result = shell
            .invoke(route, json!({
                "packId": "fixture-pack", "selectionRevision": 1, "revision": 2,
                "generation": 1, "optionId": "guessed", "enabled": true,
                "sessionId": "previous-session",
                "instance": {"packId": "fixture-pack", "dataRootRevision": "previous-root", "generation": 1}
            }))
            .unwrap_err();
        assert_eq!(
            result,
            json!({"code":"access_resource_unavailable","params":{}})
        );
    }
}

#[test]
fn restricted_projection_contains_only_the_card_and_ordinary_instance_selector() {
    let view = RestrictedCatalog {
        selection_revision: 1,
        revision: 2,
        cards: vec![RestrictedCard {
            card: PackCard {
                id: "fixture".into(),
                name: "Fixture".into(),
                description: String::new(),
                current_version: "1".into(),
                minecraft_version: "1.21".into(),
                loader: "fabric".into(),
                has_cover: false,
                local_state: LocalState::NotInstalled,
            },
            installed: None,
            advertised: true,
            installed_status: None,
        }],
    };
    let value = serde_json::to_value(view).unwrap();
    let expected = json!({"selectionRevision":1,"revision":2,"cards":[{
        "card":{"id":"fixture","name":"Fixture","description":"","currentVersion":"1",
            "minecraftVersion":"1.21","loader":"fabric","hasCover":false,"localState":"not_installed"},
        "installed":null,"advertised":true,"installedStatus":null
    }]});
    assert_eq!(value, expected);
}
