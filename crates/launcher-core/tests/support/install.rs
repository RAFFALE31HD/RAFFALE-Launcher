#![allow(dead_code)]

use std::io::{Cursor, Write};

use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};
use zip::{ZipWriter, write::SimpleFileOptions};

pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/install")
            .join(name),
    )
    .unwrap()
}

pub fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, contents) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(contents).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

pub async fn response(server: &MockServer, route: &str, response: ResponseTemplate, requests: u64) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(response)
        .expect(requests)
        .mount(server)
        .await;
}

/// Deterministic processor substitute for the offline installation matrix.
pub struct ProcessorFixture {
    pub output: Result<Vec<u8>, std::io::ErrorKind>,
}

impl ProcessorFixture {
    pub fn run(self, stage: &std::path::Path) -> std::io::Result<()> {
        let bytes = self.output.map_err(std::io::Error::from)?;
        std::fs::write(stage.join("processor-output.jar"), bytes)
    }
}
