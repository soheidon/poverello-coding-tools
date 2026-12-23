import { useState, useEffect, useCallback, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "../i18n";
import type {
  ReviewerPolicyConfig,
  ReviewerPolicy,
  AntigravityPriorityReviewer,
  WorkflowSkillsPolicyStatus,
  CodexAccountInfo,
  ActivePlanContext,
} from "../types";
import {
  getCodexReviewerModels,
  getDeepSeekReviewerModels,
} from "../modelCapabilities";
import PlanFileManagerCard from "./PlanFileManagerCard";
import AutocodeStageMatrix from "./AutocodeStageMatrix";

export function reviewersToPolicy(reviewers: string[]): ReviewerPolicy {
  const hasCodex = reviewers.includes("codex");
  const hasDeepseek = reviewers.includes("deepseek");
  const hasAntigravity = reviewers.includes("antigravity");

  if (hasCodex && hasDeepseek) {
    return "codex_plus_deepseek";
  }
  if (hasCodex) {
    return "codex_only";
  }
  if (hasDeepseek) {
    return "deepseek_only";
  }
  if (hasAntigravity) {
    return "antigravity";
  }
  return "none";
}

export function policyToReviewers(policy: ReviewerPolicy | undefined | null): string[] {
  switch (policy) {
    case "antigravity":
      return ["antigravity"];
    case "codex_only":
      return ["codex"];
    case "deepseek_only":
      return ["deepseek"];
    case "codex_plus_deepseek":
      return ["codex", "deepseek"];
    case "none":
    default:
      return [];
  }
}

export default function ExternalReviewCard({
  onActivePlanContextChanged,
}: {
  onActivePlanContextChanged?: (context: ActivePlanContext | null) => void;
}) {
  const { t } = useTranslation();

  const [reviewerPolicy, setReviewerPolicy] = useState<ReviewerPolicyConfig | null>(null);
  const [policyStatus, setPolicyStatus] = useState<WorkflowSkillsPolicyStatus | null>(null);
  const [codexAccount, setCodexAccount] = useState<CodexAccountInfo | null>(null);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [savedMessage, setSavedMessage] = useState(false);

  const isSavingRef = useRef(false);
  const pendingConfigRef = useRef<ReviewerPolicyConfig | null>(null);
  const latestSavedHashRef = useRef<string | null>(null);

  const codexModels = getCodexReviewerModels();
  const deepseekModels = getDeepSeekReviewerModels();

  const fetchPolicy = useCallback(async () => {
    try {
      setLoading(true);
      setError(null);
      const [pol, compliance, account] = await Promise.all([
        invoke<ReviewerPolicyConfig>("get_reviewer_policy"),
        invoke<WorkflowSkillsPolicyStatus>("get_workflow_skills_policy_status"),
        invoke<CodexAccountInfo>("get_codex_account_info").catch(() => null),
      ]);
      setReviewerPolicy(pol);
      latestSavedHashRef.current = pol?.content_hash ?? null;
      setPolicyStatus(compliance);
      if (account) {
        setCodexAccount(account);
      }
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void fetchPolicy();
  }, [fetchPolicy]);

  const processSaveQueue = useCallback(async () => {
    if (isSavingRef.current) return;
    if (!pendingConfigRef.current) return;

    isSavingRef.current = true;
    setSaving(true);
    setError(null);

    while (pendingConfigRef.current) {
      const configToSave = pendingConfigRef.current;
      pendingConfigRef.current = null;

      try {
        const expectedHash = latestSavedHashRef.current ?? reviewerPolicy?.content_hash ?? null;
        const updated = await invoke<ReviewerPolicyConfig>("set_reviewer_policy", {
          config: {
            schema_version: 6,
            policy: configToSave.build_review_policy ?? configToSave.policy,
            plan_review_policy: configToSave.plan_review_policy ?? reviewerPolicy?.plan_review_policy ?? configToSave.policy,
            plan_priority_reviewer: configToSave.plan_priority_reviewer ?? reviewerPolicy?.plan_priority_reviewer ?? null,
            plan_reviewers: configToSave.plan_reviewers !== undefined ? configToSave.plan_reviewers : (reviewerPolicy?.plan_reviewers ?? null),
            build_review_policy: configToSave.build_review_policy ?? configToSave.policy,
            build_priority_reviewer: configToSave.build_priority_reviewer ?? configToSave.priority_reviewer ?? null,
            build_reviewers: configToSave.build_reviewers ?? (reviewerPolicy?.build_reviewers ?? null),
            priority_reviewer: configToSave.priority_reviewer ?? null,
            codex: configToSave.codex ?? reviewerPolicy?.codex ?? null,
            deepseek: configToSave.deepseek ?? reviewerPolicy?.deepseek ?? null,
            content_hash: expectedHash,
            active_plan_path: configToSave.active_plan_path ?? null,
          },
          expectedHash,
        });
        latestSavedHashRef.current = updated.content_hash ?? null;
        if (!pendingConfigRef.current) {
          setReviewerPolicy(updated);
          setSavedMessage(true);
          setTimeout(() => setSavedMessage(false), 3000);
        }
      } catch (e: unknown) {
        setError(String(e));
        if (!pendingConfigRef.current) {
          void fetchPolicy();
        }
        break;
      }
    }

    isSavingRef.current = false;
    setSaving(false);
  }, [fetchPolicy, reviewerPolicy]);

  const savePolicy = useCallback((configToSave: ReviewerPolicyConfig) => {
    if (!policyStatus?.compliant) return;
    if (configToSave.policy === "codex_plus_deepseek" && !configToSave.priority_reviewer) {
      setError(t("antigravity.priorityReviewerRequired"));
      return;
    }
    setReviewerPolicy(configToSave);
    pendingConfigRef.current = configToSave;
    void processSaveQueue();
  }, [policyStatus, t, processSaveQueue]);

  const activeReviewers = reviewerPolicy?.build_reviewers != null
    ? reviewerPolicy.build_reviewers
    : policyToReviewers(reviewerPolicy?.build_review_policy ?? reviewerPolicy?.policy);

  const isAntigravityActive = activeReviewers.includes("antigravity");
  const isCodexActive = activeReviewers.includes("codex");
  const isDeepseekActive = activeReviewers.includes("deepseek");

  const handleToggleReviewer = (target: "antigravity" | "codex" | "deepseek") => {
    if (!reviewerPolicy) return;
    const currentList = activeReviewers;
    const nextList = currentList.includes(target)
      ? currentList.filter((r) => r !== target)
      : [...currentList, target];

    const hasCodex = nextList.includes("codex");
    const hasDeepseek = nextList.includes("deepseek");

    let newCodex = reviewerPolicy.codex;
    let newDeepseek = reviewerPolicy.deepseek;
    let newPriority = reviewerPolicy.priority_reviewer;

    if (!newCodex) {
      newCodex = { model: "gpt-6.1-terra", reasoning_effort: "high" };
    }
    if (!newDeepseek) {
      newDeepseek = { model: "deepseek-flash", reasoning_effort: "high" };
    }

    if (hasCodex && hasDeepseek) {
      if (!newPriority) {
        newPriority = "codex_cli";
      }
    } else {
      newPriority = null;
    }

    const nextPolicy = reviewersToPolicy(nextList);
    const isPlanInheriting = reviewerPolicy.plan_reviewers == null;

    const updatedConfig: ReviewerPolicyConfig = {
      ...reviewerPolicy,
      schema_version: 6,
      policy: nextPolicy,
      build_review_policy: nextPolicy,
      build_reviewers: nextList,
      build_priority_reviewer: newPriority,
      priority_reviewer: newPriority,
      plan_review_policy: isPlanInheriting ? nextPolicy : reviewerPolicy.plan_review_policy,
      plan_priority_reviewer: isPlanInheriting ? newPriority : reviewerPolicy.plan_priority_reviewer,
      codex: newCodex,
      deepseek: newDeepseek,
    };

    setReviewerPolicy(updatedConfig);
    void savePolicy(updatedConfig);
  };

  const handleSelectPolicy = (newPolicy: ReviewerPolicy) => {
    if (!reviewerPolicy) return;
    const nextReviewers = policyToReviewers(newPolicy);
    const hasCodex = nextReviewers.includes("codex");
    const hasDeepseek = nextReviewers.includes("deepseek");

    let newCodex = reviewerPolicy.codex;
    let newDeepseek = reviewerPolicy.deepseek;
    let newPriority = reviewerPolicy.priority_reviewer;

    if (!newCodex) {
      newCodex = { model: "gpt-6.1-terra", reasoning_effort: "high" };
    }
    if (!newDeepseek) {
      newDeepseek = { model: "deepseek-flash", reasoning_effort: "high" };
    }

    if (hasCodex && hasDeepseek) {
      if (!newPriority) {
        newPriority = "codex_cli";
      }
    } else {
      newPriority = null;
    }

    const updatedConfig: ReviewerPolicyConfig = {
      ...reviewerPolicy,
      schema_version: 6,
      policy: newPolicy,
      build_review_policy: newPolicy,
      build_reviewers: nextReviewers,
      build_priority_reviewer: newPriority,
      priority_reviewer: newPriority,
      codex: newCodex,
      deepseek: newDeepseek,
    };
    setReviewerPolicy(updatedConfig);
    if (newPolicy === "codex_plus_deepseek" && !newPriority) {
      return;
    }
    void savePolicy(updatedConfig);
  };

  const handleSelectPriority = (priority: AntigravityPriorityReviewer) => {
    if (!reviewerPolicy) return;
    const updatedConfig: ReviewerPolicyConfig = {
      ...reviewerPolicy,
      priority_reviewer: priority,
    };
    setReviewerPolicy(updatedConfig);
    void savePolicy(updatedConfig);
  };

  const handleCodexModelChange = (modelId: string) => {
    if (!reviewerPolicy) return;
    const modelEntry = codexModels.find((m) => m.id === modelId);
    const defaultEffort = modelEntry?.defaultEffort || "medium";
    const supported = modelEntry?.supportedEfforts || ["medium"];
    const currentEffort = reviewerPolicy.codex?.reasoning_effort || "medium";
    const newEffort = supported.includes(currentEffort) ? currentEffort : defaultEffort;

    const newCodex = { model: modelId, reasoning_effort: newEffort };
    const updatedConfig: ReviewerPolicyConfig = {
      ...reviewerPolicy,
      codex: newCodex,
    };
    setReviewerPolicy(updatedConfig);
    void savePolicy(updatedConfig);
  };

  const handleCodexEffortChange = (effort: string) => {
    if (!reviewerPolicy) return;
    const currentModel = reviewerPolicy.codex?.model || "gpt-6.1-terra";
    const newCodex = { model: currentModel, reasoning_effort: effort };
    const updatedConfig: ReviewerPolicyConfig = {
      ...reviewerPolicy,
      codex: newCodex,
    };
    setReviewerPolicy(updatedConfig);
    void savePolicy(updatedConfig);
  };

  const handleDeepSeekModelChange = (modelId: string) => {
    if (!reviewerPolicy) return;
    const modelEntry = deepseekModels.find((m) => m.id === modelId);
    const defaultEffort = modelEntry?.defaultEffort || "high";
    const supported = modelEntry?.supportedEfforts || ["high"];
    const currentEffort = reviewerPolicy.deepseek?.reasoning_effort || "high";
    const newEffort = supported.includes(currentEffort) ? currentEffort : defaultEffort;

    const newDeepseek = { model: modelId, reasoning_effort: newEffort };
    const updatedConfig: ReviewerPolicyConfig = {
      ...reviewerPolicy,
      deepseek: newDeepseek,
    };
    setReviewerPolicy(updatedConfig);
    void savePolicy(updatedConfig);
  };

  const handleDeepSeekEffortChange = (effort: string) => {
    if (!reviewerPolicy) return;
    const currentModel = reviewerPolicy.deepseek?.model || "deepseek-flash";
    const newDeepseek = { model: currentModel, reasoning_effort: effort };
    const updatedConfig: ReviewerPolicyConfig = {
      ...reviewerPolicy,
      deepseek: newDeepseek,
    };
    setReviewerPolicy(updatedConfig);
    void savePolicy(updatedConfig);
  };

  const handleActivePlanChanged = useCallback((planRelPath: string | null) => {
    setReviewerPolicy((prev) => {
      if (!prev || prev.active_plan_path === planRelPath) return prev;
      return { ...prev, active_plan_path: planRelPath };
    });
  }, []);

  const handleRolesChanged = useCallback(
    ({
      plannerRole,
      reviserRole,
      planReviewPolicy,
      planReviewers,
    }: {
      plannerRole?: string | null;
      reviserRole?: string | null;
      planReviewPolicy?: ReviewerPolicy;
      planReviewers?: string[] | null;
    }) => {
      if (!reviewerPolicy) return;
      if (plannerRole !== undefined || reviserRole !== undefined) return;
      const nextPlanReviewers = planReviewers !== undefined ? planReviewers : (reviewerPolicy.plan_reviewers ?? null);

      let nextPlanPolicy: ReviewerPolicy;
      let nextPlanPriority = reviewerPolicy.plan_priority_reviewer;
      let newCodex = reviewerPolicy.codex ?? { model: "gpt-6.1-terra", reasoning_effort: "high" };
      let newDeepseek = reviewerPolicy.deepseek ?? { model: "deepseek-flash", reasoning_effort: "high" };

      if (nextPlanReviewers === null) {
        nextPlanPolicy = reviewerPolicy.build_review_policy ?? reviewerPolicy.policy ?? "none";
        nextPlanPriority = reviewerPolicy.build_priority_reviewer ?? reviewerPolicy.priority_reviewer ?? null;
      } else {
        nextPlanPolicy = planReviewPolicy !== undefined ? planReviewPolicy : reviewersToPolicy(nextPlanReviewers);
        const hasCodex = nextPlanReviewers.includes("codex");
        const hasDeepseek = nextPlanReviewers.includes("deepseek");
        if (hasCodex && hasDeepseek) {
          if (!nextPlanPriority) {
            nextPlanPriority = "codex_cli";
          }
        } else {
          nextPlanPriority = null;
        }
      }

      if (
        reviewerPolicy.plan_review_policy === nextPlanPolicy &&
        reviewerPolicy.plan_priority_reviewer === nextPlanPriority &&
        JSON.stringify(reviewerPolicy.plan_reviewers ?? null) === JSON.stringify(nextPlanReviewers)
      ) {
        return;
      }
      const updated: ReviewerPolicyConfig = {
        ...reviewerPolicy,
        plan_reviewers: nextPlanReviewers,
        plan_review_policy: nextPlanPolicy,
        plan_priority_reviewer: nextPlanPriority,
        codex: newCodex,
        deepseek: newDeepseek,
      };
      setReviewerPolicy(updated);
      void savePolicy(updated);
    },
    [reviewerPolicy, policyStatus]
  );

  const handlePlanReviewPolicyChanged = useCallback(
    (newPolicy: ReviewerPolicy) => {
      if (!reviewerPolicy) return;
      let newCodex = reviewerPolicy.codex;
      let newDeepseek = reviewerPolicy.deepseek;
      let newPriority = reviewerPolicy.plan_priority_reviewer ?? reviewerPolicy.priority_reviewer;

      if (newPolicy !== "none" && newPolicy !== "antigravity") {
        if ((newPolicy === "codex_only" || newPolicy === "codex_plus_deepseek") && !newCodex) {
          newCodex = { model: "gpt-6.1-terra", reasoning_effort: "high" };
        }
        if ((newPolicy === "deepseek_only" || newPolicy === "codex_plus_deepseek") && !newDeepseek) {
          newDeepseek = { model: "deepseek-flash", reasoning_effort: "high" };
        }
      }

      if (newPolicy !== "codex_plus_deepseek") {
        newPriority = null;
      } else if (!newPriority) {
        newPriority = "codex_cli";
      }

      const updated: ReviewerPolicyConfig = {
        ...reviewerPolicy,
        plan_review_policy: newPolicy,
        plan_priority_reviewer: newPriority,
        codex: newCodex,
        deepseek: newDeepseek,
      };
      setReviewerPolicy(updated);
      void savePolicy(updated);
    },
    [reviewerPolicy, policyStatus]
  );

  const selectedPolicy = reviewerPolicy?.build_review_policy ?? reviewerPolicy?.policy ?? "none";
  const selectedCodexModel = reviewerPolicy?.codex?.model ?? "gpt-6.1-terra";
  const selectedCodexEffort = reviewerPolicy?.codex?.reasoning_effort ?? "high";
  const selectedDeepSeekModel = reviewerPolicy?.deepseek?.model ?? "deepseek-flash";
  const selectedDeepSeekEffort = reviewerPolicy?.deepseek?.reasoning_effort ?? "high";

  const currentCodexEntry = codexModels.find((m) => m.id === selectedCodexModel);
  const currentDeepSeekEntry = deepseekModels.find((m) => m.id === selectedDeepSeekModel);

  return (
    <>
      <div className="settings-tile" data-testid="reviewer-policy-card">
        <PlanFileManagerCard
          embedded
          hideLegacyRoleSelectors
          surface="antigravity"
          activePlanPath={reviewerPolicy?.active_plan_path}
          planReviewPolicy={reviewerPolicy?.plan_review_policy ?? reviewerPolicy?.policy}
          planReviewers={reviewerPolicy?.plan_reviewers ?? null}
          onActivePlanChanged={handleActivePlanChanged}
          onActivePlanContextChanged={onActivePlanContextChanged}
          onRolesChanged={handleRolesChanged}
          onPlanReviewPolicyChanged={handlePlanReviewPolicyChanged}
        />

        <div
          style={{
            borderTop: "1px solid var(--color-border, #e5e7eb)",
            paddingTop: 12,
            marginTop: 12,
          }}
        >
          {policyStatus && !policyStatus.compliant && (
            <div style={{ margin: "0 0 10px 0", padding: "8px 12px", background: "#fff8c5", border: "1px solid #d4a72c", borderRadius: 6, fontSize: 12, color: "#6e4a00" }}>
              ⚠ {t("antigravity.reviewerPolicyUpdateRequiredNotice")}
            </div>
          )}

          {reviewerPolicy?.unconfirmed_migration && (
            <div
              data-testid="reviewer-migration-banner"
              style={{
                margin: "0 0 10px 0",
                padding: "8px 12px",
                background: "#fff8c5",
                border: "1px solid #d4a72c",
                borderRadius: 6,
                fontSize: 12,
                color: "#6e4a00",
              }}
            >
              ⚠ {t("antigravity.priorityReviewerMigrationNotice")}
            </div>
          )}

          <AutocodeStageMatrix surface="antigravity" />
        </div>
      </div>
    </>
  );
}
