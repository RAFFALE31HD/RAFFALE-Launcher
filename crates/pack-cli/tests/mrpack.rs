use std::{fs, io::Write as _, path::Path};

use launcher_core::catalog::{Loader, Side};
use pack_cli::import::import;
use serde_json::{Value, json};
use zip::{ZipWriter, write::SimpleFileOptions};

fn index(files: &[Value]) -> Value {
    json!({
        "formatVersion": 1, "game": "minecraft", "versionId": "upstream-1",
        "name": "Modrinth fixture", "summary": "This is not RAFFALE card copy",
        "dependencies": {"minecraft": "1.21.1", "fabric-loader": "0.16.10"},
        "files": files,
    })
}

fn download(path: &str, env: Option<(&str, &str)>) -> Value {
    let mut file = json!({
        "path": path,
        "hashes": {"sha512": "Ab".repeat(64), "sha1": "Cd".repeat(20)},
        "downloads": ["https://cdn.modrinth.com/first.jar", "https://cdn.modrinth.com/second.jar"],
        "fileSize": 17,
    });
    if let Some((client, server)) = env {
        file["env"] = json!({"client": client, "server": server});
    }
    file
}

fn archive(path: &Path, index: &[u8], files: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
    let options = SimpleFileOptions::default();
    zip.start_file("modrinth.index.json", options).unwrap();
    zip.write_all(index).unwrap();
    for (name, bytes) in files {
        if name.ends_with('/') {
            zip.add_directory(*name, options).unwrap();
        } else {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
    }
    zip.finish().unwrap();
}

fn parse(path: &Path) -> pack_cli::error::Result<pack_cli::import::Import> {
    import(path, "1.21.1", Loader::Fabric, "0.16.10")
}

#[test]
fn preserves_ordered_sources_integrity_and_environment_policy() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("fixture.mrpack");
    let mut server = download("mods/server.jar", Some(("unsupported", "required")));
    server["hashes"].as_object_mut().unwrap().remove("sha1");
    let index = index(&[
        download("mods/both.jar", None),
        download("mods/client.jar", Some(("optional", "unsupported"))),
        download("mods/optional.jar", Some(("optional", "optional"))),
        server,
    ]);
    archive(&path, &serde_json::to_vec(&index).unwrap(), &[]);
    let imported = parse(&path).unwrap();
    let [both, client, optional, server] = imported.downloads.as_slice() else {
        panic!("expected four imported downloads");
    };
    assert_eq!(both.destination, "mods/both.jar");
    assert_eq!(both.size, 17);
    assert_eq!(both.sha512, "ab".repeat(64));
    assert_eq!(both.sha1.as_deref(), Some("cd".repeat(20).as_str()));
    assert_eq!(
        both.sources,
        [
            "https://cdn.modrinth.com/first.jar",
            "https://cdn.modrinth.com/second.jar"
        ]
    );
    assert_eq!(
        (both.side, both.optional, both.default_enabled),
        (Side::Both, false, None)
    );
    assert_eq!(
        (client.side, client.optional, client.default_enabled),
        (Side::Client, true, Some(false))
    );
    assert_eq!((optional.side, optional.optional), (Side::Both, true));
    assert_eq!(
        (server.side, server.optional, server.sha1.as_deref()),
        (Side::Server, false, None)
    );
    assert!(imported.overrides.is_empty());
    assert!(import(&path, "1.21.2", Loader::Fabric, "0.16.10").is_err());
    assert!(import(&path, "1.21.1", Loader::Quilt, "0.16.10").is_err());
    assert!(import(&path, "1.21.1", Loader::Fabric, "0.16.11").is_err());
}

#[test]
fn maps_all_supported_loader_dependency_names() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("fixture.mrpack");
    for (key, loader) in [
        ("forge", Loader::Forge),
        ("neoforge", Loader::Neoforge),
        ("quilt-loader", Loader::Quilt),
    ] {
        let mut index = index(&[]);
        index["dependencies"] = json!({"minecraft": "1.21.1", key: "loader-1"});
        archive(&path, &serde_json::to_vec(&index).unwrap(), &[]);
        assert!(import(&path, "1.21.1", loader, "loader-1").is_ok());
    }
}

