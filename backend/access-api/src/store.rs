//! Persistence contract for digest-keyed RAFFALE sessions.

use std::{
    collections::{HashMap, hash_map::Entry},
    fmt,
    future::Future,
    sync::Mutex,
};

pub type Digest = [u8; 32];

#[derive(Clone)]
pub struct AccessSession {
    pub uuid: String,
    pub issued_at: u64,
    pub expires_at: u64,
}

impl fmt::Debug for AccessSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AccessSession")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    Conflict,
    Unavailable,
}

pub trait SessionStore: Send + Sync {
    /// Insert by bearer digest only when the digest does not already exist.
    fn insert_session(
        &self,
        bearer_digest: Digest,
        session: AccessSession,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn find_session(
        &self,
        bearer_digest: Digest,
    ) -> impl Future<Output = Result<Option<AccessSession>, StoreError>> + Send;
}

/// In-process fixture store. The mutex covers both the condition and state transition.
#[derive(Default)]
pub struct InMemorySessionStore(Mutex<HashMap<Digest, AccessSession>>);

impl fmt::Debug for InMemorySessionStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InMemorySessionStore")
            .finish_non_exhaustive()
    }
}

#[allow(
    clippy::unused_async_trait_impl,
    reason = "Keep store operations deferred until their futures are polled."
)]
impl SessionStore for InMemorySessionStore {
    async fn insert_session(
        &self,
        bearer_digest: Digest,
        session: AccessSession,
    ) -> Result<(), StoreError> {
        let mut records = self.0.lock().map_err(|_| StoreError::Unavailable)?;
        let Entry::Vacant(entry) = records.entry(bearer_digest) else {
            return Err(StoreError::Conflict);
        };
        entry.insert(session);
        Ok(())
    }

    async fn find_session(
        &self,
        bearer_digest: Digest,
    ) -> Result<Option<AccessSession>, StoreError> {
        let records = self.0.lock().map_err(|_| StoreError::Unavailable)?;
        Ok(records.get(&bearer_digest).cloned())
    }
}
