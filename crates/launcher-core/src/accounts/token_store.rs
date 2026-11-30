//! Account-scoped storage boundary for the retained Microsoft refresh credential.

use secrecy::SecretString;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultError {
    Unavailable,
    RestartRequired,
}

pub trait TokenStore: Send + Sync {
    fn read(&self, location: &str) -> Result<Option<SecretString>, VaultError>;
    fn write(&self, location: &str, token: &SecretString) -> Result<(), VaultError>;
    fn delete(&self, location: &str) -> Result<(), VaultError>;
}

use secrecy::ExposeSecret;
use sha2::{Digest, Sha256};

use crate::error::ErrorCode;
use crate::paths::IDENTIFIER;

impl From<VaultError> for ErrorCode {
    fn from(value: VaultError) -> Self {
        match value {
            VaultError::Unavailable => Self::CredentialStoreUnavailable,
            VaultError::RestartRequired => Self::CredentialStoreRestartRequired,
        }
    }
}

/// An irreversible, stable fingerprint of the public application identifier.
pub fn namespace(client_id: &str) -> String {
    use std::fmt::Write as _;
    Sha256::digest(client_id.to_ascii_lowercase().as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
            hex
        })
}

pub fn credential_location(fingerprint: &str, uuid: &str) -> String {
    format!("{fingerprint}:{uuid}")
}

#[derive(Debug, Default)]
pub struct NativeTokenStore;

impl NativeTokenStore {
    fn entry(location: &str) -> Result<keyring::Entry, VaultError> {
        keyring::Entry::store_status()
            .as_ref()
            .map_err(|_| VaultError::RestartRequired)?;
        keyring::Entry::new(IDENTIFIER, location).map_err(|_| VaultError::Unavailable)
    }
}

impl TokenStore for NativeTokenStore {
    fn read(&self, location: &str) -> Result<Option<SecretString>, VaultError> {
        match Self::entry(location)?.get_secret() {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(token) => Ok(Some(token.into())),
                Err(error) => {
                    // Invalid UTF-8 is still sensitive.
                    let mut bytes = error.into_bytes();
                    bytes.fill(0);
                    Err(VaultError::Unavailable)
                }
            },
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(VaultError::Unavailable),
        }
    }

    fn write(&self, location: &str, token: &SecretString) -> Result<(), VaultError> {
        Self::entry(location)?
            .set_secret(token.expose_secret().as_bytes())
            .map_err(|_| VaultError::Unavailable)
    }

    fn delete(&self, location: &str) -> Result<(), VaultError> {
        match Self::entry(location)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(VaultError::Unavailable),
        }
    }
}
