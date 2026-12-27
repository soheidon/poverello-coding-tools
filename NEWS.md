## v0.29.3 — 2026-12-28

### Antigravity Permission Resolution & Target Pinning
- Resolves multi-root Antigravity project config ambiguity by preferring the single config where the target workspace is the primary folder (the first resolvable folder URI in `projectResources.resources`, skipping non-folder entries). Preserves single-root priority and fails closed with candidate names and actionable guidance when multiple configs share the same primary folder or none use the workspace as primary.
- Pins enabled workspaces to their saved `antigravity_project_file` and `antigravity_project_id` across re-enables and Autocode verification, failing closed without modifying other configs if the pinned file is missing, its ID changes, or it no longer contains the workspace.
- Fails closed without modifying configs or the store when enabled plan permission records exist for a workspace whose saved workspace state is missing.

## v0.29.2 — 2026-12-24

### macOS Apple Silicon Support (macOS-only Release)
- Adds initial Apple Silicon (`aarch64-apple-darwin`) build and packaging support via `gui/src-tauri/tauri.macos.conf.json` (`app` and `dmg` bundles, macOS 14.0+, `createUpdaterArtifacts: true`, overlay title bar, Win32 `koffi` resources excluded).
- Moves `tauri-plugin-updater` to shared dependencies and adds non-Windows `rfd` dependency support in `gui/src-tauri/Cargo.toml`, with macOS-specific guards and UI adjustments across `lib.rs`, `paths.rs`, `cli_tools/`, `process_runner.rs`, `TitleBar.tsx`, and related components.
- Adds cross-platform Python Codex review dispatcher and CAS helper scripts (`codex_review_dispatcher.py` across the three Codex workflow skills, `plan_cas_helper.py`, and `scripts/test_macos_codex_scripts.py`).
- Adds `.github/workflows/ci-macos.yml` for macOS CI verification and `.github/workflows/release.yml` for signed macOS Apple Silicon release/updater artifact publishing (`darwin-aarch64`).
- Note: No Windows installer is published for `v0.29.2`; Windows remains unchanged from `v0.29.1`. Apple Developer signing/notarization is not configured, so macOS Gatekeeper may require allowing the app on first launch.

## v0.29.1 — 2026-12-23

### Codex Autocode Schema v6 & Parity Fixes
- Updates `codex_review_settings.rs` to load, validate, and save `pov-review-settings.json` `schema_version: 6` (migrating v1–v5 to v6) and preserve `stage_routing` alongside `slots`, `active_plan_repo_path`, and `workflow_role_assignments`.
- Updates all three `codex-review-dispatcher.ps1` copies (`pov-build-review`, `pov-full-cycle`, `pov-plan-only`) to accept `schema_version` 4, 5, and 6 and reject unsupported versions.
- Fixes `CodexAutocodePanel` to save `schema_version: 6`, display `reviewError`, `reviewSuccessMessage`, and `unconfirmed_migration` banners, wire `onActivePlanContextChanged`, and add a Codex Rules & Skills status summary (`AGENTS.md` state and Skills `Installed/Total` count) with a link to Settings without attaching AgentOpt.
- Updates `AutocodeStageMatrix` Adaptive preset to use `codex_cli` models on the Codex surface and match the `Neon` / `6 Luna` Medium + `antigravity_session` layout on the Antigravity surface.
- Removes the `表示候補の設定` (`onOpenDisplayCandidates`) link from `CodexAutocodePanel`.

### Settings Navigation & Display Candidates
- Adds a `surface` prop to `AutocodeDisplayCandidatesCard` so `Antigravity (現在のセッション)` is hidden on the Codex settings tab and `Codex (現在のセッション)` is hidden on the Antigravity settings tab.
- Splits the display candidates card heading by surface (`Antigravity Autocode の表示候補` / `Codex Autocode の表示候補`, with matching English titles).
- Renames the Settings sidebar labels `Antigravity Skills & Rules` → `Antigravity Autocode` and `Codex Skills & Rules` → `Codex Autocode` across all 8 languages.

## v0.29.0 — 2026-12-23

### Per-Stage Autocode Routing & Execution Wiring
- Adds a unified 4-column **Autocode Stage Routing** matrix (`AutocodeStageMatrix`) shared by **Antigravity Autocode** and **Codex Autocode** covering all 8 stages (`plan_create`, `plan_review`, `plan_revise`, `plan_rereview`, `implement`, `impl_review`, `impl_revise`, `impl_rereview`) with independent per-row executor, model, and reasoning effort settings.
- Adds **OFF** as the leftmost executor button (hiding row controls while keeping alignment and restoring the prior valid assignment on re-enable) and an **Adaptive | Custom** header toggle (applying the recommended v0.29.0 preset while preserving custom routing).
- Adds a **Current Session (`現在`)** executor option toggleable in Settings with inline/popover guidance explaining its tradeoff against per-stage CLI switching (`agy` / `codex exec`).
- Replaces legacy duplicate role/reviewer controls in `PlanFileManagerCard`, `ExternalReviewCard`, and `CodexAutocodePanel` with the unified matrix.

### Model Catalog & Display Candidates
- Adds **Autocode Display Candidates** (`autocode-display-candidates.json`) under **Settings > Antigravity Skills & Rules** and **Settings > Codex Skills & Rules** (removed from `CLI Tools`), preserving in-use assignments with an `In use` badge when hidden.
- Syncs Codex CLI reviewer models in `model_catalog.json` with the live `models_cache.json` `visibility: list` lineup (9 models, adding `ultra` reasoning effort where supported) and defaults display to `GPT-6.3 Astra`, `GPT-6.2 Sol`, `GPT-6.1 Terra`, and `GPT-6 Luna`.
- Groups Antigravity CLI models (`agy models`) defaulting to `Neon`, `Carbon`, `Helium`, and `Hydrogen` as horizontal buttons, shortens DeepSeek buttons to `flash` / `pro0813`, and removes `Gemini CLI` from the UI candidate list.

### Migration, Diagnostics & Workflow Dispatch
- Adds `autocode_stages.rs` with a coordinated two-file v0.28.9 → v0.29.0 migration (`pov-reviewer-policy.json` v6 → v7 and `pov-review-settings.json` v5 → v6) using verified backups, staged writes, `migration-journal-v029.json`, automatic rollback on second-file failure, and startup crash recovery. Maps legacy `codex` without an explicit CLI model in `pov-review-settings.json` v5 to `codex_session`.
- Adds `orchestrator/adapters/antigravity_cli.rs` (using `-p=<prompt>` and omitting `--disable-slash-commands` in `--mode plan`, recording `unverified` when `agy` JSON omits model/effort) and `dispatch_autocode_stage` with recursion guard (`POVERELLO_STAGE_EXECUTION_DEPTH`), `codex exec` banner verification, and redacted diagnostics logging.
- Updates `pov-plan-only`, `pov-build-review`, and `pov-full-cycle` workflow skills to read `stage_routing.stages.<stage_id>` without altering Nerf, Gateway, Ollama, Pricing, or MCP compatibility names.

### 3P Gateway — Kimi K3.2 Flash
- Adds **Kimi K3.2 Flash** (`k3.2-flash`, `thinking_only`, efforts `low`/`high`/`max`, default `high`, 1M context) to **Kimi Code** (`kimi-code`).
- Pre-defines **Kimi K3.2 Flash** (`kimi-k3.2-flash`, `thinking_only`, 5 efforts, default `max`, 1M context) and its official PAYG USD pricing (`$0.30` / `$1.20` / `$0.006` cache read; cache write noted separately) while keeping it excluded from active `kimi.modelIds` and rejecting pre-GA Messages API dispatch until official GA support.
- Enforces HTTP 400 rejection before transforms when disabling thinking or passing invalid effort on `k3.2-flash`, while preserving unrelated `output_config` fields and message history thinking blocks.

## v0.28.9 — 2026-12-23

### Gateway Models & Pricing (2026-12-23)
- Updates the Gateway model catalog, reasoning effort rules, and Settings > General pricing table to the 2026-12-23 baseline (`DeepSeek-V4.1-Flash-1214`, `glm-5.4` thinking-only, `MiniMax-M4` / `MiniMax-M4-Highspeed`, Kimi K3.1 official USD pricing, OpenRouter additions/updates including `anthropic/claude-opus-5.6`, `anthropic/claude-sonnet-5.6`, `anthropic/claude-fable-5.2`, `deepseek/deepseek-v4.1-flash-1214`, `z-ai/glm-5.4`, `tencent/hy4-flash`, `inclusionai/ling-3.2-*`, `google/gemini-4-carbon`, `google/gemini-4-neon`, `google/gemini-helium`, `stepfun/step-5`, `openai/gpt-6.3-astra`, and `~openai/gpt-astra-latest`).
- Adds Anthropic Direct `claude-opus-5-6` and `claude-sonnet-5-6` (keeping `5-5` unchanged) with official pricing and thinking/effort metadata (`low`–`max`, default `medium`).
- Filters `OpenRouterModelSelector` to visible catalog `modelIds` in catalog order while preserving legacy model definitions for saved configurations.
- Fixes `ModelPricingAccordion` GLM lookup using `zai:` prefixed keys and updates pricing dates across all 8 languages.

