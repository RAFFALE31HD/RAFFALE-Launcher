# Feature Specification: Application Foundation

**Feature Branch**: `001-app-foundation`

**Created**: 2026-11-25

**Status**: Ready

**Input**: User description: "Create the foundation of the RAFFALE Launcher: a desktop application that opens on Windows, Linux and macOS and shows a single window in RAFFALE's colors, with a sidebar (Home, Modpacks, Accounts, Settings) and a content area. Requirements: fast startup with a static home page and configurable social links; external links open in the system browser; Settings page for data directory, maximum game memory and launcher version; settings persist; French end-user text in a resource file; rotating diagnostic log openable from Settings; single running instance. Out of scope: authentication, modpacks, game launch, automatic updates."

## Clarifications

### Session 2026-11-25

- Q: Which minimum OS versions are officially supported? → A: Windows 10 22H2 and Windows 11
  (x64; ARM64 on Windows 11), macOS 13 Ventura or later (Intel and Apple Silicon), Linux
  distributions shipping WebKitGTK 4.1 (Ubuntu 22.04+, Debian 12+, Fedora 39+).
- Q: Must diagnostic logs hide personal data? → A: Yes — the user's home directory is replaced by
  a placeholder in every log line; secrets remain excluded (FR-018); no other redaction.
- Q: How does the memory setting behave on low-RAM machines? → A: 4 GiB RAM is the supported
  minimum; below it the launcher still runs, shows a French warning in Settings, and reserves
  1 GiB (instead of 2 GiB) for the operating system.
- Q: Where does the social links list come from? → A: A team-maintained configuration bundled
  with the launcher (changes ship with a release); it moves to the signed online feed in
  feature 08. Players cannot edit it. No network access in this feature.
- Q: Do player-facing error messages show the error code? → A: Yes — the French message comes
  first, with the stable error code shown discreetly below it and a button to copy the code.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Open the launcher and find my way around (Priority: P1)

A player installs and starts the RAFFALE Launcher. A single window opens quickly, branded with
RAFFALE's colors, showing a sidebar with four sections (Home, Modpacks, Accounts, Settings) and a
content area. The Home section is shown by default with a title, a placeholder logo and links to
RAFFALE's social networks. Every text the player reads is in French.

**Why this priority**: This is the shell every later feature plugs into. Without a window that
opens reliably on all three operating systems, nothing else can be delivered or tested.

**Independent Test**: Install the build on Windows, Linux and macOS, start it, and verify the
window appears with the Home page displayed and that each sidebar entry switches the content area.

**Acceptance Scenarios**:

1. **Given** the launcher is installed and not running, **When** the player starts it, **Then** a
   single window opens showing the Home page within the startup time target (SC-001).
2. **Given** the launcher is open, **When** the player selects Modpacks, Accounts or Settings in
   the sidebar, **Then** the content area shows that section and the sidebar highlights it.
3. **Given** the launcher is open on Modpacks or Accounts, **When** the section loads, **Then** a
   French placeholder message states that the section is coming soon.
4. **Given** any screen of the launcher, **When** the player reads the interface, **Then** every
   visible text is in French.

---

### User Story 2 - Follow RAFFALE on social networks (Priority: P1)

From the Home page, the player clicks a link to one of RAFFALE's social networks (Twitch,
YouTube, X, Discord, TikTok). The link opens in the player's usual web browser; the launcher
itself never displays external web content.

**Why this priority**: It is the only player-facing value of this first release, and it proves
the security rule that the launcher window never navigates to external sites.

**Independent Test**: Click each social link and verify the system default browser opens the
expected address while the launcher window stays on the Home page.

**Acceptance Scenarios**:

1. **Given** the Home page is displayed, **When** the player clicks a social network link,
   **Then** the system default browser opens that link and the launcher window content does not
   change.
2. **Given** the launcher window, **When** any attempt is made to navigate the window itself to
   an external address (link, redirect, dropped URL, new-window request), **Then** the navigation
   is blocked.
3. **Given** the team changes the bundled list of social links (adds, removes or reorders an
   entry), **When** a launcher built with that configuration starts, **Then** the Home page shows
   the updated list without any change to the launcher's screens.

---

