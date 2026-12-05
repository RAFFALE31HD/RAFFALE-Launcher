//! Adapter for the `CurseForge` Core API with confirmed project distribution permission.
//!
//! Set `PACK_CLI_CURSEFORGE_API_KEY` to a key authorized for this publishing use.
//! The credential is sent through the metadata transport as an origin-scoped header.
//! <https://docs.curseforge.com/rest-api/#authentication>

use std::env;

use launcher_core::catalog::{Digests, valid_payload_url};
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, de::DeserializeOwned};
use url::Url;

use crate::{
    bundle::PAYLOAD_LIMIT,
    endpoints::CURSEFORGE_API,
    error::{Error, Result},
    transfer::Transfer,
};

pub const API_KEY_ENV: &str = "PACK_CLI_CURSEFORGE_API_KEY";

// Get Mod Files documents the page and index limits.
// https://docs.curseforge.com/rest-api/#get-mod-files
const PAGE_SIZE: usize = 50;
const LIST_LIMIT: usize = 10_000;
const METADATA_LIMIT: usize = 2 * 1024 * 1024;
// https://docs.curseforge.com/rest-api/#hashalgo
const SHA1_ALGORITHM: u8 = 1;
const MD5_ALGORITHM: u8 = 2;

/// Exact provider identity, authorized source and byte-verified integrity evidence.
/// See the Resolved file fields in specs/010-pack-cli/data-model.md.
#[derive(Debug)]
pub struct Selection {
    pub project: u64,
    pub version: String,
    pub file: String,
    pub url: Url,
    pub size: u64,
    pub hashes: Digests,
}

/// Resolve a `CurseForge` file, whose numeric ID identifies both the release and the file.
pub async fn resolve(
    transfer: &Transfer,
    project: u64,
    minecraft: &str,
    loader: &str,
    version_pin: Option<&str>,
    file_pin: Option<&str>,
) -> Result<Selection> {
    let key = env::var(API_KEY_ENV).map_err(|_| missing_key())?;
    resolve_with_key(
        transfer,
        project,
        minecraft,
        loader,
        version_pin,
        file_pin,
        &SecretString::from(key),
    )
    .await
}

/// Supply an explicit credential for fixture resolution without mutating process state.
#[doc(hidden)]
pub async fn resolve_with_key(
    transfer: &Transfer,
    project: u64,
    minecraft: &str,
    loader: &str,
    version_pin: Option<&str>,
    file_pin: Option<&str>,
    key: &SecretString,
) -> Result<Selection> {
    if key.expose_secret().trim().is_empty() {
        return Err(missing_key());
    }

    let provider = Provider {
        transfer,
        key,
        project,
    };
    let target = Target {
        minecraft,
        loader,
        loader_id: loader_id(loader)
            .ok_or_else(|| provider.error("Select a supported CurseForge mod loader."))?,
    };
    let pins = [version_pin, file_pin].map(|value| {
        value
            .map(|raw| {
                raw.parse::<u64>()
                    .ok()
                    .filter(|id| valid_id(*id) && raw == id.to_string())
                    .ok_or_else(|| {
                        provider.error("Use a positive decimal CurseForge file ID for each pin.")
                    })
            })
            .transpose()
    });
    let [version_pin, file_pin] = pins;
    let (version_pin, file_pin) = (version_pin?, file_pin?);
    if version_pin
        .zip(file_pin)
        .is_some_and(|(version, file)| version != file)
    {
        return Err(
            provider.error("The CurseForge version and file pins must identify the same file.")
        );
    }
    if !valid_id(project) {
        return Err(provider.error("Use a positive CurseForge project ID within the API range."));
    }

    provider.check_project().await?;
    if let Some(id) = file_pin.or(version_pin) {
        return provider.verify_file(id, &target, None).await;
    }
    let listed = provider.newest_file(&target).await?;
    provider
        .verify_file(listed.id, &target, Some(&listed))
        .await
}

struct Provider<'a> {
    transfer: &'a Transfer,
    key: &'a SecretString,
    project: u64,
}

