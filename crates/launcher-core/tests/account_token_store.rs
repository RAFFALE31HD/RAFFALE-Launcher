#[path = "support/accounts.rs"]
mod support;

use launcher_core::accounts::token_store::{
    TokenStore, VaultError, credential_location, namespace,
};
use secrecy::{ExposeSecret, SecretString};
use support::{ACCOUNT, REFRESH_CANARY, Vault};

#[test]
fn isolated_vault_entries_survive_other_account_changes() {
    let vault = Vault::default();
    let a = credential_location(&namespace("client-one"), ACCOUNT);
    let b = credential_location(&namespace("client-two"), ACCOUNT);
    assert_ne!(a, b);
    let secret = SecretString::from(REFRESH_CANARY);
    vault.write(&a, &secret).unwrap();
    vault.write(&b, &secret).unwrap();
    vault.write(&a, &SecretString::from("replacement")).unwrap();
    assert_eq!(
        vault.read(&a).unwrap().unwrap().expose_secret(),
        "replacement"
    );
    vault.delete(&a).unwrap();
    assert!(vault.read(&a).unwrap().is_none());
    assert_eq!(
        vault.read(&b).unwrap().unwrap().expose_secret(),
        REFRESH_CANARY
    );
    *vault.failure.lock().unwrap() = Some(VaultError::Unavailable);
    assert!(matches!(vault.delete(&b), Err(VaultError::Unavailable)));
    assert!(matches!(vault.read(&b), Err(VaultError::Unavailable)));
}