### User Story 3 - Adjust my settings and keep them (Priority: P2)

The player opens Settings to choose where the launcher stores its data and how much memory the
game may use at most. They also see which launcher version they are running. Their choices are
kept after closing and reopening the launcher.

**Why this priority**: Both settings are needed by later features (installation and launch), and
the version display is needed for support, but the launcher is usable without changing them.

**Independent Test**: Change the memory value and the data directory, restart the launcher, and
verify both values are still applied.

**Acceptance Scenarios**:

1. **Given** a first start, **When** the player opens Settings, **Then** the maximum memory shows
   a default derived from the machine's total memory, the data directory shows the default
   location, and the launcher version is displayed.
2. **Given** Settings is open, **When** the player changes the maximum memory and restarts the
   launcher, **Then** the new value is shown and applied.
3. **Given** Settings is open, **When** the player chooses a new, empty, writable data directory
   and confirms, **Then** the existing content is moved there with visible progress, the old
   directory no longer holds it, and the launcher uses the new directory from then on (FR-012).
4. **Given** a data directory move is in progress, **When** it fails (disk full, device removed,
   launcher closed), **Then** on the next start the old directory is complete and still in use,
   and the player is told the move did not happen.
5. **Given** Settings is open, **When** the player chooses a directory that is not writable,
   **Then** the change is refused with a French message explaining what to do, and the previous
   directory remains in use.

---

### User Story 4 - Send diagnostics to support (Priority: P3)

When something goes wrong, support asks the player for the launcher's log. From Settings, the
player opens the log location in their file manager and attaches the files to their message.

**Why this priority**: Needed for support from the first public build, but it does not affect
normal use.

**Independent Test**: Use the launcher, click the "open logs" action in Settings, and verify the
file manager opens the folder containing the current log file.

**Acceptance Scenarios**:

1. **Given** the launcher has run at least once, **When** the player clicks the open-logs action
   in Settings, **Then** the system file manager opens the folder containing the log files.
2. **Given** the launcher has been used over many sessions, **When** the log folder is inspected,
   **Then** older log files have been rotated and the total size stays within the defined limit.

---

### User Story 5 - Start the launcher twice by mistake (Priority: P3)

A player who already has the launcher open (possibly minimized or behind other windows) starts it
again from a shortcut. Instead of a second copy, the existing window comes to the foreground.

**Why this priority**: Prevents conflicting writes to settings and future installations; low
visibility but essential for later features.

**Independent Test**: Start the launcher, minimize it, start it again, and verify that only one
process is running and its window is restored and focused.

**Acceptance Scenarios**:

1. **Given** the launcher is running and minimized, **When** the player starts it again, **Then**
   no second window appears and the existing window is restored and brought to the foreground.

---

### Edge Cases

- The settings file is missing, unreadable or corrupted: the launcher starts with default values,
  records a warning in the diagnostic log, and does not crash.
- The saved data directory no longer exists or has become unwritable (removed USB drive, changed
  permissions): the launcher tells the player in French and offers to choose another directory or
  return to the default location. While the data directory is unavailable, diagnostic logs are
  written to the default location's `logs/` folder so the incident remains traceable.
- The player picks a new data directory on another drive with too little free space, inside the
  current data directory, or that already contains unrelated files: the move is refused before
  anything is copied, with a French message explaining why.
- The launcher is closed or crashes during a data directory move: the next start detects the
  unfinished move, keeps the old directory, and removes the partial copy.
- The machine has very little memory: below 4 GiB RAM, Settings shows a warning and the range
  shrinks per FR-013 (e.g. 3 GiB RAM → 1–2 GiB, default 2 GiB; 2 GiB RAM → fixed 1 GiB); the
  player cannot select a value outside the range.
- A saved memory value is outside the current range (RAM changed, settings copied from another
  machine): it is clamped to the range on load and a warning is logged.
- The log folder cannot be written: the launcher keeps working without file logging and does not
  show repeated errors.
- The system has no default browser configured: clicking a social link shows a French message
  with the address so the player can copy it.
- A social link entry in the configuration is malformed or points to a non-HTTPS address: the
  entry is ignored and a warning is logged.
