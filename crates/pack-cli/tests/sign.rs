mod common;

use std::{env::VarError, fs, io};

use common::{
    CATALOG_BYTES, Fixture, PASSPHRASE_ENV, SIGNING_KEY_ENV, SigningFixture, assert_redacted,
};
use pack_cli::sign::{sign, sign_with_inputs};

#[test]
fn signs_exact_catalog_bytes_from_an_external_file() {
    let fixture = Fixture::new();
    let key = SigningFixture::new();
    let catalog = key.catalog();
    let signature = sign_with_inputs(
        &catalog,
        CATALOG_BYTES,
        Some(key.path()),
        true,
        |name| {
            assert_eq!(name, PASSPHRASE_ENV);
            Ok(key.passphrase.to_owned())
        },
        || panic!("noninteractive signing prompted"),
    )
    .unwrap();

    catalog.verify_catalog(CATALOG_BYTES, &signature).unwrap();
    let mut altered = CATALOG_BYTES.to_vec();
    assert_eq!(altered.pop(), Some(b'\n'));
    altered.push(b' ');
    assert!(catalog.verify_catalog(&altered, &signature).is_err());

    assert_eq!(fs::read_dir(&fixture.workspace).unwrap().count(), 0);
    fs::write(fixture.workspace.join("catalog.json"), CATALOG_BYTES).unwrap();
    fs::write(fixture.workspace.join("catalog.json.minisig"), &signature).unwrap();
    key.assert_tree_redacted(&fixture.workspace);
}

#[test]
fn signs_with_the_environment_key_and_passphrase() {
    let key = SigningFixture::new();
    let catalog = key.catalog();
    let signature = sign_with_inputs(
        &catalog,
        CATALOG_BYTES,
        None,
        true,
        |name| match name {
            SIGNING_KEY_ENV => Ok(key.encrypted.clone()),
            PASSPHRASE_ENV => Ok(key.passphrase.to_owned()),
            _ => panic!("unexpected environment input"),
        },
        || panic!("noninteractive signing prompted"),
    )
    .unwrap();
    catalog.verify_catalog(CATALOG_BYTES, &signature).unwrap();
    key.assert_redacted(&signature);
}

#[test]
fn interactive_signing_reads_the_passphrase_only_through_the_prompt() {
    let key = SigningFixture::new();
    let catalog = key.catalog();
    let signature = sign_with_inputs(
        &catalog,
        CATALOG_BYTES,
        Some(key.path()),
        false,
        |_| panic!("interactive signing read an environment variable"),
        || Ok(key.passphrase.to_owned()),
    )
    .unwrap();
    catalog.verify_catalog(CATALOG_BYTES, &signature).unwrap();

    let canary = "pack-cli-prompt-error-canary";
    let Err(error) = sign_with_inputs(
        &catalog,
        CATALOG_BYTES,
        Some(key.path()),
        false,
        |_| panic!("interactive signing read an environment variable"),
        || Err(io::Error::other(canary)),
    ) else {
        panic!("failed prompt yielded a signature");
    };
    let diagnostic = format!("{error} {error:?}");
    assert!(diagnostic.contains("--non-interactive"));
    assert_redacted(diagnostic.as_bytes(), canary.as_bytes());
}

#[test]
fn missing_noninteractive_passphrase_fails_without_a_prompt() {
    let key = SigningFixture::new();
    for passphrase in [Err(VarError::NotPresent), Ok(String::new())] {
        let Err(error) = sign_with_inputs(
            &key.catalog(),
            CATALOG_BYTES,
            Some(key.path()),
            true,
            |_| passphrase.clone(),
            || panic!("noninteractive signing prompted"),
        ) else {
            panic!("missing passphrase yielded a signature");
        };
        let diagnostic = format!("{error} {error:?}");
        assert!(diagnostic.contains(PASSPHRASE_ENV));
        key.assert_redacted(diagnostic.as_bytes());
    }
}

#[test]
fn missing_environment_key_fails_before_requesting_a_passphrase() {
    let key = SigningFixture::new();
    let Err(error) = sign_with_inputs(
        &key.catalog(),
        CATALOG_BYTES,
        None,
        false,
        |name| {
            assert_eq!(name, SIGNING_KEY_ENV);
            Err(VarError::NotPresent)
        },
        || panic!("missing key triggered a prompt"),
    ) else {
        panic!("missing key yielded a signature");
    };
    let diagnostic = format!("{error} {error:?}");
    assert!(diagnostic.contains(SIGNING_KEY_ENV));
    key.assert_redacted(diagnostic.as_bytes());
}