### MCP Plan & Settings UI
- Decouples MCP Plan dashboard visibility from Claude Gateway visibility flags using per-target `mcp.targets.<key>.hidden` settings with independent checkboxes in `MCP Plan` detailed settings.
- Orders `Anthropic` before `OpenRouter` in `MCP Plan` detailed settings and aligns the OpenRouter visibility checkbox in the header row with the other providers.
- Renames the Settings sidebar label `Claude Desktop` to `Claude Gateway` across all 8 languages.

### Antigravity Autocode
- Prioritizes a unique single-root Antigravity project config match over multi-root containment matches (while keeping Fail-Closed checks and adding diagnostic labels on true conflicts) and removes the duplicate error banner on permission toggle failure.

## v0.28.8 — 2026-12-18

### Antigravity Autocode Permission Mode & Hook Diagnostics
- Adds per-plan-file permission mode switching (Normal / Turbo) in Antigravity Autocode with workspace-scoped permission management, previous-state preservation/restoration, and pre-run verification.
- Adds Hook conflict scanning (detecting `PreToolUse` hooks that prompt for approval across tools) independently from the permission preset state and surfaces conflict status in the toggle tooltip.

### CLI Tools & Node.js Environment
- Adds DeepSeek Harness API key and environment variable configuration (`save_dsh_api_key`) directly in the CLI Tools card.
- Adds confirmed Node.js & npm uninstall support (`run_node_npm_uninstall`) and synchronizes the modular `cli-tools` implementation.
- Improves Antigravity CLI (`agy.exe`) PATH discovery with bounded traversal and installation support.

## v0.28.7 — 2026-12-11

### Gateway API Settings Modularization
- Splits Gateway API settings into focused frontend and Tauri modules to support copy-based porting, with the existing settings behavior and test coverage preserved.

### CLI Installation and Reliability
- Adds a confirmed Windows installation flow for Antigravity CLI using Google's official installer and its fixed default installation path.
- Resolves Antigravity CLI from that default path first, then falls back to `agy.exe` on the process PATH and displays the selected source.
- Extends DeepSeek Harness CLI install and update operations to a bounded 10-minute timeout, shows indeterminate progress, preserves safe recheck for unknown outcomes, and reports the configured npm debug-log directory when available.

## v0.28.6 — 2026-12-09

### Model Pricing & China Holiday Calendar
- Adds the official 2027 Chinese public holidays (29 days) and make-up workdays (5 days) per the State Council notice (`国办发明电〔2026〕10号`, published 2026-11-05), resolving the December 2026 "2027 Chinese holiday data is not yet bundled" warning and enabling accurate DeepSeek peak/valley pricing for 2027.

### CLI Tools Modularization
- Refactors CLI settings into self-contained `gui/src/features/cli-tools/` and `gui/src-tauri/src/cli_tools/` modules with isolated `host.rs`, `client.ts`, and `i18n.ts` adapters, tool selection props (`enabledTools`, `showNodePrerequisites`), `REQUIRED_CLI_TOOLS_I18N_KEYS`, and `PORTING.md` for copy-based porting to other apps.

## v0.28.5 — 2026-12-07

### Antigravity CLI In-App Update
- Adds a card-level **Update** button (`btn-primary`) to the **Antigravity CLI** card when an update is available, aligned with Codex CLI and DeepSeek Harness.
- Adds the `update_antigravity_cli` Tauri command to run `agy.exe update` with fixed-path validation, exclusive execution locking, pre-flight cache/generation verification, bounded output/timeout handling, and post-update status recheck.

### Node.js & npm Environment
- Fixes `npm@latest` update check failures (`npm metadata JSON is missing 'version'.`) when `npm view npm@latest --json` (e.g., npm v12+) returns a single-element JSON array instead of a top-level object, while preserving fail-closed rejection for malformed arrays and missing `engines.node`.

## v0.28.4 — 2026-12-05

### Antigravity CLI Support
- Adds **Antigravity CLI** (`agy`) management to the unified Stable release (replacing the legacy Gemini CLI card and removing development-channel-only restrictions).
- Displays installed version, checks for latest updates, verifies Windows Credential Manager (`gemini:antigravity`) credential presence with Codex-aligned 3-state auth badges (`Authenticated` / `Not authenticated` / `Unknown`), and launches interactive CLI login/re-auth after confirmation.
- Updates **Antigravity Autocode** and **Codex Autocode** plan lifecycle, CAS transactions, checkpoint resumption, reviewer policy validation, `pov-direct` management, and `wt-agent-hooks` global hook diagnostics.

### Node.js & npm Environment Management
- Unifies **Node.js & npm Environment** updates into a single header workflow: checks both Node.js (`OpenJS.NodeJS.LTS` via WinGet) and `npm@latest` (with `semver` `engines.node` compatibility gating), supports confirmed install and upgrade execution with UAC/PATH restart notices, and falls back to the official download page when WinGet is unavailable or an existing install is unmanaged.
- Streamlines CLI tool cards by removing redundant timestamp and `npm:` footer lines and updating the Node.js prerequisites description to reference Antigravity.

### Diagnostics & Localization
- Adds WebView2 startup diagnostics and updates the model catalog, pricing, and 8-language localization bundles.

## v0.28.3 — 2026-11-24

### Codex Plan Workflow Reliability
- Adds file-based plan transaction support to the `pov-plan-only` workflow, including compare-and-swap updates, checkpoints, audit records, and recovery handling.
- Improves synchronization of registered plan files and their repository associations in Poverello.
- Keeps the Codex plan-lifecycle MCP integration pending; this release does not expose the pending MCP launch controls in the Autocode UI.

## v0.28.2 — 2026-11-23

### Independent Autocode Plan Paths
- Keeps the registered repository list shared while storing one plan file independently for Codex Autocode and Antigravity Autocode within each repository.
- Resolves repository identity from the selected Markdown plan path. Replacing a row switches that association immediately; adding a repository is a separate action, and removal unregisters only Poverello's association.
- Shares Planner/Reviser assignments per Autocode surface rather than per repository, while keeping each workflow pinned to its selected plan.

### UI and Updates
- Adds 40 px to the initial/base application window height.
- Publishes the signed Stable Windows installer together with its updater signature and `latest.json`, enabling the existing GitHub Releases updater.


## v0.28.1 — 2026-11-22

### Global Hook Diagnostics & Remediation
- Added a read-only status card for the globally installed `wt-agent-hooks` plugin, independent of project-level AgentOpt switches.
- Detects the known quote-sensitive `PreToolUse` JSON output pattern without executing plugin commands, and provides manual guidance alongside a user-confirmed **Resolve now (disable wt-agent-hooks)** action that revalidates plugin state, invokes `agy.exe plugin disable wt-agent-hooks`, and verifies the disabled status.
- Reports incomplete or unsupported plugin information as unverified and never disables or modifies external plugins automatically.

### Skill Backups & Quarantine Migration
- Moved Poverello Skill update snapshots and removal recovery copies outside `.agents/skills` into `.agents/backups/poverello/` (`updates/` and `quarantined/`) so backup directories are no longer discovered as active skills.
- Preserved update transaction rollback for both new external backup paths and preexisting `.poverello_backups` paths.
- Added an explicit, user-confirmed migration action to move verified legacy `.quarantined-*` Poverello Skill folders out of `.agents/skills`, leaving unknown, modified, or unsafe directories untouched.

### Windows Installer
- Updated the Stable Windows NSIS build helper to suppress redundant `choowHowToInstall` language fallback warnings for standard bundled locales while preserving custom-language compatibility.

## v0.28.0 — 2026-11-18

### Antigravity AgentOpt and Poverello Rules
- Added per-project AgentOpt controls for both Antigravity project-plan slots. Each project has its own target folder, manual folder selection, enable/disable control, and effective status; the two slots remain independent.
- Made FAST, BALANCED, and STRICT presets directly selectable, with immediate validated persistence. Custom opens the detailed settings editor; unrelated and unknown configuration fields are retained.
- Added install and repair controls for the managed `pov-direct.md` Antigravity Rule under **Settings > Antigravity Skills & Rules**, with protected-file handling and clear status reporting.
- Localized the updated Antigravity controls and actionable error guidance across all eight supported GUI languages.

### Project Plans and Workflow Safety
- Treats primary and secondary plan slots equally as selectable plans while keeping Codex and Antigravity selections independent.
- Pins the repository, surface, slot, and plan identity to workflow operations and checks checkpoint identity before resumption.

