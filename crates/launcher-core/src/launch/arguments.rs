//! Assemble a transient game command from the verified installation and account.

use std::{
    borrow::Cow,
    env,
    net::IpAddr,
    path::{Path, PathBuf},
};

use secrecy::{ExposeSecret as _, SecretString};

use super::error::LaunchError;
use crate::{
    catalog::ServerAddress,
    error::ErrorCode,
    install::{
        archive::RelativePath,
        coordination::instance_directory,
        launch::{LaunchHandoff, expand_with},
        mojang::LaunchMetadata,
        storage::Storage,
    },
};

pub struct LaunchIdentity<'a> {
    pub player_name: &'a str,
    pub uuid: &'a str,
    pub minecraft_access_token: &'a SecretString,
    pub client_id: Option<&'a str>,
    pub xuid: Option<&'a str>,
}

pub struct LaunchInput<'a> {
    pub handoff: &'a LaunchHandoff,
    pub metadata: &'a LaunchMetadata,
    pub data_root: &'a Path,
    pub instance: &'a RelativePath,
    /// Effective maximum already validated against Settings bounds.
    pub max_memory_mib: u32,
    pub identity: LaunchIdentity<'a>,
    /// The pinned installed server, when the account authorizes online play.
    pub server: Option<&'a ServerAddress>,
}

/// Contains the expanded Minecraft credential if the installed profile uses it.
pub struct LaunchCommand {
    pub executable: PathBuf,
    pub working_directory: PathBuf,
    pub temporary_directory: PathBuf,
    pub jvm: Vec<String>,
    pub main_class: String,
    pub game: Vec<String>,
}

impl std::fmt::Debug for LaunchIdentity<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchIdentity").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for LaunchInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchInput").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for LaunchCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchCommand").finish_non_exhaustive()
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "assemble the checked command without exposing intermediate credentials"
)]
pub fn build_command(input: LaunchInput<'_>) -> Result<LaunchCommand, LaunchError> {
    let LaunchInput {
        handoff,
        metadata,
        data_root,
        instance,
        max_memory_mib,
        identity,
        server,
    } = input;
    if max_memory_mib == 0 || handoff.classpath.is_empty() {
        return Err(configuration());
    }
    if handoff.minecraft != metadata.version {
        return Err(ErrorCode::InstallMetadataInvalid.into());
    }
    if !valid_main_class(&handoff.main_class) {
        return Err(configuration());
    }
    let join = server
        .map(|server| Join::new(metadata, server))
        .transpose()?;
    let multiplayer = matches!(join, Some(Join::QuickPlay(_)));
    let (jvm_template, game_template) = launch_templates(handoff, metadata, multiplayer)?;

    let storage = Storage::new(data_root).map_err(|_| integrity())?;
    let instance_path = instance_directory(instance).map_err(|_| configuration())?;
    let executable = installed_path(&storage, &handoff.java, Path::is_file)?;
    let working_directory = installed_directory(&storage, &relative(&instance_path)?)?;
    let classpath = handoff
        .classpath
        .iter()
        .map(|path| installed_path(&storage, path, Path::is_file))
        .collect::<Result<Vec<_>, _>>()?;
    let classpath = join_paths(&classpath)?;
    let library_directory = installed_directory(&storage, &relative("libraries")?)?;
    let assets_root = installed_directory(&storage, &relative("assets")?)?;
    let asset_index = relative(&format!("assets/indexes/{}.json", handoff.asset_index))?;
    installed_path(&storage, &asset_index, Path::is_file)?;
    let native_prefix = format!("{instance_path}/game-natives/");
    let native_directories = handoff
        .native_directories
        .iter()
        .map(|path| {
            if !path.as_str().starts_with(&native_prefix) {
                return Err(integrity());
            }
            installed_directory(&storage, path)
        })
        .collect::<Result<Vec<_>, _>>()?;

    let temp = format!("install-work/launch/{instance}/tmp");
    let temporary_directory = scratch_directory(&storage, &temp)?;
    let values = Values {
        handoff,
        metadata,
        classpath: &classpath,
        library_directory: &library_directory,
        assets_root: &assets_root,
        working_directory: &working_directory,
    };
    let mut jvm = vec![
        format!("-Xmx{max_memory_mib}m"),
        format!("-Djava.io.tmpdir={}", path_text(&temporary_directory)?),
    ];
    let max_bytes = u64::from(max_memory_mib) * 1024 * 1024;
    let mut initial_bytes = max_bytes / 4;
    for argument in jvm_template {
        if argument.starts_with("-Xmx") || argument.starts_with("-XX:MaxHeapSize=") {
            continue;
        }
        if let Some(size) = argument
            .strip_prefix("-Xms")
            .or_else(|| argument.strip_prefix("-XX:InitialHeapSize="))
        {
            if let Some(bytes) = heap_bytes(size) {
                initial_bytes = bytes.min(max_bytes);
            }
            continue;
        }
        let argument = match native_property(argument, &storage, &temp, &native_directories)? {
            Some(argument) => argument,
            None => {
                if let Some(name) = argument.strip_prefix("-XX:HeapDumpPath=") {
                    let name = relative(name)?;
                    if name.as_str().contains('/') {
                        return Err(configuration());
                    }
                    let path = storage
                        .path(&relative(&format!("{temp}/{name}"))?)
                        .map_err(|_| integrity())?;
                    format!("-XX:HeapDumpPath={}", path_text(&path)?)
                } else {
                    expand_with(argument, |key| values.resolve(key), configuration)?
                }
            }
        };
        if argument.starts_with('@') || argument.contains('\0') {
            return Err(configuration());
        }
        jvm.push(argument);
    }
    let initial_mib = initial_bytes.div_ceil(1024 * 1024);
    jvm.insert(1, format!("-Xms{initial_mib}m"));

    if let Some((path, argument)) = &handoff.logging {
        let path = installed_path(&storage, path, Path::is_file)?;
        let value = path_text(&path)?;
        jvm.push(expand_with(
            argument,
            |key| (key == "path").then_some(value).ok_or_else(configuration),
            configuration,
        )?);
    }

    let mut game = Vec::new();
    let mut template = game_template.into_iter().peekable();
    let mut inserted_join = false;
    let omit_xuid = identity.xuid.is_none() && supports_xuid_omission(handoff);
    while let Some(argument) = template.next() {
        if omit_xuid {
            if argument == "--xuid=${auth_xuid}" {
                continue;
            }
            if argument == "--xuid"
                && template
                    .next_if(|value| value.as_str() == "${auth_xuid}")
                    .is_some()
            {
                continue;
            }
        }
        let (name, inline) = argument
            .split_once('=')
            .map_or((argument.as_str(), false), |(name, _)| (name, true));
        if is_join_option(name) {
            if !inline {
                template
                    .next_if(|value| !value.starts_with("--"))
                    .ok_or_else(configuration)?;
            }
            if name == "--quickPlayMultiplayer" && multiplayer && !inserted_join {
                join.as_ref()
                    .expect("multiplayer has a join")
                    .append(&mut game);
                inserted_join = true;
            }
            continue;
        }
        let argument = expand_with(
            argument,
            |key| game_value(key, &identity, &values, &storage),
            configuration,
        )?;
        if argument.contains('\0') {
            return Err(configuration());
        }
        game.push(argument);
    }
    if let Some(join) = join.filter(|_| !inserted_join) {
        join.append(&mut game);
    }

    Ok(LaunchCommand {
        executable,
        working_directory,
        temporary_directory,
        jvm,
        main_class: handoff.main_class.clone(),
        game,
    })
}

