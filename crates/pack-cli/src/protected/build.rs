use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use access_contract::portable_path::{canonical_destination, insert_destination};
use access_contract::{
    CardDescriptor, GameRelease, IndexedVariant, PrivateIndex, PrivateRelease, ProtectedManifest,
    ReleaseBinding, SignedCard, SignedVariant, TargetKind, decode_files, digest, valid_pack_id,
    valid_version,
};
use launcher_core::catalog::{
    CatalogSource, PackEntry, normalize_cover, validate_manifest_binding,
};

use super::{
    BuildProtectedRequest, ProtectedCandidate, RECEIPT, Receipt, RestrictedFileInput,
    RestrictedReleaseInput, SIGNED_ENVELOPE_LIMIT, SupplementReleaseInput, card_key, entitled_sets,
    index_key, invalid, json, object_key, private_error, release_selector, valid_profile,
    variant_key,
};
use crate::{
    bundle::{COVER_LIMIT, MANIFEST_LIMIT, SignedPair, catalog_url, public_path, sha256},
    error::Result,
    resolve::inspect,
    workspace::{Workspace, open_input, read_input, staging_parent},
};

/// Compile a local private candidate using the current signed public catalog and explicit
/// signed private predecessor (or bootstrap). Signing is followed by offline verification.
pub fn build_protected(
    request: BuildProtectedRequest<'_>,
    sign: impl Fn(&[u8]) -> Result<String>,
) -> Result<ProtectedCandidate> {
    build_protected_with_supplements(request, Vec::new(), sign)
}

/// Compile restricted releases and exact-release supplements into the same private publication.
pub fn build_protected_with_supplements(
    request: BuildProtectedRequest<'_>,
    supplements: Vec<SupplementReleaseInput>,
    sign: impl Fn(&[u8]) -> Result<String>,
) -> Result<ProtectedCandidate> {
    if !valid_profile(request.target_profile) {
        return Err(invalid());
    }
    let public_root = Workspace::open(request.public_bundle)?;
    let key = request.trusted_key.trim();
    let source = CatalogSource::new(request.public_catalog_url, key).map_err(|_| invalid())?;
    let public = SignedPair::open_baseline(public_root.root(), &source)?;
    let public_packs = public
        .catalog
        .packs
        .iter()
        .map(|pack| (pack.id.as_str(), pack))
        .collect::<BTreeMap<_, _>>();
    let baseline = request
        .baseline
        .map(|path| ProtectedCandidate::open(path, key))
        .transpose()?;
    let mut index = PrivateIndex {
        schema_version: 1,
        revision: 1,
        predecessor_digest: None,
        releases: Vec::new(),
    };
    if let Some(baseline) = &baseline {
        if baseline.target_profile() != request.target_profile {
            return Err(private_error(
                "The private baseline belongs to a different target profile.",
            ));
        }
        index.predecessor_digest = Some(baseline.index_digest().to_owned());
        index.revision = baseline.index.revision.checked_add(1).ok_or_else(invalid)?;
    }

    let advertised = check_new_releases(&request.releases, &public_packs, baseline.as_ref())?;
    let advertised_supplements = check_new_supplements(
        &supplements,
        &public_root,
        request.public_catalog_url,
        &public_packs,
        baseline.as_ref(),
    )?;

    let parent = request
        .output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = staging_parent(parent)?;
    if parent.starts_with(public_root.root())
        || baseline
            .as_ref()
            .is_some_and(|old| parent.starts_with(old.workspace.root()))
    {
        return Err(private_error(
            "Choose a private staging directory separate from both input bundles.",
        ));
    }
    let new_output = || private_error("Choose a new private bundle output directory.");
    if fs::symlink_metadata(request.output).is_ok() {
        return Err(new_output());
    }

    let staging_error = |_| private_error("Could not stage private publication files.");
    let temporary = tempfile::tempdir_in(parent).map_err(staging_error)?;
    let workspace = Workspace::open(temporary.path())?;
    index.releases = copy_retained(
        &workspace,
        baseline,
        &request.retain,
        &public_packs,
        &advertised,
        &advertised_supplements,
        key,
    )?;
    let inputs = request
        .releases
        .into_iter()
        .map(ReleaseInput::from)
        .chain(supplements.into_iter().map(ReleaseInput::from));
    for input in inputs {
        index
            .releases
            .push(compile_release(&workspace, input, index.revision, &sign)?);
    }

    write_index(
        &workspace,
        index,
        request.target_profile,
        &public.raw,
        &sign,
    )?;
    // Ship only a complete, verified bundle. A failed build leaves no output bundle.
    let candidate = ProtectedCandidate::open(workspace.root(), key)?;
    if fs::symlink_metadata(request.output).is_ok() {
        return Err(new_output());
    }
    fs::rename(temporary.path(), request.output).map_err(staging_error)?;
    Ok(ProtectedCandidate {
        workspace: Workspace::open(request.output)?,
        ..candidate
    })
}

