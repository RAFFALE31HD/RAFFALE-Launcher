pub use crate::protected::build_protected;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use launcher_core::catalog::{
    CatalogSource, Digests, Loader, decode_catalog, validate_manifest_binding,
};
use serde_json::{Value, json};
use url::Url;

use crate::{
    authoring::{MAX_FILES, PackDescription, authorize_public_source, require_distribution},
    bundle::{BundleInfo, COVER_LIMIT, SignedPair, sha256, write_bundle},
    error::{Error, Result},
    import::{Import, import},
    providers,
    release_lock::{LockedFile, ReleaseLock},
    resolve::{install_payload, payload_tempfile, resolve_explicit, side_name},
    transfer::Transfer,
    verify::matches_digests,
    workspace::{Workspace, read_input, staging_parent},
};

#[derive(Debug)]
pub struct BuildRequest<'a> {
    pub input: &'a Path,
    pub output: &'a Path,
    pub origin: &'a Url,
    pub baseline: Option<&'a Path>,
    pub trust: Option<&'a CatalogSource>,
    pub mrpack: Option<&'a Path>,
    pub refresh_resolution: bool,
}

pub async fn build(request: BuildRequest<'_>, transfer: &Transfer) -> Result<()> {
    let (pack, description_hash) = PackDescription::load(request.input)?;
    let baseline = match (request.baseline, request.trust) {
        (Some(path), Some(trust)) => Some(SignedPair::open_baseline(path, trust)?),
        (Some(_), None) => {
            return Err(Error::new(
                "Trust",
                "Configure a catalog public key before loading a signed baseline.",
            ));
        }
        (None, _) => None,
    };

    let input_dir = request
        .input
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if request.output.exists() {
        return Err(Error::new("Build", "Choose a new bundle output directory."));
    }
    let parent = request
        .output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = staging_parent(parent)?;
    let mut imported = load_import(&pack, input_dir, request.mrpack)?;
    check_combined_destinations(&pack, imported.as_ref())?;

    let has_providers = pack
        .files
        .iter()
        .any(|entry| entry.modrinth.is_some() || entry.curseforge.is_some());
    let lock_key = sha256(format!("{}\n{}", pack.pack_id, pack.release_version).as_bytes());
    let _resolution_guard = has_providers
        .then(|| ReleaseLock::acquire(&parent, &lock_key))
        .transpose()?;
    let locked = if has_providers && !request.refresh_resolution {
        ReleaseLock::read(&parent, &lock_key, &description_hash)?
    } else {
        None
    };
    let inventory = providers::resolve(&pack, transfer, locked.map(|lock| lock.files)).await?;

    let stage = tempfile::tempdir_in(&parent)
        .map_err(|_| Error::new("Build", "Could not create the bundle staging directory."))?;
    let workspace = Workspace::open(stage.path())?;
    let (files, overrides) = resolve_files(
        &pack,
        input_dir,
        &workspace,
        request.origin,
        transfer,
        &inventory,
        imported.as_mut(),
    )
    .await?;
    write_release(
        &pack,
        input_dir,
        &workspace,
        request.origin,
        baseline.as_ref(),
        &files,
        &overrides,
    )?;
    if has_providers {
        ReleaseLock::write(&parent, &lock_key, &description_hash, inventory)?;
    }
    if request
        .output
        .try_exists()
        .map_err(|_| Error::new("Build", "Could not inspect the bundle output directory."))?
    {
        return Err(Error::new(
            "Build",
            "The bundle output directory is already in use.",
        ));
    }
    std::fs::rename(stage.path(), request.output).map_err(|_| {
        Error::new(
            "Build",
            "Could not install the staged bundle in the requested output directory.",
        )
    })
}

fn load_import(
    pack: &PackDescription,
    input_dir: &Path,
    explicit: Option<&Path>,
) -> Result<Option<Import>> {
    if explicit.is_some() && pack.mrpack.is_some() {
        return Err(Error::new(
            "Import",
            "Choose either the TOML import or --mrpack.",
        ));
    }
    let declared = pack.mrpack.as_ref().map(|path| input_dir.join(path));
    explicit
        .or(declared.as_deref())
        .map(|path| {
            import(
                path,
                &pack.minecraft_version,
                pack.loader,
                &pack.loader_version,
            )
        })
        .transpose()
}