fn launch_templates<'a>(
    handoff: &'a LaunchHandoff,
    metadata: &'a LaunchMetadata,
    multiplayer: bool,
) -> Result<(Vec<&'a str>, Vec<&'a String>), LaunchError> {
    let jvm_suffix = handoff
        .jvm
        .strip_prefix(metadata.local_jvm.as_slice())
        .ok_or(ErrorCode::InstallMetadataInvalid)?;
    let jvm = if multiplayer {
        &metadata.multiplayer_jvm
    } else {
        &metadata.local_jvm
    };
    let jvm = jvm.iter().chain(jvm_suffix).map(String::as_str).collect();
    let game = if let Some(suffix) = handoff.game.strip_prefix(metadata.local_game.as_slice()) {
        let game = if multiplayer {
            &metadata.multiplayer_game
        } else {
            &metadata.local_game
        };
        game.iter().chain(suffix).collect()
    } else if handoff.loader_version_id.is_some()
        && metadata.local_game == metadata.multiplayer_game
    {
        // Legacy loader profiles replace the inherited game vector.
        handoff.game.iter().collect()
    } else {
        return Err(ErrorCode::InstallMetadataInvalid.into());
    };
    Ok((jvm, game))
}

struct Values<'a> {
    handoff: &'a LaunchHandoff,
    metadata: &'a LaunchMetadata,
    classpath: &'a str,
    library_directory: &'a Path,
    assets_root: &'a Path,
    working_directory: &'a Path,
}

impl Values<'_> {
    fn resolve(&self, key: &str) -> Result<&str, LaunchError> {
        match key {
            "classpath" => Ok(self.classpath),
            "classpath_separator" => Ok(if cfg!(windows) { ";" } else { ":" }),
            "library_directory" => path_text(self.library_directory),
            "assets_root" => path_text(self.assets_root),
            "assets_index_name" => Ok(&self.handoff.asset_index),
            "game_directory" => path_text(self.working_directory),
            "version_name" => Ok(self
                .handoff
                .loader_version_id
                .as_deref()
                .unwrap_or(&self.handoff.minecraft)),
            "version_type" => self
                .metadata
                .version_type
                .as_deref()
                .ok_or_else(configuration),
            "launcher_name" => Ok("RAFFALE"),
            "launcher_version" => Ok(env!("CARGO_PKG_VERSION")),
            _ => Err(configuration()),
        }
    }
}

