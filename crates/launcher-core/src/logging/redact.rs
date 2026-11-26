//! Home-directory redaction for log lines (FR-018a).

use std::borrow::Cow;
use std::path::Path;

/// Replaces every occurrence of the user's home directory with `~`.
#[derive(Debug, Clone)]
pub struct Redactor {
    /// Home path, normalized with the same rules applied to the scanned text.
    needle: Option<String>,
    case_insensitive: bool,
    any_separator: bool,
}

const PLACEHOLDER: &str = "~";

impl Redactor {
    /// Redactor using the platform rules: case-insensitive with both separators on Windows,
    /// exact match elsewhere.
    pub fn for_platform(home: Option<&Path>) -> Self {
        let windows = cfg!(windows);
        Self::with_rules(home.and_then(Path::to_str), windows, windows)
    }

    /// Redactor with explicit matching rules (used by tests on every platform).
    pub fn with_rules(home: Option<&str>, case_insensitive: bool, any_separator: bool) -> Self {
        let mut redactor = Self {
            needle: None,
            case_insensitive,
            any_separator,
        };
        redactor.needle = home
            .map(|h| redactor.normalize(h.trim_end_matches(['/', '\\'])))
            .filter(|h| !h.is_empty());
        redactor
    }

    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let Some(needle) = self.needle.as_deref() else {
            return Cow::Borrowed(text);
        };
        // ASCII-only normalization keeps byte offsets identical between `hay` and `text`.
        let hay = self.normalize(text);
        let mut out: Option<String> = None;
        let mut copied_up_to = 0;
        let mut search_from = 0;
        while let Some(found) = hay[search_from..].find(needle) {
            let start = search_from + found;
            let end = start + needle.len();
            search_from = end;
            if !is_boundary(text[end..].chars().next()) {
                continue;
            }
            let buf = out.get_or_insert_with(|| String::with_capacity(text.len()));
            buf.push_str(&text[copied_up_to..start]);
            buf.push_str(PLACEHOLDER);
            copied_up_to = end;
        }
        match out {
            None => Cow::Borrowed(text),
            Some(mut buf) => {
                buf.push_str(&text[copied_up_to..]);
                Cow::Owned(buf)
            }
        }
    }

    fn normalize(&self, s: &str) -> String {
        s.chars()
            .map(|c| {
                let c = if self.any_separator && c == '\\' {
                    '/'
                } else {
                    c
                };
                if self.case_insensitive {
                    c.to_ascii_lowercase()
                } else {
                    c
                }
            })
            .collect()
    }
}

/// A match is the whole home path only if it is not followed by more of a path segment name
/// (avoids turning `/home/jeanne` into `~ne`).
fn is_boundary(next: Option<char>) -> bool {
    next.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unix() -> Redactor {
        Redactor::with_rules(Some("/home/jean"), false, false)
    }

    fn windows() -> Redactor {
        Redactor::with_rules(Some(r"C:\Users\Jean"), true, true)
    }

    #[test]
    fn replaces_home_and_keeps_relative_part() {
        assert_eq!(
            unix().redact("opened /home/jean/.local/share/fr.raffale.launcher/logs"),
            "opened ~/.local/share/fr.raffale.launcher/logs"
        );
    }

    #[test]
    fn replaces_every_occurrence() {
        assert_eq!(
            unix().redact("from=/home/jean/a to=/home/jean/b"),
            "from=~/a to=~/b"
        );
    }

    #[test]
    fn exact_home_is_replaced() {
        assert_eq!(unix().redact("home is /home/jean"), "home is ~");
    }

    #[test]
    fn longer_sibling_directory_is_not_partially_redacted() {
        assert_eq!(unix().redact("/home/jeanne/x"), "/home/jeanne/x");
    }

    #[test]
    fn unix_is_case_sensitive() {
        assert_eq!(unix().redact("/HOME/JEAN/x"), "/HOME/JEAN/x");
    }

    #[test]
    fn windows_is_case_insensitive_with_both_separators() {
        assert_eq!(
            windows().redact(r"a=c:\users\jean\AppData b=C:/Users/JEAN/x"),
            r"a=~\AppData b=~/x"
        );
    }

    #[test]
    fn text_without_home_is_borrowed_untouched() {
        let text = "nothing to see";
        assert!(matches!(unix().redact(text), Cow::Borrowed(t) if t == text));
    }

    #[test]
    fn no_home_means_no_redaction() {
        let r = Redactor::with_rules(None, false, false);
        assert_eq!(r.redact("/home/jean/x"), "/home/jean/x");
    }

    #[test]
    fn non_ascii_text_is_preserved() {
        assert_eq!(
            unix().redact("déplacé vers /home/jean/Jeux — ok"),
            "déplacé vers ~/Jeux — ok"
        );
    }
}
