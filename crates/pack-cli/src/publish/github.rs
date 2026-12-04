//! GitHub branch publication. The coordinator verifies the separately served Pages deployment.

use std::{collections::HashMap, future::Future, time::Duration};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{Client, RequestBuilder, StatusCode, header};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use url::Url;

use super::{Artifact, Request};
use crate::{
    bundle::{CATALOG_LIMIT, SIGNATURE_LIMIT, SignedPair, sha256},
    diff::review_digest,
    error::{Error, Result},
    target::Target,
    verify::{local_digests, matches_digests},
};

const API: &str = "https://api.github.com/";
const RECEIPT_LIMIT: usize = 4096;
const METADATA_LIMIT: usize = 8 * 1024 * 1024;
// Bound in-memory GraphQL additions. GitHub requires complete base64-encoded files.
const STAGING_LIMIT: usize = 64 * 1024 * 1024;
// GitHub's Get a blob endpoint supports blobs up to 100 MB.
const BLOB_LIMIT: usize = 100_000_000;

const HEAD_QUERY: &str = "query PublishHead($owner: String!, $repo: String!, $ref: String!) {
  repository(owner: $owner, name: $repo) {
    ref(qualifiedName: $ref) {
      target { ... on Commit { oid message tree { oid } parents(first: 1) { totalCount nodes { oid } } } }
    }
  }
}";
const COMMIT_MUTATION: &str = "mutation PublishCommit($input: CreateCommitOnBranchInput!) {
  createCommitOnBranch(input: $input) { commit { oid } }
}";

/// An injected API transport for adapter tests. The CLI uses the fixed GitHub HTTPS origin.
pub trait Transport: Sync {
    fn graphql(&self, body: Value) -> impl Future<Output = Result<Value>> + Send;
    fn get(
        &self,
        segments: &[&str],
        limit: usize,
        raw: bool,
    ) -> impl Future<Output = Result<Vec<u8>>> + Send;
}

pub async fn stage(request: &Request<'_>) -> Result<()> {
    let oid = stage_with(request, &GithubHttp::from_env()?).await?;
    eprintln!(
        "GitHub staging state at {oid}. For Pages, serialize deployments for this target and deploy this exact commit only while it is still the branch head."
    );
    Ok(())
}

pub async fn activate(request: &Request<'_>) -> Result<()> {
    let oid = activate_with(request, &GithubHttp::from_env()?).await?;
    eprintln!(
        "GitHub activation state at {oid}. Awaiting public readback. Deploy this exact commit only while it is still the branch head."
    );
    Ok(())
}

/// Stage immutable blobs and return the recognized branch head.
pub async fn stage_with(request: &Request<'_>, api: &impl Transport) -> Result<String> {
    let publication = Publication::new(request)?;
    let mut receipt = publication.load()?;
    let head = publication.destination.head(api).await?;

    if let Some(receipt) = &mut receipt {
        if let Some(staged) = &receipt.staged {
            if head.oid != *staged || receipt.activated.is_some() {
                publication
                    .recognize_activation(api, &head, receipt)
                    .await?;
            } else {
                publication
                    .require_snapshot(api, &head, request.baseline)
                    .await?;
            }
            return Ok(head.oid);
        }
        if head.oid != receipt.base {
            head.require_commit(&receipt.base, &publication.stage_message())?;
            publication
                .require_snapshot(api, &head, request.baseline)
                .await?;
            receipt.staged = Some(head.oid.clone());
            publication.save(receipt)?;
            return Ok(head.oid);
        }
    }

    let mut tree = Snapshot::new(api, &publication.destination, &head.tree.oid);
    tree.require_pair(request.baseline).await?;
    let additions = publication.additions(&mut tree).await?;
    let mut receipt = receipt.unwrap_or_else(|| Receipt {
        binding: publication.binding.clone(),
        base: head.oid.clone(),
        staged: None,
        activated: None,
    });
    let staged = if additions.is_empty() {
        head
    } else {
        publication.save(&receipt)?;
        let message = publication.stage_message();
        let committed = publication
            .destination
            .commit(api, &head.oid, &message, &additions)
            .await?;
        publication
            .require_snapshot(api, &committed, request.baseline)
            .await?;
        committed
    };
    receipt.staged = Some(staged.oid.clone());
    publication.save(&receipt)?;
    Ok(staged.oid)
}

