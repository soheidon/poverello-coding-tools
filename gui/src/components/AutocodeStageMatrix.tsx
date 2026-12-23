import { useState, useEffect, useCallback, useMemo, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "../i18n";
import type {
  AutocodeStageId,
  AutocodeExecutorId,
  StageAssigneeConfig,
  StageRoutingConfig,
  AutocodeSurfaceStageRouting,
  AutocodeDisplayCandidates,
  AgyModelEntry,
} from "../types";
import { getCodexReviewerModels, getDeepSeekReviewerModels } from "../modelCapabilities";

export const ALL_AUTOCODE_STAGES: AutocodeStageId[] = [
  "plan_create",
  "plan_review",
  "plan_revise",
  "plan_rereview",
  "implement",
  "impl_review",
  "impl_revise",
  "impl_rereview",
];

export const REVIEW_STAGES = new Set<AutocodeStageId>([
  "plan_review",
  "plan_rereview",
  "impl_review",
  "impl_rereview",
]);

export const DEFAULT_ANTIGRAVITY_MODEL_SHORT_NAMES = new Set([
  "Neon",
  "Carbon",
  "Helium",
  "Hydrogen",
]);

export const DEFAULT_CODEX_MODEL_IDS = new Set([
  "gpt-6.3-astra",
  "gpt-6.2-sol",
  "gpt-6.1-terra",
  "gpt-6-luna",
]);

export const CODEX_MODEL_ORDER = [
  "gpt-6.3-astra",
  "gpt-6.2-astra",
  "gpt-6.2-sol",
  "gpt-6.1-terra",
  "gpt-6.1-sol",
  "gpt-6-astra",
  "gpt-6-sol",
  "gpt-6-luna",
  "gpt-5.6-luna",
];

export interface ModelChoice {
  id: string;
  allIds?: string[];
  shortName: string;
  fullName: string;
  supportedEfforts: string[];
  supportsEffort: boolean;
  unavailableReason?: string;
}

export function shortenModelName(displayName: string, id: string): string {
  const clean = displayName
    .replace(/^GPT-/, "")
    .replace(/^Gemini\s+/, "")
    .replace(/^Claude\s+/, "")
    .replace(/^DeepSeek[- ]+V4\.1[- ]+Flash.*$/i, "flash")
    .replace(/^DeepSeek[- ]+V4[- ]+Pro[- ]*0813$/i, "pro0813")
    .replace(/^DeepSeek[- ]+V4[- ]+Pro.*$/i, "pro")
    .replace(/^Orchestrator\s*\(/i, "Orch (")
    .replace(/\s*\((Low|Medium|High|XHigh|Max|None)\)$/i, "")
    .trim();
  return clean || id;
}

const EFFORT_ORDER = ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

function sortEfforts(efforts: string[]): string[] {
  return [...efforts].sort((a, b) => {
    const ai = EFFORT_ORDER.indexOf(a.toLowerCase());
    const bi = EFFORT_ORDER.indexOf(b.toLowerCase());
    return (ai === -1 ? 99 : ai) - (bi === -1 ? 99 : bi);
  });
}

function formatEffortLabel(effort: string): string {
  switch (effort.toLowerCase()) {
    case "xhigh":
      return "XHigh";
    case "low":
      return "Low";
    case "medium":
      return "Medium";
    case "high":
      return "High";
    case "max":
      return "Max";
    case "ultra":
      return "Ultra";
    case "none":
      return "None";
    default:
      return effort;
  }
}

export interface AutocodeStageMatrixProps {
  surface: "antigravity" | "codex";
  onOpenDisplayCandidates?: () => void;
  /** Optional injected loader/saver for deterministic tests */
  initialRouting?: AutocodeSurfaceStageRouting;
  initialCandidates?: AutocodeDisplayCandidates;
  initialAgyModels?: AgyModelEntry[];
}

const DEFAULT_EXECUTORS_FOR_SURFACE = (
  surface: "antigravity" | "codex",
  isReview: boolean,
): AutocodeExecutorId[] => {
  const base: AutocodeExecutorId[] =
    surface === "antigravity"
      ? ["antigravity_session", "antigravity_cli", "codex_cli"]
      : ["codex_session", "codex_cli", "antigravity_cli"];
  if (isReview) {
    base.push("deepseek_harness");
  }
  return base;
};

function executorLabel(id: AutocodeExecutorId, t: (k: any) => string): string {
  switch (id) {
    case "antigravity_session":
    case "codex_session":
      return t("stageMatrix.exec.session") || "Session";
    case "antigravity_cli":
      return "Antigravity";
    case "codex_cli":
      return "Codex";
    case "deepseek_harness":
      return "DeepSeek";
    case "gemini_cli":
      return "Gemini";
  }
}

function executorRouteHint(id: AutocodeExecutorId, t: (k: any) => string): string {
  switch (id) {
    case "antigravity_session":
    case "codex_session":
      return t("stageMatrix.currentSession") || "Current session";
    case "antigravity_cli":
      return "agy CLI";
    case "codex_cli":
      return "codex exec";
    case "deepseek_harness":
      return "dsh headless";
    case "gemini_cli":
      return "gemini CLI";
  }
}

function stageLabel(id: AutocodeStageId, t: (k: any) => string): string {
  switch (id) {
    case "plan_create":
      return t("stageMatrix.stage.planCreate") || "Plan Create";
    case "plan_review":
      return t("stageMatrix.stage.planReview") || "Plan Review";
    case "plan_revise":
      return t("stageMatrix.stage.planRevise") || "Plan Revise";
    case "plan_rereview":
      return t("stageMatrix.stage.planRereview") || "Plan Re-review";
    case "implement":
      return t("stageMatrix.stage.implement") || "Implement";
    case "impl_review":
      return t("stageMatrix.stage.implReview") || "Impl Review";
    case "impl_revise":
      return t("stageMatrix.stage.implRevise") || "Impl Revise";
    case "impl_rereview":
      return t("stageMatrix.stage.implRereview") || "Impl Re-review";
  }
}

export default function AutocodeStageMatrix({
  surface,
  onOpenDisplayCandidates,
  initialRouting,
  initialCandidates,
  initialAgyModels,
}: AutocodeStageMatrixProps) {
  const { t } = useTranslation();
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [compactMode, setCompactMode] = useState(false);

  const [routing, setRouting] = useState<AutocodeSurfaceStageRouting | null>(
    initialRouting ?? null,
  );
  const [candidates, setCandidates] = useState<AutocodeDisplayCandidates | null>(
    initialCandidates ?? null,
  );
  const [agyModels, setAgyModels] = useState<AgyModelEntry[]>(initialAgyModels ?? []);
  const [loading, setLoading] = useState(!initialRouting);
  const [saving, setSaving] = useState(false);
  const [showSessionInfo, setShowSessionInfo] = useState(false);
  const [routingMode, setRoutingMode] = useState<"adaptive" | "custom">("custom");
  const lastCustomRoutingRef = useRef<AutocodeSurfaceStageRouting | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [savedToast, setSavedToast] = useState(false);

  useEffect(() => {
    const el = containerRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width ?? 900;
      setCompactMode(width < 760);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const fetchAll = useCallback(async () => {
    try {
      setLoading(true);
      setError(null);
      const [r, c, m] = await Promise.all([
        invoke<AutocodeSurfaceStageRouting>("get_autocode_stage_routing", { surface }),
        invoke<AutocodeDisplayCandidates>("get_autocode_display_candidates").catch(() => null),
        invoke<AgyModelEntry[]>("list_antigravity_cli_models").catch(() => []),
      ]);
      if (r && r.stages) {
        setRouting(r);
      }
      if (c && Array.isArray(c.enabled_executors)) {
        setCandidates(c);
      }
      if (Array.isArray(m)) {
        setAgyModels(m);
      }
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [surface]);

  useEffect(() => {
    if (!initialRouting) {
      void fetchAll();
    }
  }, [fetchAll, initialRouting]);

  const codexCatalog = useMemo(() => getCodexReviewerModels(), []);
  const deepseekCatalog = useMemo(() => getDeepSeekReviewerModels(), []);

  const agyGroupedModels = useMemo<ModelChoice[]>(() => {
    const map = new Map<string, ModelChoice>();
    for (const entry of agyModels) {
      const shortName = shortenModelName(entry.short_name || entry.display_name, entry.id);
      const existing = map.get(shortName);
      if (!existing) {
        map.set(shortName, {
          id: entry.id,
          allIds: [entry.id],
          shortName,
          fullName: entry.display_name,
          supportedEfforts: entry.effort_suffix ? [entry.effort_suffix] : [],
          supportsEffort: entry.supports_effort,
        });
      } else {
        if (!existing.allIds?.includes(entry.id)) {
          existing.allIds = [...(existing.allIds ?? [existing.id]), entry.id];
        }
        if (entry.effort_suffix && !existing.supportedEfforts.includes(entry.effort_suffix)) {
          existing.supportedEfforts = sortEfforts([...existing.supportedEfforts, entry.effort_suffix]);
        }
      }
    }
    return Array.from(map.values());
  }, [agyModels]);

  const getModelsForExecutor = useCallback(
    (executorId: AutocodeExecutorId): ModelChoice[] => {
      let raw: ModelChoice[] = [];
      if (executorId === "codex_cli") {
        raw = codexCatalog
          .map((m) => ({
            id: m.id,
            shortName: shortenModelName(m.displayName, m.id),
            fullName: `${m.displayName} (${m.id})`,
            supportedEfforts: sortEfforts(m.supportedEfforts),
            supportsEffort: m.supportedEfforts.length > 0,
          }))
          .sort((a, b) => {
            const ai = CODEX_MODEL_ORDER.indexOf(a.id);
            const bi = CODEX_MODEL_ORDER.indexOf(b.id);
            return (ai === -1 ? 99 : ai) - (bi === -1 ? 99 : bi);
          });
      } else if (executorId === "deepseek_harness") {
        raw = deepseekCatalog.map((m) => ({
          id: m.id,
          shortName: shortenModelName(m.displayName, m.id),
          fullName: `${m.displayName} (${m.id})`,
          supportedEfforts: sortEfforts(m.supportedEfforts),
          supportsEffort: m.supportedEfforts.length > 0,
        }));
      } else if (executorId === "antigravity_cli") {
        raw = agyGroupedModels;
      }
      const allowed = candidates?.models_by_executor?.[executorId];
      if (allowed && allowed.length > 0) {
        return raw.filter((m) =>
          (m.allIds ?? [m.id]).some((id) => allowed.includes(id)) || allowed.includes(m.shortName),
        );
      }
      if (executorId === "antigravity_cli") {
        return raw.filter((m) => DEFAULT_ANTIGRAVITY_MODEL_SHORT_NAMES.has(m.shortName));
      }
      if (executorId === "codex_cli") {
        return raw.filter((m) => DEFAULT_CODEX_MODEL_IDS.has(m.id));
      }
      return raw;
    },
    [codexCatalog, deepseekCatalog, agyGroupedModels, candidates],
  );

  const persistRouting = useCallback(
    async (next: AutocodeSurfaceStageRouting) => {
      setRouting(next);
      if (initialRouting) return; // controlled test mode
      try {
        setSaving(true);
        setError(null);
        const saved = await invoke<AutocodeSurfaceStageRouting>("save_autocode_stage_routing", {
          surface,
          routing: next,
        });
        setRouting(saved);
        setSavedToast(true);
        setTimeout(() => setSavedToast(false), 2500);
      } catch (e: unknown) {
        setError(String(e));
      } finally {
        setSaving(false);
      }
    },
    [surface, initialRouting],
  );

  const updateStage = (stageId: AutocodeStageId, updater: (prev: StageRoutingConfig) => StageRoutingConfig) => {
    if (!routing) return;
    setRoutingMode("custom");
    const prev = routing.stages[stageId] ?? {
      state: "unset" as const,
      assignees: [],
      adaptive: REVIEW_STAGES.has(stageId) ? false : null,
    };
    const nextStage = updater(prev);
    const nextRouting = {
      ...routing,
      stages: {
        ...routing.stages,
        [stageId]: nextStage,
      },
    };
    lastCustomRoutingRef.current = nextRouting;
    void persistRouting(nextRouting);
  };

  const handleSelectMode = (mode: "adaptive" | "custom") => {
    if (!routing) return;
    if (mode === "custom") {
      setRoutingMode("custom");
      if (lastCustomRoutingRef.current) {
        void persistRouting(lastCustomRoutingRef.current);
      }
      return;
    }
    // Preserve current custom routing before applying preset.
    if (routingMode === "custom") {
      lastCustomRoutingRef.current = routing;
    }
    const neonModel = agyGroupedModels.find((m) => m.shortName === "Neon");
    const neonId = neonModel?.id ?? "gemini-4-neon-high";
    const codexAstra = codexCatalog.find((m) => m.id === "gpt-6.3-astra")?.id ?? "gpt-6.3-astra";
    const codexSol = codexCatalog.find((m) => m.id === "gpt-6.2-sol")?.id ?? "gpt-6.2-sol";
    const codexLuna = codexCatalog.find((m) => m.id === "gpt-6-luna")?.id ?? "gpt-6-luna";

    const preset: AutocodeSurfaceStageRouting =
      surface === "codex"
        ? {
            schema_version: routing.schema_version,
            stages: {
              plan_create: {
                state: "enabled",
                assignees: [{ executor_id: "codex_cli", model_id: codexAstra, reasoning_effort: "high" }],
                adaptive: null,
              },
              plan_review: {
                state: "enabled",
                assignees: [{ executor_id: "codex_cli", model_id: codexLuna, reasoning_effort: "high" }],
                adaptive: true,
              },
              plan_revise: {
                state: "enabled",
                assignees: [{ executor_id: "codex_cli", model_id: codexSol, reasoning_effort: "medium" }],
                adaptive: null,
              },
              plan_rereview: {
                state: "off",
                assignees: [],
                adaptive: false,
                last_valid_assignees: routing.stages.plan_rereview?.assignees?.length
                  ? routing.stages.plan_rereview.assignees
                  : routing.stages.plan_rereview?.last_valid_assignees ?? null,
              },
              implement: {
                state: "enabled",
                assignees: [{ executor_id: "codex_cli", model_id: codexSol, reasoning_effort: "medium" }],
                adaptive: null,
              },
              impl_review: {
                state: "enabled",
                assignees: [{ executor_id: "codex_cli", model_id: codexLuna, reasoning_effort: "high" }],
                adaptive: true,
              },
              impl_revise: {
                state: "enabled",
                assignees: [{ executor_id: "codex_cli", model_id: codexSol, reasoning_effort: "medium" }],
                adaptive: null,
              },
              impl_rereview: {
                state: "off",
                assignees: [],
                adaptive: false,
                last_valid_assignees: routing.stages.impl_rereview?.assignees?.length
                  ? routing.stages.impl_rereview.assignees
                  : routing.stages.impl_rereview?.last_valid_assignees ?? null,
              },
            },
          }
        : {
            schema_version: routing.schema_version,
            stages: {
              plan_create: {
                state: "enabled",
                assignees: [{ executor_id: "antigravity_cli", model_id: neonId, reasoning_effort: "medium" }],
                adaptive: null,
              },
              plan_review: {
                state: "enabled",
                assignees: [{ executor_id: "codex_cli", model_id: codexLuna, reasoning_effort: "medium" }],
                adaptive: true,
              },
              plan_revise: {
                state: "enabled",
                assignees: [{ executor_id: "antigravity_cli", model_id: neonId, reasoning_effort: "medium" }],
                adaptive: null,
              },
              plan_rereview: {
                state: "off",
                assignees: [],
                adaptive: false,
                last_valid_assignees: routing.stages.plan_rereview?.assignees?.length
                  ? routing.stages.plan_rereview.assignees
                  : routing.stages.plan_rereview?.last_valid_assignees ?? null,
              },
              implement: {
                state: "enabled",
                assignees: [{ executor_id: "antigravity_session" }],
                adaptive: null,
              },
              impl_review: {
                state: "enabled",
                assignees: [{ executor_id: "codex_cli", model_id: codexLuna, reasoning_effort: "medium" }],
                adaptive: true,
              },
              impl_revise: {
                state: "enabled",
                assignees: [{ executor_id: "antigravity_session" }],
                adaptive: null,
              },
              impl_rereview: {
                state: "off",
                assignees: [],
                adaptive: false,
                last_valid_assignees: routing.stages.impl_rereview?.assignees?.length
                  ? routing.stages.impl_rereview.assignees
                  : routing.stages.impl_rereview?.last_valid_assignees ?? null,
              },
            },
          };
    setRoutingMode("adaptive");
    void persistRouting(preset);
  };

  const handleSetOff = (stageId: AutocodeStageId) => {
    updateStage(stageId, (prev) => ({
      ...prev,
      state: "off",
      last_valid_assignees:
        prev.assignees.length > 0 ? prev.assignees : prev.last_valid_assignees ?? null,
      assignees: [],
      inherits_from: null,
    }));
  };

  const handleSelectExecutor = (
    stageId: AutocodeStageId,
    assigneeIdx: number,
    executorId: AutocodeExecutorId,
  ) => {
    updateStage(stageId, (prev) => {
      // Restore last valid assignees when re-enabling from OFF if matching executor
      if (prev.state === "off" && prev.last_valid_assignees?.length) {
        const match = prev.last_valid_assignees.find((a) => a.executor_id === executorId);
        if (match) {
          return {
            ...prev,
            state: "enabled",
            inherits_from: null,
            assignees: prev.last_valid_assignees,
          };
        }
      }
      const models = getModelsForExecutor(executorId);
      const firstModel = models[0];
      const nextAssignee: StageAssigneeConfig =
        executorId === "antigravity_session" || executorId === "codex_session"
          ? { executor_id: executorId, model_id: null, reasoning_effort: null }
          : {
              executor_id: executorId,
              model_id: firstModel?.id ?? null,
              reasoning_effort: firstModel?.supportsEffort
                ? firstModel.supportedEfforts[0] ?? null
                : null,
            };
      const base = prev.assignees.length > 0 ? [...prev.assignees] : [nextAssignee];
      base[assigneeIdx] = nextAssignee;
      return {
        ...prev,
        state: "enabled",
        inherits_from: null, // detaches on individual edit
        assignees: base,
      };
    });
  };

  const handleSelectModel = (stageId: AutocodeStageId, assigneeIdx: number, model: ModelChoice) => {
    updateStage(stageId, (prev) => {
      const nextAssignees = [...prev.assignees];
      const cur = nextAssignees[assigneeIdx];
      if (!cur) return prev;
      const keepEffort =
        cur.reasoning_effort && model.supportedEfforts.includes(cur.reasoning_effort)
          ? cur.reasoning_effort
          : model.supportsEffort
            ? model.supportedEfforts[0] ?? null
            : null;
      nextAssignees[assigneeIdx] = {
        ...cur,
        model_id: model.id,
        reasoning_effort: keepEffort,
      };
      return {
        ...prev,
        state: "enabled",
        inherits_from: null,
        assignees: nextAssignees,
      };
    });
  };

  const handleSelectEffort = (stageId: AutocodeStageId, assigneeIdx: number, effort: string) => {
    updateStage(stageId, (prev) => {
      const nextAssignees = [...prev.assignees];
      const cur = nextAssignees[assigneeIdx];
      if (!cur) return prev;
      nextAssignees[assigneeIdx] = { ...cur, reasoning_effort: effort };
      return {
        ...prev,
        state: "enabled",
        inherits_from: null,
        assignees: nextAssignees,
      };
    });
  };

  const handleRemoveAssignee = (stageId: AutocodeStageId, assigneeIdx: number) => {
    updateStage(stageId, (prev) => {
      const remaining = prev.assignees.filter((_, i) => i !== assigneeIdx);
      return {
        ...prev,
        state: remaining.length > 0 ? "enabled" : "off",
        last_valid_assignees: remaining.length === 0 ? prev.assignees : prev.last_valid_assignees,
        assignees: remaining,
      };
    });
  };

  if (loading && !routing) {
    return <div data-testid="autocode-stage-matrix-loading">Loading…</div>;
  }

  if (!routing || !routing.stages) {
    return error ? (
      <div role="alert" style={{ color: "#cf222e", fontSize: 12 }}>
        {error}
      </div>
    ) : null;
  }

  return (
    <div
      ref={containerRef}
      data-testid={`autocode-stage-matrix-${surface}`}
      style={{ display: "flex", flexDirection: "column", gap: 8 }}
    >
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 8,
          flexWrap: "wrap",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 6, position: "relative" }}>
          <div style={{ fontSize: 13, fontWeight: 700, color: "var(--text-primary)" }}>
            {t("stageMatrix.title") || "Autocode Stage Routing"}
          </div>
          <button
            type="button"
            data-testid="stage-session-info-btn"
            aria-label={t("stageMatrix.sessionInfoAria") || "About Current session vs CLI"}
            aria-expanded={showSessionInfo}
            onClick={() => setShowSessionInfo((prev) => !prev)}
            style={{
              background: "none",
              border: "none",
              padding: "1px 4px",
              cursor: "pointer",
              fontSize: 13,
              color: "var(--text-secondary, #57606a)",
              lineHeight: 1,
              borderRadius: 4,
            }}
          >
            ⓘ
          </button>
          {showSessionInfo && (
            <div
              role="tooltip"
              data-testid="stage-session-info-popover"
              style={{
                position: "absolute",
                top: "100%",
                left: 0,
                marginTop: 4,
                width: 340,
                maxWidth: "calc(100vw - 40px)",
                padding: "8px 12px",
                background: "#ffffff",
                border: "1px solid #d0d7de",
                borderRadius: 6,
                boxShadow: "0 4px 12px rgba(140, 149, 159, 0.25)",
                fontSize: 11,
                lineHeight: 1.5,
                color: "#24292f",
                zIndex: 100,
              }}
            >
              {t("stageMatrix.sessionInfoText") ||
                "Current session reuses the open chat context quickly, but keeps the window's active model. CLI executors (agy / codex exec) switch models automatically per stage in a separate process without sharing chat history."}
            </div>
          )}
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          {savedToast && (
            <span style={{ fontSize: 12, color: "#1a7f37", fontWeight: 500 }}>
              ✓ {t("antigravity.reviewerSaveSuccess") || "Saved"}
            </span>
          )}
          {saving && <span style={{ fontSize: 11, color: "#656d76" }}>…</span>}
          {onOpenDisplayCandidates && (
            <button
              type="button"
              onClick={onOpenDisplayCandidates}
              className="btn-link"
              data-testid="open-display-candidates-link"
              style={{
                background: "none",
                border: "none",
                color: "var(--color-primary, #0969da)",
                fontSize: 12,
                cursor: "pointer",
                padding: 0,
                textDecoration: "underline",
              }}
            >
              {t("stageMatrix.displayCandidatesLink") || "Display candidates"}
            </button>
          )}
          <div
            className="pov-segment-group"
            role="group"
            aria-label="Autocode routing mode"
            data-testid={`stage-mode-toggle-${surface}`}
            style={{ display: "inline-flex", flexWrap: "nowrap" }}
          >
            <button
              type="button"
              data-testid="stage-mode-adaptive"
              aria-pressed={routingMode === "adaptive"}
              onClick={() => handleSelectMode("adaptive")}
              className={`pov-segment-btn ${routingMode === "adaptive" ? "active" : ""}`}
              style={{ fontSize: 11, padding: "2px 8px", whiteSpace: "nowrap" }}
            >
              Adaptive
            </button>
            <button
              type="button"
              data-testid="stage-mode-custom"
              aria-pressed={routingMode === "custom"}
              onClick={() => handleSelectMode("custom")}
              className={`pov-segment-btn ${routingMode === "custom" ? "active" : ""}`}
              style={{ fontSize: 11, padding: "2px 8px", whiteSpace: "nowrap" }}
            >
              Custom
            </button>
          </div>
        </div>
      </div>

      {error && (
        <div
          role="alert"
          style={{
            padding: "6px 10px",
            background: "#ffebe9",
            border: "1px solid #ff8182",
            borderRadius: 6,
            color: "#cf222e",
            fontSize: 12,
          }}
        >
          {error}
        </div>
      )}

      {/* Column headers rendered once at top of the table */}
      <div
        role="table"
        aria-label={t("stageMatrix.title") || "Autocode Stage Routing"}
        style={{
          display: "grid",
          gridTemplateColumns: "max-content max-content max-content max-content",
          justifyContent: "start",
          gap: "6px 12px",
          alignItems: "center",
          fontSize: 12,
        }}
      >
        <div style={{ fontWeight: 600, color: "var(--text-secondary, #57606a)" }}>
          {t("stageMatrix.col.stage") || "Stage"}
        </div>
        <div style={{ fontWeight: 600, color: "var(--text-secondary, #57606a)" }}>
          {t("stageMatrix.col.executor") || "Executor"}
        </div>
        <div style={{ fontWeight: 600, color: "var(--text-secondary, #57606a)" }}>
          {t("stageMatrix.col.model") || "Model"}
        </div>
        <div style={{ fontWeight: 600, color: "var(--text-secondary, #57606a)" }}>
          {t("stageMatrix.col.effort") || "Effort"}
        </div>

        {ALL_AUTOCODE_STAGES.map((stageId) => {
          const isReview = REVIEW_STAGES.has(stageId);
          const cfg = routing.stages[stageId] ?? {
            state: "unset" as const,
            assignees: [],
            adaptive: isReview ? false : null,
          };
          const isOff = cfg.state === "off";
          const effectiveAssignees: StageAssigneeConfig[] =
            cfg.inherits_from && routing.stages[cfg.inherits_from]?.assignees?.length
              ? routing.stages[cfg.inherits_from].assignees
              : cfg.assignees;
          const rows: (StageAssigneeConfig | null)[] =
            isOff || effectiveAssignees.length === 0 ? [null] : effectiveAssignees;

          const baseExecutors = DEFAULT_EXECUTORS_FOR_SURFACE(surface, isReview);
          const enabledExecs = candidates?.enabled_executors?.length
            ? baseExecutors.filter((e) => candidates.enabled_executors.includes(e))
            : baseExecutors;

          return rows.map((assignee, idx) => {
            const isPrimaryRow = idx === 0;
            const currentExec = assignee?.executor_id;
            const availableModels = currentExec ? getModelsForExecutor(currentExec) : [];
            const isSession =
              currentExec === "antigravity_session" || currentExec === "codex_session";
            const currentModelId = assignee?.model_id ?? null;
            const selectedModel = availableModels.find((m) => m.id === currentModelId) ?? null;
            const isInUseHidden = Boolean(currentModelId && !isSession && !selectedModel);

            return (
              <div
                key={`${stageId}-${idx}`}
                role="row"
                data-testid={`stage-row-${stageId}-${idx}`}
                style={{ display: "contents" }}
              >
                {/* Stage name */}
                <div
                  style={{
                    fontWeight: isPrimaryRow ? 600 : 400,
                    color: isPrimaryRow ? "var(--text-primary)" : "var(--text-secondary, #57606a)",
                    display: "flex",
                    alignItems: "center",
                    gap: 4,
                    whiteSpace: "nowrap",
                  }}
                >
                  {isPrimaryRow ? stageLabel(stageId, t) : "↳"}
                  {isPrimaryRow && cfg.inherits_from && (
                    <span
                      title={`${t("stageMatrix.inheritsFrom") || "Inherits"}: ${stageLabel(cfg.inherits_from, t)}`}
                      data-testid={`stage-inherit-${stageId}`}
                      style={{
                        fontSize: 10,
                        padding: "1px 4px",
                        borderRadius: 4,
                        background: "#ddf4ff",
                        color: "#0969da",
                      }}
                    >
                      {t("stageMatrix.inheritedBadge") || "Inherited"}
                    </span>
                  )}
                </div>

                {/* Executor column (OFF always leftmost) */}
                <div style={{ display: "flex", alignItems: "center", gap: 4, minWidth: 0 }}>
                  {compactMode ? (
                    <select
                      aria-label={`${stageLabel(stageId, t)} ${t("stageMatrix.col.executor") || "Executor"}`}
                      data-testid={`stage-exec-select-${stageId}-${idx}`}
                      value={isOff ? "__off__" : currentExec ?? ""}
                      onChange={(e) => {
                        if (e.target.value === "__off__") {
                          handleSetOff(stageId);
                        } else if (e.target.value) {
                          handleSelectExecutor(stageId, idx, e.target.value as AutocodeExecutorId);
                        }
                      }}
                      style={{ width: "100%", fontSize: 11, padding: "3px 4px" }}
                    >
                      {isPrimaryRow && <option value="__off__">OFF</option>}
                      {enabledExecs.map((execId) => (
                        <option key={execId} value={execId}>
                          {executorLabel(execId, t)}
                        </option>
                      ))}
                    </select>
                  ) : (
                    <div
                      className="pov-segment-group"
                      role="group"
                      aria-label={`${stageLabel(stageId, t)} ${t("stageMatrix.col.executor") || "Executor"}`}
                      style={{ display: "inline-flex", flexWrap: "nowrap" }}
                    >
                      {isPrimaryRow && (
                        <button
                          type="button"
                          data-testid={`stage-off-${stageId}`}
                          aria-pressed={isOff}
                          onClick={() => handleSetOff(stageId)}
                          className={`pov-segment-btn ${isOff ? "active" : ""}`}
                          style={{ fontSize: 11, padding: "2px 6px" }}
                        >
                          OFF
                        </button>
                      )}
                      {enabledExecs.map((execId) => {
                        const active = !isOff && currentExec === execId;
                        return (
                          <button
                            key={execId}
                            type="button"
                            data-testid={`stage-exec-${stageId}-${idx}-${execId}`}
                            aria-pressed={active}
                            title={`${executorLabel(execId, t)} (${executorRouteHint(execId, t)})`}
                            onClick={() => handleSelectExecutor(stageId, idx, execId)}
                            className={`pov-segment-btn ${active ? "active" : ""}`}
                            style={{ fontSize: 11, padding: "2px 6px", whiteSpace: "nowrap" }}
                          >
                            {executorLabel(execId, t)}
                          </button>
                        );
                      })}
                    </div>
                  )}
                  {!isPrimaryRow && (
                    <button
                      type="button"
                      aria-label={t("stageMatrix.removeAssignee") || "Remove assignee"}
                      onClick={() => handleRemoveAssignee(stageId, idx)}
                      style={{
                        background: "none",
                        border: "none",
                        color: "#cf222e",
                        cursor: "pointer",
                        fontSize: 12,
                        padding: "0 4px",
                      }}
                    >
                      ×
                    </button>
                  )}
                </div>

                {/* Model column (hidden when OFF while keeping grid slot height/alignment) */}
                <div style={{ minWidth: 0, overflow: "hidden", visibility: isOff ? "hidden" : "visible" }}>
                  {!isOff && currentExec && (
                    isSession ? (
                      <span
                        data-testid={`stage-session-${stageId}-${idx}`}
                        style={{ fontSize: 11, color: "var(--text-secondary, #57606a)" }}
                      >
                        {t("stageMatrix.currentSession") || "Current session"}
                      </span>
                    ) : availableModels.length === 0 && !isInUseHidden ? (
                      <button
                        type="button"
                        onClick={onOpenDisplayCandidates}
                        style={{
                          fontSize: 11,
                          color: "#9a6700",
                          background: "#fff8c5",
                          border: "1px solid #d4a72c",
                          borderRadius: 4,
                          padding: "2px 6px",
                          cursor: onOpenDisplayCandidates ? "pointer" : "default",
                        }}
                      >
                        {t("stageMatrix.noModelsLink") || "No candidates"}
                      </button>
                    ) : compactMode ? (
                      <select
                        aria-label={`${stageLabel(stageId, t)} ${t("stageMatrix.col.model") || "Model"}`}
                        data-testid={`stage-model-select-${stageId}-${idx}`}
                        value={currentModelId ?? ""}
                        onChange={(e) => {
                          const found = availableModels.find((m) => m.id === e.target.value);
                          if (found) handleSelectModel(stageId, idx, found);
                        }}
                        style={{ width: "100%", maxWidth: 260, fontSize: 11, padding: "3px 6px" }}
                      >
                        {isInUseHidden && currentModelId && (
                          <option value={currentModelId}>
                            {currentModelId} ({t("stageMatrix.inUse") || "In use"})
                          </option>
                        )}
                        {availableModels.map((m) => (
                          <option key={m.id} value={m.id} title={m.fullName}>
                            {m.shortName}
                          </option>
                        ))}
                      </select>
                    ) : (
                      <div
                        className="pov-segment-group"
                        role="group"
                        aria-label={`${stageLabel(stageId, t)} ${t("stageMatrix.col.model") || "Model"}`}
                        style={{ display: "inline-flex", flexWrap: "nowrap" }}
                      >
                        {isInUseHidden && currentModelId && (
                          <span
                            data-testid={`stage-model-inuse-${stageId}-${idx}`}
                            title={currentModelId}
                            style={{
                              fontSize: 11,
                              padding: "2px 6px",
                              background: "#fff8c5",
                              border: "1px solid #d4a72c",
                              borderRadius: 4,
                              whiteSpace: "nowrap",
                            }}
                          >
                            {currentModelId} ({t("stageMatrix.inUse") || "In use"})
                          </span>
                        )}
                        {availableModels.map((m) => {
                          const active = currentModelId === m.id;
                          return (
                            <button
                              key={m.id}
                              type="button"
                              aria-pressed={active}
                              title={m.fullName}
                              aria-label={m.fullName}
                              data-testid={`stage-model-${stageId}-${idx}-${m.id}`}
                              onClick={() => handleSelectModel(stageId, idx, m)}
                              className={`pov-segment-btn ${active ? "active" : ""}`}
                              style={{ fontSize: 11, padding: "2px 6px", whiteSpace: "nowrap" }}
                            >
                              {m.shortName}
                            </button>
                          );
                        })}
                      </div>
                    )
                  )}
                </div>

                {/* Reasoning Effort column */}
                <div style={{ minWidth: 0, visibility: isOff ? "hidden" : "visible" }}>
                  {!isOff && currentExec && !isSession && (
                    selectedModel && !selectedModel.supportsEffort ? (
                      <span
                        data-testid={`stage-effort-na-${stageId}-${idx}`}
                        style={{ fontSize: 11, color: "var(--text-secondary, #57606a)" }}
                      >
                        {t("stageMatrix.effortNotSupported") || "Not supported"}
                      </span>
                    ) : selectedModel ? (
                      compactMode ? (
                        <select
                          aria-label={`${stageLabel(stageId, t)} ${t("stageMatrix.col.effort") || "Effort"}`}
                          data-testid={`stage-effort-select-${stageId}-${idx}`}
                          value={assignee?.reasoning_effort ?? ""}
                          onChange={(e) => handleSelectEffort(stageId, idx, e.target.value)}
                          style={{ width: "100%", fontSize: 11, padding: "3px 4px" }}
                        >
                          {selectedModel.supportedEfforts.map((eff) => (
                            <option key={eff} value={eff}>
                              {formatEffortLabel(eff)}
                            </option>
                          ))}
                        </select>
                      ) : (
                        <div
                          className="pov-segment-group"
                          role="group"
                          aria-label={`${stageLabel(stageId, t)} ${t("stageMatrix.col.effort") || "Effort"}`}
                          style={{ display: "inline-flex", flexWrap: "nowrap" }}
                        >
                          {selectedModel.supportedEfforts.map((eff) => {
                            const active = assignee?.reasoning_effort === eff;
                            return (
                              <button
                                key={eff}
                                type="button"
                                aria-pressed={active}
                                data-testid={`stage-effort-${stageId}-${idx}-${eff}`}
                                onClick={() => handleSelectEffort(stageId, idx, eff)}
                                className={`pov-segment-btn ${active ? "active" : ""}`}
                                style={{ fontSize: 11, padding: "2px 6px", whiteSpace: "nowrap" }}
                              >
                                {formatEffortLabel(eff)}
                              </button>
                            );
                          })}
                        </div>
                      )
                    ) : null
                  )}
                </div>
              </div>
            );
          });
        })}
      </div>
    </div>
  );
}
