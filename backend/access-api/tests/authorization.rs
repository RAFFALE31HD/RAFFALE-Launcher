mod support;

use std::{
    future::{pending, ready},
    sync::{
        Mutex,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    },
    time::Duration,
};

use access_api::{
    proof::{
        Clock, DisabledProfileProvider, Entropy, EntropyError, ProfileProvider, ProviderError,
    },
    rate_limit::{RateLimitError, VerifiedAdmission},
    session::{AccessError, SESSION_TTL_SECONDS, SessionService},
    store::{AccessSession, Digest, InMemorySessionStore, SessionStore, StoreError},
};
use access_contract::SessionRequest;
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest as _, Sha256};
use support::{FixtureClock, MEMBER, OTHER_ACCOUNT};

const MINECRAFT: &str = "synthetic.minecraft-credential";
const EXPIRED: &str = "synthetic.expired-credential";
const COMPACT_MEMBER: &str = "00000000000040008000000000000001";
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

impl Clock for &FixtureClock {
    fn now(&self) -> u64 {
        FixtureClock::now(self)
    }
}

#[derive(Debug, Default)]
struct FixtureEntropy(AtomicU8);

impl Entropy for FixtureEntropy {
    fn fill(&self, output: &mut [u8]) -> Result<(), EntropyError> {
        output.fill(self.0.fetch_add(1, Ordering::Relaxed) + 1);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Lookup {
    Verified(&'static str),
    Unavailable,
    AtDeadline,
    Never,
}

struct SyntheticProvider {
    outcome: Lookup,
    calls: AtomicUsize,
    dropped: AtomicUsize,
}

impl SyntheticProvider {
    fn new(outcome: Lookup) -> Self {
        Self {
            outcome,
            calls: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
        }
    }
}

struct CountDrop<'a>(&'a AtomicUsize);

impl Drop for CountDrop<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

impl ProfileProvider for &SyntheticProvider {
    async fn authenticated_uuid(&self, bearer: &SecretString) -> Result<String, ProviderError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let _drop = CountDrop(&self.dropped);
        if bearer.expose_secret() != MINECRAFT {
            return Err(ProviderError::Invalid);
        }
        match self.outcome {
            Lookup::Verified(uuid) => Ok(uuid.into()),
            Lookup::Unavailable => Err(ProviderError::Unavailable),
            Lookup::AtDeadline => {
                tokio::time::sleep(LOOKUP_TIMEOUT).await;
                Ok(MEMBER.into())
            }
            Lookup::Never => pending().await,
        }
    }
}

#[derive(Default)]
struct RecordingStore {
    inner: InMemorySessionStore,
    writes: Mutex<Vec<(Digest, AccessSession)>>,
    fail: bool,
}

impl SessionStore for &RecordingStore {
    async fn insert_session(
        &self,
        digest: Digest,
        session: AccessSession,
    ) -> Result<(), StoreError> {
        if self.fail {
            return Err(StoreError::Unavailable);
        }
        self.inner.insert_session(digest, session.clone()).await?;
        self.writes.lock().unwrap().push((digest, session));
        Ok(())
    }

    async fn find_session(&self, digest: Digest) -> Result<Option<AccessSession>, StoreError> {
        self.inner.find_session(digest).await
    }
}

#[derive(Default)]
struct Admission {
    uuids: Mutex<Vec<String>>,
    error: Option<RateLimitError>,
}

impl VerifiedAdmission for &Admission {
    fn admit_verified_uuid(
        &self,
        uuid: &str,
    ) -> impl Future<Output = Result<(), RateLimitError>> + Send {
        self.uuids.lock().unwrap().push(uuid.into());
        ready(self.error.map_or(Ok(()), Err))
    }
}

type Service<'a> = SessionService<
    &'a FixtureClock,
    FixtureEntropy,
    &'a SyntheticProvider,
    &'a RecordingStore,
    &'a Admission,
>;

fn service<'a>(
    clock: &'a FixtureClock,
    provider: &'a SyntheticProvider,
    store: &'a RecordingStore,
    admission: &'a Admission,
) -> Service<'a> {
    SessionService::new(
        clock,
        FixtureEntropy::default(),
        provider,
        store,
        admission,
        LOOKUP_TIMEOUT,
    )
}

fn request(uuid: &str) -> SessionRequest {
    SessionRequest { uuid: uuid.into() }
}

fn credential(value: &str) -> SecretString {
    SecretString::from(value.to_owned())
}

#[tokio::test]
async fn exchanges_a_verified_uuid_and_persists_only_the_session_digest_and_metadata() {
    let clock = FixtureClock::new();
    let provider = SyntheticProvider::new(Lookup::Verified(COMPACT_MEMBER));
    let store = RecordingStore::default();
    let admission = Admission::default();
    let service = service(&clock, &provider, &store, &admission);
    let session = service
        .exchange(&request(MEMBER), &credential(MINECRAFT))
        .await
        .unwrap();
    assert_eq!(session.uuid, MEMBER);
    assert!(!session.bearer.is_empty());
    assert_ne!(session.bearer, MINECRAFT);
    assert_eq!(session.expires_at, clock.now() + SESSION_TTL_SECONDS);
    assert_eq!(*admission.uuids.lock().unwrap(), [MEMBER]);
    {
        let writes = store.writes.lock().unwrap();
        let [(actual_digest, record)] = writes.as_slice() else {
            panic!("expected one persisted session");
        };
        let expected: Digest = Sha256::digest(session.bearer.as_bytes()).into();
        assert_eq!(actual_digest, &expected);
        assert_eq!(record.uuid, MEMBER);
        assert_eq!(record.issued_at, clock.now());
        assert_eq!(record.expires_at, session.expires_at);
        let diagnostics = format!("{record:?} {session:?} {service:?}");
        assert!(!diagnostics.contains(MINECRAFT) && !diagnostics.contains(&session.bearer));
    }
    assert_eq!(
        service.authenticate(&session.bearer).await.unwrap().uuid,
        MEMBER
    );
    assert_eq!(
        service.authenticate(MINECRAFT).await.unwrap_err(),
        AccessError::SessionRequired
    );
    clock.advance(SESSION_TTL_SECONDS);
    assert_eq!(
        service.authenticate(&session.bearer).await.unwrap_err(),
        AccessError::SessionRequired
    );
}

