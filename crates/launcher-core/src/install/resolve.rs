//! Resolve verified Mojang metadata into a durable installation recipe.

use std::{collections::BTreeMap, io};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio_util::sync::CancellationToken;

use super::{
    archive::RelativePath,
    download::Downloader,
    endpoints::{JAVA_INDEX, VERSION_INDEX},
    launch::LaunchHandoff,
    loaders::{
        LoaderFamily, ProfileIdentity, fabric, forge, neoforge,
        profile::{Profile, checksum_text, parse_profile},
        quilt,
    },
    model::{Artifact, ArtifactRole, Digest, HashAlgorithm},
    mojang::{
        AssetIndex, GamePlan, NativeArchive, RuntimePlan, VersionReference, parse_asset_index,
        parse_game, parse_runtime, select_runtime, select_version,
    },
    platform::{CompatibilityMode, Platform},
    processors::ProcessorPlan,
    storage::Storage,
};
use crate::{error::ErrorCode, install::error::InstallFailure};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstallTarget {
    pub instance: RelativePath,
    pub minecraft: String,
    pub loader: Option<(LoaderFamily, String)>,
    pub pack_version: Option<String>,
    pub java_major: Option<u32>,
    pub platform: Platform,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Recipe {
    pub schema_version: u32,
    pub target: InstallTarget,
    pub handoff: LaunchHandoff,
    pub artifacts: Vec<Artifact>,
    pub executables: Vec<RelativePath>,
    pub projects: Vec<Projection>,
    pub natives: Vec<NativePlan>,
    #[serde(default)]
    pub embedded: Vec<EmbeddedLibrary>,
    #[serde(default)]
    pub processors: Option<ProcessorPlan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Projection {
    pub source: RelativePath,
    pub destination: RelativePath,
    pub executable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativePlan {
    pub archive: RelativePath,
    pub output: RelativePath,
    pub excluded: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EmbeddedLibrary {
    pub archive: RelativePath,
    pub entry: RelativePath,
    pub destination: RelativePath,
    pub sha256: String,
}

#[derive(Default)]
struct LoaderArtifacts {
    downloads: Vec<Artifact>,
    embedded: Vec<EmbeddedLibrary>,
    processors: Option<ProcessorPlan>,
}

pub async fn resolve(
    downloader: &Downloader,
    storage: &Storage,
    target: InstallTarget,
    cancel: &CancellationToken,
) -> Result<Recipe, InstallFailure> {
    crate::modpacks::store::ensure_pack_id(target.instance.as_str()).map_err(metadata)?;
    resolve_for(downloader, storage, target, cancel, false).await
}

pub(super) async fn resolve_admitted(
    downloader: &Downloader,
    guard: &super::coordination::PackMutationGuard,
    target: InstallTarget,
    cancel: &CancellationToken,
) -> Result<Recipe, InstallFailure> {
    if &target.instance != guard.pack() {
        return Err(ErrorCode::InstallTargetChanged.into());
    }
    resolve_for(downloader, guard.storage(), target, cancel, false).await
}

#[cfg(debug_assertions)]
pub(crate) async fn resolve_reference(
    downloader: &Downloader,
    storage: &Storage,
    target: InstallTarget,
    cancel: &CancellationToken,
) -> Result<Recipe, InstallFailure> {
    if !matches!(target.loader, Some((LoaderFamily::NeoForge, _))) {
        return Err(ErrorCode::InstallTargetUnavailable.into());
    }
    resolve_for(downloader, storage, target, cancel, true).await
}

async fn resolve_for(
    downloader: &Downloader,
    storage: &Storage,
    target: InstallTarget,
    cancel: &CancellationToken,
    reference_only: bool,
) -> Result<Recipe, InstallFailure> {
    super::coordination::instance_directory(&target.instance).map_err(metadata)?;
    let index = discovery(
        downloader,
        ArtifactRole::MinecraftMetadata,
        VERSION_INDEX,
        cancel,
    )
    .await?;
    let reference = select_version(&index, Some(&target.minecraft)).map_err(metadata)?;
    let version_source = reference
        .url
        .parse()
        .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
    let version = Artifact {
        role: ArtifactRole::MinecraftMetadata,
        source: version_source,
        destination: RelativePath::new(&format!("versions/{0}/{0}.json", reference.id))
            .map_err(metadata)?,
        hashes: vec![Digest::new(HashAlgorithm::Sha1, &reference.sha1).map_err(metadata)?],
        size: None,
    };
    let bytes = verified_json(downloader, storage, &version, cancel).await?;
    let game = parse_game(&bytes, &reference, &target.platform).map_err(metadata)?;
    if target
        .java_major
        .is_some_and(|major| game.java_major != major)
    {
        return Err(ErrorCode::InstallJavaUnavailable.into());
    }

    let java_index = discovery(downloader, ArtifactRole::JavaMetadata, JAVA_INDEX, cancel).await?;
    let selection = select_runtime(
        &java_index,
        &game.java_component,
        game.java_major,
        &target.platform,
    )
    .map_err(|error| runtime_failure(&error, &target, &java_index, &bytes, &reference, &game))?;
    let bytes = verified_json(downloader, storage, &selection.manifest, cancel).await?;
    let runtime = parse_runtime(&bytes, selection).map_err(metadata)?;
    let bytes = verified_json(downloader, storage, &game.asset_index, cancel).await?;
    let assets = parse_asset_index(&bytes).map_err(metadata)?;
    let mut handoff = LaunchHandoff::from_game(&game, runtime.java.clone());

    let loader_files = if let Some((family, version)) = &target.loader {
        let identity =
            ProfileIdentity::new(*family, &target.minecraft, version).map_err(metadata)?;
        let (profile, artifacts) = resolve_loader(
            downloader,
            storage,
            &identity,
            &target.platform,
            &game,
            cancel,
        )
        .await?;
        handoff.apply_loader(&profile).map_err(metadata)?;
        artifacts
    } else {
        LoaderArtifacts::default()
    };
    let mut recipe = build_recipe(
        target,
        game,
        runtime,
        assets,
        handoff,
        version,
        loader_files,
    )
    .map_err(metadata)?;
    if !reference_only && matches!(recipe.target.loader, Some((LoaderFamily::NeoForge, _))) {
        attach_neoforge_reference(&mut recipe)?;
    }
    Ok(recipe)
}

fn runtime_failure(
    error: &io::Error,
    target: &InstallTarget,
    java_index: &[u8],
    version_json: &[u8],
    reference: &VersionReference,
    game: &GamePlan,
) -> InstallFailure {
    let retry_x64 = matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::Unsupported
    ) && matches!(
        target.loader,
        None | Some((LoaderFamily::Fabric | LoaderFamily::Quilt, _))
    ) && target.platform.compatibility == CompatibilityMode::Native
        && target
            .platform
            .clone()
            .with_compatibility(
                CompatibilityMode::X64Emulation,
                target.platform.x64_emulation_available(),
            )
            .is_ok_and(|fallback| {
                parse_game(version_json, reference, &fallback).is_ok()
                    && select_runtime(java_index, &game.java_component, game.java_major, &fallback)
                        .is_ok()
            });
    InstallFailure::java_unavailable(retry_x64)
}

async fn resolve_loader(
    downloader: &Downloader,
    storage: &Storage,
    identity: &ProfileIdentity,
    platform: &Platform,
    game: &GamePlan,
    cancel: &CancellationToken,
) -> Result<(Profile, LoaderArtifacts), InstallFailure> {
    let (role, url) = match identity.family {
        LoaderFamily::Fabric => (ArtifactRole::FabricMetadata, fabric::profile_url(identity)),
        LoaderFamily::Quilt => (ArtifactRole::QuiltMetadata, quilt::profile_url(identity)),
        LoaderFamily::Forge => (ArtifactRole::ForgeMetadata, forge::installer_url(identity)),
        LoaderFamily::NeoForge => (
            ArtifactRole::NeoForgeMetadata,
            neoforge::installer_url(identity),
        ),
    };
    let url = url.map_err(metadata)?;
    if matches!(
        identity.family,
        LoaderFamily::Forge | LoaderFamily::NeoForge
    ) {
        return resolve_archive_loader(
            downloader,
            storage,
            identity,
            platform,
            game,
            (role, url),
            cancel,
        )
        .await;
    }
    let bytes = downloader
        .metadata(role, &url, cancel)
        .await
        .map_err(|error| InstallFailure::acquisition(&error))?;
    let profile = parse_profile(&bytes, identity, platform).map_err(metadata)?;
    let mut artifacts = LoaderArtifacts::default();
    for library in &profile.libraries {
        artifacts.downloads.push(
            library
                .resolve(downloader, cancel)
                .await
                .map_err(|error| InstallFailure::acquisition(&error))?,
        );
    }
    Ok((profile, artifacts))
}

async fn resolve_archive_loader(
    downloader: &Downloader,
    storage: &Storage,
    identity: &ProfileIdentity,
    platform: &Platform,
    game: &GamePlan,
    source: (ArtifactRole, url::Url),
    cancel: &CancellationToken,
) -> Result<(Profile, LoaderArtifacts), InstallFailure> {
    let (installer, file) =
        download_installer(downloader, storage, identity, source, cancel).await?;
    let (profile, child) = installer_profiles(&file).await?;
    let parsed =
        forge::parse_installer(&profile, child.as_deref(), identity, platform).map_err(metadata)?;
    let archive = installer.destination.clone();
    let mut artifacts = LoaderArtifacts {
        downloads: vec![installer],
        ..LoaderArtifacts::default()
    };
    if !parsed.processors.is_empty() {
        super::processor_isolation::ProcessorIsolation::detect()?;
        let mappings = game
            .client_mappings
            .clone()
            .ok_or(ErrorCode::InstallMetadataInvalid)?;
        let compile = if identity.family == LoaderFamily::Forge {
            ProcessorPlan::forge
        } else {
            ProcessorPlan::neoforge
        };
        let plan = compile(
            &parsed,
            archive.clone(),
            game.client.destination.clone(),
            &mappings.destination,
        )
        .map_err(metadata)?;
        for input in &plan.inputs {
            if *input == mappings.destination || *input == game.client.destination {
                continue;
            }
            let dependency = parsed
                .libraries
                .iter()
                .find(|library| &library.destination == input)
                .ok_or(ErrorCode::InstallMetadataInvalid)?;
            artifacts.downloads.push(
                dependency
                    .resolve(downloader, cancel)
                    .await
                    .map_err(|error| InstallFailure::acquisition(&error))?,
            );
        }
        artifacts.downloads.push(mappings);
        artifacts.processors = Some(plan);
    }
    if identity.family == LoaderFamily::NeoForge && artifacts.processors.is_some() {
        artifacts
            .downloads
            .push(neoforge_universal(downloader, &parsed, identity, cancel).await?);
    }
    for library in &parsed.profile.libraries {
        if artifacts.processors.as_ref().is_some_and(|plan| {
            plan.generated
                .iter()
                .any(|file| file.path == library.destination)
        }) || artifacts
            .downloads
            .iter()
            .any(|file| file.destination == library.destination)
        {
            continue;
        }
        let entry = match &parsed.legacy {
            Some(legacy) if legacy.coordinate == library.coordinate => {
                Some(legacy.archive_entry.clone())
            }
            _ if library.source.is_none() => {
                let path = library.coordinate.path().map_err(metadata)?;
                Some(RelativePath::new(&format!("maven/{path}")).map_err(metadata)?)
            }
            _ => None,
        };
        if let Some(entry) = entry {
            let digest = embedded_digest(&file, &entry, library)?;
            artifacts.embedded.push(EmbeddedLibrary {
                archive: archive.clone(),
                entry,
                destination: library.destination.clone(),
                sha256: digest,
            });
        } else {
            artifacts.downloads.push(
                library
                    .resolve_with_policy(downloader, cancel, true)
                    .await
                    .map_err(|error| InstallFailure::acquisition(&error))?,
            );
        }
    }
    Ok((parsed.profile, artifacts))
}

async fn neoforge_universal(
    downloader: &Downloader,
    installer: &forge::InstallerProfile,
    identity: &ProfileIdentity,
    cancel: &CancellationToken,
) -> Result<Artifact, InstallFailure> {
    let coordinate = format!("net.neoforged:neoforge:{}:universal", identity.version)
        .parse()
        .map_err(metadata)?;
    installer
        .libraries
        .iter()
        .find(|library| library.coordinate == coordinate)
        .ok_or(ErrorCode::InstallMetadataInvalid)?
        .resolve(downloader, cancel)
        .await
        .map_err(|error| InstallFailure::acquisition(&error))
}

async fn installer_profiles(
    file: &std::path::Path,
) -> Result<(Vec<u8>, Option<Vec<u8>>), InstallFailure> {
    let profile_path = RelativePath::new("install_profile.json").map_err(metadata)?;
    let child_path = RelativePath::new("version.json").map_err(metadata)?;
    tokio::task::spawn_blocking({
        let file = file.to_path_buf();
        move || {
            let profile = forge::installer_entry(&file, &profile_path, 4 * 1024 * 1024)?
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "installer has no profile")
                })?;
            let child = forge::installer_entry(&file, &child_path, 4 * 1024 * 1024)?;
            Ok::<_, io::Error>((profile, child))
        }
    })
    .await
    .map_err(|_| ErrorCode::Internal)?
    .map_err(metadata)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NeoForgeReference {
    pub minecraft: String,
    pub loader: String,
    pub java: RelativePath,
    pub inputs: BTreeMap<RelativePath, Vec<Digest>>,
    pub outputs: BTreeMap<RelativePath, Digest>,
}

impl NeoForgeReference {
    fn matches(&self, candidate: &Self) -> bool {
        self.minecraft == candidate.minecraft
            && self.loader == candidate.loader
            && self.java == candidate.java
            && self.inputs == candidate.inputs
    }

    pub(crate) fn for_recipe(recipe: &Recipe) -> Result<Self, InstallFailure> {
        let plan = recipe
            .processors
            .as_ref()
            .ok_or(ErrorCode::InstallReferenceUnavailable)?;
        let (_, loader) = recipe
            .target
            .loader
            .as_ref()
            .ok_or(ErrorCode::InstallReferenceUnavailable)?;
        let inputs = recipe
            .artifacts
            .iter()
            .filter(|artifact| {
                artifact.destination == plan.archive || plan.inputs.contains(&artifact.destination)
            })
            .map(|artifact| (artifact.destination.clone(), artifact.hashes.clone()))
            .collect();
        Ok(Self {
            minecraft: recipe.target.minecraft.clone(),
            loader: loader.clone(),
            java: recipe.handoff.java.clone(),
            inputs,
            outputs: BTreeMap::new(),
        })
    }
}

fn attach_neoforge_reference(recipe: &mut Recipe) -> Result<(), InstallFailure> {
    let candidate = NeoForgeReference::for_recipe(recipe)?;
    let references: Vec<NeoForgeReference> =
        serde_json::from_str(include_str!("loaders/neoforge-output-inventory.json"))
            .map_err(|_| ErrorCode::InstallReferenceUnavailable)?;
    let reference = references
        .into_iter()
        .find(|reference| reference.matches(&candidate))
        .ok_or(ErrorCode::InstallReferenceUnavailable)?;
    let plan = recipe
        .processors
        .as_mut()
        .ok_or(ErrorCode::InstallReferenceUnavailable)?;
    for output in plan
        .steps
        .iter_mut()
        .flat_map(|step| &mut step.outputs)
        .chain(&mut plan.generated)
    {
        if output.digest.is_none() {
            output.digest = Some(
                reference
                    .outputs
                    .get(&output.path)
                    .cloned()
                    .ok_or(ErrorCode::InstallReferenceUnavailable)?,
            );
        }
    }
    Ok(())
}

async fn download_installer(
    downloader: &Downloader,
    storage: &Storage,
    identity: &ProfileIdentity,
    source: (ArtifactRole, url::Url),
    cancel: &CancellationToken,
) -> Result<(Artifact, std::path::PathBuf), InstallFailure> {
    let (role, url) = source;
    let mut checksum = url.clone();
    checksum.set_path(&format!("{}.sha256", url.path()));
    let bytes = downloader
        .metadata(role, &checksum, cancel)
        .await
        .map_err(|error| InstallFailure::acquisition(&error))?;
    let digest = checksum_text(&bytes, HashAlgorithm::Sha256).map_err(metadata)?;
    let destination = RelativePath::new(&format!(
        "versions/{}/installers/{}.jar",
        identity.minecraft,
        digest.expected(),
    ))
    .map_err(metadata)?;
    let installer = Artifact {
        role,
        source: url,
        destination,
        hashes: vec![digest],
        size: None,
    };
    downloader
        .ensure(storage, &installer, cancel)
        .await
        .map_err(|error| InstallFailure::acquisition(&error))?;
    let file = storage
        .path(&installer.destination)
        .map_err(|error| InstallFailure::storage(&error))?;
    Ok((installer, file))
}

fn embedded_digest(
    archive: &std::path::Path,
    entry: &RelativePath,
    library: &super::loaders::profile::LibraryReference,
) -> Result<String, InstallFailure> {
    let bytes = forge::installer_entry(archive, entry, 64 * 1024 * 1024)
        .map_err(metadata)?
        .ok_or(ErrorCode::InstallIntegrityFailed)?;
    if !library.hashes.is_empty() {
        let mut hash = super::model::HashVerifier::new(&library.hashes).map_err(metadata)?;
        hash.update(&bytes);
        if !hash.matches() || library.size.is_some_and(|size| size != bytes.len() as u64) {
            return Err(ErrorCode::InstallIntegrityFailed.into());
        }
    }
    Ok(super::model::hex(&Sha256::digest(&bytes)))
}

fn build_recipe(
    target: InstallTarget,
    game: GamePlan,
    runtime: RuntimePlan,
    assets: AssetIndex,
    mut handoff: LaunchHandoff,
    version: Artifact,
    loader_files: LoaderArtifacts,
) -> io::Result<Recipe> {
    let mut artifacts = BTreeMap::new();
    let mut projects = Vec::new();
    let mut executables = Vec::new();
    let mut natives = Vec::new();

    let directory = super::coordination::instance_directory(&target.instance)?;
    projects.extend(runtime_projections(&runtime)?);
    for entry in runtime.files {
        if entry.executable {
            executables.push(entry.artifact.destination.clone());
        }
        insert_artifact(&mut artifacts, entry.artifact)?;
    }
    for entry in assets.objects {
        if assets.virtual_assets {
            projects.push(Projection {
                source: entry.artifact.destination.clone(),
                destination: RelativePath::new(&format!(
                    "assets/virtual/{}/{}",
                    game.asset_index_id, entry.logical_name
                ))?,
                executable: false,
            });
        }
        if assets.map_to_resources {
            projects.push(Projection {
                source: entry.artifact.destination.clone(),
                destination: RelativePath::new(&format!(
                    "{directory}/resources/{}",
                    entry.logical_name
                ))?,
                executable: false,
            });
        }
        insert_artifact(&mut artifacts, entry.artifact)?;
    }
    for (index, NativeArchive { artifact, excludes }) in game.natives.into_iter().enumerate() {
        let output = RelativePath::new(&format!(
            "{directory}/game-natives/{}/{}/{}",
            target.minecraft,
            target.platform.execution.id(),
            index,
        ))?;
        handoff.native_directories.push(output.clone());
        natives.push(NativePlan {
            archive: artifact.destination.clone(),
            output,
            excluded: excludes,
        });
        insert_artifact(&mut artifacts, artifact)?;
    }

    for artifact in loader_files.downloads.into_iter().chain(
        game.libraries
            .into_iter()
            .filter(|library| handoff.classpath.contains(&library.destination)),
    ) {
        if !artifacts.contains_key(&artifact.destination) {
            insert_artifact(&mut artifacts, artifact)?;
        }
    }
    if let Some((logging, _)) = game.logging {
        insert_artifact(&mut artifacts, logging)?;
    }
    for artifact in [
        game.client,
        version,
        game.asset_index,
        runtime.selection.manifest,
    ] {
        insert_artifact(&mut artifacts, artifact)?;
    }
    Ok(Recipe {
        schema_version: 1,
        target,
        handoff,
        artifacts: artifacts.into_values().collect(),
        executables,
        projects,
        natives,
        embedded: loader_files.embedded,
        processors: loader_files.processors,
    })
}

fn runtime_projections(runtime: &RuntimePlan) -> io::Result<Vec<Projection>> {
    let mut projects = Vec::new();
    let runtime_prefix = runtime
        .selection
        .manifest
        .destination
        .as_str()
        .rsplit_once('/')
        .ok_or_else(|| io::Error::other("missing runtime parent"))?
        .0;
    for (link, final_path) in &runtime.links {
        let source = RelativePath::new(&format!("{runtime_prefix}/{final_path}"))?;
        let destination = RelativePath::new(&format!("{runtime_prefix}/{link}"))?;
        let mut matched = false;
        for file in &runtime.files {
            let path = &file.artifact.destination;
            let projected = if path == &source {
                Some(destination.clone())
            } else if let Some(suffix) = path
                .as_str()
                .strip_prefix(source.as_str())
                .filter(|suffix| suffix.starts_with('/'))
            {
                Some(RelativePath::new(&format!("{destination}{suffix}"))?)
            } else {
                None
            };
            if let Some(projected) = projected {
                matched = true;
                if projects.len() >= 16_384 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "too many runtime projections",
                    ));
                }
                projects.push(Projection {
                    source: path.clone(),
                    destination: projected,
                    executable: file.executable,
                });
            }
        }
        if !matched {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "runtime link has no managed files",
            ));
        }
    }
    Ok(projects)
}

