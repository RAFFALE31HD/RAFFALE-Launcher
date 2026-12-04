//! Bounded downloads for publication verification and retained staging.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use launcher_core::catalog::Digests;
use md5::Md5;
use reqwest::{Client, Response, StatusCode, header};
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest as _, Sha256, Sha512};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    sync::Semaphore,
};
use url::Url;

use crate::{
    endpoints::{Endpoints, Service},
    error::{Error, Result},
    workspace::Workspace,
};

// Match the feature 004 downloader's default transfer, redirect and retry budgets.
const MAX_TRANSFERS: usize = 4;
const MAX_REDIRECTS: usize = 3;
const MAX_ATTEMPTS: u32 = 3;
const TRANSFER_STATE: &str = "control/transfers";

#[derive(Clone, Debug)]
pub struct Transfer {
    client: Client,
    endpoints: Endpoints,
    slots: Arc<Semaphore>,
}

impl Transfer {
    pub fn new() -> Result<Self> {
        Self::with_endpoints(Endpoints::default())
    }

    /// Use loopback for an explicitly authorized debug fixture.
    #[cfg(debug_assertions)]
    pub fn for_fixture(origin: Url) -> Result<Self> {
        Self::with_endpoints(Endpoints::fixture(origin)?)
    }

    fn with_endpoints(endpoints: Endpoints) -> Result<Self> {
        let client = Client::builder()
            .user_agent(concat!("RAFFALE-pack-cli/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| error("Could not initialize the HTTP client."))?;
        Ok(Self {
            client,
            endpoints,
            slots: Arc::new(Semaphore::new(MAX_TRANSFERS)),
        })
    }

    pub async fn payload(&self, source: &Url, limit: u64) -> Result<(u64, Digests)> {
        let (size, digests, _) = self.payload_with_md5(source, limit, false).await?;
        Ok((size, digests))
    }

    /// Stream the payload once, optionally computing legacy provider evidence
    /// alongside the publication digests.
    pub(crate) async fn payload_with_md5(
        &self,
        source: &Url,
        limit: u64,
        compute_md5: bool,
    ) -> Result<(u64, Digests, Option<String>)> {
        self.retry(|| async {
            let (response, _) = self.request(Service::Payload, source, None, None).await?;
            let mut body = Body::new(response, limit)?;
            let mut hashes = Hashes::default();
            let mut legacy_md5 = compute_md5.then(Md5::new);
            while let Some(chunk) = body.next().await? {
                hashes.update(chunk.as_ref());
                if let Some(hasher) = &mut legacy_md5 {
                    hasher.update(chunk.as_ref());
                }
            }
            let legacy_md5 = legacy_md5.map(|hasher| hex(&hasher.finalize()));
            Ok((body.received, hashes.finish(), legacy_md5))
        })
        .await
    }

    pub async fn object(&self, source: &Url, limit: usize) -> Result<Vec<u8>> {
        self.document(Service::Publication, source, limit, None)
            .await
    }

    pub async fn modrinth_metadata(&self, source: &Url, limit: usize) -> Result<Vec<u8>> {
        self.document(Service::Modrinth, source, limit, None).await
    }

    pub async fn curseforge_metadata(
        &self,
        source: &Url,
        limit: usize,
        key: &SecretString,
    ) -> Result<Vec<u8>> {
        let mut key = header::HeaderValue::from_str(key.expose_secret())
            .ok()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| error("Provide a valid CurseForge API key."))?;
        key.set_sensitive(true);
        self.document(Service::CurseForge, source, limit, Some(&key))
            .await
    }

    async fn document(
        &self,
        service: Service,
        source: &Url,
        limit: usize,
        key: Option<&header::HeaderValue>,
    ) -> Result<Vec<u8>> {
        self.retry(|| async {
            let (response, _) = self.request(service, source, None, key).await?;
            let mut body = Body::new(response, limit as u64)?;
            let mut bytes = Vec::new();
            while let Some(chunk) = body.next().await? {
                bytes.extend_from_slice(chunk.as_ref());
            }
            Ok(bytes)
        })
        .await
    }

    pub async fn retain(
        &self,
        source: &Url,
        workspace: &Workspace,
        relative: &str,
        size: u64,
        expected: &Digests,
    ) -> Result<()> {
        self.endpoints.request_url(Service::Payload, source)?;
        validate_digests(expected)?;
        let key = relative.to_ascii_lowercase();
        if key == TRANSFER_STATE
            || key
                .strip_prefix(TRANSFER_STATE)
                .is_some_and(|suffix| suffix.starts_with('/'))
        {
            return Err(error(
                "Choose a destination outside the transfer control directory.",
            ));
        }
        workspace.path(relative)?;
        let journal = Journal::new(workspace, &key, source, size, expected)?;
        let _lock = journal.lock()?;
        let destination = workspace.prepare_path(relative)?;
        self.retry(|| async {
            self.retain_attempt(source, workspace, &destination, &journal, size, expected)
                .await
        })
        .await
    }

    async fn retain_attempt(
        &self,
        source: &Url,
        workspace: &Workspace,
        destination: &Path,
        journal: &Journal,
        size: u64,
        expected: &Digests,
    ) -> AttemptResult<()> {
        let resume = journal.resume(size)?;
        let (mut response, mut logical) = self
            .request(Service::Payload, source, resume.as_ref(), None)
            .await?;
        let offset = if response.status() == StatusCode::OK {
            0
        } else if let Some(saved) = resume.as_ref().filter(|saved| {
            response.status() == StatusCode::PARTIAL_CONTENT
                && valid_partial(&response, &logical, size, saved)
        }) {
            saved.offset
        } else {
            journal.clear()?;
            (response, logical) = self.request(Service::Payload, source, None, None).await?;
            0
        };

        let receipt = strong_etag(response.headers()).map(|etag| Validator {
            identity: journal.identity.clone(),
            endpoint: url_digest(&logical),
            etag: etag.into(),
        });
        let mut body = Body::new(response, size - offset)?;
        let mut output = if offset == 0 {
            journal.clear()?;
            let file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&journal.part)
                .await
                .map_err(|_| disk_error())?;
            if let Some(receipt) = receipt {
                let receipt = serde_json::to_vec(&receipt).map_err(|_| disk_error())?;
                workspace.write(&journal.record, &receipt)?;
            }
            file
        } else {
            tokio::fs::OpenOptions::new()
                .append(true)
                .open(&journal.part)
                .await
                .map_err(|_| disk_error())?
        };
        if let Err(failure) = copy_body(&mut body, &mut output).await {
            output.flush().await.map_err(|_| disk_error())?;
            drop(output);
            if failure.delay.is_none() {
                journal.clear()?;
            }
            return Err(failure);
        }
        output.sync_all().await.map_err(|_| disk_error())?;
        drop(output);

        if offset + body.received != size || !verify_file(&journal.part, size, expected).await? {
            journal.clear()?;
            return Err(
                error("The staged payload does not match the expected size and digests.").into(),
            );
        }
        tokio::fs::rename(&journal.part, destination)
            .await
            .map_err(|_| disk_error())?;
        remove(&journal.validator)?;
        Ok(())
    }

