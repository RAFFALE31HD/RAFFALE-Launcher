use launcher_core::catalog::{LocalState, installed_state};

#[test]
fn reads_only_complete_records_for_the_requested_pack() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    assert_eq!(
        installed_state(None, "fabric", "1"),
        LocalState::Unavailable
    );
    assert_eq!(
        installed_state(Some(root), "nul", "1"),
        LocalState::Unavailable
    );
    assert_eq!(
        installed_state(Some(root), "fabric", "1"),
        LocalState::NotInstalled
    );
    let pack = root.join("instances/fabric");
    std::fs::create_dir_all(&pack).unwrap();
    for (id, status, version, expected) in [
        ("fabric", "complete", "1", LocalState::UpToDate),
        ("fabric", "complete", "2", LocalState::UpdateAvailable),
        ("fabric", "incomplete", "1", LocalState::NotInstalled),
        ("forge", "complete", "1", LocalState::NotInstalled),
    ] {
        std::fs::write(
            pack.join("instance.json"),
            serde_json::to_vec(&serde_json::json!({
                "schemaVersion":1, "packId":id, "installedVersion":version, "status":status
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(installed_state(Some(root), "fabric", "1"), expected);
    }
}
