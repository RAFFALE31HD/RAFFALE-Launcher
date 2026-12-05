#![allow(dead_code)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use launcher_core::catalog::CatalogSource;
use minisign::KeyPair;
use tempfile::TempDir;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

pub const CATALOG_URL: &str = "https://catalog.launcher.raffale.fr/catalog.json";
pub const CATALOG_BYTES: &[u8] =
    include_bytes!("../../../launcher-core/tests/fixtures/catalog/empty.json");
pub const SIGNING_KEY_ENV: &str = "PACK_CLI_SIGNING_KEY";
pub const PASSPHRASE_ENV: &str = "PACK_CLI_SIGNING_PASSPHRASE";

pub struct Fixture {
    _root: TempDir,
    pub workspace: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        fs::create_dir(&workspace).unwrap();
        Self {
            _root: root,
            workspace,
        }
    }

    pub fn capture(&self, command: &mut Command) -> Output {
        command.current_dir(&self.workspace).output().unwrap()
    }
}

pub struct SigningFixture {
    file: tempfile::NamedTempFile,
    pub public_key: String,
    pub encrypted: String,
    pub passphrase: &'static str,
    key_comment: &'static str,
}

impl SigningFixture {
    pub fn new() -> Self {
        let passphrase = " pack-cli-passphrase-canary ";
        let key_comment = "pack-cli-private-key-comment-canary";
        let key = KeyPair::generate_encrypted_keypair(Some(passphrase.to_owned())).unwrap();
        let encrypted = key.sk.to_box(Some(key_comment)).unwrap().into_string();
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), &encrypted).unwrap();
        Self {
            file,
            public_key: key.pk.to_base64(),
            encrypted,
            passphrase,
            key_comment,
        }
    }

    pub fn path(&self) -> &Path {
        self.file.path()
    }

    pub fn catalog(&self) -> CatalogSource {
        CatalogSource::new(CATALOG_URL, &self.public_key).unwrap()
    }

    pub fn assert_redacted(&self, bytes: &[u8]) {
        for secret in [
            self.encrypted.lines().nth(1).unwrap(),
            self.key_comment,
            self.passphrase.trim(),
        ] {
            assert_redacted(bytes, secret.as_bytes());
        }
    }

    pub fn assert_output_redacted(&self, output: &Output) {
        self.assert_redacted(&output.stdout);
        self.assert_redacted(&output.stderr);
    }

    pub fn assert_tree_redacted(&self, directory: &Path) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            self.assert_redacted(entry.file_name().as_encoded_bytes());
            let kind = entry.file_type().unwrap();
            assert!(!kind.is_symlink(), "unexpected artifact symlink");
            if kind.is_dir() {
                self.assert_tree_redacted(&entry.path());
            } else {
                assert!(kind.is_file(), "unexpected artifact type");
                self.assert_redacted(&fs::read(entry.path()).unwrap());
            }
        }
    }
}

pub fn assert_redacted(bytes: &[u8], secret: &[u8]) {
    assert!(!secret.is_empty(), "empty secret canary");
    assert!(
        !bytes.windows(secret.len()).any(|window| window == secret),
        "secret canary leaked"
    );
}

pub async fn get_route(server: &MockServer, route: &str, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(response)
        .mount(server)
        .await;
}