- The window is resized to a very small size: the window enforces a minimum size that keeps the
  sidebar and content area usable.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The launcher MUST run on Windows, Linux and macOS and display a single main window
  composed of a sidebar and a content area.
- **FR-001a**: Supported platforms are: Windows 10 22H2 and Windows 11 (x64; ARM64 on Windows
  11 through x64 emulation until native ARM64 builds ship in feature 09); macOS 13 or later on Intel and Apple Silicon; Linux distributions providing WebKitGTK 4.1
  (reference: Ubuntu 22.04+, Debian 12+, Fedora 39+). On an older system the launcher is not
  guaranteed to start and no support is provided.
- **FR-002**: The sidebar MUST offer exactly four sections in this order: Home, Modpacks,
  Accounts, Settings; Home MUST be shown at startup.
- **FR-003**: The Modpacks and Accounts sections MUST display a placeholder stating they are
  coming soon; they MUST NOT expose any non-functional control.
- **FR-004**: The window MUST use RAFFALE's colors through a single, replaceable set of visual
  values so that the final brand identity (feature 08) can be applied without restructuring
  screens. A placeholder palette and logo are acceptable for this feature.
- **FR-005**: The Home page MUST display a title, a placeholder logo and the list of RAFFALE's
  social network links (initially Twitch, YouTube, X, Discord, TikTok).
- **FR-006**: The list of social links (label, address, order) MUST come from a configuration
  file maintained by the RAFFALE team and bundled with the launcher, not from the screen
  definitions; adding, removing or reordering an entry MUST NOT require changes to any screen.
  Players MUST NOT be able to edit this list. The launcher MUST NOT perform any network access in
  this feature.
- **FR-007**: Every external link MUST open in the system default browser. The launcher window
  MUST NOT navigate to, frame, or open any external address, whatever the trigger.
- **FR-008**: A social link address MUST be accepted only if it is an HTTPS URL whose host is one
  of the allowed social domains or a subdomain of one (`twitch.tv`, `youtube.com`, `x.com`,
  `discord.gg`, `discord.com`, `tiktok.com`), with no embedded credentials and no explicit port;
  any other entry MUST be ignored and logged. The same check MUST be repeated immediately before
  opening a link (constitution, Principle III: external links use a domain allowlist). Adding a
  domain is a code change.
- **FR-009**: Every text displayed to the player MUST be in French and come from a single
  resource catalog; no displayed text may be embedded directly in screen definitions. All other
  text (log messages, error identifiers) MUST be in English.
- **FR-010**: Errors shown to the player MUST say what happened and what to do next, in French,
  and be backed by a stable error identifier that is recorded in the diagnostic log.
- **FR-010a**: Every player-facing error MUST also display its stable error identifier in a
  discreet, secondary style below the French message, with an action that copies only that
  identifier to the clipboard.
- **FR-011**: The Settings section MUST let the player choose the data directory, set the maximum
  game memory, and MUST display the launcher version.
- **FR-012**: When the player changes the data directory, the launcher MUST ask for confirmation,
  then move the existing content to the new directory: every item is copied, verified identical,
  and only then removed from the old directory. Progress MUST be shown. If the move fails or is
  interrupted at any point, the old directory MUST remain complete and in use, the new location
  MUST NOT be adopted, and the player MUST see a French message explaining what to do. The new
  directory MUST be refused if it is the current directory, located inside it (or contains it),
  an existing non-empty folder, not writable, or lacks free space for the content plus a safety
  margin.
- **FR-013**: The memory bounds MUST be derived from the machine's total physical memory (RAM),
  with all values rounded down to a multiple of 512 MiB:
  - OS reserve = 2 GiB when RAM ≥ 4 GiB, otherwise 1 GiB.
  - Selectable range = 1 GiB to (RAM − OS reserve), in 512 MiB steps. If RAM − OS reserve is
    below 1 GiB, the value is fixed at 1 GiB.
  - Default = 25 % of RAM, kept between 2 GiB and 8 GiB, then capped to the top of the range.
- **FR-014**: When RAM is below 4 GiB (the supported minimum), Settings MUST display a permanent
  French warning that the machine is below the recommended configuration; the launcher MUST NOT
  block use.
