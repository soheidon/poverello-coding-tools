import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import ExternalReviewCard from "./ExternalReviewCard";
import { LanguageProvider } from "../i18n";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

function defaultRouting() {
  return {
    schema_version: 1,
    stages: {
      plan_create: { state: "enabled", assignees: [{ executor_id: "antigravity_cli", model_id: "gemini-4-neon-high", reasoning_effort: "high" }] },
      plan_review: { state: "enabled", assignees: [{ executor_id: "codex_cli", model_id: "gpt-6-luna", reasoning_effort: "high" }], adaptive: false },
      plan_revise: { state: "enabled", assignees: [{ executor_id: "antigravity_cli", model_id: "gemini-4-neon-high", reasoning_effort: "medium" }] },
      plan_rereview: { state: "off", assignees: [], adaptive: false },
      implement: { state: "enabled", assignees: [{ executor_id: "antigravity_cli", model_id: "gemini-helium-medium", reasoning_effort: "medium" }] },
      impl_review: { state: "enabled", assignees: [{ executor_id: "codex_cli", model_id: "gpt-6-luna", reasoning_effort: "high" }], adaptive: false },
      impl_revise: { state: "enabled", assignees: [{ executor_id: "antigravity_cli", model_id: "gemini-helium-medium", reasoning_effort: "medium" }] },
      impl_rereview: { state: "off", assignees: [], adaptive: false },
    },
  };
}

function installDefaultMocks(overrides?: { compliant?: boolean; unconfirmedMigration?: boolean }) {
  mockInvoke.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case "get_reviewer_policy":
        return {
          schema_version: 7,
          policy: "codex_only",
          build_reviewers: ["codex"],
          codex: { model: "gpt-6-luna", reasoning_effort: "high" },
          unconfirmed_migration: overrides?.unconfirmedMigration ?? false,
          content_hash: "hash-1",
        };
      case "get_workflow_skills_policy_status":
        return { compliant: overrides?.compliant ?? true, details: [] };
      case "get_codex_account_info":
        return null;
      case "get_workflow_role_assignment":
        return { assignment: null, legacy_conflict: false, conflict_sources: [] };
      case "get_project_registry":
        return { projects: [], pending_conflicts: [] };
      case "get_antigravity_permission_modes":
        return { plans: {}, hook_conflicts: [] };
      case "get_autocode_stage_routing":
        return defaultRouting();
      case "get_autocode_display_candidates":
        return {
          schema_version: 1,
          enabled_executors: ["antigravity_session", "antigravity_cli", "codex_session", "codex_cli", "deepseek_harness"],
          models_by_executor: {},
        };
      case "list_antigravity_cli_models":
        return [
          { id: "gemini-4-neon-high", display_name: "Gemini Neon (High)", short_name: "Neon", effort_suffix: "high", supports_effort: true },
          { id: "gemini-helium-medium", display_name: "Gemini Helium (Medium)", short_name: "Helium", effort_suffix: "medium", supports_effort: true },
        ];
      default:
        return null;
    }
  });
}

describe("ExternalReviewCard (v0.29.0 unified stage matrix)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders unified AutocodeStageMatrix without legacy duplicate role/reviewer controls", async () => {
    installDefaultMocks();
    render(
      <LanguageProvider>
        <ExternalReviewCard />
      </LanguageProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("autocode-stage-matrix-antigravity")).toBeTruthy();
    });
    expect(screen.queryByTestId("planner-role-group")).toBeNull();
    expect(screen.queryByTestId("reviser-role-group")).toBeNull();
    expect(screen.queryByTestId("reviewer-policy-group")).toBeNull();
    expect(screen.getByTestId("stage-mode-toggle-antigravity")).toBeTruthy();
    expect(screen.getByTestId("stage-row-plan_create-0")).toBeTruthy();
    expect(screen.getByTestId("stage-row-impl_review-0")).toBeTruthy();
  });

  it("displays non-compliant workflow skills warning when not compliant", async () => {
    installDefaultMocks({ compliant: false });
    render(
      <LanguageProvider>
        <ExternalReviewCard />
      </LanguageProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText(/⚠/)).toBeTruthy();
    });
  });

  it("displays migration banner when unconfirmed_migration is true", async () => {
    installDefaultMocks({ unconfirmedMigration: true });
    render(
      <LanguageProvider>
        <ExternalReviewCard />
      </LanguageProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("reviewer-migration-banner")).toBeTruthy();
    });
  });
});
