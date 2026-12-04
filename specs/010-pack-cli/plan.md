# Implementation Plan: Modpack Publishing CLI

**Branch**: `10-pack-cli` | **Date**: 2026-12-02 | **Spec**: [spec.md](spec.md)

**Input**: [Feature specification](spec.md) and [planning prompt](../../prompts/10-pack-cli.md)

## Summary

Add `crates/pack-cli` as a Rust workspace binary that prepares and signs launcher-compatible releases using the core's publication types and validators. Deliver the local public workflow first, then provider resolution and import, hosted publishers, and restricted publication once feature 007 supplies its contract. The public MVP produces reviewable v1 and v2 artifacts for feature 005 desktop validation.

## Technical Context

**Language/Version**: Stable Rust, edition 2024. Keep the workspace's declared Rust 1.90 floor and leave the existing core dependency graph intact. The existing locked `sysinfo` dependency already declares Rust 1.95, including in the default CLI graph through the core. The optional S3 SDK declares Rust 1.94.1 and gets a separate SDK-enabled test lane. Both CLI graphs are built on the repository's current stable toolchain. [Workspace](../../Cargo.toml) · [Dependency evidence](research.md#r7-dependencies-and-toolchains)

**Primary Dependencies**: Add `clap` 4.6.10 with derive, `toml` 1.2.3+spec-1.1.0, `minisign` 0.10.0 and `rpassword` 7.5.5 to the CLI. Use `md-5` 0.11.0 only to verify legacy CurseForge checksums alongside strong digests, and `base64` 0.23.1 in the GitHub adapter. The optional `s3` feature adds `aws-sdk-s3` 1.163.0 and `aws-config` 1.13.4. Reuse locked serialization, HTTP, hashing, secrecy, ZIP and testing dependencies. [Registry and changelog review](research.md#r7-dependencies-and-toolchains)

**Storage**: Maintainer-supplied input directory, confined publisher workspace with staged output and retry receipts, and configured public publication storage. Use authorized private storage for restricted content after feature 007. The signing key remains external to generated artifacts. [Data model](data-model.md)

**Testing**: Deterministic fixture builds and pure diff tests, signed golden fixtures checked by core, mock provider and publisher integrations, interrupted publish simulations, credential leak checks and an independently run launcher install from generated output. Reject the runtime fixture-key override before any real hosted adapter operation. Exercise already-committed S3 recovery and verify that protected-state changes invalidate private review independently of the public catalog. No live provider or publication access from launcher CI.

**Target Platform**: Internal CLI on Windows, Linux and macOS. Start with local execution or GitHub Actions in a separate modpacks repository. Use the existing public serving origin. [Publication contract](../003-catalog-manifests/contracts/publication.md)

**Project Type**: Workspace CLI and shared core publishing validation. GitHub and S3 adapters stay in the CLI.

**Performance Goals**: Complete the specified 20-mod fixture with bounded resolution, byte-stream hashing and reproducible selected releases. Apply feature 003 publication budgets. [Acceptance criteria](spec.md#measurable-outcomes) · [Publication bounds](../003-catalog-manifests/contracts/publication.md#bounds)

**Constraints**: File confidentiality and distribution rights, exact signed bytes, bounded reads, approved download origins, immutable releases, no credentials in logs, and English CLI output. Use bounded transfer concurrency and exponential backoff for transient failures. Resume validated partial downloads retained in staging, verify full size and hashes before atomic placement, and restart from scratch when the source or range cannot be validated. Use the launcher's catalog trust key across commands, with an explicit fixture override. Hosted activation requires an approval bound to the exact candidate, baseline and target. [CLI contract](contracts/cli.md) · [Publication contract](contracts/publication.md)

**Scale/Scope**: Curated catalog under feature 003. Feature 005 validates the emitted public release with the launcher. Feature 007 owns the protected schema, authorization and private delivery prerequisite.

## Constitution Check

Both gates pass. Review again after dependency resolution and before implementing feature 007 integration. [Constitution](../../.specify/memory/constitution.md)

| Principle | Before research | After design |
| --- | --- | --- |
| I. Separation | Pass | Reuse core publication policy and types. CLI owns maintainer workflows and target adapters. |
| II. Versions | Pass | Verify stable dependency versions and changelogs. Keep current Modrinth v2 and the launcher baseline. Document the S3-only toolchain floor. |
| III. Security | Pass | Confine writes to the publisher workspace. Verify bytes and allowlists, keep secrets external and enforce separate private output and storage. |
| IV. Reliability | Pass | Use bounded transfer concurrency, bounded exponential retries, resumable retained downloads, atomic staging, conditional publication and recovery. |
| V. Tests | Pass | Test pure logic first, with fixture-only HTTP and fake publication targets in CI. |
| VI. UX | Pass | English commands report safe, actionable diagnostics and stage progress. No player UI changes. |
| VII. Distribution | Pass | Use the feature 003 signature contract. Leave updater and OS signing unchanged. |
| VIII. Compliance | Pass | Resolve only redistributable payloads and use their authorized sources. |
| IX. Language | Pass | English source, artifacts, progress, help and errors. Preserve authored French player-facing metadata. |

## Project Structure

### Documentation (this feature)

```text
specs/010-pack-cli/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
└── contracts/
    ├── cli.md
    └── publication.md
```

### Source Code (repository root)

```text
crates/
├── launcher-core/src/catalog/   # shared public schema, binding and origin validation
└── pack-cli/
    ├── Cargo.toml
    ├── src/                   # CLI, authoring, resolution, import, verification,
    │                          # diff, signing, and publication adapters
    └── tests/                 # fixture-only CLI and boundaries
docs/release-keys.md            # existing key custody and role separation
```

**Structure Decision**: Give the CLI a focused interface to existing public validators. Keep credentials, secrets and hosted mutations in the CLI; avoid adding AWS dependencies to the core. Reuse feature 007 types through its eventual public boundary. [Design decisions](research.md) · [CLI contract](contracts/cli.md) · [Publication contract](contracts/publication.md)

## Complexity Tracking

No constitution exceptions. Keep separate stages for immutable transfer and catalog activation to meet the existing consumer contract. Keep the S3 adapter opt-in so the default CLI and launcher builds do not pull in the AWS SDK. The SDK's declared Rust floor exceeds the workspace metadata floor.
