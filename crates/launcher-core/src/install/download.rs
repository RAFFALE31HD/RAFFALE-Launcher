//! Bounded HTTP transfers with streamed integrity verification.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use reqwest::{Client, Response, StatusCode, header};
use sha2::{Digest as _, Sha256, Sha512};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    sync::Semaphore,
};
use tokio_util::sync::CancellationToken;
use url::Url;

use super::{
    archive::check_cancel,
    endpoints::Endpoints,
    model::{Artifact, ArtifactRole, Digest, HashAlgorithm, HashVerifier, hex},
    storage::Storage,
    transfer_journal::{ContentRange, Journal, Resume, strong_etag},
};

const MAX_TRANSFERS: usize = 4;
const MAX_REDIRECTS: usize = 3;
const MAX_ATTEMPTS: u32 = 3;
const MAX_ARTIFACT: u64 = 1024 * 1024 * 1024;
const MAX_METADATA: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acquisition {
    Reused,
    Downloaded,
}

#[derive(Debug, Clone)]
pub struct Downloader {
    client: Client,
    endpoints: Endpoints,
    transfers: Arc<Semaphore>,
}

impl Downloader {
    pub fn new(endpoints: Endpoints) -> io::Result<Self> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(io::Error::other)?;
        Ok(Self {
            client,
            endpoints,
            transfers: Arc::new(Semaphore::new(MAX_TRANSFERS)),
        })
    }

    /// Fetch a provider discovery document without writing it to disk.
    pub async fn metadata(
        &self,
        role: ArtifactRole,
        source: &Url,
        cancellation: &CancellationToken,
    ) -> io::Result<Vec<u8>> {
        let _permit = self.permit(cancellation).await?;
        let (mut response, _) = self.request(Some(role), source, None, cancellation).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = read_chunk(&mut response, cancellation).await? {
            let chunk = chunk.as_ref();
            if chunk.len() > MAX_METADATA.saturating_sub(bytes.len()) {
                return Err(invalid("metadata size limit exceeded"));
            }
            bytes.extend_from_slice(chunk);
        }
        Ok(bytes)
    }

    pub async fn ensure(
        &self,
        storage: &Storage,
        artifact: &Artifact,
        cancellation: &CancellationToken,
    ) -> io::Result<Acquisition> {
        self.ensure_observed(storage, artifact, cancellation, |_| {})
            .await
    }

    pub(crate) async fn ensure_observed(
        &self,
        storage: &Storage,
        artifact: &Artifact,
        cancellation: &CancellationToken,
        observer: impl FnMut(u64),
    ) -> io::Result<Acquisition> {
        self.endpoints
            .request_url(Some(artifact.role), &artifact.source)?;
        if artifact.size.is_some_and(|size| size > MAX_ARTIFACT) {
            return Err(invalid("artifact size limit exceeded"));
        }
        HashVerifier::new(&artifact.hashes)?;
        let lock = storage.destination_lock(&artifact.destination);
        let _guard = tokio::select! {
            () = cancellation.cancelled() => return Err(interrupted()),
            guard = lock.lock() => guard,
        };
        let destination = storage.prepare(&artifact.destination)?;
        let (receipt, hashes) = storage.shared_claim(artifact)?;
        let artifact = Artifact {
            hashes,
            ..artifact.clone()
        };
        if Self::verify(&destination, &artifact, cancellation).await? {
            Storage::save_claim(&receipt, &artifact.hashes)?;
            return Ok(Acquisition::Reused);
        }
        let journal = Journal::new(storage, &artifact)?;
        let transfer = Transfer {
            role: Some(artifact.role),
            source: &artifact.source,
            size: artifact.size,
            hashes: &artifact.hashes,
        };
        self.transfer_with_retry(&transfer, &journal, cancellation, observer)
            .await?;
        check_cancel(cancellation)?;
        tokio::fs::rename(&journal.part, destination).await?;
        journal.clear()?;
        Storage::save_claim(&receipt, &artifact.hashes)?;
        Ok(Acquisition::Downloaded)
    }

    pub(crate) fn payload_sources(urls: &[String]) -> io::Result<Vec<Url>> {
        if urls.is_empty() {
            return Err(invalid("missing payload sources"));
        }
        urls.iter()
            .map(|raw| Endpoints::payload_origin(raw))
            .collect()
    }

    pub(crate) fn payload_transfer_id(
        source: &Url,
        size: u64,
        hashes: &[Digest],
    ) -> io::Result<String> {
        Journal::payload_id(source, size, hashes)
    }

    pub(crate) async fn download_payload(
        &self,
        storage: &Storage,
        source: &Url,
        size: u64,
        hashes: &[Digest],
        cancellation: &CancellationToken,
        observer: impl FnMut(u64),
    ) -> io::Result<(PathBuf, PayloadHashes)> {
        let transfer = Transfer {
            role: None,
            source,
            size: Some(size),
            hashes,
        };
        let journal = Journal::payload(storage, source, size, hashes)?;
        let verified = self
            .transfer_with_retry(&transfer, &journal, cancellation, observer)
            .await;
        match verified {
            Ok(Verified::Payload(canonical)) => {
                journal.clear_validator()?;
                Ok((journal.part, canonical))
            }
            Ok(Verified::Artifact) => {
                unreachable!("payload verification computes a SHA-512 digest")
            }
            Err(error) => {
                if error.kind() == io::ErrorKind::InvalidData {
                    journal.clear()?;
                }
                Err(error)
            }
        }
    }

    async fn transfer_with_retry(
        &self,
        transfer: &Transfer<'_>,
        journal: &Journal,
        cancellation: &CancellationToken,
        mut observer: impl FnMut(u64),
    ) -> io::Result<Verified> {
        let _permit = self.permit(cancellation).await?;
        let mut attempt = 0;
        loop {
            attempt += 1;
            match self
                .transfer(transfer, journal, cancellation, &mut observer)
                .await
            {
                Err(error) if attempt < MAX_ATTEMPTS && transient(&error) => {
                    let delay = retry_delay(&error, attempt);
                    tokio::select! {
                        () = cancellation.cancelled() => return Err(interrupted()),
                        () = tokio::time::sleep(delay) => {}
                    }
                }
                result => return result,
            }
        }
    }

    pub async fn verify(
        path: &Path,
        artifact: &Artifact,
        cancellation: &CancellationToken,
    ) -> io::Result<bool> {
        let transfer = Transfer {
            role: Some(artifact.role),
            source: &artifact.source,
            size: artifact.size,
            hashes: &artifact.hashes,
        };
        Ok(verify_transfer(path, &transfer, cancellation)
            .await?
            .is_some())
    }

    pub(crate) async fn verify_payload(
        path: &Path,
        size: u64,
        hashes: &[Digest],
        cancellation: &CancellationToken,
    ) -> io::Result<bool> {
        Ok(
            verify_file(path, Some(size), size, hashes, false, cancellation)
                .await?
                .is_some(),
        )
    }

    async fn permit(
        &self,
        cancellation: &CancellationToken,
    ) -> io::Result<tokio::sync::SemaphorePermit<'_>> {
        tokio::select! {
            () = cancellation.cancelled() => Err(interrupted()),
            permit = self.transfers.acquire() => permit.map_err(io::Error::other),
        }
    }

    async fn request(
        &self,
        role: Option<ArtifactRole>,
        source: &Url,
        range: Option<&Resume>,
        cancellation: &CancellationToken,
    ) -> io::Result<(Response, Url)> {
        let mut logical = source.clone();
        for redirects in 0..=MAX_REDIRECTS {
            let url = self.endpoints.request_url(role, &logical)?;
            let mut request = self
                .client
                .get(url)
                .header(header::ACCEPT_ENCODING, "identity");
            let range = range.filter(|resume| resume.matches(&logical));
            if let Some(resume) = range {
                request = request
                    .header(header::RANGE, format!("bytes={}-", resume.offset))
                    .header(header::IF_RANGE, &resume.etag);
            }
            let response = tokio::select! {
                () = cancellation.cancelled() => return Err(interrupted()),
                response = request.send() =>
                    response.map_err(transport_error)?,
            };
            let status = response.status();
            if status == StatusCode::OK
                || (range.is_some()
                    && matches!(
                        status,
                        StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE
                    ))
            {
                return Ok((response, logical));
            }
            if status.is_redirection() && redirects < MAX_REDIRECTS {
                let target = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(|| invalid("unusable artifact redirect"))?;
                logical = logical
                    .join(target)
                    .map_err(|_| invalid("invalid artifact redirect"))?;
            } else if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .map(Duration::from_secs);
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    RetryResponse(retry_after),
                ));
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "artifact unavailable",
                ));
            }
        }
        Err(invalid("artifact redirect limit exceeded"))
    }

    async fn transfer(
        &self,
        transfer: &Transfer<'_>,
        journal: &Journal,
        cancellation: &CancellationToken,
        observe: &mut impl FnMut(u64),
    ) -> io::Result<Verified> {
        let payload = transfer.role.is_none();
        if let Some(verified) = verify_transfer(&journal.part, transfer, cancellation).await? {
            return Ok(verified);
        }
        let resume = journal.resume(transfer.limit(), payload)?;
        let (mut response, mut source) = self
            .request(
                transfer.role,
                transfer.source,
                resume.as_ref(),
                cancellation,
            )
            .await?;
        let offset = if let Some(offset) = usable_offset(&response, resume.as_ref(), transfer.size)
        {
            offset
        } else {
            journal.clear()?;
            (response, source) = self
                .request(transfer.role, transfer.source, None, cancellation)
                .await?;
            0
        };
        if payload
            && response
                .content_length()
                .is_some_and(|length| offset.checked_add(length) != transfer.size)
        {
            return Err(invalid("payload length differs from signed size"));
        }
        let mut received = offset;
        let mut verifier = Verifier::new(transfer.hashes, payload)?;
        if offset > 0 {
            hash_prefix(&journal.part, offset, &mut verifier, cancellation).await?;
        } else {
            journal.clear()?;
        }
        let mut output = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(offset == 0)
            .append(offset > 0)
            .open(&journal.part)
            .await?;
        journal.bind(
            response
                .headers()
                .get(header::ETAG)
                .and_then(|etag| etag.to_str().ok()),
            payload.then_some(&source),
        )?;
        while let Some(chunk) = read_chunk(&mut response, cancellation).await? {
            let chunk = chunk.as_ref();
            received = bounded_add(received, chunk.len(), transfer.limit())?;
            verifier.update(chunk);
            output.write_all(chunk).await?;
            observe(chunk.len() as u64);
        }
        let Some(integrity) = verifier
            .finish()
            .filter(|_| transfer.size.is_none_or(|size| size == received))
        else {
            drop(output);
            journal.clear()?;
            return Err(invalid("artifact integrity check failed"));
        };
        output.sync_all().await?;
        check_cancel(cancellation)?;
        Ok(integrity)
    }
}

