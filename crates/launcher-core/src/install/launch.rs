//! Credential-free handoff to the game launch feature.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read as _},
};

use serde::{Deserialize, Serialize};

use super::{
    archive::RelativePath,
    loaders::profile::Profile,
    model::{ArtifactRole, HashAlgorithm, HashVerifier},
    mojang::{GamePlan, LaunchMetadata, VersionReference, parse_launch_metadata},
    resolve::Recipe,
    storage::Storage,
};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LaunchHandoff {
    pub java: RelativePath,
    pub minecraft: String,
    pub loader_version_id: Option<String>,
    pub main_class: String,
    pub classpath: Vec<RelativePath>,
    pub native_directories: Vec<RelativePath>,
    pub asset_index: String,
    pub jvm: Vec<String>,
    pub game: Vec<String>,
    pub logging: Option<(RelativePath, String)>,
}

/// Recover dynamic argument rules from a verified recipe without changing its generation.
/// The caller verifies the ready inventory before using the returned metadata.
pub fn verified_launch_metadata(storage: &Storage, recipe: &Recipe) -> io::Result<LaunchMetadata> {
    // Same bound as the installation JSON reader.
    const JSON_LIMIT: u64 = 32 * 1024 * 1024;
    let minecraft = &recipe.target.minecraft;
    let destination = RelativePath::new(&format!("versions/{minecraft}/{minecraft}.json"))?;
    let artifact = recipe
        .artifacts
        .iter()
        .find(|artifact| {
            artifact.role == ArtifactRole::MinecraftMetadata && artifact.destination == destination
        })
        .ok_or_else(missing_metadata)?;
    let sha1 = artifact
        .hashes
        .iter()
        .find(|digest| digest.algorithm() == HashAlgorithm::Sha1)
        .ok_or_else(missing_metadata)?;
    let path = storage.path(&destination)?;
    if !path.is_file() {
        return Err(missing_metadata());
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(JSON_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > JSON_LIMIT
        || artifact.size.is_some_and(|size| size != bytes.len() as u64)
    {
        return Err(missing_metadata());
    }
    let mut verifier = HashVerifier::new(&artifact.hashes)?;
    verifier.update(&bytes);
    if !verifier.matches() {
        return Err(missing_metadata());
    }
    let reference = VersionReference {
        id: minecraft.clone(),
        url: artifact.source.to_string(),
        sha1: sha1.expected().to_owned(),
    };
    parse_launch_metadata(&bytes, &reference, &recipe.target.platform)
}

fn missing_metadata() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid installed launch metadata",
    )
}

impl LaunchHandoff {
    pub fn from_game(game: &GamePlan, java: RelativePath) -> Self {
        let mut classpath: Vec<_> = game
            .libraries
            .iter()
            .map(|entry| entry.destination.clone())
            .collect();
        classpath.push(game.client.destination.clone());
        Self {
            java,
            minecraft: game.version.clone(),
            loader_version_id: None,
            main_class: game.main_class.clone(),
            classpath,
            native_directories: Vec::new(),
            asset_index: game.asset_index_id.clone(),
            jvm: game.jvm_arguments.clone(),
            game: game.game_arguments.clone(),
            logging: game
                .logging
                .as_ref()
                .map(|(artifact, argument)| (artifact.destination.clone(), argument.clone())),
        }
    }

    pub fn apply_loader(&mut self, profile: &Profile) -> io::Result<()> {
        if self.minecraft != profile.minecraft {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "loader belongs to another game version",
            ));
        }
        self.loader_version_id = Some(profile.id.clone());
        self.main_class.clone_from(&profile.main_class);
        self.jvm.extend(profile.jvm_arguments.iter().cloned());
        if profile.replace_game_arguments {
            self.game.clone_from(&profile.game_arguments);
        } else {
            self.game.extend(profile.game_arguments.iter().cloned());
        }
        let mut libraries: Vec<_> = profile
            .libraries
            .iter()
            .map(|entry| entry.destination.clone())
            .collect();
        libraries.extend(
            self.classpath
                .iter()
                .filter(|base| {
                    !profile.libraries.iter().any(|child| {
                        maven_slot(base)
                            .is_some_and(|slot| Some(slot) == maven_slot(&child.destination))
                    })
                })
                .cloned(),
        );
        self.classpath = libraries;
        Ok(())
    }

    /// Build an argument vector without executing Java or invoking a command shell.
    pub fn arguments(&self, values: &BTreeMap<String, String>) -> io::Result<Vec<String>> {
        let mut result = Vec::with_capacity(self.jvm.len() + self.game.len() + 2);
        for argument in &self.jvm {
            result.push(expand(argument, values)?);
        }
        if let Some((_, argument)) = &self.logging {
            result.push(expand(argument, values)?);
        }
        result.push(self.main_class.clone());
        for argument in &self.game {
            result.push(expand(argument, values)?);
        }
        Ok(result)
    }
}

fn maven_slot(path: &RelativePath) -> Option<(&str, &str)> {
    let coordinates = path.as_str().strip_prefix("libraries/")?;
    let (version_path, file) = coordinates.rsplit_once('/')?;
    let (artifact_path, version) = version_path.rsplit_once('/')?;
    let (_, artifact) = artifact_path.rsplit_once('/')?;
    let suffix = file
        .strip_prefix(artifact)?
        .strip_prefix('-')?
        .strip_prefix(version)?;
    Some((artifact_path, suffix))
}

fn expand(argument: &str, values: &BTreeMap<String, String>) -> io::Result<String> {
    expand_with(
        argument,
        |key| values.get(key).ok_or_else(unresolved),
        unresolved,
    )
}

pub(crate) fn expand_with<T: AsRef<str>, E>(
    argument: &str,
    mut resolve: impl FnMut(&str) -> Result<T, E>,
    malformed: impl Fn() -> E,
) -> Result<String, E> {
    let mut result = String::new();
    let mut remainder = argument;
    while let Some((before, after)) = remainder.split_once("${") {
        result.push_str(before);
        let (key, next) = after.split_once('}').ok_or_else(&malformed)?;
        result.push_str(resolve(key)?.as_ref());
        remainder = next;
    }
    result.push_str(remainder);
    Ok(result)
}

fn unresolved() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "missing or invalid launch placeholder",
    )
}
