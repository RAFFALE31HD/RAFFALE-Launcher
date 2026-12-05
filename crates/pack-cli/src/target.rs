//! Shared destination parsing for publication review and hosted adapters.

use std::path::Path;

use clap::ValueEnum;
use launcher_core::catalog::valid_catalog_url;
use serde::Deserialize;
use url::Url;

use crate::{
    error::{Error, Result},
    workspace::read_input,
};

const CONFIG_LIMIT: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TargetKind {
    #[value(name = "github")]
    GitHub,
    S3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    GitHub {
        owner: String,
        repository: String,
        branch: String,
        directory: String,
        catalog_url: Url,
    },
    S3 {
        bucket: String,
        region: String,
        prefix: String,
        catalog_url: Url,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GitHubConfig {
    owner: String,
    repository: String,
    branch: String,
    directory: String,
    catalog_url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct S3Config {
    bucket: String,
    region: String,
    prefix: String,
    catalog_url: String,
}

impl Target {
    pub fn load(kind: TargetKind, path: &Path) -> Result<Self> {
        let bytes = read_input(path, CONFIG_LIMIT)?;
        let config = std::str::from_utf8(&bytes)
            .map_err(|_| Error::new("target", "target configuration must be UTF-8 TOML"))?;

        match kind {
            TargetKind::GitHub => {
                let GitHubConfig {
                    owner,
                    repository,
                    branch,
                    directory,
                    catalog_url,
                } = parse(config)?;
                if !identifier(&owner, b"-")
                    || !identifier(&repository, b"-_.")
                    || !valid_branch(&branch)
                    || !relative_path(&directory)
                {
                    return Err(Error::new("target", "invalid GitHub destination fields"));
                }
                Ok(Self::GitHub {
                    owner: owner.to_ascii_lowercase(),
                    repository: repository.to_ascii_lowercase(),
                    branch,
                    directory,
                    catalog_url: serving_url(&catalog_url)?,
                })
            }
            TargetKind::S3 => {
                let S3Config {
                    bucket,
                    region,
                    prefix,
                    catalog_url,
                } = parse(config)?;
                if !identifier(&bucket, b"-.")
                    || !identifier(&region, b"-")
                    || bucket
                        .bytes()
                        .chain(region.bytes())
                        .any(|byte| byte.is_ascii_uppercase())
                    || !relative_path(&prefix)
                {
                    return Err(Error::new("target", "invalid S3 destination fields"));
                }
                Ok(Self::S3 {
                    bucket,
                    region,
                    prefix,
                    catalog_url: serving_url(&catalog_url)?,
                })
            }
        }
    }

    pub fn catalog_url(&self) -> &Url {
        match self {
            Self::GitHub { catalog_url, .. } | Self::S3 { catalog_url, .. } => catalog_url,
        }
    }

    // Field order is part of the Publication review digest contract.
    pub(crate) fn identity(&self) -> Vec<&str> {
        match self {
            Self::GitHub {
                owner,
                repository,
                branch,
                directory,
                catalog_url,
            } => vec![
                "github",
                owner,
                repository,
                branch,
                directory,
                catalog_url.as_str(),
            ],
            Self::S3 {
                bucket,
                region,
                prefix,
                catalog_url,
            } => vec!["s3", bucket, region, prefix, catalog_url.as_str()],
        }
    }
}

impl std::fmt::Display for Target {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::GitHub {
                owner,
                repository,
                branch,
                directory,
                catalog_url,
            } => {
                write!(
                    formatter,
                    "github {owner:?}/{repository:?} branch {branch:?} directory {directory:?} at {catalog_url}"
                )
            }
            Self::S3 {
                bucket,
                region,
                prefix,
                catalog_url,
            } => {
                write!(
                    formatter,
                    "s3 bucket {bucket:?} region {region:?} prefix {prefix:?} at {catalog_url}"
                )
            }
        }
    }
}

fn parse<'de, T: Deserialize<'de>>(config: &'de str) -> Result<T> {
    toml::from_str(config)
        .map_err(|_| Error::new("target", "invalid target TOML or destination fields"))
}

fn serving_url(raw: &str) -> Result<Url> {
    Url::parse(raw)
        .ok()
        .filter(valid_catalog_url)
        .ok_or_else(|| {
            Error::new(
                "target",
                "catalog_url must be an approved serving catalog URL",
            )
        })
}

fn identifier(value: &str, punctuation: &[u8]) -> bool {
    value.bytes().any(|byte| byte.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || punctuation.contains(&byte))
}

fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && relative_path(branch)
        && !branch.starts_with('-')
        && !branch.contains("..")
        && !branch.contains("@{")
        && !branch.contains(|ch: char| ch == ' ' || "~^:?*[".contains(ch))
        && !branch.ends_with('.')
        && branch != "@"
        && branch.split('/').all(|part| {
            !part.starts_with('.')
                && part
                    .rsplit_once('.')
                    .is_none_or(|(_, suffix)| suffix != "lock")
        })
}

fn relative_path(value: &str) -> bool {
    value.is_empty()
        || (!value.contains(|ch: char| ch.is_control() || ch == '\\')
            && value
                .split('/')
                .all(|part| !matches!(part, "" | "." | "..") && part.trim() == part))
}
