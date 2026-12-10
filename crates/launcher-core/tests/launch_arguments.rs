use std::{
    fs,
    path::{Path, PathBuf},
};

use launcher_core::{
    catalog::ServerAddress,
    error::ErrorCode,
    install::{
        archive::RelativePath,
        launch::LaunchHandoff,
        loaders::{LoaderFamily, ProfileIdentity, forge::parse_installer, profile::parse_profile},
        mojang::{LaunchMetadata, parse_game, parse_launch_metadata, select_version},
        platform::{Architecture, OperatingSystem, Platform},
    },
    launch::arguments::{LaunchCommand, LaunchIdentity, LaunchInput, build_command},
};
use secrecy::SecretString;

#[path = "support/install.rs"]
mod support;

const JAVA: &str = "runtime/fixture/bin/java";
const NATIVE: &str = "instances/fixture/game-natives/extracted";
const INSTANCE: &str = "instances/fixture";

struct Fixture {
    root: tempfile::TempDir,
    handoff: LaunchHandoff,
    metadata: LaunchMetadata,
    token: SecretString,
}

impl Fixture {
    fn new(
        version: &str,
        platform: &Platform,
        loader: Option<(LoaderFamily, &str, &str, Option<&str>)>,
    ) -> Self {
        let reference =
            select_version(&support::fixture("version-index.json"), Some(version)).unwrap();
        let bytes = support::fixture(&format!("minecraft-{version}.json"));
        let game = parse_game(&bytes, &reference, platform).unwrap();
        let metadata = parse_launch_metadata(&bytes, &reference, platform).unwrap();
        let mut handoff = LaunchHandoff::from_game(&game, relative(JAVA));
        if let Some((family, pin, filename, child)) = loader {
            let identity = ProfileIdentity::new(family, version, pin).unwrap();
            let bytes = support::fixture(filename);
            let profile = match family {
                LoaderFamily::Forge | LoaderFamily::NeoForge => {
                    let child = child.map(support::fixture);
                    parse_installer(&bytes, child.as_deref(), &identity, platform)
                        .unwrap()
                        .profile
                }
                _ => parse_profile(&bytes, &identity, platform).unwrap(),
            };
            handoff.apply_loader(&profile).unwrap();
        }
        if !game.natives.is_empty() {
            handoff.native_directories.push(relative(NATIVE));
        }
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join(INSTANCE)).unwrap();
        fs::create_dir_all(root.path().join("libraries")).unwrap();
        fs::create_dir_all(
            root.path()
                .join("assets/virtual")
                .join(&game.asset_index_id),
        )
        .unwrap();
        for native in &handoff.native_directories {
            fs::create_dir_all(root.path().join(native.as_str())).unwrap();
        }
        for file in handoff
            .classpath
            .iter()
            .chain([&handoff.java, &game.asset_index.destination])
            .chain(handoff.logging.iter().map(|(path, _)| path))
        {
            let path = root.path().join(file.as_str());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, []).unwrap();
        }
        Self {
            root,
            handoff,
            metadata,
            token: SecretString::from("synthetic-game-credential"),
        }
    }

    fn input<'a>(&'a self, instance: &'a RelativePath) -> LaunchInput<'a> {
        LaunchInput {
            handoff: &self.handoff,
            metadata: &self.metadata,
            data_root: self.root.path(),
            instance,
            max_memory_mib: 4096,
            identity: LaunchIdentity {
                player_name: "FixturePlayer",
                uuid: "0123456789abcdef0123456789abcdef",
                minecraft_access_token: &self.token,
                client_id: Some("fixture-client"),
                xuid: Some("202020"),
            },
            server: None,
        }
    }
}

fn relative(path: &str) -> RelativePath {
    RelativePath::new(path).unwrap()
}

