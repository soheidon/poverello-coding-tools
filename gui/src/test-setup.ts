import "@testing-library/jest-dom/vitest";
import { vi } from "vitest";

// ── @tauri-apps/api mock ──────────────────────────────────────────
// All Tauri commands go through `invoke`.  Tests override via
// vi.mocked(invoke).mockImplementation(...) per-suite.

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(null),
}));

// ── i18n mock ─────────────────────────────────────────────────────

vi.mock("./i18n", () => {
  const en: Record<string, unknown> = {
    agentOpt: {
      cliTitle: "AgentOpt CLI (Pinned v{version})",
      checking: "Checking AgentOpt CLI status…",
      cliInstalled: "Installed v{version} • Node {node}",
      cliNotInstalled: "Not installed • Node {node} (requires >=20.0.0)",
      installCli: "Install AgentOpt {version}",
      reinstallCli: "Reinstall pinned {version}",
      installConfirmTitle: "Confirm AgentOpt CLI installation",
      nodeRequirement: "Node.js requirement: >=20.0.0 (detected: {node})",
      pinnedVersion: "Pinned version: {version} (GitHub release archive; no unpinned npx)",
      platformScope: "Scope: Antigravity integration only",
      installTarget: "Install location: Poverello-managed directory (no global npm changes)",
      confirmInstall: "Confirm install {version}",
      cancel: "Cancel",
      installFromSettingsNotice: "Install AgentOpt from Settings before using workspace controls.",
      openInstallSettings: "Open AgentOpt settings",
      targetWorkspace: "Target workspace (explicit selection)",
      workspacePlaceholder: "Select or enter a workspace path…",
      inspect: "Inspect",
      browse: "Browse…",
      state: { not_installed: "Not installed", not_initialized: "Not initialized", disabled: "Disabled", enabled: "Enabled", invalid_config: "Invalid config", unsupported_version: "Unsupported version", error: "Error" },
      unregisteredFilesNotice: "Unregistered AgentOpt files exist in this workspace. Register them explicitly to manage them with Poverello.",
      registerWorkspace: "Register workspace",
      initializeWorkspace: "Initialize AgentOpt for Antigravity",
      confirmInitTitle: "Confirm Antigravity-only workspace setup",
      initTarget: "Target workspace: {path}",
      initPlatform: "Platform flag: --platform google-antigravity --yes (Antigravity only)",
      initCli: "Pinned CLI: v{version} (Node {node})",
      initFiles: "Files created or updated: .agents/plugins/agent-opt/* and .agent-opt/config.json",
      initialMode: "Initial mode:",
      confirmInitialize: "Confirm setup",
      enableWorkspace: "Enable AgentOpt in workspace",
      configReadOnly: "Config is read-only: {error}",
      invalidConfigSchema: "Invalid or unsupported config schema.",
      optimizationMode: "Optimization mode",
      telemetryEnabled: "Telemetry enabled",
      workspaceInitialized: "AgentOpt workspace initialized (Antigravity only).",
      workspaceRegistered: "Existing AgentOpt workspace registered.",
      workspaceEnabled: "AgentOpt enabled for the selected workspace.",
      modeUpdated: "AgentOpt mode updated to {mode}.",
      configUpdated: "AgentOpt config updated.",
      scopeNote: "Exclusivity is enforced across the global Poverello Rule and registered AgentOpt workspaces. Unregistered workspaces are never modified automatically.",
      enableProject: "Enable AgentOpt",
      disableProject: "Disable AgentOpt",
      manualSelect: "Manual select",
      requiresAgentOptEngine: "Select AgentOpt as the engine above to enable this project.",
      projectEnabled: "AgentOpt was enabled for this project.",
      projectDisabled: "AgentOpt was disabled for this project.",
      inconsistentStateGuidance: "The AgentOpt configuration and Antigravity hook state do not match. Use the project button to reconcile them. If the state remains inconsistent, check .agent-opt/config.json and .agents/plugins/agent-opt/hooks.json.",
      engine: "Engine",
      enginePoverello: "Poverello Rules",
      mismatchTitle: "Engine selection and effective state do not match",
      mismatchSelected: "Selected engine:",
      mismatchRuleState: "Rule state:",
      mismatchEnabledWorkspaces: "Enabled workspaces:",
      none: "none",
      applySelectedEngine: "Apply selected engine",
      unavailableWorkspace: "Cannot switch to AgentOpt: select and prepare a target workspace first.",
      switchFailed: "Failed to switch engine.",
      manualOverrideBadge: "Manual override active",
      followingActivePlanBadge: "All configured projects",
      noActivePlanTarget: "No registered project workspaces are configured.",
      activePlanBesideManual: "",
      useManualWorkspace: "Specify a workspace manually",
      followSelectedPlan: "Return to automatic projects",
      followRegisteredProjects: "Return to automatic projects",
      configEditor: {
        toggleShow: "Edit settings",
        toggleHide: "Hide settings",
        unsavedBadge: "Unsaved changes",
        save: "Save settings",
        cancel: "Discard changes",
        saved: "Settings saved.",
        saveMismatch: "Saved settings did not match the requested values.",
        saveFailed: "Failed to save settings: {error}",
        enabledMismatch: "Config enabled state does not match the project toggle.",
        reconcileEnabled: "Sync state",
        invalidPositiveInt: "{field} must be a whole number of at least 1.",
        invalidNonNegInt: "{field} must be a whole number of at least 0.",
        invalidConfidence: "Minimum confidence must be a number between 0.0 and 1.0.",
        groupMode: "Optimization mode",
        groupPreset: "Behavior preset",
        savedPreset: "Saved preset",
        customPreset: "Custom",
        presetDesc: {
          fast: "Context and loop checks stay on; Stop verification is off with no continuation blocks.",
          balanced: "Enables Stop verification, a lightweight test probe, and up to two continuation blocks.",
          strict: "Enables Stop verification without automatic test probes, with up to two continuation blocks.",
          custom: "Keep the current settings and adjust individual controls below. The saved base mode remains FAST, BALANCED, or STRICT.",
        },
        groupContext: "Context ranking & read guard",
        groupVerification: "Verification & Stop gate",
        groupFailure: "Failure & loop detection",
        groupMemory: "Project memory",
        field: {
          contextEnabled: "Enable context ranking",
          maxRankedFiles: "Max ranked files",
          maxRepoMapTokens: "Max repo map tokens",
          deduplicateReads: "Deduplicate reads",
          blockRedundantFullReadsAfter: "Block redundant full reads after",
          minQuerySpecificityForInjection: "Require specific queries",
          verificationEnabled: "Enable verification tracking",
          enforceOnStop: "Enforce Stop gate",
          autoRunFastTestsOnStop: "Auto-run fast tests on Stop",
          maxStopBlocksPerSession: "Max Stop blocks per session",
          requireTestsWhenCodeModified: "Require tests for code edits",
          exemptDocOnlyChanges: "Exempt doc-only changes",
          failureEnabled: "Enable failure detection",
          maxRepeatedCommandFailures: "Max repeated command failures",
          maxIdenticalErrors: "Max identical errors",
          maxRedundantReadsOfUnchangedFile: "Max redundant unchanged reads",
          detectEditOscillation: "Detect edit oscillation",
          memoryEnabled: "Enable project memory",
          maxEntries: "Max memory entries",
          minConfidenceToInject: "Min confidence to inject",
          autoPruneContradictions: "Auto-prune contradictions",
        },
        fieldDesc: {
          contextEnabled: "Rank AST symbols and dependencies and inject compact context maps.",
          maxRankedFiles: "Maximum candidate files scored per query before pruning.",
          maxRepoMapTokens: "Hard token ceiling for injected context maps and slices.",
          deduplicateReads: "Track file hashes in the session to prevent redundant full-file reads.",
          blockRedundantFullReadsAfter: "Consecutive unchanged full-file reads allowed before blocking.",
          minQuerySpecificityForInjection: "Skip context injection on generic conversational prompts.",
          verificationEnabled: "Track task verification evidence across edits.",
          enforceOnStop: "Enable the Stop hook verification gate.",
          autoRunFastTestsOnStop: "Run a quick silent test probe on Stop when source files changed.",
          maxStopBlocksPerSession: "Upper bound on Stop continuations per session (0 disables).",
          requireTestsWhenCodeModified: "Require test evidence when implementation files are modified.",
          exemptDocOnlyChanges: "Skip test gates for documentation-only edits.",
          failureEnabled: "Detect repeated command failures and tool loops.",
          maxRepeatedCommandFailures: "Block re-running the same failing command without source edits.",
          maxIdenticalErrors: "Inject diagnostic guidance after repeated identical tool errors.",
          maxRedundantReadsOfUnchangedFile: "Threshold for flagging unproductive file-reading loops.",
          detectEditOscillation: "Detect A -> B -> A edit oscillation loops on the same file.",
          memoryEnabled: "Use the local SHA-256-anchored project memory store.",
          maxEntries: "Maximum stored project memory entries.",
          minConfidenceToInject: "Minimum confidence score (0.0–1.0) required to inject a memory.",
          autoPruneContradictions: "Invalidate memories when manifest hashes change or commands fail.",
        },
      },
    },
    openRouterModels: {
      title: "OpenRouter Models",
      groupSentinelOther: "Other...",
      groupSentinelBack: "← Back to Groups",
      groupCustom: "Custom",
      saveOkRefreshFailed: "Refresh failed: {{error}}",
      saveOkRestartFailed: "Restart failed: {{error}}",
      groupPoolside: "Poolside",
      groupTencent: "Tencent",
      groupInclusionAI: "InclusionAI",
      groupStepFun: "StepFun",
      groupGoogle: "Google",
      groupDeepSeek: "DeepSeek",
      groupOpenAI: "OpenAI",
      groupOtherModels: "Other",
      groupRouter: "OpenRouter",
      selectModel: "Select a model",
      selectVendor: "Select vendor",
      thinkingMode: "Thinking",
      customModelShort: "Custom",
      customModelPlaceholder: "Enter custom model ID...",
      confirm: "Confirm",
      loading: "Loading...",
      modeStandard: "Standard",
      modePro: "Pro",
      modeLabel: "Mode",
      reasoningLow: "Reasoning: Low",
      reasoningMedium: "Reasoning: Medium",
      reasoningHigh: "Reasoning: High",
      reasoningExtraHigh: "Reasoning: Extra High",
      reasoningMax: "Reasoning: Max",
    },
    apiKeyPanel: {
      kimiCodeNote: "For Kimi Code subscription. Requires a separate API key from the standard Kimi API.",
      normalMode: "Normal",
      thinkingModeOn: "Thinking",
      thinkingMode: "Mode",
      reasoningEffort: "Reasoning effort",
      reasoningEffortHigh: "High",
      reasoningEffortMedium: "Medium",
      reasoningEffortLow: "Low",
      reasoningEffortUnset: "Not set",
      reasoningEffortMaxFixed: "Max",
      thinkingOnly: "Thinking only",
    },
    modelPricing: {
      header: "Model Pricing",
      usdLabel: "(USD / 1M tokens)",
      colProvider: "Provider",
      colModel: "Model",
      colInput: "Input/1M",
      colOutput: "Output/1M",
      colCachedInput: "Cache/1M",
      colNotes: "Notes",
      disclaimer: "Pricing is approximate",
      pricingDate: "Prices as of Oct 13, 2026",
      notes: {
        kimiCodeSubscription: "Kimi Code is a membership subscription product with monthly/annual quotas. No public per-token API pricing applies.",
        openRouterPricing: "OpenRouter pricing",
        gpt56StandardPrice: "OpenAI revised standard price; no discount.",
        gpt56Promotion: "Limited-time promotional pricing is currently active on OpenRouter for this model. No end date has been announced.",
        gpt61TerraLongContext: "Contexts above 272K tokens incur 2x input/cache read and 1.5x output pricing.",
        gpt61TerraProReasoning: "High-reasoning variant with reasoning.mode=pro. Uses more reasoning tokens, increasing total request costs.",
        gpt56LongContext: "Prompts of 272K tokens or more use long-context pricing.",
        deepseekV4ProTransition: "DeepSeek V4 Pro transition pricing during DeepSeek V4.1 rollout.",
      },
      discountedPriceAria: "Current price {current}, revised standard price {regular}",
    },
    openRouterProfile: {
      dragHandle: "Drag to reorder",
    },
    claudeCodeContext: {
      title: "Context management",
      enable: "Enable context management",
      widgetTooltip: "Auto-applies the safe minimum of the context lengths of the models configured for the 3 connection routes. Changes take effect on the next Claude Code launch.",
      on: "ON",
      off: "OFF",
      panelTitle: "Claude Code Context Management",
      panelDesc: "Auto-compact capacity is calculated from the models routed on the 3 canonical routes.",
      capacityLabel: "Model capacity",
      startPositionLabel: "Start position",
      estimateLabel: "Estimated start",
      calculationBasis: "Calculation basis",
      routeColumn: "Route",
      modelColumn: "Model",
      capacityColumn: "Capacity",
      statusApplied: "Applied",
      statusDisabled: "Disabled",
      statusIncomplete: "Incomplete",
      unknownModelsWarning: "Some routes are missing a model or context length, so the automatic value is not applied.",
      detailsExpand: "Advanced settings",
      detailsCollapse: "Hide advanced settings",
      rootPercentLabel: "Common trigger [%]",
      modeAuto: "Auto (minimum of the 3 routes)",
      modeManual: "Manual for this target",
      modeClaudeDefault: "Use Claude Code side settings",
      modeClaudeDefaultDesc: "Poverello does not pass auto-compact settings to this target.",
      manualWindowLabel: "Window [tokens]",
      manualPercentLabel: "Trigger [%]",
      highPercentWarning: "A trigger above 95% leaves almost no room to compact.",
      routeOpus: "Opus",
      routeSonnet: "Sonnet",
      routeHaiku: "Haiku",
      routeUnset: "Route not configured",
      contextUnknown: "Context length unknown",
      sourceOfficial: "official",
      sourceBuiltin: "built-in",
      sourceProviderApi: "provider API",
      sourceUser: "user",
      sourceUnknown: "unknown",
      currentTarget: "Current target: {name}",
      noTarget: "No active target",
      save: "Save",
      saving: "Saving...",
      saved: "Saved!",
      saveFailed: "Save failed",
      copyCommand: "Copy Claude Code launch command",
      copyCommandDesc: "Pastes into a terminal session.",
      copied: "Copied!",
    },
    antigravity: {
      reviewerPolicyTitle: "Select Implementation Review AI",
      reviewerPolicyDesc: "Multi-select supported. Each selected AI performs a review",
      reviewerPolicyDisabled: "Disabled",
      reviewerPolicyDisabledDesc: "Do not invoke Codex CLI or DeepSeek Harness.",
      reviewerPolicyCodexOnly: "Codex CLI only",
      reviewerPolicyCodexOnlyDesc: "Use Codex CLI for independent review. DeepSeek Harness is not invoked.",
      reviewerPolicyCodexPlusDeepseek: "Codex CLI + DeepSeek Harness",
      reviewerPolicyCodexPlusDeepseekDesc: "Use both Codex CLI and DeepSeek Harness for independent review.",
      reviewerPolicyUpdateRequiredNotice: "Workflow Skills must be installed or updated to support external reviewer policy.",
      poverelloPanelTitle: "Poverello Operational Settings",
      poverelloPanelDesc: "Direct operational panel for external review and coding settings.",
      reviewerPresetTitle: "Review Configuration Preset",
      reviewerPresetFast: "Fast",
      reviewerPresetFastDesc: "Fast review: Luna / Medium + Flash / Low",
      reviewerPresetStandard: "Standard",
      reviewerPresetStandardDesc: "Balanced review: Terra / High + Flash / High",
      reviewerPresetStrict: "Strict",
      reviewerPresetStrictDesc: "Strict review: Sol / High + Pro / Max",
      reviewerPresetCustom: "Custom",
      reviewerCodexTitle: "Codex Reviewer",
      reviewerDeepseekTitle: "DeepSeek Reviewer",
      reviewerModel: "Model",
      reviewerReasoningEffort: "Reasoning Effort",
      reviewerEffortLow: "Low",
      reviewerEffortMedium: "Medium",
      reviewerEffortHigh: "High",
      reviewerEffortXhigh: "XHigh",
      reviewerEffortMax: "Max",
      reviewerEffortNone: "Off",
      reviewerSaveSuccess: "Reviewer settings saved",
      reviewerSaveButton: "Save Review Settings",
      priorityReviewerTitle: "Priority Reviewer",
      priorityReviewerDesc: "Arbitrator if both reviewers reach conflicting verdicts. Does not alter execution order or terminate early.",
      priorityCodexCli: "Codex CLI",
      priorityDeepSeek: "DeepSeek Harness",
      priorityReviewerRequired: "Please select a Priority Reviewer to complete configuration.",
      priorityReviewerMigrationNotice: "Policy update required (schema v4). Please select a Priority Reviewer and save.",
      priorityReviewerNotSelected: "Not selected (required)",
    },
    antigravityRules: {
      tabTitle: "Antigravity Rules",
      panelTitle: "Antigravity Nerf Settings",
      panelSubtitle: "Reduce excessive exploration and verification in Antigravity to streamline coding tasks.",
      mode: {
        title: "Preset",
        presetStandard: "Gemini 3.8 Standard",
        presetLightweight: "Gemini 3.7 Equivalent (Lightweight)",
        presetCustom: "Custom",
        descStandard: "Disables automatic activation (manual invocation only) and applies standard, unrestricted settings across all four axes.",
        descLightweight: "A Poverello preset modeled after Gemini 3.7 Flash's lightweight coding behavior. Prioritizes direct implementation over expansive exploration and heavy verification (does not change the underlying model).",
        descCustom: "Customized configuration with individual settings for web search, verbosity, exploration, verification, and auto-activation.",
      },
      status: {
        synced: "Synced",
        notApplied: "Not Applied",
        externalDrift: "External Changes",
        legacyFile: "Existing File",
        unmanaged: "Custom File",
        example: "Preview",
        managedSynced: "Status: Managed and synced",
        managedDrifted: "Status: Managed — external changes detected",
        legacyPoverello: "Status: Legacy Poverello file — migration required",
        unmanagedCustom: "Status: Unmanaged custom file",
        absent: "Status: Rule file not present",
        unknown: "Status: Unknown",
      },
      autoActivation: {
        title: "Auto Activation",
        enabled: "Enabled",
        disabled: "Disabled",
        descEnabled: "Automatically activates when task involves software implementation.",
        descDisabled: "Manual invocation only via @pov-direct.",
        desc: "Automatically activate for implementation & bug fixes. When OFF, rules apply only when @pov-direct is mentioned (Skill manual execution via /pov-direct is always available).",
      },
      webResearch: {
        title: "Web Research",
        unrestricted: "Unrestricted",
        requestedOrNecessary: "Requested or Necessary",
        requestedOnly: "Requested Only",
        descUnrestricted: "Normal judgment: search whenever it improves correctness.",
        descRequestedOrNecessary: "Search only when requested or strictly necessary for implementation.",
        descRequestedOnly: "Perform web searches only when explicitly requested by user.",
      },
      verbosity: {
        title: "Response Verbosity",
        minimal: "Minimal",
        concise: "Concise",
        standard: "Standard",
        detailed: "Detailed",
        descStandard: "Standard explanation: explain non-obvious trade-offs and decisions.",
        descConcise: "Concise summaries without extra explanation.",
        descMinimal: "Minimal output: code changes only without prose.",
        descDetailed: "Detailed rationale and comprehensive step-by-step documentation.",
      },
      exploration: {
        title: "Repository Exploration",
        minimal: "Minimal",
        standard: "Standard",
        detailed: "Detailed",
        descStandard: "Inspect direct dependencies and immediate callers/callees.",
        descMinimal: "Modify target file only without reading callers or dependencies.",
        descDetailed: "Deep repository scan across call graphs and test hierarchies.",
      },
      verification: {
        title: "Verification",
        focused: "Focused",
        standard: "Standard",
        broad: "Broad",
        descStandard: "Verify changed behavior plus affected module tests.",
        descFocused: "Run only the most specific unit test covering the change.",
        descBroad: "Run full workspace test suite and integration tests.",
      },
      advanced: {
        title: "Advanced Details",
        rulePath: "Rule Path:",
        ruleSize: "Rule Size:",
        budgetWarning: "(Warning: Exceeds recommended Antigravity rule budget)",
        rulePreview: "Rule Preview:",
      },
      ruleFile: {
        title: "Rule File",
        managedBadge: "Managed",
        previewTitle: "Settings Preview",
        sizeLabel: "Expanded rule size",
      },
      actions: {
        apply: "Save & Apply",
        openFolder: "Open Rules Folder",
        resetDefaults: "Reset to Defaults",
      },
      modal: {
        unmanagedWarning: "An unmanaged rule file was detected. Do you want to adopt it (preserving content with backup) or overwrite it?",
        adopt: "Adopt (with backup)",
        overwrite: "Overwrite (with backup)",
        cancel: "Cancel",
        overwriteTitle: "Overwrite Custom Rule?",
        overwriteDesc: "The existing rule file was modified outside Poverello. Applying will overwrite your custom changes with managed settings.",
        btnOverwriteApply: "Overwrite & Apply",
        migrateTitle: "Migrate Legacy Rule?",
        migrateDesc: "A legacy Poverello rule file was found. Applying will upgrade it to the new managed format.",
        btnMigrateApply: "Migrate & Apply",
      },
    },
    codexSkillsRules: {
      priorityArbitrationDescription: "After all selected reviewers have returned verdicts, the priority reviewer determines the final outcome if verdicts disagree. Review failure, incomplete reviews, or unresolved blocking findings cannot be overridden by priority.",
      priorityOrderCodexFirst: "After all selected reviewers have returned verdicts, the priority reviewer determines the final outcome if verdicts disagree. Review failure, incomplete reviews, or unresolved blocking findings cannot be overridden by priority.",
      priorityOrderExternalFirst: "After all selected reviewers have returned verdicts, the priority reviewer determines the final outcome if verdicts disagree. Review failure, incomplete reviews, or unresolved blocking findings cannot be overridden by priority.",
      modeCodexSelfOnly: "Codex Self-Review",
      reviewerDeepseek: "DeepSeek Harness",
      reviewerGemini: "Gemini CLI",
      priorityLabel: "Priority Reviewer",
    },
    planFolder: {
      title: "Plan Folder Location",
      antigravityTitle: "Plan Folder Location",
      codexTitle: "Plan Folder Location",
      desc: "Configure the base project directory to open when clicking the 'Plan Folder' button.",
      btnSelectFolder: "Select Folder",
      btnReset: "Reset",
      currentPathLabel: "Current Path:",
      notConfigured: "Not configured (auto-detected)",
      inputPlaceholder: "Unconfigured (enter project path or select folder)",
    },
  };

  return {
    useTranslation: () => ({
      t: (key: string, vars?: Record<string, string>) => {
        let obj: unknown = en;
        for (const part of key.split(".")) {
          obj = (obj as Record<string, unknown>)?.[part];
        }
        let result = (typeof obj === "string" ? obj : key) as string;
        if (vars) {
          for (const [k, v] of Object.entries(vars)) {
            result = result.replace(`{${k}}`, v);
          }
        }
        return result;
      },
      lang: "en",
    }),
    LanguageProvider: ({ children }: { children: React.ReactNode }) => children,
    LanguageContext: { Provider: ({ children }: { children: React.ReactNode }) => children },
    AVAILABLE_LANGS: ["en"],
  };
});

