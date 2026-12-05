import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import AgentOptPanel from "./AgentOptPanel";
import type { NerfEngineOverview } from "../types";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

function renderDiagnostic(state: string, event: string | null = null) {
  const overview = {
    global_hook_diagnostic: {
      state,
      plugin_version: state === "risk_pattern_detected" ? "0.1.2" : null,
      event,
    },
    workspace_targets: [],
    target_resolution_errors: [],
  } as unknown as NerfEngineOverview;

  return render(
    <AgentOptPanel
      overview={overview}
      busy={false}
      onRefreshOverview={async () => undefined}
      onError={() => undefined}
      onSuccess={() => undefined}
    />,
  );
}

describe("AgentOptPanel global hook diagnostic", () => {
  it("shows concise risk summary in normal view and keeps technical details collapsed by default", () => {
    renderDiagnostic("risk_pattern_detected", "PreToolUse");

    const card = screen.getByTestId("agentopt-global-hook-diagnostic");
    expect(card).toHaveTextContent("agentOpt.globalHooks.status.risk_pattern_detected");
    expect(card).toHaveTextContent("agentOpt.globalHooks.event");
    expect(screen.getByTestId("agentopt-global-hook-risk-summary")).toHaveTextContent(
      "agentOpt.globalHooks.riskSummary",
    );
    expect(screen.getByTestId("btn-disable-wt-agent-hooks")).toBeInTheDocument();
    expect(card).not.toHaveTextContent("agentOpt.globalHooks.diagnosticReadOnly");

    const details = screen.getByTestId("agentopt-global-hook-details") as HTMLDetailsElement;
    expect(details.open).toBe(false);
    expect(screen.getByText("agy plugin disable wt-agent-hooks")).not.toBeVisible();

    fireEvent.click(screen.getByTestId("agentopt-global-hook-details-summary"));
    expect(details.open).toBe(true);
    expect(screen.getByText("agy plugin disable wt-agent-hooks")).toBeVisible();
    expect(details).toHaveTextContent("agentOpt.globalHooks.scope");
    expect(details).toHaveTextContent("agentOpt.globalHooks.riskDescription");
    expect(invoke).not.toHaveBeenCalled();
  });

  it("does not show a disable button when the global plugin is disabled (with or without defect)", () => {
    renderDiagnostic("disabled");

    const card = screen.getByTestId("agentopt-global-hook-diagnostic");
    expect(card).toHaveTextContent("agentOpt.globalHooks.status.disabled");
    expect(screen.getByTestId("agentopt-global-hook-disabled-notice")).toHaveTextContent(
      "agentOpt.globalHooks.disabledNonBlockingNotice",
    );
    expect(screen.getByTestId("agentopt-global-hook-disabled-notice")).not.toHaveTextContent(
      "agentOpt.globalHooks.disabledDefectStillPresent",
    );
    expect(screen.queryByTestId("btn-disable-wt-agent-hooks")).not.toBeInTheDocument();
    expect(screen.queryByText("agy plugin disable wt-agent-hooks")).not.toBeInTheDocument();
  });

  it("renders plugin_absent and cli_unavailable concisely without disable button", () => {
    const { unmount } = renderDiagnostic("plugin_absent");
    const absentCard = screen.getByTestId("agentopt-global-hook-diagnostic");
    expect(absentCard).toHaveTextContent("agentOpt.globalHooks.title");
    expect(absentCard).toHaveTextContent("agentOpt.globalHooks.status.plugin_absent");
    expect(screen.queryByTestId("btn-disable-wt-agent-hooks")).not.toBeInTheDocument();
    expect((screen.getByTestId("agentopt-global-hook-details") as HTMLDetailsElement).open).toBe(false);
    unmount();

    renderDiagnostic("cli_unavailable");
    const cliCard = screen.getByTestId("agentopt-global-hook-diagnostic");
    expect(cliCard).toHaveTextContent("agentOpt.globalHooks.status.cli_unavailable");
    expect(screen.queryByTestId("btn-disable-wt-agent-hooks")).not.toBeInTheDocument();
  });

  it("canceling global remediation does not call the backend", () => {
    renderDiagnostic("risk_pattern_detected", "PreToolUse");

    fireEvent.click(screen.getByTestId("btn-disable-wt-agent-hooks"));
    expect(screen.getByTestId("modal-disable-wt-agent-hooks")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("btn-cancel-disable-wt-agent-hooks"));

    expect(screen.queryByTestId("modal-disable-wt-agent-hooks")).not.toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("requires confirmation, invokes the dedicated command, and refreshes status", async () => {
    const refresh = vi.fn().mockResolvedValue(undefined);
    const onError = vi.fn();
    const onSuccess = vi.fn();
    vi.mocked(invoke).mockResolvedValue({ state: "disabled" });
    render(
      <AgentOptPanel
        overview={{ global_hook_diagnostic: { state: "risk_pattern_detected", plugin_version: "0.1.2", event: "PreToolUse" }, workspace_targets: [], target_resolution_errors: [] } as unknown as NerfEngineOverview}
        busy={false}
        onRefreshOverview={refresh}
        onError={onError}
        onSuccess={onSuccess}
      />,
    );

    fireEvent.click(screen.getByTestId("btn-disable-wt-agent-hooks"));
    expect(invoke).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("btn-confirm-disable-wt-agent-hooks"));

    await waitFor(() => expect(invoke).toHaveBeenCalledWith("disable_wt_agent_hooks_global"));
    await waitFor(() => expect(refresh).toHaveBeenCalledTimes(1));
    expect(onError).toHaveBeenCalledWith(null);
    expect(onSuccess).toHaveBeenCalledWith("agentOpt.globalHooks.disableSuccess");
  });

  it("shows non-blocking notice and WTA caveat when disabled with known defect", () => {
    render(
      <AgentOptPanel
        overview={{
          global_hook_diagnostic: {
            state: "disabled",
            plugin_version: "0.1.2",
            event: "PreToolUse",
            installed: true,
            enabled: false,
            has_known_json_defect: true,
            version_status: "defective_v0_1_2",
          },
          workspace_targets: [],
          target_resolution_errors: [],
        } as unknown as NerfEngineOverview}
        busy={false}
        onRefreshOverview={async () => undefined}
        onError={() => undefined}
        onSuccess={() => undefined}
      />,
    );

    expect(screen.getByTestId("agentopt-global-hook-disabled-notice")).toHaveTextContent(
      "agentOpt.globalHooks.disabledNonBlockingNotice",
    );
    expect(screen.getByTestId("agentopt-global-hook-disabled-notice")).toHaveTextContent(
      "agentOpt.globalHooks.disabledDefectSummary",
    );
    expect(screen.getByTestId("agentopt-global-hook-disabled-notice")).not.toHaveTextContent(
      "agentOpt.globalHooks.disabledDefectStillPresent",
    );
    const details = screen.getByTestId("agentopt-global-hook-details") as HTMLDetailsElement;
    expect(details.open).toBe(false);
    expect(screen.getByTestId("agentopt-global-hook-disabled-defect-detail")).not.toBeVisible();
    expect(screen.getByTestId("agentopt-global-hook-wta-caveat")).not.toBeVisible();
    fireEvent.click(screen.getByTestId("agentopt-global-hook-details-summary"));
    expect(details.open).toBe(true);
    expect(screen.getByTestId("agentopt-global-hook-disabled-defect-detail")).toBeVisible();
    expect(screen.getByTestId("agentopt-global-hook-disabled-defect-detail")).toHaveTextContent(
      "agentOpt.globalHooks.disabledDefectStillPresent",
    );
    expect(screen.getByTestId("agentopt-global-hook-wta-caveat")).toBeVisible();
    expect(screen.getByTestId("agentopt-global-hook-wta-caveat")).toHaveTextContent(
      "agentOpt.globalHooks.wtaSyncCaveat",
    );
    expect(screen.queryByTestId("btn-disable-wt-agent-hooks")).not.toBeInTheDocument();
  });

  it("shows partial fix notice for v0.1.3 and repair button for registered workspaces", async () => {
    vi.mocked(invoke).mockResolvedValue({});
    const refresh = vi.fn().mockResolvedValue(undefined);
    const onSuccess = vi.fn();
    render(
      <AgentOptPanel
        overview={{
          cli: { installed: true, supported_version: true },
          global_hook_diagnostic: {
            state: "unverified",
            plugin_version: "0.1.3",
            event: null,
            installed: true,
            enabled: true,
            has_known_json_defect: false,
            version_status: "known_json_fixed_v0_1_3",
          },
          workspace_targets: [
            {
              project_slot_id: "primary",
              repository_path: "C:/repo",
              workspace_path: "C:/repo",
              use_agent_opt: true,
              manual_workspace: null,
              inspection: {
                workspace_path: "C:/repo",
                state: "ready",
                registered: true,
                unregistered_files_detected: false,
                config: null,
                detail: null,
              },
            },
          ],
          target_resolution_errors: [],
        } as unknown as NerfEngineOverview}
        busy={false}
        onRefreshOverview={refresh}
        onError={() => undefined}
        onSuccess={onSuccess}
      />,
    );

    const details = screen.getByTestId("agentopt-global-hook-details") as HTMLDetailsElement;
    expect(details.open).toBe(false);
    expect(screen.getByTestId("agentopt-global-hook-v013-notice")).not.toBeVisible();
    fireEvent.click(screen.getByTestId("agentopt-global-hook-details-summary"));
    expect(details.open).toBe(true);
    expect(screen.getByTestId("agentopt-global-hook-v013-notice")).toBeVisible();
    expect(screen.getByTestId("agentopt-global-hook-v013-notice")).toHaveTextContent(
      "agentOpt.globalHooks.v013PartialFixNotice",
    );
    fireEvent.click(screen.getByTestId("btn-repair-agentopt-workspace"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("repair_agent_opt_workspace", {
        workspacePath: "C:/repo",
      }),
    );
  });
});
