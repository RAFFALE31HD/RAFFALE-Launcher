# RAFFALE Launcher

Contents:
- `CLAUDE.md`: standing instructions for Claude Code.
- `.specify/`: Spec Kit project files (Spec Kit CLI v1.4.4, Claude integration). The ratified constitution is `.specify/memory/constitution.md`.
- `.claude/skills/speckit-*`: Spec Kit commands, installed as Claude Code skills.
- `.agents/skills/speckit-*`: Spec Kit skills for Codex.
- `prompts/01…10-*.md`: for each feature, the input for `/speckit-specify` then for `/speckit-plan`.
- `docs/decisions.md`: decisions already made (keep it up to date).
- `docs/project-context.md`: product scope, constraints, and collaboration context.

Language: everything is in English except text shown to players, which is in French (constitution, Principle IX).

## 1. Prerequisites
- Git, Rust stable via `rustup` (≥ 1.90, pinned by `rust-toolchain.toml`), Node.js 26 LTS, pnpm 12.23.0, `uv` (for Spec Kit), Claude Code.
- Tauri 2 system dependencies per the "Prerequisites" page of the Tauri docs (WebView2 on Windows, WebKitGTK 4.1 and related packages on Linux, Xcode Command Line Tools on macOS). Debian/Ubuntu: `libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`.
- Cargo tools, versions pinned in `specs/001-app-foundation/research.md`:
  ```bash
  cargo install tauri-cli --version 2.12.6 --locked
  cargo install cargo-nextest --version 0.9.152 --locked
  pnpm -C ui install
  ```

## Development commands
```bash
cargo tauri dev                       # full application (starts the Vite dev server in ui/)
pnpm -C ui dev                        # frontend only, in a browser (IPC calls fail outside Tauri)
cargo tauri build --bundles deb       # local installable package (nsis / dmg on their OS)
cargo nextest run --workspace         # Rust tests; also regenerates ui/src/ipc/generated (ts-rs)
pnpm -C ui typecheck && pnpm -C ui lint && pnpm -C ui test
```
Validation scenarios: `specs/001-app-foundation/quickstart.md`.

## 2. Spec Kit setup
Already done in this repository:
```bash
uv tool install specify-cli --from git+https://github.com/github/spec-kit.git@v1.4.4
specify init --here --integration claude
specify check
```
Upgrading Spec Kit later:
```bash
uv tool upgrade specify-cli          # or reinstall from the latest tag
specify init --here --force --integration claude   # refreshes .specify/ templates and skills
```
`--force` keeps an existing `.specify/memory/constitution.md` (verified with v1.4.4) but overwrites templates and scripts — commit first and diff `.specify/` and `.claude/skills/` after a refresh. Initialize git (`git init`) before starting feature 01: Spec Kit creates one branch per feature.

## 3. Workflow
In Codex CLI or the IDE extension, open this repository and run `/skills` to list available skills or type `$speckit-` in the composer to select one. In the ChatGPT desktop app, open **Skills** in the sidebar. Restart Codex if newly added skills do not appear. See the [Codex skills guide](https://learn.chatgpt.com/docs/build-skills).

The workflow below uses Claude Code's `/speckit-<command>` syntax. In Codex, select the corresponding `$speckit-<command>` skill.

1. Constitution: ratified (v1.0.2). Amend only through `/speckit-constitution` with an English description of the change, e.g. `Amend Principle III: the encrypted-file TokenStore fallback MUST derive its key with Argon2id. Bump as MINOR.` Remove the generated Sync Impact Report comment before committing, and update `CLAUDE.md` if an operational rule changed.
2. For each feature, in this order: **01 → 02 → 03 → 10 → 04 → 05 → 06 → 07 → 08 → 09**.
   - `/speckit-specify` + the "specify" section of the file.
   - `/speckit-clarify`: answer the questions instead of letting the agent assume.
   - `/speckit-plan` + the "plan" section of the file.
   - `/speckit-checklist` (optional): requirements quality checklist.
   - `/speckit-tasks`
   - `/speckit-analyze`: mandatory before implementing (spec/plan/constitution consistency).
   - `/speckit-implement`
   - `/speckit-converge` (optional): compares the code with spec/plan/tasks and appends any unbuilt work to `tasks.md`; re-run `/speckit-implement` afterwards.
   - Human review of the PR, tests on at least Windows and Linux, merge.
3. After each feature, update `docs/decisions.md` if a structural choice was made.

Why 10 before 04: the publishing tool generates the test manifests that features 04 and 05 need.

### Microsoft sign-in

For local use, set `RAFFALE_MSA_CLIENT_ID` in the environment before starting the launcher.
The bundle job injects the value from the repository Actions variable of the same name.
Use RAFFALE's own public desktop application registration. The launcher stores refresh
credentials in the operating system credential store. Linux needs a Secret Service provider
on the current desktop session for persistent sign-in.

The automated suite uses loopback provider fixtures. Real sign-in requires the RAFFALE
registration and Mojang approval. Follow the [account validation guide](specs/002-microsoft-account-auth/quickstart.md).

### Public modpack catalog

The launcher verifies the public catalog with the build-time Minisign public key supplied through
`RAFFALE_CATALOG_PUBLIC_KEY`. The bundle job reads the identically named repository variable.
Fixture tests run with their own public key through the core's isolated loopback transport.

See the [publication contract](specs/003-catalog-manifests/contracts/publication.md),
[catalog schema](schemas/catalog.schema.json) and [manifest schema](schemas/manifest.schema.json).

## 4. Non-code actions to start in parallel now
- [ ] Create the Azure app "RAFFALE Launcher" (personal accounts only, "Allow public client flows" enabled) and complete the [Mojang application review](https://aka.ms/mce-reviewappid).
- [ ] Generate the updater key (`cargo tauri signer generate`), record its public-key fingerprint in `docs/release-keys.md`,, store it in a password manager + GitHub secret. Backup kept by RAFFALE.
- [ ] Generate the catalog minisign key (`minisign -G`), same handling. It is a key distinct from the updater key.
- [x] Choose the application `identifier` (`fr.raffale.launcher`, ADR-008). Hosting domain: still open.
- [ ] Choose the code license (see `docs/decisions.md`).
- [ ] Obtain the RAFFALE brand guidelines (logo, colors, fonts with licenses).
- [ ] Create a dedicated AWS account for the project (feature 07), with a budget alert.

## 5. Agent usage tips
- One feature = one branch = one fresh Claude Code session. Context stays clean and the constitution is re-read.
- Feed Spec Kit commands English input only; French belongs only in quoted UI copy.
- If the agent proposes a dependency version without having checked it, point it to rule 2 of `CLAUDE.md`.
- Features 04 (Forge/NeoForge) and 07 (restricted access) are the riskiest: split them into sub-features if `tasks.md` exceeds ~30 tasks.
