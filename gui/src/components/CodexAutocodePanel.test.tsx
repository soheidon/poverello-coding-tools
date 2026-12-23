import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import CodexAutocodePanel from "./CodexAutocodePanel";
import { LanguageProvider } from "../i18n";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

function defaultRouting() {
  return {
    schema_version: 1,
    stages: {
      plan_create: { state: "enabled", assignees: [{ executor_id: "codex_cli", model_id: "gpt-6.3-astra", reasoning_effort: "high" }] },
      plan_review: { state: "enabled", assignees: [{ executor_id: "codex_cli", model_id: "gpt-6-luna", reasoning_effort: "high" }], adaptive: false },
      plan_revise: { state: "enabled", assignees: [{ executor_id: "codex_cli", model_id: "gpt-6.2-sol", reasoning_effort: "medium" }] },
      plan_rereview: { state: "off", assignees: [], adaptive: false },
      implement: { state: "enabled", assignees: [{ executor_id: "codex_cli", model_id: "gpt-6.2-sol", reasoning_effort: "medium" }] },
      impl_review: { state: "enabled", assignees: [{ executor_id: "codex_cli", model_id: "gpt-6-luna", reasoning_effort: "high" }], adaptive: false },
      impl_revise: { state: "enabled", assignees: [{ executor_id: "codex_cli", model_id: "gpt-6.2-sol", reasoning_effort: "medium" }] },
      impl_rereview: { state: "off", assignees: [], adaptive: false },
    },
  };
}

function installMocks() {
  mockInvoke.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case "get_codex_review_settings":
        return {
          schema_version: 6,
          review_mode: "codex_self_only",
          reviewers: { codex: false, gemini: false, deepseek: false },
          priority_reviewer: "codex",
          gemini_cli_enabled: false,
          build_reviewers: ["codex"],
          unconfirmed_migration: false,
        };
      case "get_workflow_role_assignment":
        return { assignment: null, legacy_conflict: false, conflict_sources: [] };
      case "get_project_registry":
        return { projects: [], pending_conflicts: [] };
      case "get_autocode_stage_routing":
        return defaultRouting();
      case "get_autocode_display_candidates":
        return {
          schema_version: 1,
          enabled_executors: ["antigravity_session", "antigravity_cli", "codex_session", "codex_cli", "deepseek_harness"],
          models_by_executor: {},
        };
      case "list_antigravity_cli_models":
        return [];
      default:
        return null;
    }
  });
}

