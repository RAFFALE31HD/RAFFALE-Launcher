//! Modrinth v2 selection for feature 010's resolved file identity and authorized source.
//! See the [version listing contract](https://docs.modrinth.com/api/operations/getprojectversions/).

use std::collections::BTreeSet;

use launcher_core::catalog::{Digests, valid_payload_url, valid_version};
use serde::{Deserialize, de::DeserializeOwned};
use url::Url;

use crate::{
    authoring::authorize_public_source,
    bundle::PAYLOAD_LIMIT,
    endpoints::MODRINTH_API,
    error::{Error, Result},
    transfer::Transfer,
};

// Bound upstream JSON to the same byte budget as the feature 003 manifest transfer.
const METADATA_LIMIT: usize = crate::bundle::MANIFEST_LIMIT;

/// Exact provider identity and the metadata the publisher verifies before release.
#[derive(Debug)]
pub struct Selection {
    pub project: String,
    pub version: String,
    pub file: String,
    pub url: Url,
    pub size: u64,
    pub hashes: Digests,
    pub required_dependencies: Vec<String>,
}

#[derive(Deserialize)]
struct Project {
    id: String,
    slug: String,
}

#[derive(Deserialize)]
struct VersionIdentity {
    id: String,
    project_id: String,
}

#[derive(Deserialize)]
struct Version {
    id: String,
    project_id: String,
    #[serde(rename = "version_number")]
    number: String,
    date_published: String,
    #[serde(rename = "version_type")]
    channel: String,
    status: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    files: Vec<File>,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct File {
    filename: String,
    url: String,
    size: u64,
    primary: bool,
    hashes: FileHashes,
}

#[derive(Deserialize)]
struct FileHashes {
    sha1: String,
    sha512: String,
}

#[derive(Deserialize)]
struct Dependency {
    #[serde(rename = "dependency_type")]
    kind: DependencyType,
    project_id: Option<String>,
    version_id: Option<String>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum DependencyType {
    Required,
    Optional,
    Incompatible,
    Embedded,
}

/// Resolve metadata for one exact file. The caller verifies its payload and checks
/// the returned canonical dependency project IDs against the authored pack.
pub async fn resolve(
    transfer: &Transfer,
    project: &str,
    minecraft: &str,
    loader: &str,
    version_pin: Option<&str>,
    file_pin: Option<&str>,
) -> Result<Selection> {
    if ![project, minecraft, loader].into_iter().all(valid_version)
        || [version_pin, file_pin]
            .into_iter()
            .flatten()
            .any(|pin| !valid_file_name(pin))
    {
        return Err(error("Check the project, game, loader or pin syntax."));
    }
    let mut url = endpoint(&format!("v2/project/{project}/version"))?;
    url.query_pairs_mut()
        .append_pair("game_versions", &serde_json::json!([minecraft]).to_string())
        .append_pair("loaders", &serde_json::json!([loader]).to_string())
        .append_pair("include_changelog", "false");
    let mut versions: Vec<Version> = metadata(transfer, &url).await?;
    if versions.is_empty() {
        return Err(no_version());
    }
    let project = canonical_project(transfer, project, &versions).await?;
    let exact_pin = version_pin.filter(|pin| {
        versions
            .iter()
            .any(|version| version.project_id == project && version.id == *pin)
    });
    versions.retain(|version| {
        version.project_id == project
            && exact_pin.is_none_or(|pin| version.id == pin)
            && version.status == "listed"
            && (version.channel == "release"
                || (version_pin.is_some() && matches!(version.channel.as_str(), "alpha" | "beta")))
            && version.game_versions.iter().any(|value| value == minecraft)
            && version.loaders.iter().any(|value| value == loader)
    });

    let version = select_version(&versions, version_pin, file_pin)?;
    let file = select_file(&version.files, file_pin)?;
    let url = payload_url(file)?;
    if file.size == 0 || file.size > PAYLOAD_LIMIT {
        return Err(error("The selected file has an invalid byte size."));
    }
    let hashes = Digests {
        sha1: Some(digest(&file.hashes.sha1, 40)?),
        sha256: None,
        sha512: Some(digest(&file.hashes.sha512, 128)?),
    };
    Ok(Selection {
        project,
        version: version.id.clone(),
        file: file.filename.clone(),
        url,
        size: file.size,
        hashes,
        required_dependencies: dependencies(transfer, &version.dependencies).await?,
    })
}

fn endpoint(path: &str) -> Result<Url> {
    Url::parse(MODRINTH_API)
        .and_then(|base| base.join(path))
        .map_err(|_| error("Could not form the Modrinth API request."))
}

async fn metadata<T: DeserializeOwned>(transfer: &Transfer, url: &Url) -> Result<T> {
    let bytes = transfer.modrinth_metadata(url, METADATA_LIMIT).await?;
    serde_json::from_slice(&bytes)
        .map_err(|_| error("Modrinth returned invalid metadata. Retry or check the project."))
}

async fn canonical_project(
    transfer: &Transfer,
    locator: &str,
    versions: &[Version],
) -> Result<String> {
    if valid_id(locator) && versions.iter().any(|version| version.project_id == locator) {
        return Ok(locator.to_owned());
    }
    let project: Project = metadata(transfer, &endpoint(&format!("v2/project/{locator}"))?).await?;
    if !valid_id(&project.id) || !project.slug.eq_ignore_ascii_case(locator) {
        return Err(error(
            "The Modrinth response did not identify the requested project.",
        ));
    }
    Ok(project.id)
}

fn select_version<'a>(
    versions: &'a [Version],
    version_pin: Option<&str>,
    file_pin: Option<&str>,
) -> Result<&'a Version> {
    let mut ids = BTreeSet::new();
    for version in versions {
        if !valid_id(&version.id) || !ids.insert(version.id.as_str()) {
            return Err(error(
                "Modrinth returned an invalid or duplicate version ID.",
            ));
        }
    }
    if let Some(pin) = version_pin {
        if let Some(version) = versions.iter().find(|version| version.id == pin) {
            return Ok(version);
        }
        let mut matches = versions.iter().filter(|version| version.number == pin);
        let version = matches.next().ok_or_else(no_version)?;
        if matches.next().is_some() {
            return Err(error(
                "The version number is ambiguous. Pin the exact Modrinth version ID.",
            ));
        }
        return Ok(version);
    }

