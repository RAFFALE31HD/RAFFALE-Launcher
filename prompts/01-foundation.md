# 01 — Application foundation

## /speckit-specify

Create the foundation of the RAFFALE Launcher: a desktop application that opens on Windows, Linux and macOS and shows a single window in RAFFALE's colors, with a sidebar (Home, Modpacks, Accounts, Settings) and a content area.

Requirements:
- The application starts in under 2 seconds on an average machine and shows a static home page (title, placeholder logo, links to RAFFALE's social networks: Twitch, YouTube, X, Discord, TikTok — configurable list).
- External links open in the system default browser, never inside the application.
- A Settings page lets the player choose the data directory and the maximum memory allocated to the game (default derived from the machine's RAM), and shows the launcher version.
- Settings persist across restarts.
- All end-user text is in French and stored in a resource file, never hard-coded in components. Everything else (code, logs, error codes) is in English.
- A diagnostic log (rotating files, English messages) lives in the data directory and can be opened from Settings to send it to support.
- Only one launcher instance can run at a time; starting the executable again brings the existing window to the foreground.

Out of scope: authentication, modpacks, game launch, automatic updates.

Acceptance criteria:
- CI produces an installable artifact for all three OSes on every PR.
- Clicking a social link opens the system browser; no in-app navigation to an external domain is possible.
- Change a setting, restart: the value is kept.

## /speckit-plan

- Cargo workspace at the root: `crates/launcher-core`, `src-tauri`. Frontend in `ui/` (pnpm, Vite, React 19, TS strict). Resolve the latest stable versions at plan time and record them.
- Typed IPC: generate TypeScript types from Rust (evaluate `tauri-specta` vs `ts-rs`, choose and justify). IPC errors carry a stable English `code` and `params`; the UI translates them.
- i18n: `i18next` + `react-i18next` (or an equivalent lightweight library), a single `fr` locale, typed English keys.
- Styling: Tailwind CSS or CSS Modules — choose and justify; no effects relying on window transparency.
- GitHub Actions CI: matrix `windows-latest`, the current Ubuntu LTS runner supported by the Tauri 2 Linux prerequisites (verify at plan time; do not default to an LTS nearing end of standard support), `macos-latest`; Linux dependencies per the Tauri 2 docs; Cargo and pnpm caches; unsigned artifacts.
- macOS: `bundle.macOS.signingIdentity = "-"`. Windows: NSIS, `installMode: currentUser`.
- Generate the updater key pair now (`tauri signer generate`); keep the private key out of the repository (CI secret + offline backup), public key in the config. The updater plugin is wired in feature 09.
