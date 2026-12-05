use std::fs;

use launcher_core::catalog::{Manifest, decode_manifest};
use pack_cli::{
    diff::{compare, review_digest},
    target::{Target, TargetKind},
};
use serde_json::{Value, json};

const CATALOG_URL: &str = "https://catalog.launcher.raffale.fr/packs/catalog.json";

fn manifest(version: &str, files: &[Value]) -> Value {
    json!({
        "schemaVersion": 1,
        "packId": "example-pack",
        "version": version,
        "minecraftVersion": "1.21",
        "loader": {"id": "fabric", "version": "0.16.0"},
        "files": files
    })
}

fn file(path: &str) -> Value {
    json!({
        "path": path,
        "downloads": ["https://cdn.modrinth.com/file.jar?token=fixture-secret"],
        "size": 12,
        "hashes": {"sha512": "a".repeat(128)},
        "side": "client",
        "optional": false
    })
}

fn decode(value: &Value) -> Manifest {
    decode_manifest(&serde_json::to_vec(value).unwrap()).unwrap()
}

#[test]
fn comparison_is_ordered_by_canonical_destination_and_has_no_approval_digest() {
    let mut before = manifest("1.0", &[file("mods/z.jar"), file("mods/b.jar")]);
    let mut changed = file("mods/b.jar");
    changed["hashes"]["sha512"] = json!("b".repeat(128));
    let mut after = manifest("2.0", &[changed, file("mods/A.jar")]);
    let diff = compare(Some(&decode(&before)), &decode(&after));
    assert!(diff.contains("example-pack") && diff.contains("1.0") && diff.contains("2.0"));
    assert!(diff.contains("+ \"mods/A.jar\""));
    assert!(diff.contains("~ \"mods/b.jar\"") && diff.contains("content"));
    assert!(diff.contains("- \"mods/z.jar\""));
    assert!(diff.find("mods/A.jar").unwrap() < diff.find("mods/b.jar").unwrap());
    assert!(diff.find("mods/b.jar").unwrap() < diff.find("mods/z.jar").unwrap());
    assert!(!diff.contains("review") && !diff.contains("fixture-secret"));

    before["files"].as_array_mut().unwrap().reverse();
    after["files"].as_array_mut().unwrap().reverse();
    assert_eq!(diff, compare(Some(&decode(&before)), &decode(&after)));

    let bootstrap = compare(None, &decode(&after));
    assert!(bootstrap.contains("bootstrap"));
    assert!(bootstrap.contains("+ \"mods/A.jar\"") && bootstrap.contains("+ \"mods/b.jar\""));
    assert!(!bootstrap.contains("review"));
}

#[test]
fn comparison_reports_runtime_and_policy_changes_without_echoing_urls() {
    let before = manifest("1.0", &[file("config/options.toml")]);
    let mut after = before.clone();
    after["minecraftVersion"] = json!("1.22");
    after["loader"] = json!({"id": "quilt", "version": "9.8.7"});
    after["javaMajor"] = json!(21);
    after["recommendedMemoryMiB"] = json!(4096);
    after["serverAddress"] = json!({"host": "play.example.com"});
    after["files"][0]["side"] = json!("both");
    after["files"][0]["optional"] = json!(true);
    after["files"][0]["defaultEnabled"] = json!(false);
    after["files"][0]["forceOverwrite"] = json!(true);
    after["files"][0]["downloads"] =
        json!(["https://cdn.modrinth.com/file.jar?token=replacement-secret"]);

    let diff = compare(Some(&decode(&before)), &decode(&after));
    for label in [
        "Minecraft",
        "1.22",
        "Loader",
        "Quilt",
        "9.8.7",
        "Java",
        "memory",
        "Server address",
        "side",
        "Both",
        "optional",
        "default enabled",
        "force overwrite",
        "download sources",
    ] {
        assert!(diff.contains(label), "missing {label:?} in {diff}");
    }
    assert!(!diff.contains("content"));
    assert!(!diff.contains("fixture-secret") && !diff.contains("replacement-secret"));
}

#[test]
fn comparison_covers_overrides_archive_members_and_packaging() {
    let mut member = file("config/archive.toml");
    member.as_object_mut().unwrap().remove("downloads");
    let mut before = manifest("1.0", &[]);
    before["overrides"] = json!({
        "files": [file("config/direct.toml")],
        "archives": [{
            "downloads": ["https://cdn.modrinth.com/config.zip"],
            "size": 100,
            "hashes": {"sha512": "a".repeat(128)},
            "entries": [member]
        }]
    });
    let mut after = before.clone();
    after["overrides"]["archives"][0]["hashes"]["sha512"] = json!("b".repeat(128));
    after["overrides"]["archives"][0]["entries"][0]["size"] = json!(13);
    after["overrides"]["files"][0]["forceOverwrite"] = json!(false);

    let diff = compare(Some(&decode(&before)), &decode(&after));
    let change = diff
        .lines()
        .find(|line| line.contains("config/archive.toml"))
        .unwrap();
    assert!(change.contains("content") && change.contains("archive"));
    assert!(!diff.contains("config/direct.toml"));
    assert!(!diff.contains("config.zip"));
}

