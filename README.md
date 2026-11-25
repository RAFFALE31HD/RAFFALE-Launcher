# RAFFALE Launcher

Contents:
- `CLAUDE.md`: standing instructions for Claude Code.
- `.specify/`: Spec Kit project files (Spec Kit CLI v1.4.4, Claude integration). The ratified constitution is `.specify/memory/constitution.md`.
- `.claude/skills/speckit-*`: Spec Kit commands, installed as Claude Code skills.
- `prompts/01…10-*.md`: for each feature, the input for `/speckit-specify` then for `/speckit-plan`.
- `docs/decisions.md`: decisions already made (keep it up to date).

Language: everything is in English except text shown to players, which is in French (constitution, Principle IX).

## 1. Prerequisites
- Git, stable Rust (`rustup`), Node.js LTS + pnpm, `uv` (for Spec Kit), Claude Code.
- Tauri 2 system dependencies per the "Prerequisites" page of the Tauri docs (WebView2 on Windows, WebKitGTK and related packages on Linux, Xcode Command Line Tools on macOS).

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
Spec Kit ≥ 1.x installs its commands as Claude Code skills named `/speckit-<command>`.

1. Constitution: ratified (v1.0.0). Amend only through `/speckit-constitution` with an English description of the change, e.g. `Amend Principle III: the encrypted-file TokenStore fallback MUST derive its key with Argon2id. Bump as MINOR.` Remove the generated Sync Impact Report comment before committing, and update `CLAUDE.md` if an operational rule changed.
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

## 4. Non-code actions to start in parallel now
- [ ] Create the Azure app "RAFFALE Launcher" (personal accounts only, "Allow public client flows" enabled) and submit the Mojang form `aka.ms/mce-reviewappid`. Approval takes a few days to a few weeks.
- [ ] Generate the updater key (`pnpm tauri signer generate`), store it in a password manager + GitHub secret. Backup kept by RAFFALE.
- [ ] Generate the catalog minisign key (`minisign -G`), same handling. It is a key distinct from the updater key.
- [ ] Choose the application `identifier` and the hosting domain.
- [ ] Choose the code license (see `docs/decisions.md`).
- [ ] Obtain the RAFFALE brand guidelines (logo, colors, fonts with licenses).
- [ ] Create a dedicated AWS account for the project (feature 07), with a budget alert.

## 5. Agent usage tips
- One feature = one branch = one fresh Claude Code session. Context stays clean and the constitution is re-read.
- Feed Spec Kit commands English input only; French belongs only in quoted UI copy.
- If the agent proposes a dependency version without having checked it, point it to rule 2 of `CLAUDE.md`.
- Features 04 (Forge/NeoForge) and 07 (restricted access) are the riskiest: split them into sub-features if `tasks.md` exceeds ~30 tasks.
