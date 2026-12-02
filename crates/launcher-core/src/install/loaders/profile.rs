//! Shared launcher-profile inspection and integrity-aware Maven resolution.

use std::{collections::BTreeMap, io};

use serde::Deserialize;
use tokio_util::sync::CancellationToken;
use url::Url;

use super::{LoaderFamily, MavenCoordinate, ProfileIdentity, invalid};
use crate::install::{
    archive::RelativePath,
    download::Downloader,
    endpoints::{Endpoints, FORGE_MAVEN, NEOFORGE_MAVEN},
    model::{Artifact, ArtifactRole, Digest, HashAlgorithm},
    mojang::{Argument, legacy_tokens, resolve_args},
    platform::{Platform, Rule, rules_allow},
};

#[derive(Debug)]
pub struct Profile {
    pub minecraft: String,
    pub id: String,
    pub main_class: String,
    pub libraries: Vec<LibraryReference>,
    pub jvm_arguments: Vec<String>,
    pub game_arguments: Vec<String>,
    pub replace_game_arguments: bool,
}

#[derive(Debug)]
pub struct LibraryReference {
    pub coordinate: MavenCoordinate,
    pub destination: RelativePath,
    pub role: ArtifactRole,
    pub source: Option<Url>,
    pub hashes: Vec<Digest>,
    pub size: Option<u64>,
    legacy_checksums: Vec<String>,
}

impl LibraryReference {
    pub async fn resolve(
        &self,
        downloader: &Downloader,
        cancel: &CancellationToken,
    ) -> io::Result<Artifact> {
        self.resolve_with_policy(downloader, cancel, false).await
    }

