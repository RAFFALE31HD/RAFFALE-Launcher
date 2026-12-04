use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Cursor, Read as _},
    num::NonZeroUsize,
};

use launcher_core::{
    catalog::{FileHashes, ManagedFile, Side, decode_manifest},
    install::model::hex,
};
use sha1::Sha1;
use sha2::{Digest as _, Sha256, Sha512};

use url::Url;

#[path = "support/modpacks.rs"]
mod support;
use support::{
    Fixtures, PACK_ID, PAYLOAD_PREFIX, Publication, fixture, interrupted_origin, write_fault,
};

#[tokio::test]
async fn signed_publication_sequence_resolves_releases_and_withdraws_pack() {
    let fixtures = Fixtures::new().await;
    let catalog = fixtures.catalog_service();

    for (publication, version, revision, priority) in
        [(Publication::V1, "1", 1, 3), (Publication::V2, "2", 2, 2)]
    {
        publication.mount(&fixtures.server, priority).await;
        let view = catalog.refresh().await;
        assert_eq!(view.publication_revision, Some(revision));
        assert_eq!(view.cards.len(), 1);
        assert_eq!(view.cards[0].current_version, version);
        let release = catalog
            .installation_release(PACK_ID, version, revision)
            .await
            .unwrap();
        assert_eq!(release.pack_id, PACK_ID);
        assert_eq!(release.version, version);
    }

    Publication::Withdrawn.mount(&fixtures.server, 1).await;
    let view = catalog.refresh().await;
    assert_eq!(view.publication_revision, Some(3));
    assert_eq!(view.cards, []);
}

#[test]
fn payloads_and_archives_match_signed_release_inventories() {
    let before = validate_release(Publication::V1, 1);
    let after = validate_release(Publication::V2, 2);

    let transfers: Vec<_> = after
        .direct
        .iter()
        .filter(|(path, name)| before.direct.get(*path) != Some(*name))
        .map(|(_, name)| name.as_str())
        .collect();
    assert_eq!(transfers, ["added.txt", "changed-v2.txt"]);
    assert!(before.active.contains_key("mods/retired.jar"));
    assert!(!after.active.contains_key("mods/retired.jar"));
    assert_eq!(
        before.active["mods/stable.jar"],
        after.active["mods/stable.jar"]
    );
    assert!(before.active.contains_key("mods/optional.jar"));
    assert!(!before.active.contains_key("shaderpacks/optional.zip"));
    assert!(!before.active.contains_key("mods/server.jar"));
    assert!(!before.active.contains_key("config/server.properties"));
}

#[derive(Default)]
struct Inventory {
    active: BTreeMap<String, String>,
    direct: BTreeMap<String, String>,
}

fn validate_release(publication: Publication, version: u8) -> Inventory {
    let [(_, bytes)] = publication.signed().manifests else {
        panic!("expected one manifest for release {version}");
    };
    let manifest = decode_manifest(bytes).unwrap();
    let overrides = manifest.overrides.unwrap();
    let mut inventory = Inventory::default();
    for file in manifest.files.iter().chain(&overrides.files) {
        let name = payload_name(file.downloads.as_ref().unwrap());
        verify_bytes(
            file.hashes.as_ref().unwrap(),
            file.size,
            &payload_bytes(&name),
        );
        if is_active(file) {
            assert!(
                inventory
                    .direct
                    .insert(file.path.clone(), name.clone())
                    .is_none()
            );
            assert!(inventory.active.insert(file.path.clone(), name).is_none());
        }
    }

    let recipe: BTreeMap<String, String> =
        serde_json::from_slice(&fixture(&format!("overrides-v{version}.json"))).unwrap();
    let [bundle] = overrides.archives.as_slice() else {
        panic!("expected one archive for release {version}");
    };
    let bytes = payload_bytes(&payload_name(&bundle.downloads));
    verify_bytes(bundle.hashes.as_ref().unwrap(), bundle.size, &bytes);
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let expected: BTreeSet<_> = recipe.keys().cloned().collect();
    assert_eq!(zip.len(), expected.len());
    assert_eq!(
        zip.file_names()
            .map(|name| name.unwrap().into_owned())
            .collect::<BTreeSet<_>>(),
        expected
    );
    assert_eq!(bundle.entries.len(), expected.len());
    assert_eq!(
        bundle
            .entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<BTreeSet<_>>(),
        expected
    );
    for file in &bundle.entries {
        let name = &recipe[&file.path];
        let mut entry = zip.by_name(&file.path).unwrap();
        assert!(entry.is_file());
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, payload_bytes(name));
        verify_bytes(file.hashes.as_ref().unwrap(), file.size, &bytes);
        if is_active(file) {
            assert!(
                inventory
                    .active
                    .insert(file.path.clone(), name.clone())
                    .is_none()
            );
        }
    }

    let expected: BTreeMap<String, String> =
        serde_json::from_slice(&fixture(&format!("expected-v{version}.json"))).unwrap();
    assert_eq!(inventory.active, expected);
    inventory
}

fn is_active(file: &ManagedFile) -> bool {
    file.side != Side::Server && (!file.optional || file.default_enabled == Some(true))
}

fn payload_name(downloads: &[String]) -> String {
    let [url] = downloads else {
        panic!("expected one source for each checked-in payload");
    };
    let url = Url::parse(url).unwrap();
    url.path().strip_prefix(PAYLOAD_PREFIX).unwrap().to_owned()
}

fn payload_bytes(name: &str) -> Vec<u8> {
    fixture(&format!("payloads/{name}"))
}

fn verify_bytes(hashes: &FileHashes, size: u64, bytes: &[u8]) {
    assert_eq!(size, bytes.len() as u64);
    let FileHashes::Digests(hashes) = hashes else {
        panic!("expected valid fixture digests");
    };
    match (&hashes.sha512, &hashes.sha1, &hashes.sha256) {
        (Some(sha512), None, None) => assert_eq!(*sha512, hex(&Sha512::digest(bytes))),
        (None, Some(sha1), Some(sha256)) => {
            assert_eq!(*sha1, hex(&Sha1::digest(bytes)));
            assert_eq!(*sha256, hex(&Sha256::digest(bytes)));
        }
        _ => panic!("expected SHA-512 or the SHA-1 and SHA-256 pair"),
    }
}

#[test]
fn injected_write_error_fires_once_at_selected_boundary() {
    let mut write = write_fault(NonZeroUsize::new(2).unwrap(), io::ErrorKind::StorageFull);
    write().unwrap();
    assert_eq!(write().unwrap_err().kind(), io::ErrorKind::StorageFull);
    write().unwrap();
}

#[tokio::test]
async fn interrupted_origin_reports_a_partial_transfer() {
    let (origin, task) = interrupted_origin(8, b"abcd".to_vec()).await;
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.content_length(), Some(8));
    let mut prefix = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => prefix.extend_from_slice(&chunk),
            Ok(None) => panic!("expected an interrupted body"),
            Err(_) => break,
        }
    }
    task.await.unwrap().unwrap();
    assert_eq!(prefix, b"abcd");
}
