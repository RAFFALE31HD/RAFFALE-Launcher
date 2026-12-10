mod support;

use std::{
    collections::{BTreeSet, HashMap},
    future::ready,
    io,
    net::IpAddr,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use access_api::{
    authorization::{AuthorizationSnapshot, Membership, PublicationDecision},
    catalog::{
        IndexDocument, ProtectedCatalog, ProtectedReply, ProtectedRequest, ProtectedRoute,
        ProtectedStore, ServiceFailure,
    },
    http::{Request, SessionHttp, SourceAdmission},
    membership::{
        EditError, MembershipEdit, MembershipWriteError, MembershipWriter, apply_membership_edit,
    },
    proof::{Clock, Entropy, EntropyError, ProfileProvider, ProviderError},
    rate_limit::{RateLimitError, VerifiedAdmission},
    session::{AccessError, SessionService},
    store::{AccessSession, Digest, InMemorySessionStore, SessionStore, StoreError},
};
use access_contract::{
    DeliveryGrant, DeliveryRequest, Session, SignedCard, SignedVariant, TargetKind, digest,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use support::{BEARER_CANARY, FixtureClock, MEMBER, OPERATOR, OTHER_ACCOUNT, PUBLIC_PACK};

const KEY: &str = include_str!("fixtures/membership/public-key.txt");
const INDEX: &[u8] = include_bytes!("fixtures/membership/index.json");
const SIGNATURE: &str = include_str!("fixtures/membership/index.minisig");
const STAFF: &str = "fixture-staff";
const BUILDER: &str = "fixture-builder";
const PUBLIC_DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PAYLOAD: &[u8] = b"membership fixture payload";
const PRIVATE_ORIGIN: &str = "https://private.example.invalid";
const MINECRAFT: &str = "synthetic.membership-minecraft-bearer";

struct FixtureProfile;

impl ProfileProvider for FixtureProfile {
    fn authenticated_uuid(
        &self,
        credential: &SecretString,
    ) -> impl Future<Output = Result<String, ProviderError>> + Send {
        assert_eq!(credential.expose_secret(), MINECRAFT);
        ready(Ok(MEMBER.into()))
    }
}

struct FixtureAdmission;

impl SourceAdmission for FixtureAdmission {
    fn admit(&self, _: IpAddr) -> impl Future<Output = Result<(), RateLimitError>> + Send {
        ready(Ok(()))
    }
}

impl VerifiedAdmission for FixtureAdmission {
    fn admit_verified_uuid(
        &self,
        uuid: &str,
    ) -> impl Future<Output = Result<(), RateLimitError>> + Send {
        assert_eq!(uuid, MEMBER);
        ready(Ok(()))
    }
}

type FixtureSessions<'a> = SessionService<
    &'a FixtureClock,
    FixtureEntropy,
    FixtureProfile,
    &'a FixtureStore,
    FixtureAdmission,
>;

struct FixtureEntropy(u8);

impl Entropy for FixtureEntropy {
    fn fill(&self, output: &mut [u8]) -> Result<(), EntropyError> {
        output.fill(self.0);
        Ok(())
    }
}

impl Clock for &FixtureClock {
    fn now(&self) -> u64 {
        FixtureClock::now(self)
    }
}

struct FixtureStore {
    clock: FixtureClock,
    sessions: InMemorySessionStore,
    members: Mutex<HashMap<String, Membership>>,
    grants: Mutex<HashMap<String, u64>>,
    fail_writes: AtomicBool,
    fail_snapshot: AtomicBool,
    fail_recheck: AtomicBool,
}

impl FixtureStore {
    fn new() -> Self {
        Self {
            clock: FixtureClock::new(),
            sessions: InMemorySessionStore::default(),
            members: Mutex::default(),
            grants: Mutex::default(),
            fail_writes: AtomicBool::default(),
            fail_snapshot: AtomicBool::default(),
            fail_recheck: AtomicBool::default(),
        }
    }

    fn sessions(&self) -> FixtureSessions<'_> {
        SessionService::new(
            &self.clock,
            FixtureEntropy(0x3c),
            FixtureProfile,
            self,
            FixtureAdmission,
            Duration::from_secs(1),
        )
    }

    fn service(&self) -> ProtectedCatalog<&Self, &FixtureClock> {
        ProtectedCatalog::new(
            self,
            &self.clock,
            KEY.trim().into(),
            PRIVATE_ORIGIN.parse().unwrap(),
        )
    }

    fn membership(&self, uuid: &str) -> Membership {
        self.members
            .lock()
            .unwrap()
            .get(uuid)
            .cloned()
            .unwrap_or_default()
    }

    fn accept_get(&self, url: &str, range_start: Option<usize>) -> Option<&'static [u8]> {
        let expiry = *self.grants.lock().unwrap().get(url)?;
        if self.clock.now() >= expiry {
            return None;
        }
        PAYLOAD.get(range_start.unwrap_or_default()..)
    }
}

