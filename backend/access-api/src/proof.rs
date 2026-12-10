//! Authenticated Minecraft profile lookup, time and entropy boundaries.

use std::{
    future::{Future, ready},
    time::{SystemTime, UNIX_EPOCH},
};

use secrecy::SecretString;

pub trait Clock: Send + Sync {
    /// Current Unix time in seconds.
    fn now(&self) -> u64;
}

#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(u64::MAX, |duration| duration.as_secs())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntropyError;

pub trait Entropy: Send + Sync {
    /// Fill the entire output with cryptographically secure random bytes.
    fn fill(&self, output: &mut [u8]) -> Result<(), EntropyError>;
}

#[derive(Debug, Default)]
pub struct OsEntropy;

impl Entropy for OsEntropy {
    fn fill(&self, output: &mut [u8]) -> Result<(), EntropyError> {
        getrandom::fill(output).map_err(|_| EntropyError)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderError {
    Invalid,
    Unavailable,
}

pub trait ProfileProvider: Send + Sync {
    fn is_enabled(&self) -> bool {
        true
    }

    /// Return the profile UUID authenticated by this Minecraft bearer.
    /// The returned future must be safe to drop on timeout.
    fn authenticated_uuid(
        &self,
        minecraft_bearer: &SecretString,
    ) -> impl Future<Output = Result<String, ProviderError>> + Send;
}

#[derive(Debug, Default)]
pub struct DisabledProfileProvider;

impl ProfileProvider for DisabledProfileProvider {
    fn is_enabled(&self) -> bool {
        false
    }

    fn authenticated_uuid(
        &self,
        _minecraft_bearer: &SecretString,
    ) -> impl Future<Output = Result<String, ProviderError>> + Send {
        ready(Err(ProviderError::Unavailable))
    }
}
