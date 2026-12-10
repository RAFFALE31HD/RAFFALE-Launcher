use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand};
use launcher_core::catalog::CatalogSource;
use url::Url;

use crate::{
    build::{BuildRequest, build},
    bundle::{Bundle, MANIFEST_LIMIT, SIGNATURE_FILE, catalog_url},
    diff::{compare, review_digest, write_private_review},
    error::{Error, Result},
    protected::{
        BuildProtectedRequest, ProtectedCandidate, RestrictedFileInput, RestrictedReleaseInput,
    },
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
    /// Build and sign an isolated protected candidate from local inputs.
    BuildProtected(BuildProtectedArgs),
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
    /// Write a protected comparison and approval record inside the private candidate.
    ReviewProtected {
        #[arg(long)]
        public_bundle: PathBuf,
        #[arg(long)]
        private_candidate: PathBuf,
        #[arg(long)]
        private_baseline: Option<PathBuf>,
        #[arg(long)]
        target: TargetKind,
        #[arg(long)]
        target_config: PathBuf,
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
    #[cfg(feature = "s3")]
    /// Stage or activate a linked public and private publication.
    PublishProtected(PublishProtectedArgs),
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

#[derive(Debug, Args)]
struct BuildProtectedArgs {
    #[arg(long)]
    input: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long)]
    public_bundle: PathBuf,
    #[arg(long)]
    private_baseline: Option<PathBuf>,
    #[arg(long)]
    profile: String,
    #[arg(long)]
    key_file: Option<PathBuf>,
    #[arg(long)]
    non_interactive: bool,
}

