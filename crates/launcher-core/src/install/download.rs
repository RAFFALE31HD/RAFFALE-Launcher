//! Bounded HTTP transfers with streamed integrity verification.

use std::{io, path::Path, sync::Arc, time::Duration};

use reqwest::{Client, Response, StatusCode, header};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    sync::Semaphore,
};
use tokio_util::sync::CancellationToken;
use url::Url;

use super::{
    archive::check_cancel,
    endpoints::Endpoints,
    model::{Artifact, ArtifactRole, HashVerifier},
    storage::Storage,
    transfer_journal::{ContentRange, Journal, strong_etag},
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
        let mut response = self.request(role, source, None, cancellation).await?;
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
        mut observer: impl FnMut(u64),
    ) -> io::Result<Acquisition> {
        self.endpoints
            .request_url(artifact.role, &artifact.source)?;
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
        let _permit = self.permit(cancellation).await?;
        let mut attempt = 0;
        loop {
            attempt += 1;
            match self
                .transfer(
                    &artifact,
                    &destination,
                    &journal,
                    cancellation,
                    &mut observer,
                )
                .await
            {
                Ok(()) => {
                    Storage::save_claim(&receipt, &artifact.hashes)?;
                    return Ok(Acquisition::Downloaded);
                }
                Err(error) if attempt < MAX_ATTEMPTS && transient(&error) => {
                    let delay = retry_delay(&error, attempt);
                    tokio::select! {
                        () = cancellation.cancelled() => return Err(interrupted()),
                        () = tokio::time::sleep(delay) => {}
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }

    pub async fn verify(
        path: &Path,
        artifact: &Artifact,
        cancellation: &CancellationToken,
    ) -> io::Result<bool> {
        let mut file = match tokio::fs::File::open(path).await {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let size = file.metadata().await?.len();
        if size > MAX_ARTIFACT || artifact.size.is_some_and(|expected| expected != size) {
            return Ok(false);
        }
        let mut verifier = HashVerifier::new(&artifact.hashes)?;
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
            count = bounded_add(count, read, artifact.size)?;
            verifier.update(&buffer[..read]);
        }
        Ok(count == size && verifier.matches())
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
        role: ArtifactRole,
        source: &Url,
        range: Option<(u64, &str)>,
        cancellation: &CancellationToken,
    ) -> io::Result<Response> {
        let mut logical = source.clone();
        for redirects in 0..=MAX_REDIRECTS {
            let url = self.endpoints.request_url(role, &logical)?;
            let mut request = self
                .client
                .get(url)
                .header(header::ACCEPT_ENCODING, "identity");
            if let Some((offset, etag)) = range {
                request = request
                    .header(header::RANGE, format!("bytes={offset}-"))
                    .header(header::IF_RANGE, etag);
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
                return Ok(response);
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
        artifact: &Artifact,
        destination: &Path,
        journal: &Journal,
        cancellation: &CancellationToken,
        observe: &mut impl FnMut(u64),
    ) -> io::Result<()> {
        let max = artifact.size.unwrap_or(MAX_ARTIFACT);
        if journal.part.exists() && Self::verify(&journal.part, artifact, cancellation).await? {
            check_cancel(cancellation)?;
            tokio::fs::rename(&journal.part, destination).await?;
            return journal.clear();
        }
        let resume = journal.resume(max)?;
        let range = resume
            .as_ref()
            .map(|(offset, etag)| (*offset, etag.as_str()));
        let mut response = self
            .request(artifact.role, &artifact.source, range, cancellation)
            .await?;
        let mut offset = usable_offset(&response, range, artifact.size);
        if offset.is_none() {
            journal.clear()?;
            response = self
                .request(artifact.role, &artifact.source, None, cancellation)
                .await?;
            offset = Some(0);
        }
        let offset = offset.unwrap_or_default();
        let mut received = offset;
        let mut verifier = HashVerifier::new(&artifact.hashes)?;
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
        )?;
        while let Some(chunk) = read_chunk(&mut response, cancellation).await? {
            let chunk = chunk.as_ref();
            received = bounded_add(received, chunk.len(), artifact.size)?;
            verifier.update(chunk);
            output.write_all(chunk).await?;
            observe(chunk.len() as u64);
        }
        if artifact.size.is_some_and(|expected| received != expected) || !verifier.matches() {
            drop(output);
            journal.clear()?;
            return Err(invalid("artifact integrity check failed"));
        }
        output.sync_all().await?;
        drop(output);
        check_cancel(cancellation)?;
        tokio::fs::rename(&journal.part, destination).await?;
        journal.clear()
    }
}

fn usable_offset(
    response: &Response,
    range: Option<(u64, &str)>,
    size: Option<u64>,
) -> Option<u64> {
    if response.status() == StatusCode::OK {
        return Some(0);
    }
    let (offset, expected_etag) = range?;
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
        && expected_etag == etag
        && received.completes(offset, size))
    .then_some(offset)
}

async fn hash_prefix(
    path: &Path,
    length: u64,
    verifier: &mut HashVerifier<'_>,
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

fn bounded_add(total: u64, len: usize, expected: Option<u64>) -> io::Result<u64> {
    total
        .checked_add(len as u64)
        .filter(|received| *received <= MAX_ARTIFACT.min(expected.unwrap_or(MAX_ARTIFACT)))
        .ok_or_else(|| invalid("artifact exceeded expected bounds"))
}

async fn read_chunk(
    response: &mut Response,
    token: &CancellationToken,
) -> io::Result<Option<impl AsRef<[u8]> + use<>>> {
    tokio::select! {
        () = token.cancelled() => Err(interrupted()),
        read = response.chunk() => read.map_err(transport_error),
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