#[test]
fn rejects_untrusted_signing_keys_and_invalid_catalogs() {
    let key = SigningFixture::new();
    let other = SigningFixture::new();
    for (catalog, bytes) in [
        (other.catalog(), CATALOG_BYTES),
        (key.catalog(), b"invalid catalog".as_slice()),
    ] {
        let Err(error) = sign_with_inputs(
            &catalog,
            bytes,
            Some(key.path()),
            true,
            |_| Ok(key.passphrase.to_owned()),
            || panic!("noninteractive signing prompted"),
        ) else {
            panic!("invalid signed catalog yielded a signature");
        };
        let diagnostic = format!("{error} {error:?}");
        key.assert_redacted(diagnostic.as_bytes());
        other.assert_redacted(diagnostic.as_bytes());
    }
}

#[test]
fn rejects_wrong_passphrases_malformed_keys_and_unencrypted_keys() {
    let key = SigningFixture::new();
    let wrong_passphrase = "pack-cli-wrong-passphrase-canary";
    let malformed_key = "pack-cli-malformed-key-canary";
    let unencrypted_key = minisign::KeyPair::generate_unencrypted_keypair()
        .unwrap()
        .sk
        .to_box(None)
        .unwrap()
        .into_string();
    for (encrypted, password) in [
        (key.encrypted.as_str(), wrong_passphrase),
        (malformed_key, key.passphrase),
        (unencrypted_key.as_str(), key.passphrase),
    ] {
        let Err(error) = sign_with_inputs(
            &key.catalog(),
            CATALOG_BYTES,
            None,
            true,
            |name| match name {
                SIGNING_KEY_ENV => Ok(encrypted.to_owned()),
                PASSPHRASE_ENV => Ok(password.to_owned()),
                _ => panic!("unexpected environment input"),
            },
            || panic!("noninteractive signing prompted"),
        ) else {
            panic!("invalid signing material yielded a signature");
        };
        let diagnostic = format!("{error} {error:?}");
        key.assert_redacted(diagnostic.as_bytes());
        assert_redacted(diagnostic.as_bytes(), wrong_passphrase.as_bytes());
        assert_redacted(diagnostic.as_bytes(), malformed_key.as_bytes());
        assert_redacted(
            diagnostic.as_bytes(),
            unencrypted_key.lines().nth(1).unwrap().as_bytes(),
        );
    }
}

#[test]
fn rejects_key_files_in_a_worktree_before_requesting_a_passphrase() {
    let fixture = Fixture::new();
    let key = SigningFixture::new();
    let worktree = fixture.workspace.join("worktree");
    fs::create_dir(&worktree).unwrap();
    fs::write(worktree.join(".git"), b"gitdir: ../metadata\n").unwrap();
    let canary = "pack-cli-key-path-canary";
    let inside = worktree.join(canary);
    fs::write(&inside, &key.encrypted).unwrap();

    let Err(error) = sign(&key.catalog(), CATALOG_BYTES, Some(&inside), false) else {
        panic!("worktree key yielded a signature");
    };
    let diagnostic = format!("{error} {error:?}");
    assert!(diagnostic.contains("repository"));
    key.assert_redacted(diagnostic.as_bytes());
    assert_redacted(diagnostic.as_bytes(), canary.as_bytes());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let incoming = fixture.workspace.join("incoming");
        symlink(&inside, &incoming).unwrap();
        let outgoing = worktree.join("outgoing");
        symlink(key.path(), &outgoing).unwrap();
        for alias in [incoming, outgoing] {
            let Err(error) = sign(&key.catalog(), CATALOG_BYTES, Some(&alias), false) else {
                panic!("worktree key alias yielded a signature");
            };
            assert!(error.to_string().contains("repository"));
        }
    }
}

#[test]
fn rejects_key_files_in_a_checkout_with_git_metadata() {
    let fixture = Fixture::new();
    let key = SigningFixture::new();
    let metadata = fixture.workspace.join(".git");
    fs::create_dir(&metadata).unwrap();
    fs::write(metadata.join("HEAD"), b"ref: refs/heads/main\n").unwrap();
    let inside = fixture.workspace.join("key");
    fs::write(&inside, &key.encrypted).unwrap();
    let Err(error) = sign(&key.catalog(), CATALOG_BYTES, Some(&inside), false) else {
        panic!("checkout path yielded a signature");
    };
    assert!(error.to_string().contains("repository"));
}
