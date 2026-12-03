//! Offline processor plans built from verified Forge installer metadata.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::{
    archive::RelativePath,
    error::InstallFailure,
    loaders::{
        MavenCoordinate,
        forge::{InstallerProfile, installer_entry},
    },
    model::{Digest, HashAlgorithm, HashVerifier},
    processor_isolation::ProcessorIsolation,
    storage::Storage,
};
use crate::error::ErrorCode;

const ROOT: &str = "/work/";
const INPUTS: &str = "/inputs/";
const NORMALIZE_SOURCE: &str = r"import java.nio.file.Files;
import java.nio.file.Path;
import net.minecraftforge.srgutils.IMappingFile;

class NormalizeMappings {
    public static void main(String[] args) throws Exception {
        try (var input = Files.newInputStream(Path.of(args[0]))) {
            IMappingFile.load(input).write(Path.of(args[1]), IMappingFile.Format.TSRG, false);
        }
    }
}";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProcessorPlan {
    pub archive: RelativePath,
    pub inputs: Vec<RelativePath>,
    pub archive_entries: Vec<RelativePath>,
    pub steps: Vec<ProcessorStep>,
    pub generated: Vec<GeneratedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProcessorStep {
    pub jar: RelativePath,
    pub classpath: Vec<RelativePath>,
    pub arguments: Vec<String>,
    pub outputs: Vec<GeneratedFile>,
    pub normalize_mappings: bool,
    #[serde(default)]
    pub copy_mappings: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GeneratedFile {
    pub path: RelativePath,
    pub digest: Option<Digest>,
}

impl ProcessorPlan {
    /// Compile the verified client profile into read-only inputs and scoped writable outputs.
    pub fn forge(
        installer: &InstallerProfile,
        archive: RelativePath,
        client: RelativePath,
        mappings: &RelativePath,
    ) -> io::Result<Self> {
        Self::compile(installer, archive, client, mappings, false)
    }

    pub(crate) fn neoforge(
        installer: &InstallerProfile,
        archive: RelativePath,
        client: RelativePath,
        mappings: &RelativePath,
    ) -> io::Result<Self> {
        Self::compile(installer, archive, client, mappings, true)
    }

    fn compile(
        installer: &InstallerProfile,
        archive: RelativePath,
        client: RelativePath,
        mappings: &RelativePath,
        neoforge: bool,
    ) -> io::Result<Self> {
        let mut substitutions = BTreeMap::from([
            ("MINECRAFT_JAR".to_owned(), format!("{INPUTS}{client}")),
            ("SIDE".to_owned(), "client".into()),
        ]);
        let mut archive_entries = Vec::new();
        for (key, value) in &installer.data {
            let evaluated = if let Some(coordinate) = value
                .strip_prefix('[')
                .and_then(|value| value.strip_suffix(']'))
            {
                format!("{ROOT}{}", library_path(&coordinate.parse()?)?)
            } else if let Some(entry) = value.strip_prefix("/data/") {
                let path = RelativePath::new(&format!("data/{entry}"))?;
                archive_entries.push(path.clone());
                format!("{INPUTS}{path}")
            } else if let Some(text) = value
                .strip_prefix('\'')
                .and_then(|value| value.strip_suffix('\''))
            {
                text.to_owned()
            } else {
                return Err(invalid("unknown Forge processor substitution"));
            };
            substitutions.insert(key.clone(), evaluated);
        }
        let mut inputs = BTreeSet::from([client, mappings.clone()]);
        let mut steps = Vec::new();
        for step in &installer.processors {
            let compiled = compile_step(step, mappings, &substitutions, neoforge)?;
            inputs.extend(compiled.classpath.iter().cloned());
            for arg in &compiled.arguments {
                if let Some(rest) = arg.strip_prefix(INPUTS)
                    && rest.starts_with("libraries/")
                {
                    inputs.insert(RelativePath::new(rest)?);
                }
            }
            steps.push(compiled);
        }
        let generated = if neoforge {
            ["PATCHED", "MC_EXTRA"]
                .iter()
                .map(|key| {
                    let value = substitutions
                        .get(*key)
                        .ok_or_else(|| invalid("missing NeoForge client output"))?;
                    let path = working_path(value)?;
                    steps
                        .iter()
                        .flat_map(|step| &step.outputs)
                        .find(|output| output.path == path)
                        .cloned()
                        .ok_or_else(|| invalid("missing NeoForge client processor output"))
                })
                .collect::<io::Result<Vec<_>>>()?
        } else {
            installer
                .profile
                .libraries
                .iter()
                .filter(|library| library.source.is_none())
                .map(|library| {
                    let output = steps
                        .iter()
                        .flat_map(|step| &step.outputs)
                        .find(|output| output.path == library.destination)
                        .ok_or_else(|| invalid("generated Forge library has no verified output"))?;
                    if !neoforge
                        && output
                            .digest
                            .as_ref()
                            .is_none_or(|digest| !library.hashes.contains(digest))
                    {
                        return Err(invalid(
                            "generated Forge library digest disagrees with its launch profile",
                        ));
                    }
                    Ok(output.clone())
                })
                .collect::<io::Result<Vec<_>>>()?
        };
        if generated.is_empty() {
            return Err(invalid("Forge processor result is missing"));
        }
        Ok(Self {
            archive,
            inputs: inputs.into_iter().collect(),
            archive_entries,
            steps,
            generated,
        })
    }

    /// Execute only inside the qualified Linux backend and verify each output before use.
    pub async fn execute(
        &self,
        storage: &Storage,
        java: &RelativePath,
        cancel: &CancellationToken,
    ) -> Result<(), InstallFailure> {
        if self
            .steps
            .iter()
            .flat_map(|step| &step.outputs)
            .chain(&self.generated)
            .any(|item| item.digest.is_none())
        {
            return Err(ErrorCode::InstallReferenceUnavailable.into());
        }
        if self.generated.iter().all(|output| {
            storage
                .path(&output.path)
                .is_ok_and(|path| verify_expected(&path, output).is_ok())
        }) {
            return Ok(());
        }
        let (_owned, stage) = self.run_steps(storage, java, cancel).await?;
        self.promote_outputs(storage, &stage, cancel).await
    }

    #[cfg(debug_assertions)]
    pub(crate) async fn capture_references(
        &self,
        storage: &Storage,
        java: &RelativePath,
        cancel: &CancellationToken,
    ) -> Result<BTreeMap<RelativePath, Digest>, InstallFailure> {
        let (_owned, stage) = self.run_steps(storage, java, cancel).await?;
        self.steps
            .iter()
            .flat_map(|step| &step.outputs)
            .map(|entry| {
                let path = stage
                    .path(&entry.path)
                    .map_err(|error| InstallFailure::storage(&error))?;
                let digest = sha256(&path).map_err(|error| InstallFailure::storage(&error))?;
                Ok((entry.path.clone(), digest))
            })
            .collect()
    }

    async fn run_steps(
        &self,
        storage: &Storage,
        java: &RelativePath,
        cancel: &CancellationToken,
    ) -> Result<(tempfile::TempDir, Storage), InstallFailure> {
        let runner = ProcessorIsolation::detect()?;
        let owned = tempfile::tempdir_in(storage.root())
            .map_err(|error| InstallFailure::storage(&error))?;
        let inputs = owned.path().join("inputs");
        let stage = owned.path().join("work");
        std::fs::create_dir(&inputs).map_err(|error| InstallFailure::storage(&error))?;
        std::fs::create_dir(&stage).map_err(|error| InstallFailure::storage(&error))?;
        let sentinel = owned.path().join("sentinel");
        std::fs::write(&sentinel, b"qualification")
            .map_err(|error| InstallFailure::storage(&error))?;
        runner.verify(&stage, &sentinel, cancel).await?;
        self.stage_inputs(storage, &inputs)
            .map_err(|error| InstallFailure::storage(&error))?;
        let outputs_storage =
            Storage::new(&stage).map_err(|error| InstallFailure::storage(&error))?;
        let (runtime, executable) =
            runtime_paths(storage, java).map_err(|error| InstallFailure::storage(&error))?;
        for step in &self.steps {
            for output in &step.outputs {
                outputs_storage
                    .prepare(&output.path)
                    .map_err(|error| InstallFailure::storage(&error))?;
            }
            if step.copy_mappings {
                let [source, destination] = step.arguments.as_slice() else {
                    return Err(ErrorCode::InstallMetadataInvalid.into());
                };
                let source = RelativePath::new(
                    source
                        .strip_prefix(INPUTS)
                        .ok_or(ErrorCode::InstallMetadataInvalid)?,
                )
                .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
                let destination =
                    working_path(destination).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
                let path = outputs_storage
                    .prepare(&destination)
                    .map_err(|error| InstallFailure::storage(&error))?;
                std::fs::copy(inputs.join(source.as_str()), path)
                    .map_err(|error| InstallFailure::storage(&error))?;
            } else {
                let mut arguments = Vec::new();
                if step.normalize_mappings {
                    let source = RelativePath::new("NormalizeMappings.java")
                        .expect("fixed relative source path");
                    let source = outputs_storage
                        .prepare(&source)
                        .map_err(|error| InstallFailure::storage(&error))?;
                    std::fs::write(source, NORMALIZE_SOURCE)
                        .map_err(|error| InstallFailure::storage(&error))?;
                }
                let classpath = step
                    .classpath
                    .iter()
                    .map(|path| format!("{INPUTS}{path}"))
                    .collect::<Vec<_>>()
                    .join(":");
                arguments.extend(["-cp".into(), classpath]);
                if step.normalize_mappings {
                    arguments.push("/work/NormalizeMappings.java".into());
                } else {
                    let path = inputs.join(step.jar.as_str());
                    arguments
                        .push(main_class(&path).map_err(|_| ErrorCode::InstallMetadataInvalid)?);
                }
                arguments.extend(step.arguments.iter().cloned());
                runner
                    .run_managed_java(&runtime, &executable, &inputs, &stage, &arguments, cancel)
                    .await?;
            }
            for output in &step.outputs {
                let path = outputs_storage
                    .path(&output.path)
                    .map_err(|error| InstallFailure::storage(&error))?;
                if output.digest.is_some() {
                    verify_expected(&path, output)
                        .map_err(|_| ErrorCode::InstallIntegrityFailed)?;
                } else if !path.is_file() {
                    return Err(ErrorCode::InstallProcessorFailed.into());
                }
            }
        }
        Ok((owned, outputs_storage))
    }

    async fn promote_outputs(
        &self,
        storage: &Storage,
        outputs_storage: &Storage,
        cancel: &CancellationToken,
    ) -> Result<(), InstallFailure> {
        for output in &self.generated {
            let source = outputs_storage
                .path(&output.path)
                .map_err(|error| InstallFailure::storage(&error))?;
            super::archive::check_cancel(cancel)
                .map_err(|error| InstallFailure::storage(&error))?;
            verify_expected(&source, output).map_err(|_| ErrorCode::InstallIntegrityFailed)?;
            let lock = storage.destination_lock(&output.path);
            let _guard = lock.lock().await;
            let destination = storage
                .prepare(&output.path)
                .map_err(|error| InstallFailure::storage(&error))?;
            let data = std::fs::read(source).map_err(|error| InstallFailure::storage(&error))?;
            crate::fsutil::write_atomic(&destination, &data)
                .map_err(|error| InstallFailure::storage(&error))?;
        }
        Ok(())
    }

    fn stage_inputs(&self, storage: &Storage, inputs: &Path) -> io::Result<()> {
        for path in &self.inputs {
            let source = storage.path(path)?;
            let target = inputs.join(path.as_str());
            std::fs::create_dir_all(target.parent().expect("input inside staging directory"))?;
            std::fs::copy(source, target)?;
        }
        let archive = storage.path(&self.archive)?;
        for entry in &self.archive_entries {
            let data = installer_entry(&archive, entry, 64 * 1024 * 1024)?
                .ok_or_else(|| invalid("missing verified embedded Forge data"))?;
            let target = inputs.join(entry.as_str());
            std::fs::create_dir_all(target.parent().expect("input inside staging directory"))?;
            std::fs::write(target, data)?;
        }
        Ok(())
    }
}

fn compile_step(
    step: &super::loaders::forge::Processor,
    mappings: &RelativePath,
    substitutions: &BTreeMap<String, String>,
    neoforge: bool,
) -> io::Result<ProcessorStep> {
    let jar = library_path(&step.jar)?;
    let mut classpath = vec![jar.clone()];
    for coordinate in &step.classpath {
        let path = library_path(coordinate)?;
        if !classpath.contains(&path) {
            classpath.push(path);
        }
    }
    let mut outputs = step
        .outputs
        .iter()
        .map(|(key, digest)| {
            let path = working_path(&evaluate(key, substitutions)?)?;
            let digest = evaluate(digest, substitutions)?;
            Ok(GeneratedFile {
                path,
                digest: Some(Digest::new(HashAlgorithm::Sha1, &digest)?),
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    if outputs.is_empty() && neoforge {
        for args in step.arguments.windows(2) {
            if matches!(args[0].as_str(), "--output" | "--slim" | "--extra") {
                outputs.push(GeneratedFile {
                    path: working_path(&evaluate(&args[1], substitutions)?)?,
                    digest: None,
                });
            }
        }
    }
    if outputs.is_empty() {
        return Err(invalid("processor lacks an output specification"));
    }
    let mappings_step = step
        .arguments
        .iter()
        .any(|value| value == "DOWNLOAD_MOJMAPS");
    let normalize_mappings = mappings_step && !neoforge;
    let copy_mappings = mappings_step && neoforge;
    let arguments = if mappings_step {
        if outputs.len() != 1
            || normalize_mappings && !step.arguments.iter().any(|value| value == "--sanitize")
        {
            return Err(invalid("unknown mappings processor shape"));
        }
        vec![
            format!("{INPUTS}{mappings}"),
            format!("{ROOT}{}", outputs[0].path),
        ]
    } else {
        validate_flags(&step.arguments)?;
        step.arguments
            .iter()
            .map(|value| {
                if let Some(coordinate) = value
                    .strip_prefix('[')
                    .and_then(|value| value.strip_suffix(']'))
                {
                    return Ok(format!("{INPUTS}{}", library_path(&coordinate.parse()?)?));
                }
                evaluate(value, substitutions)
            })
            .collect::<io::Result<Vec<_>>>()?
    };
    Ok(ProcessorStep {
        jar,
        classpath,
        arguments,
        outputs,
        normalize_mappings,
        copy_mappings,
    })
}

fn library_path(coordinate: &MavenCoordinate) -> io::Result<RelativePath> {
    RelativePath::new(&format!("libraries/{}", coordinate.path()?))
}

fn evaluate(token: &str, data: &BTreeMap<String, String>) -> io::Result<String> {
    if let Some(key) = token
        .strip_prefix('{')
        .and_then(|key| key.strip_suffix('}'))
    {
        return data
            .get(key)
            .cloned()
            .ok_or_else(|| invalid("unresolved Forge processor token"));
    }
    if token.is_empty()
        || !token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(invalid("unsafe literal Forge processor token"));
    }
    Ok(token.to_owned())
}

fn validate_flags(tokens: &[String]) -> io::Result<()> {
    for token in tokens.iter().filter(|token| token.starts_with("--")) {
        if !matches!(
            token.as_str(),
            "--input"
                | "--output"
                | "--names"
                | "--ann-fix"
                | "--ids-fix"
                | "--src-fix"
                | "--record-fix"
                | "--strip-sigs"
                | "--reverse"
                | "--clean"
                | "--apply"
                | "--data"
                | "--unpatched"
                | "--task"
                | "--left"
                | "--right"
                | "--key"
                | "--classes"
                | "--fields"
                | "--methods"
                | "--reverse-right"
                | "--slim"
                | "--extra"
                | "--srg"
        ) {
            return Err(invalid("unknown Forge processor argument"));
        }
    }
    Ok(())
}

fn working_path(value: &str) -> io::Result<RelativePath> {
    RelativePath::new(
        value
            .strip_prefix(ROOT)
            .ok_or_else(|| invalid("processor output escapes its stage"))?,
    )
}

fn runtime_paths(storage: &Storage, java: &RelativePath) -> io::Result<(PathBuf, RelativePath)> {
    let mut parts = java.as_str().splitn(5, '/');
    let segments: Vec<_> = parts.by_ref().take(4).collect();
    if segments.first() != Some(&"runtimes") || segments.len() != 4 {
        return Err(invalid("invalid managed runtime path"));
    }
    let relative = RelativePath::new(
        parts
            .next()
            .ok_or_else(|| invalid("missing managed Java path"))?,
    )?;
    let absolute = storage.path(java)?;
    let runtime = relative
        .as_str()
        .split('/')
        .fold(absolute, |mut parent, _| {
            parent.pop();
            parent
        });
    Ok((runtime, relative))
}

fn verify_expected(path: &Path, output: &GeneratedFile) -> io::Result<()> {
    let digest = output
        .digest
        .as_ref()
        .ok_or_else(|| invalid("processor reference missing"))?;
    verify(path, digest)
}

#[cfg(debug_assertions)]
fn sha256(path: &Path) -> io::Result<Digest> {
    use io::Read as _;
    use sha2::{Digest as _, Sha256};
    let mut source = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut bytes = [0; 8192];
    loop {
        let read = source.read(&mut bytes)?;
        if read == 0 {
            return Digest::sha256(&super::model::hex(&hash.finalize()));
        }
        hash.update(&bytes[..read]);
    }
}

fn verify(path: &Path, digest: &Digest) -> io::Result<()> {
    use io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut buffer = [0; 8192];
    let mut verifier = HashVerifier::new(std::slice::from_ref(digest))?;
    loop {
        let length = file.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        verifier.update(&buffer[..length]);
    }
    if !verifier.matches() {
        return Err(invalid("generated Forge output digest mismatch"));
    }
    Ok(())
}

fn main_class(jar: &Path) -> io::Result<String> {
    let manifest = installer_entry(jar, &RelativePath::new("META-INF/MANIFEST.MF")?, 64 * 1024)?
        .ok_or_else(|| invalid("processor manifest missing"))?;
    let manifest =
        std::str::from_utf8(&manifest).map_err(|_| invalid("processor manifest is not UTF-8"))?;
    let main = manifest
        .lines()
        .find_map(|line| line.strip_prefix("Main-Class: "))
        .filter(|value| {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$'))
        })
        .ok_or_else(|| invalid("invalid processor main class"))?;
    Ok(main.to_owned())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::{
        loaders::{LoaderFamily, ProfileIdentity, forge::parse_installer},
        platform::{Architecture, OperatingSystem, Platform},
    };

    #[test]
    fn neoforge_derives_client_libraries_from_the_client_processor_outputs() {
        let profile = include_bytes!("../../tests/fixtures/install/neoforge-install_profile.json");
        let version = include_bytes!("../../tests/fixtures/install/neoforge-version.json");
        let target = ProfileIdentity::new(LoaderFamily::NeoForge, "1.21.1", "21.1.172").unwrap();
        let platform = Platform::new(
            OperatingSystem::Linux,
            Architecture::X64,
            Architecture::X64,
            String::new(),
        );
        let installer = parse_installer(profile, Some(version), &target, &platform).unwrap();
        let plan = ProcessorPlan::neoforge(
            &installer,
            RelativePath::new("versions/test/installer.jar").unwrap(),
            RelativePath::new("versions/test/client.jar").unwrap(),
            &RelativePath::new("versions/test/mappings.txt").unwrap(),
        )
        .unwrap();
        let files: Vec<_> = plan
            .generated
            .iter()
            .map(|file| file.path.as_str())
            .collect();

        assert_eq!(
            files,
            [
                "libraries/net/neoforged/neoforge/21.1.172/neoforge-21.1.172-client.jar",
                "libraries/net/minecraft/client/1.21.1-20240808.144430/client-1.21.1-20240808.144430-extra.jar",
            ]
        );
        assert!(plan.steps.iter().any(|step| step.copy_mappings));
        assert!(plan.generated.iter().all(|file| file.digest.is_none()));
    }
}