struct Transfer<'a> {
    role: Option<ArtifactRole>,
    source: &'a Url,
    size: Option<u64>,
    hashes: &'a [Digest],
}

impl Transfer<'_> {
    fn limit(&self) -> u64 {
        let size = self.size.unwrap_or(MAX_ARTIFACT);
        if self.role.is_some() {
            size.min(MAX_ARTIFACT)
        } else {
            size
        }
    }
}

async fn verify_transfer(
    path: &Path,
    transfer: &Transfer<'_>,
    cancellation: &CancellationToken,
) -> io::Result<Option<Verified>> {
    verify_file(
        path,
        transfer.size,
        transfer.limit(),
        transfer.hashes,
        transfer.role.is_none(),
        cancellation,
    )
    .await
}

async fn verify_file(
    path: &Path,
    expected: Option<u64>,
    limit: u64,
    hashes: &[Digest],
    canonical: bool,
    cancellation: &CancellationToken,
) -> io::Result<Option<Verified>> {
    check_cancel(cancellation)?;
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let size = file.metadata().await?.len();
    if size > limit || expected.is_some_and(|expected| expected != size) {
        return Ok(None);
    }
    let mut verifier = Verifier::new(hashes, canonical)?;
    let mut buffer = vec![0; 32 * 1024];
    let mut count = 0u64;
    loop {
        let read = tokio::select! {
            () = cancellation.cancelled() => return Err(interrupted()),
            read = file.read(&mut buffer) => read?,
        };
        if read == 0 {
            break;
        }
        count = bounded_add(count, read, limit)?;
        verifier.update(&buffer[..read]);
    }
    Ok((count == size).then(|| verifier.finish()).flatten())
}

