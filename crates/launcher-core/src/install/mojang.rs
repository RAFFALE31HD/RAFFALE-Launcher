//! Decode and resolve Mojang's game, asset and runtime metadata.

use std::{collections::BTreeMap, io};

use serde::Deserialize;
use url::Url;

use super::{
    archive::{RelativePath, resolve_runtime_links},
    endpoints::{ASSET_ORIGIN, Endpoints},
    model::{Artifact, ArtifactRole, Digest, HashAlgorithm, HashVerifier},
    platform::{Architecture, Platform, Rule, rules_allow},
};

#[derive(Debug, Clone, Deserialize)]
pub struct VersionReference {
    pub id: String,
    pub url: String,
    pub sha1: String,
}

pub fn select_version(bytes: &[u8], requested: Option<&str>) -> io::Result<VersionReference> {
    #[derive(Deserialize)]
    struct Index {
        latest: Latest,
        versions: Vec<VersionReference>,
    }
    #[derive(Deserialize)]
    struct Latest {
        release: String,
    }

    let index: Index = serde_json::from_slice(bytes)?;
    let wanted = requested.unwrap_or(&index.latest.release);
    let version = index
        .versions
        .into_iter()
        .find(|version| version.id == wanted)
        .ok_or_else(|| missing("Minecraft version unavailable"))?;
    component(&version.id)?;
    Digest::new(HashAlgorithm::Sha1, &version.sha1)?;
    official_url(&version.url, ArtifactRole::MinecraftMetadata)?;
    Ok(version)
}

#[derive(Debug)]
pub struct GamePlan {
    pub version: String,
    pub java_component: String,
    pub java_major: u32,
    pub client: Artifact,
    pub client_mappings: Option<Artifact>,
    pub libraries: Vec<Artifact>,
    pub natives: Vec<NativeArchive>,
    pub asset_index: Artifact,
    pub asset_index_id: String,
    pub logging: Option<(Artifact, String)>,
    pub main_class: String,
    pub jvm_arguments: Vec<String>,
    pub game_arguments: Vec<String>,
}

/// Launch-time argument rules recovered from the exact pinned game JSON.
#[derive(Debug)]
pub struct LaunchMetadata {
    pub(crate) version: String,
    pub(crate) version_type: Option<String>,
    pub(crate) local_game: Vec<String>,
    pub(crate) local_jvm: Vec<String>,
    pub(crate) multiplayer_game: Vec<String>,
    pub(crate) multiplayer_jvm: Vec<String>,
}

