//! OS and execution-architecture selection for Mojang manifests.

use std::{collections::BTreeMap, io, str::FromStr};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatingSystem {
    Windows,
    Linux,
    MacOs,
}

impl OperatingSystem {
    pub fn mojang(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::MacOs => "osx",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Architecture {
    X64,
    Arm64,
    X86,
}

impl FromStr for Architecture {
    type Err = io::Error;

    fn from_str(value: &str) -> io::Result<Self> {
        match value {
            "x64" | "x86_64" | "amd64" => Ok(Self::X64),
            "aarch64" | "arm64" => Ok(Self::Arm64),
            "x86" | "i386" | "i686" => Ok(Self::X86),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported processor architecture",
            )),
        }
    }
}

impl Architecture {
    pub fn id(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
            Self::X86 => "x86",
        }
    }

    pub fn legacy_width(self) -> &'static str {
        match self {
            Self::X64 | Self::Arm64 => "64",
            Self::X86 => "32",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CompatibilityMode {
    #[default]
    Native,
    X64Emulation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Platform {
    pub os: OperatingSystem,
    pub host: Architecture,
    pub execution: Architecture,
    pub os_version: String,
    pub compatibility: CompatibilityMode,
}

impl Platform {
    pub fn new(
        os: OperatingSystem,
        host: Architecture,
        execution: Architecture,
        os_version: String,
    ) -> Self {
        Self {
            os,
            host,
            execution,
            os_version,
            compatibility: CompatibilityMode::Native,
        }
    }

    pub async fn detect() -> io::Result<Self> {
        let process_arch: Architecture = std::env::consts::ARCH.parse()?;
        let os = match std::env::consts::OS {
            "linux" => OperatingSystem::Linux,
            "windows" => OperatingSystem::Windows,
            "macos" => OperatingSystem::MacOs,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "unsupported operating system",
                ));
            }
        };
        let host = detect_host(process_arch).await;
        let os_version = sysinfo::System::kernel_version().unwrap_or_default();
        Ok(Self::new(os, host, host, os_version))
    }

    /// A translated launcher process demonstrates that the system can run x64 code.
    pub(super) fn x64_emulation_available(&self) -> bool {
        self.host == Architecture::Arm64
            && matches!(self.os, OperatingSystem::Windows | OperatingSystem::MacOs)
            && cfg!(target_arch = "x86_64")
    }

    pub fn with_compatibility(
        mut self,
        mode: CompatibilityMode,
        emulation_available: bool,
    ) -> io::Result<Self> {
        self.execution = match mode {
            CompatibilityMode::Native => self.host,
            CompatibilityMode::X64Emulation
                if self.host == Architecture::Arm64
                    && matches!(self.os, OperatingSystem::Windows | OperatingSystem::MacOs)
                    && emulation_available =>
            {
                Architecture::X64
            }
            CompatibilityMode::X64Emulation => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "x64 emulation unavailable",
                ));
            }
        };
        self.compatibility = mode;
        Ok(self)
    }

    pub fn java_platform(&self) -> io::Result<&'static str> {
        use Architecture::{Arm64, X64, X86};
        use OperatingSystem::{Linux, MacOs, Windows};
        match (self.os, self.execution) {
            (Linux, X64) => Ok("linux"),
            (Linux, X86) => Ok("linux-i386"),
            (MacOs, X64) => Ok("mac-os"),
            (MacOs, Arm64) => Ok("mac-os-arm64"),
            (Windows, X64) => Ok("windows-x64"),
            (Windows, Arm64) => Ok("windows-arm64"),
            (Windows, X86) => Ok("windows-x86"),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Mojang runtime platform unavailable",
            )),
        }
    }
}

#[cfg(windows)]
async fn detect_host(process: Architecture) -> Architecture {
    use std::{path::PathBuf, time::Duration};
    if process == Architecture::Arm64 {
        return process;
    }
    let Some(root) = std::env::var_os("SystemRoot").map(PathBuf::from) else {
        return process;
    };
    if !root.is_absolute() {
        return process;
    }
    let executable = root.join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut probe = tokio::process::Command::new(executable);
    probe.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
        "(Get-CimInstance -ClassName Win32_Processor -Property Architecture -OperationTimeoutSec 3 | Select-Object -First 1 -ExpandProperty Architecture)"])
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(4), probe.output()).await {
        Ok(Ok(output)) if output.status.success() => {
            match std::str::from_utf8(&output.stdout).map(str::trim) {
                Ok("12") => Architecture::Arm64,
                Ok("9") => Architecture::X64,
                Ok("0") => Architecture::X86,
                _ => process,
            }
        }
        _ => process,
    }
}

#[cfg(target_os = "macos")]
async fn detect_host(process: Architecture) -> Architecture {
    if process != Architecture::X64 {
        return process;
    }
    let mut probe = tokio::process::Command::new("/usr/bin/arch");
    probe
        .args([
            "-x86_64",
            "/usr/sbin/sysctl",
            "-n",
            "sysctl.proc_translated",
        ])
        .kill_on_drop(true);
    match tokio::time::timeout(std::time::Duration::from_secs(2), probe.output()).await {
        Ok(Ok(output)) if output.status.success() && output.stdout.trim_ascii() == b"1" => {
            Architecture::Arm64
        }
        _ => process,
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
async fn detect_host(process: Architecture) -> Architecture {
    std::future::ready(process).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Allow,
    Disallow,
}

#[derive(Debug, Deserialize)]
pub struct Rule {
    action: Action,
    os: Option<OsPredicate>,
    #[serde(default)]
    features: BTreeMap<String, bool>,
}

#[derive(Debug, Deserialize)]
struct OsPredicate {
    name: Option<String>,
    arch: Option<String>,
    version: Option<String>,
}

pub fn rules_allow(
    rules: &[Rule],
    platform: &Platform,
    features: &BTreeMap<String, bool>,
) -> io::Result<bool> {
    let mut allowed = rules.is_empty();
    for rule in rules {
        if let Some(os) = &rule.os
            && !os.matches(platform)?
        {
            continue;
        }
        if rule
            .features
            .iter()
            .all(|(key, value)| features.get(key).copied().unwrap_or(false) == *value)
        {
            allowed = rule.action == Action::Allow;
        }
    }
    Ok(allowed)
}

impl OsPredicate {
    fn matches(&self, platform: &Platform) -> io::Result<bool> {
        if self
            .name
            .as_ref()
            .is_some_and(|name| name != platform.os.mojang())
            || self
                .arch
                .as_ref()
                .is_some_and(|arch| arch.parse::<Architecture>().ok() != Some(platform.execution))
        {
            return Ok(false);
        }
        let Some(pattern) = &self.version else {
            return Ok(true);
        };
        let expression = regex::RegexBuilder::new(pattern)
            .size_limit(128 * 1024)
            .build()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid OS version rule"))?;
        Ok(expression.is_match(&platform.os_version))
    }
}
