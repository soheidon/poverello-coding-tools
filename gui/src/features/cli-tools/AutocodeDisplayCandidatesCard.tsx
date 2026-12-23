import { useState, useEffect, useCallback, useMemo } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "../../i18n";
import type {
  AutocodeDisplayCandidates,
  AutocodeExecutorId,
  AgyModelEntry,
} from "../../types";
import { getCodexReviewerModels, getDeepSeekReviewerModels } from "../../modelCapabilities";
import {
  CODEX_MODEL_ORDER,
  DEFAULT_ANTIGRAVITY_MODEL_SHORT_NAMES,
  DEFAULT_CODEX_MODEL_IDS,
  shortenModelName,
} from "../../components/AutocodeStageMatrix";

const EXECUTOR_OPTIONS: { id: AutocodeExecutorId; label: string }[] = [
  { id: "antigravity_session", label: "Antigravity (現在のセッション)" },
  { id: "antigravity_cli", label: "Antigravity CLI (agy)" },
  { id: "codex_session", label: "Codex (現在のセッション)" },
  { id: "codex_cli", label: "Codex CLI" },
  { id: "deepseek_harness", label: "DeepSeek Harness" },
];

export interface AutocodeDisplayCandidatesCardProps {
  surface?: "antigravity" | "codex";
}

