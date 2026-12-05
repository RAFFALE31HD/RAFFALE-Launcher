//! A partial transfer is reusable only for the same artifact and a strong validator.

use std::{fs, io, path::PathBuf, str::FromStr};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use url::Url;

use super::{
    archive::RelativePath,
    model::{Artifact, hex},
    storage::Storage,
};

#[derive(Debug, PartialEq, Eq)]
pub struct ContentRange {
    start: u64,
    end: u64,
    total: u64,
}

impl FromStr for ContentRange {
    type Err = io::Error;

    fn from_str(value: &str) -> io::Result<Self> {
        fn number(value: &str) -> io::Result<u64> {
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(invalid());
            }
            value.parse().map_err(|_| invalid())
        }
        let (range, total) = value
            .strip_prefix("bytes ")
            .and_then(|value| value.split_once('/'))
            .ok_or_else(invalid)?;
        let (start, end) = range.split_once('-').ok_or_else(invalid)?;
        let (start, end, total) = (number(start)?, number(end)?, number(total)?);
        if start > end || end >= total {
            return Err(invalid());
        }
        Ok(Self { start, end, total })
    }
}

impl ContentRange {
    pub fn completes(&self, offset: u64, total: Option<u64>) -> bool {
        self.start == offset
            && self.end + 1 == self.total
            && total.is_none_or(|known| known == self.total)
    }
}

pub fn strong_etag(tag: &str) -> Option<&str> {
    let opaque = tag.strip_prefix('"')?.strip_suffix('"')?;
    (opaque.len() <= 256
        && opaque
            .bytes()
            .all(|byte| byte == b'!' || (b'#'..=b'~').contains(&byte)))
    .then_some(tag)
}

#[derive(Debug)]
pub(super) struct Journal {
    pub part: PathBuf,
    record: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Validator {
    etag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_hash: Option<String>,
}

pub(super) struct Resume {
    pub offset: u64,
    pub etag: String,
    source_hash: Option<String>,
}

impl Resume {
    pub fn matches(&self, source: &Url) -> bool {
        self.source_hash
            .as_ref()
            .is_none_or(|expected| expected == &source_hash(source))
    }
}

fn source_hash(source: &Url) -> String {
    hex(&Sha256::digest(source.as_str()))
}

impl Journal {
    pub(super) fn new(storage: &Storage, artifact: &Artifact) -> io::Result<Self> {
        let identity = hex(&Sha256::digest(serde_json::to_vec(artifact)?));
        let parent = artifact
            .destination
            .as_str()
            .rsplit_once('/')
            .map(|(parent, _)| parent);
        let part_name = format!(".raffale-{identity}.part");
        let part = RelativePath::new(&parent.map_or_else(
            || part_name.clone(),
            |parent| format!("{parent}/{part_name}"),
        ))?;
        let record = RelativePath::new(&format!("install-work/transfers/{identity}.json"))?;
        Ok(Self {
            part: storage.prepare(&part)?,
            record: storage.prepare(&record)?,
        })
    }

    pub(super) fn payload(
        storage: &Storage,
        source: &Url,
        size: u64,
        hashes: &[super::model::Digest],
    ) -> io::Result<Self> {
        let id = Self::payload_id(source, size, hashes)?;
        let part = RelativePath::new(&format!("cache/transfers/{id}.part"))?;
        let record = RelativePath::new(&format!("cache/transfers/{id}.json"))?;
        Ok(Self {
            part: storage.prepare(&part)?,
            record: storage.prepare(&record)?,
        })
    }

    pub(crate) fn payload_id(
        source: &Url,
        size: u64,
        hashes: &[super::model::Digest],
    ) -> io::Result<String> {
        let mut hashes: Vec<_> = hashes.iter().cloned().map(String::from).collect();
        hashes.sort_unstable();
        hashes.dedup();
        Ok(hex(&Sha256::digest(serde_json::to_vec(&(
            source.as_str(),
            size,
            hashes,
        ))?)))
    }

    pub(super) fn resume(&self, limit: u64, bind_source: bool) -> io::Result<Option<Resume>> {
        use io::Read as _;

        const VALIDATOR_LIMIT: u64 = 1024;
        let meta = match fs::metadata(&self.part) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if meta.len() == 0 || meta.len() >= limit {
            return Ok(None);
        }
        let record = match fs::File::open(&self.record) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut contents = Vec::new();
        record
            .take(VALIDATOR_LIMIT + 1)
            .read_to_end(&mut contents)?;
        if contents.len() as u64 > VALIDATOR_LIMIT {
            return Ok(None);
        }
        let Ok(validator) = serde_json::from_slice::<Validator>(&contents) else {
            return Ok(None);
        };
        if strong_etag(&validator.etag).is_none()
            || (bind_source && validator.source_hash.is_none())
        {
            return Ok(None);
        }
        Ok(Some(Resume {
            offset: meta.len(),
            etag: validator.etag,
            source_hash: validator.source_hash,
        }))
    }

    pub(super) fn bind(&self, etag: Option<&str>, source: Option<&Url>) -> io::Result<()> {
        if let Some(tag) = etag.and_then(strong_etag) {
            crate::fsutil::write_atomic(
                &self.record,
                &serde_json::to_vec(&Validator {
                    etag: tag.into(),
                    source_hash: source.map(source_hash),
                })?,
            )
        } else {
            remove(&self.record)
        }
    }

    pub(super) fn clear(&self) -> io::Result<()> {
        self.clear_validator()?;
        remove(&self.part)
    }

    pub(super) fn clear_validator(&self) -> io::Result<()> {
        remove(&self.record)
    }
}

fn remove(path: &std::path::Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP content range")
}