impl SessionStore for &FixtureStore {
    async fn insert_session(
        &self,
        digest: Digest,
        session: AccessSession,
    ) -> Result<(), StoreError> {
        self.sessions.insert_session(digest, session).await
    }

    async fn find_session(&self, digest: Digest) -> Result<Option<AccessSession>, StoreError> {
        self.sessions.find_session(digest).await
    }
}

impl MembershipWriter for FixtureStore {
    async fn replace(&self, edit: &MembershipEdit) -> Result<(), MembershipWriteError> {
        tokio::task::yield_now().await;
        if self.fail_writes.load(Ordering::SeqCst) {
            return Err(MembershipWriteError::Unavailable);
        }
        let mut rows = self.members.lock().unwrap();
        let revision = rows.get(edit.uuid()).map_or(0, |row| row.revision);
        if revision != edit.expected_revision() {
            return Err(MembershipWriteError::StaleRevision);
        }
        rows.insert(
            edit.uuid().to_owned(),
            Membership {
                revision: edit.next_revision(),
                groups: edit.groups().clone(),
            },
        );
        Ok(())
    }
}

fn variants() -> [SignedVariant; 3] {
    [
        include_str!("fixtures/membership/staff.json"),
        include_str!("fixtures/membership/builder.json"),
        include_str!("fixtures/membership/union.json"),
    ]
    .map(|raw| serde_json::from_str(raw).unwrap())
}

impl ProtectedStore for &FixtureStore {
    async fn authenticate(&self, bearer: &str) -> Result<AccessSession, AccessError> {
        let uuid = match bearer {
            BEARER_CANARY => MEMBER,
            "fixture-other-bearer" => OTHER_ACCOUNT,
            _ => return self.sessions().authenticate(bearer).await,
        };
        Ok(AccessSession {
            uuid: uuid.into(),
            issued_at: 1,
            expires_at: 3601,
        })
    }

    fn admit_verified(&self, _: &str) -> impl Future<Output = Result<(), ServiceFailure>> + Send {
        ready(Ok(()))
    }

    fn snapshot(
        &self,
        uuid: &str,
    ) -> impl Future<Output = Result<AuthorizationSnapshot, ServiceFailure>> + Send {
        let snapshot = if self.fail_snapshot.load(Ordering::SeqCst) {
            Err(ServiceFailure::Unavailable)
        } else {
            Ok(AuthorizationSnapshot {
                membership: self.membership(uuid),
                publication: PublicationDecision {
                    revision: 1,
                    digest: digest(INDEX),
                },
            })
        };
        ready(snapshot)
    }

    fn public_binding(
        &self,
        pack: &str,
        version: &str,
        digest: &str,
    ) -> impl Future<Output = Result<bool, ServiceFailure>> + Send {
        ready(Ok(pack == PUBLIC_PACK
            && version == "1.0"
            && digest == PUBLIC_DIGEST))
    }

    fn index(
        &self,
        expected: &str,
    ) -> impl Future<Output = Result<IndexDocument, ServiceFailure>> + Send {
        assert_eq!(expected, digest(INDEX));
        ready(Ok(IndexDocument {
            bytes: INDEX.into(),
            signature: SIGNATURE.into(),
        }))
    }

    fn variant(
        &self,
        expected: &str,
    ) -> impl Future<Output = Result<SignedVariant, ServiceFailure>> + Send {
        ready(
            variants()
                .into_iter()
                .find(|variant| variant.binding.binding_digest().unwrap() == expected)
                .ok_or(ServiceFailure::Unavailable),
        )
    }

    fn card(&self, _: &str) -> impl Future<Output = Result<SignedCard, ServiceFailure>> + Send {
        ready(Err(ServiceFailure::Unavailable))
    }

    fn cover(&self, _: &str) -> impl Future<Output = Result<Vec<u8>, ServiceFailure>> + Send {
        ready(Err(ServiceFailure::Unavailable))
    }