export default function AutocodeDisplayCandidatesCard({
  surface,
}: AutocodeDisplayCandidatesCardProps = {}) {
  const { t } = useTranslation();
  const [candidates, setCandidates] = useState<AutocodeDisplayCandidates | null>(null);
  const [agyModels, setAgyModels] = useState<AgyModelEntry[]>([]);
  const [saving, setSaving] = useState(false);
  const [savedMsg, setSavedMsg] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const codexModels = useMemo(() => getCodexReviewerModels(), []);
  const deepseekModels = useMemo(() => getDeepSeekReviewerModels(), []);

  useEffect(() => {
    void (async () => {
      try {
        const [c, m] = await Promise.all([
          invoke<AutocodeDisplayCandidates>("get_autocode_display_candidates"),
          invoke<AgyModelEntry[]>("list_antigravity_cli_models").catch(() => []),
        ]);
        if (c && Array.isArray(c.enabled_executors)) {
          setCandidates(c);
        }
        if (Array.isArray(m)) {
          setAgyModels(m);
        }
      } catch (e: unknown) {
        setError(String(e));
      }
    })();
  }, []);

  const persist = useCallback(async (next: AutocodeDisplayCandidates) => {
    setCandidates(next);
    try {
      setSaving(true);
      setError(null);
      const saved = await invoke<AutocodeDisplayCandidates>("save_autocode_display_candidates", {
        candidates: next,
      });
      setCandidates(saved);
      setSavedMsg(true);
      setTimeout(() => setSavedMsg(false), 2500);
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }, []);

  const toggleExecutor = (id: AutocodeExecutorId) => {
    if (!candidates) return;
    const exists = candidates.enabled_executors.includes(id);
    const enabled_executors = exists
      ? candidates.enabled_executors.filter((e) => e !== id)
      : [...candidates.enabled_executors, id];
    void persist({ ...candidates, enabled_executors });
  };

  const toggleModel = (execId: string, modelId: string, defaultIds: string[]) => {
    if (!candidates) return;
    const current = candidates.models_by_executor[execId];
    const effective = current && current.length > 0 ? current : defaultIds;
    const nextList = effective.includes(modelId)
      ? effective.filter((id) => id !== modelId)
      : [...effective, modelId];
    void persist({
      ...candidates,
      models_by_executor: {
        ...candidates.models_by_executor,
        [execId]: nextList,
      },
    });
  };

  const agyGroupedItems = useMemo(() => {
    const map = new Map<string, { id: string; label: string; shortName: string }>();
    for (const m of agyModels) {
      const shortName = shortenModelName(m.short_name || m.display_name, m.id);
      if (!map.has(shortName)) {
        map.set(shortName, { id: m.id, label: shortName, shortName });
      }
    }
    return Array.from(map.values());
  }, [agyModels]);

  const visibleExecutors = useMemo(() => {
    if (surface === "codex") {
      return EXECUTOR_OPTIONS.filter((opt) => opt.id !== "antigravity_session");
    }
    if (surface === "antigravity") {
      return EXECUTOR_OPTIONS.filter((opt) => opt.id !== "codex_session");
    }
    return EXECUTOR_OPTIONS;
  }, [surface]);

  if (!candidates) return null;

  const modelGroups: {
    execId: string;
    title: string;
    items: { id: string; label: string }[];
    defaultIds: string[];
  }[] = [
    {
      execId: "codex_cli",
      title: "Codex CLI",
      items: [...codexModels]
        .sort((a, b) => {
          const ai = CODEX_MODEL_ORDER.indexOf(a.id);
          const bi = CODEX_MODEL_ORDER.indexOf(b.id);
          return (ai === -1 ? 99 : ai) - (bi === -1 ? 99 : bi);
        })
        .map((m) => ({ id: m.id, label: m.displayName })),
      defaultIds: codexModels.filter((m) => DEFAULT_CODEX_MODEL_IDS.has(m.id)).map((m) => m.id),
    },
    {
      execId: "deepseek_harness",
      title: "DeepSeek Harness",
      items: deepseekModels.map((m) => ({ id: m.id, label: m.displayName })),
      defaultIds: deepseekModels.map((m) => m.id),
    },
    {
      execId: "antigravity_cli",
      title: "Antigravity CLI (agy)",
      items: agyGroupedItems.map((m) => ({ id: m.id, label: m.label })),
      defaultIds: agyGroupedItems
        .filter((m) => DEFAULT_ANTIGRAVITY_MODEL_SHORT_NAMES.has(m.shortName))
        .map((m) => m.id),
    },
  ];

  return (
    <div className="settings-tile" data-testid="autocode-display-candidates-card">
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 8 }}>
        <h3 style={{ margin: 0, fontSize: 14, fontWeight: 700 }} data-testid="autocode-display-candidates-title">
          {surface === "antigravity"
            ? t("displayCandidates.title.antigravity") || "Antigravity Autocode Display Candidates"
            : surface === "codex"
              ? t("displayCandidates.title.codex") || "Codex Autocode Display Candidates"
              : t("displayCandidates.title") || "Autocode Display Candidates"}
        </h3>
        <div style={{ fontSize: 12 }}>
          {saving && <span>…</span>}
          {savedMsg && <span style={{ color: "#1a7f37" }}>✓ Saved</span>}
        </div>
      </div>
      <p style={{ fontSize: 12, color: "var(--text-secondary, #57606a)", marginTop: 0, marginBottom: 10 }}>
        {t("displayCandidates.desc") ||
          "Filter which executors and models appear as selection candidates in Autocode. Hiding a model does not change existing assignments."}
      </p>
      {error && (
        <div role="alert" style={{ color: "#cf222e", fontSize: 12, marginBottom: 8 }}>
          {error}
        </div>
      )}

      <div style={{ display: "flex", flexWrap: "wrap", gap: 10, marginBottom: 6 }}>
        {visibleExecutors.map((opt) => (
          <label key={opt.id} style={{ display: "inline-flex", alignItems: "center", gap: 4, fontSize: 12 }}>
            <input
              type="checkbox"
              data-testid={`display-candidate-exec-${opt.id}`}
              checked={candidates.enabled_executors.includes(opt.id)}
              onChange={() => toggleExecutor(opt.id)}
            />
            {opt.label}
          </label>
        ))}
      </div>
      <p
        data-testid="display-candidates-session-note"
        style={{ fontSize: 11, color: "var(--text-secondary, #57606a)", marginTop: 0, marginBottom: 12, lineHeight: 1.5 }}
      >
        {t("stageMatrix.sessionInfoText") ||
          "Session uses the chat window you already have open—fast and keeps context, but stays on that window's model. CLI (Antigravity / Codex) runs a separate helper in the background—no shared chat history, but switches models automatically per stage."}
      </p>

      {modelGroups.map((group) => {
        if (group.items.length === 0) return null;
        const savedList = candidates.models_by_executor[group.execId];
        const activeSet = new Set(
          savedList && savedList.length > 0 ? savedList : group.defaultIds,
        );
        return (
          <div key={group.execId} style={{ marginTop: 8 }}>
            <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 4 }}>{group.title}</div>
            <div style={{ display: "flex", flexWrap: "wrap", gap: 8 }}>
              {group.items.map((item) => (
                <label key={item.id} style={{ display: "inline-flex", alignItems: "center", gap: 4, fontSize: 11 }}>
                  <input
                    type="checkbox"
                    checked={activeSet.has(item.id)}
                    onChange={() => toggleModel(group.execId, item.id, group.defaultIds)}
                  />
                  {item.label}
                </label>
              ))}
            </div>
          </div>
        );
      })}
    </div>
  );
}
