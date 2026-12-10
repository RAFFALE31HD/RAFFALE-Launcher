//! Private publication bundles. The public publisher has no dependency on their inventory.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
};

use access_contract::{
    GameRelease, PrivateIndex, PrivateRelease, ProtectedFile, SignedCard, SignedVariant,
    TargetKind, digest,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    bundle::{COVER_LIMIT, MANIFEST_LIMIT, SIGNATURE_LIMIT, sha256},
    error::{Error, Result},
    verify::verify_private_object,
    workspace::Workspace,
};

mod build;
pub use build::{build_protected, build_protected_with_supplements};

pub(crate) const RECEIPT: &str = "control/candidate.json";
// JSON string escaping can expand every byte of a signed document to a six-byte escape.
const SIGNED_ENVELOPE_LIMIT: usize = 6 * (MANIFEST_LIMIT + SIGNATURE_LIMIT) + MANIFEST_LIMIT;

#[allow(
    missing_debug_implementations,
    reason = "contains private publication inputs"
)]
pub struct BuildProtectedRequest<'a> {
    pub output: &'a Path,
    pub target_profile: &'a str,
    pub public_bundle: &'a Path,
    pub public_catalog_url: &'a str,
    pub trusted_key: &'a str,
    pub baseline: Option<&'a Path>,
    /// Prior selectors to keep eligible. A newer release supersedes discovery for the same pack.
    pub retain: BTreeSet<(String, String)>,
    pub releases: Vec<RestrictedReleaseInput>,
}

#[allow(
    missing_debug_implementations,
    reason = "contains private publication inputs"
)]
pub struct RestrictedReleaseInput {
    pub pack_id: String,
    pub version: String,
    pub game: GameRelease,
    pub name: String,
    pub description: String,
    pub cover: Option<PathBuf>,
    pub groups: BTreeSet<String>,
    pub files: Vec<RestrictedFileInput>,
}

#[allow(
    missing_debug_implementations,
    reason = "contains private publication inputs"
)]
pub struct SupplementReleaseInput {
    pub pack_id: String,
    pub version: String,
    pub public_manifest_digest: String,
    pub files: Vec<RestrictedFileInput>,
}

#[allow(
    missing_debug_implementations,
    reason = "contains private publication inputs"
)]
pub struct RestrictedFileInput {
    pub file: ProtectedFile,
    pub groups: BTreeSet<String>,
    pub source: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Receipt {
    pub target_profile: String,
    pub public_catalog_digest: String,
    pub revision: u64,
    pub index_digest: String,
}

pub struct ProtectedCandidate {
    pub(crate) workspace: Workspace,
    receipt: Receipt,
    pub(crate) index: PrivateIndex,
    inventory: BTreeSet<String>,
}

impl fmt::Debug for ProtectedCandidate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProtectedCandidate")
            .finish_non_exhaustive()
    }
}

impl ProtectedCandidate {
    /// Verify the exact signed index, policy coverage, variant bindings and all inventory objects.
    pub fn open(path: &Path, trusted_key: &str) -> Result<Self> {
        let workspace = Workspace::open(path)?;
        let receipt: Receipt = read_json(&workspace, RECEIPT, MANIFEST_LIMIT)?;
        if !valid_profile(&receipt.target_profile)
            || !valid_hex(&receipt.index_digest, 128)
            || !valid_hex(&receipt.public_catalog_digest, 64)
        {
            return Err(invalid());
        }
        let index_path = index_key(&receipt.index_digest);
        let signature_path = format!("{index_path}.minisig");
        let raw = workspace.read(&index_path, MANIFEST_LIMIT)?;
        let signature = workspace.read(&signature_path, SIGNATURE_LIMIT)?;
        let signature = std::str::from_utf8(&signature).map_err(|_| invalid())?;
        let index = PrivateIndex::verify(
            &raw,
            signature,
            trusted_key,
            receipt.revision,
            &receipt.index_digest,
        )
        .map_err(|_| invalid())?;
        let mut inventory = BTreeSet::from([index_path, signature_path]);
        let mut objects = BTreeMap::new();
        for release in &index.releases {
            let files = verify_release(&workspace, release, trusted_key, &mut inventory)?;
            for file in files.into_values() {
                if objects
                    .insert(file.sha512, file.size)
                    .is_some_and(|size| size != file.size)
                {
                    return Err(private_error("Conflicting immutable private object."));
                }
            }
        }
        for (hash, size) in objects {
            let key = object_key(&hash);
            verify_private_object(&workspace, &key, size, &hash)?;
            inventory.insert(key);
        }
        Ok(Self {
            workspace,
            receipt,
            index,
            inventory,
        })
    }

    pub fn index(&self) -> &PrivateIndex {
        &self.index
    }

    pub fn index_digest(&self) -> &str {
        &self.receipt.index_digest
    }

