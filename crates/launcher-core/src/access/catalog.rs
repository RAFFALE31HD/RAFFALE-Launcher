//! Verification and scoped selectors for the restricted catalog.

use std::{
    collections::{BTreeSet, HashSet},
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
};

use access_contract::{
    CardDescriptor, LoaderKind, ProtectedManifest, ReleaseBinding, SignedCard, SignedVariant,
    TargetKind,
    portable_path::{canonical_destination, insert_destination},
};
use tokio_util::sync::CancellationToken;

use super::{
    AccessScope, AccessService, DecisionBody, DecisionMetadata, DecisionRequest, DecisionTarget,
    client::BoundRoute, download::StagedProtectedFile,
};
use crate::{
    accounts::AccountEvent,
    catalog::CatalogService,
    error::AccessError,
    ipc_types::{CatalogView, LocalState, PackCard},
    modpacks::release::VerifiedRelease,
};

/// Restricted discovery shares the configured catalog signing key.
#[derive(Clone)]
pub struct CatalogAccess {
    pub(crate) service: Arc<AccessService>,
    trusted_key: Arc<str>,
}

impl fmt::Debug for CatalogAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CatalogAccess").finish_non_exhaustive()
    }
}

impl CatalogAccess {
    /// Observe verified sign-in in core, independently of renderer navigation.
    pub fn monitor_sessions(
        &self,
        catalog: CatalogService,
    ) -> impl std::future::Future<Output = ()> + Send + use<> {
        let service = Arc::downgrade(&self.service);
        let key = self.trusted_key.clone();
        let mut events = self.service.accounts.subscribe();
        async move {
            let cancel = CancellationToken::new();
            let mut attempted = None;
            loop {
                if let Some(service) = service.upgrade() {
                    let access = Self {
                        service,
                        trusted_key: key.clone(),
                    };
                    if let Some(account) = access.service.accounts.ready_access_account().await
                        && let Ok(scope) = catalog.restricted_scope(&access).await
                    {
                        let identity = (
                            account.selection_revision(),
                            account.credential_revision(),
                            scope.root_revision(),
                        );
                        if attempted != Some(identity) {
                            attempted = Some(identity);
                            let _ = access
                                .service
                                .acquire_session_with(&scope, &cancel, Some(account))
                                .await;
                        }
                    }
                } else {
                    return;
                }
                loop {
                    match events.recv().await {
                        Ok(AccountEvent::Changed)
                        | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    }
                }
            }
        }
    }

    pub(crate) async fn supplement(
        &self,
        scope: &AccessScope,
        release: &VerifiedRelease,
        cancel: &CancellationToken,
    ) -> Result<Option<VerifiedSupplement>, AccessError> {
        self.service.acquire_session(scope, cancel).await?;
        self.service
            .in_scope(scope, cancel, async {
                let session = self.service.current_session(scope)?;
                let request = self
                    .service
                    .check_session(scope, &session, |active| {
                        active.decisions.issue(
                            DecisionTarget::Supplement {
                                id: release.pack_id().to_owned(),
                                version: release.version().to_owned(),
                                public_digest: release.manifest_digest().to_owned(),
                            },
                            &[],
                        )
                    })
                    .await?;
                let response = self
                    .service
                    .client
                    .supplement(
                        &session.bearer,
                        release.pack_id(),
                        release.version(),
                        release.manifest_digest(),
                    )
                    .await
                    .and_then(|value| {
                        value
                            .map(|(metadata, body)| {
                                self.verify_supplement(release, &metadata, &body)
                            })
                            .transpose()
                    });
                self.service
                    .check_session(scope, &session, |active| match response {
                        Ok(Some((binding, manifest, revisions))) => {
                            active.decisions.accept(&request, revisions)?;
                            Ok(Some(VerifiedSupplement {
                                scope: scope.clone(),
                                decision: request,
                                binding,
                                manifest,
                            }))
                        }
                        Ok(None) => {
                            active.decisions.invalidate(&request)?;
                            Ok(None)
                        }
                        Err(error) => Err(active.handle_decision_error(&request, error)?),
                    })
                    .await?
            })
            .await
    }

