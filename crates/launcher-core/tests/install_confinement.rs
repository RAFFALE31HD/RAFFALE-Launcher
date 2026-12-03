use std::io;

use launcher_core::install::archive::{
    ArchiveLimits, extract_native_archive, resolve_runtime_links,
};
use tokio_util::sync::CancellationToken;

#[path = "support/install.rs"]
mod support;

#[test]
fn rejects_unsafe_archive_paths_without_replacing_existing_files() {
    let root = tempfile::tempdir().unwrap();
    let destination = root.path().join("natives");
    for entries in [
        vec![("allowed.dll", b"ok".as_slice()), ("../escape", b"bad")],
        vec![("Example.dll", b"one".as_slice()), ("example.dll", b"two")],
        vec![("Folder", b"file".as_slice()), ("folder/child", b"child")],
        vec![("C:/outside.dll", b"bad".as_slice())],
        vec![("nested/AUX.dll", b"bad".as_slice())],
    ] {
        assert!(
            extract_native_archive(
                &support::archive(&entries),
                &destination,
                &[],
                ArchiveLimits::default(),
                &CancellationToken::new(),
            )
            .is_err()
        );
        assert!(!destination.exists());
        assert!(!root.path().join("escape").exists());
    }
}

#[test]
fn applies_native_excludes_and_limits_before_promotion() {
    let root = tempfile::tempdir().unwrap();
    let destination = root.path().join("natives");
    let archive = support::archive(&[("META-INF/NOTICE", b"skip"), ("library.dll", b"bytes")]);
    let error = extract_native_archive(
        &archive,
        &destination,
        &["META-INF/"],
        ArchiveLimits {
            entries: 8,
            file_bytes: 16,
            total_bytes: 4,
        },
        &CancellationToken::new(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(!destination.exists());
    extract_native_archive(
        &archive,
        &destination,
        &["META-INF/"],
        ArchiveLimits::default(),
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(destination.join("library.dll")).unwrap(),
        b"bytes"
    );
    assert!(!destination.join("META-INF").exists());
}

#[test]
fn runtime_links_resolve_inside_the_tree_and_reject_cycles_and_escapes() {
    let files = ["lib/actual"];
    let links = [("bin/java", "../lib/alias"), ("lib/alias", "actual")];
    let resolved = resolve_runtime_links(&files, &[], &links).unwrap();
    assert_eq!(resolved["bin/java"], "lib/actual");
    for unsafe_links in [
        [("bin/java", "../lib/alias"), ("lib/alias", "../bin/java")],
        [("bin/java", "../../outside"), ("lib/alias", "actual")],
        [("bin/java", "/outside"), ("lib/alias", "actual")],
    ] {
        assert!(resolve_runtime_links(&files, &[], &unsafe_links).is_err());
    }
}
