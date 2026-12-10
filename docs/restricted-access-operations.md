# Restricted access operations

## Membership

Use the player's verified Minecraft Java profile UUID for group membership. A username can change
and cannot identify a membership record. Use the canonical lowercase UUID without hyphens. Keep the
roster and group IDs in the operator's private workspace. Require a reviewed request identifying the
account, the intended complete group set and the membership revision the reviewer inspected.

On Unix, run the `manage-membership` binary built from `backend/access-api` with the AWS feature and managed
AWS credentials. Use `manage-membership --help` for the operator arguments. Attach the stack's
membership policy to the operator role and restrict the role to the disposable table during
qualification. Apply the reviewed full group set using the expected revision. Use an empty group
set to revoke all memberships. Keep the empty record and its revision so an older edit cannot
recreate the grant. If a write reports a revision conflict, inspect current membership and get
approval for a new edit against that revision. Record the outcome and revision in the private
operator audit. Never record tokens, proof material or presigned URLs. A successful launcher
refresh ordered after the edit uses the new membership. [Desktop access contract](../specs/007-restricted-access/contracts/launcher.md)

## Publication and recovery

Keep the signed public bundle and the private candidate in separate directories. For a public
pack supplement, set the exact public manifest SHA-256 in the private `[[supplements]]` input and
review against the signed public bundle containing that manifest. For each restricted release,
review the eligible groups and check whether existing installations should remain eligible. Use
separate public and private storage. Review both approval digests and the exact predecessor before
starting the paired publication. [Coordinated publication quickstart](../specs/007-restricted-access/quickstart.md#coordinated-s3-publication)

If activation stops partway, retry with the same candidates, approvals and target definitions.
The private journal protects the existing pairing. Treat the activation as complete when both
active pointers and the private inventory have passed readback. If an operator changes one of
the inputs or either active pointer has moved, reconcile the observed pointers and prepare a new
review before writing. Retain signed immutable objects for releases still authorized by the active
index. Avoid applying a noncurrent-object expiration to the private bucket while releases can
reference those versions. [Publication contract](../specs/007-restricted-access/contracts/publication.md)

## Disposable AWS deployment

The infrastructure template creates versioned private storage, the authorization table and an
unattached operator and publisher policies by default. The API and Lambda resources require an explicit fixture
flag and a versioned code artifact. The current binary denies live proof and is suitable for
validating the infrastructure in isolation. Keep the production feature disabled until coverage for the backend's authenticated
Minecraft profile lookup is recorded and the disposable qualification passes.
[Infrastructure template](../backend/access-api/template.yaml) ·
[Disposable hosted qualification](../specs/007-restricted-access/quickstart.md#disposable-hosted-qualification)

Use a dedicated staging artifact, an isolated stack and synthetic memberships. Keep public
access blocked for the private bucket and use conditional operator and publisher writes.
Validate transport security, bucket versioning, the execution role's lack of membership and
publication write privileges, the gateway throttles, and the worker concurrency cap. Gateway
access logs collect request ID, route template and status. Inspect worker and gateway logs for
secret canaries. Disable the disposable endpoint and retire fixture memberships after the
exercise. The template retains the table and bucket across stack deletion or replacement.
Remove disposable data through the account's approved cleanup procedure.
[API Gateway access logging](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-logging.html) ·
[S3 Block Public Access](https://docs.aws.amazon.com/AmazonS3/latest/userguide/access-control-block-public-access.html)

Removing a membership prevents new grants after the next applicable authorization check.
A grant already issued is usable until its own expiry, bounded by the remaining service
session and the 15-minute grant maximum. S3 evaluates expiry when accepting a request.
A transfer accepted before expiry can finish. A new GET or resumed range after expiry needs
a new grant. Bytes already downloaded cannot be recalled. The launcher preserves worlds and
checks that unauthorized supplement files are inactive before permitting public Play.
[Feature prompt](../prompts/07-restricted-access.md) ·
[Amazon S3 presigned URL expiration](https://docs.aws.amazon.com/AmazonS3/latest/userguide/using-presigned-url.html#PresignedUrl-Expiration)

## Cost inputs

The planning estimate assumes US East (N. Virginia) and reports usage before credits. Use
the request, runtime, storage and transfer volumes from the research estimate as inputs to the
regional AWS prices for the disposable test. Add point-in-time recovery, log ingestion and
retention, uploads and egress to the deployment budget. Compare the billing report with measured
request counts and bytes, including GET retries, ranged transfers and retained object versions.
[Research estimate](../specs/007-restricted-access/research.md#r6--dependencies-and-operating-estimate) ·
[API Gateway pricing](https://aws.amazon.com/api-gateway/pricing/) ·
[Lambda pricing](https://aws.amazon.com/lambda/pricing/) ·
[DynamoDB pricing](https://aws.amazon.com/dynamodb/pricing/) ·
[S3 pricing](https://aws.amazon.com/s3/pricing/)
