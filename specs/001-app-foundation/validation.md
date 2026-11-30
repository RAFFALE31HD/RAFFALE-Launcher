# Validation: Application Foundation (001)

Results of the manual checks in [quickstart.md](quickstart.md) (task T057).

## Automated checks

| Date | Environment | Result |
|------|-------------|--------|
| 2026-11-25 | Arch Linux (kernel 7.3), local | `cargo fmt --check`, `cargo clippy --all-targets -D warnings`, `cargo nextest run --workspace` (99/99), `pnpm -C ui typecheck`, `pnpm -C ui lint`, `pnpm -C ui test` (33/33): pass. `cargo tauri build --bundles deb`: pass. |

## Manual validation (quickstart checks 1–12)

| Date | OS | Build | Checks | Result | Notes |
|------|----|-------|--------|--------|-------|
| 2026-11-25 | Arch Linux (kernel 7.3) | `cargo tauri dev` (debug) | 1–12 | Pass | Validated by the maintainer. Debug build: the startup time is not representative of SC-001. |
| — | Windows 10 22H2 / 11 | CI NSIS artifact | 1–12 | Pending | |
| — | Ubuntu 22.04 | CI deb / AppImage artifact | 1–12 | Pending | Minimum supported glibc (ADR-009). |
| — | macOS 13+ | CI universal dmg | 1–12 | Pending | |

## SC-001 startup time (release build, warm start, 10 runs)

| OS | Runs < 2 s | Median `startup_ms` |
|----|------------|---------------------|
| Windows | Pending | Pending |
| Ubuntu 22.04 | Pending | Pending |
| macOS 13+ | Pending | Pending |

## SC-006 clean-machine install (CI artifacts, checks 1–3)

| OS | Result |
|----|--------|
| Windows | Pending |
| Ubuntu 22.04 | Pending |
| macOS 13+ | Pending |