#[cfg(feature = "s3")]
#[derive(Debug, Args)]
struct PublishProtectedArgs {
    #[arg(long)]
    public_bundle: PathBuf,
    #[arg(long)]
    private_candidate: PathBuf,
    #[arg(long)]
    private_baseline: Option<PathBuf>,
    #[arg(long)]
    public_config: PathBuf,
    #[arg(long)]
    private_config: PathBuf,
    #[arg(long)]
    phase: Phase,
    #[arg(long)]
    approved_public: Option<String>,
    #[arg(long)]
    approved_private: Option<String>,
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
        Command::BuildProtected(args) => build_protected(&args, key)?,
        Command::Verify { bundle, mode } => verify_bundle(&bundle, mode, key).await?,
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
        Command::ReviewProtected {
            public_bundle,
            private_candidate,
            private_baseline,
            target,
            target_config,
        } => {
            let target = Target::load(target, &target_config)?;
            review_protected(
                &public_bundle,
                &private_candidate,
                private_baseline.as_deref(),
                &target,
                key,
            )?;
            println!("Protected review files written.");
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
            publish_public(&bundle, &target, phase, reviewed_digest.as_deref()).await?;
        }
        #[cfg(feature = "s3")]
        Command::PublishProtected(args) => {
            reject_fixture_key(key.is_some())?;
            publish_protected(args).await?;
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

async fn publish_public(
    path: &Path,
    target: &Target,
    phase: Phase,
    approval: Option<&str>,
) -> Result<()> {
    let bundle = Bundle::open(path)?;
    publish(&bundle, target, phase, approval).await?;
    println!(
        "{}",
        match phase {
            Phase::Stage => "Immutable artifacts staged.",
            Phase::Activate => "Publication is active and verified.",
            Phase::AbortBootstrap => "Interrupted bootstrap aborted.",
        }
    );
    Ok(())
}

#[cfg(feature = "s3")]
async fn publish_protected(args: PublishProtectedArgs) -> Result<()> {
    use crate::publish::protected_s3::{PublishProtected, publish_protected};
    let target = Target::load(TargetKind::S3, &args.public_config)?;
    publish_protected(PublishProtected {
        public_bundle: &args.public_bundle,
        private_candidate: &args.private_candidate,
        private_baseline: args.private_baseline.as_deref(),
        config: &args.private_config,
        public_target: &target,
        phase: args.phase,
        approved_public: args.approved_public.as_deref(),
        approved_private: args.approved_private.as_deref(),
    })
    .await?;
    println!(
        "{}",
        if args.phase == Phase::Stage {
            "Public and protected artifacts staged."
        } else {
            "Public and protected publications are active and verified."
        }
    );
    Ok(())
}

fn build_protected(args: &BuildProtectedArgs, test_key: Option<&Path>) -> Result<()> {
    let candidate = Bundle::open(&args.public_bundle)?;
    let key = trust::public_key(test_key)?
        .ok_or_else(|| Error::new("Trust", "Configure a catalog public key before building."))?;
    let (releases, supplements, retain) = protected_inputs(&args.input)?;
    let sign = crate::sign::protected_signer(args.key_file.as_deref(), args.non_interactive)?;
    crate::protected::build_protected_with_supplements(
        BuildProtectedRequest {
            output: &args.out,
            target_profile: &args.profile,
            public_bundle: &args.public_bundle,
            public_catalog_url: candidate.origin.as_str(),
            trusted_key: &key,
            baseline: args.private_baseline.as_deref(),
            retain,
            releases,
        },
        supplements,
        sign,
    )?;
    println!("Protected candidate built.");
    Ok(())
}

type RetainedReleases = std::collections::BTreeSet<(String, String)>;

fn protected_inputs(
    path: &Path,
) -> Result<(
    Vec<RestrictedReleaseInput>,
    Vec<crate::protected::SupplementReleaseInput>,
    RetainedReleases,
)> {
    let invalid = || {
        Error::new(
            "Protected build",
            "The private input has an invalid field or file path.",
        )
    };
    let bytes = crate::workspace::read_input(path, MANIFEST_LIMIT)?;
    let input: ProtectedInput = toml::from_str(std::str::from_utf8(&bytes).map_err(|_| invalid())?)
        .map_err(|_| invalid())?;
    let parent = path
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let source = |relative: &str| {
        launcher_core::install::archive::RelativePath::new(relative)
            .map(|relative| parent.join(relative.as_str()))
            .map_err(|_| invalid())
    };
    let files = |files: Vec<ProtectedInputFile>| {
        files
            .into_iter()
            .map(|file| {
                Ok(RestrictedFileInput {
                    file: file.file,
                    groups: file.groups,
                    source: source(&file.source)?,
                })
            })
            .collect::<Result<_>>()
    };
    let mut releases = Vec::new();
    for release in input.releases {
        let cover = release.cover.as_deref().map(source).transpose()?;
        releases.push(RestrictedReleaseInput {
            pack_id: release.pack_id,
            version: release.version,
            game: release.game,
            name: release.name,
            description: release.description,
            cover,
            groups: release.groups,
            files: files(release.files)?,
        });
    }
    let supplements = input
        .supplements
        .into_iter()
        .map(|supplement| {
            Ok(crate::protected::SupplementReleaseInput {
                pack_id: supplement.pack_id,
                version: supplement.version,
                public_manifest_digest: supplement.public_manifest_digest,
                files: files(supplement.files)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok((releases, supplements, input.retain))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectedInput {
    #[serde(default)]
    retain: RetainedReleases,
    #[serde(default)]
    releases: Vec<ProtectedReleaseInput>,
    #[serde(default)]
    supplements: Vec<ProtectedSupplementInput>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ProtectedSupplementInput {
    pack_id: String,
    version: String,
    public_manifest_digest: String,
    files: Vec<ProtectedInputFile>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ProtectedReleaseInput {
    pack_id: String,
    version: String,
    game: access_contract::GameRelease,
    name: String,
    description: String,
    cover: Option<String>,
    groups: std::collections::BTreeSet<String>,
    files: Vec<ProtectedInputFile>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectedInputFile {
    file: access_contract::ProtectedFile,
    groups: std::collections::BTreeSet<String>,
    source: String,
}

async fn verify_bundle(path: &Path, mode: Mode, test_key: Option<&Path>) -> Result<()> {
    let bundle = Bundle::open(path)?;
    let source = trust::source(&bundle.origin, test_key)?;
    let transfer = transfer(test_key)?;
    let result = verify(&bundle, mode, source.as_ref(), &transfer).await?;
    if result.hosted_readback_pending {
        println!("Local verification passed. Hosted readback is pending.");
    } else {
        println!("Hosted artifact verification passed.");
    }
    Ok(())
}

fn review_protected(
    public_path: &Path,
    candidate_path: &Path,
    baseline_path: Option<&Path>,
    target: &Target,
    test_key: Option<&Path>,
) -> Result<()> {
    let public = Bundle::open(public_path)?;
    if target.catalog_url() != &public.origin {
        return Err(Error::new(
            "Review",
            "The public target differs from the candidate publication URL.",
        ));
    }
    let trust = require_trust(&public.origin, test_key)?;
    let previous_public = public.baseline(&trust)?;
    public.validate_transition(previous_public.as_ref())?;
    let signed = public.signed(&trust)?;
    let approval = review_digest(
        &signed.raw,
        previous_public
            .as_ref()
            .map(|pair| (pair.raw.as_slice(), pair.signature.as_slice())),
        target,
    );
    let key = trust::public_key(test_key)?
        .ok_or_else(|| Error::new("Trust", "Configure a catalog public key before review."))?;
    let candidate = ProtectedCandidate::open(candidate_path, &key)?;
    if !candidate.matches_public_catalog(&signed.raw) {
        return Err(Error::new(
            "Review",
            "The linked public candidate changed. Rebuild the protected candidate.",
        ));
    }
    let baseline = baseline_path
        .map(|path| ProtectedCandidate::open(path, &key))
        .transpose()?;
    write_private_review(&candidate, baseline.as_ref(), &approval)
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
