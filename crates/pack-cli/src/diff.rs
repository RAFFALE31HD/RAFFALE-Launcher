//! Public release comparison and publication review approval binding.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::{Debug, Write as _},
};

use launcher_core::catalog::{Archive, FileHashes, ManagedFile, Manifest};
use serde::Serialize;

use crate::{
    bundle::sha256,
    error::Result,
    protected::{ProtectedCandidate, private_error},
    target::Target,
};

/// Compare releases decoded and validated by launcher-core as public manifests.
pub fn compare(before: Option<&Manifest>, after: &Manifest) -> String {
    let mut output = String::new();
    if let Some(before) = before {
        writeln!(output, "From: {} {}", before.pack_id, before.version).unwrap();
    } else {
        output.push_str("From: bootstrap\n");
    }
    writeln!(output, "To: {} {}", after.pack_id, after.version).unwrap();
    runtime_changes(&mut output, before, after);

    let before = inventory(before);
    let after = inventory(Some(after));
    let paths: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    for path in paths {
        match (before.get(path), after.get(path)) {
            (None, Some(entry)) => writeln!(output, "+ {:?}", entry.file.path).unwrap(),
            (Some(entry), None) => writeln!(output, "- {:?}", entry.file.path).unwrap(),
            (Some(old), Some(new)) => {
                let changes = old.changes(new);
                if !changes.is_empty() {
                    writeln!(output, "~ {:?}: {}", new.file.path, changes.join(", ")).unwrap();
                }
            }
            (None, None) => unreachable!("the destination came from one of the two inventories"),
        }
    }
    output
}

/// Bind approval to the exact candidate catalog, the caller-validated baseline or
/// explicit bootstrap, and the same canonical destination used for publication.
pub fn review_digest(
    candidate: &[u8],
    baseline: Option<(&[u8], &[u8])>,
    target: &Target,
) -> String {
    #[derive(Serialize)]
    #[serde(untagged)]
    enum Baseline {
        Bootstrap(&'static str),
        Signed([String; 2]),
    }

    let baseline = match baseline {
        Some((catalog, signature)) => Baseline::Signed([sha256(catalog), sha256(signature)]),
        None => Baseline::Bootstrap("bootstrap"),
    };
    let record = (
        "pack-cli-review-v1",
        sha256(candidate),
        baseline,
        target.identity(),
    );
    sha256(&serde_json::to_vec(&record).expect("review record contains only strings and arrays"))
}

/// Bind the separately approved private action to both publication candidates.
pub fn private_review_digest(
    candidate: &ProtectedCandidate,
    baseline: Option<&ProtectedCandidate>,
    public_review: &str,
) -> Result<String> {
    if public_review.len() != 64
        || !public_review
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(private_error(
            "A valid public approval is required for private review.",
        ));
    }
    candidate.validate_transition(baseline)?;
    let record = (
        "pack-cli-private-review-v1",
        public_review,
        candidate.target_profile(),
        baseline.map(ProtectedCandidate::index_digest),
        candidate.index_digest(),
        candidate.inventory_keys(),
    );
    let bytes = serde_json::to_vec(&record)
        .map_err(|_| private_error("Could not encode the protected review."))?;
    Ok(sha256(&bytes))
}

/// Write review details only into the candidate's private control directory.
pub fn write_private_review(
    candidate: &ProtectedCandidate,
    baseline: Option<&ProtectedCandidate>,
    public_review: &str,
) -> Result<()> {
    let approval = private_review_digest(candidate, baseline, public_review)?;
    let mut changes = String::new();
    let before = private_releases(baseline);
    let after = private_releases(Some(candidate));
    let selectors: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    for selector in selectors {
        let change = match (before.get(selector), after.get(selector)) {
            (None, Some(_)) => "Added",
            (Some(_), None) => "Removed",
            (Some(old), Some(new)) if old != new => "Changed",
            (Some(_), Some(_)) => "Retained",
            (None, None) => unreachable!("the selector came from a candidate"),
        };
        writeln!(changes, "{change} {selector:?}").unwrap();
    }
    if changes.is_empty() {
        changes.push_str("No protected releases.\n");
    }
    candidate
        .workspace
        .write("control/private-comparison.txt", changes.as_bytes())?;
    let review = serde_json::json!({
        "schemaVersion": 1,
        "approval": approval,
        "publicReview": public_review,
        "targetProfile": candidate.target_profile(),
        "baselineIndex": baseline.map(ProtectedCandidate::index_digest),
        "candidateIndex": candidate.index_digest(),
        "inventory": candidate.inventory_keys(),
    });
    let bytes = serde_json::to_vec_pretty(&review)
        .map_err(|_| private_error("Could not encode the protected review."))?;
    candidate
        .workspace
        .write("control/private-review.json", &bytes)
}