    async fn retry<T, F>(&self, mut operation: impl FnMut() -> F) -> Result<T>
    where
        F: Future<Output = AttemptResult<T>>,
    {
        let _slot = self
            .slots
            .acquire()
            .await
            .map_err(|_| error("Transfer unavailable."))?;
        let mut attempt = 1;
        loop {
            match operation().await {
                Ok(value) => return Ok(value),
                Err(AttemptError {
                    delay: Some(minimum),
                    ..
                }) if attempt < MAX_ATTEMPTS => {
                    // Feature 004 uses a 250 ms base and caps Retry-After at 60 seconds.
                    let backoff = Duration::from_millis(250 * (1 << (attempt - 1)));
                    tokio::time::sleep(backoff.max(minimum)).await;
                    attempt += 1;
                }
                Err(failure) => return Err(failure.error),
            }
        }
    }

    async fn request(
        &self,
        service: Service,
        source: &Url,
        resume: Option<&Resume>,
        key: Option<&header::HeaderValue>,
    ) -> AttemptResult<(Response, Url)> {
        let mut logical = source.clone();
        for redirects in 0..=MAX_REDIRECTS {
            let url = self.endpoints.request_url(service, &logical)?;
            let mut request = self
                .client
                .get(url)
                .header(header::ACCEPT_ENCODING, "identity");
            if let Some(key) = key.filter(|_| matches!(service, Service::CurseForge)) {
                request = request.header("x-api-key", key);
            }
            let range = resume.filter(|resume| resume.validator.endpoint == url_digest(&logical));
            if let Some(resume) = range {
                request = request
                    .header(header::RANGE, format!("bytes={}-", resume.offset))
                    .header(header::IF_RANGE, resume.validator.etag.as_str());
            }

            let response = request
                .send()
                .await
                .map_err(|failure| request_error(&failure))?;
            let status = response.status();
            if status == StatusCode::OK
                || range.is_some()
                    && matches!(
                        status,
                        StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE
                    )
            {
                return Ok((response, logical));
            }
            if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                if !matches!(service, Service::Payload) || redirects == MAX_REDIRECTS {
                    return Err(error("The response redirect is disallowed.").into());
                }
                logical = one_header(response.headers(), &header::LOCATION)
                    .and_then(|location| logical.join(location).ok())
                    .ok_or_else(|| error("The response redirect is invalid."))?;
            } else if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                let delay = one_header(response.headers(), &header::RETRY_AFTER)
                    .and_then(|value| value.parse::<u64>().ok())
                    .map_or(Duration::ZERO, |seconds| {
                        Duration::from_secs(seconds.min(60))
                    });
                return Err(AttemptError::transient(delay));
            } else if status == StatusCode::NOT_FOUND {
                return Err(error("The remote object was not found.").into());
            } else {
                return Err(error("The remote service rejected the request.").into());
            }
        }
        Err(error("The response redirect is disallowed.").into())
    }
}

