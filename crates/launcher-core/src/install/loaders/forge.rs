//! Modern and legacy Forge-compatible installer metadata.

use std::{collections::BTreeMap, io};

use serde::Deserialize;
use url::Url;

use super::{
    LoaderFamily, MavenCoordinate, ProfileIdentity, invalid,
    profile::{LibraryReference, Profile, RawLibrary, libraries, parse_profile},
};
use crate::install::{archive::RelativePath, endpoints::FORGE_MAVEN, platform::Platform};

#[derive(Debug, Deserialize)]
pub struct Processor {
    #[serde(default)]
    pub sides: Vec<String>,
    pub jar: MavenCoordinate,
    #[serde(default)]
    pub classpath: Vec<MavenCoordinate>,
    #[serde(default, rename = "args")]
    pub arguments: Vec<String>,
    #[serde(default)]
    pub outputs: BTreeMap<String, String>,
}

#[derive(Debug)]
pub struct InstallerProfile {
    pub profile: Profile,
    pub legacy: Option<LegacyLibrary>,
    pub libraries: Vec<LibraryReference>,
    pub processors: Vec<Processor>,
    pub data: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct LegacyLibrary {
    #[serde(rename = "filePath")]
    pub archive_entry: RelativePath,
    #[serde(rename = "path")]
    pub coordinate: MavenCoordinate,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Installer {
    spec: Option<u32>,
    minecraft: Option<String>,
    version: Option<String>,
    install: Option<LegacyLibrary>,
    version_info: Option<serde_json::Value>,
    #[serde(default)]
    processors: Vec<Processor>,
    #[serde(default)]
    libraries: Vec<RawLibrary>,
    #[serde(default)]
    data: BTreeMap<String, SidedData>,
}

#[derive(Deserialize)]
struct SidedData {
    client: Option<String>,
}

pub fn installer_url(target: &ProfileIdentity) -> io::Result<Url> {
    if target.family != LoaderFamily::Forge {
        return Err(invalid("expected a Forge loader target"));
    }
    let suffix = if target.minecraft == "1.7.10" && target.version == "10.13.4.1614" {
        "-1.7.10"
    } else {
        ""
    };
    let coordinate: MavenCoordinate = format!(
        "net.minecraftforge:forge:{}-{}{suffix}:installer",
        target.minecraft, target.version,
    )
    .parse()?;
    format!("{FORGE_MAVEN}{}", coordinate.path()?)
        .parse()
        .map_err(io::Error::other)
}

pub fn parse_installer(
    bytes: &[u8],
    modern_child: Option<&[u8]>,
    target: &ProfileIdentity,
    platform: &Platform,
) -> io::Result<InstallerProfile> {
    if !matches!(target.family, LoaderFamily::Forge | LoaderFamily::NeoForge) {
        return Err(invalid("unexpected installer family"));
    }
    let installer: Installer = serde_json::from_slice(bytes)?;
    let (profile, legacy) = match (installer.install, installer.version_info, installer.spec) {
        (Some(legacy), Some(version_info), None) if target.family == LoaderFamily::Forge => {
            let bytes = serde_json::to_vec(&version_info)?;
            (parse_profile(&bytes, target, platform)?, Some(legacy))
        }
        (None, None, Some(0 | 1)) => {
            let child = modern_child.ok_or_else(|| invalid("installer has no child profile"))?;
            let profile = parse_profile(child, target, platform)?;
            if installer.minecraft.as_deref() != Some(target.minecraft.as_str())
                || installer.version.as_deref() != Some(profile.id.as_str())
            {
                return Err(invalid("installer identity does not match its profile"));
            }
            (profile, None)
        }
        _ => return Err(invalid("unsupported Forge installer layout")),
    };
    let libraries = libraries(installer.libraries, target.family, platform)?;
    let processors = installer
        .processors
        .into_iter()
        .filter(|step| step.sides.is_empty() || step.sides.iter().any(|value| value == "client"))
        .collect();
    let data = installer
        .data
        .into_iter()
        .filter_map(|(key, values)| values.client.map(|value| (key, value)))
        .collect();
    Ok(InstallerProfile {
        profile,
        legacy,
        libraries,
        processors,
        data,
    })
}

/// Read a single named, regular installer entry within its caller-provided size limit.
pub fn installer_entry(
    archive: &std::path::Path,
    path: &RelativePath,
    limit: u64,
) -> io::Result<Option<Vec<u8>>> {
    use std::{fs::File, io::Read as _};

    let mut jar = zip::ZipArchive::new(File::open(archive)?)?;
    let mut matching = None;
    for index in 0..jar.len() {
        let entry = jar.by_index(index)?;
        if entry.name()?.as_ref() == path.as_str() {
            if matching.replace(index).is_some() {
                return Err(invalid("duplicate installer archive entry"));
            }
            if !entry.is_file()
                || entry.size() > limit
                || entry
                    .unix_mode()
                    .is_some_and(|mode| !matches!(mode & 0o170_000, 0 | 0o100_000))
            {
                return Err(invalid("unsupported installer archive entry"));
            }
        }
    }
    let Some(index) = matching else {
        return Ok(None);
    };
    let entry = jar.by_index(index)?;
    let expected = entry.size();
    let mut builder = Vec::new();
    entry
        .take(limit.saturating_add(1))
        .read_to_end(&mut builder)?;
    if builder.len() as u64 != expected {
        return Err(invalid("installer entry size mismatch"));
    }
    Ok(Some(builder))
}