### OpenAI GPT-6.2 Models
- Added GPT-6.2 Sol, Sol Pro, Astra, and Astra Pro to the OpenRouter catalog with model-specific reasoning and capability metadata.
- Added GPT-6.2 Sol as a Codex CLI Reviewer model. The supported GPT-6.2 and existing Codex Reviewer models expose supported reasoning efforts without the unsupported `none` option; legacy saved `none` values are migrated to a supported effort.

### Application Updates
- Stable Windows builds can check for and install signed application updates from GitHub Releases in **Settings > General > Application Updates**. Development builds keep the updater disabled. Release publication must include the signed installer, its `.sig` file, and `latest.json` for the updater to discover the release.

## v0.27.4 — 2026-11-16

### Antigravity Plan Notice & Workflow Reliability

- Suppressed the red error banner in Antigravity Autocode when role assignments are loaded before an Antigravity active plan is configured (`No active plan file is configured for antigravity surface`), while preserving the empty-plan warning, plan selection controls, Codex surface behavior, and all actionable slot/load/parse errors.
- Updated Antigravity Nerf Settings so the five individual settings (Auto Activation, Web Research, Response Verbosity, Repository Exploration, and Verification) appear only when the `Custom` preset is selected, while keeping `Custom` active during individual edits.
- Added a bounded one-retry policy for confirmed Codex CLI execution stalls in the Poverello workflow skills (`pov-build-review`, `pov-full-cycle`, `pov-plan-only`), requiring confirmed no-progress observations, targeted task cancellation, and verified process termination before a single retry.

## v0.27.3 — 2026-11-13

### Independent Project-Plan Slots

- Added an always-present primary project-plan row to both Antigravity Autocode and Codex Autocode, with an optional second row (up to two per surface).
- Selecting a Markdown (`.md`) plan associates it with the Git repository containing the file. Each surface stores its project-plan selections independently.
- The plan-folder setting now controls only the file picker's starting directory when no plan is active; it does not restrict which repository's plan can be selected. With an active plan, the picker starts in that plan's folder.
- Removing the optional second row clears its Poverello association only. It does not delete, move, or edit the project or plan file.
- Removed the leading file icon from the plan-file selection button on both Autocode surfaces.

## v0.27.2 — 2026-11-11

### Plan Folder Location Settings
- Added separate project-root settings for Antigravity Autocode and Codex Autocode in their respective Skills & Rules settings pages.
- Added an editable path field with folder browsing and reset controls. Each configured root is used consistently for plan listing, selection, creation, and role/active-plan operations.
- Removed the implicit current-working-directory fallback when a plan root is not configured, and added clear setup/error handling.

### Plan File Selection and Display
- Select an existing Markdown (`.md`) file directly as the Active Plan from either Autocode surface, then open it in the editor with the dedicated action.
- Show the active plan's full absolute path as selectable text with a concise localized status; clicking the path does not open the file.
- Start the plan-file picker in the active plan's parent folder (or the repository's `.plan` folder when there is no active plan).
- Localize the selection/open actions and status labels across all eight GUI languages.

## v0.27.1 — 2026-11-09

### Application Updates & UI Improvements
- Moved Application Updates section to the top of General settings with a structured, clean card layout (`updater-card`).
- Replaced raw Markdown release notes display with safe, zero-dependency React AST formatting (headings, lists, paragraphs).
- Formatted last checked timestamps in local time (`YYYY-MM-DD HH:mm`) with failsafe handling for missing or invalid dates.
- Managed portal DOM attachment with a W3C standard `MutationObserver` on `document.body` for deterministic lifecycle and cleanup.

### Dashboard & Review Settings Adjustments
- Unified plan review inheritance toggle label to "実装レビュー設定" across ja dictionary and component fallbacks.
- Removed unused diagnostic logs button and modal from both Autocode dashboards.
- Removed checkmark (`✓ `) prefixes from reviewer selection buttons across both Autocode dashboards, relying on segment button active styling.

### Important Notice for Existing v0.27.1 Installations
- Because this release replaces the initial v0.27.1 build without incrementing the version number, existing v0.27.1 installations will not receive an automatic update prompt. Users already running v0.27.1 must manually download and run the revised installer to receive these UI improvements.

## v0.27.0 — 2026-11-08

### Antigravity Nerf Settings and Slash Command Decommissioning
- Renamed GUI section from "Customize Coding Settings" to "Antigravity Nerf Settings" ("Antigravityナーフ設定") across all 8 supported languages with unified explanatory subtitle.
- Decommissioned slash commands `/pov-nerf-balanced` and `/pov-nerf-lightweight` in favor of centralized GUI management; backend safely retires managed canonical skills while strictly preserving user-modified or unmanaged files.
- Refused install and update operations for nerf slash commands with zero filesystem writes.

### Gateway OpenRouter Tencent Profile
- Changed default OpenRouter profile display name from `OpenRouter: Hy3` to `OpenRouter: Tencent` to accurately represent multiple Tencent models.
- Provided safe, non-destructive migration for existing canonical profile installations while strictly preserving user custom profiles, model assignments, thinking mode parameters, and API keys.

### Active Plan and Workflow Roles
- Added repository-scoped Active Plan selection and separate Planner / Reviser assignments for the Codex and Antigravity Autocode surfaces. Workflow Skills honor configured role IDs and stop when a required role is missing or unsupported instead of silently choosing a fallback.
- Added plan-file checkpoints for workflow progress, completed work, modified files, validation results, review state, and next action. Resume preflight checks repository and active-plan identity, plan revision and file identity, unresolved findings, and modified-file state before allowing work to continue.
- Protected plan candidate updates, audit appends, and checkpoint writes with compare-and-swap checks over both file identity and SHA-256.

### OpenRouter Tencent Hy4
- Added `tencent/hy4` to the curated OpenRouter model catalog with a 1,048,576-token context window, image URL/base64 vision support, and selectable Thinking / High reasoning controls.
- Set Hy4 as the default Opus route in the built-in `OpenRouter: Tencent` profile and added its campaign and regular reference prices to the General pricing table (snapshot date: 2026-11-08). Displayed prices are reference data and are not a billing guarantee.

### Antigravity Nerf Settings
- Consolidated Nerf controls in the Antigravity Autocode GUI and retired the `/pov-nerf-balanced` and `/pov-nerf-lightweight` slash commands. The existing settings remain managed in the GUI.

### Release Notes
- Automatic application updates are not enabled in this version. Installers must be obtained from the published Releases page; signed updater artifacts and a production updater key are not configured in this checkout.

## v0.26.2 — 2026-11-02

### External Reviewers and Workflow Skills
- Distinguished Codex's in-session work from external review. Priority Reviewer now arbitrates only between valid conflicting verdicts; incomplete reviews and unresolved blocking findings cannot be overridden.
- Added a DeepSeek Harness headless configuration overlay that requests read-only policy and disables selected stateful, shell, web, and workflow tools. Snapshot and DSH configuration restrictions do not prove Windows OS-level filesystem or network isolation; do not treat them as such.
- Added Windows batch-launch support under a Job Object with timeout handling, child-process cleanup, and capped standard output.
- Added JSONL reviewer diagnostics, bounded log rotation, and an in-app viewer with filtered export for troubleshooting. Logs record execution metadata, not review prompts or response bodies.
- Improved Codex Workflow Skill status reporting for verified historical templates, while keeping unknown or modified files protected and requiring backup and confirmation for updates.

## v0.26.1 — 2026-11-02

### Windows CLI process handling
- Prevented non-interactive CLI and Node.js/npm status checks from opening console windows during navigation, and added short-lived shared status caching to reduce repeated child-process launches.
- Added explicit diagnostics for Windows process initialization failures, including `0xC0000142`. The exact cause on any particular user system remains environment-dependent.
- Preserved the visible terminal for user-requested CLI login.

## v0.26.0

### Codex Autocode and Skills & Rules
- Added a top-level Codex Autocode workspace for configuring reviewers used by Codex Workflow Skills.
- Added Settings > Codex Skills & Rules to install, update, remove, preview, and recover backups for the three Codex Workflow Skills: `/pov-plan-only`, `/pov-build-review`, and `/pov-full-cycle`.
- Added protected management of Poverello's marked instructions in `CODEX_HOME/AGENTS.md`. Unmanaged user content is preserved; a higher-priority `AGENTS.override.md` can shadow the managed file.
- Added shared Settings > CLI Tools for Node.js/npm prerequisites and the Codex CLI, Gemini CLI, and DeepSeek Harness. Installation state and authentication state are shown separately; Poverello does not automatically install Node.js/npm.
- Made Gemini CLI an optional Codex reviewer, disabled by default and configured under Settings > CLI Tools. Enabling it does not select it or start a review. Gemini review is unavailable on Windows when a read-only sandbox cannot be verified.
- Auto-Converge remains hidden from normal navigation. Production dispatch remains disabled; Stage 2 isolation remains incomplete and unverified.

## v0.25.4 — 2026-11-01