fn check_combined_destinations(pack: &PackDescription, imported: Option<&Import>) -> Result<()> {
    let Some(imported) = imported else {
        return Ok(());
    };
    if pack.files.len() + imported.downloads.len() + imported.overrides.len() > MAX_FILES {
        return Err(Error::new(
            "Import",
            "The combined release exceeds the manifest inventory limit.",
        ));
    }
    let authored = pack.files.iter().map(|entry| entry.destination.as_str());
    let archived = imported
        .overrides
        .iter()
        .map(|entry| entry.destination.as_str());
    let downloaded = imported
        .downloads
        .iter()
        .map(|entry| entry.destination.as_str());
    let mut paths = BTreeSet::new();
    for path in authored.chain(archived).chain(downloaded) {
        if !paths.insert(path.to_ascii_lowercase()) {
            return Err(Error::entry(
                "Import",
                path,
                "Authored and imported destinations conflict.",
            ));
        }
    }
    for path in &paths {
        if path
            .match_indices('/')
            .any(|(index, _)| paths.contains(&path[..index]))
        {
            return Err(Error::entry(
                "Import",
                path,
                "An authored or imported path conflicts with its parent.",
            ));
        }
    }
    if !imported.overrides.is_empty() {
        require_distribution(
            pack.override_redistribution_evidence.as_deref(),
            "overrides",
        )?;
    }
    Ok(())
}

async fn resolve_files(
    pack: &PackDescription,
    input_dir: &Path,
    workspace: &Workspace,
    origin: &Url,
    transfer: &Transfer,
    locked: &BTreeMap<String, LockedFile>,
    imported: Option<&mut Import>,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let mut files = Vec::with_capacity(pack.files.len());
    for entry in &pack.files {
        let value = if let Some(selected) = locked.get(&entry.destination) {
            providers::verify_selection(transfer, entry, selected).await?
        } else {
            resolve_explicit(entry, input_dir, workspace, origin, transfer)
                .await?
                .entry
        };
        files.push(value);
    }
    let mut overrides = Vec::new();
    if let Some(imported) = imported {
        import_files(
            imported,
            &mut files,
            &mut overrides,
            workspace,
            origin,
            transfer,
        )
        .await?;
    }
    for inventory in [&mut files, &mut overrides] {
        inventory.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    }
    Ok((files, overrides))
}

async fn import_files(
    imported: &mut Import,
    files: &mut Vec<Value>,
    overrides: &mut Vec<Value>,
    workspace: &Workspace,
    origin: &Url,
    transfer: &Transfer,
) -> Result<()> {
    for item in &imported.downloads {
        let error = |why| Error::entry("Import", &item.destination, why);
        let expected = Digests {
            sha1: item.sha1.clone(),
            sha256: None,
            sha512: Some(item.sha512.clone()),
        };
        for source in &item.sources {
            let url = Url::parse(source).map_err(|_| error("Invalid imported payload URL."))?;
            authorize_public_source(&url, &item.destination)?;
            let (size, observed) = transfer
                .payload(&url, item.size)
                .await
                .map_err(|_| error("Could not verify an imported payload source."))?;
            if size != item.size || !matches_digests(&expected, &observed) {
                return Err(error(
                    "Imported payload size or hashes differ from the index.",
                ));
            }
        }
        let mut hashes = json!({"sha512": item.sha512});
        if let Some(sha1) = &item.sha1 {
            hashes["sha1"] = json!(sha1);
        }
        let mut rendered = json!({
            "path": item.destination, "downloads": item.sources, "size": item.size,
            "hashes": hashes, "side": side_name(item.side), "optional": item.optional,
        });
        if let Some(enabled) = item.default_enabled {
            rendered["defaultEnabled"] = json!(enabled);
        }
        files.push(rendered);
    }
    for index in 0..imported.overrides.len() {
        let mut temp = payload_tempfile(workspace)?;
        imported.copy_override(index, temp.as_file_mut())?;
        let item = &imported.overrides[index];
        let relative = install_payload(workspace, temp, item.size, &item.sha512)?;
        let url = origin
            .join(&relative)
            .map_err(|_| Error::new("Import", "Invalid override publication URL."))?;
        overrides.push(json!({
            "path": item.destination, "downloads": [url.as_str()], "size": item.size,
            "hashes": {"sha512": item.sha512}, "side": side_name(item.side), "optional": false,
        }));
    }
    Ok(())
}

