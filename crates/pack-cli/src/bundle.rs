use std::{collections::BTreeSet, path::Path};

use launcher_core::catalog::{
    Catalog, CatalogSource, Manifest, PackEntry, decode_catalog, valid_catalog_url,
    validate_manifest_binding,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::{
    error::{Error, Result},
    workspace::Workspace,
};

pub const CATALOG_LIMIT: usize = 1024 * 1024;
pub const SIGNATURE_LIMIT: usize = 4 * 1024;
pub const MANIFEST_LIMIT: usize = 8 * 1024 * 1024;
pub const COVER_LIMIT: usize = 2 * 1024 * 1024;
pub const PAYLOAD_LIMIT: u64 = 9_007_199_254_740_991;

pub const CATALOG_FILE: &str = "public/catalog.json";
pub const SIGNATURE_FILE: &str = "public/catalog.json.minisig";
const METADATA_FILE: &str = "control/bundle.json";
const BASELINE_CATALOG: &str = "control/baseline.json";
const BASELINE_SIGNATURE: &str = "control/baseline.minisig";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleInfo {
    pub catalog_url: String,
    pub pack_id: String,
    pub bootstrap: bool,
    #[serde(default)]
    pub staged_payloads: BTreeSet<String>,
}

#[derive(Debug)]
pub struct Bundle {
    pub workspace: Workspace,
    pub info: BundleInfo,
    pub origin: Url,
    pub raw: Vec<u8>,
    pub catalog: Catalog,
}

#[derive(Debug)]
pub struct SignedPair {
    pub raw: Vec<u8>,
    pub signature: Vec<u8>,
    pub catalog: Catalog,
}

impl SignedPair {
    fn verify(source: &CatalogSource, raw: Vec<u8>, signature: Vec<u8>) -> Result<Self> {
        let catalog = source.verify_catalog(&raw, &signature).map_err(|_| {
            Error::new(
                "Trust",
                "The signed catalog does not validate under the configured catalog key.",
            )
        })?;
        Ok(Self {
            raw,
            signature,
            catalog,
        })
    }

    pub fn open_baseline(path: &Path, source: &CatalogSource) -> Result<Self> {
        let workspace = Workspace::open(path)?;
        Self::verify(
            source,
            workspace.read(CATALOG_FILE, CATALOG_LIMIT)?,
            workspace.read(SIGNATURE_FILE, SIGNATURE_LIMIT)?,
        )
    }
}

impl Bundle {
    pub fn open(path: &Path) -> Result<Self> {
        let workspace = Workspace::open(path)?;
        let info: BundleInfo =
            serde_json::from_slice(&workspace.read(METADATA_FILE, CATALOG_LIMIT)?)
                .map_err(|_| Error::new("Bundle", "Invalid bundle receipt."))?;
        if info.staged_payloads.len() > crate::authoring::MAX_FILES
            || info.staged_payloads.iter().any(|hash| {
                hash.len() != 128
                    || !hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        {
            return Err(Error::new(
                "Bundle",
                "The bundle declares an invalid staged payload.",
            ));
        }
        let origin = catalog_url(&info.catalog_url)?;
        let raw = workspace.read(CATALOG_FILE, CATALOG_LIMIT)?;
        let catalog = decode_catalog(&raw, &origin)
            .map_err(|_| Error::new("Bundle", "Invalid candidate catalog."))?;
        let bundle = Self {
            workspace,
            info,
            origin,
            raw,
            catalog,
        };
        bundle.pack()?;
        Ok(bundle)
    }

    pub fn pack(&self) -> Result<&PackEntry> {
        self.catalog
            .packs
            .iter()
            .find(|pack| pack.id == self.info.pack_id)
            .ok_or_else(|| Error::new("Bundle", "Candidate pack is absent from the catalog."))
    }

    pub fn manifest(&self) -> Result<Manifest> {
        self.manifest_for(self.pack()?)?
            .ok_or_else(|| Error::new("Bundle", "The candidate manifest is missing."))
    }

    pub fn manifest_for(&self, entry: &PackEntry) -> Result<Option<Manifest>> {
        let path = public_path(&self.origin, &entry.manifest.url)
            .ok_or_else(|| Error::new("Bundle", "Invalid manifest path."))?;
        self.workspace
            .optional_read(&path, MANIFEST_LIMIT)?
            .map(|raw| {
                validate_manifest_binding(&raw, entry).map_err(|_| {
                    Error::new(
                        "Bundle",
                        "Manifest bytes or identity do not match the catalog.",
                    )
                })
            })
            .transpose()
    }

    pub fn validate_transition(&self, baseline: Option<&SignedPair>) -> Result<()> {
        let failure = || {
            Error::new(
                "Bundle",
                "The catalog transition does not match the recorded baseline.",
            )
        };
        let pack = self.pack()?;
        let Some(previous) = baseline else {
            return (self.info.bootstrap
                && self.catalog.revision == 1
                && self.catalog.packs.len() == 1)
                .then_some(())
                .ok_or_else(failure);
        };
        if self.raw == previous.raw {
            return Ok(());
        }
        if self.info.bootstrap
            || Some(self.catalog.revision) != previous.catalog.revision.checked_add(1)
        {
            return Err(failure());
        }
        let immutable_conflict = previous.catalog.packs.iter().any(|old| {
            old.id == pack.id
                && old.current_version == pack.current_version
                && (old.manifest.sha256 != pack.manifest.sha256
                    || old.manifest.url != pack.manifest.url)
        });
        let untouched = |raw: &[u8]| -> Result<Vec<serde_json::Value>> {
            let value: serde_json::Value = serde_json::from_slice(raw).map_err(|_| failure())?;
            let packs = value["packs"].as_array().ok_or_else(failure)?;
            Ok(packs
                .iter()
                .filter(|entry| entry["id"] != pack.id)
                .cloned()
                .collect())
        };
        if immutable_conflict || untouched(&self.raw)? != untouched(&previous.raw)? {
            return Err(failure());
        }
        Ok(())
    }

    pub fn signature(&self) -> Result<Option<Vec<u8>>> {
        self.workspace
            .optional_read(SIGNATURE_FILE, SIGNATURE_LIMIT)
    }

    pub fn signed(&self, source: &CatalogSource) -> Result<SignedPair> {
        let signature = self.workspace.read(SIGNATURE_FILE, SIGNATURE_LIMIT)?;
        SignedPair::verify(source, self.raw.clone(), signature)
    }

    pub fn baseline(&self, source: &CatalogSource) -> Result<Option<SignedPair>> {
        let raw = self
            .workspace
            .optional_read(BASELINE_CATALOG, CATALOG_LIMIT)?;
        let signature = self
            .workspace
            .optional_read(BASELINE_SIGNATURE, SIGNATURE_LIMIT)?;
        match (self.info.bootstrap, raw, signature) {
            (true, None, None) => Ok(None),
            (false, Some(raw), Some(signature)) => {
                SignedPair::verify(source, raw, signature).map(Some)
            }
            _ => Err(Error::new(
                "Bundle",
                "Recorded baseline does not match the bundle mode.",
            )),
        }
    }
}

pub fn write_bundle(
    workspace: &Workspace,
    info: &BundleInfo,
    catalog: &[u8],
    baseline: Option<&SignedPair>,
) -> Result<()> {
    if let Some(baseline) = baseline {
        workspace.write(BASELINE_CATALOG, &baseline.raw)?;
        workspace.write(BASELINE_SIGNATURE, &baseline.signature)?;
    }
    workspace.write(CATALOG_FILE, catalog)?;
    let metadata = serde_json::to_vec(info)
        .map_err(|_| Error::new("Build", "Could not encode the bundle receipt."))?;
    workspace.write(METADATA_FILE, &metadata)
}

pub fn catalog_url(raw: &str) -> Result<Url> {
    let url =
        Url::parse(raw).map_err(|_| Error::new("Catalog", "Use an approved HTTPS catalog URL."))?;
    if !valid_catalog_url(&url) {
        return Err(Error::new(
            "Catalog",
            "Use an approved HTTPS URL ending in /catalog.json.",
        ));
    }
    Ok(url)
}

pub fn public_path(origin: &Url, url: &str) -> Option<String> {
    let base = origin.join("./").ok()?;
    let relative = url.strip_prefix(base.as_str())?;
    let relative = relative
        .split_once('/')
        .filter(|(kind, _)| matches!(*kind, "packs" | "covers" | "payloads"))?;
    Some(format!("public/{}/{}", relative.0, relative.1))
}

pub fn sha256(bytes: &[u8]) -> String {
    crate::transfer::hex(&Sha256::digest(bytes))
}
