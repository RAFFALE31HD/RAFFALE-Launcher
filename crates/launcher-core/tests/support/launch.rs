#![allow(dead_code)]

#[path = "accounts.rs"]
mod accounts;
#[path = "install.rs"]
mod install;
#[path = "modpack_workflow.rs"]
mod workflow;

use std::{
    str,
    sync::{Arc, Mutex},
};

use launcher_core::{
    accounts::{
        AccountService,
        endpoints::Endpoints as AccountEndpoints,
        store::{RegisteredAccount, Registry, RegistryStore},
        token_store::{TokenStore, VaultError, credential_location, namespace},
    },
    catalog::{CatalogService, CatalogSource, ServerAddress},
    install::{endpoints::Endpoints as InstallEndpoints, model::hex, service::InstallationService},
    ipc_types::AccountSessionState,
    modpacks::{progress::ModpackOperationState, service::ModpackService},
};
use secrecy::SecretString;
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::sync::oneshot;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

#[allow(unused_imports)]
pub use accounts::{ACCOUNT, REFRESH_CANARY, Vault, eventually, minecraft_chain};
#[allow(unused_imports)]
pub use workflow::{PACK_ID, Publication, Workflow, publication};

pub const FIXTURE_CLIENT_ID: &str = "launch-fixture-client";
pub const FIXTURE_USERNAME: &str = "Player";
pub const GAME_TOKEN_LIFETIME_SECS: u64 = 300;

pub fn recorded_metadata(filename: &str) -> Vec<u8> {
    install::fixture(filename)
}

/// An installed release from the original signed feature 005 publication, with no server.
pub async fn installed_workflow() -> Workflow {
    let workflow = Workflow::new().await;
    install_initial(&workflow).await;
    workflow
}

pub async fn install_initial(workflow: &Workflow) {
    let events = workflow.service.subscribe();
    let operation = workflow.install().await;
    let progress = workflow::run(events, operation.operation_id).await;
    assert_eq!(
        progress.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{progress:?}"
    );
}

pub fn installed_server() -> ServerAddress {
    ServerAddress {
        host: "installed.invalid".into(),
        port: Some(42424),
    }
}

pub fn advertised_server() -> ServerAddress {
    ServerAddress {
        host: "advertised.invalid".into(),
        port: None,
    }
}

/// Install release 1 with its own signed server address. Advance the catalog with
/// `advertise_server_update` to offer release 2 without updating the installation.
pub async fn server_workflow() -> Workflow {
    server_workflow_with_java(b"fixture java").await
}

pub async fn server_workflow_with_java(java: &[u8]) -> Workflow {
    let mut workflow = Workflow::with_java(java, &[]).await;
    mount_server_release(
        &workflow,
        Publication::V1,
        &installed_server(),
        SERVER_V1_SIGNATURE,
        4,
    )
    .await;
    let source = CatalogSource::fixture(
        "https://catalog.launcher.raffale.fr/catalog.json",
        SERVER_CATALOG_KEY,
        workflow.fixtures.server.uri().parse().unwrap(),
    );
    workflow.catalog = CatalogService::new(
        source,
        workflow
            .fixtures
            .config
            .path()
            .join("launch-server-fixture"),
        Some(workflow.root()),
    );
    assert_eq!(
        workflow.catalog.refresh().await.publication_revision,
        Some(1)
    );

    let endpoints = InstallEndpoints::fixture(workflow.downloads.uri().parse().unwrap()).unwrap();
    workflow.service = ModpackService::new(
        InstallationService::new(endpoints).unwrap(),
        workflow.catalog.clone(),
    );
    install_initial(&workflow).await;
    workflow
}

pub async fn advertise_server_update(workflow: &Workflow) {
    Publication::V2.mount(&workflow.downloads, 4).await;
    mount_server_release(
        workflow,
        Publication::V2,
        &advertised_server(),
        SERVER_V2_SIGNATURE,
        3,
    )
    .await;
    assert_eq!(
        workflow.catalog.refresh().await.publication_revision,
        Some(2)
    );
}

/// Preserve the original signed fixture format when deriving the two server publications.
async fn mount_server_release(
    workflow: &Workflow,
    publication: Publication,
    address: &ServerAddress,
    signature: &str,
    priority: u8,
) {
    let signed = publication.signed();
    let [(manifest_route, original_manifest)] = signed.manifests else {
        panic!("a server publication must have exactly one manifest");
    };
    let address_json = match address.port {
        Some(port) => json!({"host": address.host, "port": port}),
        None => json!({"host": address.host}),
    };
    let manifest = str::from_utf8(original_manifest).unwrap().replacen(
        "  \"files\": [",
        &format!("  \"serverAddress\": {address_json},\n  \"files\": ["),
        1,
    );
    let prior_digest = hex(&Sha256::digest(original_manifest));
    let digest = hex(&Sha256::digest(manifest.as_bytes()));
    assert_ne!(prior_digest, digest);
    let catalog = str::from_utf8(signed.catalog)
        .unwrap()
        .replacen(&prior_digest, &digest, 1);

    for (route, bytes) in [
        (*manifest_route, manifest.as_bytes()),
        ("/catalog.json.minisig", signature.as_bytes()),
        ("/catalog.json", catalog.as_bytes()),
    ] {
        workflow::response(
            &workflow.fixtures.server,
            route,
            ResponseTemplate::new(200).set_body_bytes(bytes),
            priority,
        )
        .await;
    }
}

