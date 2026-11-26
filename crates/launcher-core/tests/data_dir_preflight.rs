//! T037 — data directory preflight (FR-012, research R10).

use std::fs;
use std::io;
use std::path::Path;

use launcher_core::data_dir::preflight::{MIN_MARGIN_BYTES, SpaceProbe, preflight, required_bytes};
use launcher_core::error::{CoreError, ErrorCode};

struct FixedSpace(u64);

impl SpaceProbe for FixedSpace {
    fn available_bytes(&self, _path: &Path) -> io::Result<u64> {
        Ok(self.0)
    }
}

const PLENTY: FixedSpace = FixedSpace(u64::MAX / 2);

fn code(result: Result<impl std::fmt::Debug, CoreError>) -> ErrorCode {
    result.unwrap_err().code()
}

fn setup() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let current = tmp.path().join("current");
    fs::create_dir_all(current.join("logs")).unwrap();
    fs::write(current.join("logs").join("a.log"), vec![b'x'; 1000]).unwrap();
    (tmp, current)
}

#[test]
fn accepts_a_new_folder_and_leaves_no_trace() {
    let (tmp, current) = setup();
    let target = tmp.path().join("new");
    let candidate = preflight(&current, &target, &PLENTY).unwrap();
    assert_eq!(candidate.path, target);
    assert_eq!(candidate.content_bytes, 1000);
    assert!(
        !target.exists(),
        "preflight must not leave the probe directory behind"
    );
}

#[test]
fn accepts_an_existing_empty_folder_and_keeps_it() {
    let (tmp, current) = setup();
    let target = tmp.path().join("empty");
    fs::create_dir(&target).unwrap();
    preflight(&current, &target, &PLENTY).unwrap();
    assert!(target.is_dir());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
}

#[test]
fn missing_current_directory_counts_as_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let candidate = preflight(
        &tmp.path().join("never-created"),
        &tmp.path().join("new"),
        &PLENTY,
    )
    .unwrap();
    assert_eq!(candidate.content_bytes, 0);
}

#[test]
fn refuses_the_same_directory() {
    let (_tmp, current) = setup();
    assert_eq!(
        code(preflight(&current, &current, &PLENTY)),
        ErrorCode::DataDirSame
    );
    assert_eq!(
        code(preflight(
            &current,
            &current.join("logs").join(".."),
            &PLENTY
        )),
        ErrorCode::DataDirSame
    );
}

#[test]
fn refuses_nested_directories_both_ways() {
    let (tmp, current) = setup();
    assert_eq!(
        code(preflight(&current, &current.join("sub"), &PLENTY)),
        ErrorCode::DataDirNested
    );
    let parent_target = tmp.path();
    assert_eq!(
        code(preflight(&current, parent_target, &PLENTY)),
        ErrorCode::DataDirNested
    );
}

#[test]
fn refuses_a_non_empty_folder() {
    let (tmp, current) = setup();
    let target = tmp.path().join("busy");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("photo.png"), b"x").unwrap();
    assert_eq!(
        code(preflight(&current, &target, &PLENTY)),
        ErrorCode::DataDirNotEmpty
    );
}

#[test]
fn refuses_a_file_as_target() {
    let (tmp, current) = setup();
    let target = tmp.path().join("file");
    fs::write(&target, b"x").unwrap();
    assert_eq!(
        code(preflight(&current, &target, &PLENTY)),
        ErrorCode::DataDirNotWritable
    );
}

#[cfg(unix)]
#[test]
fn refuses_a_read_only_location() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, current) = setup();
    let ro = tmp.path().join("ro");
    fs::create_dir(&ro).unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    let result = preflight(&current, &ro.join("new"), &PLENTY);
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(code(result), ErrorCode::DataDirNotWritable);
}

#[test]
fn required_space_is_content_plus_the_larger_of_10_percent_and_100_mib() {
    assert_eq!(required_bytes(1000), 1000 + MIN_MARGIN_BYTES);
    let big = 20 * 1024 * 1024 * 1024_u64;
    assert_eq!(required_bytes(big), big + big / 10);
}

#[test]
fn refuses_insufficient_space_with_byte_params() {
    let (tmp, current) = setup();
    let err = preflight(&current, &tmp.path().join("new"), &FixedSpace(500)).unwrap_err();
    let ipc = err.to_ipc();
    assert_eq!(ipc.code, ErrorCode::DataDirInsufficientSpace);
    assert_eq!(
        ipc.params["requiredBytes"],
        required_bytes(1000).to_string()
    );
    assert_eq!(ipc.params["availableBytes"], "500");
}
