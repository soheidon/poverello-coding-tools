import { describe, it, expect } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import AutocodeStageMatrix, { shortenModelName } from "./AutocodeStageMatrix";
import { LanguageProvider } from "../i18n";
import type { AutocodeSurfaceStageRouting, AutocodeDisplayCandidates } from "../types";

function makeRouting(): AutocodeSurfaceStageRouting {
  return {
    schema_version: 1,
    stages: {
      plan_create: {
        state: "enabled",
        assignees: [{ executor_id: "antigravity_cli", model_id: "gemini-4-neon-high", reasoning_effort: "high" }],
      },
      plan_review: {
        state: "enabled",
        assignees: [{ executor_id: "codex_cli", model_id: "gpt-6-luna", reasoning_effort: "medium" }],
        adaptive: false,
      },
      plan_revise: {
        state: "enabled",
        assignees: [{ executor_id: "antigravity_session", model_id: null, reasoning_effort: null }],
      },
      plan_rereview: {
        state: "off",
        assignees: [],
        adaptive: false,
        last_valid_assignees: [{ executor_id: "codex_cli", model_id: "gpt-6-luna", reasoning_effort: "high" }],
      },
      implement: {
        state: "enabled",
        assignees: [{ executor_id: "antigravity_cli", model_id: "gemini-helium-medium", reasoning_effort: "medium" }],
      },
      impl_review: {
        state: "enabled",
        assignees: [{ executor_id: "codex_cli", model_id: "gpt-6-luna", reasoning_effort: "high" }],
        adaptive: false,
      },
      impl_revise: {
        state: "enabled",
        assignees: [{ executor_id: "antigravity_session", model_id: null, reasoning_effort: null }],
      },
      impl_rereview: {
        state: "off",
        assignees: [],
        adaptive: false,
      },
    },
  };
}

const agyModels = [
  { id: "gemini-4-neon-high", display_name: "Gemini Neon (High)", short_name: "Neon", effort_suffix: "high", supports_effort: true },
  { id: "gemini-4-neon-medium", display_name: "Gemini Neon (Medium)", short_name: "Neon", effort_suffix: "medium", supports_effort: true },
  { id: "gemini-helium-medium", display_name: "Gemini Helium (Medium)", short_name: "Helium", effort_suffix: "medium", supports_effort: true },
  { id: "gemini-pro-orchestrator-neon", display_name: "Orchestrator (Neon)", short_name: "Orchestrator (Neon)", effort_suffix: null, supports_effort: false },
];

