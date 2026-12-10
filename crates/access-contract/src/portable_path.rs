use std::collections::BTreeSet;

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

pub fn canonical_destination(path: &str) -> Option<String> {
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

pub fn insert_destination(paths: &mut BTreeSet<String>, path: String) -> bool {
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

/// Check for Windows device names in a lowercased path component.
pub fn windows_device(component: &str) -> bool {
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
