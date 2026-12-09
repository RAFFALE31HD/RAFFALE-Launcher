#![allow(dead_code)]

#[path = "modpacks.rs"]
mod support;

use std::{path::PathBuf, sync::Arc, time::Duration};

use launcher_core::{
    catalog::CatalogService,
    install::{
        endpoints::{Endpoints, JAVA_INDEX},
        model::hex,
        service::InstallationService,
    },
    memory::MemoryBounds,
    modpacks::{
        progress::{ModpackInstanceView, ModpackProgress},
        service::ModpackService,
    },
    paths::AppPaths,
    settings::service::{DataRootLease, SettingsService},
};
use serde_json::{Value, json};
use sha1::{Digest as _, Sha1};
use tokio::sync::broadcast;
use wiremock::{MockServer, ResponseTemplate};

pub use support::PACK_ID;
use support::PAYLOAD_PREFIX;
#[allow(
    unused_imports,
    reason = "individual workflow test binaries only use their own fixtures"
)]
pub use support::{Fixtures, Publication, fixture, publication, response};

pub const GAME_INDEX: &str = "/mc/game/version_manifest_v2.json";
pub const TIMEOUT: Duration = Duration::from_secs(15);

pub struct Workflow {
    pub fixtures: Fixtures,
    pub downloads: MockServer,
    pub catalog: CatalogService,
    pub service: ModpackService,
    pub settings: Arc<SettingsService>,
}

impl Workflow {
    pub async fn new() -> Self {
        Self::with_java(b"fixture java", &[]).await
    }

    pub async fn with_java(java: &[u8], game_arguments: &[&str]) -> Self {
        let fixtures = Fixtures::new().await;
        let downloads = MockServer::start().await;
        Publication::V1.mount(&downloads, 5).await;
        support::publication(&fixtures.server, Publication::V1.signed(), 5).await;
        mount_game(&downloads, java, game_arguments).await;
        let catalog = fixtures.catalog_service();
        assert_eq!(catalog.refresh().await.publication_revision, Some(1));
        let game =
            InstallationService::new(Endpoints::fixture(downloads.uri().parse().unwrap()).unwrap())
                .unwrap();
        let paths = AppPaths::from_parts(
            fixtures.config.path().to_path_buf(),
            fixtures.data.path().to_path_buf(),
            None,
        );
        let (settings, _) = SettingsService::start(paths, MemoryBounds::from_total_mib(8192), None);
        let service = ModpackService::new(game, catalog.clone());
        Self {
            fixtures,
            downloads,
            catalog,
            service,
            settings: Arc::new(settings),
        }
    }

    pub fn lease(&self) -> DataRootLease {
        self.settings.lease_data_root().unwrap()
    }

    pub fn root(&self) -> PathBuf {
        self.settings.data_dir()
    }

    pub fn instance(&self) -> PathBuf {
        self.root().join("instances").join(PACK_ID)
    }

    pub async fn view(&self) -> ModpackInstanceView {
        self.service
            .instances(&self.root())
            .await
            .unwrap()
            .instances
            .into_iter()
            .find(|entry| entry.pack_id == PACK_ID)
            .unwrap()
    }

    pub async fn install(&self) -> ModpackProgress {
        self.service
            .install(
                self.lease(),
                PACK_ID,
                "1",
                1,
                launcher_core::install::platform::CompatibilityMode::Native,
            )
            .await
            .unwrap()
    }

    pub async fn publish_v2(&self) {
        Publication::V2.mount(&self.downloads, 4).await;
        support::publication(&self.fixtures.server, Publication::V2.signed(), 4).await;
        assert_eq!(self.catalog.refresh().await.publication_revision, Some(2));
    }

    pub async fn payload_requests(&self) -> Vec<String> {
        let mut requests: Vec<_> = self
            .downloads
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter_map(|request| {
                request
                    .url
                    .path()
                    .strip_prefix(PAYLOAD_PREFIX)
                    .map(str::to_owned)
            })
            .collect();
        requests.sort_unstable();
        requests
    }
}

