//! Loader metadata, integrity references, and verified installer recipes.

use std::{fmt, io, str::FromStr};

use serde::{Deserialize, Serialize};

use super::archive::RelativePath;

pub mod fabric;
pub mod forge;
pub mod neoforge;
pub mod profile;
pub mod quilt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoaderFamily {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileIdentity {
    pub family: LoaderFamily,
    pub minecraft: String,
    pub version: String,
}

impl ProfileIdentity {
    pub fn new(family: LoaderFamily, minecraft: &str, version: &str) -> io::Result<Self> {
        if !coordinate_part(minecraft) || !coordinate_part(version) {
            return Err(invalid("invalid pinned Minecraft or loader version"));
        }
        Ok(Self {
            family,
            minecraft: minecraft.into(),
            version: version.into(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MavenCoordinate {
    group: String,
    artifact: String,
    version: String,
    classifier: Option<String>,
    extension: String,
}

impl MavenCoordinate {
    pub fn path(&self) -> io::Result<RelativePath> {
        let classifier = self
            .classifier
            .as_ref()
            .map_or_else(String::new, |value| format!("-{value}"));
        RelativePath::new(&format!(
            "{}/{}/{}/{}-{}{classifier}.{}",
            self.group.replace('.', "/"),
            self.artifact,
            self.version,
            self.artifact,
            self.version,
            self.extension
        ))
    }

    pub fn classifier(&self) -> Option<&str> {
        self.classifier.as_deref()
    }

    pub fn with_classifier(&self, classifier: &str) -> io::Result<Self> {
        if !coordinate_part(classifier) {
            return Err(invalid("invalid Maven classifier"));
        }
        let mut coordinate = self.clone();
        coordinate.classifier = Some(classifier.to_owned());
        Ok(coordinate)
    }
}

impl FromStr for MavenCoordinate {
    type Err = io::Error;

    fn from_str(input: &str) -> io::Result<Self> {
        let (identity, extension) = input.split_once('@').unwrap_or((input, "jar"));
        let mut parts = identity.split(':');
        let group = parts
            .next()
            .filter(|group| group.split('.').all(coordinate_part));
        let artifact = parts.next().filter(|part| coordinate_part(part));
        let version = parts.next().filter(|part| coordinate_part(part));
        let classifier = parts.next();
        if let (Some(group), Some(artifact), Some(version)) = (group, artifact, version)
            && parts.next().is_none()
            && classifier.is_none_or(coordinate_part)
            && coordinate_part(extension)
        {
            return Ok(Self {
                group: group.to_owned(),
                artifact: artifact.to_owned(),
                version: version.to_owned(),
                classifier: classifier.map(str::to_owned),
                extension: extension.to_owned(),
            });
        }
        Err(invalid("invalid Maven coordinate"))
    }
}

impl TryFrom<String> for MavenCoordinate {
    type Error = io::Error;

    fn try_from(value: String) -> io::Result<Self> {
        value.parse()
    }
}

impl From<MavenCoordinate> for String {
    fn from(value: MavenCoordinate) -> Self {
        value.to_string()
    }
}

impl fmt::Display for MavenCoordinate {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}:{}:{}", self.group, self.artifact, self.version)?;
        if let Some(classifier) = &self.classifier {
            write!(out, ":{classifier}")?;
        }
        if self.extension != "jar" {
            write!(out, "@{}", self.extension)?;
        }
        Ok(())
    }
}

fn coordinate_part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && !value.ends_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'))
}

pub(super) fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