### Antigravity Autocode and External Review
- Added the top-level Antigravity Autocode tab for External Review and Customize Coding Settings. Reviewer presets were replaced with direct Codex CLI and DeepSeek Harness configuration; account identity, authentication method/status, and config profile are reported separately.
- Kept the Orchestrator and Auto-Converge out of normal navigation. Production dispatch remains disabled and Stage 2 isolation remains unverified.

### Workflow Skills and CLI Tools
- Added CLI Tools management and confirmation-based repair for the three Poverello Workflow Skills under Settings > Antigravity Skills & Rules. Repairs preserve a verified backup before replacing the managed `SKILL.md`.
- CLI installation/update requires an explicit user action and confirmation; timeout cleanup and unknown outcomes prevent unsafe automatic retries.

### OpenRouter Models and Layout
- Added OpenAI GPT-6.1 Terra and GPT-6.1 Terra Pro to the OpenRouter model catalog with model-specific capability, reasoning, and pricing metadata.
- Compacted External Review and Customize Coding Settings into aligned rows while preserving setting values and behavior.

## v0.25.3 — 2026-10-31

### Models and thinking safeguards
- Added MiniMax M3.1 Flash, Kimi K3.1 Pro / Highspeed, GLM-5.3 direct models, and distinct Kimi Code K3.1 IDs.
- Eight model IDs are Thinking-only; explicit disable requests fail before upstream dispatch. Kimi Code effort maps medium to high and xhigh to max.
- Pricing references are dated 2026-10-31. Kimi K3.1 USD values are reference conversions from official CNY tariffs, not provider-billed USD list prices. OpenRouter runtime pricing takes precedence over its bundled fallback.

### Antigravity Skills & Rules
- Added Disabled (none) to External Review Configuration and made it the default. The v1-to-v2 migration resets prior selections to none; malformed or unsupported settings also fail safe to none.
- Workflow Skills launch no external reviewer, fallback reviewer, or review retry under none; they stop with PLAN COMPLETE — EXTERNAL REVIEW DISABLED.
- Localized External Review Configuration and the full Direct Coding panel across all eight supported languages.

## v0.25.2 — 2026-10-29

### Antigravity Settings & MCP Screen Separation

- Separated Antigravity configuration into dedicated screens:
  - Top-level **Antigravity MCP** panel is dedicated strictly to Poverello MCP server registration and the three core MCP delegation skills (`/pov-mcp-plan`, `/pov-mcp-revise`, `/pov-mcp-review`). The "Install All" action on this screen installs exclusively these 3 MCP skills (`install_all_antigravity_mcp_commands`) without modifying workflow skills.
  - Dedicated **Antigravity Skills & Rules** panel (`AntigravitySkillsRulesPanel`) in Settings sub-navigation consolidates Reviewer Policy, standard Global Rules templates, Coding Behavior (Direct Coding), and Nerf skills into a unified, modular interface.

### Workflow Skills Reviewer Policy

- Added centralized Reviewer Policy selection for upper-level workflow skills (`/pov-full-cycle`, `/pov-plan-only`, `/pov-build-review`):
  - `codex_only`: Independent reviews executed exclusively by the external Codex CLI (`codex exec` with `gpt-6-luna`, medium reasoning effort, read-only).
  - `codex_plus_deepseek`: Composite review executed by Codex CLI with conditional DeepSeek Harness consultation.
- Persists selected policy safely to `~/.gemini/antigravity-ide/pov-reviewer-policy.json`.
- Automatically detects older v0.25.1 skills lacking policy markers and provides synchronized updates with safe migration guarantees.

### Protected Global Rules Template Management

- Replaced raw GUI markdown textarea editing with guarded installation and removal of official, bundled standard templates: `codex-cli.md` and `deepseek-harness.md`.
- Enforces SHA-256 hash validation against bundled resources and fail-closed checks before removing or updating files in `%USERPROFILE%\.gemini\config\rules\`.
- Discloses platform support boundaries: template removal is supported on Windows (`can_remove`), and is safely disabled with informative tooltips on unsupported platforms.

### Coding Behavior UI Harmonization

- Integrated Poverello Direct Coding (`pov-direct.md`) directly as a standard `.settings-tile` card inside "Antigravity Skills & Rules", eliminating standalone page margins, duplicate headings, and nested card borders for a consistent design.

### Settings Navigation Cleanup

- Consolidated the former standalone "Antigravity Rules" tab into "Antigravity Skills & Rules".
- Hidden the Orchestrator navigation item from Settings sub-navigation while preserving internal engine state, routes, and auto-converge infrastructure.

## v0.25.1 — 2026-10-28

### Antigravity Commands & MCP Skills

- Renamed the core MCP tool skills to `pov-mcp-plan`, `pov-mcp-review`, and `pov-mcp-revise` (slash commands `/pov-mcp-plan`, `/pov-mcp-review`, `/pov-mcp-revise`).
- Bundled upper-level Antigravity Commands skills (`pov-full-cycle`, `pov-plan-only`, `pov-build-review`) directly inside the application under `gui/src-tauri/resources/antigravity-skills/` with automatic installation and synchronization.

### Antigravity Global Rules Editor

- Added a GUI editor in Settings > Antigravity under the MCP Settings panel to inspect, edit, and save global Markdown rule files for DeepSeek (`deepseek-harness.md`) and Codex (`codex-cli.md`) directly within the application.

### Navigation & Auto-Converge Transition

- Hidden the Orchestrator / Auto-Converge tab from TitleBar navigation to prevent direct invocation while retaining internal engine implementation, tests, and skills.
- Production dispatch remains disabled, Stage 2 isolation remains unverified, and this transition does not indicate release readiness for autonomous execution.

### Test Suite Stability

- Stabilized `orchestrator::engine` parallel test execution using RAII Seam Guards, event-driven HumanGate approvals, and deterministic test paths.
- Windows x64 NSIS multilingual installer: `Poverello-Coding-Tools_0.25.1_x64-setup.exe` (SHA-256: `22F042E0758EABBF919E505E82305E9DE6E799028EB561DC55D20C70F976FCE5`).

## v0.24.6 — 2026-10-19

### Documentation: current DeepSeek API models and pricing

- The current Direct DeepSeek API IDs are `deepseek-flash` and `deepseek-v4-pro`. The current pricing page lists `deepseek-flash` as DeepSeek-V4.1-Flash-1017 and `deepseek-v4-pro` as DeepSeek-V4-Pro-0813. DeepSeek's retired `deepseek-v4-flash` and `deepseek-v4-flash-vision-exp` IDs remain upstream aliases to Flash.
- Official sources differ on Pro routing: the pricing page lists separate Pro rates and says API service continued after September 14, 2026, while the September 10 announcement described temporary routing to V4.1 Flash at Flash rates until V4.1-Pro launches. Poverello cannot verify per-request routing or billing; the UI and README show the published pricing schedule, not a guaranteed invoice. See [current pricing](https://api-docs.deepseek.com/quick_start/pricing/) and the [September 10 announcement](https://api-docs.deepseek.com/news/news260910/).
- Updated README and specification pricing references to the official peak/off-peak, cache-hit, and cache-miss rates and documented the bundled 2026 Chinese holiday/make-up-workday calendar. These provider prices are not Orchestrator cost estimates; that estimator currently prices only eligible Anthropic Direct dispatches.
- Source: [DeepSeek API pricing](https://api-docs.deepseek.com/quick_start/pricing/) (checked 2026-10-19); the official [September 10 routing announcement](https://api-docs.deepseek.com/news/news260910/) is also disclosed because its Pro routing statement differs from the current pricing page.
- Windows x64 NSIS installer: `Poverello-Coding-Tools_0.24.6_x64-setup.exe` (SHA-256: `35C7607805A0A47C0ECB8413686EBB075149E993853A5FFF428DFEE487D28BF9`).

### Documentation: OpenRouter OpenAI catalog

- Updated the multilingual README and SPEC, plus the Provider Details guide, to reflect the 15 OpenAI model IDs available in the OpenRouter chatGPT selector and their model-specific reasoning controls.

## v0.24.5 — 2026-10-18

### Antigravity MCP executable recovery

- Improved recovery of the Poverello MCP executable target when the previously configured executable is missing, so the registration settings can be corrected without silently changing unrelated MCP configuration.

### OpenRouter model reasoning controls and MCP profiles

- Made reasoning-effort choices follow the shared model catalog across the OpenRouter profile editors, including supported `none` values and safe handling of legacy or unsupported saved values.
- Made configured OpenRouter profiles available to MCP independently of whether they are shown on the dashboard.

### Direct DeepSeek Orchestrator model and context alignment

- Normalized the legacy Direct DeepSeek Flash model ID to the canonical `deepseek-flash` ID while preserving `deepseek-v4-pro` and keeping OpenRouter model IDs separate.
- Aligned built-in Direct DeepSeek profile context defaults with the shared model catalog while preserving explicit saved profile context.

### DeepSeek pricing calendar

- Added bundled 2026 China holiday and make-up-workday overrides to the DeepSeek peak/valley pricing estimate, plus a localized notice when the next year's official calendar is not yet included.
- Calendar coverage is bounded to officially published bundled data; dates without an override continue to use the existing weekday, weekend, and time-of-day fallback. Estimates are not provider invoices.
- Windows x64 installer: `Poverello-Coding-Tools_0.24.5_x64-setup.exe` (SHA-256: `BA0EF30582E77DA390369A37DCECCD78EADF9B9B8B41FAA73F5E6653887869FD`).

## v0.24.4 — 2026-10-17

### Official Anthropic Direct Provider (`anthropic`)

- Added official Anthropic Direct API provider support (`anthropic`) across Gateway, Orchestrator, and MCP server using `https://api.anthropic.com`.
- Authentication via `ANTHROPIC_API_KEY` environment variable or Poverello GUI settings, isolated from third-party and OpenRouter credentials.
- Direct Anthropic Messages protocol support with validated model catalog: `claude-opus-5-5`, `claude-sonnet-5-5`, `claude-haiku-4-5`, `claude-3-7-sonnet`, `claude-3-5-sonnet`, and `claude-3-5-haiku`.
- Streaming and non-streaming token cap diagnostics (`stop_reason: "max_tokens"` with reasoning but no generated text) failing closed with descriptive provider errors.
- Native sampling validation and support for adaptive thinking controls and reasoning effort where supported by upstream models.