#[derive(Debug)]
pub struct NativeArchive {
    pub artifact: Artifact,
    pub excludes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GameManifest {
    id: String,
    #[serde(rename = "type")]
    version_type: Option<String>,
    main_class: String,
    downloads: ClientDownload,
    libraries: Vec<Library>,
    java_version: JavaVersion,
    asset_index: AssetIndexRef,
    logging: Option<Logging>,
    arguments: Option<Arguments>,
    minecraft_arguments: Option<String>,
}

#[derive(Deserialize)]
struct ClientDownload {
    client: Download,
    client_mappings: Option<Download>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JavaVersion {
    component: String,
    major_version: u32,
}

#[derive(Deserialize)]
struct AssetIndexRef {
    id: String,
    #[serde(flatten)]
    download: Download,
}

#[derive(Deserialize)]
struct Logging {
    client: LoggingClient,
}

#[derive(Deserialize)]
struct LoggingClient {
    argument: String,
    file: LoggingFile,
}

#[derive(Deserialize)]
struct LoggingFile {
    id: String,
    #[serde(flatten)]
    download: Download,
}

#[derive(Deserialize)]
struct Library {
    name: String,
    downloads: LibraryDownloads,
    #[serde(default)]
    rules: Vec<Rule>,
    #[serde(default)]
    natives: BTreeMap<String, String>,
    extract: Option<Extraction>,
}

#[derive(Deserialize)]
struct LibraryDownloads {
    artifact: Option<PathDownload>,
    #[serde(default)]
    classifiers: BTreeMap<String, PathDownload>,
}

#[derive(Deserialize)]
struct Extraction {
    #[serde(default)]
    exclude: Vec<String>,
}

#[derive(Deserialize)]
struct PathDownload {
    path: String,
    #[serde(flatten)]
    download: Download,
}

#[derive(Deserialize)]
struct Download {
    url: String,
    sha1: String,
    size: u64,
}

impl Download {
    fn artifact(&self, role: ArtifactRole, destination: &str) -> io::Result<Artifact> {
        Ok(Artifact {
            role,
            source: official_url(&self.url, role)?,
            destination: RelativePath::new(destination)?,
            hashes: vec![Digest::new(HashAlgorithm::Sha1, &self.sha1)?],
            size: Some(self.size),
        })
    }
}

#[derive(Deserialize)]
struct Arguments {
    game: Vec<Argument>,
    jvm: Vec<Argument>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Argument {
    Plain(String),
    Conditional {
        rules: Vec<Rule>,
        value: ArgumentValue,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum ArgumentValue {
    One(String),
    Many(Vec<String>),
}

pub fn parse_game(
    bytes: &[u8],
    reference: &VersionReference,
    platform: &Platform,
) -> io::Result<GamePlan> {
    verify(bytes, &reference.sha1)?;
    let manifest: GameManifest = serde_json::from_slice(bytes)?;
    if manifest.id != reference.id {
        return Err(invalid("Minecraft metadata identity mismatch"));
    }
    component(&manifest.id)?;
    component(&manifest.java_version.component)?;
    component(&manifest.asset_index.id)?;
    let client = manifest.downloads.client.artifact(
        ArtifactRole::Game,
        &format!("versions/{}/{}.jar", manifest.id, manifest.id),
    )?;
    let client_mappings = manifest
        .downloads
        .client_mappings
        .as_ref()
        .map(|download| {
            download.artifact(
                ArtifactRole::Game,
                &format!("versions/{}/client-mappings.txt", manifest.id),
            )
        })
        .transpose()?;
    let (libraries, natives) = resolve_libraries(manifest.libraries, platform)?;
    let asset_index = manifest.asset_index.download.artifact(
        ArtifactRole::MinecraftMetadata,
        &format!("assets/indexes/{}.json", manifest.asset_index.id),
    )?;
    let logging = manifest
        .logging
        .map(|entry| {
            component(&entry.client.file.id)?;
            let artifact = entry.client.file.download.artifact(
                ArtifactRole::Game,
                &format!("assets/log_configs/{}", entry.client.file.id),
            )?;
            Ok::<_, io::Error>((artifact, entry.client.argument))
        })
        .transpose()?;
    let (game_arguments, jvm_arguments) = argument_vectors(
        manifest.arguments.as_ref(),
        manifest.minecraft_arguments.as_deref(),
        platform,
        &BTreeMap::new(),
    )?;
    Ok(GamePlan {
        version: manifest.id,
        java_component: manifest.java_version.component,
        java_major: manifest.java_version.major_version,
        client,
        client_mappings,
        libraries,
        natives,
        asset_index,
        asset_index_id: manifest.asset_index.id,
        logging,
        main_class: manifest.main_class,
        jvm_arguments,
        game_arguments,
    })
}

pub fn parse_launch_metadata(
    bytes: &[u8],
    reference: &VersionReference,
    platform: &Platform,
) -> io::Result<LaunchMetadata> {
    verify(bytes, &reference.sha1)?;
    let manifest: GameManifest = serde_json::from_slice(bytes)?;
    if manifest.id != reference.id {
        return Err(invalid("Minecraft metadata identity mismatch"));
    }
    let arguments = manifest.arguments.as_ref();
    let legacy = manifest.minecraft_arguments.as_deref();
    let (local_game, local_jvm) = argument_vectors(arguments, legacy, platform, &BTreeMap::new())?;
    let multiplayer = BTreeMap::from([("is_quick_play_multiplayer".to_owned(), true)]);
    let (multiplayer_game, multiplayer_jvm) =
        argument_vectors(arguments, legacy, platform, &multiplayer)?;
    Ok(LaunchMetadata {
        version: manifest.id,
        version_type: manifest.version_type,
        local_game,
        local_jvm,
        multiplayer_game,
        multiplayer_jvm,
    })
}

fn argument_vectors(
    arguments: Option<&Arguments>,
    legacy: Option<&str>,
    platform: &Platform,
    features: &BTreeMap<String, bool>,
) -> io::Result<(Vec<String>, Vec<String>)> {
    if let Some(arguments) = arguments {
        return Ok((
            resolve_args(&arguments.game, platform, features)?,
            resolve_args(&arguments.jvm, platform, features)?,
        ));
    }
    let legacy = legacy.ok_or_else(|| invalid("missing Minecraft launch arguments"))?;
    Ok((
        legacy_tokens(legacy)?,
        vec![
            "-Djava.library.path=${natives_directory}".into(),
            "-cp".into(),
            "${classpath}".into(),
        ],
    ))
}

fn resolve_libraries(
    libraries: Vec<Library>,
    platform: &Platform,
) -> io::Result<(Vec<Artifact>, Vec<NativeArchive>)> {
    let mut classpath = Vec::new();
    let mut natives = Vec::new();
    for library in libraries {
        if !rules_allow(&library.rules, platform, &BTreeMap::new())?
            || !classifier_matches(&library.name, platform)
        {
            continue;
        }
        if let Some(artifact) = library.downloads.artifact {
            classpath.push(artifact.download.artifact(
                ArtifactRole::MinecraftLibrary,
                &format!("libraries/{}", artifact.path),
            )?);
        }
        if let Some(native) = library.natives.get(platform.os.mojang()) {
            let native = native.replace("${arch}", platform.execution.legacy_width());
            // The historical Twitch OS map lists a Linux classifier which Mojang did not publish.
            if library.name == "tv.twitch:twitch-platform:5.16"
                && !library.downloads.classifiers.contains_key(&native)
            {
                continue;
            }
            let download = library
                .downloads
                .classifiers
                .get(&native)
                .ok_or_else(|| missing("required native classifier unavailable"))?;
            let artifact = download.download.artifact(
                ArtifactRole::MinecraftLibrary,
                &format!("libraries/{}", download.path),
            )?;
            natives.push(NativeArchive {
                artifact,
                excludes: library.extract.map_or_else(Vec::new, |entry| entry.exclude),
            });
        }
    }
    Ok((classpath, natives))
}

fn classifier_matches(coordinate: &str, platform: &Platform) -> bool {
    let Some(classifier) = coordinate
        .split(':')
        .nth(3)
        .filter(|s| s.starts_with("natives-"))
    else {
        return true;
    };
    let arch = if classifier.ends_with("-arm64") {
        Architecture::Arm64
    } else if classifier.ends_with("-x86") {
        Architecture::X86
    } else {
        Architecture::X64
    };
    platform.execution == arch
}

pub(super) fn resolve_args(
    entries: impl AsRef<[Argument]>,
    platform: &Platform,
    features: &BTreeMap<String, bool>,
) -> io::Result<Vec<String>> {
    let mut arguments = Vec::new();
    for entry in entries.as_ref() {
        match entry {
            Argument::Plain(value) => arguments.push(value.clone()),
            Argument::Conditional { rules, value } if rules_allow(rules, platform, features)? => {
                match value {
                    ArgumentValue::One(value) => arguments.push(value.clone()),
                    ArgumentValue::Many(values) => arguments.extend(values.iter().cloned()),
                }
            }
            Argument::Conditional { .. } => {}
        }
    }
    Ok(arguments)
}

pub(super) fn legacy_tokens(input: &str) -> io::Result<Vec<String>> {
    let mut result = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    let mut active = false;
    for char in input.chars() {
        match char {
            '"' => {
                quoted = !quoted;
                active = true;
            }
            space if space.is_ascii_whitespace() && !quoted => {
                if active {
                    result.push(std::mem::take(&mut token));
                    active = false;
                }
            }
            char => {
                token.push(char);
                active = true;
            }
        }
    }
    if quoted {
        return Err(invalid("unclosed legacy launch argument"));
    }
    if active {
        result.push(token);
    }
    Ok(result)
}

#[derive(Debug)]
pub struct AssetIndex {
    pub virtual_assets: bool,
    pub map_to_resources: bool,
    pub objects: Vec<AssetObject>,
}

#[derive(Debug)]
pub struct AssetObject {
    pub logical_name: RelativePath,
    pub artifact: Artifact,
}

pub fn parse_asset_index(bytes: &[u8]) -> io::Result<AssetIndex> {
    #[derive(Deserialize)]
    struct Index {
        #[serde(default, rename = "virtual")]
        virtual_assets: bool,
        #[serde(default)]
        map_to_resources: bool,
        objects: BTreeMap<String, Object>,
    }
    #[derive(Deserialize)]
    struct Object {
        hash: String,
        size: u64,
    }

    let index: Index = serde_json::from_slice(bytes)?;
    let objects = index
        .objects
        .into_iter()
        .map(|(name, object)| {
            let digest = Digest::new(HashAlgorithm::Sha1, &object.hash)?;
            let hash = digest.expected();
            let identity = format!("{}/{hash}", &hash[..2]);
            let url = official_url(&format!("{ASSET_ORIGIN}{identity}"), ArtifactRole::Asset)?;
            Ok(AssetObject {
                logical_name: RelativePath::new(&name)?,
                artifact: Artifact {
                    role: ArtifactRole::Asset,
                    source: url,
                    destination: RelativePath::new(&format!("assets/objects/{identity}"))?,
                    hashes: vec![digest],
                    size: Some(object.size),
                },
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(AssetIndex {
        virtual_assets: index.virtual_assets,
        map_to_resources: index.map_to_resources,
        objects,
    })
}

#[derive(Debug)]
pub struct RuntimeSelection {
    pub component: String,
    pub major: u32,
    pub platform: String,
    pub version: String,
    pub manifest: Artifact,
}

#[derive(Debug)]
pub struct RuntimePlan {
    pub selection: RuntimeSelection,
    pub files: Vec<RuntimeFile>,
    pub directories: Vec<RelativePath>,
    pub links: BTreeMap<String, String>,
    pub java: RelativePath,
}

#[derive(Debug)]
pub struct RuntimeFile {
    pub artifact: Artifact,
    pub executable: bool,
}

pub fn select_runtime(
    bytes: &[u8],
    component_id: &str,
    major: u32,
    platform: &Platform,
) -> io::Result<RuntimeSelection> {
    #[derive(Deserialize)]
    struct Release {
        manifest: Download,
        version: Version,
    }
    #[derive(Deserialize)]
    struct Version {
        name: String,
        released: String,
    }

    component(component_id)?;
    let index: BTreeMap<String, BTreeMap<String, Vec<Release>>> = serde_json::from_slice(bytes)?;
    let platform = platform.java_platform()?;
    let release = index
        .get(platform)
        .and_then(|components| components.get(component_id))
        .and_then(|releases| {
            releases
                .iter()
                .max_by_key(|release| &release.version.released)
        })
        .ok_or_else(|| missing("Mojang Java runtime unavailable"))?;
    component(&release.version.name)?;
    let runtime_major = release
        .version
        .name
        .split(['.', 'u', '-'])
        .next()
        .and_then(|value| value.parse::<u32>().ok());
    if runtime_major != Some(major) {
        return Err(invalid("Mojang runtime major mismatch"));
    }
    let digest = Digest::new(HashAlgorithm::Sha1, &release.manifest.sha1)?;
    Ok(RuntimeSelection {
        component: component_id.into(),
        major,
        platform: platform.into(),
        version: release.version.name.clone(),
        manifest: release.manifest.artifact(
            ArtifactRole::JavaMetadata,
            &format!(
                "runtimes/{component_id}/{platform}/{}/runtime-manifest.json",
                digest.expected()
            ),
        )?,
    })
}

pub fn parse_runtime(bytes: &[u8], selection: RuntimeSelection) -> io::Result<RuntimePlan> {
    #[derive(Deserialize)]
    struct Manifest {
        files: BTreeMap<String, Entry>,
    }
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "lowercase")]
    enum Entry {
        Directory,
        File {
            downloads: RuntimeDownloads,
            #[serde(default)]
            executable: bool,
        },
        Link {
            target: String,
        },
    }
    #[derive(Deserialize)]
    struct RuntimeDownloads {
        raw: Download,
    }

    let mut verifier = HashVerifier::new(&selection.manifest.hashes)?;
    verifier.update(bytes);
    if !verifier.matches() || selection.manifest.size != Some(bytes.len() as u64) {
        return Err(invalid("runtime manifest integrity check failed"));
    }
    let manifest: Manifest = serde_json::from_slice(bytes)?;
    let parent = selection
        .manifest
        .destination
        .as_str()
        .rsplit_once('/')
        .ok_or_else(|| invalid("invalid runtime manifest path"))?
        .0;
    let mut directories = Vec::new();
    let mut files = Vec::new();
    let mut file_names = Vec::new();
    let mut directory_names = Vec::new();
    let mut links = Vec::new();
    for (name, entry) in &manifest.files {
        RelativePath::new(name)?;
        match entry {
            Entry::Directory => {
                directory_names.push(name.as_str());
                directories.push(RelativePath::new(&format!("{parent}/{name}"))?);
            }
            Entry::File {
                downloads,
                executable,
            } => {
                file_names.push(name.as_str());
                files.push(RuntimeFile {
                    artifact: downloads
                        .raw
                        .artifact(ArtifactRole::Java, &format!("{parent}/{name}"))?,
                    executable: *executable,
                });
            }
            Entry::Link { target } => links.push((name.as_str(), target.as_str())),
        }
    }
    let links = resolve_runtime_links(&file_names, &directory_names, &links)?;
    let java = if selection.platform.starts_with("windows") {
        "bin/java.exe"
    } else if selection.platform.starts_with("mac-os") && !manifest.files.contains_key("bin/java") {
        "jre.bundle/Contents/Home/bin/java"
    } else {
        "bin/java"
    };
    let final_java = links.get(java).map_or(java, String::as_str);
    let executable = matches!(
        manifest.files.get(final_java),
        Some(Entry::File {
            executable: true,
            ..
        })
    ) || selection.platform.starts_with("windows")
        && file_names.contains(&final_java);
    if !executable {
        return Err(invalid("runtime Java executable missing"));
    }
    Ok(RuntimePlan {
        java: RelativePath::new(&format!("{parent}/{java}"))?,
        selection,
        files,
        directories,
        links,
    })
}

fn component(value: &str) -> io::Result<()> {
    RelativePath::new(value)?;
    if value.contains('/') {
        return Err(invalid("metadata identity is not a single component"));
    }
    Ok(())
}

fn official_url(value: &str, role: ArtifactRole) -> io::Result<Url> {
    let url = Url::parse(value).map_err(|_| invalid("invalid Mojang source URL"))?;
    if !Endpoints::production().allows(role, &url) {
        return Err(invalid("unexpected Mojang source origin"));
    }
    Ok(url)
}

fn verify(bytes: &[u8], expected: &str) -> io::Result<()> {
    let digests = [Digest::new(HashAlgorithm::Sha1, expected)?];
    let mut hash = HashVerifier::new(&digests)?;
    hash.update(bytes);
    if !hash.matches() {
        return Err(invalid("Mojang metadata integrity check failed"));
    }
    Ok(())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn missing(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, message)
}
