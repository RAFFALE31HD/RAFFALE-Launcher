#![allow(dead_code)]

use std::{io, num::NonZeroUsize, path::Path};

use launcher_core::{
    catalog::{CatalogService, CatalogSource, decode_manifest},
    install::endpoints::Endpoints,
};
use tempfile::TempDir;
use tokio::{io::AsyncWriteExt, net::TcpListener, task::JoinHandle};
use url::Url;
use wiremock::{
    Mock, MockServer, Respond,
    matchers::{method, path},
};

#[path = "catalog.rs"]
mod catalog;

pub use catalog::ORIGIN;

pub const KEY: &str = include_str!("../fixtures/modpacks/fixture.pub");
pub const PACK_ID: &str = "fixture-pack";
pub const PAYLOAD_PREFIX: &str = "/modpack-fixtures/";

pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/modpacks")
            .join(name),
    )
    .unwrap()
}

#[derive(Debug)]
pub struct Fixtures {
    pub server: MockServer,
    pub config: TempDir,
    pub data: TempDir,
}

impl Fixtures {
    pub async fn new() -> Self {
        Self {
            server: MockServer::start().await,
            config: tempfile::tempdir().unwrap(),
            data: tempfile::tempdir().unwrap(),
        }
    }

    pub fn catalog_service(&self) -> CatalogService {
        catalog_service(&self.server, KEY, self.config.path(), self.data.path())
    }

    pub fn endpoints(&self) -> Endpoints {
        Endpoints::fixture(self.server.uri().parse().unwrap()).unwrap()
    }
}

pub fn catalog_service(
    server: &MockServer,
    key: &str,
    config: &Path,
    data: &Path,
) -> CatalogService {
    CatalogService::new(
        CatalogSource::fixture(ORIGIN, key, server.uri().parse().unwrap()),
        config.to_path_buf(),
        Some(data.to_path_buf()),
    )
}

/// Replace a previously mounted response by giving the new response higher priority
/// (a lower numeric value). Custom responders can inject delays, failures, or state changes.
pub async fn response(
    server: &MockServer,
    route: &str,
    responder: impl Respond + 'static,
    priority: u8,
) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(responder)
        .with_priority(priority)
        .mount(server)
        .await;
}

#[derive(Debug, Clone, Copy)]
pub struct SignedPublication<'a> {
    pub catalog: &'a [u8],
    pub signature: &'a [u8],
    pub manifests: &'a [(&'a str, &'a [u8])],
}

/// Mount arbitrary signed inputs. Use a common priority for all routes in a publication.
pub async fn publication(server: &MockServer, signed: SignedPublication<'_>, priority: u8) {
    for &(route, bytes) in signed.manifests {
        catalog::response(server, route, bytes, priority).await;
    }
    catalog::response(server, "/catalog.json.minisig", signed.signature, priority).await;
    catalog::response(server, "/catalog.json", signed.catalog, priority).await;
}

#[derive(Debug, Clone, Copy)]
pub enum Publication {
    V1,
    V2,
    Withdrawn,
}

impl Publication {
    pub fn signed(self) -> SignedPublication<'static> {
        use self::Publication::{V1, V2, Withdrawn};

        match self {
            V1 => SignedPublication {
                catalog: include_bytes!("../fixtures/modpacks/catalog-v1.json"),
                signature: include_bytes!("../fixtures/modpacks/catalog-v1.json.minisig"),
                manifests: &[(
                    "/packs/fixture-pack/1.json",
                    include_bytes!("../fixtures/modpacks/manifest-v1.json"),
                )],
            },
            V2 => SignedPublication {
                catalog: include_bytes!("../fixtures/modpacks/catalog-v2.json"),
                signature: include_bytes!("../fixtures/modpacks/catalog-v2.json.minisig"),
                manifests: &[(
                    "/packs/fixture-pack/2.json",
                    include_bytes!("../fixtures/modpacks/manifest-v2.json"),
                )],
            },
            Withdrawn => SignedPublication {
                catalog: include_bytes!("../fixtures/modpacks/catalog-withdrawn.json"),
                signature: include_bytes!("../fixtures/modpacks/catalog-withdrawn.json.minisig"),
                manifests: &[],
            },
        }
    }

    /// Mount the catalog, manifests, and their declared downloadable payloads.
    pub async fn mount(self, server: &MockServer, priority: u8) {
        let signed = self.signed();
        for &(_, bytes) in signed.manifests {
            let manifest = decode_manifest(bytes).unwrap();
            let direct = manifest.files.iter().chain(
                manifest
                    .overrides
                    .iter()
                    .flat_map(|overrides| &overrides.files),
            );
            let archives = manifest
                .overrides
                .iter()
                .flat_map(|overrides| &overrides.archives);
            for url in direct
                .flat_map(|file| file.downloads.iter().flatten())
                .chain(archives.flat_map(|archive| &archive.downloads))
            {
                let url = Url::parse(url).unwrap();
                let route = url.path();
                let name = route.strip_prefix(PAYLOAD_PREFIX).unwrap();
                catalog::response(
                    server,
                    route,
                    fixture(&format!("payloads/{name}")),
                    priority,
                )
                .await;
            }
        }
        publication(server, signed, priority).await;
    }
}

/// Fail once at the selected write boundary, then allow a retry.
pub fn write_fault(at: NonZeroUsize, kind: io::ErrorKind) -> impl FnMut() -> io::Result<()> {
    let mut remaining = at.get();
    move || {
        let Some(next) = remaining.checked_sub(1) else {
            return Ok(());
        };
        remaining = next;
        if remaining == 0 {
            return Err(kind.into());
        }
        Ok(())
    }
}

/// Serve a single loopback response that closes before sending its entire advertised body.
/// Await the returned task after the request to check that the fixture sent the prefix.
pub async fn interrupted_origin(
    advertised_size: usize,
    prefix: Vec<u8>,
) -> (Url, JoinHandle<io::Result<()>>) {
    use tokio::io::{AsyncBufReadExt, BufReader};

    assert!(prefix.len() < advertised_size);
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let origin = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await?;
        let mut socket = BufReader::new(socket);
        let mut line = String::new();
        loop {
            line.clear();
            if socket.read_line(&mut line).await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if line == "\r\n" {
                break;
            }
        }
        let mut socket = socket.into_inner();
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {advertised_size}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .await?;
        socket.write_all(&prefix).await?;
        socket.shutdown().await
    });
    (origin, task)
}