    fn presign_file(
        &self,
        expected: &str,
        issued_at: u64,
        lifetime: Duration,
    ) -> impl Future<Output = Result<String, ServiceFailure>> + Send {
        assert_eq!(expected, digest(PAYLOAD));
        assert_eq!(issued_at, self.clock.now());
        let expires_at = issued_at + lifetime.as_secs();
        let url = format!("{PRIVATE_ORIGIN}/objects/{expected}?fixture-grant={expires_at}");
        self.grants.lock().unwrap().insert(url.clone(), expires_at);
        if self.fail_recheck.swap(false, Ordering::SeqCst) {
            self.fail_snapshot.store(true, Ordering::SeqCst);
        }
        ready(Ok(url))
    }
}

#[tokio::test]
async fn an_exchanged_session_observes_current_membership_on_every_request() {
    let store = FixtureStore::new();
    let authorization = format!("Bearer {MINECRAFT}");
    let reply = SessionHttp::new(store.sessions(), FixtureAdmission)
        .handle(Request {
            method: "POST",
            path: "/v1/session",
            body: br#"{"uuid":"00000000000040008000000000000001"}"#,
            content_type: Some("application/json"),
            source_ip: Some("192.0.2.1".parse().unwrap()),
            authorization: Some(&authorization),
        })
        .await;
    assert_eq!(reply.status, 200);
    let session: Session = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(session.uuid, MEMBER);

    let service = store.service();
    assert_eq!(service.handle(supplement(MINECRAFT)).await.status, 401);
    assert_empty(&service.handle(supplement(&session.bearer)).await);
    let mut audits = Vec::new();
    assert_eq!(
        apply(&store, &edit(MEMBER, 0, &[STAFF]), &mut audits, 1).await,
        Ok(1)
    );
    assert_variant(
        service.handle(supplement(&session.bearer)).await,
        1,
        &["staff-file"],
    );
    assert_eq!(
        apply(&store, &edit(MEMBER, 1, &[]), &mut audits, 2).await,
        Ok(2)
    );
    assert_empty(&service.handle(supplement(&session.bearer)).await);
}

fn supplement(bearer: &str) -> ProtectedRequest<'_> {
    ProtectedRequest {
        bearer: Some(bearer),
        route: ProtectedRoute::Pack {
            kind: TargetKind::Supplement,
            pack_id: PUBLIC_PACK,
            version: "1.0",
            installed_digest: None,
            public_digest: Some(PUBLIC_DIGEST),
        },
    }
}

fn delivery(variant: &SignedVariant, file: &str) -> ProtectedRequest<'static> {
    ProtectedRequest {
        bearer: Some(BEARER_CANARY),
        route: ProtectedRoute::Delivery(DeliveryRequest {
            binding_digest: variant.binding.binding_digest().unwrap(),
            file_id: file.to_owned(),
        }),
    }
}

fn edit(uuid: &str, expected: u64, groups: &[&str]) -> MembershipEdit {
    MembershipEdit::new(
        uuid,
        expected,
        groups.iter().map(|g| (*g).to_owned()).collect(),
    )
    .unwrap()
}

async fn apply(
    store: &FixtureStore,
    edit: &MembershipEdit,
    audits: &mut Vec<Value>,
    entropy: u8,
) -> Result<u64, EditError> {
    apply_membership_edit(store, edit, OPERATOR, &FixtureEntropy(entropy), |event| {
        audits.push(serde_json::to_value(event).unwrap());
        Ok(())
    })
    .await
}

fn assert_empty(reply: &ProtectedReply) {
    assert_eq!(reply.status, 204);
    assert!(reply.body.is_empty() && reply.binding_digest.is_none() && reply.revisions.is_none());
}

fn assert_variant(reply: ProtectedReply, revision: u64, ids: &[&str]) -> SignedVariant {
    assert_eq!(reply.status, 200);
    let revisions = reply.revisions.unwrap();
    assert_eq!(revisions.membership, revision);
    assert_eq!(revisions.publication, 1);
    let signed: SignedVariant = serde_json::from_slice(&reply.body).unwrap();
    let verified = signed.verify(KEY.trim()).unwrap();
    assert_eq!(
        reply.binding_digest.unwrap(),
        signed.binding.binding_digest().unwrap()
    );
    assert_eq!(
        verified
            .files
            .iter()
            .map(|file| file.id.as_str())
            .collect::<BTreeSet<_>>(),
        ids.iter().copied().collect(),
    );
    signed
}

