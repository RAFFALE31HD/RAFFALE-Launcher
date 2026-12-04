//! Confined, verified filesystem operations for journaled pack transactions.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

use sha2::{Digest, Sha512};

use super::error::ModpackError;
use crate::{
    error::ErrorCode,
    install::{archive::RelativePath, model::hex, storage::Storage},
};

pub(super) fn digest_at(
    storage: &Storage,
    path: &RelativePath,
) -> Result<Option<String>, ModpackError> {
    let path = storage.path(path)?;
    match File::open(path) {
        Ok(mut file) => {
            let mut digest = Sha512::new();
            let mut buffer = [0; 8192];
            loop {
                let count = file.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                digest.update(&buffer[..count]);
            }
            Ok(Some(hex(&digest.finalize())))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn place(
    storage: &Storage,
    relative: &RelativePath,
    source: &Path,
    expected_prior: Option<&str>,
    expected_blob: &str,
    size: u64,
) -> Result<(), ModpackError> {
    let actual = digest_at(storage, relative)?;
    if actual.as_deref() == Some(expected_blob) && expected_prior.is_some() {
        return Ok(());
    }
    if actual.as_deref() != expected_prior {
        return Err(ErrorCode::ModpackUnmanagedConflict.into());
    }
    let destination = storage.prepare(relative)?;
    let parent = destination
        .parent()
        .ok_or(ErrorCode::InstallMetadataInvalid)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let mut input = File::open(source)?.take(size.saturating_add(1));
    let mut digest = Sha512::new();
    let mut written = 0_u64;
    let mut buffer = [0; 8192];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
        temp.write_all(&buffer[..count])?;
        written += count as u64;
    }
    if written != size || hex(&digest.finalize()) != expected_blob {
        return Err(ErrorCode::InstallIntegrityFailed.into());
    }
    temp.as_file().sync_all()?;
    if digest_at(storage, relative)?.as_deref() != expected_prior {
        return Err(ErrorCode::ModpackUnmanagedConflict.into());
    }
    if expected_prior.is_none() {
        temp.persist_noclobber(&destination)
            .map_err(|error| error.error)?;
    } else {
        temp.persist(&destination).map_err(|error| error.error)?;
    }
    super::store::sync_parents(storage, &destination)?;
    Ok(())
}

pub(super) fn prune(
    storage: &Storage,
    relative: &RelativePath,
    expected: &str,
) -> Result<(), ModpackError> {
    match digest_at(storage, relative)?.as_deref() {
        None => Ok(()),
        Some(value) if value == expected => {
            let path = storage.path(relative)?;
            fs::remove_file(&path)?;
            Ok(super::store::sync_parents(storage, &path)?)
        }
        Some(_) => Err(ErrorCode::ModpackUnmanagedConflict.into()),
    }
}
