# Quickstart & Validation: Application Foundation (001)

## Prerequisites

- Rust stable ≥ 1.90 (`tauri` 2.12.7 `rust-version`), components `rustfmt`, `clippy`.
- Node.js 26 LTS, pnpm 12.23.0.
- `cargo install tauri-cli --version 2.12.6 --locked` and `cargo install cargo-nextest --locked`.
- Tauri 2 system prerequisites for the OS (Tauri docs, "Prerequisites"); on Linux:
  `libwebkit2gtk-4.1-dev`, `build-essential`, `curl`, `wget`, `file`, `libxdo-dev`,
  `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`.

## Automated checks (every PR, all three OSes)

```bash
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo nextest run --workspace
git diff --exit-code ui/src/ipc/generated     # ts-rs bindings up to date
pnpm -C ui install --frozen-lockfile
pnpm -C ui typecheck                          # tsc --noEmit (TypeScript 7)
pnpm -C ui lint                               # oxlint --type-aware, incl. react/jsx-no-literals (SC-004)
pnpm -C ui test                               # vitest
```

Expected: all green. Core suites cover memory bounds (FR-013/014, property test), settings
persistence and corrupt-file recovery (FR-015/016, SC-003), data directory preflight, move,
failure injection and journal recovery (FR-012, SC-008), log rotation and home redaction
(FR-017/018a, SC-007/009), social link validation (FR-008) and the navigation predicate (FR-007).

## Manual validation (Windows 10 22H2 or 11, Ubuntu 22.04, macOS 13+)

Run `cargo tauri dev`, or install the CI artifact of the PR.

| # | Steps | Expected | Covers |
|---|-------|----------|--------|
| 1 | Start the launcher (warm start) and time until Home is usable; check `startup_ms` in the log | Home shown < 2 s in ≥ 9/10 runs; no white flash | SC-001, US1 |
| 2 | Click each sidebar entry | Section switches, active entry highlighted; Modpacks/Accounts show "bientôt disponible" placeholder; all text French | US1, FR-002/003/009 |
| 3 | Click each social link | System browser opens the link; launcher window unchanged | US2, FR-007, SC-002 |
| 4 | Drag a URL from the browser onto the window; press Ctrl/Cmd+click on a link | Nothing navigates inside the window | FR-007, SC-002 |
| 5 | Settings: change max memory, quit, restart | Value kept | US3, SC-003 |
| 6 | Settings: choose an empty folder on another drive, confirm | Progress shown; content moved; logs now in new folder; old folder empty/removed | FR-012 |
| 7 | Repeat 6 and kill the process during the copy; restart | Old folder intact and in use; notice "déplacement annulé" shown; partial copy removed | SC-008 |
| 8 | Choose a non-empty folder / a sub-folder of the current one / a read-only folder | Refused before copying, French message + code + copy button | FR-012, FR-010a |
| 9 | Settings → "Ouvrir le dossier des journaux" | File manager opens `<data dir>/logs`; log lines contain `~` instead of the home path | US4, FR-019, FR-018a |
| 10 | Minimize the launcher, start it again | Same window restored and focused within 1 s; one process | US5, SC-005 |
| 11 | Corrupt `settings.json` (write garbage), start | Launcher starts with defaults; `settings.json.corrupt-*` kept; warning in log | Edge case |
| 12 | Resize the window to its minimum | Sidebar and content remain usable | FR-021 |

## CI artifacts

Each PR uploads: Windows NSIS x64 installer, Linux `.deb` + AppImage (built on Ubuntu 22.04),
macOS universal `.dmg` (ad-hoc signed). Install each on a clean machine/VM of the minimum
supported version and repeat checks 1–3 (SC-006). Expected OS warnings: SmartScreen (Windows),
Gatekeeper (macOS) — unsigned builds (ADR-003).
