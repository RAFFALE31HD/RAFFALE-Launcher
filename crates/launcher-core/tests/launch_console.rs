use std::path::Path;

use launcher_core::launch::console::{
    DiagnosticsStore, MAX_AGGREGATE_BYTES, MAX_LINE_BYTES, MAX_PAGE_BYTES, MAX_TAIL_BYTES,
    Sanitizer, StreamKind,
};

#[tokio::test]
async fn drains_both_streams_and_coalesces_sanitized_updates() {
    let store = DiagnosticsStore::default();
    store.begin("pack", "session");
    let mut updates = store.subscribe("pack", "session").unwrap();
    let canary = "synthetic-game-credential";
    let sanitizer = Sanitizer::new(Some(Path::new("/fixture/home")), &[canary]);
    let mut stdout = store.stream("pack", "session", StreamKind::Stdout, sanitizer.clone());
    let mut stderr = store.stream("pack", "session", StreamKind::Stderr, sanitizer);

    stdout.push(b"plain synthetic-game-");
    stderr.push(b"\x1b]0;hidden\x1b");
    stdout.push(b"\x1b[31mcredential\x1b[0m /fixture/home/file\r\n");
    stderr.push(b"\\err\x00or\ttext");
    stderr.finish();

    assert_eq!(updates.changed().await, Some(2));
    let snapshot = store.console("pack", "session", None).unwrap();
    assert_eq!(snapshot.high_water, 2);
    assert_eq!(snapshot.next_sequence, 2);
    assert!(!snapshot.truncated);
    assert!(!snapshot.gap);
    assert_eq!(snapshot.lines[0].stream, StreamKind::Stdout);
    assert_eq!(snapshot.lines[0].text, "plain [REDACTED] ~/file");
    assert_eq!(snapshot.lines[1].stream, StreamKind::Stderr);
    assert_eq!(snapshot.lines[1].text, "error\ttext");
}

#[test]
fn unsafe_spans_are_discarded_and_mark_sequence_gaps() {
    let store = DiagnosticsStore::default();
    store.begin("pack", "session");
    let mut stream = store.stream(
        "pack",
        "session",
        StreamKind::Stdout,
        Sanitizer::new(None, &[]),
    );

    stream.push(b"before\ninvalid \xff bytes\n");
    for _ in 0..3 {
        stream.push(&vec![b'x'; MAX_LINE_BYTES]);
    }
    stream.push(b"oversized suffix\n\x1b]unterminated\nafter\n");
    stream.finish();

    let page = store.console("pack", "session", Some(1)).unwrap();
    assert!(page.truncated);
    assert!(page.gap);
    assert_eq!(page.high_water, 5);
    assert_eq!(page.lines.len(), 1);
    assert_eq!(page.lines[0].text, "after");
}

#[test]
fn bounds_retention_and_pages_without_readers_and_freezes_copy_high_water() {
    let store = DiagnosticsStore::default();
    store.begin("pack", "session");
    let mut stream = store.stream(
        "pack",
        "session",
        StreamKind::Stdout,
        Sanitizer::new(None, &[]),
    );
    let line = format!("{}\n", "é".repeat((MAX_LINE_BYTES - 2) / 2));
    let line_count = 2 * MAX_TAIL_BYTES / line.len();
    for _ in 0..line_count {
        stream.push(line.as_bytes());
    }

    let first = store.console("pack", "session", None).unwrap();
    assert!(first.gap);
    assert_eq!(first.high_water, line_count as u64);
    stream.push(b"after the snapshot\n");

    let mut retained_bytes = first
        .lines
        .iter()
        .map(|line| line.text.len() + 1)
        .sum::<usize>();
    assert!(retained_bytes <= MAX_PAGE_BYTES);
    let mut next = first.next_sequence;
    while next < first.high_water {
        let page = store
            .console_through("pack", "session", Some(next), Some(first.high_water))
            .unwrap();
        assert!(page.next_sequence > next);
        assert!(
            page.lines
                .iter()
                .all(|line| line.sequence <= first.high_water)
        );
        let bytes = page
            .lines
            .iter()
            .map(|line| line.text.len() + 1)
            .sum::<usize>();
        assert!(bytes <= MAX_PAGE_BYTES);
        retained_bytes += bytes;
        next = page.next_sequence;
    }
    assert!(retained_bytes <= MAX_TAIL_BYTES);
}

#[test]
fn aggregate_retention_evicts_terminal_payload_first_and_preserves_descriptors() {
    let store = DiagnosticsStore::default();
    let sanitizer = Sanitizer::new(None, &[]);
    let line = format!("{}\n", "x".repeat(MAX_LINE_BYTES - 1));
    let fill = |pack: &str| {
        store.begin(pack, "session");
        let mut stream = store.stream(pack, "session", StreamKind::Stdout, sanitizer.clone());
        for _ in 0..(MAX_TAIL_BYTES / line.len()) {
            stream.push(line.as_bytes());
        }
        stream.finish();
    };
    fill("first-active");
    fill("terminal");
    store.mark_terminal("terminal", "session");

    for index in 0..(MAX_AGGREGATE_BYTES / MAX_TAIL_BYTES - 2) {
        fill(&format!("pack-{index}"));
    }
    fill("last-active");
    let retired = store.console("terminal", "session", Some(0)).unwrap();
    assert_eq!(retired.lines, []);
    assert!(retired.truncated && retired.gap);
    assert_eq!(retired.high_water, (MAX_TAIL_BYTES / line.len()) as u64);
    assert_ne!(
        store
            .console("first-active", "session", None)
            .unwrap()
            .lines,
        []
    );

    fill("overflow-active");
    let reclaimed = store.console("first-active", "session", Some(0)).unwrap();
    assert!(reclaimed.gap);
}

#[tokio::test]
async fn replacement_closes_old_updates_and_late_drains_cannot_write_to_new_session() {
    let store = DiagnosticsStore::default();
    store.begin("pack", "old");
    let mut updates = store.subscribe("pack", "old").unwrap();
    let mut old = store.stream("pack", "old", StreamKind::Stderr, Sanitizer::new(None, &[]));
    old.push(b"old\n");
    store.begin("pack", "new");
    old.push(b"late\n");

    assert_eq!(updates.changed().await, None);
    assert!(store.console("pack", "old", None).is_none());
    assert_eq!(store.console("pack", "new", None).unwrap().high_water, 0);
}