    let mut newest = None;
    for version in versions {
        if file_pin.is_some_and(|pin| !version.files.iter().any(|file| file.matches_pin(pin))) {
            continue;
        }
        let published = publication_key(&version.date_published)
            .ok_or_else(|| error("Modrinth returned an invalid publication timestamp."))?;
        let key = (published, version.id.as_str());
        if newest.is_none_or(|(previous, _)| key > previous) {
            newest = Some((key, version));
        }
    }
    newest.map(|(_, version)| version).ok_or_else(|| {
        if file_pin.is_some() && !versions.is_empty() {
            error("The file pin did not match a file in a compatible Modrinth version.")
        } else {
            no_version()
        }
    })
}

fn publication_key(value: &str) -> Option<(&str, &str)> {
    // Labrinth serializes date_published as chrono::DateTime<Utc>.
    // The UTC timestamp sorts by seconds, then by fractional digits.
    let utc = value
        .strip_suffix('Z')
        .or_else(|| value.strip_suffix("+00:00"))?;
    let (seconds, fraction) = utc.split_once('.').unwrap_or((utc, ""));
    let shape = b"0000-00-00T00:00:00";
    if seconds.len() != shape.len()
        || !seconds.bytes().zip(shape).all(|(byte, expected)| {
            if *expected == b'0' {
                byte.is_ascii_digit()
            } else {
                byte == *expected
            }
        })
        || (utc.contains('.') && fraction.is_empty())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((seconds, fraction.trim_end_matches('0')))
}

impl File {
    fn matches_pin(&self, pin: &str) -> bool {
        self.filename == pin
            || self.hashes.sha1.eq_ignore_ascii_case(pin)
            || self.hashes.sha512.eq_ignore_ascii_case(pin)
    }
}

fn select_file<'a>(files: &'a [File], pin: Option<&str>) -> Result<&'a File> {
    let file = if let Some(pin) = pin {
        let mut matches = files.iter().filter(|file| file.matches_pin(pin));
        let file = matches
            .next()
            .ok_or_else(|| error("The file pin did not match the selected version."))?;
        if matches.next().is_some() {
            return Err(error("The file pin is ambiguous in the selected version."));
        }
        file
    } else if let [file] = files {
        file
    } else {
        let mut primaries = files.iter().filter(|file| file.primary);
        let file = primaries.next().ok_or_else(|| {
            error("The selected version has no unique primary file. Pin a filename or file hash.")
        })?;
        if primaries.next().is_some() {
            return Err(error(
                "The selected version has multiple primary files. Pin a filename or file hash.",
            ));
        }
        file
    };
    if !valid_file_name(&file.filename) {
        return Err(error("The selected file has an invalid filename."));
    }
    if files
        .iter()
        .filter(|other| other.filename == file.filename)
        .count()
        > 1
    {
        return Err(error("The selected file has an ambiguous filename."));
    }
    Ok(file)
}

fn payload_url(file: &File) -> Result<Url> {
    let failure = || error("The selected file URL is outside the public payload policy.");
    if !valid_payload_url(&file.url) {
        return Err(failure());
    }
    let url = Url::parse(&file.url).map_err(|_| failure())?;
    authorize_public_source(&url, &file.filename).map_err(|_| failure())?;
    Ok(url)
}

async fn dependencies(transfer: &Transfer, dependencies: &[Dependency]) -> Result<Vec<String>> {
    let mut projects = BTreeSet::new();
    let mut versions = BTreeSet::new();
    let invalid = || {
        error(
            "A required dependency has no usable Modrinth ID. Review the version or author the dependency explicitly.",
        )
    };
    for dependency in dependencies
        .iter()
        .filter(|dependency| dependency.kind == DependencyType::Required)
    {
        if let Some(project) = &dependency.project_id {
            if !valid_id(project) {
                return Err(invalid());
            }
            projects.insert(project.clone());
        } else {
            let version = dependency
                .version_id
                .as_deref()
                .filter(|id| valid_id(id))
                .ok_or_else(invalid)?;
            versions.insert(version);
        }
    }
    for version in versions {
        let identity: VersionIdentity =
            metadata(transfer, &endpoint(&format!("v2/version/{version}"))?).await?;
        if identity.id != version || !valid_id(&identity.project_id) {
            return Err(invalid());
        }
        projects.insert(identity.project_id);
    }
    Ok(projects.into_iter().collect())
}

fn valid_id(value: &str) -> bool {
    valid_version(value) && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn valid_file_name(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains(['/', '\\']) && !value.chars().any(char::is_control)
}

fn digest(value: &str, length: usize) -> Result<String> {
    if value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(value.to_ascii_lowercase())
    } else {
        Err(error("The selected file has an invalid upstream digest."))
    }
}

fn no_version() -> Error {
    error("No eligible Modrinth version matched the project, game, loader and version pin.")
}

fn error(detail: &'static str) -> Error {
    Error::new("Modrinth", detail)
}