#[test]
fn restricted_launch_arguments_keep_game_files_in_the_account_namespace() {
    let platform = platform(OperatingSystem::Linux, Architecture::X64);
    let mut fixture = Fixture::new("1.12.2", &platform, None);
    let path = "restricted-instances/0123456789abcdef0123456789abcdef/fixture";
    let native = format!("{path}/game-natives/extracted");
    fs::create_dir_all(fixture.root.path().join(&native)).unwrap();
    if !fixture.handoff.native_directories.is_empty() {
        fixture.handoff.native_directories = vec![relative(&native)];
    }
    let command = build(fixture.input(&relative(path)));
    assert_eq!(
        command.working_directory,
        fixture.root.path().canonicalize().unwrap().join(path)
    );
    assert!(
        command
            .temporary_directory
            .ends_with(format!("install-work/launch/{path}/tmp"))
    );
}

fn platform(os: OperatingSystem, execution: Architecture) -> Platform {
    Platform::new(os, execution, execution, "10.0.22631".into())
}

fn build(input: LaunchInput<'_>) -> LaunchCommand {
    build_command(input).unwrap_or_else(|error| panic!("{error}"))
}

fn normalize_path(path: &Path, root: &Path) -> String {
    format!(
        "<root>/{}",
        path.strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/")
    )
}

fn snapshot(command: &LaunchCommand, root: &Path) -> String {
    let mut lines = vec![
        normalize_path(&command.executable, root),
        normalize_path(&command.working_directory, root),
    ];
    let root_text = root.to_str().unwrap();
    let normalize = |arg: &str| arg.replace(root_text, "<root>").replace('\\', "/");
    for (index, arg) in command.jvm.iter().enumerate() {
        match index
            .checked_sub(1)
            .map(|previous| command.jvm[previous].as_str())
        {
            Some("-cp") => lines.push("<classpath>".to_owned()),
            Some("-p") => lines.push(
                std::env::split_paths(arg)
                    .map(|part| normalize(part.to_str().unwrap()))
                    .collect::<Vec<_>>()
                    .join("<classpath-separator>"),
            ),
            _ => lines.push(normalize(arg)),
        }
    }
    lines.push(command.main_class.clone());
    let mut credential = false;
    for arg in &command.game {
        lines.push(if credential {
            "<credential>".to_owned()
        } else {
            normalize(arg)
        });
        credential = matches!(arg.as_str(), "--accessToken" | "--session");
    }
    lines.join("\n") + "\n"
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "recorded compatibility pins and snapshots"
)]
fn exact_feature_004_launch_matrix() {
    use LoaderFamily::{Fabric, Forge, NeoForge, Quilt};
    let cases = [
        (
            "vanilla",
            "26.3",
            None,
            include_str!("fixtures/launch/expected/vanilla.txt"),
        ),
        (
            "fabric",
            "1.21.1",
            Some((Fabric, "0.20.1", "fabric-profile.json", None)),
            include_str!("fixtures/launch/expected/fabric.txt"),
        ),
        (
            "quilt",
            "1.20.1",
            Some((Quilt, "0.28.1", "quilt-profile.json", None)),
            include_str!("fixtures/launch/expected/quilt.txt"),
        ),
        (
            "forge",
            "1.21.1",
            Some((
                Forge,
                "52.1.20",
                "forge-modern-install_profile.json",
                Some("forge-modern-version.json"),
            )),
            include_str!("fixtures/launch/expected/forge.txt"),
        ),
        (
            "neoforge",
            "1.21.1",
            Some((
                NeoForge,
                "21.1.172",
                "neoforge-install_profile.json",
                Some("neoforge-version.json"),
            )),
            include_str!("fixtures/launch/expected/neoforge.txt"),
        ),
        (
            "forge-1.12.2",
            "1.12.2",
            Some((
                Forge,
                "14.23.5.2859",
                "forge-1.12.2-install_profile.json",
                Some("forge-1.12.2-version.json"),
            )),
            include_str!("fixtures/launch/expected/forge-1.12.2.txt"),
        ),
        (
            "forge-1.12.2-classic",
            "1.12.2",
            Some((
                Forge,
                "14.23.5.2847",
                "forge-1.12.2-classic-install_profile.json",
                None,
            )),
            include_str!("fixtures/launch/expected/forge-1.12.2-classic.txt"),
        ),
        (
            "forge-1.7.10",
            "1.7.10",
            Some((
                Forge,
                "10.13.4.1614",
                "forge-1.7.10-install_profile.json",
                None,
            )),
            include_str!("fixtures/launch/expected/forge-1.7.10.txt"),
        ),
    ];
    let platform = platform(OperatingSystem::Linux, Architecture::X64);
    for (case, version, loader, expected) in cases {
        let fixture = Fixture::new(version, &platform, loader);
        let server = ServerAddress {
            host: "play.example.test".into(),
            port: Some(25570),
        };
        let instance = relative("fixture");
        let mut input = fixture.input(&instance);
        input.server = Some(&server);
        let command = build(input);
        let root = fixture.root.path().canonicalize().unwrap();
        let classpath = command
            .jvm
            .windows(2)
            .find(|pair| pair[0] == "-cp")
            .unwrap();
        assert_eq!(
            std::env::split_paths(&classpath[1]).collect::<Vec<_>>(),
            fixture
                .handoff
                .classpath
                .iter()
                .map(|entry| root.join(entry.as_str()))
                .collect::<Vec<PathBuf>>(),
            "{case}"
        );
        assert_eq!(snapshot(&command, &root), expected, "{case}");
        let mut without_xuid = fixture.input(&instance);
        without_xuid.server = Some(&server);
        without_xuid.identity.xuid = None;
        let without_xuid = build(without_xuid);
        let mut expected_game = command.game;
        if let Some(index) = expected_game
            .iter()
            .position(|argument| argument == "--xuid")
        {
            expected_game.drain(index..index + 2);
        }
        assert!(without_xuid.game == expected_game, "{case}");
    }
}

