use launcher_core::install::{
    archive::RelativePath,
    launch::LaunchHandoff,
    loaders::{LoaderFamily, ProfileIdentity, profile::parse_profile},
    mojang::{parse_game, select_version},
    platform::{Architecture, OperatingSystem, Platform},
};

#[path = "support/install.rs"]
mod support;

#[test]
fn launch_handoff_uses_the_managed_java_and_pinned_loader_without_a_token() {
    let reference =
        select_version(&support::fixture("version-index.json"), Some("1.21.1")).unwrap();
    let platform = Platform::new(
        OperatingSystem::Linux,
        Architecture::X64,
        Architecture::X64,
        "6.12".into(),
    );
    let game = parse_game(
        &support::fixture("minecraft-1.21.1.json"),
        &reference,
        &platform,
    )
    .unwrap();
    let target = ProfileIdentity::new(LoaderFamily::Fabric, "1.21.1", "0.20.1").unwrap();
    let profile =
        parse_profile(&support::fixture("fabric-profile.json"), &target, &platform).unwrap();
    let java = RelativePath::new("runtimes/java-runtime-delta/linux/pinned/bin/java").unwrap();
    let mut handoff = LaunchHandoff::from_game(&game, java.clone());
    handoff.apply_loader(&profile).unwrap();
    assert_eq!(handoff.java, java);
    assert_eq!(handoff.minecraft, "1.21.1");
    assert!(handoff.main_class.ends_with("KnotClient"));
    assert!(
        handoff
            .game
            .iter()
            .any(|arg| arg.contains("${auth_access_token}"))
    );

    let restored =
        serde_json::from_slice::<LaunchHandoff>(&serde_json::to_vec(&handoff).unwrap()).unwrap();
    assert_eq!(restored, handoff);
}

#[tokio::test]
async fn a_new_service_reopens_the_verified_launch_handoff_offline() {
    use launcher_core::install::{endpoints::Endpoints, service::InstallationService};

    let root = tempfile::tempdir().unwrap();
    let service = InstallationService::new(Endpoints::production()).unwrap();
    let pack = RelativePath::new("pack").unwrap();
    assert!(service.offline_handoff(root.path(), &pack).await.is_err());
}

#[tokio::test]
async fn initial_install_offline_reopen_and_repair_use_the_same_inventory() {
    use launcher_core::{
        install::{
            endpoints::Endpoints, progress::InstallReadiness, resolve::InstallTarget,
            service::InstallationService,
        },
        memory::MemoryBounds,
        paths::AppPaths,
        settings::service::SettingsService,
    };
    use wiremock::MockServer;

    let server = MockServer::start().await;
    mount_vanilla(&server).await;
    let root = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_parts(root.path().join("config"), root.path().join("data"), None);
    let (settings, _) = SettingsService::start(paths, MemoryBounds::from_total_mib(8192), None);
    let endpoints = Endpoints::fixture(server.uri().parse().unwrap()).unwrap();
    let service = InstallationService::new(endpoints.clone()).unwrap();
    let mut events = service.subscribe();
    let target = InstallTarget {
        instance: RelativePath::new("fixture").unwrap(),
        minecraft: "test".into(),
        loader: None,
        pack_version: None,
        java_major: None,
        platform: Platform::new(
            OperatingSystem::Linux,
            Architecture::X64,
            Architecture::X64,
            "6.12".into(),
        ),
    };
    let pack = target.instance.clone();
    let second = RelativePath::new("second-fixture").unwrap();
    let shared_target = InstallTarget {
        instance: second.clone(),
        ..target.clone()
    };
    let operation = service
        .start(settings.lease_data_root().unwrap(), target)
        .unwrap();
    wait_for_installation(&mut events, operation.operation_id).await;
    let shared_operation = service
        .start(settings.lease_data_root().unwrap(), shared_target)
        .unwrap();
    wait_for_installation(&mut events, shared_operation.operation_id).await;
    let reopened = InstallationService::new(endpoints).unwrap();
    let root = settings.data_dir();
    let instance = root.join("instances/fixture");
    let mut interrupted_commit: serde_json::Value =
        serde_json::from_slice(&std::fs::read(instance.join("game-install.json")).unwrap())
            .unwrap();
    interrupted_commit["ready"] = false.into();
    let pending = instance.join("game-install-pending.json");
    std::fs::write(&pending, serde_json::to_vec(&interrupted_commit).unwrap()).unwrap();
    assert_eq!(
        reopened.get(&root, &pack).unwrap().readiness,
        InstallReadiness::Ready
    );
    std::fs::remove_file(pending).unwrap();
    let handoff = reopened.offline_handoff(&root, &pack).await.unwrap();
    assert_eq!(handoff.minecraft, "test");
    assert_eq!(
        std::fs::read(root.join(handoff.java.as_str())).unwrap(),
        b"managed-java"
    );
    let client = root.join("versions/test/test.jar");
    std::fs::write(&client, b"broken").unwrap();
    assert!(reopened.offline_handoff(&root, &pack).await.is_err());
    assert!(reopened.offline_handoff(&root, &second).await.is_err());

    let save = root.join("instances/fixture/saves/world");
    std::fs::create_dir_all(save.parent().unwrap()).unwrap();
    std::fs::write(&save, b"player world").unwrap();
    let mut events = reopened.subscribe();
    let repair = reopened
        .repair(settings.lease_data_root().unwrap(), &pack)
        .unwrap();
    wait_for_installation(&mut events, repair.operation_id).await;
    assert_eq!(std::fs::read(client).unwrap(), b"client");
    assert_eq!(std::fs::read(save).unwrap(), b"player world");
    assert_eq!(
        reopened.offline_handoff(&root, &pack).await.unwrap(),
        handoff
    );
    assert_eq!(
        reopened.offline_handoff(&root, &second).await.unwrap(),
        handoff
    );
}