describe("CodexAutocodePanel (v0.29.0 unified stage matrix)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders unified AutocodeStageMatrix for codex surface without legacy duplicate controls", async () => {
    installMocks();
    render(
      <LanguageProvider>
        <CodexAutocodePanel />
      </LanguageProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("autocode-stage-matrix-codex")).toBeTruthy();
    });
    expect(screen.queryByTestId("planner-role-group")).toBeNull();
    expect(screen.queryByTestId("reviser-role-group")).toBeNull();
    expect(screen.queryByTestId("reviewer-toggle-codex")).toBeNull();
    expect(screen.getByTestId("stage-mode-toggle-codex")).toBeTruthy();
    expect(screen.getByTestId("stage-row-plan_create-0")).toBeTruthy();
    expect(screen.getByTestId("stage-row-impl_review-0")).toBeTruthy();
    expect(screen.getByTestId("codex-rules-skills-panel")).toBeTruthy();
    expect(screen.queryByTestId("codex-agentopt-panel")).toBeNull();
    expect(screen.queryByTestId("open-display-candidates-link")).toBeNull();
  });

  it("displays review error banner when get_codex_review_settings fails", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_codex_review_settings") {
        throw new Error("Unsupported schema_version 6");
      }
      if (cmd === "get_autocode_stage_routing") return defaultRouting();
      if (cmd === "get_autocode_display_candidates") {
        return {
          schema_version: 1,
          enabled_executors: ["codex_session", "codex_cli", "antigravity_cli", "deepseek_harness"],
          models_by_executor: {},
        };
      }
      if (cmd === "get_project_registry") return { projects: [], pending_conflicts: [] };
      if (cmd === "get_workflow_role_assignment") return { assignment: null, legacy_conflict: false, conflict_sources: [] };
      if (cmd === "list_antigravity_cli_models") return [];
      return null;
    });

    render(
      <LanguageProvider>
        <CodexAutocodePanel />
      </LanguageProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("codex-review-error-banner")).toBeTruthy();
    });
    expect(screen.getByTestId("codex-review-error-banner").textContent).toContain(
      "Unsupported schema_version 6",
    );
  });

  it("displays migration banner when unconfirmed_migration is true", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_codex_review_settings") {
        return {
          schema_version: 6,
          review_mode: "codex_self_only",
          reviewers: { codex: false, gemini: false, deepseek: false },
          priority_reviewer: "codex",
          gemini_cli_enabled: false,
          build_reviewers: ["codex"],
          unconfirmed_migration: true,
        };
      }
      if (cmd === "get_autocode_stage_routing") return defaultRouting();
      if (cmd === "get_autocode_display_candidates") {
        return {
          schema_version: 1,
          enabled_executors: ["codex_session", "codex_cli", "antigravity_cli", "deepseek_harness"],
          models_by_executor: {},
        };
      }
      if (cmd === "get_project_registry") return { projects: [], pending_conflicts: [] };
      if (cmd === "get_workflow_role_assignment") return { assignment: null, legacy_conflict: false, conflict_sources: [] };
      if (cmd === "list_antigravity_cli_models") return [];
      return null;
    });

    render(
      <LanguageProvider>
        <CodexAutocodePanel />
      </LanguageProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("codex-migration-banner")).toBeTruthy();
    });
    expect(screen.getByTestId("codex-confirm-migration-btn")).toBeTruthy();
  });

  it("displays Codex global rules and skills status summaries in the companion section", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      switch (cmd) {
        case "get_codex_review_settings":
          return {
            schema_version: 6,
            review_mode: "codex_self_only",
            reviewers: { codex: false, gemini: false, deepseek: false },
            priority_reviewer: "codex",
            gemini_cli_enabled: false,
            build_reviewers: ["codex"],
            unconfirmed_migration: false,
          };
        case "get_codex_global_rules_status":
          return {
            codex_home: "C:\\Users\\test\\.codex",
            agents_md_path: "C:\\Users\\test\\.codex\\AGENTS.md",
            state: "Installed",
            is_shadowed: false,
            shadowed_by: null,
            detail_message: null,
            resolution_error: null,
          };
        case "get_codex_skills_status":
          return {
            skills_dir: "C:\\Users\\test\\.codex\\skills",
            skills: [
              { name: "pov-full-cycle", display_name: "POV Full Cycle", description: "", state: "Installed", path: "", discovery_verified: true, detail_message: null, has_backup: false },
              { name: "pov-plan-only", display_name: "POV Plan Only", description: "", state: "UpdateAvailable", path: "", discovery_verified: true, detail_message: null, has_backup: false },
            ],
            legacy_quarantines: [],
            quarantine_scan_error: null,
            resolution_error: null,
          };
        case "get_autocode_stage_routing":
          return defaultRouting();
        case "get_autocode_display_candidates":
          return {
            schema_version: 1,
            enabled_executors: ["codex_session", "codex_cli", "antigravity_cli", "deepseek_harness"],
            models_by_executor: {},
          };
        case "get_project_registry":
          return { projects: [], pending_conflicts: [] };
        case "get_workflow_role_assignment":
          return { assignment: null, legacy_conflict: false, conflict_sources: [] };
        case "list_antigravity_cli_models":
          return [];
        default:
          return null;
      }
    });

    render(
      <LanguageProvider>
        <CodexAutocodePanel />
      </LanguageProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("codex-rules-skills-summary")).toBeTruthy();
    });
    expect(screen.getByTestId("codex-rules-status-summary").textContent).toContain("Installed");
    expect(screen.getByTestId("codex-skills-status-summary").textContent).toContain("1/2");
  });
});