/// Commit both mutable files from the staged head, or reconcile a recognized previous commit.
/// Public convergence is checked by the coordinator after this returns.
pub async fn activate_with(request: &Request<'_>, api: &impl Transport) -> Result<String> {
    let publication = Publication::new(request)?;
    let mut receipt = publication
        .load()?
        .filter(|receipt| receipt.staged.is_some())
        .ok_or_else(|| failure("No completed GitHub stage is recorded. Retry staging first."))?;
    let head = publication.destination.head(api).await?;
    if receipt.staged.as_deref() != Some(head.oid.as_str()) || receipt.activated.is_some() {
        publication
            .recognize_activation(api, &head, &mut receipt)
            .await?;
        return Ok(head.oid);
    }

    publication
        .require_snapshot(api, &head, request.baseline)
        .await?;
    if request.baseline.is_some_and(|pair| {
        pair.raw == request.candidate.raw && pair.signature == request.candidate.signature
    }) {
        return Ok(head.oid);
    }

    let additions = [
        Addition::new(
            publication.destination.path("catalog.json"),
            &request.candidate.raw,
        ),
        Addition::new(
            publication.destination.path("catalog.json.minisig"),
            &request.candidate.signature,
        ),
    ];
    let committed = publication
        .destination
        .commit(api, &head.oid, &publication.activate_message(), &additions)
        .await?;
    publication
        .recognize_activation(api, &committed, &mut receipt)
        .await?;
    Ok(committed.oid)
}

struct Publication<'a, 'bundle> {
    request: &'a Request<'bundle>,
    destination: Destination<'a>,
    path: String,
    binding: String,
}

impl<'a, 'bundle> Publication<'a, 'bundle> {
    fn new(request: &'a Request<'bundle>) -> Result<Self> {
        let Target::GitHub {
            owner,
            repository,
            branch,
            directory,
            ..
        } = request.target
        else {
            return Err(failure("Select a GitHub target for GitHub publication."));
        };
        if request.receipt_key.is_empty()
            || !request
                .receipt_key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || (!directory.is_empty() && !safe_path(directory))
        {
            return Err(failure("Invalid GitHub destination or receipt path."));
        }

        let baseline = request
            .baseline
            .map(|pair| (pair.raw.as_slice(), pair.signature.as_slice()));
        let review = review_digest(&request.candidate.raw, baseline, request.target);
        let binding = sha256(
            format!(
                "pack-cli-github-v1\n{review}\n{}",
                sha256(&request.candidate.signature)
            )
            .as_bytes(),
        );
        Ok(Self {
            request,
            destination: Destination {
                owner,
                repository,
                branch,
                directory,
            },
            path: format!("control/github-{}.json", request.receipt_key),
            binding,
        })
    }

    fn stage_message(&self) -> String {
        format!("pack-cli stage {}", self.binding)
    }

    fn activate_message(&self) -> String {
        format!("pack-cli activate {}", self.binding)
    }

    fn load(&self) -> Result<Option<Receipt>> {
        let Some(bytes) = self
            .request
            .bundle
            .workspace
            .optional_read(&self.path, RECEIPT_LIMIT)?
        else {
            return Ok(None);
        };
        let receipt: Receipt = decode(&bytes)?;
        if receipt.binding != self.binding
            || !valid_oid(&receipt.base)
            || receipt.staged.as_deref().is_some_and(|oid| !valid_oid(oid))
            || receipt
                .activated
                .as_deref()
                .is_some_and(|oid| !valid_oid(oid) || receipt.staged.is_none())
        {
            return Err(failure(
                "GitHub receipt does not match this publication. Reconcile the branch before retrying.",
            ));
        }
        Ok(Some(receipt))
    }

    fn save(&self, receipt: &Receipt) -> Result<()> {
        let bytes = serde_json::to_vec(receipt)
            .map_err(|_| failure("Could not encode the GitHub staging receipt."))?;
        self.request.bundle.workspace.write(&self.path, &bytes)
    }

    async fn require_snapshot(
        &self,
        api: &impl Transport,
        head: &Head,
        pair: Option<&SignedPair>,
    ) -> Result<()> {
        let mut tree = Snapshot::new(api, &self.destination, &head.tree.oid);
        tree.require_pair(pair).await?;
        for artifact in self.request.artifacts {
            if !tree.has_artifact(artifact).await? {
                return Err(failure(
                    "A staged immutable object is absent from the GitHub commit.",
                ));
            }
        }
        Ok(())
    }

