use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Parser, Subcommand};
use launcher_core::catalog::CatalogSource;
use url::Url;

use crate::{
    build::{BuildRequest, build},
    bundle::{Bundle, MANIFEST_LIMIT, SIGNATURE_FILE, catalog_url},
    diff::{compare, review_digest},
    error::{Error, Result},
    publish::{Phase, publish, reject_fixture_key},
    sign::sign,
    target::{Target, TargetKind},
    transfer::Transfer,
    trust,
    verify::{Mode, verify},
};

#[derive(Debug, Parser)]
#[command(about = "Prepare, verify and sign RAFFALE modpack releases", version)]
struct Cli {
    #[arg(long, global = true, value_name = "FILE")]
    test_public_key: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Build a catalog candidate and its immutable release artifacts.
    Build {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        origin: String,
        #[arg(
            long,
            conflicts_with = "bootstrap",
            required_unless_present = "bootstrap"
        )]
        baseline: Option<PathBuf>,
        #[arg(long)]
        bootstrap: bool,
        #[arg(long)]
        mrpack: Option<PathBuf>,
        #[arg(long)]
        refresh_resolution: bool,
    },
    /// Verify catalog artifacts and every declared payload source.
    Verify {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        mode: Mode,
    },
    /// Compare releases and optionally print a target-bound review digest.
    Diff {
        #[arg(
            long,
            conflicts_with = "bootstrap",
            required_unless_present = "bootstrap"
        )]
        from: Option<PathBuf>,
        #[arg(long)]
        to: PathBuf,
        #[arg(long, requires = "target_config")]
        target: Option<TargetKind>,
        #[arg(long, requires = "target")]
        target_config: Option<PathBuf>,
        #[arg(long, requires = "target")]
        bootstrap: bool,
    },
    /// Stage, activate or recover a hosted catalog publication.
    Publish {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        target: TargetKind,
        #[arg(long)]
        target_config: PathBuf,
        #[arg(long)]
        phase: Phase,
        #[arg(long)]
        reviewed_digest: Option<String>,
    },
    /// Sign the exact catalog bytes using the configured trust key.
    Sign {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        key_file: Option<PathBuf>,
        #[arg(long)]
        non_interactive: bool,
    },
}