fn game_value<'a>(
    key: &str,
    identity: &'a LaunchIdentity<'_>,
    values: &'a Values<'_>,
    storage: &Storage,
) -> Result<Cow<'a, str>, LaunchError> {
    let player = |value: &str| !value.is_empty() && !value.contains(['\0', '\r', '\n']);
    let verified = |value: Option<&'a str>, error: ErrorCode| {
        value
            .filter(|value| player(value))
            .ok_or_else(|| LaunchError::from(error))
    };
    let result = match key {
        "auth_player_name" => verified(
            Some(identity.player_name),
            ErrorCode::ReauthenticationRequired,
        )?,
        "auth_uuid" => verified(Some(identity.uuid), ErrorCode::ReauthenticationRequired)?,
        "auth_access_token" => verified(
            Some(identity.minecraft_access_token.expose_secret()),
            ErrorCode::ReauthenticationRequired,
        )?,
        "auth_session" => {
            let access = verified(
                Some(identity.minecraft_access_token.expose_secret()),
                ErrorCode::ReauthenticationRequired,
            )?;
            let uuid = verified(Some(identity.uuid), ErrorCode::ReauthenticationRequired)?;
            return Ok(Cow::Owned(format!("token:{access}:{uuid}")));
        }
        "clientid" => verified(identity.client_id, ErrorCode::ClientIdMissing)?,
        "auth_xuid" => verified(identity.xuid, ErrorCode::LaunchXuidUnavailable)?,
        "user_type" => "msa",
        "user_properties" => "{}",
        "game_assets" => {
            let virtual_assets =
                relative(&format!("assets/virtual/{}", values.handoff.asset_index))?;
            let path = installed_directory(storage, &virtual_assets)?;
            return Ok(Cow::Owned(path_text(&path)?.to_owned()));
        }
        _ => values.resolve(key)?,
    };
    Ok(Cow::Borrowed(result))
}

fn native_property(
    argument: &str,
    storage: &Storage,
    temporary: &str,
    installed: &[PathBuf],
) -> Result<Option<String>, LaunchError> {
    let Some((key, template)) = argument.split_once('=') else {
        return Ok(None);
    };
    let (subdirectory, suffix) = match key {
        "-Djava.library.path" => ("java", "/java"),
        "-Djna.tmpdir" => ("jna", "/jna"),
        "-Dorg.lwjgl.system.SharedLibraryExtractPath" => ("lwjgl", "/lwjgl"),
        "-Dio.netty.native.workdir" => ("netty", "/netty"),
        _ => return Ok(None),
    };
    let Some(rest) = template.strip_prefix("${natives_directory}") else {
        return Err(configuration());
    };
    if !rest.is_empty() && rest != suffix {
        return Err(configuration());
    }
    let path = if key == "-Djava.library.path" && !installed.is_empty() && rest.is_empty() {
        join_paths(installed)?
    } else {
        let scratch = scratch_directory(storage, &format!("{temporary}/natives/{subdirectory}"))?;
        if key == "-Djava.library.path" {
            let mut directories = installed.to_vec();
            directories.push(scratch);
            join_paths(&directories)?
        } else {
            path_text(&scratch)?.to_owned()
        }
    };
    Ok(Some(format!("{key}={path}")))
}

fn heap_bytes(value: &str) -> Option<u64> {
    let (value, multiplier) = match value.as_bytes().last()?.to_ascii_lowercase() {
        b'k' => (value.get(..value.len() - 1)?, 1024),
        b'm' => (value.get(..value.len() - 1)?, 1024 * 1024),
        b'g' => (value.get(..value.len() - 1)?, 1024 * 1024 * 1024),
        _ => (value, 1),
    };
    value
        .parse::<u64>()
        .ok()?
        .checked_mul(multiplier)
        .filter(|size| *size > 0)
}

fn installed_path(
    storage: &Storage,
    path: &RelativePath,
    check: impl FnOnce(&Path) -> bool,
) -> Result<PathBuf, LaunchError> {
    let path = storage.path(path).map_err(|_| integrity())?;
    if !check(&path) {
        return Err(integrity());
    }
    Ok(path)
}

fn installed_directory(storage: &Storage, path: &RelativePath) -> Result<PathBuf, LaunchError> {
    let path = storage.directory(path).map_err(|_| integrity())?;
    if !path.is_dir() {
        return Err(integrity());
    }
    Ok(path)
}

