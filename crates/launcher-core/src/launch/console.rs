//! In-memory session diagnostics. Only sanitized text enters the shared retention store.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use ts_rs::TS;

use crate::logging::redact::Redactor;

use super::crash::{ReportPage, SanitizedReport};

// Feature 006, research R5.
pub const MAX_LINE_BYTES: usize = 16 * 1024;
pub const MAX_TAIL_BYTES: usize = 256 * 1024;
pub const MAX_PAGE_BYTES: usize = 64 * 1024;
pub const MAX_AGGREGATE_BYTES: usize = 8 * 1024 * 1024;

const REDACTED: &str = "[REDACTED]";

#[derive(Clone)]
pub struct Sanitizer {
    home: Redactor,
    credentials: Arc<[SecretString]>,
}

impl fmt::Debug for Sanitizer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Sanitizer").finish_non_exhaustive()
    }
}

impl Sanitizer {
    pub fn new(home: Option<&Path>, credentials: &[&str]) -> Self {
        Self {
            home: Redactor::for_platform(home),
            credentials: credentials
                .iter()
                .filter(|value| !value.is_empty())
                .map(|value| SecretString::from(*value))
                .collect(),
        }
    }

    /// Reject malformed or incomplete control sequences and invalid UTF-8 as whole lines.
    fn line(&self, bytes: &[u8]) -> Option<String> {
        let raw = std::str::from_utf8(bytes).ok()?;
        let mut visible = String::with_capacity(raw.len());
        let mut chars = raw.chars();
        while let Some(character) = chars.next() {
            let control = match character {
                '\x1b' => match chars.next()? {
                    '[' => Control::Csi,
                    ']' => Control::Osc,
                    'P' | 'X' | '^' | '_' => Control::String,
                    intermediate @ ' '..='/' => {
                        let mut end = intermediate;
                        while matches!(end, ' '..='/') {
                            end = chars.next()?;
                        }
                        if !matches!(end, '0'..='~') {
                            return None;
                        }
                        continue;
                    }
                    '0'..='~' => continue,
                    _ => return None,
                },
                '\u{009b}' => Control::Csi,
                '\u{009d}' => Control::Osc,
                '\u{0090}' | '\u{0098}' | '\u{009e}' | '\u{009f}' => Control::String,
                '\t' => {
                    visible.push(character);
                    continue;
                }
                c if c.is_control()
                    || matches!(
                        c,
                        '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                            | '\u{2066}'..='\u{2069}' | '\u{feff}'
                    ) =>
                {
                    continue;
                }
                c => {
                    visible.push(c);
                    continue;
                }
            };
            control.consume(&mut chars)?;
        }

        // Merge overlapping matches so a shorter credential cannot hide a longer one.
        // Resolve against the control-stripped line before applying any replacements.
        let mut next = 0;
        let mut ranges = Vec::new();
        for secret in self.credentials.iter() {
            let needle = secret.expose_secret();
            let mut offset = 0;
            while let Some(found) = visible[offset..].find(needle) {
                let start = offset + found;
                ranges.push((start, start + needle.len()));
                offset = start + visible[start..].chars().next()?.len_utf8();
            }
        }
        ranges.sort_unstable();
        let mut sanitized = String::new();
        for &(start, end) in &ranges {
            if start > next || next == 0 {
                sanitized.push_str(&visible[next..start]);
                sanitized.push_str(REDACTED);
            }
            next = next.max(end);
            if sanitized.len() > MAX_LINE_BYTES {
                return None;
            }
        }
        sanitized.push_str(&visible[next..]);
        let sanitized = self.home.redact(&sanitized).into_owned();
        if sanitized.len() > MAX_LINE_BYTES
            || self
                .credentials
                .iter()
                .any(|credential| sanitized.contains(credential.expose_secret()))
        {
            return None;
        }
        Some(sanitized)
    }
}

// ECMA-48 control sequences and terminal control strings.
enum Control {
    Csi,
    Osc,
    String,
}