#[tokio::test]
async fn next_refresh_tracks_the_union_and_revocation_for_the_same_session() {
    let store = FixtureStore::new();
    let mut audits = Vec::new();
    let service = store.service();
    assert_empty(&service.handle(supplement(BEARER_CANARY)).await);
    let staff = edit("00000000000040008000000000000001", 0, &[STAFF]);
    assert_eq!(staff.uuid(), MEMBER);
    assert_eq!(apply(&store, &staff, &mut audits, 1).await, Ok(1));
    let staff_variant = assert_variant(
        service.handle(supplement(BEARER_CANARY)).await,
        1,
        &["staff-file"],
    );

    assert_eq!(
        apply(&store, &edit(MEMBER, 1, &[STAFF, BUILDER]), &mut audits, 2).await,
        Ok(2)
    );
    let union = assert_variant(
        service.handle(supplement(BEARER_CANARY)).await,
        2,
        &["staff-file", "builder-file"],
    );
    assert_eq!(
        service
            .handle(delivery(&staff_variant, "staff-file"))
            .await
            .status,
        404
    );
    assert_empty(&service.handle(supplement("fixture-other-bearer")).await);

    assert_eq!(
        apply(&store, &edit(MEMBER, 2, &[BUILDER]), &mut audits, 3).await,
        Ok(3)
    );
    assert_variant(
        service.handle(supplement(BEARER_CANARY)).await,
        3,
        &["builder-file"],
    );
    assert_eq!(
        service.handle(delivery(&union, "staff-file")).await.status,
        404
    );
    assert_eq!(
        apply(&store, &edit(MEMBER, 3, &[]), &mut audits, 4).await,
        Ok(4)
    );
    assert_empty(&service.handle(supplement(BEARER_CANARY)).await);
    assert_eq!(store.membership(MEMBER).revision, 4);
    assert_eq!(
        apply(&store, &edit(MEMBER, 0, &[STAFF]), &mut audits, 5).await,
        Err(EditError::StaleRevision)
    );
}

#[tokio::test]
async fn concurrent_operators_have_one_winner_and_safe_audit_records() {
    let store = FixtureStore::new();
    let staff = edit(MEMBER, 0, &[STAFF]);
    let builder = edit(MEMBER, 0, &[BUILDER]);
    let (mut first, mut second) = (Vec::new(), Vec::new());
    let (left, right) = tokio::join!(
        apply(&store, &staff, &mut first, 1),
        apply(&store, &builder, &mut second, 2)
    );
    let (winning_audit, losing_audit, winning_group) = if left == Ok(1) {
        assert_eq!(right, Err(EditError::StaleRevision));
        (first, second, STAFF)
    } else {
        assert_eq!(left, Err(EditError::StaleRevision));
        assert_eq!(right, Ok(1));
        (second, first, BUILDER)
    };
    assert_eq!(
        store.membership(MEMBER).groups,
        BTreeSet::from([winning_group.to_owned()])
    );
    assert_ne!(
        winning_audit[0]["correlation"],
        losing_audit[0]["correlation"]
    );
    for (events, outcome) in [(winning_audit, "applied"), (losing_audit, "stale_revision")] {
        assert_eq!(events.len(), 2);
        let correlation = events[0]["correlation"].as_str().unwrap();
        assert_eq!(correlation.len(), 32);
        assert_eq!(
            events[0],
            json!({"actor": OPERATOR, "correlation": correlation, "outcome": "attempted"})
        );
        assert_eq!(
            events[1],
            json!({"actor": OPERATOR, "correlation": correlation, "outcome": outcome})
        );
    }
}