- **FR-015**: All settings MUST persist across restarts and MUST be stored in a fixed per-user
  location independent of the chosen data directory.
- **FR-016**: A setting change MUST be validated before being saved; an invalid value MUST be
  refused with a French message and the previous value kept.
- **FR-017**: The launcher MUST write a diagnostic log, in English, inside the data directory,
  rotated by size and age so that its total footprint stays bounded (see Assumptions).
- **FR-018**: The diagnostic log MUST NOT contain secrets (tokens, keys, passwords).
- **FR-018a**: Every occurrence of the user's home directory path in the diagnostic log MUST be
  replaced by a fixed placeholder (e.g. `~`), so that the operating-system username never appears
  in log files; paths below the home directory are kept in relative form for diagnosis.
- **FR-019**: The Settings section MUST provide an action that opens the log folder in the system
  file manager.
- **FR-020**: Only one instance of the launcher MAY run per user session; starting it again MUST
  restore (if minimized) and focus the existing window, and the second start MUST exit without
  side effects.
- **FR-021**: The window MUST be resizable and MUST enforce a minimum size that keeps all sections
  usable.
- **FR-022**: Every pull request MUST produce an installable package for Windows, Linux and macOS
  through the continuous integration pipeline.

### Key Entities *(include if feature involves data)*

- **Settings**: the player's preferences — data directory location, maximum game memory; carries
  a format version so later releases can migrate it. Stored per user, outside the data directory.
- **Social link**: a team-maintained entry — network identifier, displayed label (French resource
  key), HTTPS address, display order.
- **Diagnostic log file**: a time-ordered English record of launcher events and errors with their
  stable error identifiers; rotated and size-bounded; stored in the data directory.
- **Data directory**: the folder where the launcher stores its working data (logs now; instances,
  game files and caches in later features).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: On the reference machine (see Assumptions), the Home page is visible and usable in
  under 2 seconds after the launcher is started, in at least 9 out of 10 warm starts.
- **SC-002**: 100 % of social links open in the system browser, and 0 attempts to load an external
  address inside the launcher window succeed, across all three operating systems.
- **SC-003**: 100 % of setting changes are still in effect after a restart.
- **SC-004**: 100 % of player-visible texts come from the French resource catalog (verified by an
  automated check that finds no displayed literal outside it).
- **SC-005**: Starting the launcher a second time never results in two running instances, and the
  existing window is in the foreground within 1 second.
- **SC-006**: Every pull request yields an installable package for each of the three operating
  systems; a player can install and open the launcher from it without extra software.
- **SC-007**: After 30 days of daily use, the log folder never exceeds its defined size limit.
- **SC-008**: In 100 % of interrupted or failed data directory moves, the player keeps a complete,
  working data directory and loses no content.
- **SC-009**: An automated check of log files produced during a full test session finds 0
  occurrences of the user's home directory path or operating-system username.

## Assumptions

- **Reference machine** for SC-001: 4-core x64 CPU from the last 6 years, 8 GiB RAM, SSD; "warm
  start" means the launcher has been started at least once since the operating system booted.
- **Default data directory**: the operating system's standard per-user application data location
  for "RAFFALE Launcher".
- **Social links configuration**: see FR-006; remote, update-free editing arrives with the signed
  news feed in feature 08.
- **Log rotation**: a new file per day or when a file reaches 10 MiB, keeping at most 7 files
  (≈ 70 MiB total ceiling); the player opens the folder and attaches files manually (no upload
  from the launcher).
- **Settings take effect** immediately; a data directory change takes effect once its move has
  completed (the launcher may ask the player to restart to finish switching).
- **Data directory move safety margin**: free space at the destination must be at least the
  content size plus 10 % (minimum 100 MiB).
- **Brand identity** (final logo, colors, fonts) is not yet available; a placeholder palette and
  logo are used and replaced in feature 08.
- **Installable packages** produced by CI are unsigned (constitution, Principle VII; ADR-003); OS
  warnings at install time are expected and documented later in feature 09.
- **Accessibility** beyond basic usability (full keyboard navigation, WCAG 2.2 AA contrast) is
  delivered in feature 08.
- **Out of scope**: authentication, modpacks, game launch, automatic updates, language selection
  (French only), remote configuration.
