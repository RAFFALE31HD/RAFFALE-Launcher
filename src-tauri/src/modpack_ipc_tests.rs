use std::{collections::BTreeMap, path::PathBuf, time::Instant};

use launcher_core::{
    catalog::CatalogService,
    error::ErrorCode,
    install::{
        endpoints::Endpoints, platform::CompatibilityMode, service::InstallationService,
        storage::Storage,
    },
    logging,
    memory::MemoryBounds,
    modpacks::{
        diff::Action,
        journal::{Journal, JournalIntent, JournalPhase, PinnedTarget, write_journal},
        model::{Inventory, InventoryStatus},
        store::write_inventory,
    },
    paths::AppPaths,
    settings::service::SettingsService,
};
use serde_json::{Value, json};
use tauri::{
    App, WebviewWindow, WebviewWindowBuilder,
    ipc::CallbackFn,
    test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets},
    webview::InvokeRequest,
};

use crate::state::AppState;

pub(super) struct Shell {
    pub(super) window: WebviewWindow<MockRuntime>,
    pub(super) data: PathBuf,
    _app: App<MockRuntime>,
    _logging: logging::LoggingGuard,
    _root: tempfile::TempDir,
}

impl Shell {
    pub(super) fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let paths =
            AppPaths::from_parts(root.path().join("config"), root.path().join("data"), None);
        let config = paths.config_dir().to_path_buf();
        let (settings, recovered) =
            SettingsService::start(paths, MemoryBounds::from_total_mib(8192), None);
        let data = settings.data_dir();
        let catalog = CatalogService::new(
            Err(ErrorCode::CatalogNotConfigured),
            config,
            Some(data.clone()),
        );
        let (log_guard, log) = logging::init(&data.join("logs"), None);
        let game = InstallationService::new(Endpoints::production()).unwrap();
        let app = mock_builder()
            .manage(AppState::new(
                Err(ErrorCode::Internal),
                settings,
                catalog,
                Ok(game),
                log,
                Instant::now(),
                recovered,
            ))
            .invoke_handler(crate::invoke_handler())
            .build(mock_context(noop_assets()))
            .unwrap();
        let window = WebviewWindowBuilder::new(&app, "main", tauri::WebviewUrl::default())
            .build()
            .unwrap();
        Self {
            window,
            data,
            _app: app,
            _logging: log_guard,
            _root: root,
        }
    }

    pub(super) fn seed_inventory(
        &self,
        id: &str,
        status: InventoryStatus,
        optional_choices: BTreeMap<String, bool>,
    ) {
        let store = Storage::new(&self.data).unwrap();
        let hash = "a".repeat(64);
        write_inventory(
            &store,
            &Inventory {
                pack_id: id.to_owned(),
                installed_version: Some("1".to_owned()),
                status,
                generation: 1,
                manifest_digest: Some(hash.clone()),
                release_evidence: None,
                compatibility_mode: CompatibilityMode::default(),
                prepared_game_generation: Some(hash),
                entries: Vec::new(),
                optional_choices,
            },
        )
        .unwrap();
    }

    pub(super) fn invoke(&self, command: &str, body: Value) -> Result<Value, Value> {
        get_ipc_response(
            &self.window,
            InvokeRequest {
                cmd: command.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: body.into(),
                headers: tauri::http::HeaderMap::new(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .map(|body| body.deserialize().unwrap())
    }

    pub(super) fn assert_missing(&self, command: &str, body: Value, key: &str) {
        let error = self.invoke(command, body).unwrap_err();
        assert!(
            error
                .as_str()
                .unwrap()
                .contains(&format!("missing required key {key}"))
        );
    }

    pub(super) fn assert_code(&self, command: &str, body: Value, code: ErrorCode) {
        let error = self.invoke(command, body).unwrap_err();
        assert_eq!(error["code"], json!(code));
        assert!(error["params"].is_object());
    }
}

#[test]
fn installs_require_exact_selectors_and_cancel_errors_are_structured() {
    let shell = Shell::new();
    shell.assert_missing(
        "modpack_install",
        json!({"packId": "fixture-pack", "publicationRevision": 1}),
        "packVersion",
    );
    shell.assert_missing(
        "modpack_install",
        json!({"packId": "fixture-pack", "packVersion": "1"}),
        "publicationRevision",
    );
    shell.assert_code(
        "modpack_cancel",
        json!({"operationId": 418}),
        ErrorCode::InstallOperationUnknown,
    );
    shell.assert_missing("modpack_resume", json!({}), "packId");
}

#[test]
fn list_distinguishes_staged_absent_complete_and_incomplete_instances() {
    let shell = Shell::new();
    let initial = shell.invoke("modpack_instances_get", json!({})).unwrap();
    assert_eq!(initial["instances"], json!([]));

    shell.seed_inventory("complete-pack", InventoryStatus::Complete, BTreeMap::new());
    shell.seed_inventory(
        "incomplete-pack",
        InventoryStatus::Incomplete,
        BTreeMap::new(),
    );

    write_journal(
        &Storage::new(&shell.data).unwrap(),
        &Journal::<Action> {
            operation_id: 1,
            intent: JournalIntent::Install,
            pack_id: "staged-pack".to_owned(),
            baseline_generation: None,
            target: PinnedTarget {
                version: "1".to_owned(),
                catalog_revision: 1,
                manifest_digest: "a".repeat(64),
                evidence_id: "b".repeat(64),
            },
            choices: BTreeMap::new(),
            compatibility_mode: CompatibilityMode::default(),
            preference_write: None,
            actions: Vec::new(),
            staged_blobs: Vec::new(),
            prepared_game_generation: None,
            phase: JournalPhase::Staging,
            last_error: None,
            committed_generation: None,
        },
        |_| Ok(()),
    )
    .unwrap();
    let view = shell.invoke("modpack_instances_get", json!({})).unwrap();
    let instances = view["instances"].as_array().unwrap();
    for (pack_id, status) in [
        ("complete-pack", "complete"),
        ("incomplete-pack", "incomplete"),
    ] {
        let instance = instances
            .iter()
            .find(|item| item["packId"] == pack_id)
            .unwrap();
        assert_eq!(instance["status"], status);
        assert_eq!(instance["installedVersion"], "1");
        assert_eq!(instance["generation"], 1);
        assert!(instance["advertisedVersion"].is_null());
    }
    let staged = instances
        .iter()
        .find(|item| item["packId"] == "staged-pack")
        .unwrap();
    assert_eq!(staged["status"], "absent");
    assert!(staged["installedVersion"].is_null());
    assert!(staged["generation"].is_null());
}
