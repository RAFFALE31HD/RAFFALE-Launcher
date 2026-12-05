use std::{fs, io::Read as _, path::Path};

use pack_cli::{
    error::Error,
    workspace::{Workspace, open_input, read_input, staging_parent},
};

#[test]
fn diagnostics_keep_safe_context_and_discard_untrusted_entries() {
    let error = Error::entry("verify", "mods/Example-1.0.jar", "digest mismatch");
    let display = error.to_string();
    for context in ["verify", "mods/Example-1.0.jar", "digest mismatch"] {
        assert!(display.contains(context));
    }
    for entry in [
        "https://name:secret@example.test/file?token=secret",
        "/home/operator/secret.txt",
        "C:\\Users\\operator\\secret.txt",
        "../secret.txt",
        "mods/x.jar?token=secret",
        "mods/token=secret.jar",
        "mods/user@secret.jar",
        "mods/%73ecret.jar",
        "mods/x.jar\nsecret",
    ] {
        let error = Error::entry("verify", entry, "digest mismatch");
        assert_eq!(
            error.to_string(),
            Error::new("verify", "digest mismatch").to_string()
        );
        assert!(!format!("{error:?}").contains("secret"));
    }
}

#[test]
fn workspace_creates_and_reads_public_and_control_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("bundle");
    assert!(Workspace::open(&root).is_err());
    let workspace = Workspace::create(&root).unwrap();
    assert_eq!(workspace.root(), root);
    assert_eq!(
        workspace.path("public/catalog.json").unwrap(),
        root.join("public/catalog.json")
    );
    assert!(!root.join("public").exists());
    let receipt = workspace
        .prepare_path("control/receipts/build.json")
        .unwrap();
    assert!(receipt.parent().unwrap().is_dir());
    assert!(!receipt.exists());
    assert_eq!(
        workspace
            .optional_read("public/catalog.minisig", 8)
            .unwrap(),
        None
    );
    assert!(workspace.read("public/catalog.minisig", 8).is_err());
    workspace.write("public/catalog.json", b"old").unwrap();
    #[cfg(unix)]
    let mut original = fs::File::open(root.join("public/catalog.json")).unwrap();
    workspace.write("public/catalog.json", b"new!").unwrap();
    #[cfg(unix)]
    {
        let mut old_bytes = Vec::new();
        original.read_to_end(&mut old_bytes).unwrap();
        assert_eq!(old_bytes, b"old");
    }
    assert_eq!(fs::read_dir(root.join("public")).unwrap().count(), 1);
    workspace.write("control/receipts/build.json", b"").unwrap();
    let reopened = Workspace::open(&root).unwrap();
    assert_eq!(reopened.read("public/catalog.json", 4).unwrap(), b"new!");
    assert_eq!(
        reopened.optional_read("public/catalog.json", 4).unwrap(),
        Some(b"new!".to_vec())
    );
    assert!(reopened.read("public/catalog.json", 3).is_err());
    assert!(reopened.optional_read("public/catalog.json", 3).is_err());
    assert_eq!(
        reopened.read("control/receipts/build.json", 0).unwrap(),
        [] as [u8; 0]
    );
    assert!(reopened.optional_read("public", 8).is_err());
    assert!(reopened.write("public", b"file").is_err());
    assert!(reopened.prepare_path("public/catalog.json/child").is_err());
    assert!(Workspace::create(&root.join("absent/child")).is_err());
    assert!(Workspace::open(&root.join("public/catalog.json")).is_err());
}

#[test]
fn workspace_rejects_nonportable_names_and_case_aliases() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let workspace = Workspace::open(&root).unwrap();
    for path in [
        "",
        "/public/file",
        "C:/public/file",
        "../file",
        "public/../file",
        "public/./file",
        "public//file",
        "public/file/",
        "public\\file",
        "public/NUL.txt",
        "public/file:stream",
        "public/file.",
        "public/file ",
        "public/ file",
        "public/\0file",
    ] {
        assert!(workspace.path(path).is_err(), "{path:?}");
        assert!(workspace.prepare_path(path).is_err(), "{path:?}");
        assert!(workspace.optional_read(path, 8).is_err(), "{path:?}");
    }
    assert!(!root.join("public").exists());
    workspace.write("public/Catalog.json", b"original").unwrap();
    assert!(workspace.write("Public/other.json", b"alias").is_err());
    assert!(workspace.optional_read("public/catalog.json", 8).is_err());
    assert_eq!(
        workspace.read("public/Catalog.json", 8).unwrap(),
        b"original"
    );
}

