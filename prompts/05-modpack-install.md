# 05 — Modpack installation and updates

## /speckit-specify

The player installs a modpack in one click and receives the updates published by the team.

Requirements:
- "Install" creates an isolated instance (its own game directory: mods, configs, saves, screenshots) and places every manifest file in it, after installing the game and the loader (feature 04).
- When a new modpack version is published, the instance shows "Update available"; the update downloads only new or modified files and removes files dropped from the pack.
- World saves, screenshots, game options and files added by the player are never deleted.
- Configs modified by the player are not overwritten unless the pack forces it; in that case the player is warned.
- The player can enable or disable optional files (e.g. shaders) from the instance page.
- The player can open the instance folder and delete the instance.

Acceptance criteria:
- Upgrading a test pack from v1 to v2 (one mod added, one removed, one modified): the instance matches v2 exactly for managed files; player files stay intact.
- A world created in v1 still exists after the update.
- Disabling an optional mod removes it from the `mods` folder (or renames it per the chosen convention) and re-enabling it restores it without re-downloading when the cache allows it.

## /speckit-plan

- Per-instance state file `instance.json`: pack id, installed version, list of managed files with installed hash, state of optional files.
- Diff between installed state and target manifest → action plan (download, replace, delete, keep); the plan is computed then executed, and unit-tested without I/O.
- Configs: compare the current hash with the installed hash; different = modified by the player → keep unless `forceOverwrite`.
- Disabled optional files: `.disabled` rename (convention recognized by the loaders) rather than deletion.
- Content-addressed cache by hash (`cache/files/<sha512>`) to reuse a file across instances and versions; documented cleanup policy.
- Transaction: download everything into the cache first, then apply; if applying fails, the instance is marked "incomplete" and repair resumes.
