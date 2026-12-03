use launcher_core::install::progress::{InstallPhase, InstallProgress, InstallState};

#[test]
fn installation_progress_serializes_its_public_fields_only() {
    let snapshot = InstallProgress {
        operation_id: 1,
        pack_id: "pack".into(),
        snapshot_revision: 2,
        phase: InstallPhase::Downloading,
        state: InstallState::Running,
        completed_files: 3,
        total_files: Some(4),
        completed_bytes: 50,
        total_bytes: None,
        bytes_per_second: 16,
        issue: None,
    };
    let value = serde_json::to_value(snapshot).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "operationId":1, "packId":"pack", "snapshotRevision":2,
            "phase":"downloading", "state":"running", "completedFiles":3,
            "totalFiles":4, "completedBytes":50, "totalBytes":null,
            "bytesPerSecond":16, "issue":null
        })
    );
}