    pub fn target_profile(&self) -> &str {
        &self.receipt.target_profile
    }

    pub fn matches_public_catalog(&self, bytes: &[u8]) -> bool {
        sha256(bytes) == self.receipt.public_catalog_digest
    }

    pub fn inventory_keys(&self) -> &BTreeSet<String> {
        &self.inventory
    }
    /// Resolve a declared private artifact without admitting workspace control files.
    pub fn artifact_path(&self, key: &str) -> Result<PathBuf> {
        if !self.inventory.contains(key) {
            return Err(invalid());
        }
        self.workspace
            .declared_paths([key])
            .next()
            .ok_or_else(invalid)?
    }

    /// Recheck the candidate against the exact predecessor selected for review.
    pub fn validate_transition(&self, baseline: Option<&Self>) -> Result<()> {
        let stale = || {
            private_error("The private publication baseline changed. Review the candidate again.")
        };
        let Some(baseline) = baseline else {
            return (self.index.revision == 1 && self.index.predecessor_digest.is_none())
                .then_some(())
                .ok_or_else(stale);
        };
        if self.target_profile() != baseline.target_profile()
            || self.index.predecessor_digest.as_deref() != Some(baseline.index_digest())
            || baseline.index.revision.checked_add(1) != Some(self.index.revision)
        {
            return Err(stale());
        }
        let selectors = baseline
            .index
            .releases
            .iter()
            .map(|prior| (release_selector(prior), prior))
            .collect::<BTreeMap<_, _>>();
        for release in &self.index.releases {
            let prior = selectors.get(&release_selector(release));
            let previous = prior
                .iter()
                .flat_map(|prior| &prior.variants)
                .map(|variant| (&variant.binding.signed_manifest_digest, variant))
                .collect::<BTreeMap<_, _>>();
            for variant in &release.variants {
                if let Some(old) = previous.get(&variant.binding.signed_manifest_digest) {
                    if old.binding != variant.binding || old.file_ids != variant.file_ids {
                        return Err(invalid());
                    }
                    let digest = variant.binding.binding_digest().map_err(|_| invalid())?;
                    let key = variant_key(&digest);
                    self.verify_retained_bytes(baseline, &key)?;
                    if release.kind == TargetKind::Restricted
                        && release.advertised
                        && prior.is_some_and(|prior| prior.advertised)
                    {
                        self.verify_retained_bytes(baseline, &card_key(&digest))?;
                    }
                } else if prior.is_some()
                    || variant.binding.origin_publication_revision != self.index.revision
                {
                    return Err(private_error(
                        "A private release conflicts with an immutable binding.",
                    ));
                }
            }
        }
        Ok(())
    }

    fn verify_retained_bytes(&self, baseline: &Self, key: &str) -> Result<()> {
        if self.workspace.read(key, SIGNED_ENVELOPE_LIMIT)?
            != baseline.workspace.read(key, SIGNED_ENVELOPE_LIMIT)?
        {
            return Err(private_error(
                "A retained private artifact differs from its original signed bytes.",
            ));
        }
        Ok(())
    }
}

fn release_selector(release: &PrivateRelease) -> (&str, &str, TargetKind, Option<&str>) {
    (
        &release.pack_id,
        &release.version,
        release.kind,
        release.public_manifest_digest.as_deref(),
    )
}

fn verify_release(
    workspace: &Workspace,
    release: &PrivateRelease,
    trusted_key: &str,
    inventory: &mut BTreeSet<String>,
) -> Result<BTreeMap<String, ProtectedFile>> {
    let expected = entitled_sets(release.kind, &release.groups, &release.files)?;
    let actual = release
        .variants
        .iter()
        .map(|variant| &variant.file_ids)
        .collect::<BTreeSet<_>>();
    if expected.iter().collect::<BTreeSet<_>>() != actual {
        return Err(coverage_error());
    }

    let mut files = BTreeMap::new();
    let mut game = None;
    let mut presentation = None;
    for variant in &release.variants {
        let binding_digest = variant.binding.binding_digest().map_err(|_| invalid())?;
        let key = variant_key(&binding_digest);
        let signed: SignedVariant = read_json(workspace, &key, SIGNED_ENVELOPE_LIMIT)?;
        let manifest = signed.verify(trusted_key).map_err(|_| invalid())?;
        let actual_ids = manifest
            .files
            .iter()
            .map(|file| file.id.clone())
            .collect::<BTreeSet<_>>();
        if signed.binding != variant.binding || actual_ids != variant.file_ids {
            return Err(invalid());
        }
        if game
            .as_ref()
            .is_some_and(|previous| manifest.game.as_ref() != Some(previous))
        {
            return Err(invalid());
        }
        game.clone_from(&manifest.game);
        for file in manifest.files {
            if files
                .get(&file.id)
                .is_some_and(|previous| previous != &file)
            {
                return Err(private_error(
                    "Inconsistent file ownership across private variants.",
                ));
            }
            files.insert(file.id.clone(), file);
        }
        inventory.insert(key);

        if release.kind == TargetKind::Restricted && release.advertised {
            let key = card_key(&binding_digest);
            let signed: SignedCard = read_json(workspace, &key, SIGNED_ENVELOPE_LIMIT)?;
            let card = signed.verify(trusted_key).map_err(|_| invalid())?;
            if card.binding != variant.binding || Some(&card.game) != manifest.game.as_ref() {
                return Err(invalid());
            }
            let fields = (card.name, card.description, card.cover_digest);
            if presentation
                .as_ref()
                .is_some_and(|previous| previous != &fields)
            {
                return Err(invalid());
            }
            presentation = Some(fields);
            inventory.insert(key);
        }
    }
    if let Some((_, _, Some(hash))) = presentation {
        let key = object_key(&hash);
        let bytes = workspace.read(&key, COVER_LIMIT)?;
        if digest(&bytes) != hash
            || launcher_core::catalog::normalize_cover(&bytes).as_deref() != Some(bytes.as_slice())
        {
            return Err(invalid());
        }
        inventory.insert(key);
    }
    Ok(files)
}

