use std::collections::BTreeMap;

use launcher_core::install::{
    mojang::{parse_asset_index, parse_game, parse_runtime, select_runtime, select_version},
    platform::{Architecture, CompatibilityMode, OperatingSystem, Platform, Rule, rules_allow},
};

#[path = "support/install.rs"]
mod support;

fn linux() -> Platform {
    Platform::new(
        OperatingSystem::Linux,
        Architecture::X64,
        Architecture::X64,
        "6.12".into(),
    )
}

#[test]
fn evaluates_ordered_rules_and_normalizes_architecture() {
    let platform = linux();
    let rules: Vec<Rule> = serde_json::from_value(serde_json::json!([
        {"action": "allow", "os": {"name": "linux", "arch": "amd64", "version": "^6\\."}},
        {"action": "disallow", "features": {"demo": true}}
    ]))
    .unwrap();
    assert!(rules_allow(&rules, &platform, &BTreeMap::new()).unwrap());
    assert!(!rules_allow(&rules, &platform, &BTreeMap::from([("demo".into(), true)])).unwrap());
    assert_eq!(
        "aarch64".parse::<Architecture>().unwrap(),
        Architecture::Arm64
    );
}

#[test]
fn uses_architecture_specific_managed_runtime_and_refuses_silent_fallback() {
    let bytes = support::fixture("java-index.json");
    let platform = Platform::new(
        OperatingSystem::MacOs,
        Architecture::Arm64,
        Architecture::Arm64,
        "24".into(),
    );
    let native = select_runtime(&bytes, "java-runtime-epsilon", 25, &platform).unwrap();
    assert_eq!(native.platform, "mac-os-arm64");
    assert!(select_runtime(&bytes, "jre-legacy", 8, &platform).is_err());
    let emulated = platform
        .clone()
        .with_compatibility(CompatibilityMode::X64Emulation, true)
        .unwrap();
    assert_eq!(
        select_runtime(&bytes, "jre-legacy", 8, &emulated)
            .unwrap()
            .platform,
        "mac-os"
    );
    assert!(
        platform
            .with_compatibility(CompatibilityMode::X64Emulation, false)
            .is_err()
    );
    let runtime = parse_runtime(&support::fixture("runtime-mac-os-arm64.json"), native).unwrap();
    assert!(!runtime.links.is_empty());
    assert!(runtime.files.iter().any(|file| file.executable));
}

#[test]
fn resolves_current_version_and_legacy_natives_from_recorded_metadata() {
    let index = support::fixture("version-index.json");
    for (version, java, legacy) in [
        ("26.3", 25, false),
        ("1.12.2", 8, true),
        ("1.7.10", 8, true),
    ] {
        let reference = select_version(&index, Some(version)).unwrap();
        assert_eq!(reference.id, version);
        let parsed = parse_game(
            &support::fixture(&format!("minecraft-{version}.json")),
            &reference,
            &linux(),
        )
        .unwrap();
        assert_eq!(parsed.java_major, java);
        assert_eq!(!parsed.natives.is_empty(), legacy);
        if legacy {
            assert!(
                parsed
                    .natives
                    .iter()
                    .any(|entry| entry.excludes.iter().any(|value| value == "META-INF/"))
            );
        }
        assert!(parsed.client.size.is_some());
    }
}

#[test]
fn asset_objects_are_content_addressed_and_projection_stays_relative() {
    let assets = br#"{"virtual":true,"objects":{"sound/a.ogg":{"hash":"0123456789abcdef0123456789abcdef01234567","size":5}}}"#;
    let index = parse_asset_index(assets).unwrap();
    assert!(index.virtual_assets);
    assert_eq!(
        index.objects[0].artifact.destination.as_str(),
        "assets/objects/01/0123456789abcdef0123456789abcdef01234567"
    );
    assert!(parse_asset_index(br#"{"objects":{"../escape":{"hash":"0123456789abcdef0123456789abcdef01234567","size":5}}}"#).is_err());
}

#[test]
fn modern_classifier_uses_execution_architecture_even_when_rules_only_name_the_os() {
    let reference = select_version(&support::fixture("version-index.json"), Some("26.3")).unwrap();
    let platform = Platform::new(
        OperatingSystem::Windows,
        Architecture::Arm64,
        Architecture::Arm64,
        "10".into(),
    );
    let plan = parse_game(
        &support::fixture("minecraft-26.3.json"),
        &reference,
        &platform,
    )
    .unwrap();
    assert!(plan.libraries.iter().any(|library| {
        library
            .destination
            .as_str()
            .ends_with("-natives-windows-arm64.jar")
    }));
    assert!(!plan.libraries.iter().any(|library| {
        library
            .destination
            .as_str()
            .ends_with("-natives-windows.jar")
    }));
}