    async fn recognize_activation(
        &self,
        api: &impl Transport,
        head: &Head,
        receipt: &mut Receipt,
    ) -> Result<()> {
        let staged = receipt
            .staged
            .as_deref()
            .ok_or_else(|| failure("No completed GitHub stage is recorded."))?;
        if receipt
            .activated
            .as_ref()
            .is_some_and(|oid| oid != &head.oid)
        {
            return Err(superseded());
        }
        head.require_commit(staged, &self.activate_message())?;
        self.require_snapshot(api, head, Some(self.request.candidate))
            .await?;
        if receipt.activated.is_none() {
            receipt.activated = Some(head.oid.clone());
            self.save(receipt)?;
        }
        Ok(())
    }

    async fn additions(&self, tree: &mut Snapshot<'_, impl Transport>) -> Result<Vec<Addition>> {
        let mut additions = Vec::new();
        let mut remaining = STAGING_LIMIT;
        for artifact in self.request.artifacts {
            if tree.has_artifact(artifact).await? {
                continue;
            }
            let size = artifact_limit(artifact)?;
            remaining = remaining.checked_sub(size).ok_or_else(|| failure(
                "New GitHub files exceed the staging request budget. Reduce the uploaded bundle or select another publication target."
            ))?;
            let relative = format!("public/{}", artifact.relative);
            let workspace = &self.request.bundle.workspace;
            if workspace.path(&relative)? != artifact.path {
                return Err(failure(
                    "The immutable artifact is outside the declared GitHub inventory.",
                ));
            }
            let bytes = workspace.read(&relative, size)?;
            require_artifact_bytes(artifact, &bytes)?;
            additions.push(Addition::new(
                self.destination.path(&artifact.relative),
                &bytes,
            ));
        }
        Ok(additions)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    binding: String,
    base: String,
    staged: Option<String>,
    activated: Option<String>,
}

struct Destination<'a> {
    owner: &'a str,
    repository: &'a str,
    branch: &'a str,
    directory: &'a str,
}

impl Destination<'_> {
    fn path(&self, relative: &str) -> String {
        if self.directory.is_empty() {
            relative.to_owned()
        } else {
            format!("{}/{relative}", self.directory)
        }
    }

    fn branch_ref(&self) -> String {
        format!("refs/heads/{}", self.branch)
    }

    async fn head(&self, api: &impl Transport) -> Result<Head> {
        let response = api.graphql(json!({
            "query": HEAD_QUERY,
            "variables": { "owner": self.owner, "repo": self.repository, "ref": self.branch_ref() }
        })).await?;
        let data = graphql_data(&response)?;
        let head: Head = serde_json::from_value(data["repository"]["ref"]["target"].clone())
            .map_err(|_| {
                failure("The publishing branch must exist and point to a GitHub commit.")
            })?;
        if !valid_oid(&head.oid) || !valid_oid(&head.tree.oid) {
            return Err(failure(
                "GitHub returned an invalid commit or tree identity.",
            ));
        }
        Ok(head)
    }

    async fn commit(
        &self,
        api: &impl Transport,
        expected: &str,
        message: &str,
        additions: &[Addition],
    ) -> Result<Head> {
        let result = api.graphql(json!({
            "query": COMMIT_MUTATION,
            "variables": {"input": {
                "branch": {"repositoryNameWithOwner": format!("{}/{}", self.owner, self.repository), "refName": self.branch_ref()},
                "expectedHeadOid": expected,
                "message": {"headline": message},
                "fileChanges": {"additions": additions}
            }}
        })).await;
        // Never retry a mutation until we know whether its exact commit reached the branch.
        let head = self.head(api).await?;
        if head.oid == expected {
            return Err(failure(
                "GitHub did not confirm the commit. Check branch rules and token permissions, then retry.",
            ));
        }
        if let Ok(response) = &result
            && let Ok(data) = graphql_data(response)
            && let Some(oid) = data["createCommitOnBranch"]["commit"]["oid"].as_str()
            && oid != head.oid
        {
            return Err(superseded());
        }
        head.require_commit(expected, message)?;
        Ok(head)
    }

    fn git_object<'a>(&'a self, kind: &'a str, oid: &'a str) -> [&'a str; 6] {
        ["repos", self.owner, self.repository, "git", kind, oid]
    }
}