pub(crate) enum Verified {
    Artifact,
    Payload(PayloadHashes),
}

pub(crate) struct PayloadHashes {
    pub sha512: String,
    pub sha256: String,
}

pub(crate) struct Verifier<'a> {
    hashes: HashVerifier<'a>,
    canonical: bool,
    sha512: Option<&'a str>,
    sha256: Option<&'a str>,
    derived_sha512: Option<Sha512>,
    derived_sha256: Option<Sha256>,
}

impl<'a> Verifier<'a> {
    pub(crate) fn new(hashes: &'a [Digest], canonical: bool) -> io::Result<Self> {
        let signed = |algorithm| {
            hashes
                .iter()
                .find(|digest| digest.algorithm() == algorithm)
                .map(Digest::expected)
        };
        let sha512 = signed(HashAlgorithm::Sha512);
        let sha256 = signed(HashAlgorithm::Sha256);
        Ok(Self {
            hashes: HashVerifier::new(hashes)?,
            canonical,
            sha512,
            sha256,
            derived_sha512: (canonical && sha512.is_none()).then(Sha512::new),
            derived_sha256: (canonical && sha256.is_none()).then(Sha256::new),
        })
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.hashes.update(bytes);
        if let Some(derived) = &mut self.derived_sha512 {
            derived.update(bytes);
        }
        if let Some(derived) = &mut self.derived_sha256 {
            derived.update(bytes);
        }
    }

