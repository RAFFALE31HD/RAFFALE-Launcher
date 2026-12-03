#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires native Bubblewrap user namespaces and is run during package qualification"]
async fn linux_runner_denies_host_writes_and_allows_the_owned_stage() {
    use launcher_core::install::processor_isolation::ProcessorIsolation;
    use tokio_util::sync::CancellationToken;

    let root = tempfile::tempdir().unwrap();
    let stage = root.path().join("stage");
    let sentinel = root.path().join("sentinel");
    std::fs::create_dir(&stage).unwrap();
    std::fs::write(&sentinel, b"unchanged").unwrap();
    let runner = ProcessorIsolation::detect().unwrap();
    runner
        .verify(&stage, &sentinel, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"unchanged");
}
