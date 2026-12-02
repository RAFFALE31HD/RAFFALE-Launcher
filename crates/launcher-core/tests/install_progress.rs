use launcher_core::install::{
    endpoints::Endpoints, error::InstallFailure, progress::InstallPhase,
    service::InstallationService,
};

#[test]
fn exposes_safe_error_codes_for_disk_full_and_write_denied() {
    use launcher_core::error::ErrorCode;
    for (kind, code) in [
        (std::io::ErrorKind::StorageFull, ErrorCode::InstallDiskFull),
        (
            std::io::ErrorKind::PermissionDenied,
            ErrorCode::InstallDataUnavailable,
        ),
    ] {
        assert_eq!(
            InstallFailure::storage(&std::io::Error::from(kind)).code,
            code
        );
    }
}

#[tokio::test]
async fn cancelling_an_unknown_operation_does_not_create_progress() {
    use launcher_core::error::ErrorCode;
    let service = InstallationService::new(Endpoints::production()).unwrap();
    let mut events = service.subscribe();
    assert_eq!(
        service.cancel(123).unwrap_err().code,
        ErrorCode::InstallOperationUnknown
    );
    assert!(events.try_recv().is_err());
    assert_ne!(InstallPhase::Resolving, InstallPhase::Finalizing);
}