#[tokio::test]
async fn expired_grants_reject_fresh_and_range_requests_but_an_accepted_transfer_finishes() {
    let store = FixtureStore::new();
    apply(&store, &edit(MEMBER, 0, &[STAFF]), &mut Vec::new(), 1)
        .await
        .unwrap();
    let service = store.service();
    let variant = assert_variant(
        service.handle(supplement(BEARER_CANARY)).await,
        1,
        &["staff-file"],
    );
    let reply = service.handle(delivery(&variant, "staff-file")).await;
    assert_eq!(reply.status, 200);
    let grant: DeliveryGrant = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(grant.expires_at - store.clock.now(), 15 * 60);
    assert!(
        store
            .accept_get(grant.url.split('?').next().unwrap(), None)
            .is_none()
    );

    store
        .clock
        .advance(grant.expires_at - store.clock.now() - 1);
    let accepted = store.accept_get(&grant.url, None).unwrap();
    assert_eq!(store.accept_get(&grant.url, Some(2)), Some(&PAYLOAD[2..]));
    store.clock.advance(1);
    assert!(store.accept_get(&grant.url, None).is_none());
    assert!(store.accept_get(&grant.url, Some(2)).is_none());
    assert_eq!(accepted, PAYLOAD);

    let reply = service.handle(delivery(&variant, "staff-file")).await;
    assert_eq!(reply.status, 200);
    let renewed: DeliveryGrant = serde_json::from_slice(&reply.body).unwrap();
    assert!(renewed.expires_at > grant.expires_at);
    assert_eq!(store.accept_get(&renewed.url, Some(2)), Some(&PAYLOAD[2..]));
    apply(&store, &edit(MEMBER, 1, &[]), &mut Vec::new(), 2)
        .await
        .unwrap();
    assert_eq!(
        service
            .handle(delivery(&variant, "staff-file"))
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn temporary_failures_neither_disclose_a_grant_nor_act_as_revocation() {
    let store = FixtureStore::new();
    let mut audits = Vec::new();
    let staff = edit(MEMBER, 0, &[STAFF]);
    store.fail_writes.store(true, Ordering::SeqCst);
    assert_eq!(
        apply(&store, &staff, &mut audits, 1).await,
        Err(EditError::Unavailable)
    );
    assert_eq!(audits[1]["outcome"], "unavailable");
    assert_eq!(store.membership(MEMBER).revision, 0);
    store.fail_writes.store(false, Ordering::SeqCst);
    apply(&store, &staff, &mut audits, 2).await.unwrap();

    let service = store.service();
    let variant = assert_variant(
        service.handle(supplement(BEARER_CANARY)).await,
        1,
        &["staff-file"],
    );
    store.fail_recheck.store(true, Ordering::SeqCst);
    let failed = service.handle(delivery(&variant, "staff-file")).await;
    assert_eq!(failed.status, 503);
    assert_eq!(failed.body, br#"{"code":"access_service_unavailable"}"#);
    assert!(failed.revisions.is_none() && failed.binding_digest.is_none());
    assert_eq!(service.handle(supplement(BEARER_CANARY)).await.status, 503);

    store.fail_snapshot.store(false, Ordering::SeqCst);
    assert_variant(
        service.handle(supplement(BEARER_CANARY)).await,
        1,
        &["staff-file"],
    );
    assert_eq!(
        service
            .handle(delivery(&variant, "staff-file"))
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn invalid_input_or_failure_to_record_the_attempt_prevents_a_write() {
    let store = FixtureStore::new();
    for (uuid, revision, groups) in [
        ("player-name", 0, BTreeSet::new()),
        (MEMBER, u64::MAX, BTreeSet::new()),
        (MEMBER, 0, BTreeSet::from(["untrusted\ngroup".to_owned()])),
    ] {
        assert_eq!(
            MembershipEdit::new(uuid, revision, groups).unwrap_err(),
            EditError::InvalidInput
        );
    }
    let edit = edit(MEMBER, 0, &[STAFF]);
    assert_eq!(
        apply_membership_edit(
            &store,
            &edit,
            "actor\nforgery",
            &FixtureEntropy(1),
            |_| panic!("invalid actor will not be audited")
        )
        .await,
        Err(EditError::InvalidInput),
    );
    assert_eq!(
        apply_membership_edit(&store, &edit, OPERATOR, &FixtureEntropy(1), |_| Err(
            io::Error::other("fixture audit failed")
        ))
        .await,
        Err(EditError::AuditUnavailable),
    );
    assert_eq!(store.membership(MEMBER).revision, 0);
}

#[tokio::test]
async fn failed_completion_audit_leaves_an_attempt_and_requires_reconciliation() {
    let store = FixtureStore::new();
    let mut attempted = None;
    let result = apply_membership_edit(
        &store,
        &edit(MEMBER, 0, &[STAFF]),
        OPERATOR,
        &FixtureEntropy(1),
        |event| {
            let event = serde_json::to_value(event).unwrap();
            if event["outcome"] == "attempted" {
                attempted = Some(event);
                Ok(())
            } else {
                Err(io::Error::other("fixture audit became unavailable"))
            }
        },
    )
    .await;
    assert_eq!(result, Err(EditError::AuditUnavailable));
    assert_eq!(attempted.unwrap()["outcome"], "attempted");
    assert_eq!(store.membership(MEMBER).revision, 1);
}
