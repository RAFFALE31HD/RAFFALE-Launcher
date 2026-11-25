# 06 — Game launch

## /speckit-specify

The player clicks "Play" and the game starts with the active account, connecting directly to the modpack's server if there is one.

Requirements:
- Before launching, the launcher checks that the instance is complete and the account is valid (silent renewal if needed).
- The game starts with the chosen memory (global or per instance) and, if configured, connects automatically to the modpack's server.
- Option: close or minimize the launcher while the game runs, and reopen it when the game exits.
- A game console (live log) is accessible from the launcher.
- If the game crashes, the launcher detects it, shows a message and offers to open the crash report or copy the log.
- The same instance cannot be launched twice in parallel.

Acceptance criteria:
- The command line generated for each feature-04 case is tested against expected values (snapshot), without showing any token.
- A simulated crash (non-zero exit code) shows the crash message.

## /speckit-plan

- Build arguments from the merged version JSON: `arguments.jvm` / `arguments.game` (modern formats, with `rules`) and `minecraftArguments` (legacy formats). Substitute `${auth_player_name}`, `${auth_uuid}`, `${auth_access_token}`, `${version_type}`, `${natives_directory}`, `${classpath}`, etc.
- Auto-connect: `--quickPlayMultiplayer <address>` for versions that support it (verify the version that introduced it on minecraft.wiki), otherwise `--server` / `--port`.
- `user_type` = `msa`, `clientid` and `auth_xuid` filled in per the docs.
- Process: `tokio::process::Command`, no console on Windows (`CREATE_NO_WINDOW`, Win32 process creation flags), stdout/stderr streams relayed to the UI through events with a bounded buffer; the token never appears in launcher logs (argument masking).
- Launch through the instance's Mojang runtime `java`, never the one on `PATH`.
- Crash detection: exit code + presence of a recent `crash-reports/` entry.
- Default JVM arguments: `-Xmx` from settings, reasonable `-Xms`; no exotic GC flags by default (document with source if added).
- macOS: `-XstartOnFirstThread` if required by the version (check the rule in the version JSON).