// Public key and signatures for the derived fixture publications. The disposable
// signing key was discarded after the byte-for-byte catalogs were signed.
const SERVER_CATALOG_KEY: &str = "RWTgRjmmVvoh9jBGL/B2s8Y2YkVimE5ijurNgiZFXObEk2ZjjdvzEtJy";
const SERVER_V1_SIGNATURE: &str = concat!(
    "untrusted comment: launch fixture\n",
    "RUTgRjmmVvoh9hL+pQpkZbuq77nKJZyc0xKStDvM8MvpA/QaSUv9Lrhjm1dwkehBTbPZY55bK2zfZDtN5FVhK+xt/Yu6APVxQQU=\n",
    "trusted comment: launch fixture\n",
    "+7wZnICd0dSjjmVPbzuLDHNn2LXCX856oiKNWGODlV+Qt2WauqsIMtlbJ3gP8iBVcQf9johtZD/y7wSTg8VgDQ==\n",
);
const SERVER_V2_SIGNATURE: &str = concat!(
    "untrusted comment: launch fixture\n",
    "RUTgRjmmVvoh9q9+ySGGBGvluqI4sAzXJLgGCAPNGfIxvU8hXm64GZgTrILd7ADkjUFD8JFdKa41gfecNEU6TnGvKFwXYpRMlgs=\n",
    "trusted comment: launch fixture\n",
    "4uPZZfKcDxuIrlU/hBOvir+z/KjN9NSqNFuXqHXMsxEoSnQ90lF/HtBKmvYFTym77d33ercr9MYn8F8VM5IaDQ==\n",
);

pub struct AccountFixture {
    pub provider: MockServer,
    pub service: AccountService,
    pub vault: Arc<Vault>,
    pub refresh_location: String,
    _config: TempDir,
}

impl std::fmt::Debug for AccountFixture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AccountFixture")
            .finish_non_exhaustive()
    }
}

/// Start with an active registration and refresh token but no cached game session.
pub async fn account_fixture() -> AccountFixture {
    AccountFixture::with_lifetime(GAME_TOKEN_LIFETIME_SECS).await
}

impl AccountFixture {
    /// Establish an in-memory verified game session through the account provider.
    pub async fn warm(&self) {
        self.service.start().await.unwrap();
        eventually(async || {
            self.service.list().unwrap().accounts[0].state == AccountSessionState::Ready
        })
        .await;
    }

    pub async fn with_lifetime(expires_in_secs: u64) -> Self {
        Self::with_store(expires_in_secs, None).await
    }

    async fn with_store(expires_in_secs: u64, gate: Option<ReadGate>) -> Self {
        let provider = MockServer::builder().start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "fixture-msa-canary",
                "refresh_token": "fixture-rotated-canary",
                "token_type": "Bearer"
            })))
            .with_priority(10)
            .mount(&provider)
            .await;
        minecraft_chain(&provider, expires_in_secs).await;
        Mock::given(method("GET"))
            .and(path("/minecraft/profile"))
            .respond_with(
                ResponseTemplate::new(200)
                    .append_header("connection", "close")
                    .set_body_json(json!({ "id": ACCOUNT, "name": FIXTURE_USERNAME })),
            )
            .with_priority(1)
            .mount(&provider)
            .await;

        let config = tempfile::tempdir().unwrap();
        let store = RegistryStore::new(config.path().join("accounts.json"));
        let vault = Arc::new(Vault::default());
        let namespace = namespace(FIXTURE_CLIENT_ID);
        let refresh_location = credential_location(&namespace, ACCOUNT);
        vault
            .write(&refresh_location, &SecretString::from(REFRESH_CANARY))
            .unwrap();
        let mut registry = Registry::default();
        registry.accounts.insert(
            ACCOUNT.into(),
            RegisteredAccount {
                uuid: ACCOUNT.into(),
                username: FIXTURE_USERNAME.into(),
                namespace,
            },
        );
        registry.active_uuid = Some(ACCOUNT.into());
        store.save(&registry).unwrap();
        let token_store: Arc<dyn TokenStore> = match gate {
            Some(gate) => Arc::new(PausedVault {
                vault: vault.clone(),
                gate: Mutex::new(Some(gate)),
            }),
            None => vault.clone(),
        };
        let service = AccountService::new(
            store,
            token_store,
            Ok(FIXTURE_CLIENT_ID.into()),
            AccountEndpoints::local_fixture(&provider.uri()).unwrap(),
        )
        .unwrap();

        Self {
            provider,
            service,
            vault,
            refresh_location,
            _config: config,
        }
    }
}

struct ReadGate {
    entered: oneshot::Sender<()>,
    proceed: oneshot::Receiver<()>,
}

struct PausedVault {
    vault: Arc<Vault>,
    gate: Mutex<Option<ReadGate>>,
}

impl TokenStore for PausedVault {
    fn read(&self, location: &str) -> Result<Option<SecretString>, VaultError> {
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.entered.send(());
            gate.proceed
                .blocking_recv()
                .map_err(|_| VaultError::Unavailable)?;
        }
        self.vault.read(location)
    }

    fn write(&self, location: &str, token: &SecretString) -> Result<(), VaultError> {
        self.vault.write(location, token)
    }

    fn delete(&self, location: &str) -> Result<(), VaultError> {
        self.vault.delete(location)
    }
}

pub async fn paused_account_fixture() -> (AccountFixture, oneshot::Receiver<()>, oneshot::Sender<()>)
{
    let (entered, waiting) = oneshot::channel();
    let (release, proceed) = oneshot::channel();
    let accounts = AccountFixture::with_store(
        GAME_TOKEN_LIFETIME_SECS,
        Some(ReadGate { entered, proceed }),
    )
    .await;
    (accounts, waiting, release)
}