pub async fn run() -> ExitCode {
    let cli = Cli::parse();
    if let Err(error) = execute(cli).await {
        eprintln!("{error}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

async fn execute(cli: Cli) -> Result<()> {
    let key = cli.test_public_key.as_deref();
    match cli.command {
        Command::Build {
            input,
            out,
            origin,
            baseline,
            bootstrap: _,
            mrpack,
            refresh_resolution,
        } => {
            let origin = catalog_url(&origin)?;
            let source = trust::source(&origin, key)?;
            let transfer = transfer(key)?;
            build(
                BuildRequest {
                    input: &input,
                    output: &out,
                    origin: &origin,
                    baseline: baseline.as_deref(),
                    trust: source.as_ref(),
                    mrpack: mrpack.as_deref(),
                    refresh_resolution,
                },
                &transfer,
            )
            .await?;
            println!("Release bundle built.");
        }
        Command::Verify { bundle, mode } => {
            let bundle = Bundle::open(&bundle)?;
            let source = trust::source(&bundle.origin, key)?;
            let transfer = transfer(key)?;
            let result = verify(&bundle, mode, source.as_ref(), &transfer).await?;
            if result.hosted_readback_pending {
                println!("Local verification passed. Hosted readback is pending.");
            } else {
                println!("Hosted artifact verification passed.");
            }
        }
        Command::Diff {
            from,
            to,
            target,
            target_config,
            bootstrap: _,
        } => {
            let target = target
                .zip(target_config.as_deref())
                .map(|(kind, path)| Target::load(kind, path))
                .transpose()?;
            compare_bundles(from.as_deref(), &to, target.as_ref(), key).await?;
        }
        Command::Publish {
            bundle,
            target,
            target_config,
            phase,
            reviewed_digest,
        } => {
            reject_fixture_key(key.is_some())?;
            let target = Target::load(target, &target_config)?;
            let bundle = Bundle::open(&bundle)?;
            publish(&bundle, &target, phase, reviewed_digest.as_deref()).await?;
            println!(
                "{}",
                match phase {
                    Phase::Stage => "Immutable artifacts staged.",
                    Phase::Activate => "Publication is active and verified.",
                    Phase::AbortBootstrap => "Interrupted bootstrap aborted.",
                }
            );
        }
        Command::Sign {
            bundle,
            key_file,
            non_interactive,
        } => {
            let bundle = Bundle::open(&bundle)?;
            let source = require_trust(&bundle.origin, key)?;
            let baseline = bundle.baseline(&source)?;
            bundle.validate_transition(baseline.as_ref())?;
            let transfer = transfer(key)?;
            verify(&bundle, Mode::Local, Some(&source), &transfer).await?;
            let signature = sign(&source, &bundle.raw, key_file.as_deref(), non_interactive)?;
            bundle.workspace.write(SIGNATURE_FILE, &signature)?;
            println!("Catalog signature verified and written.");
        }
    }
    Ok(())
}

async fn compare_bundles(
    from: Option<&Path>,
    to: &Path,
    target: Option<&Target>,
    key: Option<&Path>,
) -> Result<()> {
    let candidate = Bundle::open(to)?;
    let previous = from.map(Bundle::open).transpose()?;

    let after = candidate.manifest()?;
    let review = target
        .map(|target| {
            if target.catalog_url() != &candidate.origin {
                return Err(Error::new(
                    "Review",
                    "The target catalog URL differs from the candidate's publication URL.",
                ));
            }
            let source = require_trust(&candidate.origin, key)?;
            let baseline = candidate.baseline(&source)?;
            candidate.validate_transition(baseline.as_ref())?;
            match (previous.as_ref(), baseline.as_ref()) {
                (None, None) => {}
                (Some(previous), Some(baseline)) => {
                    let signed = previous.signed(&source)?;
                    if signed.raw != baseline.raw || signed.signature != baseline.signature {
                        return Err(Error::new(
                            "Review",
                            "The comparison requires the exact baseline signed pair.",
                        ));
                    }
                }
                _ => {
                    return Err(Error::new(
                        "Review",
                        "The comparison does not match the candidate's baseline mode.",
                    ));
                }
            }
            let pair = baseline
                .as_ref()
                .map(|pair| (pair.raw.as_slice(), pair.signature.as_slice()));
            Ok(review_digest(&candidate.raw, pair, target))
        })
        .transpose()?;

    let before = if let Some(previous) = previous.as_ref() {
        if review.is_some() {
            previous_release(previous, &after.pack_id, key).await?
        } else {
            Some(previous.manifest()?)
        }
    } else {
        None
    };
    print!("{}", compare(before.as_ref(), &after));
    if let Some((target, digest)) = target.zip(review) {
        println!("Target: {target:?}");
        if let Some(previous) = &previous {
            println!(
                "Baseline catalog SHA-256: {}",
                crate::bundle::sha256(&previous.raw)
            );
        } else {
            println!("Baseline: empty bootstrap");
        }
        println!("Publication review digest: {digest}");
    }
    Ok(())
}

async fn previous_release(
    previous: &Bundle,
    pack_id: &str,
    key: Option<&Path>,
) -> Result<Option<launcher_core::catalog::Manifest>> {
    let Some(entry) = previous
        .catalog
        .packs
        .iter()
        .find(|entry| entry.id == pack_id)
    else {
        return Ok(None);
    };
    if let Some(local) = previous.manifest_for(entry)? {
        return Ok(Some(local));
    }
    let url = Url::parse(&entry.manifest.url)
        .map_err(|_| Error::new("Review", "The baseline manifest URL is invalid."))?;
    let bytes = transfer(key)?.object(&url, MANIFEST_LIMIT).await?;
    launcher_core::catalog::validate_manifest_binding(&bytes, entry)
        .map(Some)
        .map_err(|_| {
            Error::new(
                "Review",
                "Baseline manifest bytes or identity do not match the signed catalog.",
            )
        })
}

fn require_trust(origin: &Url, key: Option<&Path>) -> Result<CatalogSource> {
    trust::source(origin, key)?
        .ok_or_else(|| Error::new("Trust", "Configure a catalog public key."))
}

fn transfer(key: Option<&Path>) -> Result<Transfer> {
    #[cfg(not(debug_assertions))]
    let _ = key;
    #[cfg(debug_assertions)]
    if key.is_some()
        && let Ok(raw) = std::env::var("PACK_CLI_FIXTURE_HTTP")
    {
        let origin =
            Url::parse(&raw).map_err(|_| Error::new("Transfer", "Invalid fixture transport."))?;
        return Transfer::for_fixture(origin);
    }
    Transfer::new()
}