    fn verify_supplement(
        &self,
        release: &VerifiedRelease,
        metadata: &DecisionMetadata,
        body: &[u8],
    ) -> Result<(ReleaseBinding, ProtectedManifest, DecisionRevisions), AccessError> {
        let invalid = AccessError::ServiceUnavailable;
        let signed: SignedVariant = serde_json::from_slice(body).map_err(|_| invalid)?;
        let manifest = signed.verify(&self.trusted_key).map_err(|_| invalid)?;
        let binding = signed.binding;
        let digest = binding.binding_digest().map_err(|_| invalid)?;
        let revisions = metadata.validate(Some(&digest))?;
        if binding.kind != TargetKind::Supplement
            || binding.pack_id != release.pack_id()
            || binding.version != release.version()
            || binding.public_manifest_digest.as_deref() != Some(release.manifest_digest())
            || binding.origin_publication_revision > revisions.publication
            || !disjoint_destinations(release, &manifest)
        {
            return Err(invalid);
        }
        Ok((binding, manifest, revisions))
    }

    pub(crate) async fn with_supplement_transaction<T>(
        &self,
        supplement: &VerifiedSupplement,
        files: &[StagedProtectedFile],
        action: impl FnOnce() -> T,
    ) -> Result<T, AccessError> {
        let digest = supplement
            .binding
            .binding_digest()
            .map_err(|_| AccessError::ServiceUnavailable)?;
        self.service
            .with_decisions(supplement.scope(), |decisions| {
                if !decisions.is_current(&supplement.decision)
                    || files.iter().any(|file| {
                        file.binding_digest != digest || !decisions.is_current(&file.decision)
                    })
                {
                    return Err(AccessError::ViewChanged);
                }
                Ok(action())
            })
            .await?
    }

    pub fn new(service: Arc<AccessService>, trusted_key: &str) -> Result<Self, AccessError> {
        let trusted_key = trusted_key.trim();
        minisign_verify::PublicKey::from_base64(trusted_key)
            .map_err(|_| AccessError::ServiceUnavailable)?;
        Ok(Self {
            service,
            trusted_key: Arc::from(trusted_key),
        })
    }

    pub(crate) fn trust_fingerprint(&self) -> String {
        crate::modpacks::release::digest(self.trusted_key.as_bytes())
    }

    pub(crate) fn verify_retained_restricted(
        &self,
        signed: &SignedVariant,
    ) -> Result<ProtectedManifest, AccessError> {
        if signed.binding.kind != access_contract::TargetKind::Restricted {
            return Err(AccessError::ResourceUnavailable);
        }
        signed
            .verify(&self.trusted_key)
            .map_err(|_| AccessError::ServiceUnavailable)
    }

    /// Check an installed, owner-bound immutable release independently of discovery.
    pub async fn revalidate_installed(
        &self,
        scope: &AccessScope,
        owner: &str,
        installed: &SignedVariant,
        cancel: &CancellationToken,
    ) -> Result<InstalledAuthorization, AccessError> {
        if scope.0.uuid != owner
            || installed.binding.kind != access_contract::TargetKind::Restricted
        {
            return Err(AccessError::ResourceUnavailable);
        }
        installed
            .verify(&self.trusted_key)
            .map_err(|_| AccessError::ServiceUnavailable)?;
        self.service.acquire_session(scope, cancel).await?;
        let DecisionBody {
            request,
            revisions,
            value,
        } = self
            .service
            .request_bound(scope, &installed.binding, BoundRoute::Installed, cancel)
            .await?;
        let checked = serde_json::from_slice::<SignedVariant>(&value).is_ok_and(|live| {
            live.binding == installed.binding && live.verify(&self.trusted_key).is_ok()
        });
        self.service
            .with_decisions(scope, |decisions| {
                if !checked {
                    decisions.invalidate(&request)?;
                    return Err(AccessError::ServiceUnavailable);
                }
                decisions.accept(&request, revisions)?;
                Ok(InstalledAuthorization {
                    scope: scope.clone(),
                    decision: request,
                })
            })
            .await?
    }

    pub async fn with_installed_authorization<T>(
        &self,
        authorization: &InstalledAuthorization,
        action: impl FnOnce() -> T,
    ) -> Result<T, AccessError> {
        self.service
            .with_decisions(&authorization.scope, |decisions| {
                if !decisions.is_current(&authorization.decision) {
                    return Err(AccessError::ViewChanged);
                }
                Ok(action())
            })
            .await?
    }

    pub(crate) async fn with_installed_game_credential<T>(
        &self,
        authorization: &InstalledAuthorization,
        action: impl FnOnce(&crate::accounts::AuthorizedLaunchAccount, &secrecy::SecretString) -> T,
    ) -> Result<T, AccessError> {
        self.with_decision_game_credential(&authorization.scope, &authorization.decision, action)
            .await
    }

