import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import CodexSkillsRulesPanel from "./CodexSkillsRulesPanel";
import { LanguageContext } from "../i18n";
import type { CodexSkillsStatus, CodexGlobalRulesStatus } from "../types";

const mockInvoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

const dummySkillsStatus: CodexSkillsStatus = {
  skills_dir: "C:\\Users\\Sohei\\.agents\\skills",
  skills: [
    {
      name: "pov-plan-only",
      display_name: "Plan Only (/pov-plan-only)",
      description: "計画作成と独立計画レビュー専用Skill",
      state: "Installed",
      path: "C:\\Users\\Sohei\\.agents\\skills\\pov-plan-only",
      discovery_verified: false,
      detail_message: null,
      has_backup: false,
    },
    {
      name: "pov-build-review",
      display_name: "Build & Review (/pov-build-review)",
      description: "承認済み計画に基づく実装・テストSkill",
      state: "UpdateAvailable",
      path: "C:\\Users\\Sohei\\.agents\\skills\\pov-build-review",
      discovery_verified: false,
      detail_message: "Template update available",
      has_backup: false,
    },
    {
      name: "pov-full-cycle",
      display_name: "Full Cycle (/pov-full-cycle)",
      description: "フルサイクル管理Skill",
      state: "NotInstalled",
      path: "C:\\Users\\Sohei\\.agents\\skills\\pov-full-cycle",
      discovery_verified: false,
      detail_message: null,
      has_backup: false,
    },
  ],
  legacy_quarantines: [],
  quarantine_scan_error: null,
  resolution_error: null,
};

const dummyRulesStatus: CodexGlobalRulesStatus = {
  codex_home: "C:\\Users\\Sohei\\.codex",
  agents_md_path: "C:\\Users\\Sohei\\.codex\\AGENTS.md",
  state: "Installed",
  is_shadowed: false,
  shadowed_by: null,
  detail_message: null,
  resolution_error: null,
};

