use std::collections::HashSet;

use serde::Deserialize;
use url::Url;

use super::endpoints::{bound_url, valid_catalog_url};
use crate::error::{CatalogIssue, ErrorCode, FormatDirection};

pub(super) const MAX_EXACT_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Loader {
    Fabric,
    Forge,
    Neoforge,
    Quilt,
}

impl Loader {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Fabric => "fabric",
            Self::Forge => "forge",
            Self::Neoforge => "neoforge",
            Self::Quilt => "quilt",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub current_version: String,
    pub minecraft_version: String,
    pub loader: Loader,
    pub manifest: Reference,
    #[serde(default, deserialize_with = "optional")]
    pub image: Option<Reference>,
    #[serde(default, deserialize_with = "optional")]
    access: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Catalog {
    pub schema_version: u64,
    pub revision: u64,
    pub packs: Vec<PackEntry>,
}

pub(super) fn optional<'de, D, T>(de: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(de).map(Some)
}

pub(super) fn check_version(
    raw: &[u8],
    invalid: ErrorCode,
    unsupported: ErrorCode,
) -> Result<(), CatalogIssue> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Header {
        schema_version: u64,
    }
    let header: Header = serde_json::from_slice(raw).map_err(|_| invalid)?;
    match header.schema_version.cmp(&1) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Less => Err(CatalogIssue::unsupported(
            unsupported,
            FormatDirection::Older,
        )),
        std::cmp::Ordering::Greater => Err(CatalogIssue::unsupported(
            unsupported,
            FormatDirection::Newer,
        )),
    }
}

pub(super) fn windows_device(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ');
    matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

pub(super) fn valid_pack_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !windows_device(id)
        && id.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

pub(super) fn valid_version(version: &str) -> bool {
    version.len() <= 64
        && version
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

pub(super) fn valid_hash(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn public_access(value: Option<&str>) -> bool {
    value.is_none_or(|access| access == "public")
}

fn display_text(value: &str, maximum: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= maximum
        && !value.chars().any(char::is_control)
}

/// Validate the public authoring format. Online callers verify authenticity first.
pub fn decode_catalog(raw: &[u8], source: &Url) -> Result<Catalog, CatalogIssue> {
    use ErrorCode::{CatalogInvalid, CatalogRestrictedContent, CatalogSchemaUnsupported};
    if !valid_catalog_url(source) {
        return Err(CatalogInvalid.into());
    }
    check_version(raw, CatalogInvalid, CatalogSchemaUnsupported)?;
    let catalog: Catalog = serde_json::from_slice(raw).map_err(|_| CatalogInvalid)?;
    if !(1..=MAX_EXACT_INTEGER).contains(&catalog.revision) || catalog.packs.len() > 128 {
        return Err(CatalogInvalid.into());
    }
    let mut ids = HashSet::new();
    for pack in &catalog.packs {
        if !public_access(pack.access.as_deref()) {
            return Err(CatalogRestrictedContent.into());
        }
        let manifest = format!("packs/{}/{}.json", pack.id, pack.current_version);
        if !valid_pack_id(&pack.id)
            || !ids.insert(&pack.id)
            || !display_text(&pack.name, 80)
            || !display_text(&pack.description, 280)
            || !valid_version(&pack.current_version)
            || !valid_version(&pack.minecraft_version)
            || !valid_hash(&pack.manifest.sha256, 64)
            || !bound_url(source, &pack.manifest.url, &manifest)
            || pack.image.as_ref().is_some_and(|image| {
                !valid_hash(&image.sha256, 64)
                    || !bound_url(source, &image.url, &format!("covers/{}.png", image.sha256))
            })
        {
            return Err(CatalogInvalid.into());
        }
    }
    Ok(catalog)
}
