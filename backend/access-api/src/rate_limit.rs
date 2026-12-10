use std::{future::Future, net::IpAddr};

pub trait VerifiedAdmission: Send + Sync {
    fn admit_verified_uuid(
        &self,
        uuid: &str,
    ) -> impl Future<Output = Result<(), RateLimitError>> + Send;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateLimitError {
    InvalidPolicy,
    ClockRange,
    Unavailable,
    Limited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdmissionPolicy {
    limit: u64,
    window_seconds: u64,
}

impl AdmissionPolicy {
    pub fn new(limit: u64, window_seconds: u64) -> Result<Self, RateLimitError> {
        if limit == 0 || window_seconds == 0 {
            return Err(RateLimitError::InvalidPolicy);
        }
        Ok(Self {
            limit,
            window_seconds,
        })
    }
}

pub enum AdmissionKey<'a> {
    Global,
    Ip(IpAddr),
    Uuid(&'a str),
}

impl std::fmt::Debug for AdmissionKey<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdmissionKey")
            .finish_non_exhaustive()
    }
}

pub struct Admission {
    storage_key: String,
    expires_at: u64,
    limit: u64,
}

impl std::fmt::Debug for Admission {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Admission").finish_non_exhaustive()
    }
}

impl Admission {
    pub fn for_request(
        key: &AdmissionKey<'_>,
        policy: AdmissionPolicy,
        now: u64,
    ) -> Result<Self, RateLimitError> {
        let start = now - now % policy.window_seconds;
        let expires_at = start
            .checked_add(policy.window_seconds)
            .ok_or(RateLimitError::ClockRange)?;
        let identity = match key {
            AdmissionKey::Global => "global".to_owned(),
            AdmissionKey::Ip(address) => format!("ip#{address}"),
            AdmissionKey::Uuid(uuid) => format!("uuid#{uuid}"),
        };
        Ok(Self {
            storage_key: format!("rate#{identity}#{start}"),
            expires_at,
            limit: policy.limit,
        })
    }

    pub fn storage_key(&self) -> &str {
        &self.storage_key
    }

    pub const fn expires_at(&self) -> u64 {
        self.expires_at
    }

    pub const fn limit(&self) -> u64 {
        self.limit
    }
}
