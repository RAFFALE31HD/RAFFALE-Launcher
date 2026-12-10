//! Account-bound restricted access and decision admission.

pub mod catalog;
mod client;
pub mod desktop;
pub mod download;
mod endpoints;
mod scope;

use std::{
    fmt,
    future::Future,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::{Duration, UNIX_EPOCH},
};

use access_contract::{DeliveryGrant, DeliveryRequest, ReleaseBinding, SessionRequest};
use secrecy::SecretString;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub use client::{AccessClient, DecisionMetadata};
pub use scope::{DecisionRequest, DecisionScope, DecisionTarget};

use self::client::{BoundRoute, CatalogResponse};
use crate::{
    accounts::{AccountService, AuthorizedLaunchAccount, store::canonical_uuid},
    error::{AccessError, ErrorCode},
    launch::policy::CachedSessionPolicy,
};

// Absolute session lifetime from Feature 007's implementation plan.
const SESSION_LIFETIME: u64 = 60 * 60;

pub trait AccessClock: Send + Sync {
    fn unix_seconds(&self) -> u64;
}

#[derive(Debug)]
pub struct SystemAccessClock;

impl AccessClock for SystemAccessClock {
    fn unix_seconds(&self) -> u64 {
        UNIX_EPOCH.elapsed().unwrap_or_default().as_secs()
    }
}

#[derive(Clone)]
pub struct AccessScope(Arc<ScopeIdentity>);

struct ScopeIdentity {
    uuid: String,
    selection_revision: u64,
    root_revision: u64,
    retired: CancellationToken,
    retirement: OnceLock<AccessError>,
}

impl fmt::Debug for AccessScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessScope").finish_non_exhaustive()
    }
}

impl AccessScope {
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn owner(&self) -> &str {
        &self.0.uuid
    }

    pub(crate) async fn retired(&self) {
        self.0.retired.cancelled().await;
    }

    pub fn selection_revision(&self) -> u64 {
        self.0.selection_revision
    }

    pub fn root_revision(&self) -> u64 {
        self.0.root_revision
    }
}

struct AccessSession {
    account: AuthorizedLaunchAccount,
    bearer: SecretString,
    minecraft_expiry: u64,
    issued_at: u64,
    service_expiry: u64,
    service_deadline: Instant,
}

impl AccessSession {
    fn check_deadline(&self, now: u64) -> Result<(), AccessError> {
        if now >= self.minecraft_expiry {
            return Err(AccessError::Account(ErrorCode::ReauthenticationRequired));
        }
        if !(self.issued_at..self.service_expiry).contains(&now)
            || Instant::now() >= self.service_deadline
        {
            return Err(AccessError::SessionRequired);
        }
        Ok(())
    }
}

struct ActiveScope {
    identity: AccessScope,
    session: Option<Arc<AccessSession>>,
    decisions: DecisionScope,
}

impl ActiveScope {
    fn handle_decision_error(
        &mut self,
        request: &DecisionRequest,
        error: AccessError,
    ) -> Result<AccessError, AccessError> {
        if error == AccessError::SessionRequired {
            self.session = None;
            self.decisions.invalidate_all();
        } else {
            self.decisions.invalidate(request)?;
        }
        Ok(error)
    }
}

struct DecisionBody<T> {
    request: DecisionRequest,
    revisions: access_contract::DecisionRevisions,
    value: T,
}

#[derive(Default)]
struct State {
    root_revision: u64,
    active: Option<ActiveScope>,
}

pub struct AccessService {
    accounts: AccountService,
    client: AccessClient,
    clock: Arc<dyn AccessClock>,
    state: Arc<Mutex<State>>,
    acquisition: tokio::sync::Mutex<()>,
}

impl fmt::Debug for AccessService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessService").finish_non_exhaustive()
    }
}

impl AccessService {
    pub fn new(
        accounts: AccountService,
        client: AccessClient,
        clock: Arc<dyn AccessClock>,
    ) -> Self {
        Self {
            accounts,
            client,
            clock,
            state: Arc::default(),
            acquisition: tokio::sync::Mutex::new(()),
        }
    }

