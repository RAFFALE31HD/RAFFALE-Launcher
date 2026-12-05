//! Safe diagnostics for the publishing CLI.

use std::fmt;

use launcher_core::install::archive::RelativePath;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Error {
    stage: &'static str,
    detail: &'static str,
    entry: Option<String>,
}

impl Error {
    /// Use trusted, static stage and detail strings to describe the failure.
    pub fn new(stage: &'static str, detail: &'static str) -> Self {
        Self {
            stage,
            detail,
            entry: None,
        }
    }

    /// Attach a public portable destination when it is safe to render verbatim.
    /// Callers must keep protected names and opaque credentials out of this argument.
    pub fn entry(stage: &'static str, entry: &str, detail: &'static str) -> Self {
        Self::new(stage, detail).with_entry(entry)
    }

    #[must_use]
    pub fn with_entry(mut self, entry: &str) -> Self {
        // Match the catalog destination length and omit URL syntax and whitespace.
        if entry.len() <= 200
            && entry.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_' | b'+')
            })
            && RelativePath::new(entry).is_ok()
        {
            self.entry = Some(entry.to_owned());
        }
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.stage)?;
        if let Some(entry) = &self.entry {
            write!(formatter, " [{entry}]")?;
        }
        write!(formatter, ": {}", self.detail)
    }
}

impl std::error::Error for Error {}