fn scratch_directory(storage: &Storage, path: &str) -> Result<PathBuf, LaunchError> {
    storage
        .prepare(&relative(&format!("{path}/.directory"))?)
        .map_err(|_| integrity())?;
    installed_directory(storage, &relative(path)?)
}

fn relative(path: &str) -> Result<RelativePath, LaunchError> {
    RelativePath::new(path).map_err(|_| configuration())
}

fn join_paths(paths: &[PathBuf]) -> Result<String, LaunchError> {
    if cfg!(windows)
        && paths
            .iter()
            .any(|path| path.to_string_lossy().contains(';'))
    {
        return Err(configuration());
    }
    env::join_paths(paths)
        .map_err(|_| configuration())?
        .into_string()
        .map_err(|_| configuration())
}

fn path_text(path: &Path) -> Result<&str, LaunchError> {
    path.to_str().ok_or_else(configuration)
}

fn valid_main_class(class: &str) -> bool {
    class.split('.').all(|part| {
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '_' | '$'))
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
    })
}

enum Join {
    QuickPlay(String),
    Legacy { host: String, port: Option<u16> },
}

impl Join {
    fn new(metadata: &LaunchMetadata, server: &ServerAddress) -> Result<Self, LaunchError> {
        let host = server.host.as_str();
        let ip = host.parse::<IpAddr>();
        if server.port == Some(0) || (ip.is_err() && !valid_host(host)) {
            return Err(configuration());
        }
        let supported_by_metadata = metadata.multiplayer_game.iter().any(|argument| {
            argument == "--quickPlayMultiplayer" || argument.starts_with("--quickPlayMultiplayer=")
        });
        let quick_play = stable_quick_play(metadata)
            .or_else(|| supported_by_metadata.then_some(true))
            .ok_or_else(configuration)?;
        if quick_play {
            let address = match (ip, server.port) {
                (Ok(IpAddr::V6(_)), Some(port)) => format!("[{host}]:{port}"),
                (_, Some(port)) => format!("{host}:{port}"),
                (_, None) => host.to_owned(),
            };
            Ok(Self::QuickPlay(address))
        } else {
            Ok(Self::Legacy {
                host: host.to_owned(),
                port: server.port,
            })
        }
    }

    fn append(&self, game: &mut Vec<String>) {
        match self {
            Self::QuickPlay(address) => {
                game.extend(["--quickPlayMultiplayer".into(), address.clone()]);
            }
            Self::Legacy { host, port } => {
                game.extend(["--server".into(), host.clone()]);
                if let Some(port) = port {
                    game.extend(["--port".into(), port.to_string()]);
                }
            }
        }
    }
}

fn stable_quick_play(metadata: &LaunchMetadata) -> Option<bool> {
    if metadata.version_type.as_deref() != Some("release") {
        return None;
    }
    let version: Vec<u32> = metadata
        .version
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match version.as_slice() {
        [1, minor] | [1, minor, _] => Some(*minor >= 20),
        [year, _] | [year, _, _] if *year >= 26 => Some(true),
        _ => None,
    }
}

// The pinned client entry points default an omitted --xuid to an empty Optional.
// Loader overlays are qualified individually. See spec 006 validation.
fn supports_xuid_omission(handoff: &LaunchHandoff) -> bool {
    matches!(
        (
            handoff.minecraft.as_str(),
            handoff.loader_version_id.as_deref()
        ),
        ("1.20.1" | "1.21.1" | "26.3", None)
            | ("1.20.1", Some("quilt-loader-0.28.1-1.20.1"))
            | (
                "1.21.1",
                Some("fabric-loader-0.20.1-1.21.1" | "1.21.1-forge-52.1.20" | "neoforge-21.1.172")
            )
            | ("26.3", Some("fabric-loader-0.20.1-26.3"))
    )
}

fn is_join_option(name: &str) -> bool {
    matches!(
        name,
        "--server"
            | "--port"
            | "--quickPlayMultiplayer"
            | "--quickPlaySingleplayer"
            | "--quickPlayRealms"
            | "--quickPlayPath"
    )
}

// Accept the same DNS labels as the pinned manifest's server validation.
fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn configuration() -> LaunchError {
    ErrorCode::LaunchConfigurationInvalid.into()
}

fn integrity() -> LaunchError {
    ErrorCode::InstallIntegrityFailed.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_play_starts_at_stable_1_20() {
        for (version, supports_quick_play) in [("1.19.4", false), ("1.20", true)] {
            let metadata = LaunchMetadata {
                version: version.into(),
                version_type: Some("release".into()),
                local_game: Vec::new(),
                local_jvm: Vec::new(),
                multiplayer_game: Vec::new(),
                multiplayer_jvm: Vec::new(),
            };
            assert_eq!(stable_quick_play(&metadata), Some(supports_quick_play));
        }
    }
}
