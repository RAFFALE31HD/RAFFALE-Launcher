//! Account authorization for the core launch service.

use std::sync::{Arc, Weak};

use secrecy::{ExposeSecret, SecretString};

use super::{
    AccountService, Inner, Recovery, RegisteredAccount, RenewalMode, Session, State, namespace,
    provider::REQUEST_TIMEOUT,
};
use crate::{
    error::ErrorCode, ipc_types::AccountSessionState, launch::policy::CachedSessionPolicy,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchAccountView {
    pub selection_revision: u64,
    pub active_uuid: Option<String>,
    pub state: Option<AccountSessionState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchConnectivity {
    Online,
    CachedLocal,
}

/// Launch metadata bound to a verified game session. The service retains the credential.
pub struct AuthorizedLaunchAccount {
    service: Weak<Inner>,
    uuid: String,
    username: String,
    xuid: Option<SecretString>,
    client_id: String,
    namespace: String,
    selection_revision: u64,
    credential_revision: u64,
    connectivity: LaunchConnectivity,
}

impl std::fmt::Debug for AuthorizedLaunchAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthorizedLaunchAccount")
            .finish_non_exhaustive()
    }
}

impl AuthorizedLaunchAccount {
    pub fn uuid(&self) -> &str {
        &self.uuid
    }

    pub fn username(&self) -> &str {
        &self.username
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub const fn credential_revision(&self) -> u64 {
        self.credential_revision
    }

    pub const fn connectivity(&self) -> LaunchConnectivity {
        self.connectivity
    }

    pub fn xuid(&self) -> Option<&str> {
        self.xuid.as_ref().map(ExposeSecret::expose_secret)
    }

    pub fn require_xuid(&self) -> Result<&str, ErrorCode> {
        self.xuid().ok_or(ErrorCode::LaunchXuidUnavailable)
    }
}

impl AccountService {
    pub async fn launch_account_view(&self) -> Result<LaunchAccountView, ErrorCode> {
        let state = self.0.state.lock().await;
        let view = state.view()?;
        let status = view
            .active_uuid
            .as_ref()
            .and_then(|uuid| view.accounts.iter().find(|account| &account.uuid == uuid))
            .map(|account| account.state);
        Ok(LaunchAccountView {
            selection_revision: state.selection_revision,
            active_uuid: view.active_uuid,
            state: status,
        })
    }

    /// Bind to the selected account, joining an existing silent renewal when necessary.
    pub async fn acquire_launch_account(
        &self,
        selection_revision: u64,
        policy: CachedSessionPolicy,
    ) -> Result<AuthorizedLaunchAccount, ErrorCode> {
        let client_id = self.0.client_id.as_deref().map_err(|error| *error)?;
        let client_namespace = namespace(client_id);
        let allow_cached = policy.allows_fallback(self.0.provider.is_loopback_fixture());
        let mut updates = self.0.list_view.subscribe();
        let mut joined_renewal = false;
        let (mut identity, token) = loop {
            {
                let mut state = self.0.state.lock().await;
                let account = state.launch_account(selection_revision)?;
                if account.namespace != client_namespace {
                    return Err(ErrorCode::ReauthenticationRequired);
                }
                let uuid = &account.uuid;
                let error = state.renewal_errors.get(uuid).copied();
                if let Some(error) = error.filter(|error| is_positive_denial(*error)) {
                    return Err(error);
                }
                if !state.renewing.contains_key(uuid) {
                    let session = state
                        .sessions
                        .get(uuid)
                        .filter(|session| session.is_valid());
                    // Renew early if the existing session may expire during a provider request.
                    if joined_renewal
                        || session.is_some_and(|session| !session.expires_within(REQUEST_TIMEOUT))
                    {
                        let session =
                            session.ok_or(error.unwrap_or(ErrorCode::AuthProviderUnavailable))?;
                        let mut identity = AuthorizedLaunchAccount {
                            service: Arc::downgrade(&self.0),
                            uuid: session.profile.uuid.clone(),
                            username: session.profile.username.clone(),
                            xuid: session.profile.xuid.clone(),
                            client_id: client_id.to_owned(),
                            namespace: account.namespace.clone(),
                            selection_revision,
                            credential_revision: session.revision,
                            connectivity: LaunchConnectivity::Online,
                        };
                        if joined_renewal {
                            identity.connectivity =
                                launch_connectivity(error.map_or(Ok(()), Err), allow_cached)?;
                            return Ok(identity);
                        }
                        break (identity, session.profile.minecraft.clone());
                    }
                    let uuid = uuid.clone();
                    self.queue_renewal(&mut state, &uuid, RenewalMode::Launch)?;
                }
                joined_renewal = true;
            }
            updates.changed().await.map_err(|_| ErrorCode::Internal)?;
        };

        // A warm credential is not evidence of current online reachability or entitlement.
        let outcome = self.0.provider.check_entitlement(&token).await;
        let mut state = self.0.state.lock().await;
        if let Err(error) = outcome
            && is_positive_denial(error)
            && state
                .sessions
                .get(&identity.uuid)
                .map(|session| session.revision)
                == Some(identity.credential_revision)
        {
            state.sessions.remove(&identity.uuid);
            state.renewal_errors.insert(identity.uuid.clone(), error);
            let status = if error == ErrorCode::ReauthenticationRequired {
                AccountSessionState::ReauthenticationRequired
            } else {
                AccountSessionState::Unavailable
            };
            state.statuses.insert(identity.uuid.clone(), status);
            self.arm_renewal_timer(&mut state);
            self.changed(&mut state);
        }
        state.launch_session(&identity)?;
        identity.connectivity = launch_connectivity(outcome, allow_cached)?;
        Ok(identity)
    }