### Multi-Provider Gateway Profiles (`gateway_profile`)

- Added Multi-Provider Gateway Profiles allowing independent route-to-provider mappings for the three canonical Claude routes:
  - `claude-opus-5`: mapped independently to any eligible provider/model (e.g. Anthropic Direct Opus 5.5, GLM-5.3, or DeepSeek V4 Pro).
  - `claude-sonnet-5`: mapped independently to any eligible provider/model (e.g. DeepSeek V4 Flash, GLM-5.3-flashx, or Sonnet 5.5).
  - `claude-haiku-4-5`: mapped independently to any eligible provider/model (e.g. GLM-5.3-flash, MiMo-V2.6-Flash, or Haiku 4.5).
- GUI profile creation, editing, switching, and deletion under `active_provider: "gateway_profile"` and `active_gateway_profile_id`.
- Per-route capability resolution and context capacity integration ensuring Claude Code auto-compact correctly reflects the selected upstream models.

### Canonical Poverello Skills & MCP Namespace Migration

- Migrated public Antigravity skills and MCP tools to the canonical `poverello` namespace:
  - `/pov-plan` (`poverello/plan`): Architectural and implementation planning via configured external model.
  - `/pov-revise` (`poverello/revise`): Plan revision based on user feedback or changed requirements.
  - `/pov-review` (`poverello/review`): Post-implementation review producing explicit READY / NOT READY verdicts.
- Additive configuration for Antigravity: registers the `poverello` MCP server key while preserving existing `anthro-bridge` server entries and `/anthro-*` legacy skills for complete backward compatibility.
- Hardened Skill lifecycle operations with deterministic SHA-256 validation, unmanaged file preservation, and safe single-file removal.

### Orchestrator Normalized Usage Capture & Rate-Verified Cost Estimates

- Normalized usage capture across adapter dispatches (`NormalizedUsage`: input tokens, output tokens, cache read tokens, and cache write tokens; provider-native cache-creation usage maps to the normalized cache-write field).
- Integrated usage tracking into durable `RunJournal` records (`runs/<run_id>.json`) and convergence audit entries.
- Rate-based cost estimates use fixed-point integer arithmetic in nano-dollars (`u64`, 1 USD = $10^9$ nanos, with no floating-point arithmetic). These are estimates from supported rate schedules, not provider invoices or actual billed amounts.
- Exact rate schedules with strict provenance verification (`lookup_and_verify_schedule`):
  - `anthropic:claude-opus-5-5:2026-10:uncached`: $4.00 / MTok input, $20.00 / MTok output.
  - `anthropic:claude-sonnet-5-5:2026-10:uncached`: $2.00 / MTok input, $10.00 / MTok output.
- Fail-closed cost summary aggregation (`RunCostSummary`):
  - `Complete`: All dispatches priced with verified rate schedule provenance and matching currency.
  - `Partial`: At least one dispatch priced, with unpriced dispatches counted and valid subtotal preserved.
  - `Unavailable`: No dispatches priced (omits numeric total, counts unpriced dispatches).
- Dynamic re-aggregation in `list_journals()` ensuring legacy or unverified on-disk summaries cannot bypass provenance verification.
- GUI cost status badge with title tooltips detailing schedule IDs and calculation method in the Orchestrator panel.

## v0.24.3 — 2026-10-14

### Antigravity Nerf Commands (`/pov-nerf-balanced` & `/pov-nerf-lightweight`)

- Added two independent global Skills and slash commands under Antigravity Settings:
  - `/pov-nerf-balanced` (`C:\Users\<user>\.gemini\config\skills\pov-nerf-balanced\SKILL.md`): Focused reasoning and concise planning for implementation work. Suppresses excessive exploratory reading and verbose explanations while preserving correctness, safety constraints, and required tests.
  - `/pov-nerf-lightweight` (`C:\Users\<user>\.gemini\config\skills\pov-nerf-lightweight\SKILL.md`): Focused guidance for small, localized implementation tasks; it avoids unnecessary planning and unrelated exploration while retaining the context needed for safe, correct work.
- Managed independently via GUI with individual Install and Remove controls per Skill (no batch mutations). Update is unavailable until a prior canonical Skill version is explicitly supported.
- Fail-closed ownership and safety model:
  - Deterministic UTF-8 LF SHA-256 digest verification over canonical template bodies, excluding the single managed marker comment line.
  - Safe lifecycle operations: exclusive creation (`create_new`) for installation and file-only deletion for removal (never deletes the containing directory). Updates are refused without changing files because no prior canonical version is currently supported.
  - Refuses to overwrite or modify unmanaged, externally edited, or custom files (`Unmanaged` state).
  - Informational detection of legacy `/pov-nerf` Skills without performing destructive mutations or silent upgrades.

### GLM (Z.ai) Canonical Route Defaults

- Updated initial GLM (`zai`) defaults for clean installations and unconfigured Provider seeding (`merge_bundled_providers`):
  - `claude-opus-5`: `glm-5.3` with `reasoning_effort: "max"`
  - `claude-sonnet-5`: `glm-5.3-flashx` with `reasoning_effort: "high"`
  - `claude-haiku-4-5`: `glm-5.3-flash` with `reasoning_effort: "low"`
- In this seed/merge update (`merge_bundled_providers`), an already-present `providers.zai` entry is left unchanged: its custom route models and reasoning efforts are preserved, and missing `zai` route keys are not injected from the bundled template.
- The normal merge may still add other missing bundled providers or model entries using its existing additive behavior. Existing custom profiles and legacy startup-migration behavior are unchanged by this update.

## v0.24.2 — 2026-10-13

### GLM (Z.ai) Direct Provider Support

- Added Z.ai / GLM direct provider support (`zai`) across Gateway, Orchestrator, and MCP server using the official Messages-compatible API (`https://api.z.ai/api/anthropic/v1/messages`).
- Dedicated PAYG (pay-as-you-go) API key access (`ZAI_API_KEY`); Coding Plan is unsupported and fails closed before send.
- Added 4-model catalog support: `glm-5.3`, `glm-5.3-flash`, `glm-5.3-flashx`, and `glm-5.2`.
- Reasoning controls: always-on thinking for GLM-5.3 series with selectable reasoning effort (`low`, `high`, `max`), and normal/thinking toggle for GLM-5.2.
- Strict response validation: thinking-only responses without generated text (such as when `max_tokens` is reached during thinking) fail closed with explicit provider errors across Orchestrator and MCP, preventing empty plan execution or leakage.

### Direct Coding Rules Management ("Antigravity Rules" Tab)

- Added a top-level tab to configure and synchronize lightweight direct coding rules (`pov-direct.md`).
- Strict single-file state machine: Poverello owns only the YAML frontmatter `trigger` scalar and the managed marker block (`<!-- pov-direct:managed:begin -->` ... `<!-- pov-direct:managed:end -->`), preserving all other frontmatter, descriptions, notes, and canonical Skill inclusions.
- Safety guarantees: collision-resistant unpruned backups, pre-replacement SHA-256 and external deletion conflict detection, verified read-back rollback, legacy sidecar folder rejection, and strict 24,000 UTF-8 bytes expanded rule limit guard.
- Full internationalization across all 8 supported UI languages.

### Stability, Diagnostics, and UI Fixes

- Fixed OpenRouter custom model-set deletion persistence.
- Added request-scoped Gateway send observation preventing cross-test flakiness.
- Corrected provider comments and preserved saved reasoning effort across route changes.

