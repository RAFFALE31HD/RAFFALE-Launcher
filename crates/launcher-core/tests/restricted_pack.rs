#[path = "support/accounts.rs"]
mod account_support;
#[path = "support/catalog.rs"]
mod public_fixture;

use std::sync::Arc;

use access_contract::{
    BINDING_DIGEST, MEMBERSHIP_REVISION, PUBLICATION_REVISION, SignedCard, SignedVariant,
};
use launcher_core::{
    access::{
        AccessClient, AccessService, SystemAccessClock, catalog::CatalogAccess,
        download::ProtectedDownloader,
    },
    accounts::{
        AccountService,
        endpoints::Endpoints,
        store::{RegisteredAccount, Registry, RegistryStore},
        token_store::{TokenStore, credential_location, namespace},
    },
    catalog::{CatalogService, CatalogSource},
    error::{AccessError, ErrorCode},
};
use secrecy::SecretString;
use serde_json::json;
use tokio_util::sync::CancellationToken;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, method, path},
};

const KEY: &str = include_str!("fixtures/restricted_catalog/fixture.pub");
const CARDS: &str = include_str!("fixtures/restricted_catalog/cards.json");
const PACK: &str = include_str!("fixtures/restricted_catalog/pack.json");
const OWNER: &str = account_support::ACCOUNT;
const OTHER: &str = "abcdef0123456789abcdef0123456789";
const MINECRAFT_AUTHORIZATION: &str = "Bearer fixture-minecraft-canary";

struct Fixture {
    _provider: MockServer,
    root: tempfile::TempDir,
    public_server: MockServer,
    protected_server: MockServer,
    accounts: AccountService,
    catalog: CatalogService,
    access: CatalogAccess,
    access_service: Arc<AccessService>,
    cancel: CancellationToken,
}

impl Fixture {
    async fn new(active: bool) -> Self {
        Self::with_key(
            active,
            KEY,
            include_bytes!("fixtures/restricted_catalog/baseline.json.minisig"),
        )
        .await
    }

    async fn with_key(active: bool, key: &str, baseline_signature: &[u8]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let provider = MockServer::start().await;
        let public_server = MockServer::start().await;
        let protected_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token":"fixture-msa", "token_type":"Bearer"
            })))
            .mount(&provider)
            .await;
        account_support::minecraft_chain(&provider, 300).await;
        let store = RegistryStore::new(root.path().join("accounts.json"));
        let vault = Arc::new(account_support::Vault::default());
        let namespace = namespace("fixture");
        vault
            .write(
                &credential_location(&namespace, OWNER),
                &SecretString::from(account_support::REFRESH_CANARY),
            )
            .unwrap();
        let mut registry = Registry::default();
        registry.active_uuid = active.then(|| OWNER.into());
        for uuid in [OWNER, OTHER] {
            registry.accounts.insert(
                uuid.into(),
                RegisteredAccount {
                    uuid: uuid.into(),
                    username: "Player".into(),
                    namespace: namespace.clone(),
                },
            );
        }
        store.save(&registry).unwrap();
        let accounts = AccountService::new(
            store,
            vault,
            Ok("fixture".into()),
            Endpoints::local_fixture(&provider.uri()).unwrap(),
        )
        .unwrap();
        let catalog = CatalogService::new(
            CatalogSource::fixture(
                public_fixture::ORIGIN,
                key,
                public_server.uri().parse().unwrap(),
            ),
            root.path().to_owned(),
            Some(root.path().to_owned()),
        );
        let service = Arc::new(AccessService::new(
            accounts.clone(),
            AccessClient::local_fixture(&protected_server.uri()).unwrap(),
            Arc::new(SystemAccessClock),
        ));
        let access = CatalogAccess::new(service.clone(), key).unwrap();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        Mock::given(method("POST"))
            .and(path("/v1/session"))
            .and(header("authorization", MINECRAFT_AUTHORIZATION))
            .and(body_json(json!({"uuid": OWNER})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "uuid": OWNER, "bearer": "fixture-bearer", "expiresAt": now + 120,
            })))
            .mount(&protected_server)
            .await;
        let fixture = Self {
            _provider: provider,
            root,
            public_server,
            protected_server,
            accounts,
            catalog,
            access,
            access_service: service,
            cancel: CancellationToken::new(),
        };
        public_fixture::response(
            &fixture.public_server,
            "/catalog.json",
            public_fixture::fixture("baseline.json"),
            2,
        )
        .await;
        public_fixture::response(
            &fixture.public_server,
            "/catalog.json.minisig",
            baseline_signature.to_vec(),
            2,
        )
        .await;
        assert!(fixture.catalog.refresh().await.issue.is_none());
        fixture
    }

    async fn publication(&self, changed: bool) {
        let (label, signature, priority) = if changed {
            (
                "changed.json",
                include_bytes!("fixtures/restricted_catalog/changed.json.minisig").as_slice(),
                1,
            )
        } else {
            (
                "baseline.json",
                include_bytes!("fixtures/restricted_catalog/baseline.json.minisig").as_slice(),
                2,
            )
        };
        public_fixture::response(
            &self.public_server,
            "/catalog.json",
            public_fixture::fixture(label),
            priority,
        )
        .await;
        public_fixture::response(
            &self.public_server,
            "/catalog.json.minisig",
            signature,
            priority,
        )
        .await;
    }

    async fn catalog_reply(&self, reply: ResponseTemplate, priority: u8) {
        Mock::given(method("GET"))
            .and(path("/v1/catalog"))
            .and(header("authorization", "Bearer fixture-bearer"))
            .respond_with(reply)
            .with_priority(priority)
            .mount(&self.protected_server)
            .await;
    }
}

