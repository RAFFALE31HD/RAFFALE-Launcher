//! Small file-system helpers shared by the core.

use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

/// Replace `path` atomically: write a temp file in the same directory, `sync_all`, rename.
/// On failure the previous file is untouched (constitution, Principle IV).
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent directory"))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Lexically absolute, normalized path (`.` and `..` resolved, symlinks not followed), then
/// canonicalized through the longest existing ancestor so that existing symlinks are resolved.
pub(crate) fn normalize(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut lexical = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other),
        }
    }
    // Canonicalize the existing prefix (resolves symlinks and, on Windows, case and 8.3 names).
    let mut existing = lexical.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        match existing.file_name() {
            Some(name) => {
                rest.push(name.to_owned());
                existing.pop();
            }
            None => return Ok(lexical),
        }
    }
    let mut out = dunce_like(fs::canonicalize(&existing)?);
    for name in rest.into_iter().rev() {
        out.push(name);
    }
    Ok(out)
}

/// `fs::canonicalize` returns `\\?\C:\...` on Windows; strip the verbatim prefix for plain
/// drive paths so comparisons and user-facing paths stay readable.
fn dunce_like(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = path.to_str()
            && let Some(rest) = s.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return PathBuf::from(rest);
        }
    }
    path
}

/// Longest existing ancestor of `path` (itself included).
pub(crate) fn existing_ancestor(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| p.exists())
}

pub(crate) fn windows_device(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ');
    matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}