## v0.24.1 — 2026-10-12

### Poverello Rebrand and Data Migration

- Renamed the desktop application to Poverello Coding Tools, with Poverello as
  the concise application name, and introduced the supplied Poverello icon.
- On first launch, existing Stable and Dev settings and run data are copied to
  the corresponding Poverello data folders. The original Anthro Bridge folders
  are retained as recovery copies.

### Windows Installer Compatibility

- The Windows NSIS installer keeps the existing application identity and
  supports the in-place upgrade path from Anthro Bridge installations.
- Real Windows installation, data migration, upgrade, reinstall, cancellation,
  and uninstall flows have not been verified. Treat compatibility as a
  development-release limitation; back up important data before upgrading.

## v0.24.0 — 2026-10-11

### Human-Gated Orchestrator Workflow

- Added a Human-Gated development workflow that separates planning, plan
  integration and review, implementation, validation, code review, and final
  human approval.
- Added Antigravity harness profile wiring for plan integration, implementation,
  and fixes, with configurable planner and reviewer profiles.
- Added explicit human approval, change-request, and abort decisions at the
  final review gate. Change requests return the run to the fix, validation, and
  code-review stages.
- Added a localhost mailbox for Antigravity workers, with authenticated task
  claims, progress reporting, result submission, and lease/epoch checks to
  reject stale worker requests.
- Added a Human-Gated workflow preset with validated role assignments and
  localized preset-application errors.

### Lean Antigravity Mode and Dispatch Budgets

- Added an optional Lean Antigravity Mode with bounded execution guidance that
  leaves the selected model unchanged.
- Added per-task and per-run dispatch limits. Reaching a limit pauses for user
  action and reports the actual count instead of appearing as a workflow error.

### Durable Run Recovery and Recursive Checkpoints

- Added durable run journals, interrupted-run detection, workspace checkpoints,
  drift checks, shelve backups, and explicit recovery/resume controls.
- Extended checkpoint inventory and safe recovery to initialized nested Git
  submodules. Unsupported or divergent submodule states fail closed; restore
  does not fetch or move submodule HEADs.

### Plan Workspace and Frozen Plan Context

- Added canonical discovery of primary and supplemental plan files, immutable
  per-run plan snapshots, localized typed errors, and guarded plan operations.
- Bound Planner, PlanReviewer, worker, and MCP handoffs to the same frozen plan
  context so later file changes do not silently alter an active run.

### Direct MCP Role Adapters

- Added a bounded stdio MCP client for configured Planner and PlanReviewer
  roles, with strict tool validation, request deadlines, process containment,
  cleanup checks, and durable invocation audit records.
- Existing MCP plan/review tools and unsupported roles are not treated as
  compatible with this direct role-adapter contract.

### Opt-in Planner–Reviewer Auto-Convergence

- Added an opt-in, bounded Planner–PlanReviewer loop with structured proposals,
  an independent review, strict response parsing, deterministic policy checks,
  and safe append-only acceptance for approved in-scope changes.
- A `NewPrimaryPlan` proposal is never automatically accepted; it waits for
  explicit user confirmation before publication.
- Real-model behavior across every provider/model/adapter combination has not
  been exhaustively smoke-tested. Validate the combinations you use before
  relying on them in production workflows.

## Unreleased

## v0.23.0 — 2026-09-25

### Dedicated Ollama Local Support for Claude Code

Anthro Bridge now provides first-class support for local LLMs via Ollama, dedicated exclusively to the Claude Code CLI workflow:

- **Dedicated Routing Architecture**: Claude Code CLI routing is separated from global provider settings via `claude_code.active_route` (`"gateway"` vs `"ollama"`).
- **Zero Cloud Leakage**: Claude Code communicates directly with the local Ollama loopback endpoint (`http://127.0.0.1:11434/v1`) using standard Anthropic messages compatibility. No API keys or cloud connections required.
- **Dynamic Local Model Discovery**: Loopback-only `GET /api/tags` discovery dynamically populates installed local models in the GUI with a 2-second bounded timeout and failure-safe caching.
- **Thinking Mode & Context Overrides**: Control reasoning budget (1024 tokens) and context window (`num_ctx`) per canonical alias (`opus`, `sonnet`, `haiku`) or globally.
- **Dashboard Quick-Switching**: Easily toggle between cloud providers and Ollama Local directly from the Dashboard tiles, with a dedicated "Show on Dashboard" visibility preference.
- **Complete Isolation**: Claude Desktop, Cowork on 3P, and Google Antigravity MCP continue to use configured cloud providers with zero disruption.
- **Automatic Migration**: Legacy Plan 32 configurations are seamlessly promoted to the explicit `active_route` schema on startup and save.

---

## v0.22.1 — 2026-09-23

### Xiaomi MiMo-V2.6 Support

Three new Xiaomi MiMo-V2.6 models are now available via the Direct MiMo provider:

- **`mimo-v2.6-flash`**: High-performance cost-efficient model ($0.14 input / $0.28 output per 1M tokens).
- **`mimo-v2.6-pro`**: Flagship trillion-parameter model for complex coding and agent tasks ($0.435 input / $0.87 output per 1M tokens).
- **`mimo-v2.6-pro-ultraspeed`**: Low-latency variant offering up to 20× output speed ($4.35 input / $8.70 output per 1M tokens).

All three models provide a 1,000,000-token context window, native multimodal support (text, image, video), and a Normal / Thinking toggle (no reasoning effort levels).

### Updated Direct MiMo Default Routes

The built-in Direct MiMo preset now routes:
- Opus 5 → `mimo-v2.6-pro` / Thinking
- Sonnet 5 → `mimo-v2.6-pro` / Normal
- Haiku 4.5 → `mimo-v2.6-flash` / Thinking
- Default model: `mimo-v2.6-flash`

### V2.5 Backward Compatibility and Safe Migration

- Saved `mimo-v2.5`, `mimo-v2.5-pro`, and `mimo-v2.5-pro-ultraspeed` configurations continue to work without modification.
- Only untouched factory-default routes are automatically migrated to V2.6 on startup.
- User-customized route targets, thinking modes, and custom `default_model` values are never overwritten.
- Legacy `model_map`-only configurations now correctly resolve model-specific capabilities via the static resolver rather than inheriting provider-wide defaults.
- Saved V2.5 model IDs display as labeled entries (e.g., `MiMo-V2.5-Pro (Legacy / saved)`) in the Direct MiMo dropdown.

---

## v0.22.0 — 2026-09-12

### GPT-6 Astra Family on OpenRouter

Three new OpenAI models are now available through the **OpenRouter: chatGPT** profile:

- **`openai/gpt-6-astra`** — OpenAI's current flagship model with 1.05M context window and full reasoning-effort control (`low / medium / high / xhigh / max`). Image input supported via Gateway.
- **`openai/gpt-6-astra-pro`** — Same model served with `reasoning.mode = pro`, always-on Pro reasoning. No user-selectable reasoning effort; Anthro Bridge does not inject `reasoning.effort` for this model. Pricing: $10 / 1M input · $50 / 1M output.
- **`openai/gpt-astra-latest`** — Alias that tracks the latest Astra-family model. Inherits the same reasoning-effort controls as GPT-6 Astra. Pricing: $10 / 1M input · $50 / 1M output.

Built-in **OpenRouter: chatGPT** preset updated: Opus 5 → GPT-6 Astra / max · Sonnet 5 → GPT-6 Astra / high · Haiku 4.5 → GPT-6 Astra / medium.

### Unified OpenRouter OpenAI Model Selector

When this selector was introduced, the **OpenRouter: chatGPT** profile model selector (Claude Code side) was redesigned from a two-dropdown Tier × Mode matrix to a **single dropdown** containing the initial 9-model OpenAI catalog available at that time:

```
GPT-6 Astra · GPT-6 Astra Pro · GPT Astra Latest
GPT-5.6 Sol · GPT-5.6 Sol Pro · GPT-5.6 Terra · GPT-5.6 Terra Pro · GPT-5.6 Luna · GPT-5.6 Luna Pro
```

- Existing saved profiles referencing any of the 9 model IDs load correctly without migration.
- The reasoning effort selector updates dynamically based on the selected model's capabilities.
- GPT-5.6 Pro variants retain their existing Pro reasoning semantics (`reasoning.mode = pro`).

### MCP Plan / Review: OpenRouter OpenAI Catalog Sync

At that time, the MCP Plan and Review settings panel showed the initial 9-model OpenAI catalog when an OpenRouter: chatGPT profile was selected, instead of only the 3 route-target upstream models (Sol / Terra / Luna). Model display names (e.g., "GPT-6 Astra") were shown in MCP profile tiles and dropdowns. The `xhigh` reasoning effort option was correctly labeled in the MCP settings UI. The catalog has since expanded; the current 15-model inventory is documented in the README.