impl Control {
    fn consume(self, chars: &mut std::str::Chars<'_>) -> Option<()> {
        match self {
            Self::Csi => {
                let mut character = chars.next()?;
                while matches!(character, '0'..='?') {
                    character = chars.next()?;
                }
                while matches!(character, ' '..='/') {
                    character = chars.next()?;
                }
                matches!(character, '@'..='~').then_some(())
            }
            Self::Osc | Self::String => {
                while let Some(character) = chars.next() {
                    match character {
                        '\u{009c}' => return Some(()),
                        '\x07' if matches!(self, Self::Osc) => return Some(()),
                        '\x1b' => return (chars.next()? == '\\').then_some(()),
                        _ => {}
                    }
                }
                None
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StreamKind {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConsoleLine {
    #[ts(type = "number")]
    pub sequence: u64,
    pub stream: StreamKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConsolePage {
    pub lines: Vec<ConsoleLine>,
    /// Use this cursor even on an empty page: it includes any gaps traversed by this read.
    #[ts(type = "number")]
    pub next_sequence: u64,
    #[ts(type = "number")]
    pub high_water: u64,
    /// This session has lost output at some point.
    pub truncated: bool,
    /// This page's requested range contains output which could not be returned.
    pub gap: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticAvailability {
    pub has_console: bool,
    pub has_report: bool,
    pub truncated: bool,
    pub latest_sequence: u64,
}

#[derive(Clone, Default)]
pub struct DiagnosticsStore(Arc<Mutex<Retention>>);

impl fmt::Debug for DiagnosticsStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DiagnosticsStore")
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Retention {
    sessions: HashMap<String, Session>,
    retained_bytes: usize,
    order: u64,
}

struct Session {
    id: String,
    high_water: u64,
    tail: VecDeque<StoredLine>,
    tail_bytes: usize,
    truncated: bool,
    report: Option<SanitizedReport>,
    report_collected: bool,
    terminal: Option<u64>,
    updates: Arc<UpdateState>,
}

struct StoredLine {
    sequence: u64,
    stream: StreamKind,
    text: Box<str>,
    received: u64,
}

impl StoredLine {
    fn text_bytes(&self) -> usize {
        // Count the line separator, including for otherwise empty lines.
        self.text.len() + 1
    }

    fn retained_bytes(&self) -> usize {
        self.text_bytes() + size_of::<Self>()
    }
}

#[derive(Debug, Default)]
struct UpdateState {
    sequence: AtomicU64,
    closed: AtomicBool,
    notify: Notify,
}

#[derive(Debug)]
pub struct ConsoleUpdates {
    state: Arc<UpdateState>,
    seen: u64,
}

impl ConsoleUpdates {
    pub fn latest(&self) -> u64 {
        self.state.sequence.load(Ordering::Acquire)
    }

    /// Coalesce intermediate invalidations. Returns `None` after the session is retired.
    pub async fn changed(&mut self) -> Option<u64> {
        loop {
            let notified = self.state.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.state.closed.load(Ordering::Acquire) {
                return None;
            }
            let latest = self.latest();
            if latest != self.seen {
                self.seen = latest;
                return Some(latest);
            }
            notified.await;
        }
    }
}

impl Session {
    fn lose_first_line(&mut self) -> usize {
        let Some(line) = self.tail.pop_front() else {
            return 0;
        };
        self.truncated = true;
        self.tail_bytes -= line.text_bytes();
        if self.tail.len() < self.tail.capacity() / 4 {
            self.tail.shrink_to(self.tail.len());
        }
        line.retained_bytes()
    }

    fn reclaim(&mut self) -> usize {
        self.truncated |= !self.tail.is_empty();
        let freed = self
            .tail
            .iter()
            .map(StoredLine::retained_bytes)
            .sum::<usize>()
            + self.report.take().map_or(0, |report| report.len());
        self.tail = VecDeque::new();
        self.tail_bytes = 0;
        freed
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.updates.closed.store(true, Ordering::Release);
        self.updates.notify.notify_waiters();
    }
}

impl Retention {
    fn get(&self, instance: &str, session: &str) -> Option<&Session> {
        self.sessions
            .get(instance)
            .filter(|entry| entry.id == session)
    }

    fn get_mut(&mut self, instance: &str, session: &str) -> Option<&mut Session> {
        self.sessions
            .get_mut(instance)
            .filter(|entry| entry.id == session)
    }

    fn enforce_aggregate_limit(&mut self) {
        while self.retained_bytes > MAX_AGGREGATE_BYTES {
            let terminal = self
                .sessions
                .values_mut()
                .filter(|entry| !entry.tail.is_empty() || entry.report.is_some())
                .filter_map(|entry| Some((entry.terminal?, entry)))
                .min_by_key(|(ended, _)| *ended);
            if let Some((_, entry)) = terminal {
                self.retained_bytes -= entry.reclaim();
                continue;
            }
            let active = self
                .sessions
                .values_mut()
                .filter_map(|entry| Some((entry.tail.front()?.received, entry)))
                .min_by_key(|(received, _)| *received);
            let Some((_, entry)) = active else { break };
            self.retained_bytes -= entry.lose_first_line();
            if entry.tail.is_empty() {
                entry.tail = VecDeque::new();
            }
        }
    }
}

impl DiagnosticsStore {
    pub fn begin(&self, instance: &str, session: &str) {
        let mut retained = self.0.lock().unwrap();
        if retained.get(instance, session).is_some() {
            return;
        }
        let replacement = Session {
            id: session.to_owned(),
            high_water: 0,
            tail: VecDeque::new(),
            tail_bytes: 0,
            truncated: false,
            report: None,
            report_collected: false,
            terminal: None,
            updates: Arc::default(),
        };
        if let Some(mut previous) = retained.sessions.insert(instance.to_owned(), replacement) {
            retained.retained_bytes -= previous.reclaim();
        }
    }

    pub fn subscribe(&self, instance: &str, session: &str) -> Option<ConsoleUpdates> {
        let retained = self.0.lock().unwrap();
        let entry = retained.get(instance, session)?;
        Some(ConsoleUpdates {
            state: Arc::clone(&entry.updates),
            seen: entry.high_water,
        })
    }

    pub fn stream(
        &self,
        instance: &str,
        session: &str,
        kind: StreamKind,
        sanitizer: Sanitizer,
    ) -> ConsoleStream {
        ConsoleStream {
            store: self.clone(),
            instance: instance.to_owned(),
            session: session.to_owned(),
            kind,
            sanitizer,
            pending: Vec::new(),
            oversized: false,
        }
    }

    fn capture(&self, instance: &str, session: &str, kind: StreamKind, text: Option<String>) {
        let mut retained = self.0.lock().unwrap();
        retained.order += 1;
        let received = retained.order;
        let Some(entry) = retained.get_mut(instance, session) else {
            return;
        };
        entry.high_water += 1;
        let high_water = entry.high_water;
        let updates = Arc::clone(&entry.updates);
        if let Some(text) = text {
            let line = StoredLine {
                sequence: high_water,
                stream: kind,
                text: text.into_boxed_str(),
                received,
            };
            entry.tail_bytes += line.text_bytes();
            let added = line.retained_bytes();
            entry.tail.push_back(line);
            let mut freed = 0;
            while entry.tail_bytes > MAX_TAIL_BYTES {
                freed += entry.lose_first_line();
            }
            retained.retained_bytes = retained.retained_bytes + added - freed;
            retained.enforce_aggregate_limit();
        } else {
            entry.truncated = true;
        }
        updates.sequence.store(high_water, Ordering::Release);
        updates.notify.notify_waiters();
    }

    pub fn console(
        &self,
        instance: &str,
        session: &str,
        after: Option<u64>,
    ) -> Option<ConsolePage> {
        self.console_through(instance, session, after, None)
    }

    /// Page the current tail, optionally stopping at a previously observed high water mark.
    pub fn console_through(
        &self,
        instance: &str,
        session: &str,
        after: Option<u64>,
        through: Option<u64>,
    ) -> Option<ConsolePage> {
        let retained = self.0.lock().unwrap();
        let entry = retained.get(instance, session)?;
        let high_water = through.unwrap_or(entry.high_water);
        let after = after.unwrap_or_default();
        if after > high_water || high_water > entry.high_water {
            return None;
        }
        let mut page = ConsolePage {
            lines: Vec::new(),
            next_sequence: after,
            high_water,
            truncated: entry.truncated,
            gap: false,
        };
        let mut bytes = 0;
        for line in &entry.tail {
            if line.sequence <= after {
                continue;
            }
            if line.sequence > high_water {
                break;
            }
            page.gap |= line.sequence > page.next_sequence + 1;
            if bytes + line.text_bytes() > MAX_PAGE_BYTES {
                page.next_sequence = line.sequence - 1;
                return Some(page);
            }
            page.lines.push(ConsoleLine {
                sequence: line.sequence,
                stream: line.stream,
                text: line.text.to_string(),
            });
            page.next_sequence = line.sequence;
            bytes += line.text_bytes();
        }
        page.gap |= page.next_sequence < high_water;
        page.next_sequence = high_water;
        Some(page)
    }

    pub fn mark_terminal(&self, instance: &str, session: &str) {
        let mut retained = self.0.lock().unwrap();
        retained.order += 1;
        let terminal_order = retained.order;
        if let Some(entry) = retained.get_mut(instance, session) {
            entry.terminal.get_or_insert(terminal_order);
        }
    }

    pub fn set_report(&self, instance: &str, session: &str, report: SanitizedReport) {
        let mut retained = self.0.lock().unwrap();
        let Some(entry) = retained.get_mut(instance, session) else {
            return;
        };
        if entry.report_collected {
            return;
        }
        entry.report_collected = true;
        let added = report.len();
        entry.report = Some(report);
        retained.retained_bytes += added;
        retained.enforce_aggregate_limit();
        // A report should normally belong to a terminal session. If every retained payload
        // is still marked active and there is no output left to reclaim, decline this report.
        if retained.retained_bytes > MAX_AGGREGATE_BYTES {
            let entry = retained.get_mut(instance, session).unwrap();
            retained.retained_bytes -= entry.report.take().map_or(0, |report| report.len());
        }
    }

    pub fn report(&self, instance: &str, session: &str, cursor: Option<u32>) -> Option<ReportPage> {
        let retained = self.0.lock().unwrap();
        retained
            .get(instance, session)?
            .report
            .as_ref()?
            .page(cursor)
    }

    pub fn availability(&self, instance: &str, session: &str) -> Option<DiagnosticAvailability> {
        let retained = self.0.lock().unwrap();
        let entry = retained.get(instance, session)?;
        Some(DiagnosticAvailability {
            has_console: !entry.tail.is_empty(),
            has_report: entry.report.is_some(),
            truncated: entry.truncated,
            latest_sequence: entry.high_water,
        })
    }
}

/// A bounded line decoder owned by exactly one pipe drain.
pub struct ConsoleStream {
    store: DiagnosticsStore,
    instance: String,
    session: String,
    kind: StreamKind,
    sanitizer: Sanitizer,
    pending: Vec<u8>,
    oversized: bool,
}

impl fmt::Debug for ConsoleStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConsoleStream")
            .finish_non_exhaustive()
    }
}

impl ConsoleStream {
    pub fn push(&mut self, bytes: &[u8]) {
        for segment in bytes.split_inclusive(|&byte| byte == b'\n') {
            if let Some(line) = segment.strip_suffix(b"\n") {
                append_line_bytes(&mut self.pending, &mut self.oversized, line);
                self.publish();
            } else {
                append_line_bytes(&mut self.pending, &mut self.oversized, segment);
            }
        }
    }

    /// Flush the final line after clean EOF. Dropping an interrupted drain discards its fragment.
    pub fn finish(mut self) {
        if !self.pending.is_empty() || self.oversized {
            self.publish();
        }
    }

    fn publish(&mut self) {
        let text = if self.oversized {
            None
        } else {
            self.sanitizer.line(&self.pending)
        };
        self.store
            .capture(&self.instance, &self.session, self.kind, text);
        self.pending.clear();
        self.oversized = false;
    }
}

impl Drop for ConsoleStream {
    fn drop(&mut self) {
        if !self.pending.is_empty() || self.oversized {
            self.store
                .capture(&self.instance, &self.session, self.kind, None);
        }
    }
}

fn append_line_bytes(pending: &mut Vec<u8>, oversized: &mut bool, bytes: &[u8]) {
    if pending.len() + bytes.len() > MAX_LINE_BYTES {
        *oversized = true;
    }
    if !*oversized {
        pending.extend_from_slice(bytes);
    }
}

pub(super) struct ReportText {
    pub text: Box<str>,
    pub truncated: bool,
}

pub(super) fn sanitize_report(bytes: &[u8], limit: usize, sanitizer: &Sanitizer) -> ReportText {
    let mut text = String::new();
    let input_truncated = bytes.len() > limit;
    let mut truncated = input_truncated;
    let bytes = &bytes[..bytes.len().min(limit)];
    for segment in bytes.split_inclusive(|&byte| byte == b'\n') {
        let newline = segment.ends_with(b"\n");
        if !newline && input_truncated {
            break;
        }
        let line = segment.strip_suffix(b"\n").unwrap_or(segment);
        if let Some(line) = (line.len() <= MAX_LINE_BYTES)
            .then(|| sanitizer.line(line))
            .flatten()
        {
            if text.len() + line.len() + usize::from(newline) > limit {
                truncated = true;
                break;
            }
            text.push_str(&line);
            if newline {
                text.push('\n');
            }
        } else {
            truncated = true;
        }
    }
    ReportText {
        text: text.into_boxed_str(),
        truncated,
    }
}
