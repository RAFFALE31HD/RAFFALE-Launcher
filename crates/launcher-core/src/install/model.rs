//! Serialized installation identities and expected artifact integrity.

use std::{io, str::FromStr};

use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest as _, Sha256, Sha512};
use url::Url;

use super::archive::RelativePath;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactRole {
    MinecraftMetadata,
    Game,
    Asset,
    JavaMetadata,
    Java,
    FabricMetadata,
    QuiltMetadata,
    ForgeMetadata,
    NeoForgeMetadata,
    MinecraftLibrary,
    FabricLibrary,
    QuiltLibrary,
    ForgeLibrary,
    NeoForgeLibrary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashAlgorithm {
    Sha1,
    Sha256,
    Sha512,
}

impl HashAlgorithm {
    fn spec(self) -> (&'static str, usize) {
        match self {
            Self::Sha1 => ("sha1", 40),
            Self::Sha256 => ("sha256", 64),
            Self::Sha512 => ("sha512", 128),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digest {
    algorithm: HashAlgorithm,
    expected: String,
}

impl Digest {
    pub fn new(algorithm: HashAlgorithm, expected: &str) -> io::Result<Self> {
        if expected.len() != algorithm.spec().1 || !expected.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid expected digest",
            ));
        }
        Ok(Self {
            algorithm,
            expected: expected.to_ascii_lowercase(),
        })
    }

    pub fn sha256(expected: &str) -> io::Result<Self> {
        Self::new(HashAlgorithm::Sha256, expected)
    }

    pub fn algorithm(&self) -> HashAlgorithm {
        self.algorithm
    }

    pub fn expected(&self) -> &str {
        &self.expected
    }
}

impl FromStr for Digest {
    type Err = io::Error;

    fn from_str(value: &str) -> io::Result<Self> {
        let (algorithm, expected) = value.split_once(':').ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "missing digest algorithm")
        })?;
        let algorithm = match algorithm {
            "sha1" => HashAlgorithm::Sha1,
            "sha256" => HashAlgorithm::Sha256,
            "sha512" => HashAlgorithm::Sha512,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unsupported digest",
                ));
            }
        };
        Self::new(algorithm, expected)
    }
}

impl TryFrom<String> for Digest {
    type Error = io::Error;

    fn try_from(value: String) -> io::Result<Self> {
        value.parse()
    }
}

impl From<Digest> for String {
    fn from(value: Digest) -> Self {
        format!("{}:{}", value.algorithm.spec().0, value.expected)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        result.push(char::from(DIGITS[usize::from(byte >> 4)]));
        result.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    result
}

pub(super) struct HashVerifier<'a> {
    expected: &'a [Digest],
    sha1: Option<Sha1>,
    sha256: Option<Sha256>,
    sha512: Option<Sha512>,
}

impl<'a> HashVerifier<'a> {
    pub(super) fn new(expected: &'a [Digest]) -> io::Result<Self> {
        if expected.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "missing expected digest",
            ));
        }
        let has = |algorithm| expected.iter().any(|digest| digest.algorithm == algorithm);
        Ok(Self {
            expected,
            sha1: has(HashAlgorithm::Sha1).then(Sha1::new),
            sha256: has(HashAlgorithm::Sha256).then(Sha256::new),
            sha512: has(HashAlgorithm::Sha512).then(Sha512::new),
        })
    }

    pub(super) fn update(&mut self, bytes: &[u8]) {
        if let Some(hasher) = &mut self.sha1 {
            hasher.update(bytes);
        }
        if let Some(hasher) = &mut self.sha256 {
            hasher.update(bytes);
        }
        if let Some(hasher) = &mut self.sha512 {
            hasher.update(bytes);
        }
    }

    pub(super) fn matches(self) -> bool {
        let sha1 = self.sha1.map(|hasher| hex(&hasher.finalize()));
        let sha256 = self.sha256.map(|hasher| hex(&hasher.finalize()));
        let sha512 = self.sha512.map(|hasher| hex(&hasher.finalize()));
        self.expected.iter().all(|item| {
            let actual = match item.algorithm {
                HashAlgorithm::Sha1 => &sha1,
                HashAlgorithm::Sha256 => &sha256,
                HashAlgorithm::Sha512 => &sha512,
            };
            actual.as_deref() == Some(item.expected.as_str())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Artifact {
    pub role: ArtifactRole,
    #[serde(with = "url_string")]
    pub source: Url,
    pub destination: RelativePath,
    pub hashes: Vec<Digest>,
    pub size: Option<u64>,
}

mod url_string {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};
    use url::Url;

    pub(super) fn serialize<S: Serializer>(url: &Url, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(url.as_str())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Url, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Readiness {
    Incomplete,
    Ready,
    NeedsRepair,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct InstallationRecord {
    pub schema_version: u32,
    pub instance: RelativePath,
    pub inventory: Vec<Artifact>,
    pub readiness: Readiness,
}