### DeepSeek V4.1 Flash

- **New model: `deepseek-v4.1-flash`** — Current-generation DeepSeek reasoning model, replacing V4 Flash as the recommended Direct DeepSeek choice.
- Built-in **Direct DeepSeek** preset updated: Opus 5 → V4.1 Flash / Max · Sonnet 5 → V4.1 Flash / High · Haiku 4.5 → V4.1 Flash / Low.
- `deepseek-v4-pro-0813` retained as a non-reasoning baseline option.
- Legacy `deepseek-v4-flash` and `deepseek-v4-flash-vision-exp` remain available for existing profiles.

### New Provider: Kimi Code

A dedicated Kimi Code API integration (`KIMI_CODE_API_KEY`) is now available, separate from the existing Moonshot/Kimi API:

- `kimi-for-coding` — Full-quality coding-specialist model.
- `kimi-for-coding-highspeed` — Low-latency variant optimized for interactive use.

### Model Catalog and Pricing Updates

- Pricing refreshed for GPT-6 Astra family, DeepSeek V4.1 Flash, Gemini Flash variants, and Laguna.
- `BUILTIN_OPENROUTER_MODELS` is now the single source of truth for all OpenRouter model metadata consumed by both the Claude Code dropdown and MCP settings panel.

### Compatibility

- Existing saved profiles (including those created with 0.21.x) load without migration.
- The two-dropdown Tier × Mode UI is replaced; saved model IDs continue to resolve correctly.
- No breaking changes to the 3P Gateway request format or MCP tool signatures.

---

## v0.21.2 — 2026-09-04

### Anthro-Review

- Clarified that local test execution during `/anthro-review` evidence collection is not subject to the exactly-once rule.
- Targeted tests, regression tests, full suites, package validation, reproducibility checks, RNG/deterministic-seed tests, statistical-invariance checks, and serial/parallel equivalence checks may be run iteratively as needed before review.
- The exactly-once rule continues to apply only to a successful usable `anthro-bridge/review` tool call.
- The existing single recovery retry for failed or unusable review calls remains unchanged.

## v0.21.1 — 2026-09-04

### Fixes

- Fixed the empty reasoning mode selector for Google Gemini 3.8 Flash in OpenRouter profiles.
- Added Gemini 3.8 Flash to the frontend OpenRouter model capability registry and test fixtures.
- Fixed the GUI version label so it matches the installed application version.
- Added regression coverage for Gemini 3.8 Flash reasoning options and version display consistency.

## v0.21.0 — 2026-09-03

### Anthro-Review

- **New MCP tool: `anthro-bridge/review`** — A post-implementation review gate that compares a completed implementation against the approved Anthro-Plan before commit.
- **Three-tier verdict**: `Approved`, `Approved with recommendations`, or `Not approved`, with a structured rationale for each finding.
- **Global Antigravity command: `/anthro-review`** — Installed alongside `/anthro-plan` and `/anthro-revise` as a third global skill, completing the plan → implement → review → commit workflow.
- **Coverage checklist**: The reviewer evaluates scope adherence, correctness, test coverage, edge cases, and whether any unintended files were modified.
- **Standalone MCP tool**: No Antigravity subscription capacity is consumed during the review step — the review is performed by the configured external planner model.

### OpenRouter: Gemini 3.8 Flash

- **New model: `google/gemini-3.8-flash`** — Added to the OpenRouter provider with 1,048,576-token context window.
- **Reasoning-effort support**: `low`, `medium`, and `high` levels mapped through the existing generic Gemini reasoning path.
- **Pricing**: Input $0.75 / 1M · Output $3.75 / 1M · Cache read $0.075 / 1M.
- **Built-in preset updated**: The **OpenRouter: Gemini** preset now maps Opus 5 → Gemini 3.8 Flash / High, Sonnet 5 → Gemini 3.8 Flash / Medium, Haiku 4.5 → Gemini 3.8 Flash / Low.
- **Exact-match migration safety**: The automatic migration from prior built-in Gemini defaults now uses exact-match comparison (route count, key set, `upstream_model`, `reasoning_effort`, `thinking_mode`) — custom profiles with any deviation from the historical defaults are left untouched.
- **Supported models (full list)**: `google/gemini-3.8-flash`, `google/gemini-3.7-flash`, `google/gemini-3.5-flash-lite`, `google/gemini-3.1-pro-preview`.

---

## v0.20.0 — 2026-08-23

### DeepSeek Vision and Pricing Updates

- Added `deepseek-v4-flash-vision-exp` as a selectable model for the 3P Gateway and Antigravity MCP planner.
- Added Base64 and image-URL input support for Vision Exp in the Gateway. DeepSeek Files API image references are not included.
- MCP planning uses Vision Exp as a text model; Antigravity interprets image attachments before sending the distilled task and context to Anthro Bridge.
- Added Beijing-time weekend off-peak pricing: Saturdays and Sundays are full-day VALLEY periods with a 50% discount, effective August 23, 2026.
- Updated PEAK / VALLEY indicators in the Gateway and MCP planner to reflect the weekend schedule.

### Model Capabilities and Documentation

- Added official 1,000,000-token context metadata for Vision Exp and its Normal, Low, High, and Max reasoning controls.
- Kept `deepseek-v4-pro` and `deepseek-v4-flash` available unchanged.
- Updated DeepSeek documentation across the supported language guides with Vision Exp input scope and weekend pricing details.

## v0.19.0 — 2026-08-19

### Google Antigravity and MCP Integration

- Added GUI-based Antigravity MCP registration and configuration updates, including custom or portable executable selection.
- Added global `/anthro-plan` and `/anthro-revise` skills for creating and revising implementation plans.
- Updated planner rules to avoid duplicate calls after a successful result and allow one recovery retry after failure.
- Added live DeepSeek PEAK / VALLEY indicators to the MCP Plan tab.

### Interface and Documentation

- Kept model pricing tiles and Antigravity configuration cards continuously visible.
- Separated provider/profile selection in the MCP workspace from detailed Antigravity model settings.
- Streamlined Settings navigation and titlebar behavior, including window dragging and version display.
- Synchronized documentation across the eight supported languages.

## v0.18.1 — 2026-08-19

### Unified MCP Server and Gateway Operation

- Added a single-binary MCP server mode. Launching `anthro-bridge.exe --mcp-server` starts the stdio MCP server without initializing the Tauri GUI or WebViews.
- Enabled the GUI 3P Gateway and MCP server to run concurrently.
- MCP planning now communicates directly with configured upstream providers and does not require the Gateway on port 4000.
- GUI and MCP modes share the same configuration directory and reload settings for each plan request.
- Refactored the README and added multilingual Antigravity MCP setup guides.

## v0.18.0 — 2026-08-19

### Workspace Navigation and MCP Planning

- Replaced standard window decorations with a custom titlebar and integrated workspace tabs for Anthro Bridge and MCP.
- Made workspace switching a top-level navigation action that returns the user from Settings to the selected workspace.
- Added an MCP planning settings panel with per-provider accordions and persistent configuration targets.

### Window and Installer Improvements

- Increased the base window height to 720px for a roomier dashboard and refined drag regions and Windows 11 titlebar controls.
- Added a multilingual NSIS installer with eight language choices and the Anthro Bridge application icon.

## v0.17.0 — 2026-08-18

### Gemini Models via OpenRouter

- Added built-in Gemini 3.1 Pro Preview and Gemini 3.7 Flash support, including pricing, capability data, and provider grouping.
- Added Gemini models to the context-capacity registry.

### Pricing and Documentation

- Added promotional 50% pricing for Gemini 3.7 Flash and GPT-5.6 Sol / Sol Pro, displaying regular prices alongside discounted rates.
- Refreshed DeepSeek V4 Pro and V4 Flash pricing and updated the pricing date across all eight locales.
- Updated the README and specification and produced a multilingual NSIS installer with the application icon.

## v0.16.2 — 2026-08-14

### DeepSeek Pricing and Timezone Display

- Added DeepSeek V4 Pro and V4 Flash pricing rows effective August 16, 2026.
- Changed PEAK / VALLEY hours in pricing notes to use the user's configured timezone instead of a fixed JST display.
- Added timezone-aware pricing-label helpers and localized the timezone-independent note prefix across all eight languages.
- Added the new DeepSeek model IDs to the model-capability registry.

## v0.16.1 — 2026-08-13

### DeepSeek V4 Pro Reasoning Effort

- Added Low, High, and Max reasoning-effort options for DeepSeek V4 Pro.
- Sent effort values using the `output_config.effort` field required by the DeepSeek Anthropic-compatible API.

## v0.16.0 — 2026-08-03

### Claude Code Context Management

- Added automatic context-window resolution from the models assigned to the Opus, Sonnet, and Haiku routes. Automatic management is enabled only when all three model capacities are known and uses the smallest capacity as the safe window.
- Added a header toggle and `auto`, `manual`, and `claude_default` context-management modes, with manual window and compaction-threshold configuration.
- Added context-capacity metadata for supported DeepSeek, MiniMax, Kimi, MiMo, and OpenRouter models.

