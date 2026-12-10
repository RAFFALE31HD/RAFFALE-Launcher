//! Isolated AWS adapter. The live profile gate controls whether it can be used by the gateway.

use std::{
    fmt,
    future::Future,
    time::{Duration, UNIX_EPOCH},
};

use access_contract::{SignedCard, SignedVariant};
use aws_sdk_s3::{Client, presigning::PresigningConfig};
use serde::de::DeserializeOwned;

use crate::{
    authorization::AuthorizationSnapshot,
    catalog::{IndexDocument, ProtectedStore, ServiceFailure},
    dynamodb::{DynamoAdmission, DynamoAuthorizationStore},
    proof::{Clock, Entropy, ProfileProvider},
    rate_limit::{RateLimitError, VerifiedAdmission},
    session::{AccessError, SessionService},
    store::{AccessSession, SessionStore},
};

const MANIFEST_LIMIT: usize = 8 * 1024 * 1024;
const SIGNATURE_LIMIT: usize = 8 * 1024;
const ENVELOPE_LIMIT: usize = 6 * (MANIFEST_LIMIT + SIGNATURE_LIMIT) + MANIFEST_LIMIT;
const COVER_LIMIT: usize = 2 * 1024 * 1024;

pub trait SessionAuthenticator: Send + Sync {
    fn authorize_session(
        &self,
        bearer: &str,
    ) -> impl Future<Output = Result<AccessSession, AccessError>> + Send;
}

impl<C: Clock, E: Entropy, P: ProfileProvider, S: SessionStore, A: VerifiedAdmission>
    SessionAuthenticator for SessionService<C, E, P, S, A>
{
    async fn authorize_session(&self, bearer: &str) -> Result<AccessSession, AccessError> {
        self.authenticate(bearer).await
    }
}

/// Exact verified public catalog and manifest bindings available to the service.
pub trait PublicBindings: Send + Sync {
    fn contains(
        &self,
        pack: &str,
        version: &str,
        digest: &str,
    ) -> impl Future<Output = Result<bool, ServiceFailure>> + Send;
}

pub struct AwsProtectedStore<A, C, P> {
    pub authenticator: A,
    pub admission: DynamoAdmission<C>,
    pub authorization: DynamoAuthorizationStore,
    pub public: P,
    pub s3: Client,
    pub bucket: String,
}

impl<A, C, P> fmt::Debug for AwsProtectedStore<A, C, P> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AwsProtectedStore")
            .finish_non_exhaustive()
    }
}

impl<A, C, P> AwsProtectedStore<A, C, P> {
    async fn get(&self, key: String, limit: usize) -> Result<Vec<u8>, ServiceFailure> {
        let response = self
            .s3
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|_| ServiceFailure::Unavailable)?;
        let mut stream = response.body;
        let mut bytes = Vec::new();
        while let Some(chunk) = stream
            .try_next()
            .await
            .map_err(|_| ServiceFailure::Unavailable)?
        {
            if chunk.len() > limit.saturating_sub(bytes.len()) {
                return Err(ServiceFailure::Unavailable);
            }
            bytes.extend(chunk);
        }
        Ok(bytes)
    }

    async fn json<T: DeserializeOwned>(&self, key: String) -> Result<T, ServiceFailure> {
        let bytes = self.get(key, ENVELOPE_LIMIT).await?;
        serde_json::from_slice(&bytes).map_err(|_| ServiceFailure::Unavailable)
    }
}

impl<A: SessionAuthenticator, C: Clock, P: PublicBindings> ProtectedStore
    for AwsProtectedStore<A, C, P>
{
    async fn authenticate(&self, bearer: &str) -> Result<AccessSession, AccessError> {
        self.authenticator.authorize_session(bearer).await
    }

    async fn admit_verified(&self, uuid: &str) -> Result<(), ServiceFailure> {
        self.admission
            .admit_verified_uuid(uuid)
            .await
            .map_err(|error| {
                if error == RateLimitError::Limited {
                    ServiceFailure::Limited
                } else {
                    ServiceFailure::Unavailable
                }
            })
    }

    async fn snapshot(&self, uuid: &str) -> Result<AuthorizationSnapshot, ServiceFailure> {
        self.authorization
            .snapshot(uuid)
            .await
            .map_err(|_| ServiceFailure::Unavailable)
    }

    async fn public_binding(
        &self,
        pack: &str,
        version: &str,
        digest: &str,
    ) -> Result<bool, ServiceFailure> {
        self.public.contains(pack, version, digest).await
    }

    async fn index(&self, digest: &str) -> Result<IndexDocument, ServiceFailure> {
        let key = format!("indexes/{digest}.json");
        let signature = self.get(format!("{key}.minisig"), SIGNATURE_LIMIT).await?;
        let bytes = self.get(key, MANIFEST_LIMIT).await?;
        Ok(IndexDocument {
            bytes,
            signature: String::from_utf8(signature).map_err(|_| ServiceFailure::Unavailable)?,
        })
    }

    async fn variant(&self, digest: &str) -> Result<SignedVariant, ServiceFailure> {
        self.json(format!("variants/{digest}.json")).await
    }

    async fn card(&self, digest: &str) -> Result<SignedCard, ServiceFailure> {
        self.json(format!("cards/{digest}.json")).await
    }

    async fn cover(&self, digest: &str) -> Result<Vec<u8>, ServiceFailure> {
        self.get(format!("objects/{digest}"), COVER_LIMIT).await
    }

    async fn presign_file(
        &self,
        digest: &str,
        issued_at: u64,
        lifetime: Duration,
    ) -> Result<String, ServiceFailure> {
        let key = format!("objects/{digest}");
        let physical_object = self
            .s3
            .head_object()
            .bucket(&self.bucket)
            .key(&key)
            .send()
            .await
            .map_err(|_| ServiceFailure::Unavailable)?;
        let version = physical_object
            .version_id()
            .filter(|value| !value.is_empty() && *value != "null")
            .ok_or(ServiceFailure::Unavailable)?;
        let issued_at = UNIX_EPOCH
            .checked_add(Duration::from_secs(issued_at))
            .ok_or(ServiceFailure::Unavailable)?;
        let config = PresigningConfig::builder()
            .start_time(issued_at)
            .expires_in(lifetime)
            .build()
            .map_err(|_| ServiceFailure::Unavailable)?;
        let request = self
            .s3
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .version_id(version)
            .presigned(config)
            .await
            .map_err(|_| ServiceFailure::Unavailable)?;
        Ok(request.uri().to_owned())
    }
}
