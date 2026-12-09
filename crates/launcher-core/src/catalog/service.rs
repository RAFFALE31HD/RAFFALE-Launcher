use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use tokio::sync::{Mutex, MutexGuard, OnceCell, broadcast, watch};
use url::Url;

use super::{
    cache,
    cover::{COVER_LIMIT, normalize_cover},
    installed::installed_state,
    manifest::{MANIFEST_LIMIT, Manifest},
    preferences::Preferences,
    publication::{PackEntry, valid_pack_id},
    source::{CatalogSource, Publication, Refresh, digest},
};
use crate::{
    error::{CatalogIssue, ErrorCode},
    ipc_types::{
        CatalogChanged, CatalogFreshness, CatalogOperation, CatalogProgress, CatalogStep,
        CatalogView, LocalState, PackCard, PackOption, PackOptionsView,
    },
    modpacks::release::{VerifiedManifest, VerifiedRelease},
};

const COVER_CACHE_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum CatalogEvent {
    Changed(CatalogChanged),
    Progress(CatalogProgress),
}

#[derive(Clone)]
pub struct CatalogService(Arc<Inner>);

impl std::fmt::Debug for CatalogService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogService").finish_non_exhaustive()
    }
}

struct Inner {
    source: Result<CatalogSource, ErrorCode>,
    config_dir: PathBuf,
    state: Mutex<State>,
    initialized: OnceCell<()>,
    refreshed: watch::Sender<()>,
    events: broadcast::Sender<CatalogEvent>,
}

struct State {
    publication: Option<Arc<Publication>>,
    root: Option<PathBuf>,
    root_revision: u64,
    view: CatalogView,
    covers: VecDeque<(String, Vec<u8>)>,
    releases: VecDeque<(String, Arc<VerifiedManifest>)>,
    refresh_failure: Option<CatalogIssue>,
}