    /// Activate the current account at the supplied monotonic data-root revision.
    pub async fn activate_scope(&self, root_revision: u64) -> Result<AccessScope, AccessError> {
        let (scope, created) = self
            .accounts
            .with_access_selection(|uuid, selection_revision| {
                let mut state = self.state();
                if state.root_revision > root_revision {
                    return Err(AccessError::ViewChanged);
                }
                if let Some(active) = &state.active
                    && active.identity.0.root_revision == root_revision
                    && active.identity.0.selection_revision == selection_revision
                    && active.identity.0.uuid == uuid
                {
                    return Ok((active.identity.clone(), false));
                }
                state.retire(AccessError::ViewChanged);
                let identity = AccessScope(Arc::new(ScopeIdentity {
                    uuid: uuid.to_owned(),
                    selection_revision,
                    root_revision,
                    retired: CancellationToken::new(),
                    retirement: OnceLock::new(),
                }));
                state.root_revision = root_revision;
                state.active = Some(ActiveScope {
                    identity: identity.clone(),
                    session: None,
                    decisions: DecisionScope::default(),
                });
                Ok((identity, true))
            })
            .await??;
        if created {
            self.watch_selection(&scope);
        }
        Ok(scope)
    }

    fn watch_selection(&self, scope: &AccessScope) {
        let scope = scope.clone();
        let state = Arc::downgrade(&self.state);
        let accounts = self.accounts.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = scope.0.retired.cancelled() => {}
                () = accounts.access_selection_retired(scope.0.selection_revision) => {
                    if let Some(state) = state.upgrade() {
                        let mut state = state.lock().expect("access state lock poisoned");
                        if state.active_for(&scope).is_ok() {
                            state.retire(AccessError::Account(ErrorCode::AccountMismatch));
                        }
                    }
                }
            }
        });
    }

    /// Retire a captured scope during account or root transitions.
    pub fn retire_scope(&self, scope: &AccessScope) {
        let mut state = self.state();
        if state.active_for(scope).is_ok() {
            state.retire(AccessError::ViewChanged);
        }
    }

    /// Acquire an in-memory bearer for the current verified Minecraft profile.
    pub async fn acquire_session(
        &self,
        scope: &AccessScope,
        cancel: &CancellationToken,
    ) -> Result<(), AccessError> {
        self.acquire_session_with(scope, cancel, None).await
    }

    async fn acquire_session_with(
        &self,
        scope: &AccessScope,
        cancel: &CancellationToken,
        ready_account: Option<AuthorizedLaunchAccount>,
    ) -> Result<(), AccessError> {
        if self.client.fixture != self.accounts.is_access_fixture() {
            return Err(AccessError::OriginInvalid);
        }
        self.in_scope(scope, cancel, async {
            let _acquisition = self.acquisition.lock().await;
            if let Ok(session) = self.current_session(scope)
                && self.check_session(scope, &session, |_| ()).await.is_ok()
            {
                return Ok(());
            }

            let account = match ready_account {
                Some(account) => account,
                None => {
                    self.accounts
                        .acquire_launch_account(
                            scope.0.selection_revision,
                            CachedSessionPolicy::default(),
                        )
                        .await?
                }
            };
            if account.uuid() != scope.0.uuid
                || account.selection_revision() != scope.0.selection_revision
            {
                return Err(AccessError::Account(ErrorCode::AccountMismatch));
            }
            let session = self.exchange_account(scope, account).await?;
            self.accounts
                .with_access_credential(&session.account, |_, _| {
                    let mut state = self.state();
                    let active = state.active_for(scope)?;
                    session.check_deadline(self.clock.unix_seconds())?;
                    active.decisions.invalidate_all();
                    active.session = Some(session.clone());
                    Ok(())
                })
                .await?
        })
        .await
    }

    async fn exchange_account(
        &self,
        scope: &AccessScope,
        account: AuthorizedLaunchAccount,
    ) -> Result<Arc<AccessSession>, AccessError> {
        let (credential, expires) = self
            .accounts
            .with_access_credential(&account, |secret, expiry| (secret.clone(), expiry))
            .await?;
        self.state().active_for(scope)?;
        let minecraft_expiry = expires
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if self.clock.unix_seconds() >= minecraft_expiry {
            return Err(AccessError::Account(ErrorCode::ReauthenticationRequired));
        }
        let response = self
            .client
            .exchange(
                &credential,
                &SessionRequest {
                    uuid: account.uuid().to_owned(),
                },
            )
            .await?;
        drop(credential);
        let bearer = SecretString::from(response.bearer);
        if !matches_uuid(&response.uuid, account.uuid()) {
            return Err(AccessError::Account(ErrorCode::AccountMismatch));
        }
        let issued_at = self.clock.unix_seconds();
        let ttl = response.expires_at.saturating_sub(issued_at);
        if ttl == 0 || ttl > SESSION_LIFETIME {
            return Err(AccessError::SessionRequired);
        }
        client::authorization(&bearer)?;
        Ok(Arc::new(AccessSession {
            account,
            bearer,
            minecraft_expiry,
            issued_at,
            service_expiry: response.expires_at,
            service_deadline: Instant::now() + Duration::from_secs(ttl),
        }))
    }

    /// Obtain a bounded catalog response. Verify signed content before accepting its decision.
    pub async fn request_catalog(
        &self,
        scope: &AccessScope,
        cancel: &CancellationToken,
    ) -> Result<ProtectedCatalog, AccessError> {
        self.in_scope(scope, cancel, async {
            let session = self.current_session(scope)?;
            let request = self
                .check_session(scope, &session, |active| {
                    active.decisions.issue(DecisionTarget::Catalog, &[])
                })
                .await?;
            let response = self.client.catalog(&session.bearer).await;
            self.check_session(scope, &session, |active| match response {
                Ok(CatalogResponse::Empty) => {
                    active.decisions.invalidate(&request)?;
                    Ok(ProtectedCatalog::Empty)
                }
                Ok(CatalogResponse::Document { decision, body }) => {
                    Ok(ProtectedCatalog::Document {
                        request,
                        decision,
                        body,
                    })
                }
                Err(error) => Err(active.handle_decision_error(&request, error)?),
            })
            .await?
        })
        .await
    }

    async fn request_bound(
        &self,
        scope: &AccessScope,
        binding: &ReleaseBinding,
        route: BoundRoute,
        cancel: &CancellationToken,
    ) -> Result<DecisionBody<Vec<u8>>, AccessError> {
        let digest = binding
            .binding_digest()
            .map_err(|_| AccessError::ServiceUnavailable)?;
        self.in_scope(scope, cancel, async {
            let session = self.current_session(scope)?;
            let target = match route {
                BoundRoute::Pack | BoundRoute::Installed => DecisionTarget::Binding(digest.clone()),
                BoundRoute::Cover => DecisionTarget::Cover(digest.clone()),
            };
            let request = self
                .check_session(scope, &session, |active| {
                    let dependencies = if matches!(route, BoundRoute::Installed) {
                        &[][..]
                    } else {
                        &[DecisionTarget::Catalog][..]
                    };
                    active.decisions.issue(target, dependencies)
                })
                .await?;
            let response = self
                .client
                .bound(&session.bearer, binding, &digest, route)
                .await;
            self.check_session(scope, &session, |active| match response {
                Ok((revisions, value)) => Ok(DecisionBody {
                    request,
                    revisions,
                    value,
                }),
                Err(error) => Err(active.handle_decision_error(&request, error)?),
            })
            .await?
        })
        .await
    }

    async fn request_delivery(
        &self,
        scope: &AccessScope,
        release: &DecisionRequest,
        binding_digest: String,
        file_id: String,
        cancel: &CancellationToken,
    ) -> Result<DecisionBody<DeliveryGrant>, AccessError> {
        self.in_scope(scope, cancel, async {
            let session = self.current_session(scope)?;
            let target = DecisionTarget::Delivery {
                binding: binding_digest.clone(),
                file_id: file_id.clone(),
            };
            let request = self
                .check_session(scope, &session, |active| {
                    if !active.decisions.is_current(release) {
                        return Err(AccessError::ViewChanged);
                    }
                    Ok(active.decisions.issue_dependent(target, release))
                })
                .await??;
            let response = self
                .client
                .delivery(
                    &session.bearer,
                    &DeliveryRequest {
                        binding_digest,
                        file_id,
                    },
                )
                .await;
            self.check_session(scope, &session, |active| match response {
                Ok((revisions, value)) => {
                    let now = self.clock.unix_seconds();
                    if value.expires_at <= now
                        || value.expires_at > session.service_expiry
                        || value.expires_at - now > 15 * 60
                    {
                        active.decisions.invalidate(&request)?;
                        return Err(AccessError::ServiceUnavailable);
                    }
                    Ok(DecisionBody {
                        request,
                        revisions,
                        value,
                    })
                }
                Err(error) => Err(active.handle_decision_error(&request, error)?),
            })
            .await?
        })
        .await
    }

    pub(crate) async fn with_active_scope<T>(
        &self,
        scope: &AccessScope,
        action: impl FnOnce() -> T,
    ) -> Result<T, AccessError> {
        self.accounts
            .with_access_selection(|owner, revision| {
                let mut state = self.state();
                state.active_for(scope)?;
                if owner != scope.owner() || revision != scope.selection_revision() {
                    return Err(AccessError::ViewChanged);
                }
                Ok(action())
            })
            .await?
    }

    /// Apply verified authorization metadata or run a synchronous final decision guard.
    /// The callback holds the account and access locks and must not call back into either service.
    pub async fn with_decisions<T>(
        &self,
        scope: &AccessScope,
        callback: impl FnOnce(&mut DecisionScope) -> T,
    ) -> Result<T, AccessError> {
        let session = self.current_session(scope)?;
        self.check_session(scope, &session, |active| callback(&mut active.decisions))
            .await
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("access state lock poisoned")
    }

    fn current_session(&self, scope: &AccessScope) -> Result<Arc<AccessSession>, AccessError> {
        let mut state = self.state();
        let active = state.active_for(scope)?;
        let session = active
            .session
            .as_ref()
            .ok_or(AccessError::SessionRequired)?;
        session.check_deadline(self.clock.unix_seconds())?;
        Ok(session.clone())
    }

    async fn check_session<T>(
        &self,
        scope: &AccessScope,
        session: &Arc<AccessSession>,
        callback: impl FnOnce(&mut ActiveScope) -> T,
    ) -> Result<T, AccessError> {
        self.accounts
            .with_access_credential(&session.account, |_, _| {
                let mut state = self.state();
                let active = state.active_for(scope)?;
                if !active
                    .session
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, session))
                {
                    return Err(AccessError::SessionRequired);
                }
                session.check_deadline(self.clock.unix_seconds())?;
                Ok(callback(active))
            })
            .await?
    }

    async fn in_scope<T>(
        &self,
        scope: &AccessScope,
        cancel: &CancellationToken,
        operation: impl Future<Output = Result<T, AccessError>>,
    ) -> Result<T, AccessError> {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(AccessError::ViewChanged),
            () = scope.0.retired.cancelled() => Err(scope.0.retirement.get().copied().unwrap_or(AccessError::ViewChanged)),
            result = operation => result,
        }
    }
}

