use crate::{bundle::sha256, target::Target};

/// Stable storage identity for the exact candidate, signed baseline and canonical destination.
pub fn key(reviewed: &str, target: &Target) -> String {
    let context = format!("pack-cli-attempt-v1\n{}\n{reviewed}", target.catalog_url());
    sha256(context.as_bytes())
}