impl Provider<'_> {
    async fn check_project(&self) -> Result<()> {
        let project: Response<Project> = self.metadata(&self.url("")?).await?;
        if project.data.id != self.project {
            return Err(self.error("The CurseForge project identity does not match the request."));
        }
        if project.data.allow_mod_distribution != Some(true) {
            return Err(self.error(
                "CurseForge distribution permission is denied or unavailable for this project.",
            ));
        }
        Ok(())
    }

    async fn newest_file(&self, target: &Target<'_>) -> Result<FileMetadata> {
        let mut url = self.url("/files")?;
        url.query_pairs_mut()
            .append_pair("gameVersion", target.minecraft)
            .append_pair("modLoaderType", target.loader_id);
        let mut index = 0;
        let mut newest: Option<FileMetadata> = None;
        loop {
            let mut page_url = url.clone();
            let page_size = PAGE_SIZE.min(LIST_LIMIT - index);
            page_url
                .query_pairs_mut()
                .append_pair("index", &index.to_string())
                .append_pair("pageSize", &page_size.to_string());
            let page: Page = self.metadata(&page_url).await?;
            index = page.pagination.next(index, page.data.len(), page_size).ok_or_else(|| {
                self.error("CurseForge returned inconsistent pagination or exceeded the listing limit. Pin a file ID.")
            })?;
            for file in page.data {
                if file.mod_id != self.project || !valid_id(file.id) {
                    return Err(self.error(
                        "The CurseForge file identity does not match the requested project.",
                    ));
                }
                if !file.compatible(target) {
                    continue;
                }
                let rank = file.rank().ok_or_else(|| {
                    self.error("CurseForge returned an invalid publication date.")
                })?;
                if newest
                    .as_ref()
                    .and_then(FileMetadata::rank)
                    .is_none_or(|current| rank > current)
                {
                    newest = Some(file);
                }
            }
            if index == page.pagination.total_count {
                return newest.ok_or_else(|| {
                    self.error("No available CurseForge file matches the requested Minecraft version and loader.")
                });
            }
        }
    }

    async fn verify_file(
        &self,
        id: u64,
        target: &Target<'_>,
        listed: Option<&FileMetadata>,
    ) -> Result<Selection> {
        let exact: Response<FileMetadata> =
            self.metadata(&self.url(&format!("/files/{id}"))?).await?;
        let file = exact.data;
        if file.id != id || file.mod_id != self.project {
            return Err(
                self.error("The exact CurseForge file identity does not match the request.")
            );
        }
        if !file.compatible(target) {
            return Err(self.error("The exact CurseForge file is unavailable or incompatible with the requested Minecraft version and loader."));
        }
        let url = file
            .download_url
            .as_deref()
            .and_then(download_url)
            .ok_or_else(|| {
                self.error(
                    "CurseForge did not provide an approved public download URL for this file.",
                )
            })?;
        if file.file_length > PAYLOAD_LIMIT
            || listed.is_some_and(|value| value.file_length != file.file_length)
        {
            return Err(self.error("The CurseForge file's advertised size exceeds the publication limit or changed since listing."));
        }

        let advertised = file
            .hashes
            .iter()
            .chain(listed.into_iter().flat_map(|value| &value.hashes));
        let compute_md5 = advertised.clone().any(|hash| hash.algo == MD5_ALGORITHM);
        let (size, hashes, md5) = self
            .transfer
            .payload_with_md5(&url, file.file_length, compute_md5)
            .await
            .map_err(|_| {
                self.error("Could not verify the CurseForge payload download or advertised size.")
            })?;
        if size != file.file_length {
            return Err(self.error("The CurseForge payload size differs from the advertised size."));
        }

        for hash in advertised {
            let (observed, mismatch) = match hash.algo {
                SHA1_ALGORITHM => (
                    hashes.sha1.as_deref(),
                    "The CurseForge payload SHA-1 differs from the advertised hash.",
                ),
                MD5_ALGORITHM => (
                    md5.as_deref(),
                    "The CurseForge payload MD5 differs from the advertised hash.",
                ),
                _ => continue,
            };
            if !observed.is_some_and(|value| value.eq_ignore_ascii_case(&hash.value)) {
                return Err(self.error(mismatch));
            }
        }
        Ok(Selection {
            project: self.project,
            version: id.to_string(),
            file: id.to_string(),
            url,
            size,
            hashes,
        })
    }

    fn url(&self, suffix: &str) -> Result<Url> {
        Url::parse(&format!("{CURSEFORGE_API}v1/mods/{}{suffix}", self.project))
            .map_err(|_| self.error("Could not construct the CurseForge metadata request."))
    }

    async fn metadata<T: DeserializeOwned>(&self, url: &Url) -> Result<T> {
        let bytes = self
            .transfer
            .curseforge_metadata(url, METADATA_LIMIT, self.key)
            .await
            .map_err(|_| self.error("CurseForge metadata is unavailable. Check API access, the project or file ID, and PACK_CLI_CURSEFORGE_API_KEY."))?;
        serde_json::from_slice(&bytes)
            .map_err(|_| self.error("CurseForge returned invalid metadata."))
    }

    fn error(&self, detail: &'static str) -> Error {
        Error::entry("CurseForge", &self.project.to_string(), detail)
    }
}

fn missing_key() -> Error {
    Error::new(
        "CurseForge",
        "Set PACK_CLI_CURSEFORGE_API_KEY to a credential authorized for publishing.",
    )
}