describe("CodexSkillsRulesPanel Component", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockInvoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "get_codex_skills_status") {
        return dummySkillsStatus;
      }
      if (command === "get_codex_global_rules_status") {
        return dummyRulesStatus;
      }
      if (command === "open_codex_skills_folder") {
        return undefined;
      }
      if (command === "open_codex_home_folder") {
        return undefined;
      }
      if (command === "get_codex_skill_template") {
        const payload = args as { name: string };
        return `---
name: ${payload.name}
description: Skill description
---
# Template content for ${payload.name}`;
      }
      if (command === "get_codex_global_rules_template") {
        return `<!-- BEGIN POVERELLO MANAGED RULES -->
# Global Rules Content
<!-- END POVERELLO MANAGED RULES -->`;
      }
      if (command === "install_codex_skill") {
        return {
          ...dummySkillsStatus.skills[2],
          state: "Installed",
        };
      }
      if (command === "update_codex_skill") {
        return {
          ...dummySkillsStatus.skills[1],
          state: "Installed",
        };
      }
      if (command === "remove_codex_skill") {
        return {
          ...dummySkillsStatus.skills[0],
          state: "NotInstalled",
        };
      }
      if (command === "install_or_update_codex_global_rules") {
        return {
          ...dummyRulesStatus,
          state: "Installed",
        };
      }
      if (command === "remove_codex_global_rules") {
        return {
          ...dummyRulesStatus,
          state: "NotInstalled",
        };
      }
      return undefined;
    });
  });

  it("renders Codex Workflow Skills card and Global Rules card", async () => {
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("codex-skills-card")).toBeInTheDocument();
      expect(screen.getByTestId("codex-global-rules-card")).toBeInTheDocument();
    });

    expect(screen.getByTestId("skill-item-pov-plan-only")).toHaveTextContent("Plan Only (/pov-plan-only)");
    expect(screen.getByTestId("skill-status-pov-plan-only").textContent).toMatch(/Installed|stateInstalled/i);

    expect(screen.getByTestId("skill-item-pov-build-review").textContent).toMatch(/Update Available|stateUpdateAvailable/i);
    expect(screen.getByTestId("skill-item-pov-full-cycle").textContent).toMatch(/Not Installed|stateNotInstalled/i);

    expect(screen.getByTestId("rules-status").textContent).toMatch(/Active|rulesStateInstalled/i);
  });

  it("moves only verified legacy quarantines after explicit confirmation", async () => {
    let migrationCompleted = false;
    const verified = {
      folder_name: "pov-plan-only.quarantined-3673e6c0-1df5-4cf0-82b5-b2e0bd37febc",
      skill_name: "pov-plan-only",
      path: "C:\\Users\\Sohei\\.agents\\skills\\pov-plan-only.quarantined-3673e6c0-1df5-4cf0-82b5-b2e0bd37febc",
      can_migrate: true,
      detail_message: null,
    };
    const modified = {
      folder_name: "pov-full-cycle.quarantined-user-copy",
      skill_name: null,
      path: "C:\\Users\\Sohei\\.agents\\skills\\pov-full-cycle.quarantined-user-copy",
      can_migrate: false,
      detail_message: "Files do not match a known managed version.",
    };
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_codex_skills_status") {
        return { ...dummySkillsStatus, legacy_quarantines: migrationCompleted ? [modified] : [verified, modified] };
      }
      if (command === "get_codex_global_rules_status") return dummyRulesStatus;
      if (command === "migrate_codex_skill_quarantines") {
        migrationCompleted = true;
        return { moved: [verified.folder_name], skipped: [], failures: [] };
      }
      return undefined;
    });

    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => expect(screen.getByTestId("codex-skill-quarantine-section")).toBeInTheDocument());
    expect(screen.getByTestId(`quarantine-item-${modified.folder_name}`)).toBeInTheDocument();
    expect(screen.getByTestId("btn-migrate-codex-skill-quarantines")).toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith("migrate_codex_skill_quarantines");

    await user.click(screen.getByTestId("btn-migrate-codex-skill-quarantines"));
    expect(screen.getByTestId("modal-migrate-codex-skill-quarantines")).toBeInTheDocument();
    await user.click(screen.getByTestId("btn-cancel-migrate-codex-skill-quarantines"));
    expect(mockInvoke).not.toHaveBeenCalledWith("migrate_codex_skill_quarantines");

    await user.click(screen.getByTestId("btn-migrate-codex-skill-quarantines"));
    await user.click(screen.getByTestId("btn-confirm-migrate-codex-skill-quarantines"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("migrate_codex_skill_quarantines");
      expect(screen.getByTestId("skills-success-msg")).toHaveTextContent("codexSkillsRules.quarantineMigrationSuccess");
      expect(screen.queryByTestId(`quarantine-item-${verified.folder_name}`)).toBeNull();
    });
  });

  it("does not offer migration when all legacy quarantine copies are unverified", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_codex_skills_status") {
        return {
          ...dummySkillsStatus,
          legacy_quarantines: [{
            folder_name: "pov-plan-only.quarantined-modified",
            skill_name: null,
            path: "C:\\Users\\Sohei\\.agents\\skills\\pov-plan-only.quarantined-modified",
            can_migrate: false,
            detail_message: "Unknown files",
          }],
        };
      }
      if (command === "get_codex_global_rules_status") return dummyRulesStatus;
      return undefined;
    });

    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );
    await waitFor(() => expect(screen.getByTestId("codex-skill-quarantine-section")).toBeInTheDocument());
    expect(screen.queryByTestId("btn-migrate-codex-skill-quarantines")).toBeNull();
    expect(mockInvoke).not.toHaveBeenCalledWith("migrate_codex_skill_quarantines");
  });

  it("opens skills folder and codex home on button clicks", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("btn-open-skills-folder")).toBeInTheDocument();
      expect(screen.getByTestId("btn-open-codex-home")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("btn-open-skills-folder"));
    expect(mockInvoke).toHaveBeenCalledWith("open_codex_skills_folder");

    await user.click(screen.getByTestId("btn-open-codex-home"));
    expect(mockInvoke).toHaveBeenCalledWith("open_codex_home_folder");
  });

  it("handles install workflow skill with confirmation modal", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("btn-install-pov-full-cycle")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("btn-install-pov-full-cycle"));

    expect(screen.getByTestId("modal-confirm-install-skill")).toBeInTheDocument();
    await user.click(screen.getByTestId("modal-proceed-install-skill"));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("install_codex_skill", { name: "pov-full-cycle" });
    });
  });

  it("handles remove workflow skill with confirmation modal", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("btn-remove-pov-plan-only")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("btn-remove-pov-plan-only"));

    expect(screen.getByTestId("modal-confirm-remove-skill")).toBeInTheDocument();
    expect(screen.getByTestId("modal-confirm-remove-skill")).toHaveTextContent("quarantine");

    await user.click(screen.getByTestId("modal-proceed-remove-skill"));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("remove_codex_skill", { name: "pov-plan-only" });
    });
  });

  it("displays warning banner when global rules are shadowed by AGENTS.override.md", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_codex_skills_status") return dummySkillsStatus;
      if (command === "get_codex_global_rules_status") {
        return {
          ...dummyRulesStatus,
          state: "Shadowed",
          is_shadowed: true,
          shadowed_by: "C:\\Users\\Sohei\\.codex\\AGENTS.override.md",
        };
      }
      return undefined;
    });

    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("rules-shadowed-warning")).toBeInTheDocument();
    });

    expect(screen.getByTestId("rules-shadowed-warning").textContent).toMatch(/AGENTS\.override\.md/);
    expect(screen.getByTestId("rules-status").textContent).toMatch(/Shadowed|codexGlobalRulesStatusShadowed/i);
  });

  it("reloads skills and rules on reload button clicks", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("btn-reload-skills")).toBeInTheDocument();
      expect(screen.getByTestId("btn-reload-rules")).toBeInTheDocument();
    });

    expect(screen.getByTestId("btn-reload-skills").textContent).toMatch(/再読み込み|btnReload|Reload/);
    expect(screen.getByTestId("btn-reload-rules").textContent).toMatch(/再読み込み|btnReload|Reload/);

    await user.click(screen.getByTestId("btn-reload-skills"));
    expect(mockInvoke).toHaveBeenCalledWith("get_codex_skills_status");

    await user.click(screen.getByTestId("btn-reload-rules"));
    expect(mockInvoke).toHaveBeenCalledWith("get_codex_global_rules_status");
  });

  it("previews skill template and global rules template in modals", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("btn-preview-pov-plan-only")).toBeInTheDocument();
      expect(screen.getByTestId("btn-preview-rules")).toBeInTheDocument();
    });

    // Preview skill
    await user.click(screen.getByTestId("btn-preview-pov-plan-only"));
    expect(mockInvoke).toHaveBeenCalledWith("get_codex_skill_template", { name: "pov-plan-only" });
    await waitFor(() => {
      expect(screen.getByTestId("modal-template-preview")).toBeInTheDocument();
      expect(screen.getByTestId("modal-preview-content")).toHaveTextContent("Template content for pov-plan-only");
    });

    // Close preview
    await user.click(screen.getByTestId("modal-preview-close"));
    expect(screen.queryByTestId("modal-template-preview")).toBeNull();

    // Preview rules
    await user.click(screen.getByTestId("btn-preview-rules"));
    expect(mockInvoke).toHaveBeenCalledWith("get_codex_global_rules_template");
    await waitFor(() => {
      expect(screen.getByTestId("modal-template-preview")).toBeInTheDocument();
      expect(screen.getByTestId("modal-preview-content")).toHaveTextContent("BEGIN POVERELLO MANAGED RULES");
    });
    await user.click(screen.getByTestId("modal-preview-close-x"));
    expect(screen.queryByTestId("modal-template-preview")).toBeNull();
  });

  it("protects conflicted skills by disabling update button", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_codex_skills_status") {
        return {
          ...dummySkillsStatus,
          skills: [
            {
              name: "pov-plan-only",
              display_name: "Plan Only (/pov-plan-only)",
              description: "計画作成と独立計画レビュー専用Skill",
              state: "ProtectedConflict",
              path: "C:\\Users\\Sohei\\.agents\\skills\\pov-plan-only",
              discovery_verified: false,
              detail_message: "Skill files contain custom modifications and do not match any known official version. Direct update blocked.",
              has_backup: false,
            },
          ],
        };
      }
      if (command === "get_codex_global_rules_status") return dummyRulesStatus;
      return undefined;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("skill-item-pov-plan-only")).toBeInTheDocument();
    });

    // Update button should be disabled for ProtectedConflict
    const updateBtn = screen.getByTestId("btn-update-pov-plan-only");
    expect(updateBtn).toBeDisabled();
    expect(screen.getByTestId("skill-item-pov-plan-only")).toHaveTextContent("Direct update blocked");
    expect(screen.getByTestId("btn-repair-pov-plan-only")).toBeEnabled();
  });

  it("requires preview and explicit selection before repairing a protected skill", async () => {
    const user = userEvent.setup();
    let repaired = false;
    const repairPlan = {
      skill_name: "pov-plan-only",
      skill_path: "C:\\Users\\Sohei\\.agents\\skills\\pov-plan-only",
      plan_sha256: "plan-hash",
      backup_path: "C:\\Users\\Sohei\\.agents\\backups\\poverello\\updates\\pov-plan-only-backup",
      files: [{ relative_path: "SKILL.md", action: "replace", installed_sha256: "old-hash", template_sha256: "new-hash" }],
      unmanaged_entries: [{ relative_path: "notes.txt", is_directory: false, sha256: "extra-hash" }],
    };
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_codex_skills_status") {
        if (repaired) return dummySkillsStatus;
        return {
          ...dummySkillsStatus,
          skills: [{ ...dummySkillsStatus.skills[0], state: "ProtectedConflict", detail_message: "Protected conflict" }],
        };
      }
      if (command === "get_codex_global_rules_status") return dummyRulesStatus;
      if (command === "preview_codex_skill_repair") return repairPlan;
      if (command === "repair_codex_skill") {
        repaired = true;
        return { skill: { ...dummySkillsStatus.skills[0], state: "Installed" }, backup_path: repairPlan.backup_path, removed_entries: ["notes.txt"] };
      }
      return undefined;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );
    await user.click(await screen.findByTestId("btn-repair-pov-plan-only"));
    expect(mockInvoke).toHaveBeenCalledWith("preview_codex_skill_repair", { name: "pov-plan-only" });
    expect(await screen.findByTestId("modal-repair-codex-skill")).toHaveTextContent("SKILL.md");
    const confirm = screen.getByTestId("modal-proceed-repair-codex-skill");
    expect(confirm).toBeDisabled();
    await user.click(screen.getByRole("checkbox"));
    expect(confirm).toBeEnabled();
    await user.click(confirm);
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("repair_codex_skill", {
      name: "pov-plan-only",
      expectedPlanSha256: "plan-hash",
      expectedBackupPath: repairPlan.backup_path,
      approvedRemoveEntries: ["notes.txt"],
    }));
  });

  it("localizes unmanaged rules notice message in Japanese", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_codex_skills_status") return dummySkillsStatus;
      if (command === "get_codex_global_rules_status") {
        return {
          ...dummyRulesStatus,
          state: "NotInstalled",
          detail_message: "AGENTS.md exists but contains no Poverello managed rules block. Existing content will be preserved on install.",
        };
      }
      return undefined;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("codex-global-rules-card")).toBeInTheDocument();
    });

    expect(screen.getByTestId("codex-global-rules-card").textContent).toMatch(
      /rulesUnmanagedNotice|AGENTS\.md は存在しますが/
    );
    expect(screen.getByTestId("btn-open-codex-home").textContent).toMatch(
      /openCodexHomeBtn|Codexフォルダを開く/
    );
  });

  it("does not render Review Settings card and does not invoke review settings commands", async () => {
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CodexSkillsRulesPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("codex-skills-card")).toBeInTheDocument();
      expect(screen.getByTestId("codex-global-rules-card")).toBeInTheDocument();
    });

    // Review Settings card must NOT be present
    expect(screen.queryByTestId("codex-review-settings-card")).toBeNull();

    // Must never invoke review settings commands from Settings
    expect(mockInvoke).not.toHaveBeenCalledWith("get_codex_review_settings");
    expect(mockInvoke).not.toHaveBeenCalledWith("get_cli_tools_status");
    expect(mockInvoke).not.toHaveBeenCalledWith("save_codex_review_settings", expect.anything());
  });

  it("hides Antigravity (current session) from Autocode display candidates on Codex settings", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      switch (cmd) {
        case "get_codex_skills_status":
          return { skills_dir: "C:\\test\\skills", skills: [], legacy_quarantines: [], quarantine_scan_error: null, resolution_error: null };
        case "get_codex_global_rules_status":
          return { codex_home: "C:\\test", agents_md_path: "C:\\test\\AGENTS.md", state: "Installed", is_shadowed: false, shadowed_by: null, detail_message: null, resolution_error: null };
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

    render(<CodexSkillsRulesPanel />);

    await waitFor(() => {
      expect(screen.getByTestId("autocode-display-candidates-card")).toBeInTheDocument();
    });
    expect(screen.getByTestId("autocode-display-candidates-title").textContent).toBe(
      "displayCandidates.title.codex",
    );
    expect(screen.queryByTestId("display-candidate-exec-antigravity_session")).toBeNull();
    expect(screen.getByTestId("display-candidate-exec-codex_session")).toBeInTheDocument();
    expect(screen.getByTestId("display-candidate-exec-antigravity_cli")).toBeInTheDocument();
    expect(screen.getByTestId("display-candidate-exec-codex_cli")).toBeInTheDocument();
    expect(screen.getByTestId("display-candidate-exec-deepseek_harness")).toBeInTheDocument();
  });
});