describe("AutocodeStageMatrix", () => {
  it("shortens model display names properly", () => {
    expect(shortenModelName("GPT-6 Luna", "gpt-6-luna")).toBe("6 Luna");
    expect(shortenModelName("Gemini Neon (High)", "gemini-4-neon-high")).toBe("Neon");
    expect(shortenModelName("GPT-6.1 Terra", "gpt-6.1-terra")).toBe("6.1 Terra");
    expect(shortenModelName("DeepSeek-V4.1-Flash-1214", "deepseek-flash")).toBe("flash");
    expect(shortenModelName("DeepSeek V4 Pro 0813", "deepseek-v4-pro")).toBe("pro0813");
    expect(shortenModelName("Orchestrator (Neon)", "gemini-pro-orchestrator-neon")).toBe("Orch (Neon)");
  });

  it("restores session button without CLI suffix and shows session info popover", () => {
    render(
      <LanguageProvider>
        <AutocodeStageMatrix surface="antigravity" initialRouting={makeRouting()} initialAgyModels={agyModels} />
      </LanguageProvider>,
    );
    expect(screen.getByTestId("stage-exec-plan_create-0-antigravity_session")).toBeTruthy();
    expect(screen.getByTestId("stage-exec-plan_create-0-antigravity_cli").textContent).toBe("Antigravity");
    expect(screen.getByTestId("stage-exec-plan_review-0-codex_cli").textContent).toBe("Codex");

    expect(screen.queryByTestId("stage-session-info-popover")).toBeNull();
    fireEvent.click(screen.getByTestId("stage-session-info-btn"));
    expect(screen.getByTestId("stage-session-info-popover")).toBeTruthy();
  });

  it("keeps plan_review and impl_review efforts independent (A02)", () => {
    render(
      <LanguageProvider>
        <AutocodeStageMatrix surface="antigravity" initialRouting={makeRouting()} initialAgyModels={agyModels} />
      </LanguageProvider>,
    );
    expect(screen.getByTestId("stage-effort-plan_review-0-medium").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-effort-impl_review-0-high").getAttribute("aria-pressed")).toBe("true");

    fireEvent.click(screen.getByTestId("stage-effort-impl_review-0-xhigh"));
    expect(screen.getByTestId("stage-effort-impl_review-0-xhigh").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-effort-plan_review-0-medium").getAttribute("aria-pressed")).toBe("true");
  });

  it("hides model/effort/adaptive on OFF and restores previous assignees on re-enable (A05)", () => {
    render(
      <LanguageProvider>
        <AutocodeStageMatrix surface="antigravity" initialRouting={makeRouting()} initialAgyModels={agyModels} />
      </LanguageProvider>,
    );
    // plan_rereview starts OFF
    expect(screen.getByTestId("stage-off-plan_rereview").getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByTestId("stage-adaptive-plan_rereview")).toBeNull();

    // Re-enable Codex CLI => restores gpt-6-luna / high
    fireEvent.click(screen.getByTestId("stage-exec-plan_rereview-0-codex_cli"));
    expect(screen.getByTestId("stage-effort-plan_rereview-0-high").getAttribute("aria-pressed")).toBe("true");
  });

  it("renders Antigravity models as buttons defaulting to Neon, Carbon, Helium, Hydrogen", () => {
    const models = [
      { id: "gemini-4-neon-high", display_name: "Gemini Neon (High)", short_name: "Neon", effort_suffix: "high", supports_effort: true },
      { id: "gemini-4-carbon-high", display_name: "Gemini Carbon (High)", short_name: "Carbon", effort_suffix: "high", supports_effort: true },
      { id: "gemini-helium-medium", display_name: "Gemini Helium (Medium)", short_name: "Helium", effort_suffix: "medium", supports_effort: true },
      { id: "gemini-4-hydrogen-high", display_name: "Gemini Hydrogen (High)", short_name: "Hydrogen", effort_suffix: "high", supports_effort: true },
      { id: "gemini-pro-orchestrator-neon", display_name: "Orchestrator (Neon)", short_name: "Orchestrator (Neon)", effort_suffix: null, supports_effort: false },
      { id: "claude-opus-5-5-high", display_name: "Claude Opus 5.5 (High)", short_name: "Opus 5.5", effort_suffix: "high", supports_effort: true },
    ];
    render(
      <LanguageProvider>
        <AutocodeStageMatrix surface="antigravity" initialRouting={makeRouting()} initialAgyModels={models} />
      </LanguageProvider>,
    );
    expect(screen.queryByTestId("stage-model-select-plan_create-0")).toBeNull();
    expect(screen.getByTestId("stage-model-plan_create-0-gemini-4-neon-high").textContent).toBe("Neon");
    expect(screen.getByTestId("stage-model-plan_create-0-gemini-4-carbon-high").textContent).toBe("Carbon");
    expect(screen.getByTestId("stage-model-plan_create-0-gemini-helium-medium").textContent).toBe("Helium");
    expect(screen.getByTestId("stage-model-plan_create-0-gemini-4-hydrogen-high").textContent).toBe("Hydrogen");
    expect(screen.queryByTestId("stage-model-plan_create-0-gemini-pro-orchestrator-neon")).toBeNull();
    expect(screen.queryByTestId("stage-model-plan_create-0-claude-opus-5-5-high")).toBeNull();
  });

  it("renders Codex default 4 models (6.3 Astra, 6.2 Sol, 6.1 Terra, 6 Luna) with Ultra effort", () => {
    render(
      <LanguageProvider>
        <AutocodeStageMatrix surface="antigravity" initialRouting={makeRouting()} initialAgyModels={agyModels} />
      </LanguageProvider>,
    );
    expect(screen.getByTestId("stage-model-plan_review-0-gpt-6.3-astra").textContent).toBe("6.3 Astra");
    expect(screen.getByTestId("stage-model-plan_review-0-gpt-6.2-sol").textContent).toBe("6.2 Sol");
    expect(screen.getByTestId("stage-model-plan_review-0-gpt-6.1-terra").textContent).toBe("6.1 Terra");
    expect(screen.getByTestId("stage-model-plan_review-0-gpt-6-luna").textContent).toBe("6 Luna");
    expect(screen.queryByTestId("stage-model-plan_review-0-gpt-6.1-sol")).toBeNull();
    expect(screen.queryByTestId("stage-model-plan_review-0-gpt-6.2-astra")).toBeNull();
    // 6.3 Astra supports Ultra effort
    fireEvent.click(screen.getByTestId("stage-model-plan_review-0-gpt-6.3-astra"));
    expect(screen.getByTestId("stage-effort-plan_review-0-ultra")).toBeTruthy();
  });

  it("applies Adaptive preset and switches back to Custom on manual edit", () => {
    render(
      <LanguageProvider>
        <AutocodeStageMatrix surface="antigravity" initialRouting={makeRouting()} initialAgyModels={agyModels} />
      </LanguageProvider>,
    );
    expect(screen.getByTestId("stage-mode-custom").getAttribute("aria-pressed")).toBe("true");

    fireEvent.click(screen.getByTestId("stage-mode-adaptive"));
    expect(screen.getByTestId("stage-mode-adaptive").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-model-plan_create-0-gemini-4-neon-high").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-effort-plan_create-0-medium").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-model-plan_review-0-gpt-6-luna").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-effort-plan_review-0-medium").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-model-plan_revise-0-gemini-4-neon-high").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-effort-plan_revise-0-medium").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-exec-implement-0-antigravity_session").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-model-impl_review-0-gpt-6-luna").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-effort-impl_review-0-medium").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-exec-impl_revise-0-antigravity_session").getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByTestId("stage-adaptive-plan_review")).toBeNull();
    expect(screen.getByTestId("stage-off-plan_rereview").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("stage-off-impl_rereview").getAttribute("aria-pressed")).toBe("true");

    // Manual edit switches back to Custom
    fireEvent.click(screen.getByTestId("stage-effort-plan_review-0-high"));
    expect(screen.getByTestId("stage-mode-custom").getAttribute("aria-pressed")).toBe("true");
  });

  it("preserves hidden in-use model assignment with In use badge (A07)", () => {
    const candidates: AutocodeDisplayCandidates = {
      schema_version: 1,
      enabled_executors: ["antigravity_cli", "codex_cli", "antigravity_session"],
      models_by_executor: {
        codex_cli: ["gpt-6.2-sol"], // gpt-6-luna hidden while still assigned!
      },
    };
    render(
      <LanguageProvider>
        <AutocodeStageMatrix
          surface="antigravity"
          initialRouting={makeRouting()}
          initialCandidates={candidates}
          initialAgyModels={agyModels}
        />
      </LanguageProvider>,
    );
    expect(screen.getByTestId("stage-model-inuse-plan_review-0")).toBeTruthy();
  });

  it("uses codex_cli executors when Adaptive mode is clicked on codex surface", () => {
    render(
      <LanguageProvider>
        <AutocodeStageMatrix
          surface="codex"
          initialRouting={makeRouting()}
          initialCandidates={{
            schema_version: 1,
            enabled_executors: ["codex_session", "codex_cli", "antigravity_cli", "deepseek_harness"],
            models_by_executor: {},
          }}
          initialAgyModels={agyModels}
        />
      </LanguageProvider>,
    );

    fireEvent.click(screen.getByTestId("stage-mode-adaptive"));

    expect(
      screen.getByTestId("stage-exec-plan_create-0-codex_cli").getAttribute("aria-pressed"),
    ).toBe("true");
    expect(
      screen.getByTestId("stage-exec-implement-0-codex_cli").getAttribute("aria-pressed"),
    ).toBe("true");
  });
});