    pub(crate) async fn with_supplement_game_credential<T>(
        &self,
        supplement: &VerifiedSupplement,
        action: impl FnOnce(&secrecy::SecretString) -> T,
    ) -> Result<T, AccessError> {
        self.with_decision_game_credential(supplement.scope(), &supplement.decision, |_, token| {
            action(token)
        })
        .await
    }

    async fn with_decision_game_credential<T>(
        &self,
        scope: &AccessScope,
        decision: &DecisionRequest,
        action: impl FnOnce(&crate::accounts::AuthorizedLaunchAccount, &secrecy::SecretString) -> T,
    ) -> Result<T, AccessError> {
        let service = &self.service;
        let session = service.current_session(scope)?;
        service
            .accounts
            .with_access_credential(&session.account, |token, _| {
                let mut state = service.state();
                let active = state.active_for(scope)?;
                if !active
                    .session
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &session))
                    || !active.decisions.is_current(decision)
                {
                    return Err(AccessError::ViewChanged);
                }
                session.check_deadline(service.clock.unix_seconds())?;
                Ok(action(&session.account, token))
            })
            .await?
    }

    pub(crate) fn verify_cards(
        &self,
        scope: &AccessScope,
        revisions: DecisionRevisions,
        body: &[u8],
    ) -> Result<Vec<RestrictedCatalogRow>, AccessError> {
        let cards: Vec<SignedCard> =
            serde_json::from_slice(body).map_err(|_| AccessError::ServiceUnavailable)?;
        let mut ids = HashSet::with_capacity(cards.len());
        cards
            .into_iter()
            .map(|signed| {
                let card = signed
                    .verify(&self.trusted_key)
                    .map_err(|_| AccessError::ServiceUnavailable)?;
                if card.binding.origin_publication_revision > revisions.publication
                    || card.name.chars().any(char::is_control)
                    || card.description.chars().any(char::is_control)
                    || !ids.insert(card.binding.pack_id.clone())
                {
                    return Err(AccessError::ServiceUnavailable);
                }
                Ok(RestrictedCatalogRow::new(card, scope.clone()))
            })
            .collect()
    }

    pub(crate) async fn pack(
        &self,
        selector: &RestrictedSelector,
        cancel: &CancellationToken,
    ) -> Result<CheckedResponse<(SignedVariant, ProtectedManifest)>, AccessError> {
        let DecisionBody {
            request,
            revisions,
            value,
        } = self
            .service
            .request_bound(
                &selector.scope,
                &selector.card.binding,
                BoundRoute::Pack,
                cancel,
            )
            .await?;
        let key = self.trusted_key.clone();
        let card = selector.card.clone();
        let result = tokio::task::spawn_blocking(move || {
            let signed: SignedVariant =
                serde_json::from_slice(&value).map_err(|_| AccessError::ServiceUnavailable)?;
            let manifest = signed
                .verify(&key)
                .map_err(|_| AccessError::ServiceUnavailable)?;
            if signed.binding != card.binding || manifest.game.as_ref() != Some(&card.game) {
                return Err(AccessError::ServiceUnavailable);
            }
            Ok((signed, manifest))
        })
        .await
        .unwrap_or(Err(AccessError::ServiceUnavailable));
        Ok(CheckedResponse {
            request,
            revisions,
            result,
        })
    }

    pub(crate) async fn cover(
        &self,
        selector: &RestrictedSelector,
        check_image: fn(&[u8]) -> Option<Vec<u8>>,
        cancel: &CancellationToken,
    ) -> Result<CheckedResponse<Vec<u8>>, AccessError> {
        let expected = selector
            .card
            .cover_digest
            .clone()
            .ok_or(AccessError::ResourceUnavailable)?;
        let DecisionBody {
            request,
            revisions,
            value,
        } = self
            .service
            .request_bound(
                &selector.scope,
                &selector.card.binding,
                BoundRoute::Cover,
                cancel,
            )
            .await?;
        let result = tokio::task::spawn_blocking(move || {
            if access_contract::digest(&value) != expected {
                return Err(AccessError::ServiceUnavailable);
            }
            check_image(&value).ok_or(AccessError::ServiceUnavailable)
        })
        .await
        .unwrap_or(Err(AccessError::ServiceUnavailable));
        Ok(CheckedResponse {
            request,
            revisions,
            result,
        })
    }
}

fn disjoint_destinations(release: &VerifiedRelease, supplement: &ProtectedManifest) -> bool {
    let base = release.manifest();
    let mut paths = BTreeSet::new();
    base.files
        .iter()
        .chain(base.overrides.iter().flat_map(|overrides| {
            overrides.files.iter().chain(
                overrides
                    .archives
                    .iter()
                    .flat_map(|archive| &archive.entries),
            )
        }))
        .map(|file| file.path.as_str())
        .chain(
            supplement
                .files
                .iter()
                .map(|file| file.destination.as_str()),
        )
        .all(|path| {
            canonical_destination(path).is_some_and(|path| insert_destination(&mut paths, path))
        })
}

