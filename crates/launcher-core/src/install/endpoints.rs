//! Role-specific official network origins and injectable loopback transport.

use std::io;

use url::Url;

use crate::catalog::endpoints::valid_payload_url;

use super::model::ArtifactRole;

pub const VERSION_INDEX: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
pub const JAVA_INDEX: &str = "https://piston-meta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
pub const ASSET_ORIGIN: &str = "https://resources.download.minecraft.net/";
pub const FABRIC_META: &str = "https://meta.fabricmc.net/";
pub const QUILT_META: &str = "https://meta.quiltmc.org/";
pub const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/";
pub const NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases/";

#[derive(Debug, Clone, Default)]
pub struct Endpoints {
    fixture: Option<Url>,
}

impl Endpoints {
    pub fn production() -> Self {
        Self::default()
    }

    pub fn fixture(origin: Url) -> io::Result<Self> {
        if origin.scheme() != "http"
            || !matches!(origin.host_str(), Some("127.0.0.1" | "[::1]"))
            || origin.path() != "/"
            || !clean(&origin)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid fixture origin",
            ));
        }
        Ok(Self {
            fixture: Some(origin),
        })
    }

    pub fn allows(&self, role: ArtifactRole, url: &Url) -> bool {
        use ArtifactRole as R;
        if url.scheme() != "https" || url.port_or_known_default() != Some(443) || !clean(url) {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        match role {
            R::MinecraftMetadata | R::JavaMetadata => {
                matches!(host, "piston-meta.mojang.com" | "launchermeta.mojang.com")
            }
            R::Game | R::Java => matches!(host, "piston-data.mojang.com" | "launcher.mojang.com"),
            R::Asset => host == "resources.download.minecraft.net",
            R::MinecraftLibrary => host == "libraries.minecraft.net",
            R::FabricMetadata => host == "meta.fabricmc.net",
            R::QuiltMetadata => host == "meta.quiltmc.org",
            R::ForgeMetadata => host == "maven.minecraftforge.net",
            R::NeoForgeMetadata => {
                host == "maven.neoforged.net" && url.path().starts_with("/releases/")
            }
            R::FabricLibrary => matches!(host, "maven.fabricmc.net" | "libraries.minecraft.net"),
            R::QuiltLibrary => matches!(
                host,
                "maven.quiltmc.org" | "maven.fabricmc.net" | "libraries.minecraft.net"
            ),
            R::ForgeLibrary => matches!(
                host,
                "maven.minecraftforge.net" | "libraries.minecraft.net" | "repo.maven.apache.org"
            ),
            R::NeoForgeLibrary => matches!(
                host,
                "maven.neoforged.net" | "libraries.minecraft.net" | "repo.maven.apache.org"
            ),
        }
    }

    pub(super) fn payload_origin(raw: &str) -> io::Result<Url> {
        if !valid_payload_url(raw) {
            return Err(disallowed());
        }
        Url::parse(raw).map_err(|_| disallowed())
    }

    pub(super) fn request_url(&self, role: Option<ArtifactRole>, logical: &Url) -> io::Result<Url> {
        if !role.map_or_else(
            || valid_payload_url(logical.as_str()),
            |role| self.allows(role, logical),
        ) {
            return Err(disallowed());
        }
        let Some(mut mapped) = self.fixture.clone() else {
            return Ok(logical.clone());
        };
        mapped.set_path(logical.path());
        mapped.set_query(logical.query());
        Ok(mapped)
    }
}

fn clean(url: &Url) -> bool {
    url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.as_str().len() <= 2048
}

fn disallowed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "disallowed artifact origin")
}
