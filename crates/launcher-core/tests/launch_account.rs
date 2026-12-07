#[path = "support/accounts.rs"]
mod support;

use std::{sync::Arc, time::Duration};

use launcher_core::{
    accounts::{
        AccountService, LaunchConnectivity,
        endpoints::Endpoints,
        store::{RegisteredAccount, Registry, RegistryStore},
        token_store::{TokenStore, credential_location, namespace},
    },
    error::ErrorCode,
    launch::policy::CachedSessionPolicy,
};
use secrecy::SecretString;
use serde_json::json;
use support::{ACCOUNT, REFRESH_CANARY, Vault, eventually, minecraft_chain};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

const OTHER: &str = "abcdef0123456789abcdef0123456789";
const CLIENT_ID: &str = "fixture";

fn registered_service(endpoints: Endpoints) -> (tempfile::TempDir, AccountService) {
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path().join("accounts.json"));
    let vault = Arc::new(Vault::default());
    let namespace = namespace(CLIENT_ID);
    vault
        .write(
            &credential_location(&namespace, ACCOUNT),
            &SecretString::from(REFRESH_CANARY),
        )
        .unwrap();
    let mut registry = Registry::default();
    for uuid in [ACCOUNT, OTHER] {
        registry.accounts.insert(
            uuid.into(),
            RegisteredAccount {
                uuid: uuid.into(),
                username: "Player".into(),
                namespace: namespace.clone(),
            },
        );
    }
    registry.active_uuid = Some(ACCOUNT.into());
    store.save(&registry).unwrap();
    let service = AccountService::new(store, vault, Ok(CLIENT_ID.into()), endpoints).unwrap();
    (dir, service)
}

fn grant() -> Mock {
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "fixture-msa-canary",
            "token_type": "Bearer",
        })))
}

async fn ready_provider(expires_in: u64) -> MockServer {
    let server = MockServer::builder().start().await;
    grant().mount(&server).await;
    minecraft_chain(&server, expires_in).await;
    Mock::given(method("GET"))
        .and(path("/minecraft/profile"))
        .respond_with(
            ResponseTemplate::new(200)
                .append_header("connection", "close")
                .set_body_json(json!({"id":ACCOUNT,"name":"Player"})),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    server
}

async fn disconnect_provider(provider: MockServer) {
    let address = *provider.address();
    drop(provider);
    // Wiremock starts shutdown on drop. Wait until new connections are refused.
    eventually(async || tokio::net::TcpStream::connect(address).await.is_err()).await;
}

#[tokio::test]
async fn simultaneous_launches_join_one_silent_renewal_without_changing_selection() {
    let provider = MockServer::builder().start().await;
    grant().expect(1).mount(&provider).await;
    minecraft_chain(&provider, 300).await;
    let (_dir, service) = registered_service(Endpoints::local_fixture(&provider.uri()).unwrap());
    let selection = service
        .launch_account_view()
        .await
        .unwrap()
        .selection_revision;
    let policy = CachedSessionPolicy::default();
    let (first, second) = tokio::join!(
        service.acquire_launch_account(selection, policy),
        service.acquire_launch_account(selection, policy)
    );
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first.connectivity(), LaunchConnectivity::Online);
    assert_eq!(first.credential_revision(), second.credential_revision());
    assert_eq!(
        service
            .launch_account_view()
            .await
            .unwrap()
            .selection_revision,
        selection
    );
    assert!(service.attempt(None).unwrap().attempt.is_none());
    assert_eq!(first.uuid(), ACCOUNT);
    assert_eq!(first.username(), "Player");
    assert_eq!(first.client_id(), CLIENT_ID);
    assert_eq!(first.require_xuid(), Err(ErrorCode::LaunchXuidUnavailable));
    service.check_launch_account(&first).await.unwrap();
}

