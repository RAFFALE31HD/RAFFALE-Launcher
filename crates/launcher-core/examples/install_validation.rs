//! Development validation for the same game preparation service used by Modpacks.

#[cfg(not(debug_assertions))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("installation validation requires a debug build".into())
}

#[cfg(debug_assertions)]
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{io, path::PathBuf};

    use launcher_core::{
        install::{
            archive::RelativePath, endpoints::Endpoints, progress::InstallState,
            service::InstallationService,
        },
        memory::MemoryBounds,
        paths::AppPaths,
        settings::service::SettingsService,
    };

    let mut args = std::env::args_os().skip(1);
    let first = args.next().ok_or("missing isolated validation root")?;
    let reference_only = first == "--reference-only";
    let verify_only = first == "--verify-only";
    let repair_only = first == "--repair-only";
    let root = if reference_only || verify_only || repair_only {
        PathBuf::from(args.next().ok_or("missing isolated validation root")?)
    } else {
        PathBuf::from(first)
    };
    if !verify_only && !repair_only {
        std::fs::create_dir_all(&root)?;
    }
    let root = root.canonicalize()?;
    let paths = AppPaths::from_parts(root.join("config"), root.join("data"), None);
    let (settings, _) = SettingsService::start(paths, MemoryBounds::from_total_mib(8192), None);
    let service = InstallationService::new(Endpoints::production())?;
    let instance = RelativePath::new("validation")?;
    if verify_only {
        if args.next().is_some() {
            return Err("verify-only accepts just the existing validation root".into());
        }
        return verify_handoff(&service, &settings.data_dir(), &instance).await;
    }

    let mut events = service.subscribe();
    let operation = if repair_only {
        if args.next().is_some() {
            return Err("repair-only accepts just the existing validation root".into());
        }
        service.repair(settings.lease_data_root()?, &instance)?
    } else {
        let target = validation_target(instance.clone(), args).await?;
        if reference_only {
            let reference = service
                .capture_neoforge_reference(settings.lease_data_root()?, target)
                .await?;
            println!("{reference}");
            return Ok(());
        }
        service.start(settings.lease_data_root()?, target)?
    };
    loop {
        let status = events.recv().await?;
        if status.operation_id != operation.operation_id {
            continue;
        }
        match status.state {
            InstallState::Succeeded => {
                return verify_handoff(&service, &settings.data_dir(), &instance).await;
            }
            InstallState::Failed => {
                return Err(io::Error::other(status.issue.map_or_else(
                    || "installation failed".to_owned(),
                    |issue| issue.code.to_string(),
                ))
                .into());
            }
            InstallState::Cancelled => return Err("installation cancelled".into()),
            InstallState::Running | InstallState::Cancelling => {
                eprintln!(
                    "{:?}: {} files verified",
                    status.phase, status.completed_files
                );
            }
        }
    }
}

#[cfg(debug_assertions)]
async fn validation_target(
    instance: launcher_core::install::archive::RelativePath,
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> Result<launcher_core::install::resolve::InstallTarget, Box<dyn std::error::Error>> {
    use launcher_core::install::{
        loaders::LoaderFamily, platform::Platform, resolve::InstallTarget,
    };

    let minecraft = args
        .next()
        .and_then(|value| value.into_string().ok())
        .ok_or("missing Minecraft version")?;
    let loader = match (args.next(), args.next(), args.next()) {
        (None, None, None) => None,
        (Some(family), Some(version), None) => {
            let family = match family.to_str() {
                Some("fabric") => LoaderFamily::Fabric,
                Some("quilt") => LoaderFamily::Quilt,
                Some("forge") => LoaderFamily::Forge,
                Some("neoforge") => LoaderFamily::NeoForge,
                _ => return Err("invalid loader family".into()),
            };
            Some((
                family,
                version
                    .into_string()
                    .map_err(|_| "invalid loader version")?,
            ))
        }
        _ => return Err("supply both loader family and loader version".into()),
    };
    Ok(InstallTarget {
        instance,
        minecraft,
        loader,
        pack_version: None,
        java_major: None,
        platform: Platform::detect().await?,
    })
}

#[cfg(debug_assertions)]
async fn verify_handoff(
    service: &launcher_core::install::service::InstallationService,
    root: &std::path::Path,
    instance: &launcher_core::install::archive::RelativePath,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::collections::BTreeMap;

    let launch = service.offline_handoff(root, instance).await?;
    let absolute = |path: &str| root.join(path).display().to_string();
    let separator = if cfg!(windows) { ";" } else { ":" };
    let paths = |items: &[launcher_core::install::archive::RelativePath]| {
        items
            .iter()
            .map(|file| absolute(file.as_str()))
            .collect::<Vec<_>>()
            .join(separator)
    };
    let mut values = BTreeMap::from([
        ("assets_index_name".into(), launch.asset_index.clone()),
        ("assets_root".into(), absolute("assets")),
        ("auth_access_token".into(), "validation-placeholder".into()),
        ("auth_player_name".into(), "ValidationPlayer".into()),
        (
            "auth_uuid".into(),
            "00000000000000000000000000000000".into(),
        ),
        ("auth_xuid".into(), "0".into()),
        ("classpath".into(), paths(&launch.classpath)),
        ("classpath_separator".into(), separator.into()),
        ("clientid".into(), "validation-placeholder".into()),
        (
            "game_directory".into(),
            absolute(&format!("instances/{instance}")),
        ),
        ("launcher_name".into(), "RAFFALE".into()),
        ("launcher_version".into(), env!("CARGO_PKG_VERSION").into()),
        ("library_directory".into(), absolute("libraries")),
        (
            "natives_directory".into(),
            paths(&launch.native_directories),
        ),
        ("user_properties".into(), "{}".into()),
        ("user_type".into(), "msa".into()),
        (
            "version_name".into(),
            launch
                .loader_version_id
                .as_ref()
                .unwrap_or(&launch.minecraft)
                .clone(),
        ),
        ("version_type".into(), "release".into()),
    ]);
    if let Some((file, _)) = &launch.logging {
        values.insert("path".into(), absolute(file.as_str()));
    }
    let mut command = std::process::Command::new(root.join(launch.java.as_str()));
    command.args(launch.arguments(&values)?);
    println!("Verified game version: {}", launch.minecraft);
    if let Some(loader) = launch.loader_version_id {
        println!("Verified loader profile: {loader}");
    }
    println!("Constructed launch command with placeholder credentials");
    Ok(())
}
