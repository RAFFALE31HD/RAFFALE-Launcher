//! Execution and replay of a verified, admitted modpack transaction.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Instant,
};

use crate::{
    catalog::Loader,
    error::ErrorCode,
    install::{
        coordination::PackMutationGuard,
        loaders::LoaderFamily,
        model::Digest,
        platform::{CompatibilityMode, Platform},
        resolve::InstallTarget,
        storage::Storage,
    },
};

use super::{ModpackService, Request, SupplementAccess, Work, supplement};
use crate::modpacks::{
    cache::{Cache, CachePins},
    diff::{self, Action, Plan, PriorState, Target},
    error::ModpackError,
    journal::{JournalIntent, JournalPhase, remove_journal, write_journal},
    model::{EntryKind, Inventory, InventoryStatus, ManagedEntry},
    overrides::{self, ArchiveMember},
    progress::ModpackPhase,
    recovery,
    release::VerifiedRelease,
    snapshot::{self, Destination, JarDisablePolicy, PayloadSource},
    store::write_inventory,
    transaction,
};

impl ModpackService {
    pub(super) async fn run(
        &self,
        mut guard: PackMutationGuard,
        storage: &Storage,
        work: &Work,
        mut request: Request,
        access: Option<SupplementAccess>,
    ) -> Result<(), ModpackError> {
        work.check()?;
        supplement::reconcile(
            storage,
            guard.pack().as_str(),
            request.inventory.as_ref(),
            None,
            None,
        )?;
        let result = self.execute(&mut guard, storage, work, &mut request).await;
        if result.is_ok()
            && let Some(access) = access
        {
            // Public commit is durable even if the independently authorized overlay fails.
            if access
                .apply(
                    &guard,
                    storage,
                    &self.0.catalog,
                    &request.release,
                    &work.cancellation,
                    None,
                )
                .await
                .is_err()
            {
                let inventory = guard.inventory().ok().flatten();
                let _ = supplement::reconcile(
                    storage,
                    guard.pack().as_str(),
                    inventory.as_ref(),
                    None,
                    None,
                );
            }
        }
        if let Err(error) = &result {
            let journal = &mut request.journal;
            if journal.phase == JournalPhase::Staging
                && (work.cancellation.is_cancelled()
                    || matches!(
                        error.code,
                        ErrorCode::ModpackUnmanagedConflict
                            | ErrorCode::ModpackConfirmationExpired
                            | ErrorCode::InstallTargetChanged
                    ))
            {
                let _ = remove_journal(storage, &journal.pack_id);
            } else {
                journal.last_error = Some(error.code);
                let _ = write_journal(storage, journal, recovery::validate_action);
            }
        }
        result
    }