pub(crate) struct VerifiedSupplement {
    pub(super) scope: AccessScope,
    pub(super) decision: DecisionRequest,
    pub(super) binding: ReleaseBinding,
    manifest: ProtectedManifest,
}

impl VerifiedSupplement {
    pub(crate) fn scope(&self) -> &AccessScope {
        &self.scope
    }

    pub(crate) fn binding(&self) -> &ReleaseBinding {
        &self.binding
    }

    pub(crate) fn manifest(&self) -> &ProtectedManifest {
        &self.manifest
    }
}

pub struct InstalledAuthorization {
    scope: AccessScope,
    decision: DecisionRequest,
}

impl fmt::Debug for InstalledAuthorization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstalledAuthorization")
            .finish_non_exhaustive()
    }
}

impl InstalledAuthorization {
    pub(crate) fn is_current(&self, decisions: &super::DecisionScope) -> bool {
        decisions.is_current(&self.decision)
    }
}

pub(crate) use access_contract::DecisionRevisions;

pub(crate) struct CheckedResponse<T> {
    pub request: DecisionRequest,
    pub revisions: DecisionRevisions,
    pub result: Result<T, AccessError>,
}

/// A projection for the access-aware caller. Public operations take only the public view.
#[derive(Clone)]
pub struct ScopedCatalogView {
    pub public: CatalogView,
    pub restricted_revision: u64,
    pub restricted: Vec<RestrictedCatalogRow>,
}

impl fmt::Debug for ScopedCatalogView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopedCatalogView").finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct RestrictedCatalogRow {
    pub card: PackCard,
    pub selector: RestrictedSelector,
}

impl fmt::Debug for RestrictedCatalogRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RestrictedCatalogRow")
            .finish_non_exhaustive()
    }
}

impl RestrictedCatalogRow {
    fn new(descriptor: CardDescriptor, scope: AccessScope) -> Self {
        let card = PackCard {
            id: descriptor.binding.pack_id.clone(),
            name: descriptor.name.clone(),
            description: descriptor.description.clone(),
            minecraft_version: descriptor.game.minecraft_version.clone(),
            loader: loader_slug(descriptor.game.loader).into(),
            current_version: descriptor.binding.version.clone(),
            has_cover: descriptor.cover_digest.is_some(),
            local_state: LocalState::Unavailable,
        };
        Self {
            card,
            selector: RestrictedSelector {
                scope,
                card: Arc::new(descriptor),
            },
        }
    }
}

pub(super) const fn loader_slug(loader: LoaderKind) -> &'static str {
    match loader {
        LoaderKind::Fabric => "fabric",
        LoaderKind::Forge => "forge",
        LoaderKind::Neoforge => "neoforge",
        LoaderKind::Quilt => "quilt",
    }
}

#[derive(Clone)]
pub struct RestrictedSelector {
    pub(crate) scope: AccessScope,
    card: Arc<CardDescriptor>,
}

impl fmt::Debug for RestrictedSelector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RestrictedSelector").finish_non_exhaustive()
    }
}

impl RestrictedSelector {
    pub(crate) fn pack_id(&self) -> &str {
        &self.card.binding.pack_id
    }

    pub(crate) fn binding(&self) -> &access_contract::ReleaseBinding {
        &self.card.binding
    }

    pub(crate) fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.card, &other.card)
    }

    // Public operations are confined to instances/<pack-id>.
    pub fn instance_path(&self, root: &Path) -> PathBuf {
        root.join("restricted-instances")
            .join(&self.scope.0.uuid)
            .join(&self.card.binding.pack_id)
    }
}

/// Signed bytes and parsed payload from a live advertised-release decision.
pub struct VerifiedRestrictedPack {
    pub(crate) selector: RestrictedSelector,
    pub(crate) decision: DecisionRequest,
    pub(crate) signed: SignedVariant,
    pub(crate) manifest: ProtectedManifest,
}

impl fmt::Debug for VerifiedRestrictedPack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedRestrictedPack")
            .finish_non_exhaustive()
    }
}

impl VerifiedRestrictedPack {
    pub fn signed(&self) -> &SignedVariant {
        &self.signed
    }

    pub fn manifest(&self) -> &ProtectedManifest {
        &self.manifest
    }
}
