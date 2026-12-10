//! Spawn the verified managed runtime and reap its direct child.

use std::{path::Path, process::Stdio, time::Duration};

use tokio::{
    io::{AsyncRead, AsyncReadExt as _},
    process::{Child, Command},
};

use super::arguments::LaunchCommand;
use super::console::ConsoleStream;

const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildOutcome {
    Normal,
    Abnormal,
    Uncertain,
}

pub(super) fn command(java: &Path, directory: &Path) -> Command {
    let mut command = Command::new(java);
    command
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(false);
    for name in [
        "_JAVA_OPTIONS",
        "JAVA_TOOL_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "CLASSPATH",
        "RAFFALE_MSA_CLIENT_ID",
        "TAURI_SIGNING_PRIVATE_KEY",
        "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
    ] {
        command.env_remove(name);
    }
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

pub(super) fn spawn_verified(launch: &LaunchCommand) -> std::io::Result<Child> {
    command(&launch.executable, &launch.working_directory)
        .env("TMPDIR", &launch.temporary_directory)
        .env("TMP", &launch.temporary_directory)
        .env("TEMP", &launch.temporary_directory)
        .args(&launch.jvm)
        .arg(&launch.main_class)
        .args(&launch.game)
        .spawn()
}

pub async fn supervise_child(
    mut child: Child,
    streams: Option<(ConsoleStream, ConsoleStream)>,
) -> ChildOutcome {
    let (stdout, stderr) = streams.map_or((None, None), |(out, err)| (Some(out), Some(err)));
    let drain_out = drain(child.stdout.take(), stdout);
    let drain_err = drain(child.stderr.take(), stderr);
    let drains = async {
        tokio::join!(drain_out, drain_err);
    };
    tokio::pin!(drains);
    let result = tokio::select! {
        status = child.wait() => {
            // A descendant can inherit a pipe even after the direct process exits.
            let _ = tokio::time::timeout(DRAIN_TIMEOUT, drains).await;
            status
        }
        () = &mut drains => child.wait().await,
    };
    match result {
        Ok(status) if status.success() => ChildOutcome::Normal,
        Ok(_) => ChildOutcome::Abnormal,
        Err(_) => ChildOutcome::Uncertain,
    }
}

async fn drain(reader: Option<impl AsyncRead + Unpin>, mut stream: Option<ConsoleStream>) {
    if let Some(mut reader) = reader {
        let mut bytes = vec![0; 4096].into_boxed_slice();
        while let Ok(count) = reader.read(&mut bytes).await {
            if count == 0 {
                break;
            }
            if let Some(stream) = &mut stream {
                stream.push(&bytes[..count]);
            }
        }
    }
    if let Some(stream) = stream {
        stream.finish();
    }
}
