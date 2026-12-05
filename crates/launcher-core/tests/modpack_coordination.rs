use std::{collections::BTreeMap, fs, path::PathBuf};

use launcher_core::{
    error::ErrorCode,
    install::{
        archive::RelativePath,
        endpoints::Endpoints,
        launch::LaunchHandoff,
        model::{Artifact, ArtifactRole, Digest, hex},
        platform::{Architecture, CompatibilityMode, OperatingSystem, Platform},
        resolve::{InstallTarget, Recipe},
        service::InstallationService,
        storage::Storage,
    },
    memory::MemoryBounds,
    modpacks::{
        model::{Inventory, InventoryStatus},
        store::{read_inventory, write_inventory},
    },
    paths::AppPaths,
    settings::service::SettingsService,
};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadyRecord {
    recipe: Recipe,
    ready: bool,
    derived_files: [(); 0],
}

struct Fixture {
    home: tempfile::TempDir,
    settings: SettingsService,
    service: InstallationService,
    target: InstallTarget,
}

impl Fixture {
    fn new() -> Self {
        Self::with_endpoints(Endpoints::production())
    }

    fn with_endpoints(endpoints: Endpoints) -> Self {
        let home = tempfile::tempdir().unwrap();
        let paths =
            AppPaths::from_parts(home.path().join("config"), home.path().join("data"), None);
        let (settings, _) = SettingsService::start(paths, MemoryBounds::from_total_mib(8192), None);
        Self {
            home,
            settings,
            service: InstallationService::new(endpoints).unwrap(),
            target: InstallTarget {
                instance: RelativePath::new("pack").unwrap(),
                minecraft: "fixture".into(),
                loader: None,
                pack_version: Some("1.0.0".into()),
                java_major: None,
                platform: Platform::new(
                    OperatingSystem::Linux,
                    Architecture::X64,
                    Architecture::X64,
                    "fixture".into(),
                ),
            },
        }
    }

    fn instance(&self) -> PathBuf {
        self.settings.data_dir().join("instances/pack")
    }

    fn game_file(&self) -> PathBuf {
        self.settings
            .data_dir()
            .join("versions/fixture/fixture.jar")
    }

    fn seed_game(&self) -> Vec<u8> {
        let client = RelativePath::new("versions/fixture/fixture.jar").unwrap();
        let contents = b"pinned game";
        let recipe = Recipe {
            schema_version: 1,
            target: self.target.clone(),
            handoff: LaunchHandoff {
                java: RelativePath::new("runtimes/fixture/java").unwrap(),
                minecraft: self.target.minecraft.clone(),
                loader_version_id: None,
                main_class: "example.Main".into(),
                classpath: vec![client.clone()],
                native_directories: vec![],
                asset_index: "fixture".into(),
                jvm: vec![],
                game: vec![],
                logging: None,
            },
            artifacts: vec![Artifact {
                destination: client,
                role: ArtifactRole::Game,
                source: "https://piston-data.mojang.com/fixture".parse().unwrap(),
                size: Some(contents.len().try_into().unwrap()),
                hashes: vec![Digest::sha256(&hex(&Sha256::digest(contents))).unwrap()],
            }],
            executables: vec![],
            projects: vec![],
            natives: vec![],
            embedded: vec![],
            processors: None,
        };
        fs::create_dir_all(self.game_file().parent().unwrap()).unwrap();
        fs::write(self.game_file(), contents).unwrap();
        fs::create_dir_all(self.instance()).unwrap();
        let record = serde_json::to_vec(&ReadyRecord {
            recipe,
            ready: true,
            derived_files: [],
        })
        .unwrap();
        fs::write(self.instance().join("game-install.json"), &record).unwrap();
        record
    }

    fn seed_inventory(&self, generation: u64, game_generation: &str) -> Vec<u8> {
        write_inventory(
            &Storage::new(&self.settings.data_dir()).unwrap(),
            &Inventory {
                pack_id: "pack".into(),
                installed_version: Some("1.0.0".into()),
                status: InventoryStatus::Complete,
                generation,
                manifest_digest: Some("a".repeat(64)),
                release_evidence: None,
                compatibility_mode: CompatibilityMode::Native,
                prepared_game_generation: Some(game_generation.into()),
                entries: Vec::new(),
                optional_choices: BTreeMap::new(),
            },
        )
        .unwrap();
        fs::read(self.instance().join("instance.json")).unwrap()
    }
}

#[tokio::test]
async fn standalone_cannot_switch_the_target_of_an_idle_complete_pack() {
    let fixture = Fixture::new();
    let game = fixture.seed_game();
    let inventory = fixture.seed_inventory(7, &hex(&Sha256::digest(&game)));
    let target = InstallTarget {
        minecraft: "different".into(),
        ..fixture.target.clone()
    };

    assert_eq!(
        fixture
            .service
            .start(fixture.settings.lease_data_root().unwrap(), target)
            .unwrap_err()
            .code,
        ErrorCode::InstallTargetChanged
    );
    assert_eq!(
        fs::read(fixture.instance().join("game-install.json")).unwrap(),
        game
    );
    assert_eq!(
        fs::read(fixture.instance().join("instance.json")).unwrap(),
        inventory
    );
    assert_eq!(fs::read(fixture.game_file()).unwrap(), b"pinned game");
    assert!(
        !fixture
            .instance()
            .join("game-install-pending.json")
            .exists()
    );
}