#[test]
fn explicit_input_is_independent_and_bounded() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let input = root.join("private credential input.txt");
    fs::write(&input, b"data").unwrap();
    let mut bytes = Vec::new();
    open_input(&input).unwrap().read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"data");
    assert_eq!(read_input(&input, 4).unwrap(), b"data");
    assert!(read_input(&input, 3).is_err());
    assert!(open_input(&root).is_err());
    let error = open_input(&root.join("missing-private-credential.txt")).unwrap_err();
    assert!(!error.to_string().contains("private-credential"));
    assert!(open_input(Path::new("")).is_err());
}

#[test]
fn declared_paths_only_yield_requested_existing_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let workspace = Workspace::open(&root).unwrap();
    workspace.write("public/catalog.json", b"catalog").unwrap();
    workspace.write("control/receipt.json", b"receipt").unwrap();

    let mut declared = workspace.declared_paths([
        "public/catalog.json",
        "public/missing.json",
        "public",
        "public/../control/receipt.json",
    ]);
    assert_eq!(
        declared.next().unwrap().unwrap(),
        root.join("public/catalog.json")
    );
    assert!(declared.next().unwrap().is_err());
    assert!(declared.next().unwrap().is_err());
    assert!(declared.next().unwrap().is_err());
    assert!(declared.next().is_none());
}

#[cfg(unix)]
#[test]
fn linked_files_and_directories_are_rejected_even_after_open() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let outside = root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("file"), b"external").unwrap();
    let bundle = root.join("bundle");
    let workspace = Workspace::create(&bundle).unwrap();
    workspace.write("public/file", b"internal").unwrap();
    symlink(&outside, bundle.join("control")).unwrap();
    assert!(Workspace::open(&bundle).is_err());
    assert!(workspace.path("control/file").is_err());
    assert!(workspace.write("control/new/file", b"bad").is_err());
    assert!(workspace.optional_read("control/missing", 8).is_err());
    assert!(open_input(&bundle.join("control/file")).is_err());
    assert!(Workspace::create(&bundle.join("control/new")).is_err());
    assert!(!outside.join("new").exists());
    fs::remove_file(bundle.join("control")).unwrap();

    let link = bundle.join("public/link");
    symlink("missing", &link).unwrap();
    assert!(workspace.optional_read("public/link", 8).is_err());
    assert!(workspace.write("public/link", b"bad").is_err());
    assert!(open_input(&link).is_err());
    fs::remove_file(&link).unwrap();
    fs::hard_link(outside.join("file"), &link).unwrap();
    assert!(Workspace::open(&bundle).is_err());
    assert!(workspace.read("public/link", 8).is_err());
    assert!(workspace.write("public/link", b"bad").is_err());
    assert!(open_input(&link).is_err());
    assert_eq!(fs::read(outside.join("file")).unwrap(), b"external");

    symlink(&bundle, root.join("aliased-root")).unwrap();
    assert!(Workspace::open(&root.join("aliased-root")).is_err());
    fs::rename(&bundle, root.join("old-bundle")).unwrap();
    symlink(&outside, &bundle).unwrap();
    assert!(workspace.read("file", 8).is_err());
    assert!(workspace.write("new", b"bad").is_err());
    assert!(!outside.join("new").exists());
}

#[test]
fn existing_case_collisions_are_rejected_on_case_sensitive_filesystems() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir(root.join("Public")).unwrap();
    if root.join("public").exists() {
        return;
    }
    fs::create_dir(root.join("public")).unwrap();
    assert!(Workspace::open(&root).is_err());
}

#[test]
fn staging_parent_requires_an_existing_directory() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    assert_eq!(staging_parent(&root).unwrap(), root);
    assert!(staging_parent(&root.join("missing")).is_err());
    let file = root.join("file");
    fs::write(&file, b"file").unwrap();
    assert!(staging_parent(&file).is_err());
    assert!(staging_parent(Path::new("")).is_err());
}

#[cfg(unix)]
#[test]
fn staging_parent_checks_the_selected_path_without_scanning_children() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let real = root.join("real");
    fs::create_dir(&real).unwrap();
    let link = root.join("link");
    symlink(&real, &link).unwrap();
    assert!(Workspace::open(&root).is_err());
    assert_eq!(staging_parent(&root).unwrap(), root);
    assert!(staging_parent(&link).is_err());
    fs::create_dir(real.join("child")).unwrap();
    assert!(staging_parent(&link.join("child")).is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn staging_parent_normalizes_macos_system_aliases() {
    for (alias, trusted_root) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
        let alias = Path::new(alias);
        let trusted_root = Path::new(trusted_root);
        if alias.canonicalize().unwrap() == trusted_root {
            assert_eq!(staging_parent(alias).unwrap(), trusted_root);
            assert_eq!(staging_parent(trusted_root).unwrap(), trusted_root);
        } else if fs::symlink_metadata(alias).unwrap().is_symlink() {
            assert!(staging_parent(alias).is_err());
        }
    }
}