    /// Recheck under the account lock and run the synchronous spawn callback while it is held.
    pub(crate) async fn with_launch_credential<T>(
        &self,
        identity: &AuthorizedLaunchAccount,
        spawn: impl FnOnce(&SecretString) -> T,
    ) -> Result<T, ErrorCode> {
        if !identity.service.ptr_eq(&Arc::downgrade(&self.0)) {
            return Err(ErrorCode::AccountMismatch);
        }
        let state = self.0.state.lock().await;
        let session = state.launch_session(identity)?;
        Ok(spawn(&session.profile.minecraft))
    }

    /// Check an acquired identity without giving callers access to the credential.
    pub async fn check_launch_account(
        &self,
        identity: &AuthorizedLaunchAccount,
    ) -> Result<(), ErrorCode> {
        self.with_launch_credential(identity, |_| ()).await
    }
}

impl State {
    fn launch_account(&self, selection_revision: u64) -> Result<&RegisteredAccount, ErrorCode> {
        if selection_revision != self.selection_revision {
            return Err(ErrorCode::AccountMismatch);
        }
        let registry = self.registry()?;
        let uuid = registry
            .active_uuid
            .as_deref()
            .ok_or(ErrorCode::ReauthenticationRequired)?;
        if matches!(&registry.recovery, Some(Recovery::Remove { uuid: affected }) if affected == uuid)
        {
            return Err(ErrorCode::AccountRemovalPending);
        }
        if matches!(&registry.recovery, Some(Recovery::Register { account, .. }) if account.uuid == uuid)
        {
            return Err(ErrorCode::AuthAttemptBusy);
        }
        registry.accounts.get(uuid).ok_or(ErrorCode::AccountUnknown)
    }

    fn launch_session(&self, identity: &AuthorizedLaunchAccount) -> Result<&Session, ErrorCode> {
        let account = self.launch_account(identity.selection_revision)?;
        if account.uuid != identity.uuid || account.namespace != identity.namespace {
            return Err(ErrorCode::AccountMismatch);
        }
        if let Some(error) = self
            .renewal_errors
            .get(&identity.uuid)
            .filter(|error| is_positive_denial(**error))
        {
            return Err(*error);
        }
        if self.renewing.contains_key(&identity.uuid) {
            return Err(ErrorCode::AuthProviderUnavailable);
        }
        let session = self
            .sessions
            .get(&identity.uuid)
            .filter(|session| session.revision == identity.credential_revision)
            .ok_or(ErrorCode::AccountMismatch)?;
        if !session.is_valid() {
            return Err(ErrorCode::AuthProviderUnavailable);
        }
        Ok(session)
    }
}

fn launch_connectivity(
    outcome: Result<(), ErrorCode>,
    allow_cached: bool,
) -> Result<LaunchConnectivity, ErrorCode> {
    match outcome {
        Ok(()) => Ok(LaunchConnectivity::Online),
        Err(ErrorCode::NetworkUnavailable) if allow_cached => Ok(LaunchConnectivity::CachedLocal),
        Err(error) => Err(error),
    }
}

pub(super) const fn is_positive_denial(error: ErrorCode) -> bool {
    matches!(
        error,
        ErrorCode::ReauthenticationRequired
            | ErrorCode::MinecraftJavaNotOwned
            | ErrorCode::MinecraftProfileMissing
            | ErrorCode::AuthProviderDenied
            | ErrorCode::AppNotApproved
            | ErrorCode::XboxProfileMissing
            | ErrorCode::XboxRegionUnavailable
            | ErrorCode::XboxParentalConsentRequired
            | ErrorCode::XboxAgeVerificationRequired
            | ErrorCode::XboxCurfew
    )
}