// ── builtinOpenRouter mock ────────────────────────────────────────

vi.mock("./config/builtinOpenRouter", () => {
  // Minimal registry — just enough for tests to find models.
  const BUILTIN_OPENROUTER_MODELS: Record<string, unknown> = {
    "deepseek/deepseek-v4.1-flash": {
      displayName: "DeepSeek V4.1 Flash",
      vendor: "deepseek",
      pricingUpdatedAt: "2026-09-10",
      capabilities: {
        supports_vision: true,
        supports_video: false,
        supports_image_url: true,
        supports_image_base64: true,
        supports_video_url: false,
        supports_video_base64: false,
        force_thinking: false,
        thinking: "default",
        thinkingModePolicy: "toggleable",
        supportsReasoningEffort: true,
        reasoningEffortOptions: ["low", "high", "max"],
      },
      pricing: {
        inputPerMillionUsd: 0.15,
        outputPerMillionUsd: 0.60,
      },
      pricingNoteKey: "modelPricing.notes.openrouterPricing",
    },
    "deepseek/deepseek-v4-flash-0731": {
      displayName: "DeepSeek V4 Flash 0731",
      vendor: "deepseek",
      pricingUpdatedAt: "2026-08-14",
      capabilities: {
        supports_vision: false,
        supports_video: false,
        supports_image_url: false,
        supports_image_base64: false,
        supports_video_url: false,
        supports_video_base64: false,
        force_thinking: false,
        thinking: "default",
        thinkingModePolicy: "toggleable",
        supportsReasoningEffort: true,
        reasoningEffortOptions: ["high", "max"],
      },
      pricing: {
        inputPerMillionUsd: 0.05,
        outputPerMillionUsd: 0.16,
        cacheReadPerMillionUsd: 0.013,
      },
      pricingNoteKey: "modelPricing.notes.openrouterPricing",
    },
    "deepseek/deepseek-v4-pro-0813": {
      displayName: "DeepSeek V4 Pro 0813",
      vendor: "deepseek",
      pricingUpdatedAt: "2026-08-14",
      capabilities: {
        supports_vision: false,
        supports_video: false,
        supports_image_url: false,
        supports_image_base64: false,
        supports_video_url: false,
        supports_video_base64: false,
        force_thinking: false,
        thinking: "default",
        thinkingModePolicy: "toggleable",
        supportsReasoningEffort: true,
        reasoningEffortOptions: ["high", "max"],
      },
      pricing: {
        inputPerMillionUsd: 0.66,
        outputPerMillionUsd: 1.98,
      },
      pricingNoteKeys: [
        "modelPricing.notes.openrouterPricing",
        "modelPricing.notes.deepseekV4ProGoingAway",
      ],
    },
    "poolside/laguna-s-2.1": {
      displayName: "Laguna S 2.1",
      vendor: "poolside",
      pricingUpdatedAt: "2026-09-12",
      capabilities: {
        supports_vision: false,
        supports_video: false,
        force_thinking: false,
        thinking: "thinking_mode",
        thinkingModePolicy: "forced",
        supportsReasoningEffort: true,
        forcedThinkingOptions: ["max", "off"],
      },
      pricing: {
        inputPerMillionUsd: 0.09,
        outputPerMillionUsd: 0.18,
        cacheReadPerMillionUsd: 0.009,
        regularInputPerMillionUsd: 0.10,
        regularOutputPerMillionUsd: 0.20,
        regularCacheReadPerMillionUsd: 0.01,
      },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56Promotion"],
    },
    "poolside/laguna-xs-2.1": {
      displayName: "Laguna XS 2.1",
      vendor: "poolside",
      pricingUpdatedAt: "2026-07-25",
      capabilities: {
        supports_vision: false,
        supports_video: false,
        force_thinking: false,
        thinking: "thinking_mode",
        thinkingModePolicy: "forced",
        supportsReasoningEffort: false,
        forcedThinkingOptions: ["on", "off"],
      },
    },
    "poolside/laguna-s-2.1:free": {
      displayName: "Laguna S 2.1 (Free)",
      vendor: "poolside",
      pricingUpdatedAt: "2026-07-25",
      capabilities: {
        supports_vision: false, supports_video: false,
        force_thinking: false, thinking: "thinking_mode",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["max", "off"],
      },
    },
    "poolside/laguna-xs-2.1:free": {
      displayName: "Laguna XS 2.1 (Free)",
      vendor: "poolside",
      pricingUpdatedAt: "2026-07-25",
      capabilities: {
        supports_vision: false, supports_video: false,
        force_thinking: false, thinking: "thinking_mode",
        thinkingModePolicy: "forced", supportsReasoningEffort: false,
        forcedThinkingOptions: ["on", "off"],
      },
    },
    "tencent/hy4": {
      displayName: "Hy4",
      vendor: "tencent",
      pricingUpdatedAt: "2026-11-08",
      capabilities: {
        supportsVision: true,
        supportsImageUrl: true,
        supportsImageBase64: true,
        supportsReasoningEffort: true,
        thinking: "high",
        thinkingModePolicy: "toggleable",
        reasoningEffortOptions: ["high"],
        forcedThinkingOptions: ["off", "high"],
      },
      pricingNoteKey: "modelPricing.notes.openrouterPricing",
      pricing: {
        inputPerMillionUsd: 0.417,
        outputPerMillionUsd: 1.251,
        cacheReadPerMillionUsd: 0.021,
        regularInputPerMillionUsd: 0.834,
        regularOutputPerMillionUsd: 2.501,
        regularCacheReadPerMillionUsd: 0.042,
      },
    },
    "tencent/hy4-preview": {
      displayName: "Hy4 Preview",
      vendor: "tencent",
      pricingUpdatedAt: "2026-10-13",
      capabilities: {
        supportsReasoningEffort: true,
        thinking: "high",
        thinkingModePolicy: "toggleable",
        reasoningEffortOptions: ["high"],
        forcedThinkingOptions: ["off", "high"],
      },
      pricingNoteKey: "modelPricing.notes.openrouterPricing",
    },
    "tencent/hy3": {
      displayName: "Hy3",
      vendor: "tencent",
      pricingUpdatedAt: "2026-09-12",
      capabilities: {
        supportsReasoningEffort: true,
        thinking: "thinking_mode",
        thinkingModePolicy: "forced",
        forcedThinkingOptions: ["low", "high", "off"],
      },
      pricing: {
        inputPerMillionUsd: 0.0825,
        outputPerMillionUsd: 0.33,
        cacheReadPerMillionUsd: 0.02063,
      },
      pricingNoteKey: "modelPricing.notes.openrouterPricing",
    },
    "tencent/hy3:free": {
      displayName: "Hy3 (Free)",
      vendor: "tencent",
      pricingUpdatedAt: "2026-07-01",
      capabilities: {
        supportsReasoningEffort: true,
        thinking: "thinking_mode",
        thinkingModePolicy: "forced",
        forcedThinkingOptions: ["low", "high", "off"],
      },
    },
    "openai/gpt-6.2-sol": {
      displayName: "GPT-6.2 Sol",
      vendor: "openai",
      pricingUpdatedAt: "2026-11-18",
      pricing: { inputPerMillionUsd: 2.0, outputPerMillionUsd: 10.0, cacheReadPerMillionUsd: 0.1 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: true, thinking: "default",
        thinkingModePolicy: "thinking_only", supportsReasoningEffort: true,
        reasoningEffortOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6.2-sol-pro": {
      displayName: "GPT-6.2 Sol Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-11-18",
      pricing: { inputPerMillionUsd: 2.0, outputPerMillionUsd: 10.0, cacheReadPerMillionUsd: 0.1 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: true, thinking: "default",
        thinkingModePolicy: "thinking_only", supportsReasoningEffort: true,
        reasoningEffortOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6.2-astra": {
      displayName: "GPT-6.2 Astra",
      vendor: "openai",
      pricingUpdatedAt: "2026-11-18",
      pricing: { inputPerMillionUsd: 8.0, outputPerMillionUsd: 40.0, cacheReadPerMillionUsd: 0.4 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: true, thinking: "default",
        thinkingModePolicy: "thinking_only", supportsReasoningEffort: true,
        reasoningEffortOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6.2-astra-pro": {
      displayName: "GPT-6.2 Astra Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-11-18",
      pricing: { inputPerMillionUsd: 8.0, outputPerMillionUsd: 40.0, cacheReadPerMillionUsd: 0.4 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: true, thinking: "default",
        thinkingModePolicy: "thinking_only", supportsReasoningEffort: true,
        reasoningEffortOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6.1-sol": {
      displayName: "GPT-6.1 Sol",
      vendor: "openai",
      pricingUpdatedAt: "2026-10-13",
      pricing: { inputPerMillionUsd: 2.0, outputPerMillionUsd: 10.0, cacheReadPerMillionUsd: 0.1 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6.1-sol-pro": {
      displayName: "GPT-6.1 Sol Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-10-13",
      pricing: { inputPerMillionUsd: 2.0, outputPerMillionUsd: 10.0, cacheReadPerMillionUsd: 0.1 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6.1-terra": {
      displayName: "GPT-6.1 Terra",
      vendor: "openai",
      pricingUpdatedAt: "2026-11-01",
      pricing: { inputPerMillionUsd: 1.0, outputPerMillionUsd: 5.0, cacheReadPerMillionUsd: 0.05 },
      pricingNoteKeys: [
        "modelPricing.notes.openrouterPricing",
        "modelPricing.notes.gpt61TerraLongContext",
      ],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        reasoningEffortOptions: ["none", "low", "medium", "high", "xhigh", "max"],
        forcedThinkingOptions: ["none", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6.1-terra-pro": {
      displayName: "GPT-6.1 Terra Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-11-01",
      pricing: { inputPerMillionUsd: 1.0, outputPerMillionUsd: 5.0, cacheReadPerMillionUsd: 0.05 },
      pricingNoteKeys: [
        "modelPricing.notes.openrouterPricing",
        "modelPricing.notes.gpt61TerraLongContext",
        "modelPricing.notes.gpt61TerraProReasoning",
      ],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: true, thinking: "default",
        thinkingModePolicy: "thinking_only", supportsReasoningEffort: false,
        forcedReasoningMode: "pro",
      },
    },
    "openai/gpt-6-sol": {
      displayName: "GPT-6 Sol",
      vendor: "openai",
      pricingUpdatedAt: "2026-10-13",
      pricing: { inputPerMillionUsd: 2.0, outputPerMillionUsd: 10.0, cacheReadPerMillionUsd: 0.2 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6-sol-pro": {
      displayName: "GPT-6 Sol Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-10-13",
      pricing: { inputPerMillionUsd: 2.0, outputPerMillionUsd: 10.0, cacheReadPerMillionUsd: 0.2 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6-luna": {
      displayName: "GPT-6 Luna",
      vendor: "openai",
      pricingUpdatedAt: "2026-10-13",
      pricing: { inputPerMillionUsd: 0.1, outputPerMillionUsd: 0.5, cacheReadPerMillionUsd: 0.01 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["off", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6-luna-pro": {
      displayName: "GPT-6 Luna Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-10-13",
      pricing: { inputPerMillionUsd: 0.1, outputPerMillionUsd: 0.5, cacheReadPerMillionUsd: 0.01 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["off", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6-astra": {
      displayName: "GPT-6 Astra",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: { inputPerMillionUsd: 10.0, outputPerMillionUsd: 50.0 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-6-astra-pro": {
      displayName: "GPT-6 Astra Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: { inputPerMillionUsd: 10.0, outputPerMillionUsd: 50.0 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: true, thinking: "default",
        thinkingModePolicy: "thinking_only", supportsReasoningEffort: false,
      },
    },
    "openai/gpt-astra-latest": {
      displayName: "GPT Astra Latest",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: { inputPerMillionUsd: 10.0, outputPerMillionUsd: 50.0 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-5.6-sol": {
      displayName: "GPT-5.6 Sol",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: {
        inputPerMillionUsd: 2.0,
        outputPerMillionUsd: 10.0,
        cacheReadPerMillionUsd: 0.2,
        regularInputPerMillionUsd: 4.0,
        regularOutputPerMillionUsd: 20.0,
        regularCacheReadPerMillionUsd: 0.4,
      },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56Promotion", "modelPricing.notes.gpt56LongContext"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["off", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-5.6-sol-pro": {
      displayName: "GPT-5.6 Sol Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: {
        inputPerMillionUsd: 2.0,
        outputPerMillionUsd: 10.0,
        cacheReadPerMillionUsd: 0.2,
        regularInputPerMillionUsd: 4.0,
        regularOutputPerMillionUsd: 20.0,
        regularCacheReadPerMillionUsd: 0.4,
      },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56Promotion", "modelPricing.notes.gpt56LongContext"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["off", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-5.6-terra": {
      displayName: "GPT-5.6 Terra",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: { inputPerMillionUsd: 2.0, outputPerMillionUsd: 12.0, cacheReadPerMillionUsd: 0.2 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56LongContext"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["off", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-5.6-terra-pro": {
      displayName: "GPT-5.6 Terra Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: { inputPerMillionUsd: 2.0, outputPerMillionUsd: 12.0, cacheReadPerMillionUsd: 0.2 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56LongContext"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["off", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-5.6-luna": {
      displayName: "GPT-5.6 Luna",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: { inputPerMillionUsd: 0.2, outputPerMillionUsd: 1.2, cacheReadPerMillionUsd: 0.02 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56LongContext"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["off", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "openai/gpt-5.6-luna-pro": {
      displayName: "GPT-5.6 Luna Pro",
      vendor: "openai",
      pricingUpdatedAt: "2026-09-12",
      pricing: { inputPerMillionUsd: 0.2, outputPerMillionUsd: 1.2, cacheReadPerMillionUsd: 0.02 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56LongContext"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["off", "low", "medium", "high", "xhigh", "max"],
      },
    },
    "google/gemini-3.1-pro-preview": {
      displayName: "Gemini 3.1 Pro Preview",
      vendor: "google",
      pricingUpdatedAt: "2026-08-18",
      pricing: { inputPerMillionUsd: 2, outputPerMillionUsd: 12, cacheReadPerMillionUsd: 0.2 },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high"],
      },
    },
    "google/gemini-3.7-flash": {
      displayName: "Gemini 3.7 Flash",
      vendor: "google",
      pricingUpdatedAt: "2026-09-12",
      pricing: {
        inputPerMillionUsd: 0.75,
        outputPerMillionUsd: 3.75,
        cacheReadPerMillionUsd: 0.075,
        regularInputPerMillionUsd: 1.50,
        regularOutputPerMillionUsd: 7.50,
        regularCacheReadPerMillionUsd: 0.15,
      },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56Promotion"],
      capabilities: {
        supports_vision: true, supports_video: false,
        force_thinking: false, thinking: "reasoning_effort",
        thinkingModePolicy: "forced", supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high"],
      },
    },
    "google/gemini-3.8-flash": {
      displayName: "Gemini 3.8 Flash",
      vendor: "google",
      pricingUpdatedAt: "2026-09-12",
      pricing: {
        inputPerMillionUsd: 0.75,
        outputPerMillionUsd: 3.75,
        cacheReadPerMillionUsd: 0.075,
        regularInputPerMillionUsd: 1.50,
        regularOutputPerMillionUsd: 7.50,
        regularCacheReadPerMillionUsd: 0.15,
      },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56Promotion"],
      capabilities: {
        supports_vision: true,
        supports_video: false,
        force_thinking: false,
        thinking: "reasoning_effort",
        thinkingModePolicy: "forced",
        supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high"],
      },
    },
    "stepfun/step-3.7-flash": {
      displayName: "Step 3.7 Flash",
      vendor: "stepfun",
      pricingUpdatedAt: "2026-09-12",
      capabilities: {
        supports_vision: true,
        supports_video: false,
        supports_image_url: true,
        supports_image_base64: true,
        supports_video_url: false,
        supports_video_base64: false,
        force_thinking: false,
        thinking: "reasoning_effort",
        thinkingModePolicy: "forced",
        supportsReasoningEffort: true,
        forcedThinkingOptions: ["low", "medium", "high"],
      },
      pricing: {
        inputPerMillionUsd: 0.16,
        outputPerMillionUsd: 0.92,
        regularInputPerMillionUsd: 0.20,
        regularOutputPerMillionUsd: 1.15,
      },
      pricingNoteKeys: ["modelPricing.notes.openrouterPricing", "modelPricing.notes.gpt56Promotion"],
    },
    "anthropic/claude-opus-5.5": {
      displayName: "Claude Opus 5.5",
      vendor: "anthropic",
      pricingUpdatedAt: "2026-10-12",
      capabilities: {
        supports_vision: true,
        supports_video: false,
        supports_image_url: true,
        supports_image_base64: true,
        force_thinking: false,
        thinking: "default",
        thinkingModePolicy: "thinking_only",
        supportsReasoningEffort: false,
      },
    },
    "anthropic/claude-sonnet-5.5": {
      displayName: "Claude Sonnet 5.5",
      vendor: "anthropic",
      pricingUpdatedAt: "2026-10-12",
      capabilities: {
        supports_vision: true,
        supports_video: false,
        supports_image_url: true,
        supports_image_base64: true,
        force_thinking: false,
        thinking: "default",
        thinkingModePolicy: "thinking_only",
        supportsReasoningEffort: false,
      },
    },
    "anthropic/claude-haiku-5.5": {
      displayName: "Claude Haiku 5.5",
      vendor: "anthropic",
      pricingUpdatedAt: "2026-10-12",
      capabilities: {
        supports_vision: true,
        supports_video: false,
        supports_image_url: true,
        supports_image_base64: true,
        force_thinking: false,
        thinking: "default",
        thinkingModePolicy: "toggleable",
        supportsReasoningEffort: false,
      },
    },
    "anthropic/claude-fable-5.1": {
      displayName: "Claude Fable 5.1",
      vendor: "anthropic",
      pricingUpdatedAt: "2026-10-12",
      capabilities: {
        supports_vision: true,
        supports_video: false,
        supports_image_url: true,
        supports_image_base64: true,
        force_thinking: false,
        thinking: "default",
        thinkingModePolicy: "thinking_only",
        supportsReasoningEffort: false,
      },
    },
    "openrouter/auto": {
      displayName: "Auto",
      vendor: "openrouter",
      pricingUpdatedAt: "2026-01-01",
      capabilities: {},
    },
  };

  function getOpenRouterModelDisplayName(modelId: string): string {
    return (BUILTIN_OPENROUTER_MODELS[modelId] as { displayName?: string })?.displayName ?? modelId;
  }

  function getOpenRouterVendorModels(vendorId: string): string[] {
    const normVendor = vendorId.toLowerCase();
    return Object.entries(BUILTIN_OPENROUTER_MODELS)
      .filter(([id, entry]) => (entry as { vendor?: string }).vendor?.toLowerCase() === normVendor && !id.includes(":batch"))
      .map(([id]) => id);
  }

  function getOpenRouterProfileVendor(profile?: {
    id?: string;
    display_name?: string;
    models?: Record<string, { upstream_model?: string }>;
    model_map?: Record<string, string>;
  }): string | null {
    if (!profile) return null;
    const name = (profile.display_name || "").toLowerCase();
    if (name.includes("chatgpt") || name.includes("openai")) return "openai";
    if (name.includes("gemini") || name.includes("google")) return "google";
    if (name.includes("deepseek")) return "deepseek";
    if (name.includes("laguna") || name.includes("poolside")) return "poolside";
    if (name.includes("hy3") || name.includes("hy4") || name.includes("tencent")) return "tencent";
    if (name.includes("inclusionai") || name.includes("ring") || name.includes("ling")) return "inclusionai";
    if (name.includes("stepfun") || name.includes("step")) return "stepfun";
    if (name.includes("anthropic")) return "anthropic";

    const upstreamList: string[] = [];
    if (profile.models) {
      upstreamList.push(...Object.values(profile.models).map((m) => m?.upstream_model || ""));
    }
    if (profile.model_map) {
      upstreamList.push(...Object.values(profile.model_map));
    }
    for (const m of upstreamList) {
      if (!m) continue;
      if (m.startsWith("openai/")) return "openai";
      if (m.startsWith("google/")) return "google";
      if (m.startsWith("deepseek/")) return "deepseek";
      if (m.startsWith("poolside/")) return "poolside";
      if (m.startsWith("tencent/")) return "tencent";
      if (m.startsWith("inclusionai/")) return "inclusionai";
      if (m.startsWith("stepfun/")) return "stepfun";
    }
    return null;
  }

  function getOpenRouterModelsForProfile(profile?: {
    id?: string;
    display_name?: string;
    models?: Record<string, { upstream_model?: string }>;
    model_map?: Record<string, string>;
  }): string[] {
    const vendor = getOpenRouterProfileVendor(profile);
    const models: string[] = [];
    if (vendor) {
      models.push(...getOpenRouterVendorModels(vendor));
    }
    if (profile?.models) {
      const list = Object.values(profile.models)
        .map((m) => m?.upstream_model)
        .filter((m): m is string => typeof m === "string" && m.length > 0 && !m.includes(":batch"));
      for (const m of list) {
        if (!models.includes(m)) {
          models.push(m);
        }
      }
    }
    if (models.length === 0) {
      models.push("deepseek/deepseek-r1", "google/gemini-3.7-flash", "anthropic/claude-3.7-sonnet");
    }
    return models;
  }

  function getVisibleOpenRouterModels(): string[] {
    return Object.keys(BUILTIN_OPENROUTER_MODELS).filter((id) => !id.includes(":batch"));
  }

  return {
    BUILTIN_OPENROUTER_MODELS,
    getOpenRouterModelDisplayName,
    getOpenRouterVendorModels,
    getOpenRouterProfileVendor,
    getOpenRouterModelsForProfile,
    getVisibleOpenRouterModels,
  };
});