#[derive(Serialize)]
struct Addition {
    path: String,
    contents: String,
}

impl Addition {
    fn new(path: String, bytes: &[u8]) -> Self {
        Self {
            path,
            contents: STANDARD.encode(bytes),
        }
    }
}

#[derive(Deserialize)]
struct Oid {
    oid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Parents {
    total_count: usize,
    nodes: Vec<Oid>,
}

#[derive(Deserialize)]
struct Head {
    oid: String,
    message: String,
    tree: Oid,
    parents: Parents,
}

impl Head {
    fn require_commit(&self, parent: &str, message: &str) -> Result<()> {
        if self.parents.total_count == 1
            && matches!(self.parents.nodes.as_slice(), [node] if node.oid == parent)
            && self.message.trim_end_matches('\n') == message
            && self.oid != parent
        {
            Ok(())
        } else {
            Err(superseded())
        }
    }
}

#[derive(Deserialize)]
struct Tree {
    sha: String,
    truncated: bool,
    #[serde(rename = "tree")]
    entries: Vec<TreeEntry>,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    mode: String,
    #[serde(rename = "type")]
    kind: String,
    sha: String,
}

struct Snapshot<'a, T> {
    api: &'a T,
    destination: &'a Destination<'a>,
    root: &'a str,
    trees: HashMap<String, Vec<TreeEntry>>,
}

impl<'a, T: Transport> Snapshot<'a, T> {
    fn new(api: &'a T, destination: &'a Destination<'a>, root: &'a str) -> Self {
        Self {
            api,
            destination,
            root,
            trees: HashMap::new(),
        }
    }

    async fn file(&mut self, relative: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let path = self.destination.path(relative);
        let mut parts = path.split('/').peekable();
        let mut oid = self.root.to_owned();
        while let Some(part) = parts.next() {
            if !self.trees.contains_key(&oid) {
                let bytes = self
                    .api
                    .get(
                        &self.destination.git_object("trees", &oid),
                        METADATA_LIMIT,
                        false,
                    )
                    .await?;
                let tree: Tree = decode(&bytes)?;
                if tree.truncated || tree.sha != oid {
                    return Err(failure(
                        "GitHub did not return a complete tree for the pinned commit.",
                    ));
                }
                self.trees.insert(oid.clone(), tree.entries);
            }
            let entries = &self.trees[&oid];
            let mut matching = entries.iter().filter(|entry| entry.path == part);
            let Some(entry) = matching.next() else {
                return Ok(None);
            };
            if matching.next().is_some() || !valid_oid(&entry.sha) {
                return Err(failure(
                    "GitHub returned an invalid publication tree entry.",
                ));
            }
            if parts.peek().is_some() {
                if entry.kind != "tree" || entry.mode != "040000" {
                    return Err(failure(
                        "A GitHub publication directory is occupied by another object.",
                    ));
                }
                oid.clone_from(&entry.sha);
            } else {
                if entry.kind != "blob" || !matches!(entry.mode.as_str(), "100644" | "100755") {
                    return Err(failure(
                        "A GitHub publication path is occupied by a non-file object.",
                    ));
                }
                return self
                    .api
                    .get(
                        &self.destination.git_object("blobs", &entry.sha),
                        limit,
                        true,
                    )
                    .await
                    .map(Some);
            }
        }
        Err(failure("Invalid GitHub publication file path."))
    }

    async fn require_pair(&mut self, pair: Option<&SignedPair>) -> Result<()> {
        let catalog = self.file("catalog.json", CATALOG_LIMIT).await?;
        let signature = self.file("catalog.json.minisig", SIGNATURE_LIMIT).await?;
        if catalog.as_deref() != pair.map(|pair| pair.raw.as_slice())
            || signature.as_deref() != pair.map(|pair| pair.signature.as_slice())
        {
            return Err(failure(
                "GitHub catalog pair differs from the expected signed state. Reconcile before retrying.",
            ));
        }
        Ok(())
    }

    async fn has_artifact(&mut self, artifact: &Artifact) -> Result<bool> {
        let limit = artifact_limit(artifact)?;
        if let Some(bytes) = self.file(&artifact.relative, limit).await? {
            require_artifact_bytes(artifact, &bytes)?;
            return Ok(true);
        }
        Ok(false)
    }
}