    #[expect(
        clippy::too_many_lines,
        reason = "transaction phases are ordered around the durable commit boundary"
    )]
    async fn execute(
        &self,
        guard: &mut PackMutationGuard,
        storage: &Storage,
        work: &Work,
        request: &mut Request,
    ) -> Result<(), ModpackError> {
        let journal = &mut request.journal;
        let release = &request.release;
        let inventory = request.inventory.as_ref();
        let target = Target {
            pack_id: journal.pack_id.clone(),
            version: journal.target.version.clone(),
            publication_revision: journal.target.catalog_revision,
            manifest_digest: Digest::sha256(&journal.target.manifest_digest)?,
        };
        let generation = journal
            .baseline_generation
            .unwrap_or(0)
            .max(crate::modpacks::remove::generation_floor(
                storage,
                &journal.pack_id,
            )?)
            .checked_add(1)
            .ok_or(ErrorCode::InstallTargetChanged)?;
        let desired = snapshot::normalize_with_jar_policy(
            release.manifest(),
            &journal.choices,
            jar_disable_policy(release),
        )?;
        if desired.options() != &journal.choices {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        let baseline = recovery::baseline(inventory)?;
        if journal.phase != JournalPhase::Staging
            && inventory.is_some_and(|record| {
                record.status == InventoryStatus::Complete && record.generation == generation
            })
        {
            let record = inventory.ok_or(ErrorCode::InstallTargetChanged)?;
            if record.manifest_digest.as_deref() != Some(release.manifest_digest())
                || record.prepared_game_generation != journal.prepared_game_generation
                || record.optional_choices != journal.choices
                || record.release_evidence.as_deref() != Some(journal.target.evidence_id.as_str())
            {
                return Err(ErrorCode::InstallTargetChanged.into());
            }
            self.phase(work, ModpackPhase::Verifying);
            let observed = snapshot::observe(storage, &journal.pack_id, &baseline, &desired)?;
            let committed = diff::plan(target, Some(generation), &baseline, &desired, &observed)?;
            if committed
                .actions()
                .iter()
                .any(|action| !matches!(action, Action::Keep { .. }))
            {
                return Err(ErrorCode::InstallIntegrityFailed.into());
            }
            self.0
                .game
                .verify_admitted_game(
                    guard,
                    record
                        .prepared_game_generation
                        .as_deref()
                        .ok_or(ErrorCode::InstallTargetChanged)?,
                    &work.cancellation,
                )
                .await?;
            self.commit_preference(request).await?;
            return Ok(remove_journal(storage, guard.pack().as_str())?);
        }
        if journal.phase == JournalPhase::Committed {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        guard.check_baseline(journal.baseline_generation)?;
        self.eligibility(work, release, true).await?;
        let observed = snapshot::observe(storage, &journal.pack_id, &baseline, &desired)?;
        let replay = matches!(
            journal.phase,
            JournalPhase::PreparingGame | JournalPhase::Applying
        );
        let (plan, confirmation_paths) = recovery::replan(
            target.clone(),
            &baseline,
            &desired,
            &observed,
            journal,
            replay,
        )?;
        let cache = Cache::new(storage.root(), self.0.game.downloader().clone())?;
        if !replay {
            collect_on_pressure(storage, &cache, &plan, work).await?;
            journal.actions = plan.actions().to_vec();
            write_journal(storage, journal, recovery::validate_action)?;
        }

        self.phase(work, ModpackPhase::Acquiring);
        let _cache_lease = cache
            .hold(&work.cancellation)
            .await
            .map_err(|error| ModpackError::acquisition(&error))?;
        let blobs = self.acquire(work, release, &plan, &cache).await?;
        journal.staged_blobs = blobs
            .values()
            .map(|path| blob_name(path).map(str::to_owned))
            .collect::<Result<BTreeSet<_>, _>>()?
            .into_iter()
            .collect();
        self.eligibility(work, release, true).await?;
        if !confirmation_paths.is_empty() {
            self.approval(work, confirmation_paths.clone()).await?;
            self.eligibility(work, release, true).await?;
        }
        if !replay || !confirmation_paths.is_empty() {
            let current = snapshot::observe(storage, &journal.pack_id, &baseline, &desired)?;
            let renewed = recovery::replan(target, &baseline, &desired, &current, journal, replay);
            if !renewed.is_ok_and(|(next, paths)| next == plan && paths == confirmation_paths) {
                return Err(if confirmation_paths.is_empty() {
                    ErrorCode::InstallTargetChanged
                } else {
                    ErrorCode::ModpackConfirmationExpired
                }
                .into());
            }
        }
        let game = game_target(guard, release, journal.compatibility_mode).await?;
        self.eligibility(work, release, true).await?;
        let mut incomplete = inventory.cloned().unwrap_or_else(|| Inventory {
            pack_id: journal.pack_id.clone(),
            installed_version: None,
            status: InventoryStatus::Incomplete,
            generation: 0,
            manifest_digest: None,
            release_evidence: None,
            prepared_game_generation: None,
            compatibility_mode: journal.compatibility_mode,
            entries: Vec::new(),
            optional_choices: BTreeMap::new(),
        });
        incomplete.status = InventoryStatus::Incomplete;
        if journal.phase == JournalPhase::Staging {
            journal.phase = JournalPhase::PreparingGame;
        }
        journal.actions = plan.actions().to_vec();
        write_journal(storage, journal, recovery::validate_action)?;
        write_inventory(storage, &incomplete)?;
        self.0.catalog.invalidate_local_projection().await;

        self.phase(work, ModpackPhase::PreparingGame);
        if let Some(expected) = &journal.prepared_game_generation
            && self.0.game.ready_game_generation(guard)?.as_ref() != Some(expected)
        {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        let game_generation = if journal.intent == JournalIntent::SetOption {
            let pinned = incomplete
                .prepared_game_generation
                .as_deref()
                .ok_or(ErrorCode::InstallTargetChanged)?;
            self.0
                .game
                .verify_admitted_game(guard, pinned, &work.cancellation)
                .await?;
            pinned.to_owned()
        } else {
            self.0
                .game
                .prepare_admitted_game(guard, game, &work.cancellation)
                .await?
        };
        self.eligibility(work, release, true).await?;
        if let Some(expected) = &journal.prepared_game_generation
            && expected != &game_generation
        {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        journal.prepared_game_generation = Some(game_generation.clone());
        journal.phase = JournalPhase::Applying;
        write_journal(storage, journal, recovery::validate_action)?;
        self.phase(work, ModpackPhase::Applying);
        let mut writes = 0_u32;
        let mut refresh = false;
        for action in plan.actions() {
            self.eligibility(work, release, refresh).await?;
            refresh = false;
            apply(storage, &journal.pack_id, action, &plan, &blobs, replay)?;
            if !matches!(action, Action::Keep { .. }) {
                writes += 1;
                // Recheck immediately after the first live mutation, then periodically.
                refresh = writes == 1 || writes.is_multiple_of(32);
            }
        }
        self.phase(work, ModpackPhase::Verifying);
        let next_entries = make_entries(storage, &plan, inventory)?;
        self.eligibility(work, release, true).await?;
        if self.0.game.ready_game_generation(guard)?.as_deref() != Some(game_generation.as_str()) {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        write_inventory(
            storage,
            &Inventory {
                pack_id: journal.pack_id.clone(),
                installed_version: Some(journal.target.version.clone()),
                status: InventoryStatus::Complete,
                generation,
                manifest_digest: Some(journal.target.manifest_digest.clone()),
                release_evidence: Some(journal.target.evidence_id.clone()),
                prepared_game_generation: Some(game_generation),
                compatibility_mode: journal.compatibility_mode,
                entries: next_entries,
                optional_choices: plan.options().clone(),
            },
        )?;
        journal.phase = JournalPhase::Committed;
        journal.committed_generation = Some(generation);
        write_journal(storage, journal, recovery::validate_action)?;
        self.commit_preference(request).await?;
        Ok(remove_journal(storage, guard.pack().as_str())?)
    }

    async fn commit_preference(&self, request: &Request) -> Result<(), ModpackError> {
        if let Some(path) = &request.journal.preference_write {
            let enabled = request
                .journal
                .choices
                .get(path)
                .ok_or(ErrorCode::CatalogOptionInvalid)?;
            self.0
                .catalog
                .commit_installed_choice(&request.release, path, *enabled)
                .await?;
        }
        Ok(())
    }

    async fn eligibility(
        &self,
        work: &Work,
        release: &VerifiedRelease,
        refresh: bool,
    ) -> Result<(), ModpackError> {
        work.check()?;
        let result = if refresh {
            self.0.catalog.check_eligible(release).await
        } else {
            self.0.catalog.check_known_eligibility(release).await
        };
        if let Err(issue) = result
            && issue.code == ErrorCode::InstallTargetUnavailable
        {
            return Err(issue.into());
        }
        work.check()
    }

    async fn acquire_direct(
        &self,
        work: &Work,
        cache: &Cache,
        file: &diff::Acquisition,
        downloads: &[String],
        verified_bytes: u64,
    ) -> Result<PathBuf, ModpackError> {
        let mut sampled_at = Instant::now();
        let mut received = 0_u64;
        let mut measured = 0_u64;
        cache
            .acquire_observed(
                downloads,
                file.expected.size,
                file.expected.digests.clone(),
                &work.cancellation,
                |chunk| {
                    received = received.saturating_add(chunk);
                    let elapsed = sampled_at.elapsed().as_millis();
                    if elapsed >= 100 {
                        let rate = u128::from(received - measured) * 1_000 / elapsed;
                        self.transfer_progress(
                            work,
                            verified_bytes.saturating_add(received.min(file.expected.size)),
                            u64::try_from(rate).unwrap_or(u64::MAX),
                        );
                        measured = received;
                        sampled_at = Instant::now();
                    }
                },
            )
            .await
            .map_err(|error| ModpackError::acquisition(&error))
    }

    async fn acquire(
        &self,
        work: &Work,
        release: &VerifiedRelease,
        plan: &Plan,
        cache: &Cache,
    ) -> Result<BTreeMap<usize, PathBuf>, ModpackError> {
        let mut blobs = BTreeMap::new();
        let mut archives = BTreeMap::<usize, Vec<(usize, String)>>::new();
        let total_files = u32::try_from(plan.acquisitions().len())
            .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        let total_bytes = plan
            .acquisitions()
            .iter()
            .map(|file| file.expected.size)
            .fold(0_u64, u64::saturating_add);
        let mut completed = 0;
        let mut bytes = 0_u64;
        self.progress(work, completed, total_files, bytes, total_bytes);
        for (index, file) in plan.acquisitions().iter().enumerate() {
            match &file.source {
                PayloadSource::Direct { downloads } => {
                    self.eligibility(work, release, index.is_multiple_of(32))
                        .await?;
                    let blob = self
                        .acquire_direct(work, cache, file, downloads, bytes)
                        .await?;
                    blobs.insert(index, blob);
                    completed += 1;
                    bytes = bytes.saturating_add(file.expected.size);
                    self.progress(work, completed, total_files, bytes, total_bytes);
                }
                PayloadSource::Archive {
                    index: archive,
                    member,
                } => {
                    archives
                        .entry(*archive)
                        .or_default()
                        .push((index, member.clone()));
                }
            }
        }
        for (index, selected) in archives {
            self.eligibility(work, release, true).await?;
            let archive = plan
                .archives()
                .get(&index)
                .ok_or(ErrorCode::InstallMetadataInvalid)?;
            let members: Vec<_> = archive
                .members
                .iter()
                .map(|(destination, member)| ArchiveMember {
                    destination,
                    size: member.size,
                    hashes: &member.digests,
                })
                .collect();
            let paths = overrides::acquire_batch(
                cache,
                &archive.downloads,
                archive.expected.size,
                archive.expected.digests.clone(),
                &members,
                &selected.iter().map(|(_, member)| member.clone()).collect(),
                &work.cancellation,
            )
            .await
            .map_err(|error| ModpackError::acquisition(&error))?;
            for (index, member) in selected {
                blobs.insert(
                    index,
                    paths
                        .get(&member)
                        .ok_or(ErrorCode::InstallIntegrityFailed)?
                        .clone(),
                );
                completed += 1;
                bytes = bytes.saturating_add(plan.acquisitions()[index].expected.size);
                self.progress(work, completed, total_files, bytes, total_bytes);
            }
        }
        Ok(blobs)
    }
}

async fn collect_on_pressure(
    storage: &Storage,
    cache: &Cache,
    plan: &Plan,
    work: &Work,
) -> Result<(), ModpackError> {
    let available = fs4::available_space(storage.root())?;
    let payload_bytes: u64 = plan
        .acquisitions()
        .iter()
        .map(|file| file.expected.size)
        .fold(0_u64, u64::saturating_add);
    let archive_bytes: u64 = plan
        .archives()
        .values()
        .map(|archive| archive.expected.size)
        .fold(0_u64, u64::saturating_add);
    if payload_bytes.saturating_add(archive_bytes) <= available {
        return Ok(());
    }

    let mut pins = CachePins::default();
    let mut missing = 0_u64;
    let mut archives = BTreeSet::new();
    for file in plan.acquisitions() {
        if let Some(path) = cache
            .find(
                file.expected.size,
                &file.expected.digests,
                &work.cancellation,
            )
            .await?
        {
            pins.objects.insert(blob_name(&path)?.to_owned());
            continue;
        }
        match &file.source {
            PayloadSource::Direct { downloads } => {
                cache.pin_transfers(
                    downloads,
                    file.expected.size,
                    &file.expected.digests,
                    &mut pins,
                )?;
                missing = missing.saturating_add(file.expected.size);
            }
            PayloadSource::Archive { index, .. } => {
                archives.insert(*index);
            }
        }
    }
    for index in archives {
        let archive = &plan.archives()[&index];
        cache.pin_transfers(
            &archive.downloads,
            archive.expected.size,
            &archive.expected.digests,
            &mut pins,
        )?;
        if let Some(path) = cache
            .find(
                archive.expected.size,
                &archive.expected.digests,
                &work.cancellation,
            )
            .await?
        {
            pins.objects.insert(blob_name(&path)?.to_owned());
        } else {
            missing = missing.saturating_add(archive.expected.size);
        }
        for member in archive.members.values() {
            missing = missing.saturating_add(member.size);
        }
    }

    cache
        .collect_with(missing.saturating_sub(available), || {
            // A pending journal can own partial transfers that have not produced a blob yet.
            // Avoid collecting when any such ownership cannot be ruled out.
            let entries = super::directory_ids(storage, "modpack-work/instances")
                .map_err(std::io::Error::other)?;
            for pack in entries {
                let path = storage.path(&crate::install::archive::RelativePath::new(&format!(
                    "modpack-work/instances/{pack}/journal.json"
                ))?)?;
                if path.try_exists()? {
                    return Ok(None);
                }
            }
            Ok(Some(pins))
        })
        .map_err(|error| ModpackError::acquisition(&error))?;
    Ok(())
}

pub(super) fn jar_disable_policy(release: &VerifiedRelease) -> JarDisablePolicy {
    let loader = &release.manifest().loader;
    // The qualified source profile in R4 ignores adjacent .jar.disabled files.
    if loader.id == Loader::Fabric && loader.version == "0.20.1" {
        JarDisablePolicy::Adjacent
    } else {
        JarDisablePolicy::Inactive
    }
}

pub(super) async fn game_target(
    guard: &PackMutationGuard,
    release: &VerifiedRelease,
    compatibility_mode: CompatibilityMode,
) -> Result<InstallTarget, ModpackError> {
    let manifest = release.manifest();
    let platform = Platform::detect()
        .await
        .map_err(|_| ErrorCode::InstallPlatformUnsupported)?;
    let emulation_available = platform.x64_emulation_available();
    let platform = platform
        .with_compatibility(compatibility_mode, emulation_available)
        .map_err(|_| ErrorCode::InstallPlatformUnsupported)?;
    let loader = match manifest.loader.id {
        Loader::Fabric => LoaderFamily::Fabric,
        Loader::Forge => LoaderFamily::Forge,
        Loader::Neoforge => LoaderFamily::NeoForge,
        Loader::Quilt => LoaderFamily::Quilt,
    };
    Ok(InstallTarget {
        instance: guard.pack().clone(),
        minecraft: manifest.minecraft_version.clone(),
        loader: Some((loader, manifest.loader.version.clone())),
        pack_version: Some(manifest.version.clone()),
        java_major: manifest
            .java_major
            .map(u32::try_from)
            .transpose()
            .map_err(|_| ErrorCode::InstallMetadataInvalid)?,
        platform,
    })
}

fn apply(
    storage: &Storage,
    pack_id: &str,
    action: &Action,
    plan: &Plan,
    blobs: &BTreeMap<usize, PathBuf>,
    replay: bool,
) -> Result<(), ModpackError> {
    match action {
        Action::Keep { destination, prior } => {
            if snapshot::observe_state(storage, pack_id, destination)? != *prior {
                return Err(ErrorCode::ModpackUnmanagedConflict.into());
            }
        }
        Action::Remove { destination, prior } => {
            check_prior(storage, pack_id, destination, prior, replay)?;
            transaction::prune(
                storage,
                &destination.relative_path(pack_id)?,
                recovery::prior_digest(prior)?,
            )?;
        }
        Action::Relocate { from, to, prior } => {
            let current = snapshot::observe_state(storage, pack_id, from)?;
            let target = snapshot::observe_state(storage, pack_id, to)?;
            let hash = recovery::prior_digest(prior)?;
            if target == PriorState::Absent {
                if current != *prior {
                    return Err(ErrorCode::ModpackUnmanagedConflict.into());
                }
                let PriorState::File(identity) = prior else {
                    return Err(ErrorCode::InstallMetadataInvalid.into());
                };
                let source = storage.path(&from.relative_path(pack_id)?)?;
                transaction::place(
                    storage,
                    &to.relative_path(pack_id)?,
                    &source,
                    None,
                    hash,
                    identity.size,
                )?;
            } else if !replay
                || target != *prior
                || (current != PriorState::Absent && current != *prior)
            {
                return Err(ErrorCode::ModpackUnmanagedConflict.into());
            }
            transaction::prune(storage, &from.relative_path(pack_id)?, hash)?;
        }
        Action::Place {
            destination,
            acquisition,
        }
        | Action::Replace {
            destination,
            acquisition,
            ..
        } => {
            let file = plan
                .acquisitions()
                .get(*acquisition)
                .ok_or(ErrorCode::InstallMetadataInvalid)?;
            let source = blobs
                .get(acquisition)
                .ok_or(ErrorCode::InstallIntegrityFailed)?;
            let observed = snapshot::observe_state(storage, pack_id, destination)?;
            if replay
                && matches!(&observed, PriorState::File(actual) if actual.matches(&file.expected))
            {
                return Ok(());
            }
            let prior = if let Action::Replace { prior, .. } = action {
                prior
            } else {
                &PriorState::Absent
            };
            if &observed != prior {
                return Err(ErrorCode::ModpackUnmanagedConflict.into());
            }
            let expected = match prior {
                PriorState::Absent => None,
                PriorState::File(_) => Some(recovery::prior_digest(prior)?),
            };
            transaction::place(
                storage,
                &destination.relative_path(pack_id)?,
                source,
                expected,
                blob_name(source)?,
                file.expected.size,
            )?;
        }
    }
    Ok(())
}

fn check_prior(
    storage: &Storage,
    pack_id: &str,
    destination: &Destination,
    prior: &PriorState,
    replay: bool,
) -> Result<(), ModpackError> {
    let current = snapshot::observe_state(storage, pack_id, destination)?;
    if &current == prior || (replay && current == PriorState::Absent) {
        Ok(())
    } else {
        Err(ErrorCode::ModpackUnmanagedConflict.into())
    }
}

fn blob_name(path: &Path) -> Result<&str, ModpackError> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ErrorCode::InstallIntegrityFailed.into())
}

fn make_entries(
    storage: &Storage,
    plan: &Plan,
    previous: Option<&Inventory>,
) -> Result<Vec<ManagedEntry>, ModpackError> {
    let prior: BTreeMap<_, _> = previous
        .into_iter()
        .flat_map(|inventory| &inventory.entries)
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let retained: BTreeMap<_, _> = plan
        .actions()
        .iter()
        .filter_map(|action| match action {
            Action::Keep {
                destination,
                prior: PriorState::File(prior),
            }
            | Action::Relocate {
                to: destination,
                prior: PriorState::File(prior),
                ..
            } => Some((destination, prior)),
            _ => None,
        })
        .collect();
    plan.next_entries()
        .iter()
        .map(|entry| {
            let path = entry.destination.logical_path();
            let state =
                snapshot::observe_state(storage, &plan.target().pack_id, &entry.destination)?;
            let PriorState::File(actual) = state else {
                return Err(ErrorCode::InstallIntegrityFailed.into());
            };
            let (blob, hash) = if actual.matches(&entry.last_installed) {
                let blob = recovery::sha512(&actual).ok_or(ErrorCode::InstallIntegrityFailed)?;
                (
                    blob.to_owned(),
                    recovery::sha512(&entry.last_installed)
                        .unwrap_or(blob)
                        .to_owned(),
                )
            } else {
                let installed = prior
                    .get(path)
                    .filter(|_| {
                        path.starts_with("config/")
                            && retained
                                .get(&entry.destination)
                                .is_some_and(|prior| actual.matches(prior))
                    })
                    .ok_or(ErrorCode::InstallIntegrityFailed)?;
                (installed.blob.clone(), installed.hash.clone())
            };
            let kind = match path.split('/').next() {
                Some("mods") => EntryKind::Mod,
                Some("config") => EntryKind::Config,
                Some("resourcepacks") => EntryKind::ResourcePack,
                Some("shaderpacks") => EntryKind::ShaderPack,
                _ => EntryKind::Other,
            };
            Ok(ManagedEntry {
                path: path.to_owned(),
                hash,
                size: entry.last_installed.size,
                blob,
                kind,
                placement: entry.destination.placement(),
                optional: plan.options().contains_key(path),
            })
        })
        .collect()
}
