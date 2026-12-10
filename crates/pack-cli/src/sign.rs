use std::{
    env,
    fs::{self, File},
    io::{self, Read},
    path::Path,
};

use launcher_core::catalog::CatalogSource;
use minisign::{SecretKey, SecretKeyBox, SignatureBox};

use crate::error::{Error, Result};

const KEY_ENV: &str = "PACK_CLI_SIGNING_KEY";
const PASSPHRASE_ENV: &str = "PACK_CLI_SIGNING_PASSPHRASE";
// Allow room for a minisign key's comment while bounding the external read.
const KEY_BOX_LIMIT: u64 = 16 * 1024;

pub fn sign(
    catalog: &CatalogSource,
    bytes: &[u8],
    key_file: Option<&Path>,
    non_interactive: bool,
) -> Result<Vec<u8>> {
    sign_with_inputs(
        catalog,
        bytes,
        key_file,
        non_interactive,
        |name| env::var(name),
        || rpassword::prompt_password("Catalog signing passphrase: "),
    )
}

/// Sign using injected secret inputs so callers can exercise the prompt boundary without a TTY.
#[doc(hidden)]
pub fn sign_with_inputs(
    catalog: &CatalogSource,
    bytes: &[u8],
    key_file: Option<&Path>,
    non_interactive: bool,
    read_env: impl Fn(&str) -> std::result::Result<String, env::VarError>,
    prompt: impl FnOnce() -> io::Result<String>,
) -> Result<Vec<u8>> {
    let key = load_signing_key(key_file, non_interactive, read_env, prompt)?;
    let signature = sign_bytes(&key, bytes, "RAFFALE catalog")?.to_bytes();

    // specs/010-pack-cli/data-model.md: Catalog baseline and candidate.detached signature when signed.
    catalog.verify_catalog(bytes, &signature).map_err(|_| {
        Error::new(
            "Sign",
            "Catalog verification failed. Check the candidate and use the signing key that matches the configured catalog public key.",
        )
    })?;
    Ok(signature)
}

/// Load the existing catalog signing key once for a private publication's signed documents.
pub fn protected_signer(
    key_file: Option<&Path>,
    non_interactive: bool,
) -> Result<impl Fn(&[u8]) -> Result<String> + use<>> {
    let key = load_signing_key(
        key_file,
        non_interactive,
        |name| env::var(name),
        || rpassword::prompt_password("Catalog signing passphrase: "),
    )?;
    Ok(
        move |bytes: &[u8]| {
            Ok(sign_bytes(&key, bytes, "RAFFALE private publication")?.into_string())
        },
    )
}

fn load_signing_key(
    key_file: Option<&Path>,
    non_interactive: bool,
    read_env: impl Fn(&str) -> std::result::Result<String, env::VarError>,
    prompt: impl FnOnce() -> io::Result<String>,
) -> Result<SecretKey> {
    let encrypted = match key_file {
        Some(path) => read_key_file(path)?,
        None => read_env(KEY_ENV)
            .ok()
            .filter(|key| !key.trim().is_empty())
            .ok_or_else(|| {
                Error::new(
                    "Sign",
                    "Set PACK_CLI_SIGNING_KEY to an encrypted minisign key or supply --key-file.",
                )
            })?,
    };
    let passphrase = if non_interactive {
        read_env(PASSPHRASE_ENV)
            .ok()
            .filter(|passphrase| !passphrase.is_empty())
            .ok_or_else(|| {
                Error::new(
                    "Sign",
                    "Set PACK_CLI_SIGNING_PASSPHRASE for noninteractive signing.",
                )
            })?
    } else {
        prompt().map_err(|_| {
            Error::new(
                "Sign",
                "Enter the passphrase in a terminal or use --non-interactive with PACK_CLI_SIGNING_PASSPHRASE.",
            )
        })?
    };

    SecretKeyBox::from(encrypted)
        .into_secret_key(Some(passphrase))
        .map_err(|_| {
            Error::new(
                "Sign",
                "Check the encrypted minisign key and its passphrase.",
            )
        })
}

fn sign_bytes(key: &SecretKey, bytes: &[u8], comment: &'static str) -> Result<SignatureBox> {
    minisign::sign(None, key, bytes, Some(comment), None).map_err(|_| {
        Error::new(
            "Sign",
            "Minisign could not create a signature. Retry signing.",
        )
    })
}

fn read_key_file(path: &Path) -> Result<String> {
    let unreadable = || {
        Error::new(
            "Sign",
            "Supply a readable external signing key with --key-file.",
        )
    };
    let absolute = std::path::absolute(path).map_err(|_| unreadable())?;
    reject_repository_path(&absolute)?;
    let resolved = fs::canonicalize(&absolute).map_err(|_| unreadable())?;
    reject_repository_path(&resolved)?;

    if !fs::metadata(&resolved).map_err(|_| unreadable())?.is_file() {
        return Err(unreadable());
    }
    let mut key = String::new();
    File::open(&resolved)
        .map_err(|_| unreadable())?
        .take(KEY_BOX_LIMIT + 1)
        .read_to_string(&mut key)
        .map_err(|_| unreadable())?;
    if key.len() as u64 > KEY_BOX_LIMIT {
        return Err(Error::new(
            "Sign",
            "The signing key file is too large. Supply an encrypted minisign key.",
        ));
    }
    Ok(key)
}

fn reject_repository_path(path: &Path) -> Result<()> {
    let outside_repository = || {
        Error::new(
            "Sign",
            "Store the signing key outside the repository and pass the external path.",
        )
    };
    let unchecked_location = || {
        Error::new(
            "Sign",
            "Could not check the signing key location. Supply a readable path outside the repository.",
        )
    };
    for directory in path.ancestors().skip(1) {
        let marker = directory.join(".git");
        match fs::symlink_metadata(&marker) {
            Ok(info) if info.is_dir() => match fs::symlink_metadata(marker.join("HEAD")) {
                Ok(_) => return Err(outside_repository()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err(unchecked_location()),
            },
            Ok(_) => return Err(outside_repository()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(unchecked_location()),
        }
    }
    Ok(())
}
