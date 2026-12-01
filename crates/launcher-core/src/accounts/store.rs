//! Atomic nonsecret account registry and credential mutation journal.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::ErrorCode;
use crate::fsutil::write_atomic;

const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisteredAccount {
    pub uuid: String,
    pub username: String,
    pub namespace: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Recovery {
    Register {
        account: RegisteredAccount,
        old_namespace: Option<String>,
    },
    Remove {
        uuid: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Registry {
    schema_version: u32,
    pub accounts: BTreeMap<String, RegisteredAccount>,
    pub active_uuid: Option<String>,
    pub recovery: Option<Recovery>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            accounts: BTreeMap::new(),
            active_uuid: None,
            recovery: None,
        }
    }
}

pub fn canonical_uuid(input: &str) -> Option<String> {
    (input.len() == 32 && input.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| input.to_ascii_lowercase())
}

fn valid_namespace(namespace: &str) -> bool {
    namespace.len() == 64
        && namespace
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

fn valid_registration(account: &RegisteredAccount) -> bool {
    canonical_uuid(&account.uuid).as_deref() == Some(account.uuid.as_str())
        && !account.username.is_empty()
        && account.username.len() <= 16
        && account
            .username
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && valid_namespace(&account.namespace)
}

impl Registry {
    fn validate(&self) -> Result<(), ErrorCode> {
        if self.schema_version != SCHEMA_VERSION
            || self
                .accounts
                .iter()
                .any(|(key, account)| key != &account.uuid || !valid_registration(account))
            || self
                .active_uuid
                .as_ref()
                .is_some_and(|uuid| !self.accounts.contains_key(uuid))
        {
            return Err(ErrorCode::AccountRegistryUnavailable);
        }
        match &self.recovery {
            Some(Recovery::Register {
                account,
                old_namespace,
            }) if !valid_registration(account)
                || old_namespace.as_ref().is_some_and(|old| {
                    old == &account.namespace
                        || self
                            .accounts
                            .get(&account.uuid)
                            .is_none_or(|entry| &entry.namespace != old)
                })
                || (old_namespace.is_none() && self.accounts.contains_key(&account.uuid)) =>
            {
                Err(ErrorCode::AccountRegistryUnavailable)
            }
            Some(Recovery::Remove { uuid })
                if !self.accounts.contains_key(uuid) || self.active_uuid.as_ref() == Some(uuid) =>
            {
                Err(ErrorCode::AccountRegistryUnavailable)
            }
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RegistryStore(PathBuf);

impl RegistryStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn load(&self) -> Result<Registry, ErrorCode> {
        let bytes = match std::fs::read(&self.0) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Registry::default());
            }
            Err(_) => return Err(ErrorCode::AccountRegistryUnavailable),
        };
        let registry: Registry =
            serde_json::from_slice(&bytes).map_err(|_| ErrorCode::AccountRegistryUnavailable)?;
        registry.validate()?;
        Ok(registry)
    }

    pub fn save(&self, registry: &Registry) -> Result<(), ErrorCode> {
        registry.validate()?;
        let bytes = serde_json::to_vec_pretty(registry)
            .map_err(|_| ErrorCode::AccountRegistryUnavailable)?;
        write_atomic(&self.0, &bytes).map_err(|_| ErrorCode::AccountRegistryUnavailable)
    }
}
