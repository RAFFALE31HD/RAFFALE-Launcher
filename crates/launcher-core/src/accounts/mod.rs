//! Microsoft account registration and session management.

pub mod avatar;
pub mod endpoints;
mod launch;
pub mod loopback;
pub mod provider;
pub mod store;
pub mod token_store;

use oauth2::CsrfToken;
use secrecy::SecretString;
use std::{
    collections::HashMap,
    fmt,
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::sync::{Mutex, broadcast, watch};
use url::Url;

use self::endpoints::{Endpoints, configured_client_id};
use self::launch::is_positive_denial;
pub use self::launch::{AuthorizedLaunchAccount, LaunchAccountView, LaunchConnectivity};
use self::loopback::BrowserCallback;
use self::provider::{MicrosoftGrant, Provider, REQUEST_TIMEOUT, VerifiedProfile};
use self::store::{Recovery, RegisteredAccount, Registry, RegistryStore, canonical_uuid};
use self::token_store::{NativeTokenStore, TokenStore, credential_location, namespace};
use crate::error::ErrorCode;
use crate::ipc_types::{
    AccountOperation, AccountProgress, AccountSessionState, AccountStep, AccountSummary,
    AccountsView, AttemptPhase, AttemptProgress, AttemptSnapshot, AttemptSummary,
    CurrentAttemptView,
};

// Bounds the interactive browser fallback while allowing account and MFA input.
const BROWSER_DEADLINE: Duration = Duration::from_secs(180);

#[derive(Debug, Clone)]
pub enum AccountEvent {
    Attempt(AttemptProgress),
    Progress(AccountProgress),
    Changed,
}

#[derive(Clone)]
pub struct AccountService(Arc<Inner>);

impl fmt::Debug for AccountService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountService").finish_non_exhaustive()
    }
}

struct Inner {
    store: RegistryStore,
    vault: Arc<dyn TokenStore>,
    client_id: Result<String, ErrorCode>,
    provider: Provider,
    state: Mutex<State>,
    events: broadcast::Sender<AccountEvent>,
    list_view: watch::Sender<Result<AccountsView, ErrorCode>>,
    attempt_view: watch::Sender<CurrentAttemptView>,
}

struct Session {
    profile: VerifiedProfile,
    revision: u64,
}

impl Session {
    const fn new(profile: VerifiedProfile, revision: u64) -> Self {
        Self { profile, revision }
    }

    fn is_valid(&self) -> bool {
        !self.expires_within(Duration::ZERO)
    }