#[tokio::test]
async fn pack_admission_excludes_standalone_work_and_relocation() {
    let fixture = Fixture::new();
    let game = fixture.seed_game();
    fixture.seed_inventory(7, &hex(&Sha256::digest(&game)));
    let pack = &fixture.target.instance;
    let guard = fixture
        .service
        .admit_pack(fixture.settings.lease_data_root().unwrap(), pack)
        .unwrap();
    let other_service = InstallationService::new(Endpoints::production()).unwrap();

    assert_eq!(
        other_service
            .start(
                fixture.settings.lease_data_root().unwrap(),
                fixture.target.clone(),
            )
            .unwrap_err()
            .code,
        ErrorCode::InstallBusy
    );
    assert_eq!(
        other_service
            .resume(fixture.settings.lease_data_root().unwrap(), pack)
            .unwrap_err()
            .code,
        ErrorCode::InstallBusy
    );
    assert_eq!(
        other_service
            .repair(fixture.settings.lease_data_root().unwrap(), pack)
            .unwrap_err()
            .code,
        ErrorCode::InstallBusy
    );
    assert_eq!(
        other_service
            .admit_pack(fixture.settings.lease_data_root().unwrap(), pack)
            .unwrap_err()
            .code,
        ErrorCode::InstallBusy
    );
    let another = RelativePath::new("another").unwrap();
    drop(
        other_service
            .admit_pack(fixture.settings.lease_data_root().unwrap(), &another)
            .unwrap(),
    );

    let destination = fixture.home.path().join("moved-data");
    assert_eq!(
        fixture
            .settings
            .move_data_dir(&destination, &mut |_| {})
            .unwrap_err()
            .code(),
        ErrorCode::DataDirMoveInProgress
    );
    assert_eq!(
        fixture.settings.adopt_data_dir(None).unwrap_err().code(),
        ErrorCode::DataDirMoveInProgress
    );
    drop(guard);
    fixture
        .settings
        .move_data_dir(&destination, &mut |_| {})
        .unwrap();
    assert_eq!(fixture.settings.data_dir(), destination);
}

