//! Offline Modrinth v1 import under the Feature 003 publication contract.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    fmt,
    fs::File,
    io::{self, BufReader, Read as _, Seek as _, SeekFrom, Write},
    path::Path,
};

use launcher_core::{
    catalog::{Loader, Side, valid_destination, valid_payload_url, valid_version},
    install::archive::{ArchiveLimits, RelativePath},
};
use serde::{Deserialize, Deserializer};
use sha2::{Digest as _, Sha512};
use url::Url;
use zip::{CompressionMethod, ZipArchive};

use crate::{
    authoring::{MAX_FILES, authorize_public_source},
    bundle::{MANIFEST_LIMIT, PAYLOAD_LIMIT},
    error::{Error, Result},
    transfer::hex,
    workspace::open_input,
};

const STAGE: &str = "Import";
const INDEX: &str = "modrinth.index.json";
// Ordered download limit from the Feature 003 manifest contract.
const MAX_SOURCES: usize = 4;

type Archive = ZipArchive<BufReader<File>>;

pub struct Import {
    pub downloads: Vec<ImportedFile>,
    pub overrides: Vec<ImportedOverride>,
    archive: Archive,
}

impl fmt::Debug for Import {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Import")
            .field("download_count", &self.downloads.len())
            .field("override_count", &self.overrides.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct ImportedFile {
    pub destination: String,
    pub sources: Vec<String>,
    pub size: u64,
    pub sha512: String,
    pub sha1: Option<String>,
    pub side: Side,
    pub optional: bool,
    pub default_enabled: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct ImportedOverride {
    pub destination: String,
    pub member: String,
    pub side: Side,
    pub size: u64,
    pub sha512: String,
    position: usize,
}

impl Import {
    /// Stream an override into staging. Commit the staged file only on success.
    pub fn copy_override(&mut self, index: usize, output: impl Write) -> Result<()> {
        let entry = self
            .overrides
            .get(index)
            .ok_or_else(|| invalid("Unknown override index."))?;
        if stream_member(&mut self.archive, entry.position, entry.size, output)? != entry.sha512 {
            return Err(invalid("Override contents changed after validation."));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Index {
    format_version: u64,
    game: String,
    #[serde(rename = "versionId")]
    _version_id: String,
    #[serde(rename = "name")]
    _name: String,
    #[serde(default, rename = "summary", deserialize_with = "present")]
    _summary: Option<String>,
    files: Vec<IndexFile>,
    dependencies: Dependencies,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Dependencies {
    minecraft: String,
    #[serde(default, deserialize_with = "present")]
    fabric_loader: Option<String>,
    #[serde(default, deserialize_with = "present")]
    forge: Option<String>,
    #[serde(default, deserialize_with = "present")]
    neoforge: Option<String>,
    #[serde(default, deserialize_with = "present")]
    quilt_loader: Option<String>,
}

impl Dependencies {
    fn matches(&self, minecraft: &str, loader: Loader, version: &str) -> bool {
        let loaders = [
            (Loader::Fabric, self.fabric_loader.as_deref()),
            (Loader::Forge, self.forge.as_deref()),
            (Loader::Neoforge, self.neoforge.as_deref()),
            (Loader::Quilt, self.quilt_loader.as_deref()),
        ];
        valid_version(minecraft)
            && valid_version(version)
            && self.minecraft == minecraft
            && loaders
                .into_iter()
                .all(|(kind, pin)| pin == (kind == loader).then_some(version))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IndexFile {
    path: String,
    hashes: Hashes,
    #[serde(default, deserialize_with = "present")]
    env: Option<Environment>,
    downloads: Vec<String>,
    file_size: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hashes {
    sha512: String,
    #[serde(default, deserialize_with = "present")]
    sha1: Option<String>,
    #[serde(default, deserialize_with = "present")]
    sha256: Option<String>,
}

fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Support {
    Required,
    Optional,
    Unsupported,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Environment {
    client: Support,
    server: Support,
}

impl Environment {
    fn policy(self) -> Option<(Side, bool)> {
        use Support::{Optional, Required, Unsupported};
        match (self.client, self.server) {
            (Required, Required) => Some((Side::Both, false)),
            (Optional, Optional) => Some((Side::Both, true)),
            (Required, Unsupported) => Some((Side::Client, false)),
            (Optional, Unsupported) => Some((Side::Client, true)),
            (Unsupported, Required) => Some((Side::Server, false)),
            (Unsupported, Optional) => Some((Side::Server, true)),
            _ => None,
        }
    }
}

impl IndexFile {
    fn into_download(self) -> Result<ImportedFile> {
        if !valid_destination(&self.path) {
            return Err(invalid(
                "An indexed file has an invalid or reserved destination.",
            ));
        }
        let fail = |detail| Error::entry(STAGE, &self.path, detail);
        if self.file_size > PAYLOAD_LIMIT
            || !valid_hash(&self.hashes.sha512, 128)
            || self
                .hashes
                .sha1
                .as_deref()
                .is_some_and(|hash| !valid_hash(hash, 40))
            || self
                .hashes
                .sha256
                .as_deref()
                .is_some_and(|hash| !valid_hash(hash, 64))
        {
            return Err(fail("Invalid indexed file size or digest."));
        }
        if !(1..=MAX_SOURCES).contains(&self.downloads.len()) {
            return Err(fail("Invalid number of download sources."));
        }
        for raw in &self.downloads {
            if !valid_source(raw) {
                return Err(fail("Use approved HTTPS download sources."));
            }
            let url = Url::parse(raw).map_err(|_| fail("Invalid download source."))?;
            authorize_public_source(&url, &self.path).map_err(|_| {
                fail("Use public sources without credential or private access parameters.")
            })?;
        }
        let (side, optional) = self
            .env
            .map_or(Some((Side::Both, false)), Environment::policy)
            .ok_or_else(|| {
                fail("Client and server policy require explicit publisher normalization.")
            })?;
        Ok(ImportedFile {
            destination: self.path,
            sources: self.downloads,
            size: self.file_size,
            sha512: self.hashes.sha512.to_ascii_lowercase(),
            sha1: self.hashes.sha1.map(|hash| hash.to_ascii_lowercase()),
            side,
            optional,
            default_enabled: optional.then_some(false),
        })
    }
}

fn valid_hash(hash: &str, length: usize) -> bool {
    hash.len() == length && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_source(raw: &str) -> bool {
    raw.bytes().all(|byte| {
        byte.is_ascii_graphic()
            && !matches!(
                byte,
                b'<' | b'>' | b'"' | b'{' | b'}' | b'|' | b'\\' | b'^' | b'`'
            )
    }) && raw.split('%').skip(1).all(|escape| {
        escape
            .as_bytes()
            .get(..2)
            .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
    }) && valid_payload_url(raw)
}

/// Validate one explicit import binding and inventory without network access.
pub fn import(
    path: &Path,
    minecraft: &str,
    loader: Loader,
    loader_version: &str,
) -> Result<Import> {
    let limits = ArchiveLimits::default();
    let file = open_input(path)?;
    let file_size = file.metadata().map_err(|_| archive_error())?.len();
    if file_size > limits.total_bytes {
        return Err(invalid("Archive exceeds the size limit."));
    }
    let mut reader = BufReader::new(file);
    let (entries, directory) = directory_bounds(&mut reader, file_size, limits.entries)?;
    let mut archive = ZipArchive::new(reader).map_err(|_| archive_error())?;
    if archive.len() != entries
        || archive.central_directory_start() != directory
        || archive.offset() != 0
    {
        return Err(archive_error());
    }
    archive
        .validate_header_consistency()
        .map_err(|_| archive_error())?;
    let (index_position, candidates) = inventory(&archive, limits)?;
    let index = read_index(&mut archive, index_position)?;
    if index.format_version != 1 || index.game != "minecraft" {
        return Err(invalid("Unsupported Modrinth index format or game."));
    }
    if !index
        .dependencies
        .matches(minecraft, loader, loader_version)
    {
        return Err(invalid(
            "Minecraft and loader dependencies must exactly match the pack target.",
        ));
    }
    let downloads = index
        .files
        .into_iter()
        .map(IndexFile::into_download)
        .collect::<Result<Vec<_>>>()?;
    let groups = validate_destinations(&downloads, candidates)?;
    let overrides = resolve_overrides(&mut archive, groups)?;
    Ok(Import {
        downloads,
        overrides,
        archive,
    })
}

// Preflight the single-disk ZIP32 end record before zip allocates the directory.
// Record signature, field offsets and comment bound: PKWARE APPNOTE §4.3.16.
fn directory_bounds(reader: &mut BufReader<File>, size: u64, limit: usize) -> Result<(usize, u64)> {
    const FOOTER: usize = 22;
    let tail_len = size.min(u64::from(u16::MAX) + FOOTER as u64);
    reader
        .seek(SeekFrom::Start(size - tail_len))
        .map_err(|_| archive_error())?;
    let mut tail = Vec::new();
    reader
        .take(tail_len)
        .read_to_end(&mut tail)
        .map_err(|_| archive_error())?;
    let start = tail
        .windows(4)
        .enumerate()
        .rev()
        .find_map(|(start, signature)| {
            let footer = tail.get(start..start + FOOTER)?;
            let comment = u16::from_le_bytes([footer[20], footer[21]]);
            (signature == b"PK\x05\x06" && start + FOOTER + usize::from(comment) == tail.len())
                .then_some(start)
        })
        .ok_or_else(archive_error)?;
    let footer = &tail[start..start + FOOTER];
    let entries = usize::from(u16::from_le_bytes([footer[10], footer[11]]));
    let bytes = u64::from(u32::from_le_bytes([
        footer[12], footer[13], footer[14], footer[15],
    ]));
    let offset = u64::from(u32::from_le_bytes([
        footer[16], footer[17], footer[18], footer[19],
    ]));
    if entries > limit || bytes > MANIFEST_LIMIT as u64 {
        return Err(invalid("Archive central directory exceeds its limit."));
    }
    if footer[4..8] != [0; 4]
        || footer[8..10] != footer[10..12]
        || offset + bytes != size - tail_len + start as u64
    {
        return Err(invalid(
            "Expected a single-disk ZIP with a standard central directory.",
        ));
    }
    Ok((entries, offset))
}

struct OverrideCandidate {
    destination: String,
    member: String,
    side: Side,
    size: u64,
    position: usize,
}

fn inventory(archive: &Archive, limits: ArchiveLimits) -> Result<(usize, Vec<OverrideCandidate>)> {
    let mut index = None;
    let mut paths = PathIndex::default();
    let mut candidates = Vec::new();
    let mut expanded = 0u64;
    for position in 0..archive.len() {
        let entry = archive
            .by_index_data(position)
            .map_err(|_| archive_error())?;
        let member = std::str::from_utf8(entry.name_raw()).map_err(|_| archive_error())?;
        let directory = member.ends_with('/');
        let kind = entry.unix_mode().unwrap_or(0) & 0o170_000;
        let expected_kind = if directory { 0o040_000 } else { 0o100_000 };
        if entry.encrypted()
            || entry.is_dir() != directory
            || kind != 0 && kind != expected_kind
            || !matches!(
                entry.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
            || directory && entry.size() != 0
        {
            return Err(invalid("Unsupported archive member type or compression."));
        }
        let name = member.strip_suffix('/').unwrap_or(member);
        paths.insert(name, directory)?;
        expanded = expanded
            .checked_add(entry.size())
            .filter(|&total| total <= limits.total_bytes && entry.size() <= limits.file_bytes)
            .ok_or_else(|| invalid("Archive exceeds its expansion limits."))?;

        if !directory && member == INDEX {
            index = Some(position);
            continue;
        }
        let (layer, destination) = name.split_once('/').unwrap_or((name, ""));
        let side = match layer {
            "overrides" => Side::Both,
            "client-overrides" => Side::Client,
            "server-overrides" => Side::Server,
            _ => {
                return Err(invalid(
                    "Unsupported archive member outside the override layers.",
                ));
            }
        };
        if !directory {
            if !valid_destination(destination) {
                return Err(invalid(
                    "An override has an invalid or reserved destination.",
                ));
            }
            candidates.push(OverrideCandidate {
                destination: destination.to_owned(),
                member: member.to_owned(),
                side,
                size: entry.size(),
                position,
            });
        }
    }
    Ok((
        index.ok_or_else(|| invalid("The archive has no Modrinth index."))?,
        candidates,
    ))
}

fn read_index(archive: &mut Archive, position: usize) -> Result<Index> {
    let entry = archive.by_index(position).map_err(|_| archive_error())?;
    let size = entry.size();
    let limit_error = || invalid("Archive exceeds the index size limit.");
    if size > MANIFEST_LIMIT as u64 {
        return Err(limit_error());
    }
    let mut bytes = Vec::new();
    entry
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| archive_error())?;
    if bytes.len() as u64 != size {
        return Err(invalid(
            "The Modrinth index size does not match its ZIP member.",
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| invalid("Invalid or unsupported Modrinth index metadata."))
}

#[derive(Default)]
struct PathIndex(BTreeMap<String, (String, bool)>);

impl PathIndex {
    fn insert(&mut self, path: &str, directory: bool) -> Result<()> {
        RelativePath::new(path).map_err(|_| invalid("Invalid portable archive path."))?;
        for (end, _) in path.match_indices('/') {
            self.add(&path[..end], true)?;
        }
        self.add(path, directory)
    }

    fn add(&mut self, path: &str, directory: bool) -> Result<()> {
        match self.0.entry(path.to_ascii_lowercase()) {
            Entry::Occupied(found) if !directory || !found.get().1 || found.get().0 != path => {
                Err(invalid("Conflicting archive or destination paths."))
            }
            Entry::Occupied(_) => Ok(()),
            Entry::Vacant(slot) => {
                slot.insert((path.to_owned(), directory));
                Ok(())
            }
        }
    }
}

type OverrideGroups = BTreeMap<String, Vec<OverrideCandidate>>;

fn validate_destinations(
    downloads: &[ImportedFile],
    candidates: Vec<OverrideCandidate>,
) -> Result<OverrideGroups> {
    let mut index = PathIndex::default();
    let mut groups = OverrideGroups::new();
    for file in downloads {
        index.insert(&file.destination, false)?;
    }
    for candidate in candidates {
        match groups.entry(candidate.destination.clone()) {
            Entry::Occupied(mut group) => group.get_mut().push(candidate),
            Entry::Vacant(group) => {
                index.insert(&candidate.destination, false)?;
                group.insert(vec![candidate]);
            }
        }
    }
    if downloads.len() + groups.len() > MAX_FILES {
        return Err(invalid("The import exceeds the manifest inventory limit."));
    }
    Ok(groups)
}

fn resolve_overrides(
    archive: &mut Archive,
    groups: OverrideGroups,
) -> Result<Vec<ImportedOverride>> {
    groups
        .into_values()
        .map(|group| {
            let mut candidates = group.into_iter();
            let first = candidates.next().ok_or_else(archive_error)?;
            let sha512 = stream_member(archive, first.position, first.size, io::sink())?;
            let mut side = first.side;
            for candidate in candidates {
                if candidate.size != first.size
                    || stream_member(archive, candidate.position, candidate.size, io::sink())?
                        != sha512
                {
                    return Err(Error::entry(
                        STAGE,
                        &first.destination,
                        "Override layers disagree. Resolve the overlay before importing.",
                    ));
                }
                if side != candidate.side {
                    side = Side::Both;
                }
            }
            Ok(ImportedOverride {
                destination: first.destination,
                member: first.member,
                side,
                size: first.size,
                sha512,
                position: first.position,
            })
        })
        .collect()
}

fn stream_member(
    archive: &mut Archive,
    position: usize,
    size: u64,
    mut output: impl Write,
) -> Result<String> {
    let entry = archive.by_index(position).map_err(|_| archive_error())?;
    if entry.size() != size {
        return Err(archive_error());
    }
    let mut source = entry.take(size + 1);
    let mut buffer = [0; 8192];
    let mut hash = Sha512::new();
    let mut remaining = size;
    loop {
        let count = source.read(&mut buffer).map_err(|_| archive_error())?;
        if count == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(count as u64)
            .ok_or_else(archive_error)?;
        hash.update(&buffer[..count]);
        output
            .write_all(&buffer[..count])
            .map_err(|_| invalid("Could not stage override bytes."))?;
    }
    if remaining != 0 {
        return Err(archive_error());
    }
    Ok(hex(&hash.finalize()))
}

fn archive_error() -> Error {
    invalid("Invalid or unreadable Modrinth ZIP archive.")
}

fn invalid(detail: &'static str) -> Error {
    Error::new(STAGE, detail)
}