#[tokio::test]
async fn rejects_invalid_or_expired_credentials_and_mismatched_profiles() {
    let clock = FixtureClock::new();
    let store = RecordingStore::default();
    let admission = Admission::default();
    let provider = SyntheticProvider::new(Lookup::Verified(MEMBER));
    let service = service(&clock, &provider, &store, &admission);
    for (uuid, token) in [
        (MEMBER, "synthetic.invalid-credential"),
        (MEMBER, EXPIRED),
        (OTHER_ACCOUNT, MINECRAFT),
    ] {
        assert_eq!(
            service
                .exchange(&request(uuid), &credential(token))
                .await
                .unwrap_err(),
            AccessError::ProofInvalid
        );
    }
    assert_eq!(provider.calls.load(Ordering::Relaxed), 3);
    assert!(admission.uuids.lock().unwrap().is_empty());
    assert!(store.writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn malformed_client_uuid_skips_lookup_and_malformed_profile_fails_closed() {
    let clock = FixtureClock::new();
    let store = RecordingStore::default();
    let admission = Admission::default();
    let provider = SyntheticProvider::new(Lookup::Verified("malformed-profile"));
    let service = service(&clock, &provider, &store, &admission);
    assert_eq!(
        service
            .exchange(&request("not-a-uuid"), &credential(MINECRAFT))
            .await
            .unwrap_err(),
        AccessError::ProofInvalid
    );
    assert_eq!(provider.calls.load(Ordering::Relaxed), 0);
    assert_eq!(
        service
            .exchange(&request(MEMBER), &credential(MINECRAFT))
            .await
            .unwrap_err(),
        AccessError::ProofInvalid
    );
    assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
    assert!(admission.uuids.lock().unwrap().is_empty());
    assert!(store.writes.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn timeouts_cancel_the_lookup_and_boundary_success_is_too_late() {
    let clock = FixtureClock::new();
    let store = RecordingStore::default();
    let admission = Admission::default();
    for outcome in [Lookup::Never, Lookup::AtDeadline, Lookup::Unavailable] {
        let provider = SyntheticProvider::new(outcome);
        let service = service(&clock, &provider, &store, &admission);
        assert_eq!(
            service
                .exchange(&request(MEMBER), &credential(MINECRAFT))
                .await
                .unwrap_err(),
            AccessError::Unavailable
        );
        assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
        assert_eq!(provider.dropped.load(Ordering::Relaxed), 1);
    }
    assert!(admission.uuids.lock().unwrap().is_empty());
    assert!(store.writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn verified_admission_is_required_before_a_session_can_be_written() {
    let clock = FixtureClock::new();
    let store = RecordingStore::default();
    let provider = SyntheticProvider::new(Lookup::Verified(COMPACT_MEMBER));
    for (error, expected) in [
        (RateLimitError::Limited, AccessError::RateLimited),
        (RateLimitError::Unavailable, AccessError::Unavailable),
    ] {
        let admission = Admission {
            error: Some(error),
            ..Admission::default()
        };
        let service = service(&clock, &provider, &store, &admission);
        assert_eq!(
            service
                .exchange(&request(MEMBER), &credential(MINECRAFT))
                .await
                .unwrap_err(),
            expected
        );
        assert_eq!(*admission.uuids.lock().unwrap(), [MEMBER]);
        assert!(store.writes.lock().unwrap().is_empty());
    }
    assert_eq!(provider.calls.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn failed_session_writes_and_the_disabled_provider_return_no_bearer() {
    let clock = FixtureClock::new();
    let store = RecordingStore {
        fail: true,
        ..RecordingStore::default()
    };
    let admission = Admission::default();
    let provider = SyntheticProvider::new(Lookup::Verified(MEMBER));
    let enabled = service(&clock, &provider, &store, &admission);
    assert_eq!(
        enabled
            .exchange(&request(MEMBER), &credential(MINECRAFT))
            .await
            .unwrap_err(),
        AccessError::Unavailable
    );
    let disabled = SessionService::new(
        &clock,
        FixtureEntropy::default(),
        DisabledProfileProvider,
        &store,
        &admission,
        LOOKUP_TIMEOUT,
    );
    assert_eq!(
        disabled
            .exchange(&request(MEMBER), &credential(MINECRAFT))
            .await
            .unwrap_err(),
        AccessError::Unavailable
    );
    assert_eq!(*admission.uuids.lock().unwrap(), [MEMBER]);
    assert!(store.writes.lock().unwrap().is_empty());
}
