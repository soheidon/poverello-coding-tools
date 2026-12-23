import React, { useState, useEffect, useCallback, useMemo, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "../i18n";
import type { CodexReviewSettings, ReviewMode } from "../types";
import { getCodexReviewerModels, getDeepSeekReviewerModels } from "../modelCapabilities";
import PlanFileManagerCard from "./PlanFileManagerCard";
import AutocodeStageMatrix from "./AutocodeStageMatrix";
import type {
  ActivePlanContext,
  CodexGlobalRulesStatus,
  CodexSkillsStatus,
} from "../types";

export interface CodexAutocodePanelProps {
  onNavigateToCliTools?: () => void;
  onOpenCodexSettings?: () => void;
}

function InfoButton({
  label,
  isOpen,
  onToggle,
  testId,
  popoverId,
  popoverContent,
}: {
  label: string;
  isOpen: boolean;
  onToggle: () => void;
  testId: string;
  popoverId: string;
  popoverContent: React.ReactNode;
}) {
  return (
    <div style={{ position: "relative", display: "inline-flex", alignItems: "center" }}>
      <button
        type="button"
        aria-label={label}
        aria-expanded={isOpen}
        aria-describedby={isOpen ? popoverId : undefined}
        onClick={onToggle}
        data-testid={testId}
        style={{
          background: "none",
          border: "none",
          padding: "2px 4px",
          cursor: "pointer",
          fontSize: 13,
          color: "#57606a",
          display: "inline-flex",
          alignItems: "center",
          justifyContent: "center",
          lineHeight: 1,
          borderRadius: 4,
        }}
      >
        ⓘ
      </button>
      {isOpen && (
        <div
          id={popoverId}
          role="tooltip"
          data-testid={`${testId}-popover`}
          style={{
            position: "absolute",
            top: "100%",
            left: 0,
            marginTop: 4,
            width: 290,
            maxWidth: "calc(100vw - 40px)",
            padding: "8px 12px",
            background: "#ffffff",
            border: "1px solid #d0d7de",
            borderRadius: 6,
            boxShadow: "0 4px 12px rgba(140, 149, 159, 0.2)",
            fontSize: 11,
            lineHeight: 1.45,
            color: "#24292f",
            zIndex: 100,
          }}
        >
          {popoverContent}
        </div>
      )}
    </div>
  );
}

export default function CodexAutocodePanel({
  onNavigateToCliTools,
  onOpenCodexSettings,
}: CodexAutocodePanelProps = {}) {
  const { t } = useTranslation();

  const [reviewSettings, setReviewSettings] = useState<CodexReviewSettings | null>(null);
  const [reviewLoading, setReviewLoading] = useState(false);
  const [reviewSaving, setReviewSaving] = useState(false);
  const [reviewError, setReviewError] = useState<string | null>(null);
  const [reviewSuccessMessage, setReviewSuccessMessage] = useState<string | null>(null);
  const [activePlanContext, setActivePlanContext] = useState<ActivePlanContext | null>(null);
  const [globalRulesStatus, setGlobalRulesStatus] = useState<CodexGlobalRulesStatus | null>(null);
  const [skillsStatus, setSkillsStatus] = useState<CodexSkillsStatus | null>(null);

  const fetchCodexCompanionStatus = useCallback(async () => {
    const [rulesRes, skillsRes] = await Promise.all([
      invoke<CodexGlobalRulesStatus>("get_codex_global_rules_status").catch(() => null),
      invoke<CodexSkillsStatus>("get_codex_skills_status").catch(() => null),
    ]);
    if (rulesRes) {
      setGlobalRulesStatus(rulesRes);
    }
    if (skillsRes) {
      setSkillsStatus(skillsRes);
    }
  }, []);

  useEffect(() => {
    void fetchCodexCompanionStatus();
  }, [fetchCodexCompanionStatus]);

  const isSavingRef = useRef(false);
  const pendingConfigRef = useRef<CodexReviewSettings | null>(null);

  const [showPriorityInfo, setShowPriorityInfo] = useState(false);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setShowPriorityInfo(false);
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, []);

  const fetchReviewSettings = useCallback(async () => {
    try {
      setReviewLoading(true);
      setReviewError(null);
      const res = await invoke<CodexReviewSettings>("get_codex_review_settings");
      setReviewSettings(res);
    } catch (e: unknown) {
      setReviewError(String(e));
    } finally {
      setReviewLoading(false);
    }
  }, []);

  useEffect(() => {
    void fetchReviewSettings();
  }, [fetchReviewSettings]);

  const buildReviewers = useMemo<string[]>(() => {
    if (reviewSettings?.build_reviewers !== undefined && reviewSettings.build_reviewers !== null) {
      return reviewSettings.build_reviewers;
    }
    const mode = reviewSettings?.review_mode;
    if (mode === "codex_self_only") return ["codex"];
    if (mode === "external_only") {
      return reviewSettings?.reviewers?.deepseek ? ["deepseek"] : [];
    }
    if (mode === "codex_plus_external") {
      const list = ["codex"];
      if (reviewSettings?.reviewers?.deepseek) list.push("deepseek");
      return list;
    }
    if (mode === "none") return [];
    return ["codex"];
  }, [reviewSettings]);

  const isCodexActive = buildReviewers.includes("codex");
  const isDeepseekActive = buildReviewers.includes("deepseek");

  const deepseekModels = useMemo(() => getDeepSeekReviewerModels(), []);
  const codexModels = useMemo(() => getCodexReviewerModels(), []);

  const selectedCodexModel = reviewSettings?.codex?.model || "gpt-6-luna";
  const selectedCodexEffort = reviewSettings?.codex?.reasoning_effort || "medium";
  const currentCodexEntry = codexModels.find((m) => m.id === selectedCodexModel);

  const processSaveQueue = useCallback(async () => {
    if (isSavingRef.current) return;
    if (!pendingConfigRef.current) return;

    isSavingRef.current = true;
    setReviewSaving(true);
    setReviewError(null);

    while (pendingConfigRef.current) {
      const toSave = pendingConfigRef.current;
      pendingConfigRef.current = null;

      try {
        const res = await invoke<CodexReviewSettings>("save_codex_review_settings", {
          settings: {
            ...toSave,
            schema_version: 6,
          },
        });
        if (!pendingConfigRef.current) {
          setReviewSettings(res);
          setReviewSuccessMessage(t("codexSkillsRules.saveSuccess") || t("antigravity.reviewerSaveSuccess") || "設定を保存しました");
          setTimeout(() => setReviewSuccessMessage(null), 3000);
        }
      } catch (e: unknown) {
        setReviewError(String(e));
        if (!pendingConfigRef.current) {
          try {
            const reloaded = await invoke<CodexReviewSettings>("get_codex_review_settings");
            if (!pendingConfigRef.current) {
              setReviewSettings(reloaded);
            }
          } catch {
            // retain reviewError
          }
        }
        break;
      }
    }

    isSavingRef.current = false;
    setReviewSaving(false);
  }, [t]);

  const queueSaveReviewSettings = useCallback(
    (newSettings: CodexReviewSettings) => {
      setReviewSettings(newSettings);
      pendingConfigRef.current = newSettings;
      void processSaveQueue();
    },
    [processSaveQueue]
  );

  const handleConfirmMigration = useCallback(() => {
    if (!reviewSettings) return;
    const updated: CodexReviewSettings = {
      ...reviewSettings,
      unconfirmed_migration: false,
    };
    queueSaveReviewSettings(updated);
  }, [reviewSettings, queueSaveReviewSettings]);

  const handleToggleReviewer = (target: "codex" | "deepseek") => {
    if (!reviewSettings) return;
    const nextList = buildReviewers.includes(target)
      ? buildReviewers.filter((r) => r !== target)
      : [...buildReviewers, target];

    const hasCodex = nextList.includes("codex");
    const hasDeepseek = nextList.includes("deepseek");

    let newMode: ReviewMode;
    let newPriority = reviewSettings.priority_reviewer;

    if (hasCodex && hasDeepseek) {
      newMode = "codex_plus_external";
      if (newPriority !== "codex" && newPriority !== "deepseek") {
        newPriority = "codex";
      }
    } else if (hasCodex) {
      newMode = "codex_self_only";
      newPriority = "codex";
    } else if (hasDeepseek) {
      newMode = "external_only";
      newPriority = "deepseek";
    } else {
      newMode = "none";
      newPriority = null;
    }

    const updatedSettings: CodexReviewSettings = {
      ...reviewSettings,
      review_mode: newMode,
      build_reviewers: nextList,
      priority_reviewer: newPriority,
      reviewers: {
        ...reviewSettings.reviewers,
        codex: false,
        deepseek: hasDeepseek,
      },
    };

    queueSaveReviewSettings(updatedSettings);
  };

  const handleSelectPriority = (priority: string) => {
    if (!reviewSettings) return;
    const updated: CodexReviewSettings = {
      ...reviewSettings,
      priority_reviewer: priority,
    };
    queueSaveReviewSettings(updated);
  };

  const handleDeepSeekModelChange = (model: string) => {
    if (!reviewSettings) return;
    const currentDeepSeek = reviewSettings.deepseek ?? {};
    const selectedModel = deepseekModels.find((m) => m.id === model);
    const currentEffort = currentDeepSeek.reasoning_effort;
    const supportedEfforts = selectedModel?.supportedEfforts ?? ["low", "high", "max"];
    const newEffort = currentEffort && supportedEfforts.includes(currentEffort)
      ? currentEffort
      : (selectedModel?.defaultEffort ?? "high");

    const updated: CodexReviewSettings = {
      ...reviewSettings,
      deepseek: {
        ...currentDeepSeek,
        model,
        reasoning_effort: newEffort,
      },
    };
    queueSaveReviewSettings(updated);
  };

  const handleDeepSeekEffortChange = (effort: string) => {
    if (!reviewSettings) return;
    const updated: CodexReviewSettings = {
      ...reviewSettings,
      deepseek: {
        ...(reviewSettings.deepseek ?? {}),
        reasoning_effort: effort,
      },
    };
    queueSaveReviewSettings(updated);
  };

  const handleActivePlanChanged = useCallback((planRelPath: string | null) => {
    if (!reviewSettings || reviewSettings.active_plan_path === planRelPath) return;
    const updated: CodexReviewSettings = { ...reviewSettings, active_plan_path: planRelPath };
    queueSaveReviewSettings(updated);
  }, [reviewSettings, queueSaveReviewSettings]);

  const handleRolesChanged = useCallback(
    ({
      plannerRole,
      reviserRole,
      planReviewers,
    }: {
      plannerRole?: string | null;
      reviserRole?: string | null;
      planReviewers?: string[] | null;
    }) => {
      if (!reviewSettings) return;
      if (plannerRole !== undefined || reviserRole !== undefined) return;
      const nextPlanReviewers = planReviewers !== undefined ? planReviewers : (reviewSettings.plan_reviewers ?? null);

      const updated: CodexReviewSettings = {
        ...reviewSettings,
        plan_reviewers: nextPlanReviewers,
      };
      queueSaveReviewSettings(updated);
    },
    [reviewSettings, queueSaveReviewSettings]
  );

  return (
    <div className="codex-autocode-panel poverello-panel" data-testid="codex-autocode-panel">
      {/* ── CARD: Plan File Manager + Codex Review Settings (Unified Block) ── */}
      <div className="settings-tile" data-testid="codex-review-settings-card">
        <PlanFileManagerCard
          embedded
          hideLegacyRoleSelectors
          surface="codex"
          activePlanPath={reviewSettings?.active_plan_path}
          planReviewers={reviewSettings?.plan_reviewers}
          onActivePlanChanged={handleActivePlanChanged}
          onActivePlanContextChanged={setActivePlanContext}
          onRolesChanged={handleRolesChanged}
        />

        <div
          style={{
            borderTop: "1px solid var(--color-border, #e5e7eb)",
            paddingTop: 12,
            marginTop: 12,
          }}
        >
          {(reviewLoading || reviewSaving) && (
            <div style={{ fontSize: 11, color: "#656d76", marginBottom: 6 }}>…</div>
          )}

          {reviewError && (
            <div
              role="alert"
              data-testid="codex-review-error-banner"
              style={{
                margin: "0 0 10px 0",
                padding: "8px 12px",
                background: "#ffebe9",
                border: "1px solid #ff8182",
                borderRadius: 6,
                fontSize: 12,
                color: "#cf222e",
              }}
            >
              {reviewError}
            </div>
          )}

          {reviewSuccessMessage && (
            <div
              data-testid="codex-review-success-banner"
              style={{
                margin: "0 0 10px 0",
                padding: "6px 10px",
                background: "#dafbe1",
                border: "1px solid #4ac26b",
                borderRadius: 6,
                fontSize: 12,
                color: "#1a7f37",
              }}
            >
              ✓ {reviewSuccessMessage}
            </div>
          )}

          {reviewSettings?.unconfirmed_migration && (
            <div
              data-testid="codex-migration-banner"
              style={{
                margin: "0 0 10px 0",
                padding: "8px 12px",
                background: "#fff8c5",
                border: "1px solid #d4a72c",
                borderRadius: 6,
                fontSize: 12,
                color: "#6e4a00",
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 8,
                flexWrap: "wrap",
              }}
            >
              <span>⚠ {t("antigravity.priorityReviewerMigrationNotice")}</span>
              <button
                type="button"
                className="btn"
                data-testid="codex-confirm-migration-btn"
                onClick={handleConfirmMigration}
                style={{ fontSize: 11, padding: "2px 8px" }}
              >
                {t("antigravity.btnConfirm") || "Confirm"}
              </button>
            </div>
          )}

          <AutocodeStageMatrix surface="codex" />
        </div>
      </div>

      {/* ── CARD: Codex Rules & Skills Status Summary ── */}
      <div className="settings-tile" data-testid="codex-rules-skills-panel">
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 8,
            flexWrap: "wrap",
            marginBottom: globalRulesStatus || skillsStatus ? 8 : 0,
          }}
        >
          <div style={{ fontSize: 14, fontWeight: 700, color: "var(--text-primary)" }}>
            {t("settings.nav.codexSkillsRules")}
            {activePlanContext?.planPath ? (
              <span style={{ marginLeft: 8, fontSize: 11, fontWeight: 400, color: "#656d76" }}>
                ({activePlanContext.planPath})
              </span>
            ) : null}
          </div>
          {onOpenCodexSettings && (
            <button
              type="button"
              className="btn"
              data-testid="open-codex-settings-btn"
              onClick={onOpenCodexSettings}
              style={{ fontSize: 11, padding: "3px 10px" }}
            >
              {t("settings.nav.codexSkillsRules")}
            </button>
          )}
        </div>

        {(globalRulesStatus || skillsStatus) && (
          <div
            data-testid="codex-rules-skills-summary"
            style={{
              display: "flex",
              gap: 12,
              flexWrap: "wrap",
              alignItems: "center",
              padding: "6px 10px",
              background: "#f6f8fa",
              border: "1px solid #d0d7de",
              borderRadius: 6,
              fontSize: 12,
              color: "#24292f",
            }}
          >
            {globalRulesStatus && (
              <span data-testid="codex-rules-status-summary">
                AGENTS.md: <strong>{globalRulesStatus.state}</strong>
              </span>
            )}
            {skillsStatus && (
              <span data-testid="codex-skills-status-summary">
                Skills:{" "}
                <strong>
                  {skillsStatus.skills.filter((s) => s.state === "Installed").length}/
                  {skillsStatus.skills.length}
                </strong>
              </span>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
