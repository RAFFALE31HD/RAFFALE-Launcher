#![allow(dead_code)]

use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    process::{self, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const SCENARIO_ENV: &str = "RAFFALE_TEST_LAUNCH_CHILD";
const RELEASE_FILE: &str = ".launch-fixture-release";
const HOLD_TIMEOUT: Duration = Duration::from_secs(30);
const HOLD_POLL: Duration = Duration::from_millis(10);

pub const ABNORMAL_EXIT: i32 = 23;
pub const READY_LINE: &str = "launch fixture ready";
pub const REPORT_PATH: &str = "crash-reports/crash-2026-01-01_00.00.00-client.txt";
pub const MINECRAFT_CANARY: &str = "fixture-minecraft-canary";

#[derive(Clone, Copy, Debug)]
pub enum Scenario {
    Success,
    NonZero,
    CrashReport,
    Hold,
    SplitOutput,
    Flood,
}

impl Scenario {
    fn selector(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::NonZero => "non-zero",
            Self::CrashReport => "crash-report",
            Self::Hold => "hold",
            Self::SplitOutput => "split-output",
            Self::Flood => "flood",
        }
    }
}

/// Use an existing disposable instance directory as the child's working directory.
pub fn command(instance_dir: impl AsRef<Path>, scenario: Scenario) -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args(["--ignored", "--nocapture", "--exact"])
        .arg(test_name())
        .env(SCENARIO_ENV, scenario.selector())
        .current_dir(instance_dir.as_ref())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

pub fn release(instance_dir: impl AsRef<Path>) -> io::Result<()> {
    fs::write(instance_dir.as_ref().join(RELEASE_FILE), [])
}

fn test_name() -> String {
    let (_, module) = module_path!().split_once("::").unwrap();
    format!("{module}::run")
}

#[test]
#[ignore = "subprocess entry point selected by launch_child::command"]
fn run() -> io::Result<()> {
    let Ok(selector) = env::var(SCENARIO_ENV) else {
        return Ok(());
    };
    let mut args = env::args_os();
    let name = test_name();
    if !args.any(|arg| arg == "--exact") || args.next().as_deref() != Some(name.as_ref()) {
        return Ok(());
    }

    let stdout = io::stdout();
    let stderr = io::stderr();
    let mut out = stdout.lock();
    let mut err = stderr.lock();
    writeln!(out, "{READY_LINE}")?;
    out.flush()?;

    let code = match selector.as_str() {
        "success" => {
            writeln!(err, "launch fixture stderr")?;
            0
        }
        "non-zero" => {
            writeln!(err, "launch fixture abnormal exit")?;
            ABNORMAL_EXIT
        }
        "crash-report" => {
            let report = Path::new(REPORT_PATH);
            fs::create_dir_all(report.parent().unwrap())?;
            fs::write(
                report,
                format!("launch fixture report\n{MINECRAFT_CANARY}\n"),
            )?;
            ABNORMAL_EXIT
        }
        "hold" => {
            wait_for_release()?;
            0
        }
        "split-output" => {
            write_split(&mut out)?;
            write_split(&mut err)?;
            0
        }
        "flood" => {
            flood(&mut out, &mut err)?;
            0
        }
        _ => return Err(io::Error::other("unknown launch fixture scenario")),
    };

    out.flush()?;
    err.flush()?;
    process::exit(code);
}

fn wait_for_release() -> io::Result<()> {
    let start = Instant::now();
    loop {
        match fs::remove_file(RELEASE_FILE) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        if start.elapsed() >= HOLD_TIMEOUT {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "launch fixture release was not received",
            ));
        }
        thread::sleep(HOLD_POLL);
    }
}

fn write_split(stream: &mut impl Write) -> io::Result<()> {
    let (prefix, suffix) = MINECRAFT_CANARY.as_bytes().split_at("fixture-".len());
    stream.write_all(prefix)?;
    stream.flush()?;
    stream.write_all(suffix)?;
    stream.write_all(b"\n\x1b[31mcontrol\x1b[0m\ninvalid: \xff\n")?;
    stream.flush()
}

fn flood(out: &mut impl Write, err: &mut impl Write) -> io::Result<()> {
    // Exceed the per-line and per-tail budgets in feature 006 R5 on both streams.
    static OVERSIZED_LINE: [u8; 32 * 1024] = [b'X'; 32 * 1024];
    for stream in [&mut *out as &mut dyn Write, &mut *err as &mut dyn Write] {
        stream.write_all(&OVERSIZED_LINE)?;
        stream.write_all(b"\n")?;
    }
    let line = [b'x'; 1023];
    for _ in 0..512 {
        out.write_all(&line)?;
        out.write_all(b"\n")?;
        err.write_all(&line)?;
        err.write_all(b"\n")?;
    }
    writeln!(out, "launch fixture stdout tail")?;
    writeln!(err, "launch fixture stderr tail")
}
