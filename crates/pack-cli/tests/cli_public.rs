use std::{fs, process::Command};

#[test]
fn help_lists_public_commands() {
    let output = Command::new(env!("CARGO_BIN_EXE_pack-cli"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    for name in ["build", "verify", "diff", "sign"] {
        assert!(help.contains(name));
    }
}

#[test]
fn restricted_input_fails_before_creating_a_bundle() {
    let fixture = tempfile::tempdir().unwrap();
    let input = fixture.path().join("pack.toml");
    let output = fixture.path().join("bundle");
    let authored = include_str!("fixtures/public/v1.toml").replacen(
        "destination = \"mods/local.jar\"",
        "destination = \"mods/local.jar\"\naccess = [\"private-canary\"]",
        1,
    );
    fs::write(&input, authored).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pack-cli"))
        .args(["build", "--input"])
        .arg(&input)
        .arg("--out")
        .arg(&output)
        .args([
            "--origin",
            "https://catalog.launcher.raffale.fr/catalog.json",
            "--bootstrap",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!output.exists());
    let detail = String::from_utf8(result.stderr).unwrap();
    assert!(detail.contains("Restricted"));
    assert!(!detail.contains("private-canary"));
}