impl CatalogService {
    pub fn new(
        source: Result<CatalogSource, ErrorCode>,
        config_dir: PathBuf,
        root: Option<PathBuf>,
    ) -> Self {
        let (events, _) = broadcast::channel(32);
        let (refreshed, _) = watch::channel(());
        Self(Arc::new(Inner {
            source,
            config_dir,
            state: Mutex::new(State {
                publication: None,
                root,
                root_revision: 0,
                covers: VecDeque::new(),
                releases: VecDeque::new(),
                refresh_failure: None,
                view: CatalogView {
                    snapshot_revision: 0,
                    publication_revision: None,
                    freshness: CatalogFreshness::Unavailable,
                    refreshing: false,
                    issue: None,
                    cards: Vec::new(),
                },
            }),
            initialized: OnceCell::new(),
            refreshed,
            events,
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CatalogEvent> {
        self.0.events.subscribe()
    }

    fn cache_path(&self) -> PathBuf {
        self.0.config_dir.join("cache/catalog/publication.json")
    }

    async fn initialize(&self) {
        self.0
            .initialized
            .get_or_init(|| async {
                let Ok(source) = &self.0.source else {
                    if let Err(code) = self.0.source.as_ref() {
                        self.0.state.lock().await.view.issue =
                            Some(CatalogIssue::from(*code).to_ipc());
                    }
                    return;
                };
                let path = self.cache_path();
                let source = source.clone();
                if let Ok(Some(publication)) =
                    tokio::task::spawn_blocking(move || cache::load(&path, &source)).await
                {
                    {
                        let mut state = self.0.state.lock().await;
                        Self::activate(&mut state, publication);
                        state.view.freshness = CatalogFreshness::Cached;
                    }
                    self.rebuild_cards().await;
                }
            })
            .await;
    }

    pub async fn get(&self) -> CatalogView {
        self.initialize().await;
        self.0.state.lock().await.view.clone()
    }

    pub async fn refresh(&self) -> CatalogView {
        self.refresh_state().await.view.clone()
    }

    async fn refresh_state(&self) -> MutexGuard<'_, State> {
        self.initialize().await;
        let mut done = {
            let mut state = self.0.state.lock().await;
            let done = self.0.refreshed.subscribe();
            if !state.view.refreshing {
                state.view.refreshing = true;
                self.invalidate(&mut state);
                let service = self.clone();
                tokio::spawn(async move {
                    service.run_refresh().await;
                });
            }
            done
        };
        let _ = done.changed().await;
        self.0.state.lock().await
    }

    async fn run_refresh(&self) {
        let outcome = self.fetch().await;
        let mut state = self.0.state.lock().await;
        match outcome {
            Ok(issue) => {
                state.refresh_failure = None;
                state.view.issue = issue.map(CatalogIssue::to_ipc);
                state.view.freshness = CatalogFreshness::Fresh;
            }
            Err(issue) => {
                state.refresh_failure = Some(issue);
                state.view.issue = Some(issue.to_ipc());
                state.view.freshness = if state.publication.is_some() {
                    CatalogFreshness::Cached
                } else {
                    CatalogFreshness::Unavailable
                };
            }
        }
        state.view.refreshing = false;
        self.progress(
            &state,
            CatalogOperation::Refresh,
            None,
            CatalogStep::Finished,
        );
        self.invalidate(&mut state);
        self.0.refreshed.send_replace(());
    }

    async fn fetch(&self) -> Result<Option<CatalogIssue>, CatalogIssue> {
        let source = self.0.source.as_ref().map_err(|code| *code)?;
        let previous = {
            let state = self.0.state.lock().await;
            self.progress(
                &state,
                CatalogOperation::Refresh,
                None,
                CatalogStep::Fetching,
            );
            state.publication.clone()
        };
        let refresh = source
            .refresh(previous.as_ref().and_then(|p| p.etag.as_deref()))
            .await?;
        let Refresh::Published(publication) = refresh else {
            return Ok(None);
        };
        if previous.as_ref().is_some_and(|old| {
            publication.catalog.revision < old.catalog.revision
                || (publication.catalog.revision == old.catalog.revision
                    && publication.body != old.body)
        }) {
            return Err(ErrorCode::CatalogRevisionConflict.into());
        }
        {
            let state = self.0.state.lock().await;
            self.progress(
                &state,
                CatalogOperation::Refresh,
                None,
                CatalogStep::Verifying,
            );
            self.progress(&state, CatalogOperation::Refresh, None, CatalogStep::Saving);
        }
        let source = source.clone();
        let path = self.cache_path();
        let (publication, persisted) = tokio::task::spawn_blocking(move || {
            let persisted = cache::save(&path, &source, &publication);
            (publication, persisted)
        })
        .await
        .map_err(|_| ErrorCode::CatalogCacheUnavailable)?;
        {
            let mut state = self.0.state.lock().await;
            Self::activate(&mut state, publication);
        }
        self.rebuild_cards().await;
        Ok(persisted.err().map(Into::into))
    }

    fn activate(state: &mut State, publication: Publication) {
        state.view.publication_revision = Some(publication.catalog.revision);
        state.view.cards = cards(&publication, None);
        state.publication = Some(Arc::new(publication));
    }

    pub async fn observe_data_root(&self, current: impl FnOnce() -> Option<PathBuf>) {
        {
            let mut state = self.0.state.lock().await;
            let root = current();
            if state.root == root {
                return;
            }
            state.root = root;
            state.root_revision += 1;
            if state.root.is_none() {
                let mut changed = false;
                for card in &mut state.view.cards {
                    changed |= card.local_state != LocalState::Unavailable;
                    card.local_state = LocalState::Unavailable;
                }
                if changed {
                    self.invalidate(&mut state);
                }
                return;
            }
        }
        self.rebuild_cards().await;
    }

    /// Recompute local card state after a material instance change.
    pub async fn invalidate_local_projection(&self) {
        self.initialize().await;
        self.0.state.lock().await.root_revision += 1;
        self.rebuild_cards().await;
    }

    async fn rebuild_cards(&self) {
        let (Some(publication), root, root_revision) = ({
            let state = self.0.state.lock().await;
            (
                state.publication.clone(),
                state.root.clone(),
                state.root_revision,
            )
        }) else {
            return;
        };
        let revision = publication.catalog.revision;
        let Ok(cards) =
            tokio::task::spawn_blocking(move || cards(&publication, root.as_deref())).await
        else {
            return;
        };
        let mut state = self.0.state.lock().await;
        if state.root_revision == root_revision
            && state.view.publication_revision == Some(revision)
            && state.view.cards != cards
        {
            state.view.cards = cards;
            self.invalidate(&mut state);
        }
    }

    pub async fn cover(&self, pack_id: &str, revision: u64) -> Result<Vec<u8>, CatalogIssue> {
        self.initialize().await;
        let image = {
            let state = self.0.state.lock().await;
            let Some(image) = pack(&state, pack_id, revision)?.image.clone() else {
                return Ok(Vec::new());
            };
            if let Some((_, bytes)) = state.covers.iter().find(|(key, _)| *key == image.sha256) {
                return Ok(bytes.clone());
            }
            image
        };
        let source = self.0.source.as_ref().map_err(|code| *code)?;
        let url = Url::parse(&image.url).map_err(|_| ErrorCode::CatalogInvalid)?;
        let bytes = match source
            .download(&url, COVER_LIMIT, ErrorCode::CatalogUnreachable)
            .await
        {
            Ok(raw) if digest(&raw) == image.sha256 => {
                tokio::task::spawn_blocking(move || normalize_cover(&raw))
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let mut state = self.0.state.lock().await;
        pack(&state, pack_id, revision)?;
        if !bytes.is_empty() && !state.covers.iter().any(|(key, _)| *key == image.sha256) {
            state.covers.push_back((image.sha256, bytes.clone()));
            while state
                .covers
                .iter()
                .map(|(_, bytes)| bytes.len())
                .sum::<usize>()
                > COVER_CACHE_LIMIT
            {
                state.covers.pop_front();
            }
        }
        Ok(bytes)
    }

    pub async fn options(
        &self,
        pack_id: &str,
        revision: u64,
    ) -> Result<PackOptionsView, CatalogIssue> {
        let result = self.read_options(pack_id, revision).await;
        let state = self.0.state.lock().await;
        if pack(&state, pack_id, revision).is_ok() {
            self.progress(
                &state,
                CatalogOperation::PackOptions,
                Some(pack_id),
                CatalogStep::Finished,
            );
        }
        result
    }

    async fn read_options(
        &self,
        pack_id: &str,
        revision: u64,
    ) -> Result<PackOptionsView, CatalogIssue> {
        let release = self.release(pack_id, revision).await?;
        let path = self.0.config_dir.join("modpack-preferences.json");
        let state = self.0.state.lock().await;
        pack(&state, pack_id, revision)?;
        let preferences = tokio::task::spawn_blocking(move || Preferences::load(&path))
            .await
            .map_err(|_| ErrorCode::CatalogPreferencesUnavailable)??;
        Ok(options_view(&state, revision, &release, &preferences))
    }

    pub async fn set_optional(
        &self,
        pack_id: &str,
        revision: u64,
        item_id: &str,
        enabled: bool,
    ) -> Result<PackOptionsView, CatalogIssue> {
        let release = self.release(pack_id, revision).await?;
        let choice = release
            .client_options()
            .map(|file| file.path.to_ascii_lowercase())
            .find(|path| digest(path.as_bytes()) == item_id)
            .ok_or(ErrorCode::CatalogOptionInvalid)?;
        let service = self.clone();
        let pack_id = pack_id.to_owned();
        // Keep the commit serialized if the calling WebView drops its request.
        tokio::spawn(async move {
            let mut state = service.0.state.lock().await;
            pack(&state, &pack_id, revision)?;
            let path = service.0.config_dir.join("modpack-preferences.json");
            let preferences = tokio::task::spawn_blocking(move || {
                Preferences::load(&path)?.save_choice(&path, pack_id, choice, enabled)
            })
            .await
            .map_err(|_| ErrorCode::CatalogPreferencesUnavailable)??;
            service.invalidate(&mut state);
            Ok(options_view(&state, revision, &release, &preferences))
        })
        .await
        .map_err(|_| ErrorCode::CatalogPreferencesUnavailable)?
    }

    /// Resolve only the exact verified release selected by the caller.
    pub async fn installation_release(
        &self,
        pack_id: &str,
        pack_version: &str,
        revision: u64,
    ) -> Result<Arc<Manifest>, CatalogIssue> {
        let (_, release, _) = self
            .release_snapshot(pack_id, revision, Some(pack_version))
            .await?;
        Ok(release.manifest.clone())
    }

    /// Pin the selected signed publication and exact manifest for the operation's lifetime.
    pub async fn pin_release(
        &self,
        pack_id: &str,
        revision: u64,
        version: &str,
    ) -> Result<VerifiedRelease, CatalogIssue> {
        let (publication, release, sha256) = self
            .release_snapshot(pack_id, revision, Some(version))
            .await?;
        let source = self.0.source.as_ref().map_err(|code| *code)?;
        Ok(VerifiedRelease::new(source, publication, release, sha256))
    }

    /// Revalidate a durable release under the configured key and catalog URL without network access.
    pub async fn load_release_evidence(
        &self,
        data_root: &Path,
        evidence_id: &str,
    ) -> Result<VerifiedRelease, CatalogIssue> {
        let source = self.0.source.as_ref().map_err(|code| *code)?.clone();
        let root = data_root.to_owned();
        let id = evidence_id.to_owned();
        tokio::task::spawn_blocking(move || VerifiedRelease::load(&source, &root, &id))
            .await
            .map_err(|_| ErrorCode::InstallDataUnavailable)?
    }

    /// Refresh before evaluating the pinned release against the latest accepted publication.
    pub async fn check_eligible(&self, release: &VerifiedRelease) -> Result<(), CatalogIssue> {
        let state = self.refresh_state().await;
        self.known_eligibility(&state, release)?;
        if let Some(issue) = state.refresh_failure {
            return Err(issue);
        }
        Ok(())
    }

    /// Check the latest accepted publication without initiating another fetch.
    pub async fn check_known_eligibility(
        &self,
        release: &VerifiedRelease,
    ) -> Result<(), CatalogIssue> {
        self.with_known_eligibility(release, async {}).await
    }

    /// Serialize the final synchronous action with acceptance of a new publication.
    pub(crate) async fn with_known_eligibility<T>(
        &self,
        release: &VerifiedRelease,
        action: impl std::future::Future<Output = T>,
    ) -> Result<T, CatalogIssue> {
        self.initialize().await;
        let state = self.0.state.lock().await;
        self.known_eligibility(&state, release)?;
        let result = action.await;
        drop(state);
        Ok(result)
    }

    fn known_eligibility(
        &self,
        state: &State,
        release: &VerifiedRelease,
    ) -> Result<(), CatalogIssue> {
        let source = self.0.source.as_ref().map_err(|code| *code)?;
        if !release.matches_trust(source) {
            return Err(ErrorCode::CatalogSignatureInvalid.into());
        }
        if let Some(publication) = &state.publication {
            let revision = publication.catalog.revision;
            if revision == release.catalog_revision()
                && publication.body.as_bytes() != release.catalog_bytes()
            {
                return Err(ErrorCode::CatalogRevisionConflict.into());
            }
            if revision >= release.catalog_revision()
                && !publication.catalog.packs.iter().any(|entry| {
                    entry.id == release.pack_id()
                        && (entry.current_version != release.version()
                            || entry.manifest.sha256 == release.manifest_digest())
                })
            {
                return Err(ErrorCode::InstallTargetUnavailable.into());
            }
        }
        if state.view.publication_revision < Some(release.catalog_revision()) {
            return Err(ErrorCode::CatalogRevisionConflict.into());
        }
        Ok(())
    }

    /// Resolve effective optional choices against the pinned manifest.
    pub async fn release_choices(
        &self,
        release: &VerifiedRelease,
    ) -> Result<BTreeMap<String, bool>, CatalogIssue> {
        let path = self.0.config_dir.join("modpack-preferences.json");
        let preferences = tokio::task::spawn_blocking(move || Preferences::load(&path))
            .await
            .map_err(|_| ErrorCode::CatalogPreferencesUnavailable)??;
        let manifest = release.manifest();
        Ok(manifest
            .client_options()
            .map(|file| {
                let path = file.path.to_ascii_lowercase();
                let enabled = preferences
                    .get(release.pack_id(), &path)
                    .or(file.default_enabled)
                    .unwrap_or(false);
                (path, enabled)
            })
            .collect())
    }

    /// Persist the preference after the installed release has applied the choice.
    pub async fn commit_installed_choice(
        &self,
        release: &VerifiedRelease,
        item_path: &str,
        enabled: bool,
    ) -> Result<(), CatalogIssue> {
        if !release
            .manifest()
            .client_options()
            .any(|file| file.path.eq_ignore_ascii_case(item_path))
        {
            return Err(ErrorCode::CatalogOptionInvalid.into());
        }
        let pack_id = release.pack_id().to_owned();
        let item_path = item_path.to_ascii_lowercase();
        let service = self.clone();
        tokio::spawn(async move {
            let mut state = service.0.state.lock().await;
            let path = service.0.config_dir.join("modpack-preferences.json");
            tokio::task::spawn_blocking(move || {
                Preferences::load(&path)?.save_choice(&path, pack_id, item_path, enabled)
            })
            .await
            .map_err(|_| ErrorCode::CatalogPreferencesUnavailable)??;
            service.invalidate(&mut state);
            Ok(())
        })
        .await
        .map_err(|_| ErrorCode::CatalogPreferencesUnavailable)?
    }

    async fn release(&self, pack_id: &str, revision: u64) -> Result<Arc<Manifest>, CatalogIssue> {
        let (_, release, _) = self.release_snapshot(pack_id, revision, None).await?;
        Ok(release.manifest.clone())
    }

    async fn release_snapshot(
        &self,
        pack_id: &str,
        revision: u64,
        version: Option<&str>,
    ) -> Result<(Arc<Publication>, Arc<VerifiedManifest>, String), CatalogIssue> {
        self.initialize().await;
        let reference = {
            let state = self.0.state.lock().await;
            let (publication, entry) = pack_with_publication(&state, pack_id, revision)?;
            if version.is_some_and(|version| version != entry.current_version) {
                return Err(ErrorCode::CatalogPublicationChanged.into());
            }
            if let Some((_, release)) = state
                .releases
                .iter()
                .find(|(key, _)| *key == entry.manifest.sha256)
            {
                release.check_binding(entry)?;
                return Ok((
                    publication.clone(),
                    release.clone(),
                    entry.manifest.sha256.clone(),
                ));
            }
            self.progress(
                &state,
                CatalogOperation::PackOptions,
                Some(pack_id),
                CatalogStep::Fetching,
            );
            entry.manifest.clone()
        };
        let source = self.0.source.as_ref().map_err(|code| *code)?;
        let url = Url::parse(&reference.url).map_err(|_| ErrorCode::ManifestUnreachable)?;
        let bytes = source
            .download(&url, MANIFEST_LIMIT, ErrorCode::ManifestUnreachable)
            .await?;
        {
            let state = self.0.state.lock().await;
            pack(&state, pack_id, revision)?;
            self.progress(
                &state,
                CatalogOperation::PackOptions,
                Some(pack_id),
                CatalogStep::Verifying,
            );
        }
        let hash = reference.sha256.clone();
        let release = tokio::task::spawn_blocking(move || VerifiedManifest::verify(bytes, &hash))
            .await
            .map_err(|_| ErrorCode::ManifestInvalid)??;
        let release = Arc::new(release);
        let mut state = self.0.state.lock().await;
        let (publication, entry) = pack_with_publication(&state, pack_id, revision)?;
        release.check_binding(entry)?;
        let publication = publication.clone();
        if !state
            .releases
            .iter()
            .any(|(key, _)| *key == reference.sha256)
        {
            state
                .releases
                .push_back((reference.sha256.clone(), release.clone()));
            if state.releases.len() > 2 {
                state.releases.pop_front();
            }
        }
        Ok((publication, release, reference.sha256))
    }

    fn invalidate(&self, state: &mut State) {
        state.view.snapshot_revision += 1;
        let _ = self.0.events.send(CatalogEvent::Changed(CatalogChanged {
            snapshot_revision: state.view.snapshot_revision,
        }));
    }

    fn progress(
        &self,
        state: &State,
        operation: CatalogOperation,
        pack_id: Option<&str>,
        step: CatalogStep,
    ) {
        let _ = self.0.events.send(CatalogEvent::Progress(CatalogProgress {
            snapshot_revision: state.view.snapshot_revision,
            operation,
            pack_id: pack_id.map(str::to_owned),
            step,
        }));
    }
}

fn pack<'a>(state: &'a State, id: &str, revision: u64) -> Result<&'a PackEntry, CatalogIssue> {
    pack_with_publication(state, id, revision).map(|(_, entry)| entry)
}

fn pack_with_publication<'a>(
    state: &'a State,
    id: &str,
    revision: u64,
) -> Result<(&'a Arc<Publication>, &'a PackEntry), CatalogIssue> {
    if !valid_pack_id(id) {
        return Err(ErrorCode::CatalogPackUnknown.into());
    }
    let publication = state
        .publication
        .as_ref()
        .filter(|publication| publication.catalog.revision == revision)
        .ok_or(ErrorCode::CatalogPublicationChanged)?;
    publication
        .catalog
        .packs
        .iter()
        .find(|pack| pack.id == id)
        .map(|entry| (publication, entry))
        .ok_or_else(|| ErrorCode::CatalogPackUnknown.into())
}

fn cards(publication: &Publication, root: Option<&Path>) -> Vec<PackCard> {
    publication
        .catalog
        .packs
        .iter()
        .map(|pack| PackCard {
            id: pack.id.clone(),
            name: pack.name.clone(),
            description: pack.description.clone(),
            minecraft_version: pack.minecraft_version.clone(),
            loader: pack.loader.as_str().into(),
            current_version: pack.current_version.clone(),
            has_cover: pack.image.is_some(),
            local_state: root.map_or(LocalState::Unavailable, |root| {
                installed_state(Some(root), &pack.id, &pack.current_version)
            }),
        })
        .collect()
}

fn options_view(
    state: &State,
    revision: u64,
    release: &Manifest,
    preferences: &Preferences,
) -> PackOptionsView {
    PackOptionsView {
        snapshot_revision: state.view.snapshot_revision,
        publication_revision: revision,
        pack_id: release.pack_id.clone(),
        version: release.version.clone(),
        items: release
            .client_options()
            .map(|file| {
                let path = file.path.to_ascii_lowercase();
                PackOption {
                    item_id: digest(path.as_bytes()),
                    display_path: file.path.clone(),
                    enabled: preferences
                        .get(&release.pack_id, &path)
                        .or(file.default_enabled)
                        .unwrap_or(false),
                }
            })
            .collect(),
    }
}