#[test]
fn streams_validated_overrides_and_merges_identical_layers() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("fixture.mrpack");
    archive(
        &path,
        &serde_json::to_vec(&index(&[])).unwrap(),
        &[
            ("overrides/config/", b""),
            ("overrides/config/shared.txt", b"shared"),
            ("client-overrides/config/shared.txt", b"shared"),
            ("client-overrides/config/client.txt", b"client"),
            ("server-overrides/config/server.txt", b"server"),
            ("client-overrides/config/merged.txt", b"merged"),
            ("server-overrides/config/merged.txt", b"merged"),
        ],
    );
    let mut imported = parse(&path).unwrap();
    let expected = [
        ("config/client.txt", Side::Client, b"client"),
        ("config/merged.txt", Side::Both, b"merged"),
        ("config/server.txt", Side::Server, b"server"),
        ("config/shared.txt", Side::Both, b"shared"),
    ];
    assert_eq!(imported.overrides.len(), expected.len());
    for (position, (destination, side, bytes)) in expected.into_iter().enumerate() {
        let member = &imported.overrides[position];
        assert_eq!(member.destination, destination);
        assert_eq!(member.side, side);
        assert_eq!(member.size, bytes.len() as u64);
        assert!(member.member.ends_with(destination));
        let mut copied = Vec::new();
        imported.copy_override(position, &mut copied).unwrap();
        assert_eq!(copied, bytes);
    }
    assert!(
        imported
            .copy_override(expected.len(), &mut Vec::new())
            .is_err()
    );
}

#[test]
fn rejects_conflicts_and_nonportable_members() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("fixture.mrpack");
    let empty = serde_json::to_vec(&index(&[])).unwrap();
    for names in [
        vec!["overrides/config/x", "client-overrides/config/x"],
        vec!["client-overrides/config/x", "server-overrides/config/x"],
        vec!["overrides/config/X", "overrides/config/x"],
        vec!["overrides/config/a", "server-overrides/config/a/child"],
        vec!["overrides/config/../file"],
        vec!["overrides/config\\file"],
        vec!["overrides/config/NUL.txt"],
        vec!["overrides/options.txt"],
        vec!["unrecognized/secret-name"],
    ] {
        let entries: Vec<_> = names
            .iter()
            .zip([b"a", b"b"])
            .map(|(&name, bytes)| (name, &bytes[..]))
            .collect();
        archive(&path, &empty, &entries);
        let error = parse(&path).unwrap_err().to_string();
        assert!(!error.contains("secret-name"));
    }
    let with_download = serde_json::to_vec(&index(&[download("config/x", None)])).unwrap();
    archive(&path, &with_download, &[("overrides/config/x", b"a")]);
    assert!(parse(&path).is_err());

    // The writer rejects exact duplicate names. Rename an equal-length entry in both headers.
    archive(
        &path,
        &empty,
        &[("overrides/config/a", b"a"), ("overrides/config/b", b"b")],
    );
    let mut raw = fs::read(&path).unwrap();
    let needle = b"overrides/config/b";
    let mut cursor = 0;
    while let Some(start) = raw[cursor..]
        .windows(needle.len())
        .position(|bytes| bytes == needle)
    {
        cursor += start + needle.len();
        raw[cursor - 1] = b'a';
    }
    fs::write(&path, raw).unwrap();
    assert!(parse(&path).is_err());
}