#[tokio::test]
async fn launch_retains_the_xsts_identity_claim_separately_from_the_user_hash() {
    let provider = ready_provider(300).await;
    let fixture_xuid = "202020";
    Mock::given(method("POST"))
        .and(path("/xsts/authorize"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Token": "fixture-xsts-canary",
            "DisplayClaims": {"xui": [{"uhs": "fixture-uhs-canary", "xid": fixture_xuid}]}
        })))
        .with_priority(1)
        .mount(&provider)
        .await;
    let (_dir, service) = registered_service(Endpoints::local_fixture(&provider.uri()).unwrap());
    let selection = service
        .launch_account_view()
        .await
        .unwrap()
        .selection_revision;
    let account = service
        .acquire_launch_account(selection, CachedSessionPolicy::default())
        .await
        .unwrap();
    assert_eq!(account.xuid(), Some(fixture_xuid));
    assert!(!format!("{account:?}").contains(fixture_xuid));
}

#[tokio::test]
async fn entitlement_verification_cannot_restart_the_token_lifetime() {
    let provider = MockServer::builder().start().await;
    grant().mount(&provider).await;
    Mock::given(method("GET"))
        .and(path("/entitlements/mcstore"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(1200))
                .set_body_json(json!({"items":[{"name":"product_minecraft"}]})),
        )
        .mount(&provider)
        .await;
    minecraft_chain(&provider, 1).await;
    let (_dir, service) = registered_service(Endpoints::local_fixture(&provider.uri()).unwrap());
    let selection = service
        .launch_account_view()
        .await
        .unwrap()
        .selection_revision;
    assert_eq!(
        service
            .acquire_launch_account(selection, CachedSessionPolicy::default())
            .await
            .err(),
        Some(ErrorCode::AuthProviderUnavailable)
    );
}

#[tokio::test]
async fn a_warm_session_probes_server_reachability_and_honors_later_entitlement_denial() {
    let provider = ready_provider(300).await;
    let (_dir, service) = registered_service(Endpoints::local_fixture(&provider.uri()).unwrap());
    let selection = service
        .launch_account_view()
        .await
        .unwrap()
        .selection_revision;
    let policy = CachedSessionPolicy::local_fixture();
    let first = service
        .acquire_launch_account(selection, policy)
        .await
        .unwrap();
    let second = service
        .acquire_launch_account(selection, policy)
        .await
        .unwrap();
    assert_eq!(second.connectivity(), LaunchConnectivity::Online);
    assert_eq!(
        provider
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/entitlements/mcstore")
            .count(),
        2
    );
    provider.reset().await;
    Mock::given(method("GET"))
        .and(path("/entitlements/mcstore"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[]})))
        .expect(1)
        .mount(&provider)
        .await;
    assert_eq!(
        service
            .acquire_launch_account(selection, policy)
            .await
            .err(),
        Some(ErrorCode::MinecraftJavaNotOwned)
    );
    drop(provider);
    assert_eq!(
        service
            .acquire_launch_account(selection, policy)
            .await
            .err(),
        Some(ErrorCode::MinecraftJavaNotOwned)
    );
    assert_eq!(
        service.check_launch_account(&first).await,
        Err::<(), _>(ErrorCode::MinecraftJavaNotOwned)
    );
}

#[tokio::test]
async fn offline_play_requires_a_warm_session_and_explicit_fixture_policy() {
    let provider = ready_provider(300).await;
    let endpoints = Endpoints::local_fixture(&provider.uri()).unwrap();
    let (_dir, warm) = registered_service(endpoints.clone());
    let (_cold_dir, cold) = registered_service(endpoints);
    let selection = warm.launch_account_view().await.unwrap().selection_revision;
    warm.acquire_launch_account(selection, CachedSessionPolicy::default())
        .await
        .unwrap();
    disconnect_provider(provider).await;

    let mut spawns = 0;
    let production = async {
        let identity = warm
            .acquire_launch_account(selection, CachedSessionPolicy::default())
            .await?;
        warm.check_launch_account(&identity).await?;
        spawns += 1;
        Ok(())
    }
    .await;
    assert_eq!(production, Err(ErrorCode::NetworkUnavailable));
    assert_eq!(spawns, 0);

    let policy = CachedSessionPolicy::local_fixture();
    let local = warm
        .acquire_launch_account(selection, policy)
        .await
        .unwrap();
    assert_eq!(local.connectivity(), LaunchConnectivity::CachedLocal);
    warm.check_launch_account(&local).await.unwrap();
    spawns += 1;
    assert_eq!(spawns, 1);

    let selection = cold.launch_account_view().await.unwrap().selection_revision;
    assert_eq!(
        cold.acquire_launch_account(selection, policy).await.err(),
        Some(ErrorCode::NetworkUnavailable)
    );
}

