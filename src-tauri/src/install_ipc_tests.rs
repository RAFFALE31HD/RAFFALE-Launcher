use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use launcher_core::{
    catalog::CatalogService,
    error::ErrorCode,
    install::progress::InstallState,
    install::{archive::RelativePath, endpoints::Endpoints, service::InstallationService},
    logging,
    memory::MemoryBounds,
    paths::AppPaths,
    settings::service::SettingsService,
};
use serde_json::{Value, json};
use tauri::{
    WebviewWindowBuilder,
    ipc::CallbackFn,
    test::{INVOKE_KEY, get_ipc_response, mock_builder, mock_context, noop_assets},
    webview::InvokeRequest,
};

use crate::{commands, state::AppState};

#[test]
fn resume_and_repair_ipc_start_on_the_runtime() {
    let root = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_parts(root.path().join("config"), root.path().join("data"), None);
    let catalog = CatalogService::new(
        Err(ErrorCode::CatalogNotConfigured),
        paths.config_dir().to_path_buf(),
        None,
    );
    let (settings, recovered) =
        SettingsService::start(paths, MemoryBounds::from_total_mib(8192), None);
    let data = settings.data_dir();
    let (log_guard, log) = logging::init(&data.join("logs"), None);
    let installer = InstallationService::new(Endpoints::production()).unwrap();
    let mut events = installer.subscribe();
    seed_record(&data, "resume", false);
    seed_record(&data, "repair", true);
    let lease = settings.lease_data_root().unwrap();
    let resume = RelativePath::new("resume").unwrap();
    assert_eq!(
        installer.resume(lease, &resume).unwrap_err().code,
        ErrorCode::Internal
    );

    let app = mock_builder()
        .manage(AppState::new(
            Err(ErrorCode::Internal),
            settings,
            catalog,
            Ok(installer),
            log,
            Instant::now(),
            recovered,
        ))
        .invoke_handler(tauri::generate_handler![
            commands::game_install_resume,
            commands::game_install_repair,
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", tauri::WebviewUrl::default())
        .build()
        .unwrap();

    for (cmd, pack, phase) in [
        ("game_install_resume", "resume", "resolving"),
        ("game_install_repair", "repair", "checking"),
    ] {
        let response: Value = get_ipc_response(
            &window,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: json!({"packId": pack}).into(),
                headers: tauri::http::HeaderMap::new(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .unwrap()
        .deserialize()
        .unwrap();
        assert_eq!(response["packId"], pack);
        assert_eq!(response["phase"], phase);
        assert_eq!(response["state"], "running");
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut finished = 0;
    while finished < 2 {
        assert!(Instant::now() < deadline, "IPC installation timed out");
        if let Ok(progress) = events.try_recv() {
            match progress.state {
                InstallState::Succeeded => finished += 1,
                InstallState::Failed | InstallState::Cancelled => {
                    panic!("IPC installation did not complete: {:?}", progress.issue);
                }
                InstallState::Running | InstallState::Cancelling => {}
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    drop(log_guard);
}

fn seed_record(data: &Path, pack: &str, ready: bool) {
    let instance = data.join("instances").join(pack);
    fs::create_dir_all(&instance).unwrap();
    let path = instance.join(if ready {
        "game-install.json"
    } else {
        "game-install-pending.json"
    });
    let record = json!({
        "recipe": {
            "schemaVersion": 1,
            "target": {
                "instance": pack, "minecraft": "test",
                "platform": {"os": "linux", "host": "x64", "execution": "x64",
                    "osVersion": "", "compatibility": "native"}
            },
            "handoff": {
                "java": "runtimes/test/linux/pinned/bin/java", "minecraft": "test",
                "mainClass": "example.Main", "classpath": [], "nativeDirectories": [],
                "assetIndex": "test", "jvm": [], "game": []
            },
            "artifacts": [], "executables": [], "projects": [], "natives": []
        },
        "ready": ready,
        "derivedFiles": []
    });
    fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
}