fn revisions(response: ResponseTemplate) -> ResponseTemplate {
    response
        .insert_header(MEMBERSHIP_REVISION, "1")
        .insert_header(PUBLICATION_REVISION, "2")
}

#[tokio::test]
async fn verifies_the_entire_overlay_and_keeps_public_operations_separate() {
    let fixture = Fixture::new(true).await;
    fixture
        .catalog_reply(
            revisions(ResponseTemplate::new(200).set_body_raw(CARDS, "application/json")),
            5,
        )
        .await;
    let view = fixture
        .catalog
        .refresh_restricted(&fixture.access, &fixture.cancel)
        .await
        .unwrap();
    assert_eq!(view.public, fixture.catalog.get().await);
    assert_eq!(
        view.restricted
            .iter()
            .map(|row| row.card.id.as_str())
            .collect::<Vec<_>>(),
        ["new-pack", "restricted-pack"]
    );
    let public_revision = view.public.publication_revision.unwrap();
    assert_eq!(
        fixture
            .catalog
            .pin_release("new-pack", public_revision, "1")
            .await
            .unwrap_err()
            .code,
        ErrorCode::CatalogPackUnknown
    );
    assert_eq!(
        fixture
            .catalog
            .cover("new-pack", public_revision)
            .await
            .unwrap_err()
            .code,
        ErrorCode::CatalogPackUnknown
    );

    let mut cards: Vec<SignedCard> = serde_json::from_str(CARDS).unwrap();
    cards[1].descriptor = cards[1]
        .descriptor
        .replace("Signed fixture", "Changed fixture");
    fixture
        .catalog_reply(
            revisions(ResponseTemplate::new(200).set_body_json(cards)),
            4,
        )
        .await;
    assert_eq!(
        fixture
            .catalog
            .refresh_restricted(&fixture.access, &fixture.cancel)
            .await
            .unwrap_err(),
        AccessError::ServiceUnavailable
    );
    assert!(
        fixture
            .catalog
            .get_with_access(&fixture.access)
            .await
            .restricted
            .is_empty()
    );
    assert_eq!(fixture.catalog.get().await, view.public);
}