#[tokio::test]
async fn a_switch_back_and_a_removal_both_invalidate_existing_handoffs() {
    let provider = ready_provider(300).await;
    let (_dir, service) = registered_service(Endpoints::local_fixture(&provider.uri()).unwrap());
    let selection = service
        .launch_account_view()
        .await
        .unwrap()
        .selection_revision;
    let policy = CachedSessionPolicy::default();
    let first = service
        .acquire_launch_account(selection, policy)
        .await
        .unwrap();
    service.select(OTHER).await.unwrap();
    service.select(ACCOUNT).await.unwrap();
    assert_eq!(
        service.check_launch_account(&first).await,
        Err::<(), _>(ErrorCode::AccountMismatch)
    );
    let selection = service
        .launch_account_view()
        .await
        .unwrap()
        .selection_revision;
    let next = service
        .acquire_launch_account(selection, policy)
        .await
        .unwrap();
    service.remove(ACCOUNT).await.unwrap();
    assert_eq!(
        service.check_launch_account(&next).await,
        Err::<(), _>(ErrorCode::AccountMismatch)
    );
}

#[tokio::test]
async fn switching_accounts_during_renewal_rejects_the_original_attempt() {
    let provider = MockServer::builder().start().await;
    let requested = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal = requested.clone();
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(move |_: &wiremock::Request| {
            signal.store(true, std::sync::atomic::Ordering::Release);
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(250))
                .set_body_json(json!({"access_token":"fixture-msa-canary","token_type":"Bearer"}))
        })
        .mount(&provider)
        .await;
    minecraft_chain(&provider, 300).await;
    let (_dir, service) = registered_service(Endpoints::local_fixture(&provider.uri()).unwrap());
    let selection = service
        .launch_account_view()
        .await
        .unwrap()
        .selection_revision;
    let (result, ()) = tokio::join!(
        service.acquire_launch_account(selection, CachedSessionPolicy::default()),
        async {
            eventually(async || requested.load(std::sync::atomic::Ordering::Acquire)).await;
            service.select(OTHER).await.unwrap();
        }
    );
    assert_eq!(result.err(), Some(ErrorCode::AccountMismatch));
}

#[tokio::test]
async fn a_transport_failure_during_early_renewal_preserves_only_the_unexpired_session() {
    let provider = ready_provider(10).await;
    let (_dir, service) = registered_service(Endpoints::local_fixture(&provider.uri()).unwrap());
    let selection = service
        .launch_account_view()
        .await
        .unwrap()
        .selection_revision;
    let policy = CachedSessionPolicy::local_fixture();
    let online = service
        .acquire_launch_account(selection, policy)
        .await
        .unwrap();
    disconnect_provider(provider).await;

    let offline = service
        .acquire_launch_account(selection, policy)
        .await
        .unwrap();
    assert_eq!(offline.connectivity(), LaunchConnectivity::CachedLocal);
    assert_eq!(offline.credential_revision(), online.credential_revision());
    assert_eq!(
        service
            .acquire_launch_account(selection, CachedSessionPolicy::default())
            .await
            .err(),
        Some(ErrorCode::NetworkUnavailable)
    );

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(11)).await;
    assert!(service.check_launch_account(&offline).await.is_err());
    tokio::time::resume();
}
