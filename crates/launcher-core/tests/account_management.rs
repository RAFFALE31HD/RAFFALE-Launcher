#[path = "support/accounts.rs"]
mod support;

use launcher_core::accounts::{
    AccountService,
    endpoints::Endpoints,
    store::{RegisteredAccount, Registry, RegistryStore},
    token_store::{TokenStore, VaultError, credential_location, namespace},
};
use launcher_core::ipc_types::AccountSessionState;
use secrecy::SecretString;
use std::sync::Arc;
use support::{ACCOUNT, REFRESH_CANARY, Vault};

#[tokio::test]
async fn selected_account_and_pending_removal_recover_independently() {
    let logs = support::LogCapture::install();
    let other = "abcdef0123456789abcdef0123456789";
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path().join("accounts.json"));
    let mut registry = Registry::default();
    let vault = Arc::new(Vault::default());
    let namespace = namespace("fixture");
    for (uuid, username) in [(ACCOUNT, "Player"), (other, "Other")] {
        registry.accounts.insert(
            uuid.into(),
            RegisteredAccount {
                uuid: uuid.into(),
                username: username.into(),
                namespace: namespace.clone(),
            },
        );
        vault
            .write(
                &credential_location(&namespace, uuid),
                &SecretString::from(REFRESH_CANARY),
            )
            .unwrap();
    }
    store.save(&registry).unwrap();
    let service = || {
        AccountService::new(
            store.clone(),
            vault.clone(),
            Ok("fixture".into()),
            Endpoints::production(),
        )
        .unwrap()
    };
    service().select(ACCOUNT).await.unwrap();
    let running = service();
    assert_eq!(
        running.list().unwrap().active_uuid.as_deref(),
        Some(ACCOUNT)
    );
    *vault.failure.lock().unwrap() = Some(VaultError::Unavailable);
    assert!(running.remove(ACCOUNT).await.is_err());
    let pending = running.list().unwrap();
    assert!(pending.active_uuid.is_none());
    assert_eq!(
        pending
            .accounts
            .iter()
            .find(|a| a.uuid == ACCOUNT)
            .unwrap()
            .state,
        AccountSessionState::RemovalPending
    );
    *vault.failure.lock().unwrap() = None;
    let restarted = service();
    restarted.reconcile().await.unwrap();
    let recovered = restarted.remove(ACCOUNT).await.unwrap();
    assert_eq!(recovered.accounts.len(), 1);
    assert_eq!(recovered.accounts[0].uuid, other);
    assert!(
        vault
            .read(&credential_location(&namespace, ACCOUNT))
            .unwrap()
            .is_none()
    );
    assert!(
        vault
            .read(&credential_location(&namespace, other))
            .unwrap()
            .is_some()
    );
    logs.assert_contains("account removed");
    logs.assert_no_secrets(&[REFRESH_CANARY]);
}
