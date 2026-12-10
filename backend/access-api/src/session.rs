//! Authenticated profile exchange and RAFFALE session authentication.

use std::{fmt, time::Duration};

use access_contract::{Session, SessionRequest};
use secrecy::{SecretString, zeroize::Zeroizing};
use sha2::{Digest as _, Sha256};

use crate::{
    proof::{Clock, Entropy, ProfileProvider, ProviderError},
    rate_limit::{RateLimitError, VerifiedAdmission},
    store::{AccessSession, Digest, SessionStore},
};

/// Absolute session lifetime from the Feature 007 plan.
pub const SESSION_TTL_SECONDS: u64 = 60 * 60;

const TOKEN_BYTES: usize = 32;
const TOKEN_LENGTH: usize = TOKEN_BYTES * 2;
const HEX: &[u8; 16] = b"0123456789abcdef";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessError {
    ProofInvalid,
    SessionRequired,
    RateLimited,
    Unavailable,
}

impl AccessError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::ProofInvalid => "access_proof_invalid",
            Self::SessionRequired => "access_session_required",
            Self::RateLimited => "access_rate_limited",
            Self::Unavailable => "access_service_unavailable",
        }
    }
}

pub struct SessionService<C, E, P, S, A> {
    clock: C,
    entropy: E,
    provider: P,
    store: S,
    admission: A,
    lookup_timeout: Duration,
}

impl<C, E, P, S, A> fmt::Debug for SessionService<C, E, P, S, A> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SessionService")
            .finish_non_exhaustive()
    }
}

impl<C: Clock, E: Entropy, P: ProfileProvider, S: SessionStore, A: VerifiedAdmission>
    SessionService<C, E, P, S, A>
{
    pub const fn new(
        clock: C,
        entropy: E,
        provider: P,
        store: S,
        admission: A,
        lookup_timeout: Duration,
    ) -> Self {
        Self {
            clock,
            entropy,
            provider,
            store,
            admission,
            lookup_timeout,
        }
    }

    pub async fn exchange(
        &self,
        request: &SessionRequest,
        minecraft_bearer: &SecretString,
    ) -> Result<Session, AccessError> {
        if !self.provider.is_enabled() || self.lookup_timeout.is_zero() {
            return Err(AccessError::Unavailable);
        }
        let expected = canonical_uuid(&request.uuid).ok_or(AccessError::ProofInvalid)?;
        let deadline = tokio::time::Instant::now()
            .checked_add(self.lookup_timeout)
            .ok_or(AccessError::Unavailable)?;
        let upstream =
            tokio::time::timeout_at(deadline, self.provider.authenticated_uuid(minecraft_bearer))
                .await
                .map_err(|_| AccessError::Unavailable)?;
        if tokio::time::Instant::now() >= deadline {
            return Err(AccessError::Unavailable);
        }
        let upstream_uuid = upstream.map_err(|error| match error {
            ProviderError::Invalid => AccessError::ProofInvalid,
            ProviderError::Unavailable => AccessError::Unavailable,
        })?;
        let uuid = canonical_uuid(&upstream_uuid).ok_or(AccessError::ProofInvalid)?;
        if uuid != expected {
            return Err(AccessError::ProofInvalid);
        }

        self.admission
            .admit_verified_uuid(&uuid)
            .await
            .map_err(|error| match error {
                RateLimitError::Limited => AccessError::RateLimited,
                _ => AccessError::Unavailable,
            })?;
        let issued_at = self.clock.now();
        let expires_at = issued_at
            .checked_add(SESSION_TTL_SECONDS)
            .ok_or(AccessError::Unavailable)?;
        let bearer = Zeroizing::new(self.random_token()?);
        self.store
            .insert_session(
                hash(&bearer),
                AccessSession {
                    uuid: uuid.clone(),
                    issued_at,
                    expires_at,
                },
            )
            .await
            .map_err(|_| AccessError::Unavailable)?;
        Ok(Session {
            uuid,
            bearer: bearer.to_string(),
            expires_at,
        })
    }

    pub async fn authenticate(&self, bearer: &str) -> Result<AccessSession, AccessError> {
        if !is_token(bearer) {
            return Err(AccessError::SessionRequired);
        }
        let session = self
            .store
            .find_session(hash(bearer))
            .await
            .map_err(|_| AccessError::Unavailable)?
            .ok_or(AccessError::SessionRequired)?;
        let now = self.clock.now();
        if now < session.issued_at || now >= session.expires_at {
            return Err(AccessError::SessionRequired);
        }
        Ok(session)
    }

    fn random_token(&self) -> Result<String, AccessError> {
        let mut entropy = Zeroizing::new([0; TOKEN_BYTES]);
        self.entropy
            .fill(entropy.as_mut())
            .map_err(|_| AccessError::Unavailable)?;
        let mut token = String::with_capacity(TOKEN_LENGTH);
        for byte in entropy.iter().copied() {
            token.push(char::from(HEX[usize::from(byte >> 4)]));
            token.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
        Ok(token)
    }
}

fn hash(encoded: &str) -> Digest {
    Sha256::digest(encoded.as_bytes()).into()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn is_token(value: &str) -> bool {
    value.len() == TOKEN_LENGTH && value.bytes().all(|byte| hex_value(byte).is_some())
}

pub(crate) fn canonical_uuid(input: &str) -> Option<String> {
    let compact = match input.as_bytes() {
        bytes if bytes.len() == 32 => input.to_ascii_lowercase(),
        bytes if bytes.len() == 36 && [8, 13, 18, 23].iter().all(|&i| bytes[i] == b'-') => {
            input.replace('-', "").to_ascii_lowercase()
        }
        _ => return None,
    };
    if compact.len() != 32
        || !compact.bytes().all(|byte| hex_value(byte).is_some())
        || compact.bytes().all(|byte| byte == b'0')
    {
        return None;
    }
    Some(format!(
        "{}-{}-{}-{}-{}",
        &compact[..8],
        &compact[8..12],
        &compact[12..16],
        &compact[16..20],
        &compact[20..],
    ))
}