type AttemptResult<T> = std::result::Result<T, AttemptError>;

struct AttemptError {
    error: Error,
    delay: Option<Duration>,
}

impl AttemptError {
    fn transient(delay: Duration) -> Self {
        Self {
            error: error(
                "The remote transfer was interrupted or temporarily unavailable. Retry the request.",
            ),
            delay: Some(delay),
        }
    }
}

impl From<Error> for AttemptError {
    fn from(error: Error) -> Self {
        Self { error, delay: None }
    }
}

fn request_error(failure: &reqwest::Error) -> AttemptError {
    if failure.is_timeout() || failure.is_connect() || failure.is_request() {
        AttemptError::transient(Duration::ZERO)
    } else {
        error("Could not send the HTTP request.").into()
    }
}

struct Body {
    response: Response,
    limit: u64,
    received: u64,
}

impl Body {
    fn new(response: Response, limit: u64) -> Result<Self> {
        if response
            .headers()
            .get_all(header::CONTENT_ENCODING)
            .iter()
            .any(|value| value != "identity")
        {
            return Err(error("The response used an unsupported content encoding."));
        }
        if response
            .content_length()
            .is_some_and(|length| length > limit)
        {
            return Err(error("The response exceeds the byte limit."));
        }
        Ok(Self {
            response,
            limit,
            received: 0,
        })
    }

    async fn next(&mut self) -> AttemptResult<Option<impl AsRef<[u8]> + use<>>> {
        let chunk = self
            .response
            .chunk()
            .await
            .map_err(|_| AttemptError::transient(Duration::ZERO))?;
        if let Some(bytes) = &chunk {
            self.received = self
                .received
                .checked_add(bytes.len() as u64)
                .filter(|size| *size <= self.limit)
                .ok_or_else(|| error("The response exceeds the byte limit."))?;
        }
        Ok(chunk)
    }
}

async fn copy_body(body: &mut Body, file: &mut tokio::fs::File) -> AttemptResult<()> {
    while let Some(chunk) = body.next().await? {
        file.write_all(chunk.as_ref())
            .await
            .map_err(|_| disk_error())?;
    }
    Ok(())
}

#[derive(Default)]
struct Hashes {
    sha1: Sha1,
    sha256: Sha256,
    sha512: Sha512,
}

impl Hashes {
    fn update(&mut self, bytes: &[u8]) {
        self.sha1.update(bytes);
        self.sha256.update(bytes);
        self.sha512.update(bytes);
    }

    fn finish(self) -> Digests {
        Digests {
            sha1: Some(hex(&self.sha1.finalize())),
            sha256: Some(hex(&self.sha256.finalize())),
            sha512: Some(hex(&self.sha512.finalize())),
        }
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    bytes.iter().fold(
        String::with_capacity(bytes.len() * 2),
        |mut result, byte| {
            write!(result, "{byte:02x}").expect("writing to a String cannot fail");
            result
        },
    )
}

fn digest_pairs(hashes: &Digests) -> [(Option<&str>, usize); 3] {
    [
        (hashes.sha1.as_deref(), 40),
        (hashes.sha256.as_deref(), 64),
        (hashes.sha512.as_deref(), 128),
    ]
}

fn validate_digests(hashes: &Digests) -> Result<()> {
    let pairs = digest_pairs(hashes);
    if pairs.iter().all(|(value, _)| value.is_none())
        || pairs.iter().any(|(value, len)| {
            value
                .is_some_and(|hex| hex.len() != *len || !hex.bytes().all(|c| c.is_ascii_hexdigit()))
        })
    {
        return Err(error("Provide at least one valid expected digest."));
    }
    Ok(())
}

async fn verify_file(path: &Path, size: u64, expected: &Digests) -> Result<bool> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|_| disk_error())?;
    if file.metadata().await.map_err(|_| disk_error())?.len() != size {
        return Ok(false);
    }
    let mut hashes = Hashes::default();
    let mut buffer = vec![0; 32 * 1024];
    let mut received = 0u64;
    loop {
        let count = file.read(&mut buffer).await.map_err(|_| disk_error())?;
        if count == 0 {
            break;
        }
        received += count as u64;
        if received > size {
            return Ok(false);
        }
        hashes.update(&buffer[..count]);
    }
    Ok(received == size
        && digest_pairs(expected)
            .into_iter()
            .zip(digest_pairs(&hashes.finish()))
            .all(|((expected, _), (actual, _))| {
                expected
                    .is_none_or(|value| actual.is_some_and(|hash| value.eq_ignore_ascii_case(hash)))
            }))
}

