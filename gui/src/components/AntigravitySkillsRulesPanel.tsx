import React, { useState, useEffect, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "../i18n";
import PlanFolderLocationCard from "./PlanFolderLocationCard";
import AgentOptCliSettingsCard from "./AgentOptCliSettingsCard";
import { isMacOS } from "./TitleBar";
import AutocodeDisplayCandidatesCard from "../features/cli-tools/AutocodeDisplayCandidatesCard";
import type {
  AntigravityCommandsInfo,
  AntigravityCommandItemInfo,
  GlobalRuleItemInfo,
  PovDirectRuleManagementStatus,
} from "../types";

const WORKFLOW_COMMAND_NAMES = ["pov-plan-only", "pov-build-review", "pov-full-cycle"];

const KNOWN_PROTECTED_REASONS = new Set([
  "symlink_or_reparse",
  "unreadable",
  "legacy_sidecar",
  "invalid_frontmatter",
  "malformed_markers",
  "invalid_or_unknown_metadata",
  "legacy_poverello",
  "unmanaged_custom",
]);

export default function AntigravitySkillsRulesPanel() {
  const { t } = useTranslation();

  // ── 1. Workflow Skills State ──
  const [commandsInfo, setCommandsInfo] = useState<AntigravityCommandsInfo | null>(null);
  const [commandsLoading, setCommandsLoading] = useState(false);
  const [commandsError, setCommandsError] = useState<string | null>(null);
  const [commandsSavedMessage, setCommandsSavedMessage] = useState(false);
  const [confirmRepairSkill, setConfirmRepairSkill] = useState<string | null>(null);

  // ── 2. Global Rules State ──
  const [globalRules, setGlobalRules] = useState<GlobalRuleItemInfo[]>([]);
  const [globalRulesLoading, setGlobalRulesLoading] = useState(false);
  const [globalRulesError, setGlobalRulesError] = useState<string | null>(null);
  const [globalRulesSavedMessage, setGlobalRulesSavedMessage] = useState(false);

  // ── 3. Poverello Rule (pov-direct.md) Management State ──
  const [povRuleStatus, setPovRuleStatus] = useState<PovDirectRuleManagementStatus | null>(null);
  const [povRuleLoading, setPovRuleLoading] = useState(false);
  const [povRuleError, setPovRuleError] = useState<string | null>(null);
  const [povRuleSavedMessage, setPovRuleSavedMessage] = useState(false);

  // ── Fetchers ──
  const fetchCommands = useCallback(async () => {
    try {
      setCommandsLoading(true);
      setCommandsError(null);
      const res = await invoke<AntigravityCommandsInfo>("get_antigravity_commands_status");
      setCommandsInfo(res);
    } catch (e: unknown) {
      setCommandsError(String(e));
    } finally {
      setCommandsLoading(false);
    }
  }, []);

  const fetchGlobalRules = useCallback(async () => {
    try {
      setGlobalRulesLoading(true);
      setGlobalRulesError(null);
      const res = await invoke<GlobalRuleItemInfo[]>("get_antigravity_global_rules_status");
      setGlobalRules(res);
    } catch (e: unknown) {
      setGlobalRulesError(String(e));
    } finally {
      setGlobalRulesLoading(false);
    }
  }, []);

  const fetchPovRuleStatus = useCallback(async () => {
    try {
      setPovRuleLoading(true);
      setPovRuleError(null);
      const res = await invoke<PovDirectRuleManagementStatus>("get_pov_direct_rule_management_status");
      setPovRuleStatus(res);
    } catch (e: unknown) {
      setPovRuleError(String(e));
    } finally {
      setPovRuleLoading(false);
    }
  }, []);

  useEffect(() => {
    void fetchCommands();
    void fetchGlobalRules();
    void fetchPovRuleStatus();
  }, [fetchCommands, fetchGlobalRules, fetchPovRuleStatus]);

  const handleInstallPovRule = async () => {
    try {
      setPovRuleLoading(true);
      setPovRuleError(null);
      const res = await invoke<PovDirectRuleManagementStatus>("install_pov_direct_rule");
      setPovRuleStatus(res);
      setPovRuleSavedMessage(true);
      setTimeout(() => setPovRuleSavedMessage(false), 3000);
    } catch (e: unknown) {
      setPovRuleError(String(e));
    } finally {
      setPovRuleLoading(false);
    }
  };

  const handleRepairPovRule = async () => {
    try {
      setPovRuleLoading(true);
      setPovRuleError(null);
      const res = await invoke<PovDirectRuleManagementStatus>("repair_pov_direct_rule");
      setPovRuleStatus(res);
      setPovRuleSavedMessage(true);
      setTimeout(() => setPovRuleSavedMessage(false), 3000);
    } catch (e: unknown) {
      setPovRuleError(String(e));
    } finally {
      setPovRuleLoading(false);
    }
  };

  // ── Workflow Commands Handlers ──
  const handleOpenSkillsFolder = async () => {
    try {
      await invoke("open_antigravity_skills_folder");
    } catch (e: unknown) {
      setCommandsError(String(e));
    }
  };

  const handleInstallCommand = async (name: string) => {
    try {
      setCommandsLoading(true);
      setCommandsError(null);
      const res = await invoke<AntigravityCommandsInfo>("install_antigravity_command", { name });
      setCommandsInfo(res);
      setCommandsSavedMessage(true);
      setTimeout(() => setCommandsSavedMessage(false), 3000);
    } catch (e: unknown) {
      setCommandsError(String(e));
    } finally {
      setCommandsLoading(false);
    }
  };

  const handleUpdateCommand = (name: string) => {
    setConfirmRepairSkill(name);
  };

  const handleProceedRepair = async () => {
    if (!confirmRepairSkill) return;
    const name = confirmRepairSkill;
    setConfirmRepairSkill(null);
    try {
      setCommandsLoading(true);
      setCommandsError(null);
      const res = await invoke<AntigravityCommandsInfo>("update_antigravity_command", { name });
      setCommandsInfo(res);
      setCommandsSavedMessage(true);
      setTimeout(() => setCommandsSavedMessage(false), 3000);
    } catch (e: unknown) {
      setCommandsError(String(e));
    } finally {
      setCommandsLoading(false);
    }
  };

  const handleRemoveCommand = async (name: string) => {
    try {
      setCommandsLoading(true);
      setCommandsError(null);
      const res = await invoke<AntigravityCommandsInfo>("remove_antigravity_command", { name });
      setCommandsInfo(res);
      setCommandsSavedMessage(true);
      setTimeout(() => setCommandsSavedMessage(false), 3000);
    } catch (e: unknown) {
      setCommandsError(String(e));
    } finally {
      setCommandsLoading(false);
    }
  };

  const handleInstallAllWorkflow = async () => {
    try {
      setCommandsLoading(true);
      setCommandsError(null);
      // Install each workflow command in order
      for (const name of WORKFLOW_COMMAND_NAMES) {
        await invoke<AntigravityCommandsInfo>("install_antigravity_command", { name });
      }
      const res = await invoke<AntigravityCommandsInfo>("get_antigravity_commands_status");
      setCommandsInfo(res);
      setCommandsSavedMessage(true);
      setTimeout(() => setCommandsSavedMessage(false), 3000);
    } catch (e: unknown) {
      setCommandsError(String(e));
    } finally {
      setCommandsLoading(false);
    }
  };

  // ── Global Rules Handlers ──
  const handleOpenRulesFolder = async () => {
    try {
      await invoke("open_antigravity_rules_folder");
    } catch (e: unknown) {
      setGlobalRulesError(String(e));
    }
  };

  const handleInstallGlobalRule = async (id: string) => {
    try {
      setGlobalRulesLoading(true);
      setGlobalRulesError(null);
      await invoke<GlobalRuleItemInfo>("install_antigravity_global_rule", { id });
      await fetchGlobalRules();
      setGlobalRulesSavedMessage(true);
      setTimeout(() => setGlobalRulesSavedMessage(false), 3000);
    } catch (e: unknown) {
      setGlobalRulesError(String(e));
    } finally {
      setGlobalRulesLoading(false);
    }
  };

  const handleRemoveGlobalRule = async (id: string) => {
    try {
      setGlobalRulesLoading(true);
      setGlobalRulesError(null);
      await invoke<GlobalRuleItemInfo>("remove_antigravity_global_rule", { id });
      await fetchGlobalRules();
      setGlobalRulesSavedMessage(true);
      setTimeout(() => setGlobalRulesSavedMessage(false), 3000);
    } catch (e: unknown) {
      setGlobalRulesError(String(e));
    } finally {
      setGlobalRulesLoading(false);
    }
  };

  const workflowSkills = (commandsInfo?.commands ?? []).filter((item) =>
    WORKFLOW_COMMAND_NAMES.includes(item.name)
  );

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 20 }}>
      {/* ── CARD 0: Plan Folder Location ── */}
      <PlanFolderLocationCard surface="antigravity" />

      <AutocodeDisplayCandidatesCard surface="antigravity" />

      {!isMacOS() && <AgentOptCliSettingsCard />}

      {/* ── CARD 1: Workflow Commands ── */}
      <div className="settings-tile">
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 6, flexWrap: "wrap", gap: 8 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <h3 style={{ margin: 0, fontSize: 14, fontWeight: 700, color: "var(--text-primary)" }}>
              {t("antigravity.workflowCommandsSectionHeader")}
            </h3>
            {commandsLoading && <span style={{ fontSize: 11, color: "#656d76" }}>...</span>}
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            {commandsSavedMessage && (
              <span style={{ fontSize: 12, color: "#1a7f37", fontWeight: 500 }}>
                ✓ {t("antigravity.savedMessage")}
              </span>
            )}
            <button
              className="btn"
              style={{ fontSize: 11, padding: "4px 10px" }}
              onClick={handleOpenSkillsFolder}
              disabled={commandsLoading}
            >
              {t("antigravity.btnOpenSkillsFolder")}
            </button>
            {workflowSkills.some((item) => item.status !== "installed") && (
              <button
                className="btn btn-primary"
                style={{ fontSize: 11, padding: "4px 10px" }}
                onClick={handleInstallAllWorkflow}
                disabled={commandsLoading}
              >
                {t("antigravity.btnInstallAll")}
              </button>
            )}
          </div>
        </div>

        <p style={{ margin: "0 0 12px 0", fontSize: 12, color: "#656d76" }}>
          {t("antigravity.workflowCommandsDesc")}
        </p>

        {commandsError && (
          <div style={{ margin: "0 0 12px 0", padding: "8px 12px", background: "#ffebe9", border: "1px solid #ff8182", borderRadius: 6, fontSize: 12, color: "#cf222e" }}>
            {commandsError}
          </div>
        )}

        {/* Workflow Skills list */}
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
          {workflowSkills.map((item) => {
            const cmdName = item.name;
            const slashCmd = item.slash_command;
            const status = item.status;

            return (
              <div
                key={cmdName}
                style={{
                  background: "#fff",
                  border: "1px solid #e1e4e8",
                  borderRadius: 6,
                  padding: "8px 12px",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  flexWrap: "wrap",
                  gap: 8,
                }}
              >
                <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <span style={{ fontFamily: "var(--font-mono)", fontSize: 12, fontWeight: 700, color: "#1f2937" }}>
                      {slashCmd}
                    </span>
                    <div>
                      {status === "invalid" ? (
                        <span style={{ fontSize: 11, color: "#cf222e", fontWeight: 600 }}>
                          ⚠ {t("antigravity.commandStatusInvalid")}
                        </span>
                      ) : status === "outdated" ? (
                        <span style={{ fontSize: 11, color: "#9a6700", fontWeight: 600 }}>
                          ⚠ {t("antigravity.commandStatusOutdated")}
                        </span>
                      ) : status === "installed" ? (
                        <span style={{ display: "inline-flex", alignItems: "center", gap: 3, fontSize: 11, color: "#1a7f37", fontWeight: 600 }}>
                          <span>✓</span> {t("antigravity.commandStatusInstalled")}
                        </span>
                      ) : (
                        <span style={{ fontSize: 11, color: "#656d76", fontWeight: 500 }}>
                          {t("antigravity.commandStatusNotInstalled")}
                        </span>
                      )}
                    </div>
                  </div>
                  <div style={{ fontSize: 11, color: "#57606a" }}>
                    {t("antigravity.commandGenericDesc")}
                  </div>
                  {status === "invalid" && item.error && (
                    <div style={{ fontSize: 11, color: "#cf222e" }}>{item.error}</div>
                  )}
                </div>

                <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  {status === "not_installed" && (
                    <button
                      className="btn btn-primary"
                      style={{ fontSize: 11, padding: "4px 10px" }}
                      onClick={() => void handleInstallCommand(cmdName)}
                      disabled={commandsLoading}
                    >
                      {t("antigravity.commandBtnInstall")}
                    </button>
                  )}
                  {(status === "outdated" || status === "invalid") && (
                    <button
                      className="btn btn-primary"
                      style={{ fontSize: 11, padding: "4px 10px" }}
                      onClick={() => handleUpdateCommand(cmdName)}
                      disabled={commandsLoading}
                      data-testid={`btn-update-${cmdName}`}
                    >
                      {t("antigravity.commandBtnUpdate")}
                    </button>
                  )}
                  {status === "installed" && (
                    <button
                      className="btn btn-danger"
                      style={{ fontSize: 11, padding: "4px 10px" }}
                      onClick={() => void handleRemoveCommand(cmdName)}
                      disabled={commandsLoading}
                    >
                      {t("antigravity.commandBtnRemove")}
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* ── CARD 2: Global Rules (Fixed Templates) ── */}
      <div className="settings-tile">
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 6, flexWrap: "wrap", gap: 8 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <h3 style={{ margin: 0, fontSize: 14, fontWeight: 700, color: "var(--text-primary)" }}>
              {t("antigravity.globalRulesFixedHeader")}
            </h3>
            {globalRulesLoading && <span style={{ fontSize: 11, color: "#656d76" }}>...</span>}
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            {globalRulesSavedMessage && (
              <span style={{ fontSize: 12, color: "#1a7f37", fontWeight: 500 }}>
                ✓ {t("antigravity.savedMessage")}
              </span>
            )}
            <button
              className="btn"
              style={{ fontSize: 11, padding: "4px 10px" }}
              onClick={handleOpenRulesFolder}
              disabled={globalRulesLoading}
            >
              {t("antigravity.btnOpenRulesFolder")}
            </button>
          </div>
        </div>

        <p style={{ margin: "0 0 12px 0", fontSize: 12, color: "#656d76" }}>
          {t("antigravity.globalRulesFixedDesc")}
        </p>

        {globalRulesError && (
          <div style={{ margin: "0 0 12px 0", padding: "8px 12px", background: "#ffebe9", border: "1px solid #ff8182", borderRadius: 6, fontSize: 12, color: "#cf222e" }}>
            {globalRulesError}
          </div>
        )}

        <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
          {globalRules.map((rule) => {
            const isInstalled = rule.status === "installed";
            const isModified = rule.status === "modified_or_protected";
            const isNotInstalled = rule.status === "not_installed";

            return (
              <div
                key={rule.id}
                style={{
                  background: "#fff",
                  border: "1px solid #e1e4e8",
                  borderRadius: 6,
                  padding: "8px 12px",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  flexWrap: "wrap",
                  gap: 8,
                }}
              >
                <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <span style={{ fontFamily: "var(--font-mono)", fontSize: 12, fontWeight: 700, color: "#1f2937" }}>
                      {rule.file_name}
                    </span>
                    <div>
                      {isInstalled ? (
                        <span style={{ display: "inline-flex", alignItems: "center", gap: 3, fontSize: 11, color: "#1a7f37", fontWeight: 600 }}>
                          <span>✓</span> {t("antigravity.globalRulesStatusInstalled")}
                        </span>
                      ) : isModified ? (
                        <span style={{ fontSize: 11, color: "#cf222e", fontWeight: 600 }}>
                          ⚠ {t("antigravity.globalRulesStatusModified")}
                        </span>
                      ) : (
                        <span style={{ fontSize: 11, color: "#656d76", fontWeight: 500 }}>
                          {t("antigravity.globalRulesStatusNotInstalled")}
                        </span>
                      )}
                    </div>
                  </div>
                  <div style={{ fontFamily: "var(--font-mono)", fontSize: 10, color: "#57606a" }}>
                    {rule.path}
                  </div>
                  {isModified && rule.error && (
                    <div style={{ fontSize: 11, color: "#cf222e" }}>{rule.error}</div>
                  )}
                </div>

                <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  {isNotInstalled && (
                    <button
                      className="btn btn-primary"
                      style={{ fontSize: 11, padding: "4px 10px" }}
                      onClick={() => void handleInstallGlobalRule(rule.id)}
                      disabled={globalRulesLoading}
                    >
                      {t("antigravity.globalRulesBtnInstall")}
                    </button>
                  )}
                  {isInstalled && (
                    <button
                      className="btn btn-danger"
                      style={{ fontSize: 11, padding: "4px 10px" }}
                      onClick={() => void handleRemoveGlobalRule(rule.id)}
                      disabled={globalRulesLoading || !rule.can_remove}
                      title={!rule.can_remove ? t("antigravity.globalRulesRemovalUnsupported") : undefined}
                    >
                      {t("antigravity.globalRulesBtnRemove")}
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>

        {/* Poverello Rule (pov-direct.md) Install / Repair Card */}
        {!isMacOS() && povRuleStatus && (
          <div
            data-testid="pov-direct-rule-card"
            style={{
              marginTop: 12,
              background: "#fff",
              border: "1px solid #d0d7de",
              borderRadius: 6,
              padding: "10px 12px",
              display: "flex",
              flexDirection: "column",
              gap: 6,
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span style={{ fontFamily: "var(--font-mono)", fontSize: 12, fontWeight: 700, color: "#1f2937" }}>
                  pov-direct.md
                </span>
                <span
                  data-testid="pov-direct-rule-state-badge"
                  style={{
                    fontSize: 11,
                    fontWeight: 600,
                    color:
                      povRuleStatus.ruleState === "managed_current"
                        ? "#1a7f37"
                        : povRuleStatus.ruleState === "protected"
                        ? "#cf222e"
                        : povRuleStatus.ruleState === "absent"
                        ? "#656d76"
                        : "#9a6700",
                  }}
                >
                  {povRuleStatus.ruleState === "absent" && t("antigravity.povRuleStateAbsent")}
                  {povRuleStatus.ruleState === "managed_current" && t("antigravity.povRuleStateManagedCurrent")}
                  {povRuleStatus.ruleState === "managed_outdated" && t("antigravity.povRuleStateManagedOutdated")}
                  {povRuleStatus.ruleState === "managed_drifted" && t("antigravity.povRuleStateManagedDrifted")}
                  {povRuleStatus.ruleState === "protected" && t("antigravity.povRuleStateProtected")}
                </span>
                {povRuleStatus.schemaId && (
                  <span style={{ fontSize: 10, color: "#57606a", background: "#f6f8fa", padding: "1px 6px", borderRadius: 4, border: "1px solid #d0d7de" }}>
                    {t("antigravity.povRuleSchemaLabel")}: {povRuleStatus.schemaId}
                  </span>
                )}
              </div>

              <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                {povRuleSavedMessage && (
                  <span style={{ fontSize: 11, color: "#1a7f37", fontWeight: 600 }}>
                    ✓ {t("antigravity.savedMessage")}
                  </span>
                )}
                {povRuleStatus.canInstall && (
                  <button
                    type="button"
                    data-testid="pov-direct-rule-install-btn"
                    className="btn btn-primary"
                    style={{ fontSize: 11, padding: "4px 10px" }}
                    onClick={() => void handleInstallPovRule()}
                    disabled={povRuleLoading}
                  >
                    {t("antigravity.globalRulesBtnInstall")}
                  </button>
                )}
                {povRuleStatus.canRepair && (
                  <button
                    type="button"
                    data-testid="pov-direct-rule-repair-btn"
                    className="btn btn-primary"
                    style={{ fontSize: 11, padding: "4px 10px" }}
                    onClick={() => void handleRepairPovRule()}
                    disabled={povRuleLoading}
                  >
                    {t("antigravity.povRuleBtnRepair")}
                  </button>
                )}
              </div>
            </div>

            <div data-testid="pov-direct-rule-path" style={{ fontFamily: "var(--font-mono)", fontSize: 10, color: "#57606a" }}>
              {povRuleStatus.rulePath}
            </div>

            <div
              data-testid="pov-direct-skill-dependency-status"
              style={{
                fontSize: 11,
                color: povRuleStatus.skillPresent ? "#1a7f37" : "#9a6700",
                fontWeight: 500,
              }}
            >
              {povRuleStatus.skillPresent
                ? t("antigravity.povRuleSkillPresent")
                : t("antigravity.povRuleSkillMissingNotExecutable")}
            </div>

            {povRuleStatus.ruleState === "protected" && (
              <div
                data-testid="pov-direct-rule-protected-guidance"
                style={{ fontSize: 11, color: "#cf222e", background: "#ffebe9", padding: "6px 8px", borderRadius: 4, border: "1px solid #ff8182" }}
              >
                {t("antigravity.povRuleProtectedGuidance")}
                {povRuleStatus.protectedReason
                  ? ` (${
                      KNOWN_PROTECTED_REASONS.has(povRuleStatus.protectedReason)
                        ? t(`antigravity.povRuleProtectedReason.${povRuleStatus.protectedReason}` as Parameters<typeof t>[0])
                        : t("antigravity.povRuleProtectedReason.unknown")
                    })`
                  : ""}
              </div>
            )}

            {povRuleError && (
              <div style={{ fontSize: 11, color: "#cf222e" }}>{povRuleError}</div>
            )}
          </div>
        )}
      </div>

      {/* Skill Repair Confirmation Modal */}
      {confirmRepairSkill && (
        <div
          data-testid="skill-repair-modal"
          style={{
            position: "fixed",
            top: 0,
            left: 0,
            right: 0,
            bottom: 0,
            backgroundColor: "rgba(0, 0, 0, 0.4)",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            zIndex: 1000,
          }}
        >
          <div
            style={{
              background: "#ffffff",
              borderRadius: 8,
              padding: "20px 24px",
              maxWidth: 440,
              width: "90%",
              boxShadow: "0 8px 24px rgba(0, 0, 0, 0.2)",
            }}
          >
            <h4 style={{ margin: "0 0 10px 0", fontSize: 15, fontWeight: 700, color: "#24292f" }}>
              {t("antigravity.skillRepairTitle") || `Update ${confirmRepairSkill}`}
            </h4>
            <p style={{ margin: "0 0 14px 0", fontSize: 13, color: "#57606a", lineHeight: 1.5 }}>
              {t("antigravity.skillRepairConfirm")}
            </p>
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 10 }}>
              <button
                type="button"
                className="btn"
                style={{ fontSize: 12, padding: "6px 12px" }}
                data-testid="skill-repair-cancel"
                onClick={() => setConfirmRepairSkill(null)}
              >
                {t("antigravity.btnCancel") || "Cancel"}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                style={{ fontSize: 12, padding: "6px 14px" }}
                data-testid="skill-repair-proceed"
                onClick={handleProceedRepair}
              >
                {t("antigravity.btnConfirm") || "Proceed"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
