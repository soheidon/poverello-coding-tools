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
  });
});