fn valid_id(id: u64) -> bool {
    id != 0 && i32::try_from(id).is_ok()
}

fn loader_id(loader: &str) -> Option<&'static str> {
    // https://docs.curseforge.com/rest-api/#modloadertype
    match loader {
        "forge" => Some("1"),
        "fabric" => Some("4"),
        "quilt" => Some("5"),
        "neoforge" => Some("6"),
        _ => None,
    }
}

fn download_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (valid_payload_url(raw)
        && matches!(
            url.host_str(),
            Some("edge.forgecdn.net" | "mediafilez.forgecdn.net")
        )
        && url.query().is_none())
    .then_some(url)
}

struct Target<'a> {
    minecraft: &'a str,
    loader: &'a str,
    loader_id: &'static str,
}

#[derive(Deserialize)]
struct Response<T> {
    data: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    id: u64,
    allow_mod_distribution: Option<bool>,
}

#[derive(Deserialize)]
struct Page {
    data: Vec<FileMetadata>,
    pagination: Pagination,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination {
    index: usize,
    result_count: usize,
    total_count: usize,
}

impl Pagination {
    fn next(&self, index: usize, count: usize, page_size: usize) -> Option<usize> {
        let next = index.checked_add(count)?;
        (self.index == index
            && self.result_count == count
            && count <= page_size
            && next <= self.total_count
            && self.total_count <= LIST_LIMIT
            && (count > 0 || next == self.total_count))
            .then_some(next)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileMetadata {
    id: u64,
    mod_id: u64,
    is_available: bool,
    file_status: u8,
    file_date: String,
    file_length: u64,
    game_versions: Vec<String>,
    download_url: Option<String>,
    is_early_access_content: Option<bool>,
    is_server_pack: Option<bool>,
    #[serde(default)]
    hashes: Vec<FileHash>,
}

impl FileMetadata {
    fn compatible(&self, target: &Target<'_>) -> bool {
        // Approved and Released, per https://docs.curseforge.com/rest-api/#filestatus.
        self.is_available
            && matches!(self.file_status, 4 | 10)
            && self.is_early_access_content != Some(true)
            && self.is_server_pack != Some(true)
            && self.game_versions.iter().any(|tag| tag == target.minecraft)
            && self
                .game_versions
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(target.loader))
    }

    fn rank(&self) -> Option<(i64, u8, &str, u64)> {
        let (minute, second, fraction) = publication_time(&self.file_date)?;
        Some((minute, second, fraction, self.id))
    }
}

#[derive(Deserialize)]
struct FileHash {
    algo: u8,
    value: String,
}

// Normalize RFC 3339 offsets before ranking. Keep fractional seconds at the precision advertised.
fn publication_time(raw: &str) -> Option<(i64, u8, &str)> {
    let (base, suffix) = raw.split_at_checked(19)?;
    let [
        _,
        _,
        _,
        _,
        b'-',
        _,
        _,
        b'-',
        _,
        _,
        b'T' | b't',
        _,
        _,
        b':',
        _,
        _,
        b':',
        _,
        _,
    ] = base.as_bytes()
    else {
        return None;
    };
    let year = i64::from(decimal(base.get(..4)?)?);
    let month = usize::from(decimal(base.get(5..7)?)?).checked_sub(1)?;
    let day = i64::from(decimal(base.get(8..10)?)?);
    let hour = i64::from(decimal(base.get(11..13)?)?);
    let minute = i64::from(decimal(base.get(14..16)?)?);
    let second = u8::try_from(decimal(base.get(17..19)?)?).ok()?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let starts = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365];
    let start = *starts.get(month)?;
    let month_length = starts.get(month + 1)? - start + i64::from(leap && month == 1);
    if year == 0 || !(1..=month_length).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let (fraction, zone) = if let Some(tail) = suffix.strip_prefix('.') {
        let length = tail.bytes().take_while(u8::is_ascii_digit).count();
        if length == 0 {
            return None;
        }
        tail.split_at(length)
    } else {
        ("", suffix)
    };
    let offset = match zone.as_bytes() {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let hours = i64::from(decimal(zone.get(1..3)?)?);
            let minutes = i64::from(decimal(zone.get(4..6)?)?);
            if hours > 23 || minutes > 59 {
                return None;
            }
            (hours * 60 + minutes) * if *sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    let prior_year = year - 1;
    let days = 365 * prior_year + prior_year / 4 - prior_year / 100
        + prior_year / 400
        + start
        + i64::from(leap && month > 1)
        + day
        - 1;
    let utc_minute = (days * 24 + hour) * 60 + minute - offset;
    Some((utc_minute, second, fraction.trim_end_matches('0')))
}

fn decimal(raw: &str) -> Option<u16> {
    if !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}