### Claude Code Launch Command and Routing

- Added a PowerShell launch-command button that includes the Gateway URL, local authentication token, resolved context window, and compaction override.
- The command removes stale context variables when context management is disabled or cannot be resolved.
- Unified route-to-model resolution between Gateway requests and context management so both use the same upstream model.

### Installer

- Added installer language selection for eight languages and embedded the Anthro Bridge application icon.

## v0.15.2 — 2026-08-01

### Default Model Routing

- Updated default Direct DeepSeek routes for new installations: Opus 5 → V4 Flash / Thinking Max, Sonnet 5 → V4 Flash / Thinking High, and Haiku 4.5 → V4 Flash / Thinking Low. DeepSeek V4 Pro remains available for manual selection.
- Updated the built-in OpenAI GPT-5.6 Balanced OpenRouter profile defaults to Thinking High for Opus / Sol, Sonnet / Terra, and Haiku / Luna.
- Existing saved routing is not changed automatically.

## v0.15.1 — 2026-08-01

### DeepSeek V4 Flash Reasoning Controls

- Aligned V4 Flash (0731) with its three official reasoning-effort levels: Low, High, and Max. Effort is omitted in Normal mode.
- Aligned the V4 Pro controls to High and Max in Thinking mode and disabled effort in Normal mode.
- Added a startup migration that corrects legacy V4 Pro effort values and removes stale effort from non-thinking routes.
- Updated documentation and the new-install configuration template. The release includes an eight-language Windows installer with the app icon.

## v0.15.0 — 2026-08-01

### OpenRouter Profiles and Model Catalog

- Added independent OpenRouter profiles with profile-specific API keys and route mappings, drag-and-drop reordering, hidden-profile support, and persisted ordering.
- Added OpenRouter model families from Poolside Laguna, Tencent Hy3, InclusionAI, StepFun, and OpenAI GPT-5.6.
- Added pricing for GPT-5.6 Sol, Terra, Luna, and Pro variants, including applicable cached-input and long-context details.
- Added model-capability-aware Thinking and Reasoning Effort controls.
- Improved dashboard summaries by hiding vendor namespaces in display labels while retaining full routing IDs.

### Dashboard and Installer

- Added dashboard card-count tracking and dynamic window sizing for three-column layouts, with monitor, DPI, decoration, and minimum-size handling.
- Added regression coverage for save races, profile order, pricing data, dashboard card counts, and window sizing.
- Updated the README and specification and produced a multilingual Windows NSIS installer with the app icon.

## v0.14.0 — 2026-07-31

### OpenRouter Multi-Profile and Model Support

- Added multiple OpenRouter profiles, each with its own API key and model configuration, switchable from Dashboard or Settings without restarting.
- Added Tencent Hy3 reasoning controls, InclusionAI and StepFun providers, and configurable Kimi K3 reasoning effort and fallback behavior.
- Added a built-in OpenRouter model registry with model capabilities and pricing, plus provider-specific model-set cards and a dashboard visibility toggle.

### Configuration and UI Reliability

- Serialized configuration writes through a mutex-backed helper to prevent concurrent settings changes from overwriting one another.
- Fixed stale UI closures, cross-route rollback, generation races, and save sequencing when OpenRouter routes change during saves.
- Isolated development and stable build identities and data directories so both builds can run side by side.
- Added the multilingual installer and application icon.

## v0.13.1 — 2026-07-27

### Provider Response and Thinking Fixes

- Added detection and warning logs for Laguna S/XS 2.1 responses that reach the per-turn token cap without producing usable text or tool calls, in both streaming and non-streaming paths.
- Fixed translation of `thinking: { type: "disabled" }` to OpenRouter's `reasoning: { enabled: false }` for Poolside models when no saved setting exists.
- Changed the default `claude-opus-5` route for Laguna S 2.1 to Normal mode and added an idempotent migration; users can re-enable Thinking in Settings.
- Added Laguna behavior notes to the README, specification, and third-party inference guides in English and Japanese, plus regression tests for the fixes.

## v0.13.0 — 2026-07-26

### Response Model Identity and Communication Logs

- Normalized upstream model names to Claude model names in streaming and non-streaming responses so Claude clients display the expected identity.
- Added structured communication logs under `%APPDATA%\\Anthro Bridge\\Communication-Logs\\` with request correlation IDs and normalization outcomes, excluding prompts, request bodies, and API keys.
- Added an independent setting to enable or disable response model normalization.

### Configuration and Dashboard Fixes

- Made explicit `thinking_mode` take precedence over `force_thinking` in dashboard status display.
- Recomputed `force_thinking` from upstream model capabilities on startup and model save, and synchronized it when capability flags change.
- Added the eight-language installer with the app icon. Existing configurations are upgraded using the documented migration behavior.

## v0.12.2 — 2026-07-25

### MiniMax M3 Thinking Toggle

- Added a Thinking ON/OFF toggle for MiniMax M3 and mapped it to the provider's adaptive or disabled thinking parameter. When unset, Anthro Bridge omits the parameter and lets the API default apply.
- Migrated existing `thinking_only` settings to `thinking` while preserving an enabled state; new installations default to Thinking OFF.
- Updated the status panel so MiniMax M3 defaults to OFF while M2.x and Kimi K3 remain thinking-only.
- Updated the third-party inference and specification documentation in English, Japanese, and Chinese. The legacy root config retains `thinking_only` for migration compatibility.

## v0.12.1 — 2026-07-25

### Provider Switch Status

- Moved provider-switch progress and completion messages to the header beside the Gateway status badge.
- Added a compact inline spinner during provider switching and automatically cleared the success message after three seconds.
- Removed the duplicate spinner below the provider cards and corrected its circular styling.

## v0.12.0 — 2026-07-25

### OpenRouter and Poolside Laguna

- Added OpenRouter as a first-class provider with Poolside Laguna S 2.1 and Laguna XS 2.1 defaults and model-specific Thinking controls.
- Added live image/video capability flags fetched from OpenRouter and persisted in configuration, plus Laguna pricing in the model comparison table.

### Claude Model and UI Updates

- Migrated `claude-opus-4-8` to `claude-opus-5` across application layers and existing configurations.
- Replaced the generic OpenRouter Thinking default with model-specific options: Laguna S Max / Off and Laguna XS Thinking / Off.
- Unified OpenRouter and MiMo settings layouts, improved capability badges and price formatting, and added startup capability-flag migration.
- Updated all eight language resources and shipped a multilingual NSIS installer with language selection.

## v0.11.1 — 2026-07-18

### MiMo, Pricing, and Timezone Improvements

- Added MiMo-V2.5-Pro-UltraSpeed as a manually selectable MiMo / Xiaomi model.
- Displayed DeepSeek PEAK hours in the user's local timezone with a dashboard badge, and showed dynamic UTC offsets in the timezone selector.
- Translated model-pricing notes across all eight supported languages.
- Shipped an eight-language NSIS installer with the Anthro Bridge app icon; running it upgrades the existing installation while preserving settings.

## v0.11.0 — 2026-07-17

### Kimi and MiniMax Model Updates

- Added Kimi K3 with `reasoning_effort: "max"` handling and the K2.7-code-highspeed variant; updated the default Kimi routes.
- Changed the default Opus, Sonnet, and Haiku routes to MiniMax M3 with Thinking enabled.

### Pricing and Dashboard Synchronization

- Added a model-pricing table in Settings and input/output pricing columns to the dashboard routing table for DeepSeek, MiMo, MiniMax, and Kimi.
- Made model changes in Settings update dashboard cards and the routing table immediately without restarting the Gateway.
- Updated the K3 reasoning indicator, specifications, and eight-language installer.

## v0.10.1 — 2026-07-12

### Provider Settings and Reliability

- Added keyboard-accessible collapsible provider rows and per-provider Opus / Sonnet / Haiku model selectors, with Thinking Mode and supported Reasoning Effort controls.
- Added a custom upstream-model option and automatic saving for model and reasoning selections. Environment-variable names save on blur or Enter; API keys retain an explicit Save action.
- Added inline save status and stabilized the startup window size.
- Fixed provider-order changes on save, Thinking Mode persistence, NSIS installer icon configuration, and the LICENSE author name.
- Added an eight-language NSIS installer with the custom application icon.

## v0.10.0 — 2026-07-11

### Initial Provider Model Controls

- Added a three-tier model picker for Opus, Sonnet, and Haiku with per-tier Thinking Mode and supported Reasoning Effort controls.
- Added provider tiles in a three-column grid, fixed popover overflow, and simplified model summaries.
- Tightened API-key validation and added per-provider environment-variable configuration.
- Updated the language resources for English, Japanese, Simplified and Traditional Chinese, Korean, French, German, and Spanish.
