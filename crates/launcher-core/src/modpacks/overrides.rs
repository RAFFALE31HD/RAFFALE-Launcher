//! Verify the full signed ZIP inventory before publishing selected members.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, BufReader, Read as _, Write as _},
    path::PathBuf,
};

use tokio_util::sync::CancellationToken;
use zip::{ZipArchive, read::Config, unstable::read::ZipIterable};

use crate::{
    catalog::{Archive, Side},
    install::{
        archive::RelativePath,
        download::{PayloadHashes, Verified, Verifier},
        model::Digest,
    },
};

use super::cache::{Cache, cancelled, invalid, manifest_digests, validate_hashes};

#[derive(Debug)]
pub struct ArchiveMember<'a> {
    pub destination: &'a str,
    pub size: u64,
    pub hashes: &'a [Digest],
}

pub async fn acquire(
    cache: &Cache,
    archive: &Archive,
    selected: &BTreeSet<String>,
    token: &CancellationToken,
) -> io::Result<BTreeMap<String, PathBuf>> {
    let mut hashes = Vec::with_capacity(archive.entries.len());
    for entry in &archive.entries {
        if entry.side == Side::Server && selected.contains(&entry.path) {
            return Err(invalid("server-only override cannot be selected"));
        }
        hashes.push(manifest_digests(entry.hashes.as_ref())?);
    }
    let members = archive
        .entries
        .iter()
        .zip(&hashes)
        .map(|(entry, hashes)| ArchiveMember {
            destination: &entry.path,
            size: entry.size,
            hashes,
        })
        .collect::<Vec<_>>();
    acquire_batch(
        cache,
        &archive.downloads,
        archive.size,
        manifest_digests(archive.hashes.as_ref())?,
        &members,
        selected,
        token,
    )
    .await
}

