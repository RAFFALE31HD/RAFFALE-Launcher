use launcher_core::install::{archive::RelativePath, storage::Storage};

#[test]
fn rejects_saved_paths_escaping_the_root_and_blocks_symlink_destinations() {
    for value in [r#""../forbidden""#, r#""/forbidden""#, r#""C:\\forbidden""#] {
        assert!(serde_json::from_str::<RelativePath>(value).is_err());
    }
    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    let path = RelativePath::new("libraries/a.jar").unwrap();
    assert_eq!(
        storage.prepare(&path).unwrap(),
        root.path().canonicalize().unwrap().join("libraries/a.jar")
    );

    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("versions")).unwrap();
        let path = RelativePath::new("versions/main/a.jar").unwrap();
        assert!(storage.prepare(&path).is_err());
        assert!(!outside.path().join("main").exists());
    }
}

#[test]
fn a_data_root_lease_excludes_settings_relocation() {
    use launcher_core::{
        error::ErrorCode, memory::MemoryBounds, paths::AppPaths, settings::service::SettingsService,
    };
    let temp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_parts(temp.path().join("config"), temp.path().join("data"), None);
    let (service, _) = SettingsService::start(paths, MemoryBounds::from_total_mib(8192), None);
    let destination = temp.path().join("next-data");
    std::fs::create_dir(&destination).unwrap();
    let guard = service.lease_data_root().unwrap();
    assert_eq!(guard.path(), service.data_dir().canonicalize().unwrap());
    assert_eq!(
        service
            .move_data_dir(&destination, &mut |_| {})
            .unwrap_err()
            .to_ipc()
            .code,
        ErrorCode::DataDirMoveInProgress
    );
    drop(guard);
    service.move_data_dir(&destination, &mut |_| {}).unwrap();
    assert_eq!(
        service
            .lease_data_root()
            .unwrap()
            .path()
            .canonicalize()
            .unwrap(),
        destination.canonicalize().unwrap()
    );
}

#[test]
fn installation_record_keeps_relative_paths_across_relocation() {
    use launcher_core::install::{
        endpoints::Endpoints,
        model::{Artifact, ArtifactRole, Digest, InstallationRecord, Readiness},
    };
    let temp = tempfile::tempdir().unwrap();
    let before = temp.path().join("before");
    let after = temp.path().join("after");
    std::fs::create_dir(&before).unwrap();
    let instance = RelativePath::new("pack").unwrap();
    let record = InstallationRecord {
        schema_version: 1,
        instance: instance.clone(),
        inventory: vec![Artifact {
            role: ArtifactRole::Game,
            source: "https://piston-data.mojang.com/client.jar".parse().unwrap(),
            destination: RelativePath::new("versions/one/client.jar").unwrap(),
            hashes: vec![Digest::sha256(&"a".repeat(64)).unwrap()],
            size: Some(10),
        }],
        readiness: Readiness::Incomplete,
    };
    let endpoints = Endpoints::production();
    let storage = Storage::new(&before).unwrap();
    storage.save_record(&record, &endpoints).unwrap();
    std::fs::rename(before, &after).unwrap();
    let storage = Storage::new(&after).unwrap();
    assert_eq!(storage.load_record(&instance, &endpoints).unwrap(), record);
    let path = after.join("instances/pack/game-install.json");
    let mut json = serde_json::to_value(record).unwrap();
    json["schemaVersion"] = 51.into();
    std::fs::write(path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(storage.load_record(&instance, &endpoints).is_err());
}

#[test]
fn installation_errors_do_not_expose_paths_and_distinguish_disk_failures() {
    use launcher_core::{error::ErrorCode, install::error::InstallFailure};
    use std::io::{Error, ErrorKind};
    for (kind, code) in [
        (ErrorKind::StorageFull, ErrorCode::InstallDiskFull),
        (
            ErrorKind::PermissionDenied,
            ErrorCode::InstallDataUnavailable,
        ),
    ] {
        let error = InstallFailure::storage(&Error::new(kind, "/private/player/path"));
        assert_eq!(error.to_ipc().code, code);
        assert!(error.to_ipc().params.is_empty());
        assert!(!error.to_string().contains("/private/player/path"));
    }
}