fn check_new_releases<'a>(
    releases: &'a [RestrictedReleaseInput],
    public_packs: &BTreeMap<&str, &PackEntry>,
    baseline: Option<&ProtectedCandidate>,
) -> Result<BTreeSet<&'a str>> {
    let mut advertised = BTreeSet::new();
    for release in releases {
        if !valid_pack_id(&release.pack_id)
            || !valid_version(&release.version)
            || !advertised.insert(release.pack_id.as_str())
        {
            return Err(invalid());
        }
        check_collision(public_packs, &release.pack_id)?;
        check_immutable(
            baseline,
            (
                &release.pack_id,
                &release.version,
                TargetKind::Restricted,
                None,
            ),
        )?;
    }

    Ok(advertised)
}

fn check_new_supplements<'a>(
    supplements: &'a [SupplementReleaseInput],
    public_root: &Workspace,
    public_catalog_url: &str,
    public_packs: &BTreeMap<&str, &PackEntry>,
    baseline: Option<&ProtectedCandidate>,
) -> Result<BTreeSet<&'a str>> {
    let origin = catalog_url(public_catalog_url)?;
    let mut advertised_supplements = BTreeSet::new();
    for supplement in supplements {
        let pack = public_packs.get(supplement.pack_id.as_str()).copied();
        verify_supplement_base(public_root, &origin, pack, supplement)?;
        if !advertised_supplements.insert(supplement.pack_id.as_str()) {
            return Err(invalid());
        }
        check_immutable(
            baseline,
            (
                &supplement.pack_id,
                &supplement.version,
                TargetKind::Supplement,
                Some(&supplement.public_manifest_digest),
            ),
        )?;
    }

    Ok(advertised_supplements)
}

fn copy_retained(
    workspace: &Workspace,
    baseline: Option<ProtectedCandidate>,
    retain: &BTreeSet<(String, String)>,
    public_packs: &BTreeMap<&str, &PackEntry>,
    advertised: &BTreeSet<&str>,
    advertised_supplements: &BTreeSet<&str>,
    key: &str,
) -> Result<Vec<PrivateRelease>> {
    let mut releases = Vec::new();
    let mut missing = retain.clone();
    if let Some(mut baseline) = baseline {
        for mut prior in std::mem::take(&mut baseline.index.releases) {
            let selector = (prior.pack_id.clone(), prior.version.clone());
            if retain.contains(&selector) {
                missing.remove(&selector);
                let pack_id = prior.pack_id.as_str();
                match prior.kind {
                    TargetKind::Restricted => {
                        check_collision(public_packs, pack_id)?;
                        prior.advertised &= !advertised.contains(pack_id);
                    }
                    TargetKind::Supplement => {
                        prior.advertised &= !advertised_supplements.contains(pack_id)
                            && public_packs.get(pack_id).is_some_and(|pack| {
                                prior.version == pack.current_version
                                    && prior.public_manifest_digest.as_deref()
                                        == Some(pack.manifest.sha256.as_str())
                            });
                    }
                }
                copy_prior(&baseline.workspace, workspace, &prior, key)?;
                releases.push(prior);
            }
        }
    }
    if !missing.is_empty() {
        return Err(private_error(
            "A retained binding is absent from the verified private baseline.",
        ));
    }

    Ok(releases)
}

fn check_immutable(
    baseline: Option<&ProtectedCandidate>,
    selector: (&str, &str, TargetKind, Option<&str>),
) -> Result<()> {
    if baseline.is_some_and(|old| {
        old.index
            .releases
            .iter()
            .any(|prior| release_selector(prior) == selector)
    }) {
        return Err(private_error(
            "A proposed release reuses an immutable private selector.",
        ));
    }
    Ok(())
}