fn write_release(
    pack: &PackDescription,
    input_dir: &Path,
    workspace: &Workspace,
    origin: &Url,
    baseline: Option<&SignedPair>,
    files: &[Value],
    overrides: &[Value],
) -> Result<()> {
    let loader = loader_name(pack.loader);
    let mut manifest = json!({
        "schemaVersion": 1,
        "packId": pack.pack_id,
        "version": pack.release_version,
        "minecraftVersion": pack.minecraft_version,
        "loader": {"id": loader, "version": pack.loader_version},
        "files": files
    });
    if !overrides.is_empty() {
        manifest["overrides"] = json!({"files": overrides});
    }
    let manifest = encode(&manifest)?;
    let relative = format!("packs/{}/{}.json", pack.pack_id, pack.release_version);
    let manifest_url = origin
        .join(&relative)
        .map_err(|_| Error::new("Build", "Invalid manifest URL."))?;
    let mut card = json!({
        "id": pack.pack_id,
        "name": pack.name,
        "description": pack.description,
        "currentVersion": pack.release_version,
        "minecraftVersion": pack.minecraft_version,
        "loader": loader,
        "manifest": {"url": manifest_url.as_str(), "sha256": sha256(&manifest)},
    });
    if let Some(cover) = &pack.cover {
        let bytes = read_input(&input_dir.join(&cover.local), COVER_LIMIT)?;
        launcher_core::catalog::normalize_cover(&bytes)
            .ok_or_else(|| Error::new("Build", "Cover must be a valid bounded PNG."))?;
        let hash = sha256(&bytes);
        let path = format!("covers/{hash}.png");
        let url = origin
            .join(&path)
            .map_err(|_| Error::new("Build", "Invalid cover URL."))?;
        workspace.write(&format!("public/{path}"), &bytes)?;
        card["image"] = json!({"url": url.as_str(), "sha256": hash});
    }

    let updated = merge_catalog(baseline, origin, card, &pack.pack_id)?;
    let catalog = decode_catalog(&updated, origin).map_err(|_| {
        Error::new(
            "Build",
            "The candidate catalog does not satisfy the launcher contract.",
        )
    })?;
    let entry = catalog
        .packs
        .iter()
        .find(|item| item.id == pack.pack_id)
        .ok_or_else(|| Error::new("Build", "Candidate is missing from the catalog."))?;
    validate_manifest_binding(&manifest, entry).map_err(|_| Error::new("Build", "The manifest does not satisfy the launcher contract. Check destinations, policies and bounds."))?;
    workspace.write(&format!("public/{relative}"), &manifest)?;
    let staged_payloads = staged_payloads(workspace)?;
    let info = BundleInfo {
        catalog_url: origin.to_string(),
        pack_id: pack.pack_id.clone(),
        bootstrap: baseline.is_none(),
        staged_payloads,
    };
    write_bundle(workspace, &info, &updated, baseline)
}

fn staged_payloads(workspace: &Workspace) -> Result<BTreeSet<String>> {
    let failure = || Error::new("Build", "Could not record the output payload inventory.");
    let path = workspace.path("public/payloads")?;
    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(_) => return Err(failure()),
    };
    entries
        .map(|entry| {
            let entry = entry.map_err(|_| failure())?;
            entry.file_name().into_string().map_err(|_| failure())
        })
        .collect()
}

fn merge_catalog(
    baseline: Option<&SignedPair>,
    origin: &Url,
    card: Value,
    pack_id: &str,
) -> Result<Vec<u8>> {
    let Some(baseline) = baseline else {
        return encode(&json!({"schemaVersion": 1, "revision": 1, "packs": [card]}));
    };
    let mut body: Value = serde_json::from_slice(&baseline.raw)
        .map_err(|_| Error::new("Build", "Invalid baseline catalog."))?;
    let cards = body["packs"]
        .as_array_mut()
        .ok_or_else(|| Error::new("Build", "Invalid baseline pack list."))?;
    if let Some(previous) = cards.iter_mut().find(|entry| entry["id"] == pack_id) {
        if *previous == card {
            return Ok(baseline.raw.clone());
        }
        if previous["currentVersion"] == card["currentVersion"]
            && previous["manifest"] != card["manifest"]
        {
            return Err(Error::new(
                "Build",
                "The immutable release changed. Choose a new release version.",
            ));
        }
        *previous = card;
    } else {
        cards.push(card);
    }
    body["revision"] = json!(
        baseline
            .catalog
            .revision
            .checked_add(1)
            .ok_or_else(|| Error::new("Build", "Catalog revision is exhausted."))?
    );
    let bytes = encode(&body)?;
    decode_catalog(&bytes, origin)
        .map_err(|_| Error::new("Build", "Invalid revision or publication URL binding."))?;
    Ok(bytes)
}

fn encode(body: &Value) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(body)
        .map_err(|_| Error::new("Build", "Could not encode a publication document."))
}

pub const fn loader_name(loader: Loader) -> &'static str {
    match loader {
        Loader::Fabric => "fabric",
        Loader::Forge => "forge",
        Loader::Neoforge => "neoforge",
        Loader::Quilt => "quilt",
    }
}