#[test]
fn stable_boundary_address_forms_and_local_launch() {
    let platform = platform(OperatingSystem::Linux, Architecture::X64);
    let instance = relative("fixture");
    for (version, quick_play) in [("1.12.2", false), ("1.20.1", true), ("26.3", true)] {
        let fixture = Fixture::new(version, &platform, None);
        let command = build(fixture.input(&instance));
        assert!(
            command
                .game
                .iter()
                .all(|arg| !arg.starts_with("--quickPlay")
                    && !matches!(arg.as_str(), "--server" | "--port"))
        );
        for port in [None, Some(25570)] {
            let server = ServerAddress {
                host: "2001:db8::1".into(),
                port,
            };
            let mut input = fixture.input(&instance);
            input.server = Some(&server);
            let command = build(input);
            if quick_play {
                let pairs = command
                    .game
                    .windows(2)
                    .filter(|pair| pair[0] == "--quickPlayMultiplayer")
                    .collect::<Vec<_>>();
                assert_eq!(pairs.len(), 1);
                assert_eq!(
                    pairs[0][1],
                    if port.is_some() {
                        "[2001:db8::1]:25570"
                    } else {
                        "2001:db8::1"
                    }
                );
            } else {
                let server = command
                    .game
                    .windows(2)
                    .find(|pair| pair[0] == "--server")
                    .unwrap();
                assert_eq!(server[1], "2001:db8::1");
                assert_eq!(
                    command
                        .game
                        .windows(2)
                        .find(|pair| pair[0] == "--port")
                        .map(|pair| pair[1].as_str()),
                    port.map(|_| "25570")
                );
            }
        }
    }
}

