use launcher_core::accounts::store::{Registry, RegistryStore};

#[test]
fn unknown_schema_is_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("accounts.json");
    std::fs::write(&path, br#"{"schemaVersion":99}"#).unwrap();
    let store = RegistryStore::new(path.clone());
    assert!(store.load().is_err());
    assert_eq!(std::fs::read(path).unwrap(), br#"{"schemaVersion":99}"#);
}

#[test]
fn empty_registry_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("accounts.json");
    let store = RegistryStore::new(path.clone());
    assert!(store.load().unwrap().accounts.is_empty());
    store.save(&Registry::default()).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(doc["schemaVersion"], 1);
    assert!(doc["activeUuid"].is_null());
}

#[test]
fn invalid_selection_does_not_replace_the_durable_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("accounts.json");
    let store = RegistryStore::new(path.clone());
    let mut registry = Registry::default();
    store.save(&registry).unwrap();
    let original = std::fs::read(&path).unwrap();
    registry.active_uuid = Some("0123456789abcdef0123456789abcdef".into());
    assert!(store.save(&registry).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::write(&path, b"{incomplete").unwrap();
    assert!(store.load().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"{incomplete");
}