pub fn payload(name: &str) -> Vec<u8> {
    support::fixture(&format!("payloads/{name}"))
}

pub async fn run(
    mut events: broadcast::Receiver<ModpackProgress>,
    operation_id: u32,
) -> Vec<ModpackProgress> {
    tokio::time::timeout(TIMEOUT, async {
        let mut progress = Vec::new();
        loop {
            let event = events.recv().await.unwrap();
            if event.operation_id != operation_id {
                continue;
            }
            let terminal = !event.state.active();
            progress.push(event);
            if terminal {
                return progress;
            }
        }
    })
    .await
    .expect("modpack operation did not terminate")
}

async fn mount_game(server: &MockServer, java: &[u8], game_arguments: &[&str]) {
    fn reference(host: &str, path: &str, bytes: &[u8]) -> Value {
        json!({"url": format!("https://{host}{path}"), "sha1": hex(&Sha1::digest(bytes)), "size": bytes.len()})
    }

    let metadata = "piston-meta.mojang.com";
    let data = "piston-data.mojang.com";
    let assets = br#"{"objects":{}}"#;
    let mut asset_ref = reference(metadata, "/fixture/assets", assets);
    asset_ref["id"] = "fixture".into();
    let java_ref = reference(data, "/fixture/java", java);
    let executable = json!({"type": "file", "executable": true, "downloads": {"raw": java_ref}});
    let runtime =
        serde_json::to_vec(&json!({"files": {"bin/java": executable, "bin/java.exe": executable}}))
            .unwrap();
    let runtime_ref = reference(metadata, "/fixture/runtime", &runtime);
    let component = "java-runtime-delta";
    let runtime_entry = json!({component: [{"manifest": runtime_ref, "version": {"name":"21.0.1","released":"2024-01-01"}}]});
    let java_index: serde_json::Map<_, _> = [
        "linux",
        "linux-i386",
        "mac-os",
        "mac-os-arm64",
        "windows-x64",
        "windows-arm64",
        "windows-x86",
    ]
    .into_iter()
    .map(|platform| (platform.to_owned(), runtime_entry.clone()))
    .collect();
    let game = serde_json::to_vec(&json!({
        "id": "1.21.1", "type": "release", "mainClass": "fixture.Main", "libraries": [],
        "downloads": {"client": reference(data, "/fixture/client", b"fixture client")},
        "javaVersion": {"component":component,"majorVersion":21}, "assetIndex": asset_ref,
        "arguments": {"game": game_arguments, "jvm":["-cp", "${classpath}"]},
    }))
    .unwrap();
    let mut game_ref = reference(metadata, "/fixture/game", &game);
    game_ref["id"] = "1.21.1".into();
    let version_index = json!({"latest":{"release":"1.21.1"},"versions":[game_ref]});
    let fabric = json!({"id":"fabric-loader-0.20.1-1.21.1","inheritsFrom":"1.21.1","mainClass":"fixture.Fabric"});
    for (route, bytes) in [
        (GAME_INDEX, serde_json::to_vec(&version_index).unwrap()),
        ("/fixture/game", game),
        ("/fixture/assets", assets.to_vec()),
        ("/fixture/runtime", runtime),
        ("/fixture/client", b"fixture client".to_vec()),
        ("/fixture/java", java.to_vec()),
        (
            url::Url::parse(JAVA_INDEX).unwrap().path(),
            serde_json::to_vec(&java_index).unwrap(),
        ),
        (
            "/v2/versions/loader/1.21.1/0.20.1/profile/json",
            serde_json::to_vec(&fabric).unwrap(),
        ),
    ] {
        support::response(
            server,
            route,
            ResponseTemplate::new(200).set_body_bytes(bytes),
            10,
        )
        .await;
    }
}

impl Workflow {
    pub fn reopened_service(&self) -> ModpackService {
        let game = InstallationService::new(
            Endpoints::fixture(self.downloads.uri().parse().unwrap()).unwrap(),
        )
        .unwrap();
        ModpackService::new(game, self.fixtures.catalog_service())
    }
}
