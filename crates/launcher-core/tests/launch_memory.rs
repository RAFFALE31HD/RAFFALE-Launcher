//! Spec 006 instance memory preference storage and lifecycle.

use std::{collections::BTreeMap, fs};

use launcher_core::{
    error::ErrorCode,
    install::{
        archive::RelativePath, coordination::PackMutationGuard, endpoints::Endpoints,
        platform::CompatibilityMode, service::InstallationService, storage::Storage,
    },
    launch::preferences::{instance_memory, resolve, set_instance_memory},
    memory::MemoryBounds,
    modpacks::{
        model::{Inventory, InventoryStatus},
        remove::remove,
        store::write_inventory,
    },
    paths::AppPaths,
    settings::{GameWindowBehavior, service::SettingsService},
};

const PACK: &str = "pack";

struct Fixture {
    temp: tempfile::TempDir,
    paths: AppPaths,
    settings: SettingsService,
    install: InstallationService,
    bounds: MemoryBounds,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let paths =
            AppPaths::from_parts(temp.path().join("config"), temp.path().join("data"), None);
        let bounds = MemoryBounds::from_total_mib(8192);
        let (settings, _) = SettingsService::start(paths.clone(), bounds, None);
        Self {
            temp,
            paths,
            settings,
            install: InstallationService::new(Endpoints::production()).unwrap(),
            bounds,
        }
    }

    fn storage(&self) -> Storage {
        Storage::new(&self.settings.data_dir()).unwrap()
    }

    fn seed(&self, generation: u64) {
        write_inventory(
            &self.storage(),
            &Inventory {
                pack_id: PACK.into(),
                installed_version: Some(format!("{generation}.0")),
                status: InventoryStatus::Complete,
                generation,
                manifest_digest: Some("a".repeat(64)),
                release_evidence: None,
                compatibility_mode: CompatibilityMode::Native,
                prepared_game_generation: Some("b".repeat(64)),
                entries: Vec::new(),
                optional_choices: BTreeMap::new(),
            },
        )
        .unwrap();
    }

    fn revision(&self) -> String {
        self.settings
            .lease_data_root()
            .unwrap()
            .revision()
            .to_owned()
    }

    fn guard(&self) -> PackMutationGuard {
        self.install
            .admit_pack(
                self.settings.lease_data_root().unwrap(),
                &RelativePath::new(PACK).unwrap(),
            )
            .unwrap()
    }
}

#[test]
fn older_profile_follows_global_until_an_override_is_saved_and_can_follow_it_again() {
    let mut fixture = Fixture::new();
    fs::create_dir_all(fixture.paths.config_dir()).unwrap();
    fs::write(
        fixture.paths.settings_file(),
        br#"{"schemaVersion":1,"dataDir":null,"maxMemoryMib":3072}"#,
    )
    .unwrap();
    (fixture.settings, _) = SettingsService::start(fixture.paths.clone(), fixture.bounds, None);
    fixture.seed(1);
    let guard = fixture.guard();
    let revision = fixture.revision();
    let memory = instance_memory(&fixture.settings, &guard).unwrap();
    assert_eq!(memory.override_max_mib, None);
    assert_eq!(memory.global_max_mib, 3072);
    assert_eq!(memory.effective_max_mib, memory.global_max_mib);

    let selected = fixture.bounds.max_mib;
    let memory =
        set_instance_memory(&fixture.settings, &guard, &revision, 1, Some(selected)).unwrap();
    assert_eq!(memory.override_max_mib, Some(selected));
    assert_eq!(memory.effective_max_mib, selected);
    drop(guard);

    (fixture.settings, _) = SettingsService::start(fixture.paths.clone(), fixture.bounds, None);
    let guard = fixture.guard();
    let revision = fixture.revision();
    assert_eq!(instance_memory(&fixture.settings, &guard).unwrap(), memory);
    let memory = set_instance_memory(&fixture.settings, &guard, &revision, 1, None).unwrap();
    assert_eq!(memory.override_max_mib, None);
    assert_eq!(memory.effective_max_mib, memory.global_max_mib);

    fixture
        .settings
        .set_max_memory(fixture.bounds.min_mib)
        .unwrap();
    let memory = instance_memory(&fixture.settings, &guard).unwrap();
    assert_eq!(memory.override_max_mib, None);
    assert_eq!(memory.effective_max_mib, fixture.bounds.min_mib);
}

