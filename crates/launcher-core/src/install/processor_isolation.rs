//! Linux reference for OS-enforced processor isolation.

use std::path::Path;

use tokio_util::sync::CancellationToken;

use super::error::InstallFailure;
use crate::error::ErrorCode;

#[derive(Debug)]
pub struct ProcessorIsolation {
    #[cfg(target_os = "linux")]
    helper: std::path::PathBuf,
}

impl ProcessorIsolation {
    #[cfg(target_os = "linux")]
    pub fn detect() -> Result<Self, InstallFailure> {
        let helper = Path::new("/usr/bin/bwrap");
        if !helper.is_file() {
            return Err(unavailable());
        }
        Ok(Self {
            helper: helper.to_path_buf(),
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn detect() -> Result<Self, InstallFailure> {
        Err(unavailable())
    }

    /// Test a packaged runner with a disposable, caller-owned sentinel outside the stage.
    #[cfg(target_os = "linux")]
    pub async fn verify(
        &self,
        stage: &Path,
        sentinel: &Path,
        cancellation: &CancellationToken,
    ) -> Result<(), InstallFailure> {
        let stage = stage.canonicalize().map_err(|_| unavailable())?;
        let sentinel = sentinel.canonicalize().map_err(|_| unavailable())?;
        if !sentinel.is_file() || sentinel.starts_with(&stage) {
            return Err(unavailable());
        }
        let original = std::fs::read(&sentinel).map_err(|_| unavailable())?;
        let area = tempfile::tempdir_in(&stage).map_err(|_| unavailable())?;
        let child = area.path();
        std::os::unix::fs::symlink("/outside/sentinel", child.join("link"))
            .map_err(|_| unavailable())?;

        let probe = || {
            let mut command = self.command(child);
            command
                .args(["--dir", "/outside", "--ro-bind"])
                .arg(&sentinel)
                .arg("/outside/sentinel");
            command
        };
        let inside = run(
            probe().args(["--", "/usr/bin/touch", "/work/owned"]),
            cancellation,
        )
        .await?;
        if !inside || !child.join("owned").is_file() {
            return Err(unavailable());
        }
        for target in ["/outside/sentinel", "/work/link"] {
            if run(
                probe().args(["--", "/usr/bin/truncate", "-s", "0", target]),
                cancellation,
            )
            .await?
            {
                return Err(unavailable());
            }
        }
        if std::fs::read(sentinel).map_err(|_| unavailable())? != original {
            return Err(unavailable());
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub async fn verify(
        &self,
        _stage: &Path,
        _sentinel: &Path,
        _cancellation: &CancellationToken,
    ) -> Result<(), InstallFailure> {
        std::future::ready(Err(unavailable())).await
    }

    #[cfg(target_os = "linux")]
    pub(super) async fn run_managed_java(
        &self,
        runtime: &Path,
        executable: &super::archive::RelativePath,
        inputs: &Path,
        stage: &Path,
        arguments: &[String],
        cancellation: &CancellationToken,
    ) -> Result<(), InstallFailure> {
        let mut command = self.command(stage);
        command
            .arg("--ro-bind")
            .arg(runtime)
            .arg("/runtime")
            .arg("--ro-bind")
            .arg(inputs)
            .arg("/inputs")
            .arg("--")
            .arg(format!("/runtime/{executable}"))
            .args(["-Djava.io.tmpdir=/work", "-Duser.home=/work"])
            .args(arguments);
        if run(&mut command, cancellation).await? {
            Ok(())
        } else {
            Err(ErrorCode::InstallProcessorFailed.into())
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) async fn run_managed_java(
        &self,
        _runtime: &Path,
        _executable: &super::archive::RelativePath,
        _inputs: &Path,
        _stage: &Path,
        _arguments: &[String],
        _cancellation: &CancellationToken,
    ) -> Result<(), InstallFailure> {
        std::future::ready(Err(unavailable())).await
    }

    #[cfg(target_os = "linux")]
    fn command(&self, stage: &Path) -> tokio::process::Command {
        use std::process::Stdio;

        let mut command = tokio::process::Command::new(&self.helper);
        command.env_clear().args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--ro-bind",
            "/usr",
            "/usr",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--dir",
            "/etc",
        ]);
        for path in ["/lib", "/lib64", "/etc/ld.so.cache"] {
            if Path::new(path).exists() {
                command.args(["--ro-bind", path, path]);
            }
        }
        command
            .arg("--bind")
            .arg(stage)
            .arg("/work")
            .args([
                "--chdir", "/work", "--setenv", "HOME", "/work", "--setenv", "TMPDIR", "/work",
            ])
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }
}

#[cfg(target_os = "linux")]
async fn run(
    command: &mut tokio::process::Command,
    cancellation: &CancellationToken,
) -> Result<bool, InstallFailure> {
    if cancellation.is_cancelled() {
        return Err(unavailable());
    }
    let mut child = command.spawn().map_err(|_| unavailable())?;
    tokio::select! {
        () = cancellation.cancelled() => {
            let _ = child.kill().await;
            Err(unavailable())
        }
        result = child.wait() => result.map(|status| status.success()).map_err(|_| unavailable()),
    }
}

fn unavailable() -> InstallFailure {
    ErrorCode::InstallProcessorIsolationUnavailable.into()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    #[ignore = "requires native Bubblewrap user namespaces and is run during package qualification"]
    async fn cancellation_stops_a_processor_and_its_child() {
        let stage = tempfile::tempdir().unwrap();
        let runner = ProcessorIsolation::detect().unwrap();
        let token = CancellationToken::new();
        let mut command = runner.command(stage.path());
        command.args([
            "--",
            "/usr/bin/sh",
            "-c",
            "(/usr/bin/touch started && /usr/bin/sleep 2 && /usr/bin/touch escaped) & wait",
        ]);
        let worker_token = token.clone();
        let worker = tokio::spawn(async move { run(&mut command, &worker_token).await });
        tokio::time::timeout(Duration::from_secs(1), async {
            while !stage.path().join("started").is_file() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        token.cancel();
        let result = tokio::time::timeout(Duration::from_secs(1), worker)
            .await
            .unwrap()
            .unwrap();
        assert!(result.is_err());
        tokio::time::sleep(Duration::from_millis(2200)).await;
        assert!(!stage.path().join("escaped").exists());
    }
}
