use std::io::Read;

use launcher_core::catalog::{CatalogSource, Digests, FileHashes, ManagedFile, Reference};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use url::Url;

use crate::{
    authoring::authorize_public_source,
    bundle::{Bundle, COVER_LIMIT, MANIFEST_LIMIT, public_path, sha256},
    error::{Error, Result},
    transfer::Transfer,
    workspace::open_input,
};

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum Mode {
    Local,
    Hosted,
}

#[derive(Debug, Default)]
pub struct Verification {
    pub hosted_readback_pending: bool,
}

pub async fn verify(
    bundle: &Bundle,
    mode: Mode,
    trust: Option<&CatalogSource>,
    transfer: &Transfer,
) -> Result<Verification> {
    if let Some(signature) = bundle.signature()? {
        let source = trust.ok_or_else(|| {
            Error::new(
                "Trust",
                "Configure a catalog public key before verifying a signed bundle.",
            )
        })?;
        source
            .verify_catalog(&bundle.raw, &signature)
            .map_err(|_| Error::new("Verify", "Catalog signature is not trusted."))?;
    }
    let mut result = Verification::default();
    let card = bundle.pack()?;
    let manifest = bundle.manifest()?;
    match mode {
        Mode::Local => result.hosted_readback_pending = true,
        Mode::Hosted => check_object(&card.manifest, MANIFEST_LIMIT, transfer).await?,
    }
    if let Some(cover) = &card.image {
        let path = public_path(&bundle.origin, &cover.url)
            .ok_or_else(|| Error::new("Verify", "Invalid cover path."))?;
        let bytes = bundle.workspace.read(&path, COVER_LIMIT)?;
        if sha256(&bytes) != cover.sha256
            || launcher_core::catalog::normalize_cover(&bytes).is_none()
        {
            return Err(Error::new("Verify", "Cover fails its PNG or digest check."));
        }
        if matches!(mode, Mode::Hosted) {
            check_object(cover, COVER_LIMIT, transfer).await?;
        }
    }
    for entry in &manifest.files {
        verify_managed(bundle, entry, transfer, mode, &mut result).await?;
    }
    if let Some(overrides) = &manifest.overrides {
        for entry in &overrides.files {
            verify_managed(bundle, entry, transfer, mode, &mut result).await?;
        }
        for archive in &overrides.archives {
            verify_sources(
                bundle,
                &archive.downloads,
                archive.hashes.as_ref(),
                archive.size,
                "archive",
                transfer,
                (mode, &mut result),
            )
            .await?;
        }
    }
    Ok(result)
}

async fn verify_managed(
    bundle: &Bundle,
    entry: &ManagedFile,
    transfer: &Transfer,
    mode: Mode,
    result: &mut Verification,
) -> Result<()> {
    let sources = entry
        .downloads
        .as_ref()
        .ok_or_else(|| Error::entry("Verify", &entry.path, "Download sources are absent."))?;
    verify_sources(
        bundle,
        sources,
        entry.hashes.as_ref(),
        entry.size,
        &entry.path,
        transfer,
        (mode, result),
    )
    .await
}

async fn verify_sources(
    bundle: &Bundle,
    sources: &[String],
    hashes: Option<&FileHashes>,
    size: u64,
    entry: &str,
    transfer: &Transfer,
    (mode, result): (Mode, &mut Verification),
) -> Result<()> {
    let Some(FileHashes::Digests(hashes)) = hashes else {
        return Err(Error::entry(
            "Verify",
            entry,
            "Required digests are absent.",
        ));
    };
    for raw in sources {
        let url =
            Url::parse(raw).map_err(|_| Error::entry("Verify", entry, "Invalid payload URL."))?;
        authorize_public_source(&url, entry)?;
        let local = matches!(mode, Mode::Local)
            .then(|| staged_payload_path(bundle, raw, hashes))
            .flatten();
        let (observed_size, observed) = if let Some(path) = local {
            result.hosted_readback_pending = true;
            let file = open_input(&bundle.workspace.path(&path)?)?;
            local_digests(file, size).map_err(|_| {
                Error::entry(
                    "Verify",
                    entry,
                    "Could not read staged bytes at the declared size.",
                )
            })?
        } else {
            transfer
                .payload(&url, size)
                .await
                .map_err(|error| error.with_entry(entry))?
        };
        if observed_size != size {
            return Err(Error::entry(
                "Verify",
                entry,
                "Downloaded size does not match the manifest.",
            ));
        }
        if !matches_digests(hashes, &observed) {
            return Err(Error::entry(
                "Verify",
                entry,
                "Downloaded digest does not match the manifest.",
            ));
        }
    }
    Ok(())
}

fn staged_payload_path(bundle: &Bundle, raw: &str, hashes: &Digests) -> Option<String> {
    let sha512 = hashes.sha512.as_ref()?;
    if !bundle.info.staged_payloads.contains(sha512) {
        return None;
    }
    let relative = format!("payloads/{sha512}");
    let expected = bundle.origin.join(&relative).ok()?;
    (raw == expected.as_str()).then(|| format!("public/{relative}"))
}

pub fn matches_digests(expected: &Digests, observed: &Digests) -> bool {
    [
        (&expected.sha1, &observed.sha1),
        (&expected.sha256, &observed.sha256),
        (&expected.sha512, &observed.sha512),
    ]
    .into_iter()
    .all(|(expected, observed)| {
        expected.as_ref().is_none_or(|value| {
            observed
                .as_ref()
                .is_some_and(|hash| value.eq_ignore_ascii_case(hash))
        })
    })
}

pub fn local_digests(mut input: impl Read, limit: u64) -> std::io::Result<(u64, Digests)> {
    let (mut sha1, mut sha256, mut sha512) = (Sha1::new(), Sha256::new(), Sha512::new());
    let mut size = 0u64;
    let mut bytes = [0; 16 * 1024];
    loop {
        let length = input.read(&mut bytes)?;
        if length == 0 {
            break;
        }
        size = size
            .checked_add(length as u64)
            .filter(|value| *value <= limit)
            .ok_or_else(|| std::io::Error::other("Payload exceeds the expected size."))?;
        let bytes = &bytes[..length];
        sha1.update(bytes);
        sha256.update(bytes);
        sha512.update(bytes);
    }
    Ok((
        size,
        Digests {
            sha1: Some(crate::transfer::hex(&sha1.finalize())),
            sha256: Some(crate::transfer::hex(&sha256.finalize())),
            sha512: Some(crate::transfer::hex(&sha512.finalize())),
        },
    ))
}

async fn check_object(reference: &Reference, limit: usize, transfer: &Transfer) -> Result<()> {
    let url = Url::parse(&reference.url)
        .map_err(|_| Error::new("Verify", "Invalid immutable object URL."))?;
    let bytes = transfer.object(&url, limit).await?;
    if sha256(&bytes) != reference.sha256 {
        return Err(Error::new(
            "Verify",
            "Served immutable object has a different digest.",
        ));
    }
    Ok(())
}

pub(crate) fn verify_private_object(
    workspace: &crate::workspace::Workspace,
    key: &str,
    size: u64,
    hash: &str,
) -> Result<()> {
    let failure = || {
        crate::protected::private_error(
            "Private object does not match its immutable size and digest.",
        )
    };
    let source = open_input(&workspace.path(key)?)?;
    let (observed_size, observed_hash) =
        crate::resolve::inspect(source, std::io::sink(), size).map_err(|_| failure())?;
    if observed_size != size || observed_hash != hash {
        return Err(failure());
    }
    Ok(())
}