#[test]
fn invalid_requests_keep_the_saved_selection_and_invalid_saved_memory_blocks_launch() {
    let mut fixture = Fixture::new();
    fixture.seed(1);
    let revision = fixture.revision();
    let guard = fixture.guard();
    let bounds = fixture.bounds;
    set_instance_memory(
        &fixture.settings,
        &guard,
        &revision,
        1,
        Some(bounds.min_mib),
    )
    .unwrap();
    for invalid in [
        bounds.min_mib - 1,
        bounds.min_mib + 1,
        bounds.max_mib + bounds.step_mib,
    ] {
        assert_eq!(
            set_instance_memory(&fixture.settings, &guard, &revision, 1, Some(invalid))
                .unwrap_err()
                .code,
            ErrorCode::MemoryOutOfRange
        );
        assert_eq!(
            instance_memory(&fixture.settings, &guard)
                .unwrap()
                .override_max_mib,
            Some(bounds.min_mib)
        );
    }
    set_instance_memory(
        &fixture.settings,
        &guard,
        &revision,
        1,
        Some(bounds.max_mib),
    )
    .unwrap();
    drop(guard);

    let smaller = MemoryBounds::from_total_mib(u64::from(bounds.total_mib / 2));
    (fixture.settings, _) = SettingsService::start(fixture.paths.clone(), smaller, None);
    let guard = fixture.guard();
    assert_eq!(
        instance_memory(&fixture.settings, &guard)
            .unwrap()
            .override_max_mib,
        Some(bounds.max_mib)
    );
    assert_eq!(
        resolve(&fixture.settings, &guard).unwrap_err().code,
        ErrorCode::MemoryOutOfRange
    );
    set_instance_memory(&fixture.settings, &guard, &fixture.revision(), 1, None).unwrap();
    assert!(resolve(&fixture.settings, &guard).is_ok());
}

#[test]
fn update_and_relocation_keep_the_override_and_invalidate_old_selectors() {
    let fixture = Fixture::new();
    fixture.seed(1);
    let first_revision = fixture.revision();
    let selected = fixture.bounds.max_mib;
    set_instance_memory(
        &fixture.settings,
        &fixture.guard(),
        &first_revision,
        1,
        Some(selected),
    )
    .unwrap();
    fixture.seed(2);
    assert_eq!(
        set_instance_memory(
            &fixture.settings,
            &fixture.guard(),
            &first_revision,
            1,
            None
        )
        .unwrap_err()
        .code,
        ErrorCode::LaunchSelectionStale
    );

    fixture
        .settings
        .move_data_dir(&fixture.temp.path().join("moved"), &mut |_| {})
        .unwrap();
    let guard = fixture.guard();
    assert_ne!(fixture.revision(), first_revision);
    assert_eq!(
        set_instance_memory(&fixture.settings, &guard, &first_revision, 2, None)
            .unwrap_err()
            .code,
        ErrorCode::LaunchSelectionStale
    );
    assert_eq!(
        instance_memory(&fixture.settings, &guard)
            .unwrap()
            .effective_max_mib,
        selected
    );
}

#[test]
fn confirmed_removal_and_reinstall_reset_the_override() {
    let fixture = Fixture::new();
    fixture.seed(1);
    let revision = fixture.revision();
    let guard = fixture.guard();
    let selected = fixture.bounds.max_mib;
    set_instance_memory(&fixture.settings, &guard, &revision, 1, Some(selected)).unwrap();

    let storage = fixture.storage();
    assert_eq!(
        remove(&storage, PACK, 2).unwrap_err().code,
        ErrorCode::ModpackConfirmationExpired
    );
    assert_eq!(
        instance_memory(&fixture.settings, &guard)
            .unwrap()
            .override_max_mib,
        Some(selected)
    );
    let retained = remove(&storage, PACK, 1).unwrap();
    assert_eq!(
        remove(&storage, PACK, 1).unwrap().retained_id,
        retained.retained_id
    );
    drop(guard);

    fixture.seed(2);
    let guard = fixture.guard();
    assert_eq!(
        set_instance_memory(&fixture.settings, &guard, &revision, 1, Some(selected))
            .unwrap_err()
            .code,
        ErrorCode::LaunchSelectionStale
    );
    let memory = instance_memory(&fixture.settings, &guard).unwrap();
    assert_eq!(memory.override_max_mib, None);
    assert_eq!(memory.effective_max_mib, memory.global_max_mib);
}

#[test]
fn resolved_preferences_capture_the_window_choice_for_that_launch() {
    let fixture = Fixture::new();
    fixture.seed(1);
    let guard = fixture.guard();
    let first = resolve(&fixture.settings, &guard).unwrap();
    fixture
        .settings
        .set_game_window_behavior(GameWindowBehavior::Minimize)
        .unwrap();
    let next = resolve(&fixture.settings, &guard).unwrap();

    assert_eq!(first.window_behavior, GameWindowBehavior::KeepVisible);
    assert_eq!(next.window_behavior, GameWindowBehavior::Minimize);
    assert_eq!(first.memory, next.memory);
}