fn verify_supplement_base(
    workspace: &Workspace,
    origin: &url::Url,
    pack: Option<&PackEntry>,
    supplement: &SupplementReleaseInput,
) -> Result<()> {
    let unverified =
        || private_error("The supplement requires its exact verified public manifest.");
    let pack = pack
        .filter(|pack| {
            pack.current_version == supplement.version
                && pack.manifest.sha256 == supplement.public_manifest_digest
        })
        .ok_or_else(unverified)?;
    let path = public_path(origin, &pack.manifest.url).ok_or_else(unverified)?;
    let raw = workspace
        .read(&path, MANIFEST_LIMIT)
        .map_err(|_| unverified())?;
    let manifest = validate_manifest_binding(&raw, pack).map_err(|_| unverified())?;

    let public_files = manifest
        .files
        .iter()
        .chain(manifest.overrides.iter().flat_map(|overrides| {
            overrides.files.iter().chain(
                overrides
                    .archives
                    .iter()
                    .flat_map(|archive| &archive.entries),
            )
        }));
    let mut paths = public_files
        .map(|file| canonical_destination(&file.path).ok_or_else(invalid))
        .collect::<Result<BTreeSet<_>>>()?;
    for entry in &supplement.files {
        let path = canonical_destination(&entry.file.destination).ok_or_else(invalid)?;
        if !insert_destination(&mut paths, path) {
            return Err(private_error(
                "A supplement destination conflicts with another managed file.",
            ));
        }
    }
    Ok(())
}

fn write_index(
    workspace: &Workspace,
    mut index: PrivateIndex,
    target_profile: &str,
    public_catalog: &[u8],
    sign: &impl Fn(&[u8]) -> Result<String>,
) -> Result<()> {
    index
        .releases
        .sort_by(|left, right| release_selector(left).cmp(&release_selector(right)));
    index.validate().map_err(|_| invalid())?;
    let raw = json(&index)?;
    let index_digest = digest(raw.as_bytes());
    let index_path = index_key(&index_digest);
    workspace.write(&index_path, raw.as_bytes())?;
    workspace.write(
        &format!("{index_path}.minisig"),
        sign(raw.as_bytes())?.as_bytes(),
    )?;
    workspace.write(
        RECEIPT,
        json(&Receipt {
            target_profile: target_profile.to_owned(),
            public_catalog_digest: sha256(public_catalog),
            revision: index.revision,
            index_digest,
        })?
        .as_bytes(),
    )?;
    Ok(())
}

fn check_collision(public_packs: &BTreeMap<&str, &PackEntry>, pack_id: &str) -> Result<()> {
    if public_packs.contains_key(pack_id) {
        return Err(private_error(
            "A restricted pack ID conflicts with the signed public catalog.",
        ));
    }
    Ok(())
}

struct ReleaseInput {
    pack_id: String,
    version: String,
    groups: BTreeSet<String>,
    files: Vec<RestrictedFileInput>,
    target: ReleaseTarget,
}

impl From<RestrictedReleaseInput> for ReleaseInput {
    fn from(release: RestrictedReleaseInput) -> Self {
        Self {
            pack_id: release.pack_id,
            version: release.version,
            groups: release.groups,
            files: release.files,
            target: ReleaseTarget::Restricted {
                game: release.game,
                name: release.name,
                description: release.description,
                cover: release.cover,
            },
        }
    }
}

impl From<SupplementReleaseInput> for ReleaseInput {
    fn from(supplement: SupplementReleaseInput) -> Self {
        Self {
            pack_id: supplement.pack_id,
            version: supplement.version,
            groups: BTreeSet::new(),
            files: supplement.files,
            target: ReleaseTarget::Supplement(supplement.public_manifest_digest),
        }
    }
}

enum ReleaseTarget {
    Restricted {
        game: GameRelease,
        name: String,
        description: String,
        cover: Option<PathBuf>,
    },
    Supplement(String),
}

