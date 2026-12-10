# Restricted access validation

## T042 profile exchange fixture gate

The checks ran on Linux on 2026-12-10 with locked dependencies, synthetic Minecraft credentials,
and a mocked profile provider.

| Check | Result |
| --- | --- |
| Rust workspace | 519 passed, 4 skipped by the test harness |
| Publisher with S3 feature | 99 passed, 1 skipped by the test harness |
| Access API with all features | 27 passed |
| Rust formatting and strict Clippy | Passed for the workspace and isolated backend |
| Frontend | TypeScript and type-aware lint passed, 88 tests passed |
| Generated IPC bindings | Workspace re-export matched the pre-T042 working-tree snapshot |

The fixture gate verifies that the session request carries the synthetic Minecraft credential in
the authorization header and the expected UUID as the only body field. It covers invalid and
expired credentials, UUID mismatches, profile timeouts, rate limits, rejected redirects, and
separation of Minecraft credentials from RAFFALE-authenticated requests. The account observer
starts the exchange independently of Modpacks navigation. Tests preserve successful account
sign-in during a RAFFALE outage and reject results from retired account scopes.

Persistence tests verify the session bearer digest, verified UUID and timestamps. Diagnostic
and gateway logging checks cover credential redaction. Membership tests verify that a group edit
affects the next protected request using an existing RAFFALE session. The Linux backend uses
[`secrecy` 0.10.3](https://docs.rs/crate/secrecy/0.10.3/source/CHANGELOG.md) for transient credential handling.

The frontend commands ran through the installed project binaries because the local pnpm engine
store was read-only. The live provider remained disabled throughout the fixture gate.

## Original challenge-based fixture baseline

The original checks ran on Linux on 2026-12-10 using the lockfiles and local loopback providers.

| Check | Result |
| --- | --- |
| Rust workspace | 517 passed, 4 skipped by the test harness |
| Publisher with S3 feature | 99 passed, 1 skipped by the test harness |
| Access API with all features | 27 passed |
| Frontend | 88 passed, TypeScript and type-aware lint passed, production build succeeded |
| Rust formatting and Clippy | Passed for the workspace and isolated backend, including the S3 adapter |
| Generated IPC bindings | Regeneration matched the working-tree output |

The fixtures covered group-only discovery, denial of guessed selectors, exact-release checks
in both HTTP response orders, retained installs, revoked and unavailable outcomes, interrupted
installation recovery, and expired GET and range grants. Workspace fixtures confirmed that
public artifacts and receipts omit protected metadata, and scanned launcher logs and protected
console output for fixture credential and grant canaries. Paired publication and recovery
used simulated targets. These checks did not exercise the live Mojang proof or S3.

## Provider and hosted gates

| Task | Status | Evidence |
| --- | --- | --- |
| T040 | Coverage review pending | The operator reported app-ID allowlisting and successful Microsoft/Minecraft sign-in on Ubuntu and Windows. The selected design uses the Minecraft access token for a backend `GET /minecraft/profile` lookup. Coverage for that use has yet to be established from the original submission and approval. |
| T041 | Pending | No live profile adapter has been enabled and no disposable endpoint has been qualified. |
| T042 | Complete | The authenticated profile exchange replaced the challenge flow. The local fixture gate above passed with the production provider disabled. |

## Infrastructure

The deployment template parsed as CloudFormation YAML and passed local checks for the disabled
endpoint default, fixture resource conditions, S3 public access blocks and bucket versioning.
AWS-side IAM, retention, rate controls, immutable grants and log behavior are pending the
[disposable qualification](quickstart.md#disposable-hosted-qualification).

## Platform validation

Windows and macOS native validation is pending. Hosted results are tracked separately from
the mocked local service and desktop results.

## Diagnostic handling

Restricted game output is held in its own diagnostic store and checks the owner's current
entitlement before a read. A public session started with an eligible supplement drains its
output without publishing it to the public console or crash report. This prevents protected
file names from reaching a subsequent user's public session view.
