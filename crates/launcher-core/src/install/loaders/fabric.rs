//! Fabric's exact-pair client profile endpoint.

use std::io;

use url::Url;

use super::{LoaderFamily, ProfileIdentity, invalid};
use crate::install::endpoints::FABRIC_META;

pub const MAVEN: &str = "https://maven.fabricmc.net/";

pub fn profile_url(target: &ProfileIdentity) -> io::Result<Url> {
    if target.family != LoaderFamily::Fabric {
        return Err(invalid("expected a Fabric loader target"));
    }
    format!(
        "{FABRIC_META}v2/versions/loader/{}/{}/profile/json",
        target.minecraft, target.version
    )
    .parse()
    .map_err(io::Error::other)
}