fn compile_release(
    workspace: &Workspace,
    release: ReleaseInput,
    revision: u64,
    sign: &impl Fn(&[u8]) -> Result<String>,
) -> Result<PrivateRelease> {
    let (kind, game, public_manifest_digest) = match &release.target {
        ReleaseTarget::Restricted { game, .. } => {
            (TargetKind::Restricted, Some(game.clone()), None)
        }
        ReleaseTarget::Supplement(hash) => (TargetKind::Supplement, None, Some(hash.clone())),
    };
    let inventory = release
        .files
        .iter()
        .map(|entry| &entry.file)
        .collect::<Vec<_>>();
    // Every file has a granting group and is jointly reachable in the all-groups variant.
    decode_files(json(&inventory)?.as_bytes()).map_err(|_| invalid())?;
    let groups = release
        .files
        .iter()
        .map(|entry| (entry.file.id.clone(), entry.groups.clone()))
        .collect();
    let sets = entitled_sets(kind, &release.groups, &groups)?;
    let cover = match &release.target {
        ReleaseTarget::Restricted {
            cover: Some(path), ..
        } => {
            let raw = read_input(path, COVER_LIMIT)?;
            let sanitized = normalize_cover(&raw).ok_or_else(invalid)?;
            let hash = digest(&sanitized);
            workspace.write(&object_key(&hash), &sanitized)?;
            Some(hash)
        }
        _ => None,
    };

    let mut files = BTreeMap::new();
    for entry in release.files {
        stage_object(
            workspace,
            &entry.source,
            entry.file.size,
            &entry.file.sha512,
        )?;
        files.insert(entry.file.id.clone(), entry.file);
    }

    let mut variants = Vec::new();
    for file_ids in sets {
        let manifest = json(&ProtectedManifest {
            schema_version: 1,
            pack_id: release.pack_id.clone(),
            version: release.version.clone(),
            kind,
            public_manifest_digest: public_manifest_digest.clone(),
            game: game.clone(),
            files: file_ids.iter().map(|id| files[id].clone()).collect(),
        })?;
        let binding = ReleaseBinding {
            kind,
            pack_id: release.pack_id.clone(),
            version: release.version.clone(),
            signed_manifest_digest: digest(manifest.as_bytes()),
            origin_publication_revision: revision,
            public_manifest_digest: public_manifest_digest.clone(),
        };
        let key = binding.binding_digest().map_err(|_| invalid())?;
        let signed = SignedVariant {
            signature: sign(manifest.as_bytes())?,
            binding: binding.clone(),
            manifest,
        };
        workspace.write(&variant_key(&key), json(&signed)?.as_bytes())?;
        if let ReleaseTarget::Restricted {
            game,
            name,
            description,
            ..
        } = &release.target
        {
            let descriptor = json(&CardDescriptor {
                schema_version: 1,
                binding: binding.clone(),
                name: name.clone(),
                description: description.clone(),
                game: game.clone(),
                cover_digest: cover.clone(),
            })?;
            let card = SignedCard {
                signature: sign(descriptor.as_bytes())?,
                descriptor,
            };
            workspace.write(&card_key(&key), json(&card)?.as_bytes())?;
        }
        variants.push(IndexedVariant { binding, file_ids });
    }
    Ok(PrivateRelease {
        kind,
        pack_id: release.pack_id,
        version: release.version,
        public_manifest_digest,
        advertised: true,
        groups: release.groups,
        files: groups,
        variants,
    })
}

fn copy_prior(
    from: &Workspace,
    to: &Workspace,
    prior: &PrivateRelease,
    trusted_key: &str,
) -> Result<()> {
    let mut copied = BTreeSet::new();
    for variant in &prior.variants {
        let hash = variant.binding.binding_digest().map_err(|_| invalid())?;
        let key = variant_key(&hash);
        let raw = from.read(&key, SIGNED_ENVELOPE_LIMIT)?;
        let signed: SignedVariant = serde_json::from_slice(&raw).map_err(|_| invalid())?;
        let manifest = signed.verify(trusted_key).map_err(|_| invalid())?;
        to.write(&key, &raw)?;
        for file in manifest.files {
            if copied.insert(file.sha512.clone()) {
                stage_object(
                    to,
                    &from.path(&object_key(&file.sha512))?,
                    file.size,
                    &file.sha512,
                )?;
            }
        }
        if prior.kind == TargetKind::Restricted && prior.advertised {
            let key = card_key(&hash);
            let raw = from.read(&key, SIGNED_ENVELOPE_LIMIT)?;
            let card: SignedCard = serde_json::from_slice(&raw).map_err(|_| invalid())?;
            if let Some(cover) = card
                .verify(trusted_key)
                .map_err(|_| invalid())?
                .cover_digest
                && copied.insert(cover.clone())
            {
                let key = object_key(&cover);
                to.write(&key, &from.read(&key, COVER_LIMIT)?)?;
            }
            to.write(&key, &raw)?;
        }
    }
    Ok(())
}

fn stage_object(workspace: &Workspace, source: &Path, size: u64, hash: &str) -> Result<()> {
    let unexpected =
        || private_error("Private object does not match its immutable size and digest.");
    let destination = workspace.prepare_path(&object_key(hash))?;
    let parent = destination.parent().ok_or_else(invalid)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|_| unexpected())?;
    let (observed_size, observed_hash) =
        inspect(open_input(source)?, temporary.as_file_mut(), size).map_err(|_| unexpected())?;
    if observed_size != size || observed_hash != hash {
        return Err(unexpected());
    }
    temporary.as_file().sync_all().map_err(|_| unexpected())?;
    if let Err(error) = temporary.persist_noclobber(&destination) {
        if error.error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(unexpected());
        }
        crate::verify::verify_private_object(workspace, &object_key(hash), size, hash)?;
    }
    Ok(())
}