    pub(crate) fn finish(self) -> Option<Verified> {
        if !self.hashes.matches() {
            return None;
        }
        if !self.canonical {
            return Some(Verified::Artifact);
        }
        let sha512 = self.sha512.map_or_else(
            || {
                hex(&self
                    .derived_sha512
                    .expect("missing SHA-512 hasher")
                    .finalize())
            },
            str::to_owned,
        );
        let sha256 = self.sha256.map_or_else(
            || {
                hex(&self
                    .derived_sha256
                    .expect("missing SHA-256 hasher")
                    .finalize())
            },
            str::to_owned,
        );
        Some(Verified::Payload(PayloadHashes { sha512, sha256 }))
    }
}

fn usable_offset(response: &Response, range: Option<&Resume>, size: Option<u64>) -> Option<u64> {
    if response.status() == StatusCode::OK {
        return Some(0);
    }
    let resume = range?;
    let etag = response
        .headers()
        .get(header::ETAG)?
        .to_str()
        .ok()
        .and_then(strong_etag)?;
    let received: ContentRange = response
        .headers()
        .get(header::CONTENT_RANGE)?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    (response.status() == StatusCode::PARTIAL_CONTENT
        && resume.etag == etag
        && received.completes(resume.offset, size))
    .then_some(resume.offset)
}

async fn hash_prefix(
    path: &Path,
    length: u64,
    verifier: &mut Verifier<'_>,
    cancellation: &CancellationToken,
) -> io::Result<()> {
    let mut prefix = tokio::fs::File::open(path).await?.take(length);
    let mut bytes = vec![0; 32 * 1024];
    loop {
        let count = tokio::select! {
            () = cancellation.cancelled() => return Err(interrupted()),
            read = prefix.read(&mut bytes) => read?,
        };
        if count == 0 {
            break;
        }
        verifier.update(&bytes[..count]);
    }
    if prefix.limit() > 0 {
        return Err(invalid("partial transfer length changed"));
    }
    Ok(())
}

fn bounded_add(total: u64, len: usize, limit: u64) -> io::Result<u64> {
    total
        .checked_add(len as u64)
        .filter(|received| *received <= limit)
        .ok_or_else(|| invalid("artifact exceeded expected bounds"))
}

async fn read_chunk(
    response: &mut Response,
    token: &CancellationToken,
) -> io::Result<Option<impl AsRef<[u8]> + use<>>> {
    tokio::select! {
        () = token.cancelled() => Err(interrupted()),
        read = response.chunk() => read.map_err(|error| {
            // reqwest can wrap an incomplete HTTP body in a decode error from chunk().
            if error.is_decode() {
                io::Error::new(io::ErrorKind::ConnectionAborted, error.without_url())
            } else {
                transport_error(error)
            }
        }),
    }
}

#[derive(Debug, thiserror::Error)]
#[error("provider retry response")]
struct RetryResponse(Option<Duration>);

fn retry_delay(error: &io::Error, attempt: u32) -> Duration {
    if let Some(retry) = error
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<RetryResponse>())
        && let Some(delay) = retry.0
    {
        return delay.min(Duration::from_secs(60));
    }
    let base = 250 * 2u64.pow(attempt - 1);
    let jitter = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| u64::from(time.subsec_nanos()) % base);
    Duration::from_millis(base + jitter)
}

fn transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
    )
}

fn transport_error(error: reqwest::Error) -> io::Error {
    let kind = if error.is_timeout() {
        io::ErrorKind::TimedOut
    } else if error.is_connect() || error.is_body() {
        io::ErrorKind::ConnectionAborted
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, error.without_url())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn interrupted() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "installation cancelled")
}
