//! Restricted catalog and the safe desktop projection.

use std::{collections::BTreeMap, sync::Arc};

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use crate::{
    catalog::CatalogService,
    error::{AccessError, ErrorCode},
    install::platform::CompatibilityMode,
    ipc_types::{LocalState, PackCard},
    launch::{
        service::LaunchService,
        state::{DataRootRevision, InstanceSelector, SessionSnapshot},
    },
    modpacks::service::{ModpackService, RestrictedInstalledReceipt, SupplementAccess},
    settings::service::DataRootLease,
};

use super::{
    AccessScope, DecisionScope,
    catalog::{CatalogAccess, InstalledAuthorization, RestrictedCatalogRow, loader_slug},
    download::ProtectedDownloader,
};

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RestrictedCatalog {
    #[ts(type = "number")]
    pub selection_revision: u64,
    #[ts(type = "number")]
    pub revision: u64,
    pub cards: Vec<RestrictedCard>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RestrictedCard {
    pub card: PackCard,
    pub installed: Option<InstanceSelector>,
    pub advertised: bool,
    pub installed_status: Option<RestrictedInstalledStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RestrictedInstalledStatus {
    Eligible,
    Revoked,
    Unavailable,
    Incomplete,
}

enum InstalledCheck {
    Authorized(InstalledAuthorization),
    Revoked,
    Unavailable,
}

impl InstalledCheck {
    fn project(&self, decisions: Option<&DecisionScope>) -> RestrictedInstalledStatus {
        match self {
            Self::Authorized(auth) if decisions.is_some_and(|state| auth.is_current(state)) => {
                RestrictedInstalledStatus::Eligible
            }
            Self::Revoked => RestrictedInstalledStatus::Revoked,
            Self::Authorized(_) | Self::Unavailable => RestrictedInstalledStatus::Unavailable,
        }
    }
}

#[derive(Debug)]
pub struct RestrictedDesktop {
    pub access: CatalogAccess,
    pub downloader: Arc<ProtectedDownloader>,
}

impl RestrictedDesktop {
    pub fn supplement_context(
        &self,
        scope: AccessScope,
        lease: &DataRootLease,
    ) -> SupplementAccess {
        SupplementAccess::new(self.access.clone(), self.downloader.clone(), scope, lease)
    }

    pub async fn active_supplement_context(
        &self,
        catalog: &CatalogService,
        lease: &DataRootLease,
    ) -> Option<SupplementAccess> {
        let scope = catalog.restricted_scope(&self.access).await.ok()?;
        Some(self.supplement_context(scope, lease))
    }

    pub async fn scope(
        &self,
        catalog: &CatalogService,
        selection_revision: u64,
    ) -> Result<AccessScope, AccessError> {
        let scope = catalog.restricted_scope(&self.access).await?;
        if selection_revision != scope.selection_revision() {
            return Err(AccessError::ViewChanged);
        }
        Ok(scope)
    }

    pub async fn catalog(
        &self,
        catalog: &CatalogService,
        modpacks: &ModpackService,
        lease: &DataRootLease,
        refresh: bool,
    ) -> Result<Option<RestrictedCatalog>, AccessError> {
        let scope = match catalog.restricted_scope(&self.access).await {
            Ok(scope) => scope,
            Err(AccessError::Account(ErrorCode::ReauthenticationRequired)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let cancel = CancellationToken::new();
        let (view, discovery_error) = if refresh {
            match catalog.refresh_restricted(&self.access, &cancel).await {
                Ok(view) => (view, None),
                Err(AccessError::ViewChanged) => return Err(AccessError::ViewChanged),
                Err(error) => (catalog.get_with_access(&self.access).await, Some(error)),
            }
        } else {
            (catalog.get_with_access(&self.access).await, None)
        };
        let mut receipts = modpacks
            .restricted_installations(lease, &self.access, &scope)
            .await?;
        receipts.retain(|id, _| !view.public.cards.iter().any(|card| card.id == *id));
        let mut checks = BTreeMap::new();
        if refresh {
            for (id, receipt) in &receipts {
                let decision = match self
                    .access
                    .revalidate_installed(&scope, receipt.owner(), receipt.signed(), &cancel)
                    .await
                {
                    Ok(authorization) => InstalledCheck::Authorized(authorization),
                    Err(AccessError::ResourceUnavailable) => InstalledCheck::Revoked,
                    Err(AccessError::ViewChanged) => return Err(AccessError::ViewChanged),
                    Err(_) => InstalledCheck::Unavailable,
                };
                checks.insert(id.clone(), decision);
            }
        }
        if receipts.is_empty()
            && let Some(error) = discovery_error
        {
            return Err(error);
        }
        let data_root_revision = DataRootRevision::try_from(lease.revision().to_owned())
            .map_err(|_| AccessError::ViewChanged)?;
        let revision = view.restricted_revision;
        let advertised = !view.restricted.is_empty();
        let authorized = checks
            .values()
            .any(|check| matches!(check, InstalledCheck::Authorized(_)));
        let mut cards = project_cards(
            view.restricted,
            receipts,
            &scope,
            &data_root_revision,
            refresh,
        )?;
        catalog
            .with_restricted_projection(
                &self.access,
                &scope,
                lease,
                revision,
                (advertised, authorized),
                |decisions| {
                    for entry in &mut cards {
                        if entry.installed.is_some() {
                            let status = checks
                                .get(&entry.card.id)
                                .map_or(RestrictedInstalledStatus::Unavailable, |check| {
                                    check.project(decisions)
                                });
                            if status != RestrictedInstalledStatus::Eligible
                                || entry.installed_status.is_none()
                            {
                                entry.installed_status = Some(status);
                            }
                        }
                    }
                    Some(RestrictedCatalog {
                        selection_revision: scope.selection_revision(),
                        revision,
                        cards,
                    })
                },
            )
            .await
    }

    pub async fn cover(
        &self,
        catalog: &CatalogService,
        scope: &AccessScope,
        pack_id: &str,
        revision: u64,
    ) -> Result<Vec<u8>, AccessError> {
        let selector = catalog
            .restricted_selector(&self.access, scope, pack_id, revision)
            .await?;
        catalog
            .restricted_cover(&self.access, &selector, &CancellationToken::new())
            .await
    }

    pub async fn install(
        &self,
        catalog: &CatalogService,
        modpacks: &ModpackService,
        scope: &AccessScope,
        lease: DataRootLease,
        (pack_id, revision): (&str, u64),
        compatibility: CompatibilityMode,
    ) -> Result<(), AccessError> {
        let selector = catalog
            .restricted_selector(&self.access, scope, pack_id, revision)
            .await?;
        let cancel = CancellationToken::new();
        let release = catalog
            .restricted_pack(&self.access, &selector, &cancel)
            .await?;
        modpacks
            .install_restricted(
                lease,
                &self.access,
                &self.downloader,
                &release,
                compatibility,
                &cancel,
            )
            .await?;
        Ok(())
    }

    pub async fn play(
        &self,
        launch: &LaunchService,
        scope: &AccessScope,
        instance: &InstanceSelector,
    ) -> Result<SessionSnapshot, AccessError> {
        launch
            .start_restricted(&self.access, scope, instance, &CancellationToken::new())
            .await
    }
}

fn project_cards(
    rows: Vec<RestrictedCatalogRow>,
    mut receipts: BTreeMap<String, RestrictedInstalledReceipt>,
    scope: &AccessScope,
    data_root_revision: &DataRootRevision,
    show_retained: bool,
) -> Result<Vec<RestrictedCard>, AccessError> {
    let mut cards = Vec::new();
    for entry in rows {
        if !entry.selector.scope.same_as(scope) {
            return Err(AccessError::ViewChanged);
        }
        let mut card = entry.card;
        let mut installed_status = None;
        let installed = receipts.remove(&card.id).map(|receipt| {
            if !receipt.is_active() {
                installed_status = Some(RestrictedInstalledStatus::Incomplete);
            }
            card.local_state =
                if receipt.is_active() && &receipt.signed().binding == entry.selector.binding() {
                    LocalState::UpToDate
                } else {
                    LocalState::UpdateAvailable
                };
            InstanceSelector {
                pack_id: card.id.clone(),
                data_root_revision: data_root_revision.clone(),
                generation: receipt.generation(),
            }
        });
        if installed.is_none() {
            card.local_state = LocalState::NotInstalled;
        }
        cards.push(RestrictedCard {
            card,
            installed,
            advertised: true,
            installed_status,
        });
    }
    if show_retained {
        for (id, receipt) in receipts {
            let Some(game) = receipt.game() else { continue };
            cards.push(RestrictedCard {
                card: PackCard {
                    name: id.clone(),
                    description: String::new(),
                    minecraft_version: game.minecraft_version.clone(),
                    loader: loader_slug(game.loader).into(),
                    current_version: receipt.signed().binding.version.clone(),
                    has_cover: false,
                    local_state: LocalState::UpToDate,
                    id: id.clone(),
                },
                installed: Some(InstanceSelector {
                    pack_id: id,
                    generation: receipt.generation(),
                    data_root_revision: data_root_revision.clone(),
                }),
                advertised: false,
                installed_status: (!receipt.is_active())
                    .then_some(RestrictedInstalledStatus::Incomplete),
            });
        }
    }
    Ok(cards)
}