#[test]
fn comparison_matches_case_only_destination_changes_by_canonical_path() {
    let before = decode(&manifest("1.0", &[file("mods/Example.jar")]));
    let after = decode(&manifest("1.1", &[file("mods/example.jar")]));
    let diff = compare(Some(&before), &after);
    assert!(diff.contains("~ \"mods/example.jar\": previous destination \"mods/Example.jar\""));
    assert!(!diff.lines().any(|line| line.starts_with(['+', '-'])));
}

fn github(url: &str) -> String {
    format!(
        "owner = \"Raffale\"\nrepository = \"PACKS\"\nbranch = \"Pages/Main\"\ndirectory = \"Public/Packs\"\ncatalog_url = \"{url}\"\n"
    )
}

fn s3() -> String {
    format!(
        "bucket = \"release-bucket\"\nregion = \"ca-central-1\"\nprefix = \"Public/Packs\"\ncatalog_url = \"{CATALOG_URL}\"\n"
    )
}

fn load(kind: TargetKind, config: &str) -> Target {
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), config).unwrap();
    Target::load(kind, file.path()).unwrap()
}

#[test]
fn review_digest_matches_fixed_wire_records_for_both_adapters() {
    let github = load(TargetKind::GitHub, &github(CATALOG_URL));
    let s3 = load(TargetKind::S3, &s3());
    assert_eq!(github.catalog_url().as_str(), CATALOG_URL);
    assert_eq!(s3.catalog_url().as_str(), CATALOG_URL);
    assert_eq!(
        review_digest(b"candidate\n", None, &github),
        "032cdb5be26a9ddaf0bb8bf8b12e777eb0fd41eb729bde56520afa28e316fbdd"
    );
    assert_eq!(
        review_digest(
            b"candidate\n",
            Some((b"old catalog", b"old signature")),
            &s3
        ),
        "07166f9ac0a0643d7ea75283e5bb89bdfc2d63e487b038a134c1ed2a36bfee4d"
    );
}

#[test]
fn review_digest_binds_exact_candidate_baseline_and_all_destination_fields() {
    let github_config = github(CATALOG_URL);
    let s3_config = s3();
    for (kind, config, changes) in [
        (
            TargetKind::GitHub,
            github_config.as_str(),
            &[
                ("Raffale", "other-owner"),
                ("PACKS", "other-repo"),
                ("Pages/Main", "pages/main"),
                ("Public/Packs", "public/packs"),
                ("/packs/", "/another/"),
            ][..],
        ),
        (
            TargetKind::S3,
            s3_config.as_str(),
            &[
                ("release-bucket", "other-bucket"),
                ("ca-central-1", "us-east-1"),
                ("Public/Packs", "public/packs"),
                ("/packs/", "/another/"),
            ][..],
        ),
    ] {
        let target = load(kind, config);
        let baseline = Some((&b"old catalog"[..], &b"old signature"[..]));
        let digest = review_digest(b"candidate\n", baseline, &target);
        assert_ne!(digest, review_digest(b"candidate", baseline, &target));
        assert_ne!(digest, review_digest(b"candidate\n", None, &target));
        for pair in [
            (&b"old catalog\n"[..], &b"old signature"[..]),
            (&b"old catalog"[..], &b"old signature\n"[..]),
        ] {
            assert_ne!(digest, review_digest(b"candidate\n", Some(pair), &target));
        }
        for (old, new) in changes {
            let changed = load(kind, &config.replace(old, new));
            assert_ne!(digest, review_digest(b"candidate\n", baseline, &changed));
        }
    }

    let original = load(TargetKind::GitHub, &github_config);
    let equivalent = load(
        TargetKind::GitHub,
        &format!(
            "# comment\n{}",
            github_config
                .replace("Raffale", "raffale")
                .replace("PACKS", "packs")
        ),
    );
    assert_eq!(
        review_digest(b"candidate", None, &original),
        review_digest(b"candidate", None, &equivalent)
    );
}

#[test]
fn target_rejects_untrusted_urls_unsafe_destinations_and_unknown_settings() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let normal = github(CATALOG_URL);
    for (kind, config) in [
        (TargetKind::S3, normal.clone()),
        (
            TargetKind::GitHub,
            github("http://catalog.launcher.raffale.fr/catalog.json"),
        ),
        (
            TargetKind::GitHub,
            github("https://other.example/catalog.json"),
        ),
        (
            TargetKind::GitHub,
            github("https://catalog.launcher.raffale.fr/not-catalog.json"),
        ),
        (
            TargetKind::GitHub,
            github("https://catalog.launcher.raffale.fr/catalog.json?fixture-secret"),
        ),
        (
            TargetKind::GitHub,
            github("https://user:fixture-secret@catalog.launcher.raffale.fr/catalog.json"),
        ),
        (
            TargetKind::GitHub,
            github("https://catalog.launcher.raffale.fr/catalog.json#fixture-secret"),
        ),
        (
            TargetKind::GitHub,
            normal.replace("Public/Packs", "Public/../Packs"),
        ),
        (
            TargetKind::GitHub,
            normal.replace("Pages/Main", "Pages.lock/Main"),
        ),
        (
            TargetKind::S3,
            s3().replace("Public/Packs", "/Public/Packs"),
        ),
        (
            TargetKind::GitHub,
            format!("{normal}token = \"fixture-secret\"\n"),
        ),
    ] {
        fs::write(file.path(), config).unwrap();
        let error = Target::load(kind, file.path()).unwrap_err();
        assert!(!format!("{error:?}").contains("fixture-secret"));
    }
}