fn insert_artifact(
    artifacts: &mut BTreeMap<RelativePath, Artifact>,
    artifact: Artifact,
) -> io::Result<()> {
    if let Some(previous) = artifacts.get(&artifact.destination) {
        if previous.hashes != artifact.hashes || previous.size != artifact.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "conflicting installation artifact",
            ));
        }
    } else {
        artifacts.insert(artifact.destination.clone(), artifact);
    }
    Ok(())
}

async fn discovery(
    downloader: &Downloader,
    role: ArtifactRole,
    source: &str,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, InstallFailure> {
    let source = source
        .parse()
        .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
    downloader
        .metadata(role, &source, cancel)
        .await
        .map_err(|error| InstallFailure::acquisition(&error))
}

async fn verified_json(
    downloader: &Downloader,
    storage: &Storage,
    artifact: &Artifact,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, InstallFailure> {
    use tokio::io::AsyncReadExt as _;
    const JSON_LIMIT: u64 = 32 * 1024 * 1024;
    if artifact.size.is_some_and(|size| size > JSON_LIMIT) {
        return Err(ErrorCode::InstallMetadataInvalid.into());
    }
    downloader
        .ensure(storage, artifact, cancel)
        .await
        .map_err(|error| InstallFailure::acquisition(&error))?;
    let path = storage
        .path(&artifact.destination)
        .map_err(|error| InstallFailure::storage(&error))?;
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|error| InstallFailure::storage(&error))?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(JSON_LIMIT + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| InstallFailure::storage(&error))?;
    if bytes.len() as u64 > JSON_LIMIT {
        return Err(ErrorCode::InstallMetadataInvalid.into());
    }
    let mut verifier = super::model::HashVerifier::new(&artifact.hashes).map_err(metadata)?;
    verifier.update(&bytes);
    if !verifier.matches() {
        return Err(ErrorCode::InstallIntegrityFailed.into());
    }
    Ok(bytes)
}

fn metadata(_: io::Error) -> InstallFailure {
    ErrorCode::InstallMetadataInvalid.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neoforge_reference_is_bound_to_the_release_runtime_and_input_digests() {
        let registry = include_str!("loaders/neoforge-output-inventory.json");
        let parse = || {
            serde_json::from_str::<Vec<NeoForgeReference>>(registry)
                .unwrap()
                .pop()
                .unwrap()
        };
        let reference = parse();
        let mut candidate = parse();
        assert!(reference.matches(&candidate));

        candidate.loader.push_str("-other");
        assert!(!reference.matches(&candidate));

        let mut candidate = parse();
        candidate.java = RelativePath::new("runtimes/unqualified/bin/java").unwrap();
        assert!(!reference.matches(&candidate));

        let mut candidate = parse();
        candidate.inputs.pop_first();
        assert!(!reference.matches(&candidate));
    }
}
