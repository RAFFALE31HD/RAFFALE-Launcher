use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use launcher_core::launch::console::{DiagnosticsStore, MAX_PAGE_BYTES, Sanitizer};
use launcher_core::launch::crash::{CrashBaseline, ExitOutcome, MAX_REPORT_BYTES, classify_exit};

fn report_path(instance: &Path, name: &str) -> PathBuf {
    instance.join("crash-reports").join(format!("{name}.txt"))
}

#[cfg(unix)]
fn exit_status(code: i32) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt as _;
    ExitStatus::from_raw(code << 8)
}

#[cfg(windows)]
fn exit_status(code: u32) -> ExitStatus {
    use std::os::windows::process::ExitStatusExt as _;
    ExitStatus::from_raw(code)
}

#[test]
fn distinguishes_normal_and_abnormal_exits() {
    assert_eq!(classify_exit(exit_status(0)), ExitOutcome::Normal);
    assert_eq!(classify_exit(exit_status(7)), ExitOutcome::Abnormal);
}

#[cfg(unix)]
#[test]
fn signal_termination_is_abnormal() {
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(
        classify_exit(ExitStatus::from_raw(15)),
        ExitOutcome::Abnormal
    );
}

#[test]
fn identifies_new_or_changed_report_and_ignores_old_reports() {
    let dir = tempfile::tempdir().unwrap();
    let old = report_path(dir.path(), "crash-old");
    fs::create_dir(old.parent().unwrap()).unwrap();
    fs::write(&old, "old report").unwrap();
    let baseline = CrashBaseline::capture(dir.path());
    assert!(baseline.select().is_none());
    fs::write(report_path(dir.path(), "notes"), "unrelated text").unwrap();
    assert!(baseline.select().is_none());

    let new = report_path(dir.path(), "crash-new");
    fs::write(&new, "new report").unwrap();
    let sanitizer = Sanitizer::new(None, &[]);
    let retained = baseline.select().unwrap().read(&sanitizer).unwrap();
    assert_eq!(retained.page(None).unwrap().text, "new report");

    let baseline = CrashBaseline::capture(dir.path());
    fs::write(&old, "changed report with different length").unwrap();
    let retained = baseline.select().unwrap().read(&sanitizer).unwrap();
    assert_eq!(
        retained.page(None).unwrap().text,
        "changed report with different length"
    );
}

#[test]
fn accepts_a_created_directory_but_rejects_ambiguous_reports() {
    let dir = tempfile::tempdir().unwrap();
    let baseline = CrashBaseline::capture(dir.path());
    assert!(baseline.select().is_none());
    let first = report_path(dir.path(), "crash-first");
    fs::create_dir(first.parent().unwrap()).unwrap();
    fs::write(&first, "first report").unwrap();
    assert!(baseline.select().is_some());
    fs::write(report_path(dir.path(), "crash-second"), "second report").unwrap();
    assert!(baseline.select().is_none());
}

#[cfg(unix)]
#[test]
fn rejects_symbolic_links_hard_links_and_linked_report_directories() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let fixture = outside.path().join("crash-outside.txt");
    fs::write(&fixture, "outside").unwrap();

    let baseline = CrashBaseline::capture(dir.path());
    let local = report_path(dir.path(), "crash-link");
    fs::create_dir(local.parent().unwrap()).unwrap();
    symlink(&fixture, &local).unwrap();
    assert!(baseline.select().is_none());
    fs::remove_file(&local).unwrap();
    fs::hard_link(&fixture, &local).unwrap();
    assert!(baseline.select().is_none());
    fs::remove_dir_all(local.parent().unwrap()).unwrap();
    symlink(outside.path(), local.parent().unwrap()).unwrap();
    assert!(baseline.select().is_none());
}

#[test]
fn rejects_report_replaced_after_attribution() {
    let dir = tempfile::tempdir().unwrap();
    let path = report_path(dir.path(), "crash-replaced");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let baseline = CrashBaseline::capture(dir.path());
    fs::write(&path, "initial").unwrap();
    let candidate = baseline.select().unwrap();
    let replacement = path.with_extension("tmp");
    fs::write(&replacement, "changed").unwrap();
    fs::remove_file(&path).unwrap();
    fs::rename(&replacement, &path).unwrap();

    assert!(candidate.read(&Sanitizer::new(None, &[])).is_none());
}

#[test]
fn sanitizes_and_pages_bounded_report_text_for_only_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = report_path(dir.path(), "crash-large");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let baseline = CrashBaseline::capture(dir.path());
    let secret = "synthetic-game-credential";
    let contents = format!(
        "reported synthetic-game-\x1b[31mcredential /fixture/home/log\n{}",
        "é output\n".repeat(MAX_REPORT_BYTES / 3)
    );
    fs::write(&path, contents).unwrap();
    let report = baseline
        .select()
        .unwrap()
        .read(&Sanitizer::new(Some(Path::new("/fixture/home")), &[secret]))
        .unwrap();
    let store = DiagnosticsStore::default();
    store.begin("pack", "session");
    store.set_report("pack", "session", report);
    assert!(store.report("pack", "other", None).is_none());
    assert!(store.report("pack", "session", Some(u32::MAX)).is_none());
    let mut cursor = None;
    let mut assembled = String::new();
    loop {
        let page = store.report("pack", "session", cursor).unwrap();
        assert!(page.truncated);
        assert!(page.text.len() <= MAX_PAGE_BYTES);
        assembled.push_str(&page.text);
        let Some(next) = page.next_cursor else { break };
        assert!(next > cursor.unwrap_or_default());
        cursor = Some(next);
    }
    assert!(assembled.starts_with("reported [REDACTED] ~/log\n"));
    assert!(!assembled.contains(secret));
    assert!(assembled.len() <= MAX_REPORT_BYTES);
    store.begin("pack", "next");
    assert!(store.report("pack", "session", None).is_none());
    assert!(store.report("pack", "next", None).is_none());
}