async fn wait_for_installation(
    events: &mut tokio::sync::broadcast::Receiver<
        launcher_core::install::progress::InstallProgress,
    >,
    id: u32,
) {
    use launcher_core::install::progress::InstallState;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let progress = events.recv().await.unwrap();
            if progress.operation_id == id
                && matches!(
                    progress.state,
                    InstallState::Succeeded | InstallState::Failed | InstallState::Cancelled
                )
            {
                assert_eq!(progress.state, InstallState::Succeeded, "{progress:?}");
                break;
            }
        }
    })
    .await
    .unwrap();
}

async fn mount_vanilla(server: &wiremock::MockServer) {
    use launcher_core::install::model::hex;
    use serde_json::json;
    use sha1::{Digest as _, Sha1};
    use wiremock::ResponseTemplate;
    fn metadata(value: &serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    fn download(origin: &str, path: &str, bytes: &[u8]) -> serde_json::Value {
        json!({"url":format!("https://{origin}{path}"),"sha1":hex(&Sha1::digest(bytes)), "size":bytes.len()})
    }

    let asset_index = metadata(&json!({"objects":{}}));
    let mut index_ref = download("piston-meta.mojang.com", "/test/assets", &asset_index);
    index_ref["id"] = "local".into();
    let game = metadata(&json!({
        "id":"test","mainClass":"example.Main","libraries":[],
        "downloads":{"client":download("piston-data.mojang.com", "/test/client", b"client")},
        "javaVersion":{"component":"java-runtime-epsilon","majorVersion":25},
        "assetIndex":index_ref,"arguments":{"game":["--username","${auth_player_name}"],"jvm":["-cp","${classpath}"]}
    }));
    let mut game_ref = download("piston-meta.mojang.com", "/test/game", &game);
    game_ref["id"] = "test".into();
    let runtime = metadata(&json!({
        "files":{"bin":{"type":"directory"},"bin/java":{"type":"file", "executable":true,
        "downloads":{"raw":download("piston-data.mojang.com","/test/java",b"managed-java")}}}
    }));
    let runtime_ref = download("piston-meta.mojang.com", "/test/runtime", &runtime);
    let runtime_index = metadata(
        &json!({"linux":{"java-runtime-epsilon":[{"manifest":runtime_ref,
        "version":{"name":"25.0.1","released":"2026-12-01"}}]}}),
    );
    let java_index = url::Url::parse(launcher_core::install::endpoints::JAVA_INDEX).unwrap();
    for (path, body, count) in [
        (
            "/mc/game/version_manifest_v2.json",
            metadata(&json!({"latest":{"release":"test"},"versions":[game_ref]})),
            2,
        ),
        ("/test/game", game, 1),
        ("/test/assets", asset_index, 1),
        (java_index.path(), runtime_index, 2),
        ("/test/runtime", runtime, 1),
        ("/test/client", b"client".to_vec(), 2),
        ("/test/java", b"managed-java".to_vec(), 1),
    ] {
        support::response(
            server,
            path,
            ResponseTemplate::new(200).set_body_bytes(body),
            count,
        )
        .await;
    }
}
