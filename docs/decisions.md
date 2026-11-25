# Decision log (ADR)

Format: context → decision → consequences. Add an entry for every structural choice.

## ADR-001 — Stack: Tauri 2 + React/TypeScript, Rust backend
- Context: UI with a strong visual identity, single developer, AI-agent-assisted development.
- Decision: Tauri 2 (system webview), React 19 + strict TS frontend, logic in Rust in a crate with no Tauri dependency.
- Consequences: lightweight binary; WebKitGTK risk on Linux (leaks on repeated webview creation/destruction, limited visual effects) → single window, Linux CI from day one. Rejected: Slint (niche DSL), Dioxus (unstable API), Iced (experimental), Electron (footprint).

## ADR-002 — Authentication: project-owned Azure client ID
- Decision: a dedicated Azure app "RAFFALE Launcher", personal accounts only, public client, scopes `XboxLive.signin offline_access`, approval requested through the Mojang form (aka.ms/mce-reviewappid).
- Consequences: until approval, development uses the `dev-offline` feature (debug only). Never another launcher's client ID.

## ADR-003 — No OS code signing at launch
- Decision: Windows unsigned (SmartScreen warning documented), macOS ad-hoc signed, not notarized (Gatekeeper procedure documented). Pipeline ready to sign as soon as secrets are added.
- Context: publisher = RAFFALE's French sole proprietorship (natural person) → individual Apple account under the legal name, Azure Artifact Signing not available; community mostly on Windows.
- Consequences: every unsigned Windows release starts from zero SmartScreen reputation. Tauri updater signing mandatory from the start.

## ADR-004 — Access control enforced server-side
- Decision: catalog and public files on static hosting; restricted packs and files in private storage, served by an AWS Lambda service that verifies identity through the Mojang sessionserver `join`/`hasJoined` protocol and issues short-lived presigned URLs.
- Reason: a public manifest cannot protect anything; hiding client-side is not access control.

## ADR-005 — Content integrity
- Decision: signed catalog (minisign/Ed25519, embedded public key); manifests referenced by SHA-256 from the catalog; every file verified by hash; download domain allowlist.

## ADR-006 — Language policy
- Context: single developer + AI agent; French-speaking community.
- Decision: English for all development artifacts (code, logs, error codes, docs, Spec Kit artifacts, commits); French only for player-facing text, kept in UI i18n resources and player-facing pages. Codified as constitution Principle IX.
- Consequences: the core returns stable English error codes, never French text; every user-visible string needs an i18n key; specs quote French only as verbatim UI copy.

## ADR-007 — Spec Kit 1.4.4 with the Claude skills integration
- Decision: project initialized with `specify init --here --integration claude` (Spec Kit v1.4.4); commands are `/speckit-*` skills under `.claude/skills/`.
- Consequences: deviations from the constitution are recorded in the plan template's "Complexity Tracking" section; Spec Kit upgrades re-run `specify init --here --force` and require a diff review of `.specify/`.

## To be decided
- Application `identifier`: _TBD_ (never changed afterwards).
- Manifest domain and hosting: GitHub Pages or S3/CloudFront — _TBD_.
- Launcher code license: _TBD_ (affects whether GPL code from Prism Launcher or HMCL can be reused for Forge/NeoForge).