    pub(crate) async fn resolve_with_policy(
        &self,
        downloader: &Downloader,
        cancel: &CancellationToken,
        legacy: bool,
    ) -> io::Result<Artifact> {
        let source = self
            .source
            .clone()
            .ok_or_else(|| invalid("library must be generated or extracted"))?;
        let mut hashes = self.hashes.clone();
        if !hashes
            .iter()
            .any(|digest| digest.algorithm() != HashAlgorithm::Sha1)
        {
            let mut sidecar = source.clone();
            sidecar.set_path(&format!("{}.sha256", source.path()));
            match downloader.metadata(self.role, &sidecar, cancel).await {
                Ok(bytes) => {
                    hashes.push(checksum_text(&bytes, HashAlgorithm::Sha256)?);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound && !hashes.is_empty() => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound && legacy => {
                    sidecar.set_path(&format!("{}.sha1", source.path()));
                    let bytes = downloader.metadata(self.role, &sidecar, cancel).await?;
                    let digest = checksum_text(&bytes, HashAlgorithm::Sha1)?;
                    if !self.legacy_checksums.is_empty()
                        && !self
                            .legacy_checksums
                            .iter()
                            .any(|checksum| checksum.eq_ignore_ascii_case(digest.expected()))
                    {
                        return Err(invalid(
                            "published checksum conflicts with the legacy installer",
                        ));
                    }
                    hashes.push(digest);
                }

                Err(error) => return Err(error),
            }
        }
        if hashes.is_empty() {
            return Err(invalid("no integrity evidence for Maven artifact"));
        }
        Ok(Artifact {
            role: self.role,
            source,
            destination: self.destination.clone(),
            hashes,
            size: self.size,
        })
    }
}

pub(crate) fn checksum_text(bytes: &[u8], algorithm: HashAlgorithm) -> io::Result<Digest> {
    let value =
        std::str::from_utf8(bytes).map_err(|_| invalid("invalid Maven checksum response"))?;
    let digest = value
        .split_whitespace()
        .next()
        .ok_or_else(|| invalid("missing Maven checksum"))?;
    Digest::new(algorithm, digest)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawProfile {
    id: String,
    inherits_from: String,
    main_class: String,
    #[serde(default)]
    libraries: Vec<RawLibrary>,
    minecraft_arguments: Option<String>,
    #[serde(default)]
    arguments: RawArguments,
}

#[derive(Default, Deserialize)]
struct RawArguments {
    #[serde(default)]
    game: Vec<Argument>,
    #[serde(default)]
    jvm: Vec<Argument>,
}

#[derive(Deserialize)]
pub(super) struct RawLibrary {
    name: MavenCoordinate,
    url: Option<String>,
    sha1: Option<String>,
    sha256: Option<String>,
    sha512: Option<String>,
    size: Option<u64>,
    #[serde(default)]
    checksums: Vec<String>,
    downloads: Option<RawDownloads>,
    #[serde(default)]
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
struct RawDownloads {
    artifact: Option<RawArtifact>,
}

#[derive(Deserialize)]
struct RawArtifact {
    path: String,
    url: String,
    sha1: Option<String>,
    sha256: Option<String>,
    size: Option<u64>,
}

pub fn parse_profile(
    bytes: &[u8],
    identity: &ProfileIdentity,
    platform: &Platform,
) -> io::Result<Profile> {
    parse_raw(serde_json::from_slice(bytes)?, identity, platform)
}

pub(super) fn libraries(
    inputs: Vec<RawLibrary>,
    family: LoaderFamily,
    platform: &Platform,
) -> io::Result<Vec<LibraryReference>> {
    let mut references: BTreeMap<RelativePath, usize> = BTreeMap::new();
    let mut result: Vec<LibraryReference> = Vec::new();
    for input in inputs {
        if !rules_allow(&input.rules, platform, &BTreeMap::new())? {
            continue;
        }
        let reference = library(input, family)?;
        if let Some(index) = references.get(&reference.destination) {
            let first = &result[*index];
            if first.source != reference.source
                || first.hashes != reference.hashes
                || first.size != reference.size
            {
                return Err(invalid("same Maven artifact has conflicting metadata"));
            }
        } else {
            references.insert(reference.destination.clone(), result.len());
            result.push(reference);
        }
    }
    Ok(result)
}

fn parse_raw(
    profile: RawProfile,
    identity: &ProfileIdentity,
    platform: &Platform,
) -> io::Result<Profile> {
    let expected = match identity.family {
        LoaderFamily::Fabric => vec![format!(
            "fabric-loader-{}-{}",
            identity.version, identity.minecraft
        )],
        LoaderFamily::Quilt => vec![format!(
            "quilt-loader-{}-{}",
            identity.version, identity.minecraft
        )],
        LoaderFamily::Forge => vec![
            format!("{}-forge-{}", identity.minecraft, identity.version),
            format!(
                "{}-forge{}-{}",
                identity.minecraft, identity.minecraft, identity.version
            ),
            format!(
                "{}-Forge{}-{}",
                identity.minecraft, identity.version, identity.minecraft
            ),
        ],
        LoaderFamily::NeoForge => vec![format!("neoforge-{}", identity.version)],
    };
    if profile.inherits_from != identity.minecraft || !expected.contains(&profile.id) {
        return Err(invalid("loader profile does not match the requested pair"));
    }
    if profile.main_class.is_empty()
        || !profile
            .main_class
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'$'))
    {
        return Err(invalid("invalid loader main class"));
    }
    let legacy = profile.minecraft_arguments.is_some();
    let game_arguments = match profile.minecraft_arguments {
        Some(value) => legacy_tokens(&value)?,
        None => resolve_args(profile.arguments.game, platform, &BTreeMap::new())?,
    };
    Ok(Profile {
        minecraft: profile.inherits_from,
        id: profile.id,
        main_class: profile.main_class,
        libraries: libraries(profile.libraries, identity.family, platform)?,
        jvm_arguments: resolve_args(profile.arguments.jvm, platform, &BTreeMap::new())?,
        game_arguments,
        replace_game_arguments: legacy,
    })
}

fn library(raw: RawLibrary, family: LoaderFamily) -> io::Result<LibraryReference> {
    if let Some(relocated) = relocated_scala(&raw, family)? {
        return Ok(relocated);
    }
    let coordinate = raw.name.clone();
    let path = coordinate.path()?;
    let destination = RelativePath::new(&format!("libraries/{path}"))?;
    let role = match family {
        LoaderFamily::Fabric => ArtifactRole::FabricLibrary,
        LoaderFamily::Quilt => ArtifactRole::QuiltLibrary,
        LoaderFamily::Forge => ArtifactRole::ForgeLibrary,
        LoaderFamily::NeoForge => ArtifactRole::NeoForgeLibrary,
    };
    let mut hashes = Vec::new();
    for (algorithm, value) in [
        (HashAlgorithm::Sha1, raw.sha1),
        (HashAlgorithm::Sha256, raw.sha256),
        (HashAlgorithm::Sha512, raw.sha512),
    ] {
        add_hash(&mut hashes, algorithm, value.as_deref())?;
    }
    if raw.checksums.len() == 1 {
        add_hash(
            &mut hashes,
            HashAlgorithm::Sha1,
            raw.checksums.first().map(String::as_str),
        )?;
    } else if raw
        .checksums
        .iter()
        .any(|value| Digest::new(HashAlgorithm::Sha1, value).is_err())
    {
        return Err(invalid("invalid legacy Maven checksum list"));
    }
    let (source, size) =
        if let Some(download) = raw.downloads.and_then(|downloads| downloads.artifact) {
            if download.path != path.as_str() {
                return Err(invalid("Maven artifact path does not match its coordinate"));
            }
            add_hash(&mut hashes, HashAlgorithm::Sha1, download.sha1.as_deref())?;
            add_hash(
                &mut hashes,
                HashAlgorithm::Sha256,
                download.sha256.as_deref(),
            )?;
            let source = (!download.url.is_empty())
                .then(|| maven_url(&download.url, role))
                .transpose()?;
            (source, download.size.or(raw.size))
        } else {
            let default = match family {
                LoaderFamily::Forge | LoaderFamily::NeoForge => "https://libraries.minecraft.net/",
                LoaderFamily::Fabric => super::fabric::MAVEN,
                LoaderFamily::Quilt => super::quilt::MAVEN,
            };
            let value = raw.url.as_deref().unwrap_or(default);
            let mut repository = maven_url(value, role)?;
            if !repository.path().ends_with('/') {
                repository.set_path(&format!("{}/", repository.path()));
            }
            (
                Some(
                    repository
                        .join(path.as_str())
                        .map_err(|_| invalid("invalid Maven path"))?,
                ),
                raw.size,
            )
        };
    Ok(LibraryReference {
        coordinate,
        destination,
        role,
        source,
        hashes,
        size,
        legacy_checksums: raw.checksums,
    })
}

fn relocated_scala(raw: &RawLibrary, family: LoaderFamily) -> io::Result<Option<LibraryReference>> {
    if family != LoaderFamily::Forge {
        return Ok(None);
    }
    let (new, original, verified, length) = match raw.name.to_string().as_str() {
        "org.scala-lang:scala-parser-combinators_2.11:1.0.1" => (
            "org.scala-lang.modules:scala-parser-combinators_2.11:1.0.1",
            "f05d7345bf5a58924f2837c6c1f4d73a938e1ff0",
            "f05d7345bf5a58924f2837c6c1f4d73a938e1ff0",
            419_701,
        ),
        "org.scala-lang:scala-xml_2.11:1.0.2" => (
            "org.scala-lang.modules:scala-xml_2.11:1.0.2",
            "7a80ec00aec122fba7cd4e0d4cdd87ff7e4cb6d0",
            "820fbca7e524b530fdadc594c39d49a21ea0337e",
            648_678,
        ),
        _ => return Ok(None),
    };
    let old = raw.name.path()?;
    let eligible = (raw.url.as_deref() == Some(FORGE_MAVEN)
        && raw.checksums.iter().any(|value| value == original))
        || raw
            .downloads
            .as_ref()
            .and_then(|downloads| downloads.artifact.as_ref())
            .is_some_and(|item| {
                item.path == old.as_str()
                    && item.url == format!("{FORGE_MAVEN}{old}")
                    && item.sha1.as_deref() == Some(original)
            });
    if !eligible {
        return Ok(None);
    }
    let coordinate: MavenCoordinate = new.parse()?;
    let path = coordinate.path()?;
    let mut hashes = vec![Digest::new(HashAlgorithm::Sha1, verified)?];
    if verified != original {
        // R5 records the exact relocated artifact obtained from two official repositories.
        hashes.push(Digest::new(
            HashAlgorithm::Sha256,
            "13c0d8d442bde14b73af3ed60e8d53452f9e1ad62ffbe3d944cb918df652db6f",
        )?);
    }
    Ok(Some(LibraryReference {
        coordinate,
        destination: RelativePath::new(&format!("libraries/{path}"))?,
        role: ArtifactRole::ForgeLibrary,
        source: Some(maven_url(
            &format!("{FORGE_MAVEN}{path}"),
            ArtifactRole::ForgeLibrary,
        )?),
        hashes,
        size: Some(length),
        legacy_checksums: vec![verified.to_owned()],
    }))
}

fn add_hash(
    hashes: &mut Vec<Digest>,
    algorithm: HashAlgorithm,
    value: Option<&str>,
) -> io::Result<()> {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        let digest = Digest::new(algorithm, value)?;
        if let Some(previous) = hashes.iter().find(|hash| hash.algorithm() == algorithm) {
            if previous != &digest {
                return Err(invalid("conflicting Maven hashes"));
            }
        } else {
            hashes.push(digest);
        }
    }
    Ok(())
}

fn maven_url(raw: &str, role: ArtifactRole) -> io::Result<Url> {
    let value = raw
        .strip_prefix("http://files.minecraftforge.net/maven/")
        .or_else(|| raw.strip_prefix("https://files.minecraftforge.net/maven/"))
        .map_or_else(|| raw.to_owned(), |path| format!("{FORGE_MAVEN}{path}"));
    let mut url = Url::parse(&value).map_err(|_| invalid("unusable Maven repository URL"))?;
    if role == ArtifactRole::NeoForgeLibrary && url.as_str() == "https://maven.neoforged.net/" {
        url = Url::parse(NEOFORGE_MAVEN).map_err(io::Error::other)?;
    }
    if !Endpoints::production().allows(role, &url) {
        return Err(invalid("unapproved Maven artifact origin"));
    }
    Ok(url)
}
