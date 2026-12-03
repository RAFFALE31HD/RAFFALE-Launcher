//! Version-bound installer artifacts for `NeoForge`.

use std::io;

use url::Url;

use super::{LoaderFamily, MavenCoordinate, ProfileIdentity, invalid};
use crate::install::endpoints::NEOFORGE_MAVEN;

pub fn installer_url(target: &ProfileIdentity) -> io::Result<Url> {
    if target.family != LoaderFamily::NeoForge {
        return Err(invalid("expected a NeoForge loader target"));
    }
    let coordinate: MavenCoordinate = if target.minecraft == "1.20.1" {
        format!(
            "net.neoforged:forge:{}-{}:installer",
            target.minecraft, target.version
        )
    } else {
        format!("net.neoforged:neoforge:{}:installer", target.version)
    }
    .parse()?;
    format!("{NEOFORGE_MAVEN}{}", coordinate.path()?)
        .parse()
        .map_err(io::Error::other)
}