#[tokio::test]
async fn account_root_and_empty_results_retire_overlay_and_selectors() {
    let fixture = Fixture::new(true).await;
    fixture
        .catalog_reply(
            revisions(ResponseTemplate::new(200).set_body_raw(CARDS, "application/json")),
            5,
        )
        .await;
    let view = fixture
        .catalog
        .refresh_restricted(&fixture.access, &fixture.cancel)
        .await
        .unwrap();
    let selector = view.restricted[0].selector.clone();
    fixture.accounts.select(OTHER).await.unwrap();
    assert!(
        fixture
            .catalog
            .get_with_access(&fixture.access)
            .await
            .restricted
            .is_empty()
    );
    assert!(
        fixture
            .catalog
            .restricted_cover(&fixture.access, &selector, &fixture.cancel)
            .await
            .is_err()
    );
    fixture.accounts.select(OWNER).await.unwrap();
    assert!(
        fixture
            .catalog
            .get_with_access(&fixture.access)
            .await
            .restricted
            .is_empty()
    );
    let fresh = fixture
        .catalog
        .refresh_restricted(&fixture.access, &fixture.cancel)
        .await
        .unwrap();
    assert_eq!(fresh.restricted.len(), 2);

    fixture
        .catalog_reply(ResponseTemplate::new(200).set_body_json(json!([])), 4)
        .await;
    let empty = fixture
        .catalog
        .refresh_restricted(&fixture.access, &fixture.cancel)
        .await
        .unwrap();
    assert!(empty.restricted.is_empty());
    assert!(
        fixture
            .catalog
            .restricted_cover(
                &fixture.access,
                &fresh.restricted[0].selector,
                &fixture.cancel
            )
            .await
            .is_err()
    );

    fixture
        .catalog_reply(
            revisions(ResponseTemplate::new(200).set_body_raw(CARDS, "application/json")),
            3,
        )
        .await;
    let fresh = fixture
        .catalog
        .refresh_restricted(&fixture.access, &fixture.cancel)
        .await
        .unwrap();
    let new_root = tempfile::tempdir().unwrap();
    fixture
        .catalog
        .observe_data_root(|| Some(new_root.path().to_owned()))
        .await;
    assert!(
        fixture
            .catalog
            .get_with_access(&fixture.access)
            .await
            .restricted
            .is_empty()
    );
    assert!(
        fixture
            .catalog
            .restricted_cover(
                &fixture.access,
                &fresh.restricted[0].selector,
                &fixture.cancel
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn newly_public_id_suppresses_only_the_conflicting_restricted_card_and_preserves_worlds() {
    let fixture = Fixture::new(true).await;
    fixture
        .catalog_reply(
            revisions(ResponseTemplate::new(200).set_body_raw(CARDS, "application/json")),
            5,
        )
        .await;
    let view = fixture
        .catalog
        .refresh_restricted(&fixture.access, &fixture.cancel)
        .await
        .unwrap();
    let colliding = view
        .restricted
        .iter()
        .find(|row| row.card.id == "new-pack")
        .unwrap();
    let private_path = colliding.selector.instance_path(fixture.root.path());
    assert!(!private_path.starts_with(fixture.root.path().join("instances")));
    let world = private_path.join("saves/world/level.dat");
    std::fs::create_dir_all(world.parent().unwrap()).unwrap();
    std::fs::write(&world, "private world").unwrap();

    fixture.publication(true).await;
    let public = fixture.catalog.refresh().await;
    let merged = fixture.catalog.get_with_access(&fixture.access).await;
    assert_eq!(merged.public, public);
    assert_eq!(
        merged
            .restricted
            .iter()
            .map(|row| row.card.id.as_str())
            .collect::<Vec<_>>(),
        ["restricted-pack"]
    );
    let public_card = public
        .cards
        .iter()
        .find(|card| card.id == "new-pack")
        .unwrap();
    assert_eq!(public_card.name, "New-Pack");
    assert_eq!(
        public_card.local_state,
        launcher_core::catalog::LocalState::NotInstalled
    );
    assert!(
        fixture
            .catalog
            .restricted_pack(&fixture.access, &colliding.selector, &fixture.cancel)
            .await
            .is_err()
    );
    assert!(
        fixture
            .catalog
            .restricted_cover(&fixture.access, &colliding.selector, &fixture.cancel)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(world).unwrap(), "private world");
}

#[tokio::test]
async fn guest_browses_public_catalog_without_contacting_protected_service() {
    let fixture = Fixture::new(false).await;
    assert!(
        fixture
            .catalog
            .refresh_restricted(&fixture.access, &fixture.cancel)
            .await
            .is_err()
    );
    let view = fixture.catalog.get_with_access(&fixture.access).await;
    assert!(view.restricted.is_empty());
    assert!(!view.public.cards.is_empty());
    assert!(
        fixture
            .protected_server
            .received_requests()
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn protected_pack_and_cover_require_live_exact_bound_responses() {
    let fixture = Fixture::new(true).await;
    fixture
        .catalog_reply(
            revisions(ResponseTemplate::new(200).set_body_raw(CARDS, "application/json")),
            5,
        )
        .await;
    let view = fixture
        .catalog
        .refresh_restricted(&fixture.access, &fixture.cancel)
        .await
        .unwrap();
    let selector = &view.restricted[0].selector;
    let signed: SignedVariant = serde_json::from_str(PACK).unwrap();
    let binding = signed.binding.binding_digest().unwrap();
    Mock::given(path("/v1/packs/new-pack/1"))
        .respond_with(
            revisions(ResponseTemplate::new(200).set_body_raw(PACK, "application/json"))
                .insert_header(BINDING_DIGEST, &binding),
        )
        .expect(1)
        .mount(&fixture.protected_server)
        .await;
    assert_eq!(
        fixture
            .catalog
            .restricted_pack(&fixture.access, selector, &fixture.cancel)
            .await
            .unwrap()
            .manifest()
            .pack_id,
        "new-pack"
    );

    let cover = public_fixture::fixture("cover.png");
    let success = Mock::given(path("/v1/packs/new-pack/1/cover"))
        .respond_with(
            revisions(ResponseTemplate::new(200).set_body_bytes(cover.clone()))
                .insert_header(BINDING_DIGEST, &binding),
        )
        .expect(1)
        .mount_as_scoped(&fixture.protected_server)
        .await;
    assert!(
        fixture
            .catalog
            .restricted_cover(&fixture.access, selector, &fixture.cancel)
            .await
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    drop(success);
    let failure = Mock::given(path("/v1/packs/new-pack/1/cover"))
        .respond_with(
            revisions(ResponseTemplate::new(200).set_body_bytes(cover))
                .insert_header(BINDING_DIGEST, "0".repeat(64)),
        )
        .expect(1)
        .mount_as_scoped(&fixture.protected_server)
        .await;
    assert_eq!(
        fixture
            .catalog
            .restricted_cover(&fixture.access, selector, &fixture.cancel)
            .await
            .unwrap_err(),
        AccessError::ServiceUnavailable
    );
    drop(failure);
    assert_eq!(
        fixture
            .catalog
            .get_with_access(&fixture.access)
            .await
            .restricted
            .len(),
        2
    );
}

#[test]
fn protected_download_origin_is_pinned_and_fixture_http_is_loopback_only() {
    assert!(ProtectedDownloader::new("https://private.example.invalid").is_ok());
    assert!(ProtectedDownloader::new("http://private.example.invalid").is_err());
    assert!(ProtectedDownloader::new("https://user@private.example.invalid").is_err());
    assert!(ProtectedDownloader::local_fixture("http://127.0.0.1:7001").is_ok());
    assert!(ProtectedDownloader::local_fixture("http://0.0.0.0:7001").is_err());
}

#[tokio::test]
async fn retained_release_uses_an_exact_live_decision_after_discovery_removes_it() {
    let fixture = Fixture::new(true).await;
    let scope = fixture.access_service.activate_scope(0).await.unwrap();
    fixture
        .catalog_reply(ResponseTemplate::new(200).set_body_json(json!([])), 5)
        .await;
    assert!(
        fixture
            .catalog
            .refresh_restricted(&fixture.access, &fixture.cancel)
            .await
            .unwrap()
            .restricted
            .is_empty()
    );
    let installed: SignedVariant = serde_json::from_str(PACK).unwrap();
    let digest = installed.binding.binding_digest().unwrap();
    let live = Mock::given(path("/v1/packs/new-pack/1"))
        .and(header(
            "raffale-installed-manifest-digest",
            installed.binding.signed_manifest_digest.as_str(),
        ))
        .respond_with(
            revisions(ResponseTemplate::new(200).set_body_raw(PACK, "application/json"))
                .insert_header(BINDING_DIGEST, &digest),
        )
        .expect(1)
        .mount_as_scoped(&fixture.protected_server)
        .await;
    let authorization = fixture
        .access
        .revalidate_installed(&scope, OWNER, &installed, &fixture.cancel)
        .await
        .unwrap();
    assert_eq!(
        fixture
            .access
            .with_installed_authorization(&authorization, || 1)
            .await,
        Ok(1)
    );
    drop(live);
    Mock::given(path("/v1/packs/new-pack/1"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&fixture.protected_server)
        .await;
    assert_eq!(
        fixture
            .access
            .revalidate_installed(&scope, OWNER, &installed, &fixture.cancel)
            .await
            .unwrap_err(),
        AccessError::ResourceUnavailable
    );
    assert!(
        fixture
            .access
            .with_installed_authorization(&authorization, || ())
            .await
            .is_err()
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "exercises one install, replay, repair and denial history"
)]
async fn restricted_install_owns_files_and_reauthorizes_cache_hits() {
    use launcher_core::{
        install::{
            endpoints::Endpoints, platform::CompatibilityMode, service::InstallationService,
        },
        memory::MemoryBounds,
        modpacks::service::ModpackService,
        paths::AppPaths,
        settings::service::SettingsService,
    };

    const KEY: &str = include_str!("fixtures/restricted_catalog/installation/fixture.pub");
    const CARDS: &str = include_str!("fixtures/restricted_catalog/installation/cards.json");
    const PACK: &str = include_str!("fixtures/restricted_catalog/installation/pack.json");
    let fixture = Fixture::with_key(
        true,
        KEY,
        include_bytes!("fixtures/restricted_catalog/installation/baseline.json.minisig"),
    )
    .await;
    let config = tempfile::tempdir().unwrap();
    let logs = config.path().join("logs");
    let (logging, _) = launcher_core::logging::init(&logs, None);
    let (settings, _) = SettingsService::start(
        AppPaths::from_parts(config.path().into(), fixture.root.path().into(), None),
        MemoryBounds::from_total_mib(8192),
        None,
    );
    #[cfg(unix)]
    {
        let alias = config.path().join("root-alias");
        std::os::unix::fs::symlink(fixture.root.path(), &alias).unwrap();
        fixture.catalog.observe_data_root(|| Some(alias)).await;
    }
    let settings = Arc::new(settings);
    let game = InstallationService::new(
        Endpoints::fixture(fixture.public_server.uri().parse().unwrap()).unwrap(),
    )
    .unwrap();
    let modpacks = ModpackService::new(game, fixture.catalog.clone());
    let downloader = ProtectedDownloader::local_fixture(&fixture.protected_server.uri()).unwrap();
    fixture
        .catalog_reply(
            revisions(ResponseTemplate::new(200).set_body_raw(CARDS, "application/json")),
            5,
        )
        .await;
    let view = fixture
        .catalog
        .refresh_restricted(&fixture.access, &fixture.cancel)
        .await
        .unwrap();
    let selector = &view.restricted[0].selector;
    let signed: SignedVariant = serde_json::from_str(PACK).unwrap();
    let manifest = signed.verify(KEY.trim()).unwrap();
    let file = &manifest.files[0];
    let binding = signed.binding.binding_digest().unwrap();
    Mock::given(path("/v1/packs/new-pack/1"))
        .respond_with(
            revisions(ResponseTemplate::new(200).set_body_raw(PACK, "application/json"))
                .insert_header(BINDING_DIGEST, &binding),
        )
        .mount(&fixture.protected_server)
        .await;
    let release = fixture
        .catalog
        .restricted_pack(&fixture.access, selector, &fixture.cancel)
        .await
        .unwrap();
    let instance = selector.instance_path(fixture.root.path());
    let world = instance.join("saves/world/level.dat");
    std::fs::create_dir_all(world.parent().unwrap()).unwrap();
    std::fs::write(&world, b"world").unwrap();

    let object = format!("/objects/{}", file.sha512);
    Mock::given(path(&object))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"protected fixture"))
        .expect(1)
        .mount(&fixture.protected_server)
        .await;
    let grant_url = format!(
        "{}{object}?versionId=fixture&grant=secret",
        fixture.protected_server.uri()
    );
    Mock::given(path("/v1/delivery"))
        .respond_with(
            revisions(ResponseTemplate::new(200).set_body_json(json!({
                "fileId":file.id,"url":grant_url,
                "expiresAt":std::time::UNIX_EPOCH.elapsed().unwrap().as_secs()+60
            })))
            .insert_header(BINDING_DIGEST, binding),
        )
        .expect(3)
        .mount(&fixture.protected_server)
        .await;

    let install = || {
        modpacks.install_restricted(
            settings.lease_data_root().unwrap(),
            &fixture.access,
            &downloader,
            &release,
            CompatibilityMode::Native,
            &fixture.cancel,
        )
    };
    let state = fixture.root.path().join(format!(
        "restricted-state/{OWNER}/new-pack/installation.json"
    ));
    assert!(install().await.is_err());
    assert!(
        std::fs::read_to_string(&state)
            .unwrap()
            .contains("applying")
    );
    let scope = fixture.access_service.activate_scope(0).await.unwrap();
    assert_eq!(
        modpacks
            .admit_restricted_launch(
                settings.lease_data_root().unwrap(),
                &fixture.access,
                &scope,
                "new-pack"
            )
            .await
            .unwrap_err(),
        AccessError::Account(ErrorCode::InstallTargetUnavailable),
    );
    assert!(!instance.join(&file.destination).exists());

    mount_restricted_game(&fixture.public_server).await;
    for generation in [1, 2] {
        assert_eq!(install().await.unwrap().generation, generation);
        assert_eq!(
            std::fs::read(instance.join(&file.destination)).unwrap(),
            b"protected fixture"
        );
        let receipt = modpacks
            .read_restricted_installation(
                &settings.lease_data_root().unwrap(),
                &fixture.access,
                &scope,
                "new-pack",
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt.generation(), generation);
        assert_eq!(receipt.owner(), OWNER);
        assert_eq!(receipt.signed().binding, signed.binding);
        if generation == 1 {
            std::fs::remove_file(instance.join(&file.destination)).unwrap();
        }
    }

    let (guard, receipt) = modpacks
        .admit_restricted_launch(
            settings.lease_data_root().unwrap(),
            &fixture.access,
            &scope,
            "new-pack",
        )
        .await
        .unwrap();
    let (handoff, _) = modpacks
        .verify_restricted_launch_game(&guard, &receipt)
        .await
        .unwrap();
    assert_eq!(handoff.main_class, "example.FabricMain");
    drop(guard);

    let denied = Mock::given(path("/v1/delivery"))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .expect(1)
        .mount_as_scoped(&fixture.protected_server)
        .await;
    assert_eq!(
        install().await.unwrap_err(),
        AccessError::ResourceUnavailable
    );
    drop(denied);

    let record = std::fs::read_to_string(state).unwrap();
    assert!(record.contains(&file.sha512));
    assert!(record.contains("\"generation\":2"));
    assert!(!record.contains("grant=secret"));
    assert_eq!(std::fs::read(world).unwrap(), b"world");
    assert!(!fixture.root.path().join("instances/new-pack").exists());
    let game = InstallationService::new(Endpoints::production()).unwrap();
    let qualified = launcher_core::install::archive::RelativePath::new(&format!(
        "restricted-instances/{OWNER}/new-pack"
    ))
    .unwrap();
    assert!(game.get(fixture.root.path(), &qualified).is_err());
    assert!(
        game.admit_pack(settings.lease_data_root().unwrap(), &qualified)
            .is_err()
    );

    assert_guarded_restricted_launch(&fixture, modpacks.clone(), settings.clone()).await;
    fixture.accounts.select(OTHER).await.unwrap();
    assert!(
        modpacks
            .install_restricted(
                settings.lease_data_root().unwrap(),
                &fixture.access,
                &downloader,
                &release,
                CompatibilityMode::Native,
                &fixture.cancel,
            )
            .await
            .is_err()
    );
    drop(logging);
    let captured = std::fs::read_dir(logs)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<String>();
    assert!(captured.contains("data directory ready"));
    for secret in [
        "fixture-minecraft-canary",
        "fixture-bearer",
        "grant=secret",
        &file.sha512,
    ] {
        assert!(!captured.contains(secret));
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "exercises the same installed receipt through Play and retained access transitions"
)]
async fn assert_guarded_restricted_launch(
    fixture: &Fixture,
    modpacks: launcher_core::modpacks::service::ModpackService,
    settings: Arc<launcher_core::settings::service::SettingsService>,
) {
    use launcher_core::{
        access::desktop::{RestrictedDesktop, RestrictedInstalledStatus},
        launch::{
            service::LaunchService,
            state::{DataRootRevision, InstanceSelector},
        },
    };
    use std::sync::atomic::{AtomicU16, Ordering};
    std::fs::create_dir_all(fixture.root.path().join("libraries")).unwrap();

    let revision =
        DataRootRevision::try_from(settings.lease_data_root().unwrap().revision().to_owned())
            .unwrap();
    let launch = LaunchService::new(
        settings.clone(),
        modpacks.clone(),
        fixture.catalog.clone(),
        Ok(fixture.accounts.clone()),
        None,
    );
    let scope = fixture.access_service.activate_scope(0).await.unwrap();
    let stale = InstanceSelector {
        pack_id: "new-pack".into(),
        data_root_revision: revision.clone(),
        generation: 1,
    };
    assert_eq!(
        launch
            .start_restricted(&fixture.access, &scope, &stale, &fixture.cancel)
            .await
            .unwrap_err(),
        AccessError::ViewChanged
    );
    let current = InstanceSelector {
        generation: 2,
        ..stale
    };
    let pack = include_str!("fixtures/restricted_catalog/installation/pack.json");
    let installed: SignedVariant = serde_json::from_str(pack).unwrap();
    let digest = installed.binding.binding_digest().unwrap();
    let status = Arc::new(AtomicU16::new(404));
    let outcome = status.clone();
    Mock::given(path("/v1/packs/new-pack/1"))
        .and(header(
            "raffale-installed-manifest-digest",
            installed.binding.signed_manifest_digest.as_str(),
        ))
        .respond_with(move |_: &wiremock::Request| {
            let status = outcome.load(Ordering::SeqCst);
            if status == 200 {
                revisions(ResponseTemplate::new(200).set_body_raw(pack, "application/json"))
                    .insert_header(BINDING_DIGEST, &digest)
            } else {
                ResponseTemplate::new(status)
            }
        })
        .with_priority(1)
        .expect(if cfg!(unix) { 8 } else { 6 })
        .mount(&fixture.protected_server)
        .await;
    assert_eq!(
        launch
            .start_restricted(&fixture.access, &scope, &current, &fixture.cancel)
            .await
            .unwrap_err(),
        AccessError::ResourceUnavailable,
    );
    status.store(200, Ordering::SeqCst);
    #[cfg(unix)]
    let session = assert_supervised_launch(fixture, &launch, &scope, &current).await;
    #[cfg(not(unix))]
    assert_eq!(
        launch
            .start_restricted(&fixture.access, &scope, &current, &fixture.cancel)
            .await
            .unwrap_err(),
        AccessError::Account(ErrorCode::LaunchSpawnFailed),
    );
    assert!(!launch.requires_supervision());

    let desktop = RestrictedDesktop {
        access: fixture.access.clone(),
        downloader: Arc::new(
            ProtectedDownloader::local_fixture(&fixture.protected_server.uri()).unwrap(),
        ),
    };
    fixture.catalog_reply(ResponseTemplate::new(204), 1).await;
    for (code, expected) in [
        (200, RestrictedInstalledStatus::Eligible),
        (404, RestrictedInstalledStatus::Revoked),
        (503, RestrictedInstalledStatus::Unavailable),
    ] {
        status.store(code, Ordering::SeqCst);
        let catalog = desktop
            .catalog(
                &fixture.catalog,
                &modpacks,
                &settings.lease_data_root().unwrap(),
                true,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(catalog.cards.len(), 1);
        assert!(!catalog.cards[0].advertised);
        assert_eq!(catalog.cards[0].installed_status, Some(expected));
        assert_eq!(catalog.cards[0].installed.as_ref(), Some(&current));
        #[cfg(unix)]
        if code == 404 {
            assert_eq!(
                launch
                    .restricted_console(&fixture.access, &scope, &current, &session, None)
                    .await
                    .unwrap_err(),
                AccessError::ResourceUnavailable,
            );
        }
        assert!(
            launch
                .with_restricted_worlds_path(&fixture.access, &scope, &current, |path| path
                    .join("world/level.dat")
                    .is_file(),)
                .await
                .unwrap()
        );
    }
    interrupt_installed_update(fixture, &current);
    status.store(200, Ordering::SeqCst);
    let lease = settings.lease_data_root().unwrap();
    let interrupted = desktop
        .catalog(&fixture.catalog, &modpacks, &lease, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        interrupted.cards[0].installed_status,
        Some(RestrictedInstalledStatus::Incomplete)
    );
    assert_eq!(
        launch
            .start_restricted(&fixture.access, &scope, &current, &fixture.cancel)
            .await
            .unwrap_err(),
        AccessError::Account(ErrorCode::InstallTargetUnavailable)
    );
    assert!(
        launch
            .with_restricted_worlds_path(&fixture.access, &scope, &current, |path| path
                .join("world/level.dat")
                .is_file())
            .await
            .unwrap()
    );
    fixture.accounts.select(OTHER).await.unwrap();
    assert!(
        launch
            .with_restricted_worlds_path(&fixture.access, &scope, &current, |_| {
                panic!("old scope opened a protected folder");
            })
            .await
            .is_err()
    );
    let other = desktop
        .catalog(
            &fixture.catalog,
            &modpacks,
            &settings.lease_data_root().unwrap(),
            false,
        )
        .await
        .unwrap()
        .unwrap();
    assert!(other.cards.is_empty());
}

fn interrupt_installed_update(
    fixture: &Fixture,
    selector: &launcher_core::launch::state::InstanceSelector,
) {
    let record = fixture.root.path().join(format!(
        "restricted-state/{OWNER}/{}/installation.json",
        selector.pack_id
    ));
    let mut envelope: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    let previous = envelope["state"]["installed"].take();
    assert!(previous.is_object());
    envelope["state"] = json!({
        "state": "applying",
        "target": previous["release"],
        "compatibility": previous["compatibility"],
        "previous": previous,
    });
    std::fs::write(record, serde_json::to_vec(&envelope).unwrap()).unwrap();
}

#[cfg(unix)]
async fn assert_supervised_launch(
    fixture: &Fixture,
    launch: &launcher_core::launch::service::LaunchService,
    scope: &launcher_core::access::AccessScope,
    selector: &launcher_core::launch::state::InstanceSelector,
) -> launcher_core::launch::state::SessionId {
    use launcher_core::launch::state::LaunchStage;

    let mut events = launch.subscribe_restricted();
    let running = launch
        .start_restricted(&fixture.access, scope, selector, &fixture.cancel)
        .await
        .unwrap();
    let revision = tokio::time::timeout(std::time::Duration::from_secs(15), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(revision, scope.selection_revision());
    let terminal = launch
        .restricted_session(&fixture.access, scope, selector)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(terminal.stage, LaunchStage::ExitedNormally);
    let console = launch
        .restricted_console(&fixture.access, scope, selector, &running.session_id, None)
        .await
        .unwrap();
    let output = serde_json::to_string(&console).unwrap();
    assert!(output.contains("private-output"));
    assert!(!output.contains("fixture-minecraft-canary"));
    assert!(
        launch
            .console(
                &selector.pack_id,
                &selector.data_root_revision,
                &running.session_id,
                None,
                None,
            )
            .is_err()
    );
    running.session_id
}

async fn mount_restricted_game(server: &MockServer) {
    use launcher_core::install::{
        endpoints::{FABRIC_META, JAVA_INDEX, VERSION_INDEX},
        model::hex,
        platform::{OperatingSystem, Platform},
    };
    use sha1::{Digest as _, Sha1};

    fn bytes(value: &serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    fn download(host: &str, path: &str, contents: &[u8]) -> serde_json::Value {
        json!({"url":format!("https://{host}{path}"),"sha1":hex(&Sha1::digest(contents)), "size":contents.len()})
    }

    let platform = Platform::detect().await.unwrap();
    let java_name = if platform.os == OperatingSystem::Windows {
        "bin/java.exe"
    } else {
        "bin/java"
    };
    let java = if cfg!(unix) {
        b"#!/bin/sh\nprintf '%s\\n' 'private-output fixture-minecraft-canary'\n".as_slice()
    } else {
        b"fixture-java".as_slice()
    };
    let asset_index = bytes(&json!({"objects":{}}));
    let mut assets = download(
        "piston-meta.mojang.com",
        "/protected-fixture/assets",
        &asset_index,
    );
    assets["id"] = "fixture".into();
    let game = bytes(&json!({
        "id":"1.21", "type":"release", "mainClass":"example.Main", "libraries":[],
        "downloads":{"client":download("piston-data.mojang.com", "/protected-fixture/client", b"client")},
        "javaVersion":{"component":"java-runtime-fixture","majorVersion":21},
        "assetIndex":assets, "arguments":{"game":[],"jvm":[]}
    }));
    let mut game_ref = download("piston-meta.mojang.com", "/protected-fixture/game", &game);
    game_ref["id"] = "1.21".into();
    let runtime = bytes(&json!({
        "files":{"bin":{"type":"directory"},(java_name):{"type":"file", "executable":true,
        "downloads":{"raw":download("piston-data.mojang.com","/protected-fixture/java",java)}}}
    }));
    let runtime_ref = download(
        "piston-meta.mojang.com",
        "/protected-fixture/runtime",
        &runtime,
    );
    let java_index = bytes(
        &json!({(platform.java_platform().unwrap()):{"java-runtime-fixture":[
            {"manifest":runtime_ref,"version":{"name":"21.0.1","released":"2026-12-01"}}
        ]}}),
    );
    let fabric_url = url::Url::parse(&format!(
        "{FABRIC_META}v2/versions/loader/1.21/1/profile/json"
    ))
    .unwrap();
    let version_url = url::Url::parse(VERSION_INDEX).unwrap();
    let java_url = url::Url::parse(JAVA_INDEX).unwrap();
    for (route, contents) in [
        (
            version_url.path(),
            bytes(&json!({"latest":{"release":"1.21"},"versions":[game_ref]})),
        ),
        (java_url.path(), java_index),
        (
            fabric_url.path(),
            bytes(
                &json!({"id":"fabric-loader-1-1.21","inheritsFrom":"1.21","mainClass":"example.FabricMain","libraries":[]}),
            ),
        ),
        ("/protected-fixture/game", game),
        ("/protected-fixture/assets", asset_index),
        ("/protected-fixture/runtime", runtime),
        ("/protected-fixture/client", b"client".to_vec()),
        ("/protected-fixture/java", java.to_vec()),
    ] {
        Mock::given(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(contents))
            .expect(1)
            .mount(server)
            .await;
    }
}

#[tokio::test]
async fn advertised_denial_and_exact_installed_success_are_ordered_at_the_same_binding() {
    use tokio::{net::TcpListener, sync::oneshot};

    for grant_first in [true, false] {
        let fixture = Fixture::new(true).await;
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        let service = Arc::new(AccessService::new(
            fixture.accounts.clone(),
            AccessClient::local_fixture(&origin).unwrap(),
            Arc::new(SystemAccessClock),
        ));
        let access = CatalogAccess::new(service, KEY).unwrap();
        let installed: SignedVariant = serde_json::from_str(PACK).unwrap();
        let binding = installed.binding.binding_digest().unwrap();
        let (seen, first_received) = oneshot::channel();
        let (continue_reply, reply_ready) = oneshot::channel();
        let server = tokio::spawn(serve_ordered_decisions(
            server,
            binding,
            grant_first,
            seen,
            reply_ready,
        ));

        let view = fixture
            .catalog
            .refresh_restricted(&access, &fixture.cancel)
            .await
            .unwrap();
        let selector = &view.restricted[0].selector;
        let scope = fixture.catalog.restricted_scope(&access).await.unwrap();
        let denied = fixture
            .catalog
            .restricted_pack(&access, selector, &fixture.cancel);
        tokio::pin!(denied);
        tokio::select! {
            result = &mut denied => panic!("advertised request completed early: {result:?}"),
            result = first_received => result.unwrap(),
        }
        let exact = access.revalidate_installed(&scope, OWNER, &installed, &fixture.cancel);
        tokio::pin!(exact);

        if grant_first {
            let accepted = exact.await.unwrap();
            assert!(
                access
                    .with_installed_authorization(&accepted, || ())
                    .await
                    .is_ok()
            );
            continue_reply.send(()).unwrap();
            assert_eq!(denied.await.unwrap_err(), AccessError::ResourceUnavailable);
            assert!(
                access
                    .with_installed_authorization(&accepted, || ())
                    .await
                    .is_err()
            );
        } else {
            tokio::select! {
                result = &mut exact => panic!("exact request completed early: {result:?}"),
                result = &mut denied => assert_eq!(result.unwrap_err(), AccessError::ResourceUnavailable),
            }
            continue_reply.send(()).unwrap();
            assert_eq!(exact.await.unwrap_err(), AccessError::ViewChanged);
        }

        let fresh = access
            .revalidate_installed(&scope, OWNER, &installed, &fixture.cancel)
            .await
            .unwrap();
        assert!(
            access
                .with_installed_authorization(&fresh, || ())
                .await
                .is_ok()
        );
        server.await.unwrap();
    }
}

async fn serve_ordered_decisions(
    server: tokio::net::TcpListener,
    binding: String,
    grant_first: bool,
    first_received: tokio::sync::oneshot::Sender<()>,
    reply_ready: tokio::sync::oneshot::Receiver<()>,
) {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let session = json!({"uuid":OWNER,"bearer":"fixture-bearer","expiresAt":now+120}).to_string();
    for (route, headers, body) in [
        ("/v1/session", String::new(), session.as_str()),
        (
            "/v1/catalog",
            format!("{MEMBERSHIP_REVISION}: 1\r\n{PUBLICATION_REVISION}: 2\r\n"),
            CARDS,
        ),
    ] {
        let request = fixture_request(&server, route).await;
        fixture_response(request, "200 OK", &headers, body).await;
    }
    let route = "/v1/packs/new-pack/1";
    let old = fixture_request(&server, route).await;
    first_received.send(()).unwrap();
    let newer = fixture_request(&server, route).await;
    let headers = format!(
        "{MEMBERSHIP_REVISION}: 1\r\n{PUBLICATION_REVISION}: 2\r\n{BINDING_DIGEST}: {binding}\r\n"
    );
    if grant_first {
        fixture_response(newer, "200 OK", &headers, PACK).await;
        reply_ready.await.unwrap();
        fixture_response(old, "404 Not Found", "", "").await;
    } else {
        fixture_response(old, "404 Not Found", "", "").await;
        reply_ready.await.unwrap();
        fixture_response(newer, "200 OK", &headers, PACK).await;
    }
    fixture_response(
        fixture_request(&server, route).await,
        "200 OK",
        &headers,
        PACK,
    )
    .await;
}

async fn fixture_request(server: &tokio::net::TcpListener, route: &str) -> tokio::net::TcpStream {
    use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader};

    let (socket, _) = server.accept().await.unwrap();
    let mut request = BufReader::new(socket);
    let mut line = String::new();
    request.read_line(&mut line).await.unwrap();
    let mut request_line = line.split_whitespace();
    let method = request_line.next();
    assert_eq!(request_line.next(), Some(route));
    let session = route == "/v1/session";
    if session {
        assert_eq!(method, Some("POST"));
    }
    let mut size = 0;
    let mut minecraft_bearer = false;
    loop {
        line.clear();
        assert_ne!(request.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                size = value.trim().parse().unwrap();
            } else if name.eq_ignore_ascii_case("authorization") {
                minecraft_bearer = value.trim() == MINECRAFT_AUTHORIZATION;
            }
        }
    }
    let mut body = vec![0; size];
    request.read_exact(&mut body).await.unwrap();
    if session {
        assert!(minecraft_bearer, "expected the synthetic Minecraft bearer");
        assert!(
            serde_json::from_slice::<serde_json::Value>(&body)
                .is_ok_and(|body| body == json!({"uuid": OWNER})),
            "expected a UUID-only session request"
        );
    }
    request.into_inner()
}

async fn fixture_response(
    mut socket: tokio::net::TcpStream,
    status: &str,
    headers: &str,
    body: &str,
) {
    use tokio::io::AsyncWriteExt as _;

    let response = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{headers}\r\n{body}",
        body.len(),
    );
    socket.write_all(response.as_bytes()).await.unwrap();
}
