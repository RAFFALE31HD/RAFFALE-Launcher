#![allow(dead_code)]

use launcher_core::catalog::{CatalogService, CatalogSource};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

pub const ORIGIN: &str = "https://catalog.launcher.raffale.fr/catalog.json";
pub const KEY: &str = include_str!("../fixtures/catalog/fixture.pub");

pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/catalog")
            .join(name),
    )
    .unwrap()
}

pub async fn response(server: &MockServer, url: &str, data: impl Into<Vec<u8>>, priority: u8) {
    Mock::given(method("GET"))
        .and(path(url))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(data))
        .with_priority(priority)
        .mount(server)
        .await;
}

pub async fn publication(server: &MockServer, name: &str, priority: u8) {
    response(
        server,
        "/catalog.json",
        fixture(&format!("{name}.json")),
        priority,
    )
    .await;
    response(
        server,
        "/catalog.json.minisig",
        fixture(&format!("{name}.json.minisig")),
        priority,
    )
    .await;
}

pub fn service(server: &MockServer, folder: &std::path::Path) -> CatalogService {
    CatalogService::new(
        CatalogSource::fixture(ORIGIN, KEY, server.uri().parse().unwrap()),
        folder.to_path_buf(),
        Some(folder.to_path_buf()),
    )
}
