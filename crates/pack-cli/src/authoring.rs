use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use launcher_core::catalog::{
    Loader, Side, valid_destination, valid_pack_id, valid_payload_url, valid_version,
};
use serde::Deserialize;
use url::Url;

use crate::{
    error::{Error, Result},
    workspace::read_input,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackDescription {
    pub schema_version: u64,
    pub pack_id: String,
    pub release_version: String,
    pub minecraft_version: String,
    pub loader: Loader,
    pub loader_version: String,
    pub name: String,
    pub description: String,
    pub cover: Option<LocalSource>,
    pub mrpack: Option<PathBuf>,
    pub override_redistribution_evidence: Option<String>,
    #[serde(default)]
    pub files: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalSource {
    pub local: PathBuf,
    pub redistribution_evidence: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub destination: String,
    pub local: Option<PathBuf>,
    pub url: Option<String>,
    #[serde(default)]
    pub mirrors: Vec<String>,
    pub modrinth: Option<String>,
    pub curseforge: Option<u64>,
    pub version_pin: Option<String>,
    pub file_pin: Option<String>,
    pub size: Option<u64>,
    pub sha512: Option<String>,
    pub side: Option<Side>,
    #[serde(default)]
    pub optional: bool,
    pub default_enabled: Option<bool>,
    pub force_overwrite: Option<bool>,
    access: Option<toml::Value>,
    pub redistribution_evidence: Option<String>,
}

pub const MAX_FILES: usize = 8192;
const MAX_SOURCE_MIRRORS: usize = 4;

impl PackDescription {
    pub fn load(path: &Path) -> Result<(Self, String)> {
        let bytes = read_input(path, crate::bundle::MANIFEST_LIMIT)?;
        let raw = std::str::from_utf8(&bytes)
            .map_err(|_| Error::new("Build", "The pack TOML must use UTF-8."))?;
        let pack: Self = toml::from_str(raw).map_err(|_| {
            Error::new(
                "Build",
                "Invalid pack TOML. Check the documented fields and types.",
            )
        })?;
        pack.validate()?;
        Ok((pack, crate::bundle::sha256(&bytes)))
    }

    fn validate(&self) -> Result<()> {
        if self.files.iter().any(|entry| entry.access.is_some()) {
            return Err(Error::new(
                "Build",
                "Restricted publishing is unavailable until feature 007 is configured.",
            ));
        }
        if self.schema_version != 1
            || !valid_pack_id(&self.pack_id)
            || [
                &self.release_version,
                &self.minecraft_version,
                &self.loader_version,
            ]
            .into_iter()
            .any(|value| !valid_version(value))
        {
            return Err(Error::new(
                "Build",
                "Invalid schema or pack, release, Minecraft or loader identifier.",
            ));
        }
        if self.files.len() > MAX_FILES {
            return Err(Error::new(
                "Build",
                "Pack exceeds the manifest inventory limit.",
            ));
        }
        if let Some(cover) = &self.cover {
            require_distribution(Some(&cover.redistribution_evidence), "cover")?;
        }
        validate_entries(&self.files)
    }
}

pub fn validate_entries(entries: &[Entry]) -> Result<()> {
    let mut destinations = BTreeSet::new();
    for entry in entries {
        entry.validate()?;
        if !destinations.insert(entry.destination.to_ascii_lowercase()) {
            return Err(Error::entry(
                "Build",
                &entry.destination,
                "Duplicate destination.",
            ));
        }
    }
    for destination in &destinations {
        if destination
            .match_indices('/')
            .any(|(offset, _)| destinations.contains(&destination[..offset]))
        {
            return Err(Error::entry(
                "Build",
                destination,
                "Destination conflicts with a file in its parent path.",
            ));
        }
    }
    Ok(())
}

impl Entry {
    fn validate(&self) -> Result<()> {
        if !valid_destination(&self.destination) {
            return Err(Error::new(
                "Build",
                "An entry has an invalid or reserved destination.",
            ));
        }
        let error = |why| Error::entry("Build", &self.destination, why);
        let sources = [
            self.local.is_some(),
            self.url.is_some(),
            self.modrinth.is_some(),
            self.curseforge.is_some(),
        ];
        if sources.into_iter().filter(|chosen| *chosen).count() != 1 {
            return Err(error(
                "Choose exactly one of local, url, modrinth or curseforge.",
            ));
        }
        let provider = self.modrinth.is_some() || self.curseforge.is_some();
        if (self.modrinth.as_ref().is_some_and(|id| !valid_version(id)))
            || self.curseforge == Some(0)
            || [&self.version_pin, &self.file_pin]
                .into_iter()
                .flatten()
                .any(|pin| !provider || !valid_version(pin))
        {
            return Err(error("Invalid provider identifier or pin."));
        }
        if self.optional != self.default_enabled.is_some()
            || self.force_overwrite == Some(true)
                && !self.destination.to_ascii_lowercase().starts_with("config/")
        {
            return Err(error("Invalid optional or overwrite policy."));
        }
        if self
            .sha512
            .as_ref()
            .is_some_and(|hash| hash.len() != 128 || !hash.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(error("Invalid expected SHA-512."));
        }
        if self.mirrors.len() >= MAX_SOURCE_MIRRORS
            || !self.mirrors.is_empty() && self.url.is_none()
        {
            return Err(error(
                "Mirrors are only allowed for direct sources within the manifest limit.",
            ));
        }
        if self.local.is_some() {
            require_distribution(self.redistribution_evidence.as_deref(), &self.destination)?;
        }
        for raw in self.url.iter().chain(self.mirrors.iter()) {
            if !valid_payload_url(raw) {
                return Err(error(
                    "The download URL is outside the approved payload origins.",
                ));
            }
            let url = Url::parse(raw).map_err(|_| error("Invalid download URL."))?;
            authorize_public_source(&url, &self.destination)?;
            if matches!(
                url.host_str(),
                Some("edge.forgecdn.net" | "mediafilez.forgecdn.net")
            ) {
                require_distribution(self.redistribution_evidence.as_deref(), &self.destination)?;
            }
        }
        Ok(())
    }
}

pub fn authorize_public_source(url: &Url, destination: &str) -> Result<()> {
    let sensitive = url.query_pairs().any(|(key, _)| {
        let key = key.to_ascii_lowercase();
        [
            "token",
            "signature",
            "credential",
            "secret",
            "password",
            "key",
            "auth",
            "policy",
        ]
        .iter()
        .any(|part| key.contains(part))
            || matches!(key.as_str(), "sig" | "expires")
    });
    if sensitive {
        return Err(Error::entry(
            "Build",
            destination,
            "Use a public URL without credential or private access parameters.",
        ));
    }
    Ok(())
}

pub fn require_distribution(evidence: Option<&str>, destination: &str) -> Result<()> {
    if evidence.is_none_or(|value| value.trim().is_empty()) {
        return Err(Error::entry(
            "Build",
            destination,
            "Record redistribution permission for this source.",
        ));
    }
    Ok(())
}
