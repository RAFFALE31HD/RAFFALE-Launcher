use std::collections::BTreeSet;

use super::publication::windows_device;

const PROTECTED: [&str; 5] = [
    "mods/custom",
    "saves",
    "screenshots",
    "options.txt",
    "instance.json",
];

/// Check a single destination against the portable path and reserved path rules.
pub fn valid_destination(path: &str) -> bool {
    canonical_destination(path).is_some()
}

pub(super) fn canonical_destination(path: &str) -> Option<String> {
    if path.is_empty() || path.len() > 200 {
        return None;
    }
    let canonical = path.to_ascii_lowercase();
    for part in canonical.split('/') {
        if part.is_empty()
            || part.starts_with(' ')
            || part.ends_with([' ', '.'])
            || windows_device(part)
            || part.bytes().any(|byte| {
                !(b' '..=b'~').contains(&byte)
                    || matches!(byte, b'\\' | b':' | b'<' | b'>' | b'"' | b'|' | b'?' | b'*')
            })
        {
            return None;
        }
    }
    if PROTECTED.iter().any(|protected| {
        canonical == *protected || beneath(&canonical, protected) || beneath(protected, &canonical)
    }) {
        return None;
    }
    Some(canonical)
}

fn beneath(path: &str, parent: &str) -> bool {
    path.strip_prefix(parent)
        .is_some_and(|suffix| suffix.starts_with('/'))
}

pub(super) fn insert_destination(paths: &mut BTreeSet<String>, path: String) -> bool {
    if paths.contains(&path)
        || path
            .match_indices('/')
            .any(|(end, _)| paths.contains(&path[..end]))
        || paths
            .range(format!("{path}/")..)
            .next()
            .is_some_and(|child| beneath(child, &path))
    {
        return false;
    }
    paths.insert(path)
}