/// Compile the distinct file grants reachable under the release's authorization policy.
pub(crate) fn entitled_sets(
    kind: TargetKind,
    entry: &BTreeSet<String>,
    files: &BTreeMap<String, BTreeSet<String>>,
) -> Result<BTreeSet<BTreeSet<String>>> {
    let invalid_entry = match kind {
        TargetKind::Restricted => entry.is_empty(),
        TargetKind::Supplement => !entry.is_empty() || files.is_empty(),
    };
    if invalid_entry || files.values().any(BTreeSet::is_empty) {
        return Err(coverage_error());
    }
    let mut by_group = BTreeMap::<&str, BTreeSet<&str>>::new();
    for group in entry {
        by_group.entry(group).or_default();
    }
    for (file, groups) in files {
        for group in groups {
            by_group.entry(group).or_default().insert(file);
        }
    }
    if by_group.keys().any(|group| !valid_profile(group)) {
        return Err(coverage_error());
    }

    // Supplements only have file grants. Memberships with no grants receive no document.
    let mut covered: BTreeSet<_> = match kind {
        TargetKind::Restricted => entry
            .iter()
            .map(|group| by_group[group.as_str()].clone())
            .collect(),
        TargetKind::Supplement => by_group.values().cloned().collect(),
    };
    let set_index_bytes =
        |set: &BTreeSet<&str>| 128 + set.iter().map(|id| id.len() + 3).sum::<usize>();
    let mut minimum_index_bytes = covered.iter().map(set_index_bytes).sum::<usize>();
    let exceeds_budget =
        || private_error("Private grant policy exceeds the index document budget.");
    if minimum_index_bytes > MANIFEST_LIMIT {
        return Err(exceeds_budget());
    }
    for granted in by_group.into_values() {
        let mut additions = BTreeSet::new();
        for previous in &covered {
            let set = previous.union(&granted).copied().collect::<BTreeSet<_>>();
            if !covered.contains(&set) && !additions.contains(&set) {
                // Each distinct variant needs at least its SHA-512 hex digest and file IDs.
                minimum_index_bytes += set_index_bytes(&set);
                if minimum_index_bytes > MANIFEST_LIMIT {
                    return Err(exceeds_budget());
                }
                additions.insert(set);
            }
        }
        covered.extend(additions);
    }
    Ok(covered
        .into_iter()
        .map(|set| set.into_iter().map(str::to_owned).collect())
        .collect())
}

fn coverage_error() -> Error {
    private_error("Private variant coverage does not match the grant policy.")
}

pub(crate) fn valid_profile(profile: &str) -> bool {
    !profile.trim().is_empty() && !profile.chars().any(char::is_control)
}

fn valid_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn index_key(hash: &str) -> String {
    format!("indexes/{hash}.json")
}

pub(crate) fn variant_key(hash: &str) -> String {
    format!("variants/{hash}.json")
}

pub(crate) fn card_key(hash: &str) -> String {
    format!("cards/{hash}.json")
}

pub(crate) fn object_key(hash: &str) -> String {
    format!("objects/{hash}")
}

pub(crate) fn json(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| invalid())
}

fn read_json<T: DeserializeOwned>(workspace: &Workspace, key: &str, limit: usize) -> Result<T> {
    serde_json::from_slice(&workspace.read(key, limit)?).map_err(|_| invalid())
}

pub(crate) fn invalid() -> Error {
    private_error(
        "Invalid private publication candidate. Check its policy, inventory and signing key.",
    )
}

pub(crate) fn private_error(detail: &'static str) -> Error {
    Error::new("Private publication", detail)
}
