use launcher_core::install::{
    loaders::{
        LoaderFamily, MavenCoordinate, ProfileIdentity, forge::parse_installer,
        profile::parse_profile,
    },
    platform::{Architecture, OperatingSystem, Platform},
};

#[path = "support/install.rs"]
mod support;

fn platform() -> Platform {
    Platform::new(
        OperatingSystem::Linux,
        Architecture::X64,
        Architecture::X64,
        "6.12".into(),
    )
}

#[test]
fn fabric_and_quilt_require_the_exact_inherited_version_and_loader_pin() {
    for (family, version, loader, filename) in [
        (
            LoaderFamily::Fabric,
            "1.21.1",
            "0.20.1",
            "fabric-profile.json",
        ),
        (
            LoaderFamily::Quilt,
            "1.20.1",
            "0.28.1",
            "quilt-profile.json",
        ),
    ] {
        let identity = ProfileIdentity::new(family, version, loader).unwrap();
        let bytes = support::fixture(filename);
        let profile = parse_profile(&bytes, &identity, &platform()).unwrap();
        assert_eq!(profile.minecraft, version);
        assert!(!profile.libraries.is_empty());
        assert!(profile.main_class.ends_with("KnotClient"));
        let other = ProfileIdentity::new(family, "1.12.2", loader).unwrap();
        assert!(parse_profile(&bytes, &other, &platform()).is_err());
    }
}

#[test]
fn coordinates_keep_the_extension_classifier_and_maven_layout() {
    let coordinate: MavenCoordinate = "org.example:example:1.2:natives-windows@zip"
        .parse()
        .unwrap();
    assert_eq!(
        coordinate.path().unwrap().as_str(),
        "org/example/example/1.2/example-1.2-natives-windows.zip"
    );
    assert!(
        "org.example:../hello:1.2"
            .parse::<MavenCoordinate>()
            .is_err()
    );
    assert!(
        "org..example:example:1.2"
            .parse::<MavenCoordinate>()
            .is_err()
    );
}

#[test]
fn distinguishes_legacy_forge_archive_shapes() {
    for (game, loader, file, child, expected_legacy) in [
        (
            "1.7.10",
            "10.13.4.1614",
            "forge-1.7.10-install_profile.json",
            None,
            true,
        ),
        (
            "1.12.2",
            "14.23.5.2847",
            "forge-1.12.2-classic-install_profile.json",
            None,
            true,
        ),
        (
            "1.12.2",
            "14.23.5.2859",
            "forge-1.12.2-install_profile.json",
            Some("forge-1.12.2-version.json"),
            false,
        ),
    ] {
        let identity = ProfileIdentity::new(LoaderFamily::Forge, game, loader).unwrap();
        let child = child.map(support::fixture);
        let parsed = parse_installer(
            &support::fixture(file),
            child.as_deref(),
            &identity,
            &platform(),
        )
        .unwrap();
        assert_eq!(parsed.legacy.is_some(), expected_legacy);
        assert!(parsed.processors.is_empty());
    }
}

#[test]
fn retains_only_ordered_client_processors_for_modern_loaders() {
    for (family, loader, file) in [
        (LoaderFamily::Forge, "52.1.20", "forge-modern"),
        (LoaderFamily::NeoForge, "21.1.172", "neoforge"),
    ] {
        let identity = ProfileIdentity::new(family, "1.21.1", loader).unwrap();
        let profile = support::fixture(&format!("{file}-install_profile.json"));
        let child = support::fixture(&format!("{file}-version.json"));
        let parsed = parse_installer(&profile, Some(&child), &identity, &platform()).unwrap();
        assert!(parsed.legacy.is_none());
        assert!(!parsed.processors.is_empty());
        assert!(
            parsed
                .processors
                .iter()
                .all(|processor| processor.sides.is_empty()
                    || processor.sides.iter().any(|side| side == "client"))
        );
        assert!(
            parsed
                .processors
                .iter()
                .all(|processor| !processor.arguments.iter().any(|arg| arg == "--exec"))
        );
    }
}

#[test]
fn modern_forge_recipe_redirects_mappings_to_a_verified_offline_input() {
    use launcher_core::install::{archive::RelativePath, processors::ProcessorPlan};
    let identity = ProfileIdentity::new(LoaderFamily::Forge, "1.21.1", "52.1.20").unwrap();
    let profile = support::fixture("forge-modern-install_profile.json");
    let child = support::fixture("forge-modern-version.json");
    let installer = parse_installer(&profile, Some(&child), &identity, &platform()).unwrap();
    let plan = ProcessorPlan::forge(
        &installer,
        RelativePath::new("versions/1.21.1/installer.jar").unwrap(),
        RelativePath::new("versions/1.21.1/1.21.1.jar").unwrap(),
        &RelativePath::new("versions/1.21.1/client-mappings.txt").unwrap(),
    )
    .unwrap();
    assert!(plan.steps[0].normalize_mappings);
    assert!(plan.steps[0].arguments[0].starts_with("/inputs/"));
    assert!(plan.steps.iter().all(|step| !step.outputs.is_empty()));
    assert_eq!(plan.generated.len(), 1);
}