#[test]
fn rejects_unrepresentable_index_policy_and_invalid_integrity() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("fixture.mrpack");
    let fixture = index(&[download("mods/a.jar", None)]);
    for (key, value) in [
        ("formatVersion", json!(2)),
        ("game", json!("other")),
        (
            "dependencies",
            json!({"minecraft":"1.21.1","fabric-loader":"0.16.10","forge":"1"}),
        ),
        ("futurePolicy", json!(true)),
    ] {
        let mut modified = fixture.clone();
        modified[key] = value;
        archive(&path, &serde_json::to_vec(&modified).unwrap(), &[]);
        assert!(parse(&path).is_err(), "{key}");
    }
    for (key, value) in [
        ("env", json!({"client":"required","server":"optional"})),
        (
            "env",
            json!({"client":"unsupported","server":"unsupported"}),
        ),
        ("env", Value::Null),
        ("hashes", json!({"sha512":"bad"})),
        ("hashes", json!({"sha512":"a".repeat(128),"sha1":"bad"})),
        ("fileSize", json!(-1)),
        ("downloads", json!([])),
        (
            "downloads",
            json!(["https://cdn.modrinth.com/file?token=leak-me"]),
        ),
        (
            "downloads",
            json!(["https://cdn.modrinth.com/path with spaces.jar"]),
        ),
        ("path", json!("mods/../outside.jar")),
    ] {
        let mut modified = fixture.clone();
        modified["files"][0][key] = value;
        archive(&path, &serde_json::to_vec(&modified).unwrap(), &[]);
        assert!(
            !parse(&path).unwrap_err().to_string().contains("leak-me"),
            "{key}"
        );
    }
    let raw = r#"{"formatVersion":1,"game":"minecraft","versionId":"test","name":"test","files":[],"dependencies":{"minecraft":"1.21.1","minecraft":"1.21.1","fabric-loader":"0.16.10"}}"#;
    archive(&path, raw.as_bytes(), &[]);
    assert!(parse(&path).is_err());
}

#[test]
fn rejects_oversized_archive_and_index() {
    use launcher_core::install::archive::ArchiveLimits;

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("fixture.mrpack");
    let disk_limit = ArchiveLimits::default().total_bytes;
    fs::File::create(&path)
        .unwrap()
        .set_len(disk_limit + 1)
        .unwrap();
    assert!(parse(&path).unwrap_err().to_string().contains("size limit"));

    let oversized = vec![b' '; pack_cli::bundle::MANIFEST_LIMIT + 1];
    archive(&path, &oversized, &[]);
    assert!(
        parse(&path)
            .unwrap_err()
            .to_string()
            .contains("index size limit")
    );
}

#[test]
fn rejects_symlink_and_corrupted_override_contents() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("fixture.mrpack");
    let empty = serde_json::to_vec(&index(&[])).unwrap();

    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("modrinth.index.json", options).unwrap();
    zip.write_all(&empty).unwrap();
    zip.add_symlink("overrides/config/link", "../../../elsewhere", options)
        .unwrap();
    zip.finish().unwrap();
    assert!(parse(&path).is_err());

    let payload = b"unique-uncompressed-override-test-payload";
    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file("modrinth.index.json", options).unwrap();
    zip.write_all(&empty).unwrap();
    zip.start_file("overrides/config/regular", options).unwrap();
    zip.write_all(payload).unwrap();
    zip.finish().unwrap();
    let mut raw = fs::read(&path).unwrap();
    let position = raw
        .windows(payload.len())
        .position(|bytes| bytes == payload)
        .unwrap();
    raw[position] ^= 1;
    fs::write(&path, raw).unwrap();
    assert!(parse(&path).is_err());
}

#[test]
fn cli_build_emits_and_verifies_an_approved_imported_override() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    archive(
        &root.join("fixture.mrpack"),
        &serde_json::to_vec(&index(&[])).unwrap(),
        &[(
            "client-overrides/config/fixture.txt",
            b"owned configuration",
        )],
    );
    fs::write(
        root.join("pack.toml"),
        r#"
schema_version = 1
pack_id = "imported-fixture"
release_version = "v1"
minecraft_version = "1.21.1"
loader = "fabric"
loader_version = "0.16.10"
name = "Fixture"
description = "Imported override fixture"
override_redistribution_evidence = "Fixture owned by the maintainer"
"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_pack-cli"))
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    run(&[
        "build",
        "--input",
        "pack.toml",
        "--mrpack",
        "fixture.mrpack",
        "--out",
        "bundle",
        "--origin",
        "https://catalog.launcher.raffale.fr/catalog.json",
        "--bootstrap",
    ]);
    run(&["verify", "--bundle", "bundle", "--mode", "local"]);
    let bundle = pack_cli::bundle::Bundle::open(&root.join("bundle")).unwrap();
    let overrides = bundle.manifest().unwrap().overrides.unwrap();
    let [entry] = overrides.files.as_slice() else {
        panic!("expected one imported override");
    };
    assert_eq!(entry.path, "config/fixture.txt");
    assert_eq!(entry.side, Side::Client);
}
