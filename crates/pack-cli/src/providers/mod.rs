use std::collections::{BTreeMap, BTreeSet};

use launcher_core::catalog::{Digests, valid_payload_url};
use serde_json::Value;
use url::Url;

use crate::{
    authoring::{Entry, PackDescription, authorize_public_source},
    build::loader_name,
    error::{Error, Result},
    release_lock::LockedFile,
    resolve::managed_entry,
    transfer::Transfer,
    verify::matches_digests,
};

pub mod curseforge;
pub mod modrinth;

pub async fn resolve(
    pack: &PackDescription,
    transfer: &Transfer,
    existing: Option<BTreeMap<String, LockedFile>>,
) -> Result<BTreeMap<String, LockedFile>> {
    let entries = pack
        .files
        .iter()
        .filter(|entry| entry.modrinth.is_some() || entry.curseforge.is_some());
    let mut existing = existing;
    let mut inventory = BTreeMap::new();
    for entry in entries {
        let file = if let Some(existing) = &mut existing {
            let file = existing.remove(&entry.destination).ok_or_else(|| {
                Error::entry(
                    "Resolution",
                    &entry.destination,
                    "The resolution receipt is missing this provider entry.",
                )
            })?;
            check_pin(entry, &file)?;
            if let Some(project) = entry.curseforge {
                recheck_curseforge(pack, transfer, entry, project, &file).await?;
            }
            file
        } else {
            select(pack, entry, transfer).await?
        };
        check_pin(entry, &file)?;
        inventory.insert(entry.destination.clone(), file);
    }
    if existing.is_some_and(|remaining| !remaining.is_empty()) {
        return Err(Error::new(
            "Resolution",
            "The resolution receipt lists unexpected provider entries.",
        ));
    }
    let mods = inventory
        .values()
        .filter(|file| file.provider == "modrinth")
        .map(|file| file.project.as_str())
        .collect::<BTreeSet<_>>();
    for (destination, file) in &inventory {
        if file
            .dependencies
            .iter()
            .any(|dependency| !mods.contains(dependency.as_str()))
        {
            return Err(Error::entry(
                "Resolution",
                destination,
                "A required provider dependency is missing from the authored pack.",
            ));
        }
    }
    Ok(inventory)
}

async fn recheck_curseforge(
    pack: &PackDescription,
    transfer: &Transfer,
    entry: &Entry,
    project: u64,
    locked: &LockedFile,
) -> Result<()> {
    let current = curseforge::resolve(
        transfer,
        project,
        &pack.minecraft_version,
        loader_name(pack.loader),
        None,
        Some(&locked.file),
    )
    .await
    .map_err(|error| error.with_entry(&entry.destination))?;
    if current.url.as_str() != locked.url
        || current.size != locked.size
        || current.hashes.sha512.as_deref() != Some(locked.sha512.as_str())
    {
        return Err(Error::entry(
            "Resolution",
            &entry.destination,
            "The locked CurseForge source changed. Review it before refreshing the resolution.",
        ));
    }
    Ok(())
}

async fn select(pack: &PackDescription, entry: &Entry, transfer: &Transfer) -> Result<LockedFile> {
    let loader = loader_name(pack.loader);
    let failure = || {
        Error::entry(
            "Resolution",
            &entry.destination,
            "The provider could not resolve an eligible, authorized file. Check compatibility, pins and credentials.",
        )
    };
    let (provider, project, version, file, url, size, hashes, dependencies) =
        if let Some(project) = &entry.modrinth {
            let selected = modrinth::resolve(
                transfer,
                project,
                &pack.minecraft_version,
                loader,
                entry.version_pin.as_deref(),
                entry.file_pin.as_deref(),
            )
            .await
            .map_err(|error| error.with_entry(&entry.destination))?;
            (
                "modrinth",
                selected.project,
                selected.version,
                selected.file,
                selected.url,
                selected.size,
                selected.hashes,
                selected.required_dependencies,
            )
        } else if let Some(project) = entry.curseforge {
            let selected = curseforge::resolve(
                transfer,
                project,
                &pack.minecraft_version,
                loader,
                entry.version_pin.as_deref(),
                entry.file_pin.as_deref(),
            )
            .await
            .map_err(|error| error.with_entry(&entry.destination))?;
            (
                "curseforge",
                selected.project.to_string(),
                selected.version,
                selected.file,
                selected.url,
                selected.size,
                selected.hashes,
                Vec::new(),
            )
        } else {
            return Err(failure());
        };
    let sha512 = hashes.sha512.ok_or_else(failure)?;
    Ok(LockedFile {
        provider: provider.to_owned(),
        project,
        version,
        file,
        url: url.to_string(),
        size,
        sha1: hashes.sha1,
        sha512,
        dependencies,
    })
}

fn check_pin(entry: &Entry, selected: &LockedFile) -> Result<()> {
    let expected_provider = if entry.modrinth.is_some() {
        "modrinth"
    } else {
        "curseforge"
    };
    if expected_provider != selected.provider
        || entry
            .curseforge
            .is_some_and(|id| id.to_string() != selected.project)
    {
        return Err(Error::entry(
            "Resolution",
            &entry.destination,
            "Provider identity does not match the authored release.",
        ));
    }
    Ok(())
}

pub async fn verify_selection(
    transfer: &Transfer,
    entry: &Entry,
    file: &LockedFile,
) -> Result<Value> {
    let invalid = |why| Error::entry("Resolution", &entry.destination, why);
    if !valid_payload_url(&file.url) {
        return Err(invalid(
            "Provider output does not use an approved payload origin.",
        ));
    }
    let source = Url::parse(&file.url).map_err(|_| invalid("Invalid provider payload URL."))?;
    authorize_public_source(&source, &entry.destination)?;
    let (size, digests) = transfer
        .payload(&source, file.size)
        .await
        .map_err(|_| invalid("Could not verify the selected provider payload."))?;
    let expected = Digests {
        sha1: file.sha1.clone(),
        sha256: None,
        sha512: Some(file.sha512.clone()),
    };
    if size != file.size
        || !matches_digests(&expected, &digests)
        || entry.size.is_some_and(|expected| size != expected)
        || entry
            .sha512
            .as_ref()
            .is_some_and(|expected| !expected.eq_ignore_ascii_case(&file.sha512))
    {
        return Err(invalid(
            "The provider payload differs from the recorded size or hashes.",
        ));
    }
    Ok(managed_entry(
        entry,
        std::slice::from_ref(&file.url),
        size,
        &file.sha512,
    ))
}
