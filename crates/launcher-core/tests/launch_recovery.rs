use launcher_core::launch::recovery::{ProcessIdentity, ProcessObservation, RecoveryRecord};

fn process(started: u64) -> ProcessIdentity {
    ProcessIdentity { pid: 17, started }
}

#[test]
fn a_spawn_intent_requires_a_proven_reboot() {
    let record = RecoveryRecord::intent("demo", "session", Some("boot-a".into()));
    assert!(!record.can_clear(None, ProcessObservation::Gone));
    assert!(!record.can_clear(Some("boot-a"), ProcessObservation::Gone));
    assert!(record.can_clear(Some("boot-b"), ProcessObservation::Unknown));
}

#[test]
fn confirmed_process_requires_conclusive_identity_evidence() {
    let record =
        RecoveryRecord::intent("demo", "session", Some("boot-a".into())).with_child(process(12));
    assert!(!record.can_clear(Some("boot-a"), ProcessObservation::Present(process(12))));
    assert!(!record.can_clear(Some("boot-a"), ProcessObservation::Unknown));
    assert!(!record.can_clear(None, ProcessObservation::Present(process(30))));
    assert!(record.can_clear(Some("boot-a"), ProcessObservation::Present(process(30))));
    assert!(record.can_clear(Some("boot-a"), ProcessObservation::Gone));
}

#[test]
fn persisted_intent_guards_its_pack_and_relocation_after_service_reopen() {
    use launcher_core::{
        error::ErrorCode,
        install::{archive::RelativePath, endpoints::Endpoints, service::InstallationService},
        memory::MemoryBounds,
        paths::AppPaths,
        settings::service::SettingsService,
    };

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("data");
    let target = directory.path().join("new-data");
    std::fs::create_dir(&target).unwrap();
    let paths = AppPaths::from_parts(directory.path().join("config"), root.clone(), None);
    let bounds = MemoryBounds::from_total_mib(8192);
    let (settings, _) = SettingsService::start(paths.clone(), bounds, None);
    let install = InstallationService::new(Endpoints::production()).unwrap();
    let pack = RelativePath::new("demo").unwrap();
    let other = RelativePath::new("other").unwrap();

    let first = install
        .admit_pack(settings.lease_data_root().unwrap(), &pack)
        .unwrap();
    assert_eq!(
        install
            .admit_pack(settings.lease_data_root().unwrap(), &pack)
            .unwrap_err()
            .code,
        ErrorCode::InstallBusy,
    );
    let separate = install
        .admit_pack(settings.lease_data_root().unwrap(), &other)
        .unwrap();
    RecoveryRecord::intent("demo", "session", None)
        .save(&root)
        .unwrap();
    drop((first, separate, settings));

    let (settings, _) = SettingsService::start(paths, bounds, None);
    let recovered = InstallationService::new(Endpoints::production()).unwrap();
    assert_eq!(
        recovered
            .admit_pack(settings.lease_data_root().unwrap(), &pack)
            .unwrap_err()
            .code,
        ErrorCode::LaunchRecoveryBlocked,
    );
    recovered
        .admit_pack(settings.lease_data_root().unwrap(), &other)
        .unwrap();
    assert_eq!(
        settings
            .move_data_dir(&target, &mut |_| {})
            .unwrap_err()
            .code(),
        ErrorCode::DataDirMoveInProgress,
    );
}

#[test]
fn recovery_rejects_unsafe_selectors_before_writing_a_record() {
    let directory = tempfile::tempdir().unwrap();
    assert!(
        RecoveryRecord::intent("../demo", "session", None)
            .save(directory.path())
            .is_err()
    );
    assert!(
        RecoveryRecord::intent("demo", "../session", None)
            .save(directory.path())
            .is_err()
    );
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}