    fn expires_within(&self, duration: Duration) -> bool {
        // Some platforms pause their monotonic clock during system suspend.
        self.profile
            .expires
            .saturating_duration_since(tokio::time::Instant::now())
            <= duration
            || self
                .profile
                .wall_expiry
                .duration_since(SystemTime::now())
                .unwrap_or_default()
                <= duration
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RenewalMode {
    Automatic,
    Manual,
    Launch,
}

struct State {
    registry: Result<Registry, ErrorCode>,
    attempt: CurrentAttemptView,
    attempt_cancel: Option<watch::Sender<bool>>,
    attempt_target: Option<String>,
    attempt_generations: HashMap<String, u64>,
    account_revision: u64,
    selection_revision: u64,
    renewal_errors: HashMap<String, ErrorCode>,
    statuses: HashMap<String, AccountSessionState>,
    sessions: HashMap<String, Session>,
    avatars: HashMap<String, Vec<u8>>,
    generations: HashMap<String, u64>,
    renewing: HashMap<String, u64>,
    renewal_timer: Option<tokio::task::JoinHandle<()>>,
}

impl State {
    fn registry(&self) -> Result<&Registry, ErrorCode> {
        self.registry.as_ref().map_err(|e| *e)
    }

    fn view(&self) -> Result<AccountsView, ErrorCode> {
        let registry = self.registry()?;
        let removing = match &registry.recovery {
            Some(Recovery::Remove { uuid }) => Some(uuid),
            _ => None,
        };
        Ok(AccountsView {
            revision: self.account_revision,
            active_uuid: registry.active_uuid.clone(),
            accounts: registry
                .accounts
                .values()
                .map(|account| AccountSummary {
                    uuid: account.uuid.clone(),
                    username: account.username.clone(),
                    state: if removing == Some(&account.uuid) {
                        AccountSessionState::RemovalPending
                    } else {
                        self.statuses
                            .get(&account.uuid)
                            .copied()
                            .unwrap_or(AccountSessionState::Checking)
                    },
                })
                .collect(),
        })
    }

    fn snapshot(&self, id: &str) -> Result<&AttemptSnapshot, ErrorCode> {
        self.attempt
            .attempt
            .as_ref()
            .filter(|a| a.id == id)
            .ok_or(ErrorCode::AuthAttemptUnknown)
    }
}

impl AccountService {
    pub fn production(path: PathBuf) -> Result<Self, ErrorCode> {
        Self::new(
            RegistryStore::new(path),
            Arc::new(NativeTokenStore),
            configured_client_id(),
            Endpoints::production(),
        )
    }

    pub fn new(
        store: RegistryStore,
        vault: Arc<dyn TokenStore>,
        client_id: Result<String, ErrorCode>,
        endpoints: Endpoints,
    ) -> Result<Self, ErrorCode> {
        let provider = Provider::new(endpoints)?;
        let registry = store.load();
        let (events, _) = broadcast::channel(32);
        let state = State {
            registry,
            attempt: CurrentAttemptView {
                revision: 0,
                attempt: None,
            },
            attempt_cancel: None,
            attempt_target: None,
            attempt_generations: HashMap::new(),
            account_revision: 0,
            selection_revision: 0,
            renewal_errors: HashMap::new(),
            statuses: HashMap::new(),
            sessions: HashMap::new(),
            avatars: HashMap::new(),
            generations: HashMap::new(),
            renewing: HashMap::new(),
            renewal_timer: None,
        };
        let (list_view, _) = watch::channel(state.view());
        let (attempt_view, _) = watch::channel(state.attempt.clone());
        Ok(Self(Arc::new(Inner {
            store,
            vault,
            client_id,
            provider,
            events,
            state: Mutex::new(state),
            list_view,
            attempt_view,
        })))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AccountEvent> {
        self.0.events.subscribe()
    }

    pub fn list(&self) -> Result<AccountsView, ErrorCode> {
        self.0.list_view.borrow().clone()
    }

    pub fn attempt(&self, id: Option<&str>) -> Result<CurrentAttemptView, ErrorCode> {
        let view = self.0.attempt_view.borrow();
        if let Some(id) = id
            && view.attempt.as_ref().is_none_or(|attempt| attempt.id != id)
        {
            return Err(ErrorCode::AuthAttemptUnknown);
        }
        Ok(view.clone())
    }

    pub async fn avatar(&self, uuid: &str) -> Result<Vec<u8>, ErrorCode> {
        let state = self.0.state.lock().await;
        if !state.registry()?.accounts.contains_key(uuid) {
            return Err(ErrorCode::AccountUnknown);
        }
        Ok(state.avatars.get(uuid).cloned().unwrap_or_default())
    }

    fn emit_attempt(&self, state: &mut State) {
        state.attempt.revision += 1;
        let view = &state.attempt;
        self.0.attempt_view.send_replace(view.clone());
        let _ = self.0.events.send(AccountEvent::Attempt(AttemptProgress {
            revision: view.revision,
            attempt: view.attempt.as_ref().map(|a| AttemptSummary {
                id: a.id.clone(),
                phase: a.phase,
            }),
        }));
    }

    fn change_phase(&self, state: &mut State, phase: AttemptPhase, error: Option<ErrorCode>) {
        if let Some(attempt) = state.attempt.attempt.as_mut() {
            attempt.phase = phase;
            attempt.error = error;
            if phase != AttemptPhase::DevicePending {
                attempt.device = None;
            }
        }
        self.emit_attempt(state);
    }

    fn changed(&self, state: &mut State) {
        state.account_revision += 1;
        let _ = self.0.list_view.send_replace(state.view());
        let _ = self.0.events.send(AccountEvent::Changed);
    }

    pub async fn add(
        &self,
        target: Option<&str>,
        open: impl FnOnce(&Url) -> bool,
        completion: String,
    ) -> Result<CurrentAttemptView, ErrorCode> {
        let client_id = self.0.client_id.clone()?;
        let (id, cancel) = {
            let mut state = self.0.state.lock().await;
            let registry = state.registry()?;
            if registry.recovery.is_some()
                || state
                    .attempt
                    .attempt
                    .as_ref()
                    .is_some_and(|a| is_open(a.phase))
            {
                return Err(ErrorCode::AuthAttemptBusy);
            }
            let target = target
                .map(|uuid| {
                    canonical_uuid(uuid)
                        .filter(|uuid| registry.accounts.contains_key(uuid))
                        .ok_or(ErrorCode::AccountUnknown)
                })
                .transpose()?;
            let id = CsrfToken::new_random().secret().clone();
            let (tx, rx) = watch::channel(false);
            state.attempt_target = target;
            let State {
                attempt_generations,
                generations,
                ..
            } = &mut *state;
            attempt_generations.clone_from(generations);
            state.attempt_cancel = Some(tx);
            state.attempt.attempt = Some(AttemptSnapshot {
                id: id.clone(),
                phase: AttemptPhase::BrowserPending,
                device: None,
                error: None,
            });
            self.emit_attempt(&mut state);
            (id, rx)
        };
        let Ok(callback) = BrowserCallback::bind().await else {
            self.fallback(&id).await;
            return self.attempt(None);
        };
        let grant = self.0.provider.browser(&client_id, callback.redirect());
        {
            // Do not open the browser if cancellation won while the listener was binding.
            let state = self.0.state.lock().await;
            if !matches!(state.snapshot(&id),Ok(a) if a.phase==AttemptPhase::BrowserPending) {
                return Ok(state.attempt.clone());
            }
            if !open(&grant.url) {
                drop(state);
                self.fallback(&id).await;
                return self.attempt(None);
            }
        }
        let service = self.clone();
        tokio::spawn(async move {
            let mut cancel = cancel;
            let result = tokio::select! {
                ()=cancelled(&mut cancel)=>return,
                result=tokio::time::timeout(BROWSER_DEADLINE, callback.receive(grant.state.secret().clone(),completion))=>result,
            };
            let code = match result {
                Ok(Ok(code)) => code,
                Err(_) | Ok(Err(ErrorCode::AuthDeviceFlowUnavailable)) => {
                    service.fallback(&id).await;
                    return;
                }
                Ok(Err(error)) => {
                    service.fail_attempt(&id, error).await;
                    return;
                }
            };
            if !service.verifying(&id, AttemptPhase::BrowserPending).await {
                return;
            }
            let result = tokio::select! {
                ()=cancelled(&mut cancel)=>return,
                result=service.0.provider.redeem(&client_id,grant,code)=>result,
            };
            service.complete_attempt(id, result, cancel).await;
        });
        self.attempt(None)
    }

    pub async fn use_device_code(&self, id: &str) -> Result<CurrentAttemptView, ErrorCode> {
        let client_id = self.0.client_id.clone()?;
        let (mut cancel, initial) = {
            let mut state = self.0.state.lock().await;
            if state.snapshot(id)?.phase != AttemptPhase::FallbackAvailable {
                return Err(ErrorCode::AuthDeviceFlowUnavailable);
            }
            let (tx, rx) = watch::channel(false);
            if let Some(old) = state.attempt_cancel.replace(tx) {
                let _ = old.send(true);
            }
            self.change_phase(&mut state, AttemptPhase::DevicePending, None);
            (rx, state.attempt.clone())
        };
        let service = self.clone();
        let id = id.to_owned();
        tokio::spawn(async move {
            let grant = tokio::select! {
                ()=cancelled(&mut cancel)=>return,
                result=service.0.provider.device(&client_id)=> match result {
                    Ok(grant)=>grant,
                    Err(error)=>{service.fail_attempt(&id,error).await;return;}
                },
            };
            {
                let mut state = service.0.state.lock().await;
                let Ok(attempt) = state.snapshot(&id) else {
                    return;
                };
                if attempt.phase != AttemptPhase::DevicePending {
                    return;
                }
                if let Some(snapshot) = state.attempt.attempt.as_mut() {
                    snapshot.device = Some(grant.instructions.clone());
                }
                service.emit_attempt(&mut state);
            }
            let result = tokio::select! {
                ()=cancelled(&mut cancel)=>return,
                result=service.0.provider.poll_device(&client_id,&grant)=>result,
            };
            if !service.verifying(&id, AttemptPhase::DevicePending).await {
                return;
            }
            service.complete_attempt(id, result, cancel).await;
        });
        Ok(initial)
    }

    pub async fn cancel(&self, id: &str) -> Result<CurrentAttemptView, ErrorCode> {
        let view = self.attempt(Some(id))?;
        if !view
            .attempt
            .as_ref()
            .is_some_and(|attempt| can_cancel(attempt.phase))
        {
            return Ok(view);
        }
        let mut state = self.0.state.lock().await;
        if can_cancel(state.snapshot(id)?.phase) {
            if let Some(cancel) = state.attempt_cancel.take() {
                let _ = cancel.send(true);
            }
            self.change_phase(&mut state, AttemptPhase::Cancelled, None);
        }
        Ok(state.attempt.clone())
    }

    async fn fallback(&self, id: &str) {
        let mut state = self.0.state.lock().await;
        if matches!(state.snapshot(id),Ok(a) if a.phase==AttemptPhase::BrowserPending) {
            self.change_phase(&mut state, AttemptPhase::FallbackAvailable, None);
        }
    }

    async fn verifying(&self, id: &str, expected: AttemptPhase) -> bool {
        let mut state = self.0.state.lock().await;
        if !matches!(state.snapshot(id),Ok(a) if a.phase==expected) {
            return false;
        }
        self.change_phase(&mut state, AttemptPhase::Verifying, None);
        true
    }

    async fn fail_attempt(&self, id: &str, error: ErrorCode) {
        let mut state = self.0.state.lock().await;
        if matches!(state.snapshot(id),Ok(a) if can_cancel(a.phase)) {
            self.finish_error(&mut state, error);
        }
    }

    fn finish_error(&self, state: &mut State, error: ErrorCode) {
        tracing::warn!(code=%error,"account sign-in failed");
        let phase = if error == ErrorCode::AuthCodeExpired {
            AttemptPhase::Expired
        } else {
            AttemptPhase::Failure
        };
        self.change_phase(state, phase, Some(error));
    }

    async fn complete_attempt(
        &self,
        id: String,
        result: Result<MicrosoftGrant, ErrorCode>,
        mut cancel: watch::Receiver<bool>,
    ) {
        let grant = match result {
            Ok(grant) => grant,
            Err(error) => {
                self.fail_attempt(&id, error).await;
                return;
            }
        };
        let Some(refresh) = grant.refresh else {
            self.fail_attempt(&id, ErrorCode::AuthProviderUnavailable)
                .await;
            return;
        };
        let profile = tokio::select! {
            ()=cancelled(&mut cancel)=>return,
            result=self.0.provider.verify(grant.access)=> match result {
                Ok(profile)=>profile,
                Err(error)=>{self.fail_attempt(&id,error).await;return;}
            },
        };
        let mut state = self.0.state.lock().await;
        if !matches!(state.snapshot(&id),Ok(a) if a.phase==AttemptPhase::Verifying) {
            return;
        }
        if state
            .attempt_target
            .as_deref()
            .is_some_and(|target| target != profile.uuid)
        {
            self.finish_error(&mut state, ErrorCode::AccountMismatch);
            return;
        }
        let Ok(client_id) = &self.0.client_id else {
            self.finish_error(&mut state, ErrorCode::ClientIdMissing);
            return;
        };
        if state.generations.get(&profile.uuid).copied().unwrap_or(0)
            != state
                .attempt_generations
                .get(&profile.uuid)
                .copied()
                .unwrap_or(0)
        {
            self.finish_error(&mut state, ErrorCode::AccountUnknown);
            return;
        }
        let account = profile.registration(namespace(client_id));
        self.change_phase(&mut state, AttemptPhase::Committing, None);
        match self
            .persist_registration(&mut state, &account, refresh)
            .await
        {
            Ok(()) => {
                let uuid = account.uuid;
                let digest = profile.skin.clone();
                let revision = state.account_revision;
                state
                    .sessions
                    .insert(uuid.clone(), Session::new(profile, revision));
                state.renewal_errors.remove(&uuid);
                tracing::info!("account registered");
                state
                    .statuses
                    .insert(uuid.clone(), AccountSessionState::Ready);
                state.avatars.remove(&uuid);
                self.changed(&mut state);
                self.change_phase(&mut state, AttemptPhase::Success, None);
                self.arm_renewal_timer(&mut state);
                let generation = *state.generations.get(&uuid).unwrap_or(&0);
                drop(state);
                if let Some(digest) = digest {
                    self.load_avatar(uuid, digest, generation).await;
                }
            }
            Err(error) => {
                if matches!(&state.registry,Ok(registry) if matches!(registry.recovery,Some(Recovery::Register{..})))
                {
                    tracing::warn!(code=%error,"account registration needs reconciliation");
                    self.change_phase(&mut state, AttemptPhase::RegistrationPending, None);
                } else {
                    self.finish_error(&mut state, error);
                }
            }
        }
    }

    async fn load_avatar(&self, uuid: String, digest: String, generation: u64) {
        if let Some(png) = avatar::fetch(self.0.provider.textures(), &digest).await {
            let mut state = self.0.state.lock().await;
            if state
                .registry()
                .is_ok_and(|r| r.accounts.contains_key(&uuid))
                && state.generations.get(&uuid).copied().unwrap_or(0) == generation
                && state
                    .sessions
                    .get(&uuid)
                    .is_some_and(|s| s.profile.skin.as_deref() == Some(digest.as_str()))
            {
                state.avatars.insert(uuid, png);
                self.changed(&mut state);
            }
        }
    }

    async fn persist_registration(
        &self,
        state: &mut State,
        account: &RegisteredAccount,
        refresh: SecretString,
    ) -> Result<(), ErrorCode> {
        let mut registry = state.registry()?.clone();
        if registry.recovery.is_some() {
            return Err(ErrorCode::AuthAttemptBusy);
        }
        let old = registry
            .accounts
            .get(&account.uuid)
            .map(|old| old.namespace.clone());
        let same = old.as_ref() == Some(&account.namespace);
        if !same {
            registry.recovery = Some(Recovery::Register {
                account: account.clone(),
                old_namespace: old.clone(),
            });
            self.save(state, &registry).await?;
        }
        *state.generations.entry(account.uuid.clone()).or_default() += 1;
        state.sessions.remove(&account.uuid);
        state.renewing.remove(&account.uuid);
        self.arm_renewal_timer(state);
        state
            .statuses
            .insert(account.uuid.clone(), AccountSessionState::Unavailable);
        self.changed(state);
        let location = credential_location(&account.namespace, &account.uuid);
        self.vault(move |vault| vault.write(&location, &refresh))
            .await?;
        if let Some(old) = old.filter(|_| !same) {
            let location = credential_location(&old, &account.uuid);
            self.vault(move |vault| vault.delete(&location)).await?;
        }
        register(&mut registry, account.clone());
        self.save(state, &registry).await
    }

    pub async fn reconcile(&self) -> Result<(), ErrorCode> {
        let mut state = self.0.state.lock().await;
        let mut registry = state.registry()?.clone();
        if let Some(Recovery::Remove { uuid }) = registry.recovery.clone() {
            return self.remove_locked(&mut state, &uuid).await;
        }
        let Some(Recovery::Register {
            account,
            old_namespace,
        }) = registry.recovery.clone()
        else {
            return Ok(());
        };
        if state.attempt.attempt.is_none() {
            state.attempt.attempt = Some(AttemptSnapshot {
                id: CsrfToken::new_random().secret().clone(),
                phase: AttemptPhase::RegistrationPending,
                device: None,
                error: None,
            });
            self.emit_attempt(&mut state);
        }
        let location = credential_location(&account.namespace, &account.uuid);
        let found = self
            .vault(move |vault| vault.read(&location).map(|token| token.is_some()))
            .await?;
        if found {
            if let Some(old) = old_namespace {
                let old_location = credential_location(&old, &account.uuid);
                self.vault(move |vault| vault.delete(&old_location)).await?;
            }
            register(&mut registry, account);
        } else {
            registry.recovery = None;
        }
        self.save(&mut state, &registry).await?;
        self.changed(&mut state);
        if found {
            self.change_phase(&mut state, AttemptPhase::Success, None);
        } else {
            self.finish_error(&mut state, ErrorCode::CredentialStoreUnavailable);
        }
        Ok(())
    }

    fn progress(
        &self,
        state: &mut State,
        uuid: &str,
        operation: AccountOperation,
        step: AccountStep,
    ) {
        state.account_revision += 1;
        let _ = self.0.events.send(AccountEvent::Progress(AccountProgress {
            uuid: uuid.to_owned(),
            revision: state.account_revision,
            operation,
            step,
        }));
    }

    pub async fn select(&self, uuid: &str) -> Result<AccountsView, ErrorCode> {
        let mut state = self.0.state.lock().await;
        let mut registry = state.registry()?.clone();
        if matches!(&registry.recovery, Some(Recovery::Remove {uuid: removing}) if removing==uuid) {
            return Err(ErrorCode::AccountRemovalPending);
        }
        if !registry.accounts.contains_key(uuid) {
            return Err(ErrorCode::AccountUnknown);
        }
        registry.active_uuid = Some(uuid.to_owned());
        self.save(&mut state, &registry).await?;
        self.changed(&mut state);
        self.arm_renewal_timer(&mut state);
        self.queue_renewal(&mut state, uuid, RenewalMode::Automatic)?;
        state.view()
    }

    pub async fn remove(&self, uuid: &str) -> Result<AccountsView, ErrorCode> {
        let uuid = canonical_uuid(uuid).ok_or(ErrorCode::AccountUnknown)?;
        let mut state = self.0.state.lock().await;
        self.remove_locked(&mut state, &uuid).await?;
        state.view()
    }

    pub async fn retry(&self, uuid: &str) -> Result<AccountsView, ErrorCode> {
        let mut state = self.0.state.lock().await;
        if matches!(&state.registry()?.recovery, Some(Recovery::Remove{uuid:pending}) if pending==uuid)
        {
            self.remove_locked(&mut state, uuid).await?;
        } else {
            self.queue_renewal(&mut state, uuid, RenewalMode::Manual)?;
        }
        state.view()
    }

    pub async fn start(&self) -> Result<(), ErrorCode> {
        // Keep usable accounts available even if an unrelated item's recovery failed.
        let recovery = self.reconcile().await;
        self.resume().await;
        recovery
    }

    pub async fn resume(&self) {
        let mut state = self.0.state.lock().await;
        let uuid = state.registry().ok().and_then(|r| r.active_uuid.clone());
        if let Some(uuid) = uuid {
            let _ = self.queue_renewal(&mut state, &uuid, RenewalMode::Automatic);
        }
    }

    fn arm_renewal_timer(&self, state: &mut State) {
        if let Some(timer) = state.renewal_timer.take() {
            timer.abort();
        }
        let Some(uuid) = state.registry().ok().and_then(|r| r.active_uuid.clone()) else {
            return;
        };
        let Some(session) = state.sessions.get(&uuid) else {
            return;
        };
        if state.statuses.get(&uuid) != Some(&AccountSessionState::Ready) {
            return;
        }
        let expires = session.profile.expires;
        let service = self.clone();
        state.renewal_timer = Some(tokio::spawn(async move {
            tokio::time::sleep_until(expires).await;
            let mut state = service.0.state.lock().await;
            if state.registry().ok().and_then(|r| r.active_uuid.as_deref()) == Some(uuid.as_str()) {
                let _ = service.queue_renewal(&mut state, &uuid, RenewalMode::Automatic);
            }
        }));
    }

    fn queue_renewal(
        &self,
        state: &mut State,
        uuid: &str,
        mode: RenewalMode,
    ) -> Result<(), ErrorCode> {
        let registry = state.registry()?;
        let account = registry
            .accounts
            .get(uuid)
            .ok_or(ErrorCode::AccountUnknown)?
            .clone();
        if matches!(&registry.recovery,
            Some(Recovery::Remove{uuid:affected}) if affected==uuid)
            || matches!(&registry.recovery,Some(Recovery::Register {account,..}) if account.uuid==uuid)
        {
            return Err(ErrorCode::AuthAttemptBusy);
        }
        if state.renewing.contains_key(uuid)
            || state.sessions.get(uuid).is_some_and(|session| {
                let expires_within = if mode == RenewalMode::Launch {
                    REQUEST_TIMEOUT
                } else {
                    Duration::ZERO
                };
                !session.expires_within(expires_within)
            })
            || (mode != RenewalMode::Manual
                && state
                    .renewal_errors
                    .get(uuid)
                    .is_some_and(|error| is_positive_denial(*error)))
        {
            return Ok(());
        }
        let generation = state.generations.get(uuid).copied().unwrap_or(0);
        state.renewing.insert(uuid.to_owned(), generation);
        state
            .statuses
            .insert(uuid.to_owned(), AccountSessionState::Checking);
        self.progress(
            state,
            uuid,
            AccountOperation::Renewal,
            AccountStep::Checking,
        );
        self.changed(state);
        let service = self.clone();
        tokio::spawn(async move {
            let result = service.fetch_session(&account, generation).await;
            service.finish_renewal(account, generation, result).await;
        });
        Ok(())
    }

    async fn fetch_session(
        &self,
        account: &RegisteredAccount,
        generation: u64,
    ) -> Result<VerifiedProfile, ErrorCode> {
        let client_id = self.0.client_id.as_deref().map_err(|e| *e)?;
        if namespace(client_id) != account.namespace {
            return Err(ErrorCode::ReauthenticationRequired);
        }
        let location = credential_location(&account.namespace, &account.uuid);
        let refresh = self
            .vault(move |vault| vault.read(&location))
            .await?
            .ok_or(ErrorCode::ReauthenticationRequired)?;
        {
            let mut state = self.0.state.lock().await;
            if state.generations.get(&account.uuid).copied().unwrap_or(0) != generation {
                return Err(ErrorCode::AccountUnknown);
            }
            self.progress(
                &mut state,
                &account.uuid,
                AccountOperation::Renewal,
                AccountStep::ContactingProvider,
            );
        }
        let next = self.0.provider.renew(client_id, &refresh).await?;
        if let Some(refresh) = next.refresh {
            let mut state = self.0.state.lock().await;
            if state.renewing.get(&account.uuid) != Some(&generation) {
                return Err(ErrorCode::AccountUnknown);
            }
            self.progress(
                &mut state,
                &account.uuid,
                AccountOperation::Renewal,
                AccountStep::SavingSession,
            );
            let location = credential_location(&account.namespace, &account.uuid);
            self.vault(move |vault| vault.write(&location, &refresh))
                .await?;
        }
        let profile = self.0.provider.verify(next.access).await?;
        if profile.uuid != account.uuid {
            return Err(ErrorCode::ReauthenticationRequired);
        }
        Ok(profile)
    }

    async fn finish_renewal(
        &self,
        account: RegisteredAccount,
        generation: u64,
        result: Result<VerifiedProfile, ErrorCode>,
    ) {
        let uuid = &account.uuid;
        let mut state = self.0.state.lock().await;
        if state.renewing.get(uuid) != Some(&generation) {
            return;
        }
        state.renewing.remove(uuid);
        if state.generations.get(uuid).copied().unwrap_or(0) != generation
            || !state
                .registry()
                .is_ok_and(|r| r.accounts.contains_key(uuid))
        {
            return;
        }
        let outcome = self.save_renewal(&mut state, &account, result).await;
        let failure = if let Err(error) = outcome {
            if error != ErrorCode::NetworkUnavailable
                || !state.sessions.get(uuid).is_some_and(Session::is_valid)
            {
                state.sessions.remove(uuid);
            }
            let recorded = state.renewal_errors.entry(uuid.clone()).or_insert(error);
            if !is_positive_denial(*recorded) || is_positive_denial(error) {
                *recorded = error;
            }
            Some(*recorded)
        } else {
            state.renewal_errors.remove(uuid);
            None
        };
        let (status, step) = match failure {
            None => (AccountSessionState::Ready, AccountStep::Ready),
            Some(ErrorCode::ReauthenticationRequired) => (
                AccountSessionState::ReauthenticationRequired,
                AccountStep::ReauthenticationRequired,
            ),
            Some(ErrorCode::NetworkUnavailable) => {
                (AccountSessionState::Offline, AccountStep::Offline)
            }
            Some(_) => (AccountSessionState::Unavailable, AccountStep::Unavailable),
        };
        state.statuses.insert(uuid.clone(), status);
        self.progress(&mut state, uuid, AccountOperation::Renewal, step);
        self.changed(&mut state);
        self.arm_renewal_timer(&mut state);
        drop(state);
        match outcome {
            Ok(Some(digest)) => self.load_avatar(uuid.clone(), digest, generation).await,
            Err(error) => tracing::warn!(code=%error,"account renewal failed"),
            Ok(None) => {}
        }
    }

    async fn save_renewal(
        &self,
        state: &mut State,
        account: &RegisteredAccount,
        result: Result<VerifiedProfile, ErrorCode>,
    ) -> Result<Option<String>, ErrorCode> {
        let profile = result?;
        if profile.username != account.username {
            let mut registry = state.registry()?.clone();
            registry.accounts.insert(
                account.uuid.clone(),
                profile.registration(account.namespace.clone()),
            );
            self.save(state, &registry).await?;
        }
        let digest = profile.skin.clone();
        state.sessions.insert(
            account.uuid.clone(),
            Session::new(profile, state.account_revision),
        );
        tracing::info!("account renewal completed");
        state.avatars.remove(&account.uuid);
        Ok(digest)
    }

    async fn remove_locked(&self, state: &mut State, uuid: &str) -> Result<(), ErrorCode> {
        let mut registry = state.registry()?.clone();
        let Some(account) = registry.accounts.get(uuid) else {
            return Ok(());
        };
        let location = credential_location(&account.namespace, uuid);
        match &registry.recovery {
            None => {
                registry.recovery = Some(Recovery::Remove {
                    uuid: uuid.to_owned(),
                });
                if registry.active_uuid.as_deref() == Some(uuid) {
                    registry.active_uuid = None;
                }
                self.save(state, &registry).await?;
                *state.generations.entry(uuid.to_owned()).or_default() += 1;
                state.sessions.remove(uuid);
                state.renewal_errors.remove(uuid);
                state.renewing.remove(uuid);
                self.arm_renewal_timer(state);
                state.avatars.remove(uuid);
                state.statuses.remove(uuid);
                if state.attempt_target.as_deref() == Some(uuid)
                    && state
                        .attempt
                        .attempt
                        .as_ref()
                        .is_some_and(|a| can_cancel(a.phase))
                {
                    if let Some(cancel) = state.attempt_cancel.take() {
                        let _ = cancel.send(true);
                    }
                    self.change_phase(state, AttemptPhase::Cancelled, None);
                }
                self.changed(state);
            }
            Some(Recovery::Remove { uuid: pending }) if pending == uuid => {}
            Some(_) => return Err(ErrorCode::AccountRemovalPending),
        }
        self.progress(
            state,
            uuid,
            AccountOperation::Removal,
            AccountStep::Removing,
        );
        let outcome = async {
            self.vault(move |vault| vault.delete(&location)).await?;
            registry.accounts.remove(uuid);
            registry.recovery = None;
            self.save(state, &registry).await
        }
        .await;
        let step = if outcome.is_ok() {
            tracing::info!("account removed");
            AccountStep::Removed
        } else {
            AccountStep::RemovalPending
        };
        self.progress(state, uuid, AccountOperation::Removal, step);
        self.changed(state);
        outcome
    }

    async fn vault<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&dyn TokenStore) -> Result<T, token_store::VaultError> + Send + 'static,
    ) -> Result<T, ErrorCode> {
        let vault = Arc::clone(&self.0.vault);
        tokio::task::spawn_blocking(move || operation(vault.as_ref()))
            .await
            .map_err(|_| ErrorCode::CredentialStoreUnavailable)?
            .map_err(Into::into)
    }

    async fn save(&self, state: &mut State, registry: &Registry) -> Result<(), ErrorCode> {
        let store = self.0.store.clone();
        let selection_changed = state.registry()?.active_uuid != registry.active_uuid;
        let next = registry.clone();
        state.registry = Ok(tokio::task::spawn_blocking(move || {
            store.save(&next)?;
            Ok::<_, ErrorCode>(next)
        })
        .await
        .map_err(|_| ErrorCode::AccountRegistryUnavailable)??);
        if selection_changed {
            state.selection_revision += 1;
        }
        Ok(())
    }
}

fn register(registry: &mut Registry, account: RegisteredAccount) {
    if registry.accounts.is_empty() {
        registry.active_uuid = Some(account.uuid.clone());
    }
    registry.accounts.insert(account.uuid.clone(), account);
    registry.recovery = None;
}

fn is_open(phase: AttemptPhase) -> bool {
    can_cancel(phase)
        || matches!(
            phase,
            AttemptPhase::Committing | AttemptPhase::RegistrationPending
        )
}

fn can_cancel(phase: AttemptPhase) -> bool {
    matches!(
        phase,
        AttemptPhase::BrowserPending
            | AttemptPhase::FallbackAvailable
            | AttemptPhase::DevicePending
            | AttemptPhase::Verifying
    )
}

async fn cancelled(cancel: &mut watch::Receiver<bool>) {
    let _ = cancel.wait_for(|cancelled| *cancelled).await;
}

#[cfg(test)]
mod tests {
    use super::{Duration, SecretString, Session, SystemTime, VerifiedProfile};

    #[test]
    fn a_wall_deadline_can_expire_while_the_monotonic_clock_is_still_pending() {
        let profile = VerifiedProfile {
            uuid: String::new(),
            username: String::new(),
            skin: None,
            minecraft: SecretString::from("fixture"),
            xuid: None,
            expires: tokio::time::Instant::now() + Duration::from_secs(60),
            wall_expiry: SystemTime::now() + Duration::from_secs(60),
        };
        let mut session = Session::new(profile, 0);
        assert!(session.is_valid());
        session.profile.wall_expiry = SystemTime::UNIX_EPOCH;
        assert!(session.profile.expires > tokio::time::Instant::now());
        assert!(!session.is_valid());
    }
}