#[test]
fn platform_rules_memory_and_writable_native_properties() {
    let instance = relative("fixture");
    for (os, arch) in [
        (OperatingSystem::MacOs, Architecture::Arm64),
        (OperatingSystem::Windows, Architecture::X86),
        (OperatingSystem::Linux, Architecture::X64),
    ] {
        let mut fixture = Fixture::new("1.21.1", &platform(os, arch), None);
        fixture
            .handoff
            .jvm
            .extend(["-Xmx8G".into(), "-Xms2G".into()]);
        let command = build(fixture.input(&instance));
        assert_eq!(
            command
                .jvm
                .iter()
                .filter(|arg| arg.starts_with("-Xmx"))
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["-Xmx4096m"]
        );
        assert!(command.jvm.contains(&"-Xms2048m".to_owned()));
        assert_eq!(
            command.jvm.iter().any(|arg| arg == "-XstartOnFirstThread"),
            os == OperatingSystem::MacOs
        );
        assert_eq!(
            command.jvm.iter().any(|arg| arg == "-Xss1M"),
            arch == Architecture::X86
        );
        let mut input = fixture.input(&instance);
        input.max_memory_mib = 1024;
        let command = build(input);
        assert!(command.jvm.contains(&"-Xmx1024m".to_owned()));
        assert!(command.jvm.contains(&"-Xms1024m".to_owned()));
        assert!(command.temporary_directory.is_dir());
        let java_library = command
            .jvm
            .iter()
            .find_map(|arg| arg.strip_prefix("-Djava.library.path="))
            .unwrap();
        for native in &fixture.handoff.native_directories {
            assert!(
                std::env::split_paths(java_library).any(|entry| entry.ends_with(native.as_str()))
            );
        }
        let jna = command
            .jvm
            .iter()
            .find_map(|arg| arg.strip_prefix("-Djna.tmpdir="))
            .unwrap();
        assert!(Path::new(jna).is_dir());
        assert!(Path::new(jna).starts_with(&command.temporary_directory));
    }
}

#[test]
fn rejects_unknown_placeholders_missing_identity_and_unsafe_paths() {
    let instance = relative("fixture");
    let mut fixture = Fixture::new(
        "1.21.1",
        &platform(OperatingSystem::Linux, Architecture::X64),
        None,
    );
    fixture.handoff.loader_version_id = Some("unqualified-loader".into());
    let mut input = fixture.input(&instance);
    input.identity.xuid = None;
    assert!(
        matches!(build_command(input), Err(error) if error.code == ErrorCode::LaunchXuidUnavailable)
    );
    fixture
        .handoff
        .jvm
        .push("-Dsecret=${auth_access_token}".into());
    assert!(
        matches!(build_command(fixture.input(&instance)), Err(error) if error.code == ErrorCode::LaunchConfigurationInvalid)
    );
    fixture.handoff.jvm.pop();
    fixture.handoff.jvm.push("-Dunknown=${unsupported}".into());
    assert!(
        matches!(build_command(fixture.input(&instance)), Err(error) if error.code == ErrorCode::LaunchConfigurationInvalid)
    );
    fixture.handoff.jvm.pop();
    fs::remove_file(fixture.root.path().join(JAVA)).unwrap();
    assert!(build_command(fixture.input(&instance)).is_err());
    #[cfg(unix)]
    {
        let outside = tempfile::NamedTempFile::new().unwrap();
        std::os::unix::fs::symlink(outside.path(), fixture.root.path().join(JAVA)).unwrap();
        assert!(build_command(fixture.input(&instance)).is_err());
    }
}

#[test]
fn hosted_fabric_26_3_omits_a_missing_xuid_and_preserves_authentication() {
    let fixture = Fixture::new(
        "26.3",
        &platform(OperatingSystem::Linux, Architecture::X64),
        Some((
            LoaderFamily::Fabric,
            "0.20.1",
            "fabric-26.3-profile.json",
            None,
        )),
    );
    let instance = relative("fixture");
    let mut input = fixture.input(&instance);
    input.identity.xuid = None;
    let command = build(input);
    assert_eq!(
        command.main_class,
        "net.fabricmc.loader.impl.launch.knot.KnotClient"
    );
    assert!(
        !command
            .game
            .iter()
            .any(|argument| argument.starts_with("--xuid"))
    );
    assert!(
        command
            .game
            .windows(2)
            .any(|pair| pair[0] == "--accessToken" && !pair[1].is_empty())
    );
    assert!(
        command
            .game
            .windows(2)
            .any(|pair| pair == ["--clientId", "fixture-client"])
    );
}