#[tokio::test]
async fn standalone_verification_excludes_pack_work_and_preserves_the_pin() {
    use launcher_core::install::progress::InstallState;

    let fixture = Fixture::new();
    let game = fixture.seed_game();
    let inventory = fixture.seed_inventory(7, &hex(&Sha256::digest(&game)));
    let pack = &fixture.target.instance;
    let mut events = fixture.service.subscribe();
    let operation = fixture
        .service
        .start(
            fixture.settings.lease_data_root().unwrap(),
            fixture.target.clone(),
        )
        .unwrap();
    assert_eq!(
        fixture
            .service
            .admit_pack(fixture.settings.lease_data_root().unwrap(), pack)
            .unwrap_err()
            .code,
        ErrorCode::InstallBusy
    );
    let terminal = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.operation_id == operation.operation_id && event.state != InstallState::Running
            {
                break event;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(terminal.state, InstallState::Succeeded, "{terminal:?}");
    drop(
        fixture
            .service
            .admit_pack(fixture.settings.lease_data_root().unwrap(), pack)
            .unwrap(),
    );
    assert_eq!(
        fs::read(fixture.instance().join("game-install.json")).unwrap(),
        game
    );
    assert_eq!(
        fs::read(fixture.instance().join("instance.json")).unwrap(),
        inventory
    );
    assert_eq!(fs::read(fixture.game_file()).unwrap(), b"pinned game");
}

#[tokio::test]
async fn admitted_game_preparation_reuses_the_pin_without_relocking() {
    use launcher_core::install::progress::{InstallPhase, InstallState};
    use tokio_util::sync::CancellationToken;

    let fixture = Fixture::new();
    let game = fixture.seed_game();
    let generation = hex(&Sha256::digest(&game));
    fixture.seed_inventory(7, &generation);
    let mut guard = fixture
        .service
        .admit_pack(
            fixture.settings.lease_data_root().unwrap(),
            &fixture.target.instance,
        )
        .unwrap();
    let mut events = fixture.service.subscribe();
    let cancellation = CancellationToken::new();

    assert_eq!(
        fixture.service.ready_game_generation(&guard).unwrap(),
        Some(generation.clone())
    );
    fixture
        .service
        .verify_admitted_game(&guard, &generation, &cancellation)
        .await
        .unwrap();
    let next_pack_release = InstallTarget {
        pack_version: Some("2.0.0".into()),
        ..fixture.target.clone()
    };
    let verified = fixture
        .service
        .prepare_admitted_game(&mut guard, next_pack_release, &cancellation)
        .await
        .unwrap();
    assert_eq!(verified, generation);
    let started = events.recv().await.unwrap();
    assert_eq!(started.phase, InstallPhase::Checking);
    assert_eq!(started.state, InstallState::Running);
    let mut terminal = events.recv().await.unwrap();
    while terminal.state == InstallState::Running {
        terminal = events.recv().await.unwrap();
    }
    assert_eq!(terminal.operation_id, started.operation_id);
    assert_eq!(terminal.state, InstallState::Succeeded);

    assert_eq!(
        fixture
            .service
            .admit_pack(
                fixture.settings.lease_data_root().unwrap(),
                &fixture.target.instance,
            )
            .unwrap_err()
            .code,
        ErrorCode::InstallBusy
    );
    cancellation.cancel();
    assert!(
        fixture
            .service
            .prepare_admitted_game(&mut guard, fixture.target.clone(), &cancellation)
            .await
            .is_err()
    );
    assert_eq!(
        std::iter::from_fn(|| events.try_recv().ok())
            .last()
            .unwrap()
            .state,
        InstallState::Cancelled
    );
    assert_eq!(
        fs::read(fixture.instance().join("game-install.json")).unwrap(),
        game
    );
}

#[test]
fn admission_rejects_a_stale_plan_baseline() {
    let fixture = Fixture::new();
    let game = fixture.seed_game();
    fixture.seed_inventory(7, &hex(&Sha256::digest(&game)));
    let guard = fixture
        .service
        .admit_pack(
            fixture.settings.lease_data_root().unwrap(),
            &fixture.target.instance,
        )
        .unwrap();
    assert_eq!(
        guard.check_baseline(Some(6)).unwrap_err().code,
        ErrorCode::InstallTargetChanged
    );
    assert_eq!(
        guard.check_baseline(None).unwrap_err().code,
        ErrorCode::InstallTargetChanged
    );
    guard.check_baseline(Some(7)).unwrap();
}

#[tokio::test]
async fn delegated_repair_requires_an_incomplete_inventory_and_keeps_the_game_pin() {
    use launcher_core::install::progress::{InstallPhase, InstallState};
    use tokio_util::sync::CancellationToken;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    let server = MockServer::start().await;
    let fixture =
        Fixture::with_endpoints(Endpoints::fixture(server.uri().parse().unwrap()).unwrap());
    let game = fixture.seed_game();
    let generation = hex(&Sha256::digest(&game));
    let original = fixture.seed_inventory(7, &generation);
    fs::write(fixture.game_file(), b"damaged").unwrap();

    let mut guard = fixture
        .service
        .admit_pack(
            fixture.settings.lease_data_root().unwrap(),
            &fixture.target.instance,
        )
        .unwrap();
    let cancellation = CancellationToken::new();
    assert_eq!(
        fixture
            .service
            .prepare_admitted_game(&mut guard, fixture.target.clone(), &cancellation)
            .await
            .unwrap_err()
            .code,
        ErrorCode::InstallIntegrityFailed
    );
    assert_eq!(fs::read(fixture.game_file()).unwrap(), b"damaged");
    assert_eq!(
        fs::read(fixture.instance().join("instance.json")).unwrap(),
        original
    );
    assert!(
        !fixture
            .instance()
            .join("game-install-pending.json")
            .exists()
    );

    let storage = Storage::new(guard.root()).unwrap();
    let mut inventory = read_inventory(&storage, guard.pack().as_str())
        .unwrap()
        .unwrap();
    inventory.status = InventoryStatus::Incomplete;
    write_inventory(&storage, &inventory).unwrap();
    guard.check_baseline(Some(7)).unwrap();
    Mock::given(method("GET"))
        .and(path("/fixture"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"pinned game"))
        .expect(1)
        .mount(&server)
        .await;

    let mut events = fixture.service.subscribe();
    let repaired = fixture
        .service
        .prepare_admitted_game(&mut guard, fixture.target.clone(), &cancellation)
        .await
        .unwrap();
    assert_eq!(repaired, generation);
    assert_eq!(fs::read(fixture.game_file()).unwrap(), b"pinned game");
    assert_eq!(
        fs::read(fixture.instance().join("game-install.json")).unwrap(),
        game
    );
    assert_eq!(
        read_inventory(&storage, guard.pack().as_str()).unwrap(),
        Some(inventory)
    );
    assert!(
        !fixture
            .instance()
            .join("game-install-pending.json")
            .exists()
    );

    let mut downloaded = false;
    while let Ok(event) = events.try_recv() {
        downloaded |= event.phase == InstallPhase::Downloading;
        if event.state == InstallState::Succeeded {
            assert!(downloaded);
            return;
        }
    }
    panic!("delegated repair did not publish a successful terminal event");
}
