use std::{
    collections::BTreeSet,
    future::{Future, ready},
    time::Duration,
};

use access_api::{
    authorization::{AuthorizationSnapshot, Membership, PublicationDecision},
    catalog::{IndexDocument, ProtectedCatalog, ProtectedStore, ServiceFailure},
    proof::Clock,
    session::AccessError,
    store::AccessSession,
};
use access_contract::{SignedCard, SignedVariant, digest};

pub(crate) struct FixedClock;

impl Clock for FixedClock {
    fn now(&self) -> u64 {
        1
    }
}

pub(crate) struct FixtureStore {
    pub(crate) publication: u64,
    pub(crate) index: &'static [u8],
    pub(crate) signature: &'static str,
    pub(crate) variant: &'static str,
    pub(crate) card: Option<&'static str>,
    pub(crate) public_digest: Option<&'static str>,
}

impl ProtectedStore for FixtureStore {
    fn authenticate(
        &self,
        bearer: &str,
    ) -> impl Future<Output = Result<AccessSession, AccessError>> + Send {
        let uuid = match bearer {
            super::BEARER_CANARY => Ok(super::MEMBER),
            "fixture-other-bearer" => Ok(super::OTHER_ACCOUNT),
            _ => Err(AccessError::SessionRequired),
        };
        ready(uuid.map(|uuid| AccessSession {
            uuid: uuid.into(),
            issued_at: 1,
            expires_at: 101,
        }))
    }

    fn admit_verified(&self, _: &str) -> impl Future<Output = Result<(), ServiceFailure>> + Send {
        ready(Ok(()))
    }

    fn snapshot(
        &self,
        uuid: &str,
    ) -> impl Future<Output = Result<AuthorizationSnapshot, ServiceFailure>> + Send {
        let groups = if uuid == super::MEMBER {
            BTreeSet::from(["fixture-staff".to_owned()])
        } else {
            BTreeSet::new()
        };
        ready(Ok(AuthorizationSnapshot {
            membership: Membership {
                revision: 4,
                groups,
            },
            publication: PublicationDecision {
                revision: self.publication,
                digest: digest(self.index),
            },
        }))
    }

    fn public_binding(
        &self,
        pack: &str,
        version: &str,
        expected: &str,
    ) -> impl Future<Output = Result<bool, ServiceFailure>> + Send {
        ready(Ok(pack == "fixture-public-pack"
            && version == "1.0"
            && self.public_digest == Some(expected)))
    }

    fn index(&self, _: &str) -> impl Future<Output = Result<IndexDocument, ServiceFailure>> + Send {
        ready(Ok(IndexDocument {
            bytes: self.index.to_vec(),
            signature: self.signature.into(),
        }))
    }

    fn variant(
        &self,
        _: &str,
    ) -> impl Future<Output = Result<SignedVariant, ServiceFailure>> + Send {
        ready(Ok(serde_json::from_str(self.variant).unwrap()))
    }
    fn card(&self, _: &str) -> impl Future<Output = Result<SignedCard, ServiceFailure>> + Send {
        ready(
            self.card
                .map(|card| serde_json::from_str(card).unwrap())
                .ok_or(ServiceFailure::Unavailable),
        )
    }
    fn cover(&self, _: &str) -> impl Future<Output = Result<Vec<u8>, ServiceFailure>> + Send {
        ready(Ok(b"fixture-cover".to_vec()))
    }

    fn presign_file(
        &self,
        digest: &str,
        issued_at: u64,
        lifetime: Duration,
    ) -> impl Future<Output = Result<String, ServiceFailure>> + Send {
        assert_eq!(digest.len(), 128);
        assert_eq!(issued_at, 1);
        assert_eq!(lifetime, Duration::from_secs(100));
        ready(Ok(super::GRANT_CANARY.into()))
    }
}

pub(crate) fn service(
    key: &str,
    store: FixtureStore,
) -> ProtectedCatalog<FixtureStore, FixedClock> {
    ProtectedCatalog::new(
        store,
        FixedClock,
        key.trim().into(),
        "https://private.example.invalid".parse().unwrap(),
    )
}