/// Acquire missing selected destinations. Every declared member is verified when the ZIP is used.
pub async fn acquire_batch(
    cache: &Cache,
    urls: &[String],
    size: u64,
    hashes: Vec<Digest>,
    members: &[ArchiveMember<'_>],
    selected: &BTreeSet<String>,
    token: &CancellationToken,
) -> io::Result<BTreeMap<String, PathBuf>> {
    let mut inventory = Inventory::new(members, token)?;
    let lease = cache.hold(token).await?;
    let mut paths = BTreeMap::new();
    for destination in selected {
        let member = inventory
            .files
            .get_mut(destination)
            .ok_or_else(|| invalid("selected override is undeclared"))?;
        if let Some(path) = cache.find(member.size, &member.hashes, token).await? {
            paths.insert(destination.clone(), path);
        } else {
            member.stage = true;
        }
    }
    if paths.len() == selected.len() {
        return Ok(paths);
    }

    let archive = cache.acquire_under_lease(urls, size, hashes, token).await?;
    cache.require_space(inventory.expanded)?;
    let stage = cache.stage()?;
    let worker_token = token.clone();
    let (staged, _lease) = tokio::task::spawn_blocking(move || {
        let files = inventory.verify(archive, &stage, &worker_token)?;
        Ok::<_, io::Error>(((stage, files), lease))
    })
    .await
    .map_err(io::Error::other)??;

    let _writer = cache.writer(token).await?;
    let (_stage, files) = staged;
    for (destination, member) in files {
        cancelled(token)?;
        let path = match cache.find(member.size, &member.signed, token).await? {
            Some(path) => path,
            None => cache.publish(member.file.path(), member.size, &member.verified)?,
        };
        paths.insert(destination, path);
    }
    Ok(paths)
}

struct Member {
    size: u64,
    hashes: Vec<Digest>,
    stage: bool,
}

struct Inventory {
    files: BTreeMap<String, Member>,
    directories: BTreeSet<String>,
    expanded: u64,
}

impl Inventory {
    fn new(members: &[ArchiveMember<'_>], token: &CancellationToken) -> io::Result<Self> {
        let mut files = BTreeMap::new();
        let mut portable = BTreeMap::new();
        let mut directories = BTreeSet::new();
        let mut expanded = 0u64;
        for member in members {
            cancelled(token)?;
            let path = RelativePath::new(member.destination)?;
            let name = path.as_str();
            expanded = expanded
                .checked_add(member.size)
                .ok_or_else(|| invalid("override expansion size overflow"))?;
            if portable
                .insert(name.to_ascii_lowercase(), (name.to_owned(), false))
                .is_some()
            {
                return Err(invalid("colliding override destinations"));
            }
            for (index, _) in name.match_indices('/') {
                let ancestor = &name[..index];
                let entry = portable
                    .entry(ancestor.to_ascii_lowercase())
                    .or_insert_with(|| (ancestor.to_owned(), true));
                if !entry.1 || entry.0 != ancestor {
                    return Err(invalid("colliding override directories"));
                }
                directories.insert(ancestor.to_owned());
            }
            validate_hashes(member.hashes)?;
            files.insert(
                name.to_owned(),
                Member {
                    size: member.size,
                    hashes: member.hashes.to_vec(),
                    stage: false,
                },
            );
        }
        Ok(Self {
            files,
            directories,
            expanded,
        })
    }

    fn verify(
        mut self,
        archive_path: PathBuf,
        stage: &tempfile::TempDir,
        token: &CancellationToken,
    ) -> io::Result<BTreeMap<String, StagedMember>> {
        // Read the central directory count before allocating the ZIP index.
        let max_entries = self.files.len().saturating_add(self.directories.len());
        let mut directory = ZipIterable::try_new(
            BufReader::new(File::open(&archive_path)?),
            Config::default(),
        )?;
        if directory.len() > max_entries {
            return Err(invalid("override archive exceeds declared entry count"));
        }
        let declared = directory.len();
        let entries = directory.files()?;
        for entry in entries.by_ref() {
            cancelled(token)?;
            entry?;
        }
        let mut signature = [0; 4];
        entries.reader_mut().read_exact(&mut signature)?;
        if signature == *b"PK\x01\x02" {
            return Err(invalid(
                "override central directory contains uncounted entries",
            ));
        }
        cancelled(token)?;
        let mut archive = ZipArchive::new(BufReader::new(File::open(archive_path)?))?;
        if archive.len() != declared {
            return Err(invalid(
                "override archive has inconsistent or duplicate entries",
            ));
        }
        archive.validate_header_consistency()?;
        let mut files = BTreeMap::new();
        let mut remaining = self.expanded;
        for index in 0..archive.len() {
            cancelled(token)?;
            let mut entry = archive.by_index(index)?;
            let directory = entry.is_dir();
            let raw = entry.name()?;
            let name = if directory {
                raw.strip_suffix('/')
                    .ok_or_else(|| invalid("invalid override directory name"))?
            } else {
                raw.as_ref()
            };
            let name = RelativePath::new(name)?;
            let expected_kind = if directory { 0o040_000 } else { 0o100_000 };
            if entry.encrypted()
                || entry.is_symlink()
                || entry.unix_mode().is_some_and(|mode| {
                    let kind = mode & 0o170_000;
                    kind != 0 && kind != expected_kind
                })
            {
                return Err(invalid("unsupported override entry type"));
            }
            if directory {
                if entry.size() != 0
                    || !self.directories.remove(name.as_str())
                    || entry.read(&mut [0])? != 0
                {
                    return Err(invalid(
                        "undeclared, repeated or nonempty override directory",
                    ));
                }
                continue;
            }
            let member = self
                .files
                .remove(name.as_str())
                .ok_or_else(|| invalid("undeclared or repeated override member"))?;
            if entry.size() != member.size {
                return Err(invalid("override member size differs from signed size"));
            }
            if let Some(staged) = verify_member(&mut entry, member, stage, &mut remaining, token)? {
                files.insert(name.as_str().to_owned(), staged);
            }
        }
        if !self.files.is_empty() || remaining != 0 {
            return Err(invalid("archive is missing declared override members"));
        }
        Ok(files)
    }
}

struct StagedMember {
    file: tempfile::NamedTempFile,
    size: u64,
    signed: Vec<Digest>,
    verified: PayloadHashes,
}

fn verify_member(
    entry: &mut impl io::Read,
    member: Member,
    stage: &tempfile::TempDir,
    remaining: &mut u64,
    token: &CancellationToken,
) -> io::Result<Option<StagedMember>> {
    let mut verifier = Verifier::new(&member.hashes, true)?;
    let mut file = member
        .stage
        .then(|| tempfile::NamedTempFile::new_in(stage.path()))
        .transpose()?;
    let mut buffer = [0; 8192];
    let mut bytes_left = member.size;
    loop {
        cancelled(token)?;
        let count = entry.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        bytes_left = bytes_left
            .checked_sub(count as u64)
            .ok_or_else(|| invalid("override member exceeded its declared size"))?;
        *remaining = remaining
            .checked_sub(count as u64)
            .ok_or_else(|| invalid("override archive exceeded its declared expanded size"))?;
        let bytes = &buffer[..count];
        verifier.update(bytes);
        if let Some(file) = &mut file {
            file.write_all(bytes)?;
        }
    }
    let Some(Verified::Payload(digests)) = verifier.finish().filter(|_| bytes_left == 0) else {
        return Err(invalid("override member integrity check failed"));
    };
    file.map(|file| {
        file.as_file().sync_all()?;
        Ok(StagedMember {
            file,
            size: member.size,
            signed: member.hashes,
            verified: digests,
        })
    })
    .transpose()
}