fn safe_path(path: &str) -> bool {
    !path.contains(|character: char| character.is_control() || character == '\\')
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

fn artifact_limit(artifact: &Artifact) -> Result<usize> {
    if !safe_path(&artifact.relative)
        || !artifact
            .relative
            .split_once('/')
            .is_some_and(|(kind, _)| matches!(kind, "packs" | "covers" | "payloads"))
        || (artifact.hashes.sha256.is_none() && artifact.hashes.sha512.is_none())
    {
        return Err(failure(
            "Invalid GitHub public artifact path or integrity metadata.",
        ));
    }
    usize::try_from(artifact.size).ok().filter(|size| *size <= BLOB_LIMIT)
        .ok_or_else(|| failure("An immutable object exceeds the GitHub blob readback limit. Select another publication target."))
}

fn require_artifact_bytes(artifact: &Artifact, bytes: &[u8]) -> Result<()> {
    let (size, observed) = local_digests(bytes, artifact.size)
        .map_err(|_| failure("The immutable artifact differs from the declared bytes."))?;
    if size != artifact.size || !matches_digests(&artifact.hashes, &observed) {
        return Err(failure(
            "The immutable artifact differs from the declared bytes. Reconcile the immutable path before retrying.",
        ));
    }
    Ok(())
}

fn valid_oid(oid: &str) -> bool {
    oid.len() == 40
        && oid
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn graphql_data(response: &Value) -> Result<&Value> {
    if let Some(data) = response.get("data").filter(|data| data.is_object())
        && response
            .get("errors")
            .is_none_or(|errors| errors.as_array().is_some_and(Vec::is_empty))
    {
        return Ok(data);
    }
    Err(failure(
        "GitHub rejected the GraphQL request. Check repository access and branch rules.",
    ))
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes)
        .map_err(|_| failure("Invalid GitHub API response or staging receipt."))
}

fn failure(detail: &'static str) -> Error {
    Error::new("GitHub", detail)
}

fn superseded() -> Error {
    failure(
        "GitHub branch head was superseded or is unrecognized. Reconcile the branch before deploying or retrying.",
    )
}

struct GithubHttp {
    client: Client,
}

impl GithubHttp {
    fn from_env() -> Result<Self> {
        let token = std::env::var("PACK_CLI_GITHUB_TOKEN")
            .ok()
            .filter(|token| !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_graphic()))
            .ok_or_else(|| {
                failure("Set PACK_CLI_GITHUB_TOKEN to a repository-scoped credential.")
            })?;
        let mut authorization = header::HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| failure("PACK_CLI_GITHUB_TOKEN is not a valid credential."))?;
        authorization.set_sensitive(true);
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, authorization);
        let client = Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(90))
            .user_agent("RAFFALE-pack-cli")
            .default_headers(headers)
            .build()
            .map_err(|_| failure("Could not create the GitHub HTTPS client."))?;
        Ok(Self { client })
    }
}

impl Transport for GithubHttp {
    async fn graphql(&self, body: Value) -> Result<Value> {
        let request = self.client.post(api_url(&["graphql"])).json(&body);
        decode(&read_http(request, METADATA_LIMIT).await?)
    }

    async fn get(&self, segments: &[&str], limit: usize, raw: bool) -> Result<Vec<u8>> {
        let accept = if raw {
            "application/vnd.github.raw+json"
        } else {
            "application/vnd.github+json"
        };
        let request = self
            .client
            .get(api_url(segments))
            .header(header::ACCEPT, accept)
            .header("X-GitHub-Api-Version", "2026-03-10");
        read_http(request, limit).await
    }
}

fn api_url(segments: &[&str]) -> Url {
    let mut url = Url::parse(API).expect("the GitHub API constant is a valid URL");
    url.path_segments_mut()
        .expect("the HTTPS URL supports path segments")
        .pop_if_empty()
        .extend(segments);
    url
}

async fn read_http(request: RequestBuilder, limit: usize) -> Result<Vec<u8>> {
    const UNAVAILABLE: &str =
        "GitHub request failed. Check connectivity and repository permissions.";
    let mut response = request.send().await.map_err(|_| failure(UNAVAILABLE))?;
    if response.status() != StatusCode::OK {
        return Err(failure(UNAVAILABLE));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| failure("GitHub response was interrupted."))?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(failure("GitHub response exceeds the expected size."));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