fn private_releases(
    candidate: Option<&ProtectedCandidate>,
) -> BTreeMap<(access_contract::TargetKind, &str, &str, Option<&str>), serde_json::Value> {
    candidate
        .into_iter()
        .flat_map(|value| &value.index().releases)
        .map(|entry| {
            (
                (
                    entry.kind,
                    entry.pack_id.as_str(),
                    entry.version.as_str(),
                    entry.public_manifest_digest.as_deref(),
                ),
                serde_json::to_value(entry)
                    .expect("private release records contain only JSON fields"),
            )
        })
        .collect()
}

fn runtime_changes(output: &mut String, before: Option<&Manifest>, after: &Manifest) {
    runtime_change(
        output,
        "Minecraft",
        before.map(|old| old.minecraft_version.as_str()),
        Some(after.minecraft_version.as_str()),
    );
    runtime_change(
        output,
        "Loader",
        before.map(|old| (old.loader.id, old.loader.version.as_str())),
        Some((after.loader.id, after.loader.version.as_str())),
    );
    runtime_change(
        output,
        "Java",
        before.and_then(|old| old.java_major),
        after.java_major,
    );
    runtime_change(
        output,
        "Recommended memory (MiB)",
        before.and_then(|old| old.recommended_memory_mi_b),
        after.recommended_memory_mi_b,
    );
    if before.and_then(address) != address(after) {
        output.push_str("Server address changed\n");
    }
}

fn address(manifest: &Manifest) -> Option<(&str, Option<u16>)> {
    manifest
        .server_address
        .as_ref()
        .map(|value| (value.host.as_str(), value.port))
}

fn runtime_change<T: Debug + PartialEq>(
    output: &mut String,
    label: &str,
    old: Option<T>,
    new: Option<T>,
) {
    match (old, new) {
        (None, Some(new)) => writeln!(output, "{label}: {new:?}").unwrap(),
        (Some(old), None) => writeln!(output, "{label}: {old:?} -> unset").unwrap(),
        (Some(old), Some(new)) if old != new => {
            writeln!(output, "{label}: {old:?} -> {new:?}").unwrap();
        }
        _ => {}
    }
}

struct Entry<'a> {
    file: &'a ManagedFile,
    delivery: Delivery<'a>,
}

#[derive(Clone, Copy)]
enum Delivery<'a> {
    Pack,
    Override,
    Archive(&'a Archive),
}

impl Entry<'_> {
    fn changes(&self, after: &Self) -> Vec<String> {
        let old = self.file;
        let new = after.file;
        let mut changes = Vec::new();
        if old.path != new.path {
            changes.push(format!("previous destination {:?}", old.path));
        }
        if old.size != new.size || digests(old.hashes.as_ref()) != digests(new.hashes.as_ref()) {
            changes.push("content".into());
        }
        if old.side != new.side {
            changes.push(format!("side {:?} -> {:?}", old.side, new.side));
        }
        if old.optional != new.optional {
            changes.push(format!("optional {} -> {}", old.optional, new.optional));
        }
        if old.default_enabled != new.default_enabled {
            let label = |value| match value {
                Some(true) => "true",
                Some(false) => "false",
                None => "unset",
            };
            changes.push(format!(
                "default enabled {} -> {}",
                label(old.default_enabled),
                label(new.default_enabled)
            ));
        }
        let (old_force, new_force) = (
            old.force_overwrite.unwrap_or_default(),
            new.force_overwrite.unwrap_or_default(),
        );
        if old_force != new_force {
            changes.push(format!("force overwrite {old_force} -> {new_force}"));
        }
        if old.downloads != new.downloads {
            changes.push("download sources".into());
        }
        match (self.delivery, after.delivery) {
            (Delivery::Archive(old), Delivery::Archive(new)) => {
                if old.size != new.size
                    || digests(old.hashes.as_ref()) != digests(new.hashes.as_ref())
                {
                    changes.push("archive content".into());
                }
                if old.downloads != new.downloads {
                    changes.push("archive download sources".into());
                }
            }
            (Delivery::Pack, Delivery::Pack) | (Delivery::Override, Delivery::Override) => {}
            _ => changes.push("delivery layout".into()),
        }
        changes
    }
}

fn digests(hashes: Option<&FileHashes>) -> (Option<&str>, Option<&str>, Option<&str>) {
    match hashes {
        Some(FileHashes::Digests(hashes)) => (
            hashes.sha1.as_deref(),
            hashes.sha256.as_deref(),
            hashes.sha512.as_deref(),
        ),
        _ => (None, None, None),
    }
}

fn inventory<'a>(manifest: Option<&'a Manifest>) -> BTreeMap<String, Entry<'a>> {
    let mut entries = BTreeMap::new();
    let mut insert = |file: &'a ManagedFile, delivery| {
        entries.insert(file.path.to_ascii_lowercase(), Entry { file, delivery });
    };
    if let Some(manifest) = manifest {
        for file in &manifest.files {
            insert(file, Delivery::Pack);
        }
        if let Some(overrides) = &manifest.overrides {
            for file in &overrides.files {
                insert(file, Delivery::Override);
            }
            for archive in &overrides.archives {
                for file in &archive.entries {
                    insert(file, Delivery::Archive(archive));
                }
            }
        }
    }
    entries
}
