use std::{
    io::{Read, Write},
    path::Path,
};

use launcher_core::catalog::{Digests, Side};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use url::Url;

use crate::{
    authoring::Entry,
    bundle::PAYLOAD_LIMIT,
    error::{Error, Result},
    transfer::Transfer,
    workspace::{Workspace, open_input},
};

#[derive(Debug)]
pub struct ResolvedFile {
    pub entry: Value,
}

pub async fn resolve_explicit(
    entry: &Entry,
    input_dir: &Path,
    workspace: &Workspace,
    origin: &Url,
    transfer: &Transfer,
) -> Result<ResolvedFile> {
    let failure = || {
        Error::entry(
            "Build",
            &entry.destination,
            "File differs from its declared size, digest or mirror.",
        )
    };
    let (downloads, size, sha512) = if let Some(local) = &entry.local {
        let (path, size, sha512) = stage_local(&input_dir.join(local), workspace)?;
        let url = origin
            .join(&path)
            .map_err(|_| Error::new("Build", "Invalid publication URL."))?;
        (vec![url.to_string()], size, sha512)
    } else if let Some(direct) = &entry.url {
        let mut sources = std::iter::once(direct).chain(entry.mirrors.iter());
        let primary = sources.next().expect("a direct source is present");
        let (size, sha512) = probe(transfer, primary, entry).await?;
        for mirror in sources {
            if probe(transfer, mirror, entry).await? != (size, sha512.clone()) {
                return Err(failure());
            }
        }
        (
            std::iter::once(direct.clone())
                .chain(entry.mirrors.iter().cloned())
                .collect(),
            size,
            sha512,
        )
    } else {
        return Err(Error::entry(
            "Build",
            &entry.destination,
            "Provider ID resolution is unavailable. Use an authorized direct source.",
        ));
    };
    if entry.size.is_some_and(|expected| size != expected)
        || entry
            .sha512
            .as_ref()
            .is_some_and(|expected| !sha512.eq_ignore_ascii_case(expected))
    {
        return Err(failure());
    }

    Ok(ResolvedFile {
        entry: managed_entry(entry, &downloads, size, &sha512),
    })
}

pub fn managed_entry(entry: &Entry, downloads: &[String], size: u64, sha512: &str) -> Value {
    let applicability = side_name(entry.side.unwrap_or(Side::Both));
    let mut output = json!({
        "path": entry.destination,
        "downloads": downloads,
        "size": size,
        "hashes": {"sha512": sha512},
        "side": applicability,
        "optional": entry.optional,
    });
    if let Some(value) = entry.default_enabled {
        output["defaultEnabled"] = json!(value);
    }
    if let Some(value) = entry.force_overwrite {
        output["forceOverwrite"] = json!(value);
    }
    output
}

async fn probe(transfer: &Transfer, raw: &str, entry: &Entry) -> Result<(u64, String)> {
    let url = Url::parse(raw)
        .map_err(|_| Error::entry("Build", &entry.destination, "Invalid source URL."))?;
    let (size, Digests { sha512, .. }) = transfer
        .payload(&url, entry.size.unwrap_or(PAYLOAD_LIMIT))
        .await
        .map_err(|_| {
            Error::entry(
                "Build",
                &entry.destination,
                "Could not read and hash the approved source.",
            )
        })?;
    let hash = sha512.ok_or_else(|| {
        Error::entry(
            "Build",
            &entry.destination,
            "Could not compute the payload digest.",
        )
    })?;
    Ok((size, hash))
}

pub fn inspect<R: Read, W: Write>(
    mut input: R,
    mut output: W,
    limit: u64,
) -> std::io::Result<(u64, String)> {
    let mut bytes = [0; 16 * 1024];
    let mut size = 0u64;
    let mut digest = Sha512::new();
    loop {
        let length = input.read(&mut bytes)?;
        if length == 0 {
            break;
        }
        size = size
            .checked_add(length as u64)
            .filter(|value| *value <= limit)
            .ok_or_else(|| std::io::Error::other("Payload exceeds the expected size."))?;
        digest.update(&bytes[..length]);
        output.write_all(&bytes[..length])?;
    }
    Ok((size, crate::transfer::hex(&digest.finalize())))
}

fn stage_local(source: &Path, workspace: &Workspace) -> Result<(String, u64, String)> {
    let failure = || Error::new("Build", "Could not stage an approved local payload.");
    let file = open_input(source)?;
    let mut temp = payload_tempfile(workspace)?;
    let (size, hash) = inspect(file, temp.as_file_mut(), PAYLOAD_LIMIT).map_err(|_| failure())?;
    let relative = install_payload(workspace, temp, size, &hash)?;
    Ok((relative, size, hash))
}

pub fn payload_tempfile(workspace: &Workspace) -> Result<tempfile::NamedTempFile> {
    let parent = workspace.prepare_path("public/payloads/content")?;
    let parent = parent
        .parent()
        .ok_or_else(|| Error::new("Build", "Invalid payload staging directory."))?;
    tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| Error::new("Build", "Could not create a payload staging file."))
}

pub fn install_payload(
    workspace: &Workspace,
    temp: tempfile::NamedTempFile,
    size: u64,
    hash: &str,
) -> Result<String> {
    let failure = || Error::new("Build", "Could not stage an approved local payload.");
    let relative = format!("payloads/{hash}");
    let destination = workspace.prepare_path(&format!("public/{relative}"))?;
    temp.as_file().sync_all().map_err(|_| failure())?;
    if let Err(error) = temp.persist_noclobber(&destination) {
        if error.error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(failure());
        }
        let existing = open_input(&destination)?;
        let (actual_size, actual_hash) =
            inspect(existing, std::io::sink(), size).map_err(|_| failure())?;
        if actual_size != size || actual_hash != hash {
            return Err(Error::new(
                "Build",
                "Conflicting immutable payload in the workspace.",
            ));
        }
    }
    Ok(relative)
}

pub const fn side_name(side: Side) -> &'static str {
    match side {
        Side::Client => "client",
        Side::Server => "server",
        Side::Both => "both",
    }
}