struct Journal {
    identity: String,
    part: PathBuf,
    record: String,
    validator: PathBuf,
    lock: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Validator {
    identity: String,
    endpoint: String,
    etag: String,
}

struct Resume {
    offset: u64,
    validator: Validator,
}

impl Journal {
    fn new(
        workspace: &Workspace,
        relative: &str,
        source: &Url,
        size: u64,
        hashes: &Digests,
    ) -> Result<Self> {
        let key = hex(&Sha256::digest(relative.as_bytes()));
        let prefix = format!("{TRANSFER_STATE}/{key}");
        let identity = hex(&Sha256::digest(
            format!("{}\n{size}\n{:?}", source.as_str(), digest_pairs(hashes)).as_bytes(),
        ));
        let record = format!("{prefix}.json");
        Ok(Self {
            identity,
            part: workspace.path(&format!("{prefix}.part"))?,
            validator: workspace.path(&record)?,
            record,
            lock: workspace.prepare_path(&format!("{prefix}.lock"))?,
        })
    }

    fn lock(&self) -> Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.lock)
            .map_err(|_| disk_error())?;
        file.try_lock()
            .map_err(|_| error("Could not lock the staged destination. Retry the transfer."))?;
        Ok(file)
    }

    fn resume(&self, size: u64) -> Result<Option<Resume>> {
        let offset = match std::fs::metadata(&self.part) {
            Ok(metadata) if metadata.is_file() && metadata.len() > 0 && metadata.len() < size => {
                metadata.len()
            }
            Ok(_) => return Ok(None),
            Err(failure) if failure.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(disk_error()),
        };
        let file = match File::open(&self.validator) {
            Ok(file) => file,
            Err(failure) if failure.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(disk_error()),
        };
        // The record holds two SHA-256 hex strings and a bounded ETag.
        let mut bytes = Vec::new();
        file.take(1024)
            .read_to_end(&mut bytes)
            .map_err(|_| disk_error())?;
        if bytes.len() == 1024 {
            return Ok(None);
        }
        Ok(serde_json::from_slice::<Validator>(&bytes)
            .ok()
            .filter(|receipt| receipt.identity == self.identity && is_strong_etag(&receipt.etag))
            .map(|validator| Resume { offset, validator }))
    }

    fn clear(&self) -> Result<()> {
        remove(&self.validator)?;
        remove(&self.part)
    }
}

fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(failure) if failure.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(disk_error()),
    }
}

fn valid_partial(response: &Response, logical: &Url, size: u64, resume: &Resume) -> bool {
    // Require a matching strong validator and an exact range through the final byte (RFC 9110).
    let offset = resume.offset;
    let expected_range = format!("bytes {offset}-{}/{size}", size - 1);
    resume.validator.endpoint == url_digest(logical)
        && strong_etag(response.headers()) == Some(resume.validator.etag.as_str())
        && one_header(response.headers(), &header::CONTENT_RANGE) == Some(expected_range.as_str())
        && response
            .content_length()
            .is_none_or(|length| length == size - offset)
}

fn url_digest(url: &Url) -> String {
    hex(&Sha256::digest(url.as_str().as_bytes()))
}

fn strong_etag(headers: &header::HeaderMap) -> Option<&str> {
    one_header(headers, &header::ETAG).filter(|value| is_strong_etag(value))
}

fn is_strong_etag(value: &str) -> bool {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .is_some_and(|tag| {
            tag.len() <= 256
                && tag
                    .bytes()
                    .all(|byte| byte == b'!' || (b'#'..=b'~').contains(&byte))
        })
}

fn one_header<'a>(headers: &'a header::HeaderMap, name: &header::HeaderName) -> Option<&'a str> {
    let all = headers.get_all(name);
    let mut values = all.iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn error(detail: &'static str) -> Error {
    Error::new("Transfer", detail)
}

fn disk_error() -> Error {
    error("Could not read or write the staged transfer. Check workspace access and free space.")
}