impl Drop for AccessService {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.retire(AccessError::ViewChanged);
        }
    }
}

impl State {
    fn active_for(&mut self, scope: &AccessScope) -> Result<&mut ActiveScope, AccessError> {
        self.active
            .as_mut()
            .filter(|current| Arc::ptr_eq(&current.identity.0, &scope.0))
            .ok_or(AccessError::ViewChanged)
    }

    fn retire(&mut self, reason: AccessError) {
        if let Some(active) = self.active.take() {
            let _ = active.identity.0.retirement.set(reason);
            active.identity.0.retired.cancel();
        }
    }
}

/// Untrusted protected bytes awaiting signature and decision checks in core.
pub enum ProtectedCatalog {
    Empty,
    Document {
        request: DecisionRequest,
        decision: DecisionMetadata,
        body: Vec<u8>,
    },
}

impl fmt::Debug for ProtectedCatalog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectedCatalog").finish_non_exhaustive()
    }
}

fn matches_uuid(returned: &str, expected: &str) -> bool {
    let bytes = returned.as_bytes();
    let compact =
        if bytes.len() == 36 && [8, 13, 18, 23].iter().all(|&offset| bytes[offset] == b'-') {
            returned.replace('-', "")
        } else {
            returned.to_owned()
        };
    canonical_uuid(&compact).as_deref() == Some(expected)
}
