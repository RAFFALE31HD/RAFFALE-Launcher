//! Credential-free handoff to the game launch feature.

use std::{collections::BTreeMap, io};

use serde::{Deserialize, Serialize};

use super::{archive::RelativePath, loaders::profile::Profile, mojang::GamePlan};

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
    let mut result = String::new();
    let mut remainder = argument;
    while let Some((before, after)) = remainder.split_once("${") {
        result.push_str(before);
        let (key, next) = after.split_once('}').ok_or_else(unresolved)?;
        result.push_str(values.get(key).ok_or_else(unresolved)?);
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
