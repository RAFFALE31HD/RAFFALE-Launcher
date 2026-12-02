//! Quilt's exact-pair client profile endpoint.

use std::io;

use url::Url;

use super::{LoaderFamily, ProfileIdentity, invalid};
use crate::install::endpoints::QUILT_META;

pub const MAVEN: &str = "https://maven.quiltmc.org/repository/release/";

pub fn profile_url(target: &ProfileIdentity) -> io::Result<Url> {
    if target.family != LoaderFamily::Quilt {
        return Err(invalid("expected a Quilt loader target"));
    }
    format!(
        "{QUILT_META}v3/versions/loader/{}/{}/profile/json",
        target.minecraft, target.version
    )
    .parse()
    .map_err(io::Error::other)
}
