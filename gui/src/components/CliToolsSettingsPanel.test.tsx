import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import CliToolsSettingsPanel from "./CliToolsSettingsPanel";
import { LanguageContext } from "../i18n";
import type { NodePrerequisiteStatus, CliToolInfo, CliAuthInfo } from "../types";

const mockInvoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

const dummyPrereqReady: NodePrerequisiteStatus = {
  node_installed: true,
  node_version: "22.2.0",
  node_major_version: 22,
  node_path: "C:\\Program Files\\nodejs\\node.exe",
  npm_installed: true,
  npm_version: "10.7.0",
  npm_path: "C:\\Program Files\\nodejs\\npm.cmd",
  npm_global_prefix: "C:\\Users\\Sohei\\AppData\\Roaming\\npm",
  node_npm_ready: true,
  gemini_node_ready: true,
  message: null,
};

const dummyPrereqOutdated: NodePrerequisiteStatus = {
  node_installed: true,
  node_version: "18.19.0",
  node_major_version: 18,
  node_path: "C:\\Program Files\\nodejs\\node.exe",
  npm_installed: true,
  npm_version: "10.2.0",
  npm_path: "C:\\Program Files\\nodejs\\npm.cmd",
  npm_global_prefix: "C:\\Users\\Sohei\\AppData\\Roaming\\npm",
  node_npm_ready: true,
  gemini_node_ready: false,
  message: null,
};

const dummyPrereqMissing: NodePrerequisiteStatus = {
  node_installed: false,
  node_version: null,
  node_major_version: null,
  node_path: null,
  npm_installed: false,
  npm_version: null,
  npm_path: null,
  node_npm_ready: false,
  gemini_node_ready: false,
  message: "Node.js is not installed or not found on PATH.",
};

const dummyCliTools: CliToolInfo[] = [
  {
    name: "codex",
    display_name: "Codex CLI",
    installed: true,
    path: "C:\\Users\\Sohei\\AppData\\Roaming\\npm\\codex.cmd",
    installed_version: "0.163.0",
    latest_version: null,
    latest_checked_at: null,
    package_name: "@openai/codex",
    is_preview: false,
    update_available: false,
    check_id: null,
    prerequisite_error: null,
  },
  {
    name: "dsh",
    display_name: "DeepSeek Harness",
    installed: true,
    path: "C:\\Users\\Sohei\\AppData\\Roaming\\npm\\dsh.cmd",
    installed_version: "0.2.1-rc.5",
    latest_version: null,
    latest_checked_at: null,
    package_name: "@deepseek-ai/dsh",
    is_preview: true,
    update_available: false,
    check_id: null,
    prerequisite_error: null,
  },
];

const dummyAuthInfo: CliAuthInfo[] = [
  { name: "codex", status: "authenticated", auth_type: "ChatGPT Plus", message: null, can_launch_login: true },
  {
    name: "dsh",
    status: "unknown",
    auth_type: null,
    message: null,
    can_launch_login: true,
    dsh_api_key_status: "configured",
    dsh_api_connection_status: "not_tested",
  },
];

const npmUpToDate = {
  status: "up_to_date",
  installed_version: "11.13.0",
  latest_version: "11.13.0",
  required_node_engines: "^20.17.0 || >=22.9.0",
  node_version: "24.13.0",
  checked_at: "2026-12-05T05:10:00Z",
  can_upgrade: false,
  error_detail: null,
};

const wingetUpToDate = {
  status: "up_to_date",
  winget_available: true,
  package_id: "OpenJS.NodeJS.LTS",
  installed_version: "24.17.0",
  available_version: "24.17.0",
  checked_at: "2026-12-05T05:10:00Z",
  can_install: false,
  can_upgrade: false,
  fallback_download_recommended: false,
  error_detail: null,
};

describe("CliToolsSettingsPanel Component", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders Node prerequisites and CLI tools cards with a single unified Check for Updates button and no duplicate button in npm box", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqReady;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("cli-tools-settings-panel")).toBeInTheDocument();
      expect(screen.getByTestId("node-prerequisites-card")).toBeInTheDocument();
      expect(screen.getByTestId("cli-tools-card")).toBeInTheDocument();
    });

    expect(screen.getByTestId("node-version-badge")).toHaveTextContent("v22.2.0");
    expect(screen.getByTestId("npm-version-badge")).toHaveTextContent("v10.7.0");
    expect(screen.getByTestId("npm-global-prefix")).toHaveTextContent("C:\\Users\\Sohei\\AppData\\Roaming\\npm");
    expect(screen.getByTestId("btn-check-node-npm-updates")).toBeInTheDocument();
    expect(screen.queryByTestId("btn-check-npm-latest")).not.toBeInTheDocument();
    expect(screen.queryByTestId("btn-upgrade-npm-latest")).not.toBeInTheDocument();
    expect(screen.queryByTestId("gemini-node-min-warning")).toBeNull();
    expect(screen.queryByTestId("gemini-reviewer-option-card")).toBeNull();
    expect(screen.queryByTestId("cli-tool-item-gemini")).toBeNull();
  });

  it("does not display Gemini Node.js < 20 warning even when Node.js is v18", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqOutdated;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("node-version-badge")).toHaveTextContent("v18.19.0");
    });
    expect(screen.queryByTestId("gemini-node-min-warning")).toBeNull();
  });

  it("handles missing Node.js and npm and opens download page on click", async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqMissing;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      if (cmd === "open_node_download_page") return null;
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("node-not-installed-badge")).toBeInTheDocument();
      expect(screen.getByTestId("npm-not-installed-badge")).toBeInTheDocument();
    });

    const downloadBtn = screen.getByTestId("btn-open-node-download");
    await user.click(downloadBtn);
    expect(mockInvoke).toHaveBeenCalledWith("open_node_download_page");
  });

  it("checks both Node.js and npm in one click, shows unified modal, cancels cleanly, and sequentially upgrades Node.js then npm", async () => {
    const user = userEvent.setup();
    const afterNodePrereq: NodePrerequisiteStatus = {
      ...dummyPrereqReady,
      node_version: "24.17.0",
      node_major_version: 24,
      npm_version: "10.7.0",
    };
    const afterBothPrereq: NodePrerequisiteStatus = {
      ...afterNodePrereq,
      npm_version: "11.13.0",
    };

    const callOrder: string[] = [];
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqReady;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      if (cmd === "check_node_winget_status") {
        return {
          status: "update_available",
          winget_available: true,
          package_id: "OpenJS.NodeJS.LTS",
          installed_version: "22.2.0",
          available_version: "24.17.0",
          checked_at: "2026-12-05T05:00:00Z",
          can_install: false,
          can_upgrade: true,
          fallback_download_recommended: false,
          error_detail: null,
        };
      }
      if (cmd === "check_npm_latest_status") {
        return {
          status: "update_available",
          installed_version: "10.7.0",
          latest_version: "11.13.0",
          required_node_engines: "^20.17.0 || >=22.9.0",
          node_version: "22.2.0",
          checked_at: "2026-12-05T05:00:00Z",
          can_upgrade: true,
          error_detail: null,
        };
      }
      if (cmd === "run_node_winget_action") {
        callOrder.push("node");
        return {
          outcome: "upgraded",
          exit_code: 0,
          before_node_version: "22.2.0",
          after_node_version: "24.17.0",
          after_npm_version: "10.7.0",
          restart_recommended: false,
          prerequisites: afterNodePrereq,
          detail: null,
        };
      }
      if (cmd === "run_npm_latest_upgrade") {
        callOrder.push("npm");
        return {
          outcome: "upgraded",
          exit_code: 0,
          before_npm_version: "10.7.0",
          after_npm_version: "11.13.0",
          prerequisites: afterBothPrereq,
          detail: null,
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await screen.findByTestId("node-version-badge");
    expect(mockInvoke).not.toHaveBeenCalledWith("check_node_winget_status");
    expect(mockInvoke).not.toHaveBeenCalledWith("check_npm_latest_status");

    await user.click(screen.getByTestId("btn-check-node-npm-updates"));
    await screen.findByTestId("node-winget-update-badge");
    await screen.findByTestId("npm-update-badge");

    const upgradeBtn = screen.getByTestId("btn-upgrade-node-npm");
    await user.click(upgradeBtn);

    const modal = await screen.findByTestId("node-npm-confirm-modal");
    expect(modal).toHaveTextContent("OpenJS.NodeJS.LTS");
    expect(modal).toHaveTextContent("v24.17.0");
    expect(modal).toHaveTextContent("npm@latest");
    expect(modal).toHaveTextContent("v11.13.0");

    // Cancel -> 0 mutation calls
    await user.click(screen.getByTestId("btn-node-npm-cancel"));
    expect(screen.queryByTestId("node-npm-confirm-modal")).not.toBeInTheDocument();
    expect(callOrder).toEqual([]);

    // Confirm -> Node.js first, then recheck npm, then npm upgrade
    await user.click(upgradeBtn);
    await user.click(await screen.findByTestId("btn-node-npm-confirm"));
    await waitFor(() => {
      expect(callOrder).toEqual(["node", "npm"]);
      expect(screen.getByTestId("node-winget-action-result")).toHaveAttribute("data-outcome", "upgraded");
      expect(screen.getByTestId("npm-upgrade-result-banner")).toHaveAttribute("data-outcome", "upgraded");
      expect(screen.getByTestId("node-version-badge")).toHaveTextContent("v24.17.0");
      expect(screen.getByTestId("npm-version-badge")).toHaveTextContent("v11.13.0");
      expect(screen.getByTestId("node-npm-uptodate-badge")).toBeInTheDocument();
    });
  });

  it("stops before npm upgrade when Node.js upgrade is cancelled or fails", async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqReady;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      if (cmd === "check_node_winget_status") {
        return {
          status: "update_available",
          winget_available: true,
          package_id: "OpenJS.NodeJS.LTS",
          installed_version: "22.2.0",
          available_version: "24.17.0",
          checked_at: "2026-12-05T05:00:00Z",
          can_install: false,
          can_upgrade: true,
          fallback_download_recommended: false,
          error_detail: null,
        };
      }
      if (cmd === "check_npm_latest_status") {
        return {
          status: "update_available",
          installed_version: "10.7.0",
          latest_version: "11.13.0",
          required_node_engines: "^20.17.0 || >=22.9.0",
          node_version: "22.2.0",
          checked_at: "2026-12-05T05:00:00Z",
          can_upgrade: true,
          error_detail: null,
        };
      }
      if (cmd === "run_node_winget_action") {
        return {
          outcome: "cancelled",
          exit_code: 1602,
          before_node_version: "22.2.0",
          after_node_version: "22.2.0",
          after_npm_version: "10.7.0",
          restart_recommended: false,
          prerequisites: dummyPrereqReady,
          detail: null,
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await screen.findByTestId("node-version-badge");
    await user.click(screen.getByTestId("btn-check-node-npm-updates"));
    await user.click(await screen.findByTestId("btn-upgrade-node-npm"));
    await user.click(await screen.findByTestId("btn-node-npm-confirm"));

    await waitFor(() => {
      expect(screen.getByTestId("node-winget-action-result")).toHaveAttribute("data-outcome", "cancelled");
    });
    expect(mockInvoke).not.toHaveBeenCalledWith("run_npm_latest_upgrade");
  });

  it("skips npm upgrade cleanly when Node.js upgrade already updated bundled npm to up_to_date", async () => {
    const user = userEvent.setup();
    let npmCheckCount = 0;
    const afterNodePrereq: NodePrerequisiteStatus = {
      ...dummyPrereqReady,
      node_version: "24.17.0",
      node_major_version: 24,
      npm_version: "11.13.0",
    };

    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqReady;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      if (cmd === "check_node_winget_status") {
        return {
          status: "update_available",
          winget_available: true,
          package_id: "OpenJS.NodeJS.LTS",
          installed_version: "22.2.0",
          available_version: "24.17.0",
          checked_at: "2026-12-05T05:00:00Z",
          can_install: false,
          can_upgrade: true,
          fallback_download_recommended: false,
          error_detail: null,
        };
      }
      if (cmd === "check_npm_latest_status") {
        npmCheckCount += 1;
        return npmCheckCount === 1
          ? {
              status: "update_available",
              installed_version: "10.7.0",
              latest_version: "11.13.0",
              required_node_engines: "^20.17.0 || >=22.9.0",
              node_version: "22.2.0",
              checked_at: "2026-12-05T05:00:00Z",
              can_upgrade: true,
              error_detail: null,
            }
          : npmUpToDate;
      }
      if (cmd === "run_node_winget_action") {
        return {
          outcome: "upgraded",
          exit_code: 0,
          before_node_version: "22.2.0",
          after_node_version: "24.17.0",
          after_npm_version: "11.13.0",
          restart_recommended: false,
          prerequisites: afterNodePrereq,
          detail: null,
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await screen.findByTestId("node-version-badge");
    await user.click(screen.getByTestId("btn-check-node-npm-updates"));
    await user.click(await screen.findByTestId("btn-upgrade-node-npm"));
    await user.click(await screen.findByTestId("btn-node-npm-confirm"));

    await waitFor(() => {
      expect(screen.getByTestId("node-winget-action-result")).toHaveAttribute("data-outcome", "upgraded");
      expect(screen.getByTestId("npm-uptodate-badge")).toBeInTheDocument();
    });
    expect(mockInvoke).not.toHaveBeenCalledWith("run_npm_latest_upgrade");
  });

  it("displays partial results and failure details when one of the two checks fails", async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqReady;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      if (cmd === "check_node_winget_status") {
        throw new Error("winget network error");
      }
      if (cmd === "check_npm_latest_status") {
        return {
          status: "update_available",
          installed_version: "10.7.0",
          latest_version: "11.13.0",
          required_node_engines: "^20.17.0 || >=22.9.0",
          node_version: "22.2.0",
          checked_at: "2026-12-05T05:00:00Z",
          can_upgrade: true,
          error_detail: null,
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await screen.findByTestId("node-version-badge");
    await user.click(screen.getByTestId("btn-check-node-npm-updates"));

    const fallback = await screen.findByTestId("node-winget-fallback-banner");
    expect(fallback).toHaveAttribute("data-status", "check_failed");
    expect(fallback).toHaveTextContent("winget network error");
    // npm result still renders and remains upgradable from the unified header
    expect(screen.getByTestId("npm-update-badge")).toBeInTheDocument();
    expect(screen.getByTestId("btn-upgrade-node-npm")).toBeInTheDocument();
    expect(screen.getByTestId("btn-open-node-download")).toBeInTheDocument();
  });

  it.each(["winget_unavailable", "unmanaged_install", "check_failed"] as const)(
    "shows fallback warning and official download button when WinGet check returns %s",
    async (wingetStatus) => {
      const user = userEvent.setup();
      mockInvoke.mockImplementation(async (cmd: string) => {
        if (cmd === "get_node_prerequisites_status") return dummyPrereqReady;
        if (cmd === "get_cli_tools_status") return dummyCliTools;
        if (cmd === "get_cli_auth_status") return dummyAuthInfo;
        if (cmd === "check_node_winget_status") {
          return {
            status: wingetStatus,
            winget_available: wingetStatus !== "winget_unavailable",
            package_id: "OpenJS.NodeJS.LTS",
            installed_version: "22.2.0",
            available_version: null,
            checked_at: "2026-12-05T05:00:00Z",
            can_install: false,
            can_upgrade: false,
            fallback_download_recommended: true,
            error_detail: wingetStatus === "check_failed" ? "timeout" : null,
          };
        }
        if (cmd === "check_npm_latest_status") return npmUpToDate;
        if (cmd === "open_node_download_page") return null;
        return null;
      });

      render(
        <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
          <CliToolsSettingsPanel />
        </LanguageContext.Provider>
      );

      await screen.findByTestId("node-version-badge");
      await user.click(screen.getByTestId("btn-check-node-npm-updates"));

      const banner = await screen.findByTestId("node-winget-fallback-banner");
      expect(banner).toHaveAttribute("data-status", wingetStatus);
      expect(screen.queryByTestId("btn-upgrade-node-npm")).not.toBeInTheDocument();
      expect(screen.queryByTestId("btn-install-node-npm")).not.toBeInTheDocument();

      await user.click(screen.getByTestId("btn-open-node-download"));
      expect(mockInvoke).toHaveBeenCalledWith("open_node_download_page");
    }
  );

  it.each(["cancelled", "elevation_required", "failed", "already_up_to_date"] as const)(
    "runs unified install flow and displays distinct outcome banner for %s",
    async (outcome) => {
      const user = userEvent.setup();
      mockInvoke.mockImplementation(async (cmd: string) => {
        if (cmd === "get_node_prerequisites_status") return dummyPrereqMissing;
        if (cmd === "get_cli_tools_status") return dummyCliTools;
        if (cmd === "get_cli_auth_status") return dummyAuthInfo;
        if (cmd === "check_node_winget_status") {
          return {
            status: "not_installed",
            winget_available: true,
            package_id: "OpenJS.NodeJS.LTS",
            installed_version: null,
            available_version: "24.17.0",
            checked_at: "2026-12-05T05:00:00Z",
            can_install: true,
            can_upgrade: false,
            fallback_download_recommended: false,
            error_detail: null,
          };
        }
        if (cmd === "check_npm_latest_status") {
          return {
            status: "node_or_npm_missing",
            installed_version: null,
            latest_version: null,
            required_node_engines: null,
            node_version: null,
            checked_at: "2026-12-05T05:00:00Z",
            can_upgrade: false,
            error_detail: null,
          };
        }
        if (cmd === "run_node_winget_action") {
          return {
            outcome,
            exit_code: outcome === "cancelled" ? 1602 : outcome === "elevation_required" ? 740 : 1,
            before_node_version: null,
            after_node_version: null,
            after_npm_version: null,
            restart_recommended: false,
            prerequisites: dummyPrereqMissing,
            detail: outcome === "failed" ? "installer error" : null,
          };
        }
        return null;
      });

      render(
        <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
          <CliToolsSettingsPanel />
        </LanguageContext.Provider>
      );

      await screen.findByTestId("node-not-installed-badge");
      await user.click(screen.getByTestId("btn-check-node-npm-updates"));
      await user.click(await screen.findByTestId("btn-install-node-npm"));
      await user.click(await screen.findByTestId("btn-node-npm-confirm"));

      const resultEl = await screen.findByTestId("node-winget-action-result");
      expect(resultEl).toHaveAttribute("data-outcome", outcome);
      if (outcome === "failed") {
        expect(resultEl).toHaveTextContent("installer error");
      }
    }
  );

  it("re-checks npm status after successful install so stale node_or_npm_missing warning is cleared", async () => {
    const user = userEvent.setup();
    let npmCheckCount = 0;
    const installedPrereq: NodePrerequisiteStatus = {
      ...dummyPrereqReady,
      node_version: "24.17.0",
      node_major_version: 24,
      npm_version: "11.13.0",
    };

    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqMissing;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      if (cmd === "check_node_winget_status") {
        return {
          status: "not_installed",
          winget_available: true,
          package_id: "OpenJS.NodeJS.LTS",
          installed_version: null,
          available_version: "24.17.0",
          checked_at: "2026-12-05T05:00:00Z",
          can_install: true,
          can_upgrade: false,
          fallback_download_recommended: false,
          error_detail: null,
        };
      }
      if (cmd === "check_npm_latest_status") {
        npmCheckCount += 1;
        return npmCheckCount === 1
          ? {
              status: "node_or_npm_missing",
              installed_version: null,
              latest_version: null,
              required_node_engines: null,
              node_version: null,
              checked_at: "2026-12-05T05:00:00Z",
              can_upgrade: false,
              error_detail: null,
            }
          : npmUpToDate;
      }
      if (cmd === "run_node_winget_action") {
        return {
          outcome: "installed",
          exit_code: 0,
          before_node_version: null,
          after_node_version: "24.17.0",
          after_npm_version: "11.13.0",
          restart_recommended: true,
          prerequisites: installedPrereq,
          detail: null,
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await screen.findByTestId("node-not-installed-badge");
    await user.click(screen.getByTestId("btn-check-node-npm-updates"));
    expect(await screen.findByTestId("npm-update-warning-banner")).toHaveAttribute(
      "data-status",
      "node_or_npm_missing"
    );

    await user.click(screen.getByTestId("btn-install-node-npm"));
    await user.click(await screen.findByTestId("btn-node-npm-confirm"));

    await waitFor(() => {
      expect(screen.getByTestId("node-winget-action-result")).toHaveAttribute("data-outcome", "installed");
      expect(screen.queryByTestId("npm-update-warning-banner")).not.toBeInTheDocument();
      expect(screen.getByTestId("npm-uptodate-badge")).toBeInTheDocument();
      expect(screen.getByTestId("node-version-badge")).toHaveTextContent("v24.17.0");
      expect(screen.getByTestId("npm-version-badge")).toHaveTextContent("v11.13.0");
    });
    expect(npmCheckCount).toBe(2);
  });

  it("blocks npm upgrade and shows engines.node warning when Node.js is incompatible", async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_node_prerequisites_status") return dummyPrereqOutdated;
      if (cmd === "get_cli_tools_status") return dummyCliTools;
      if (cmd === "get_cli_auth_status") return dummyAuthInfo;
      if (cmd === "check_node_winget_status") return wingetUpToDate;
      if (cmd === "check_npm_latest_status") {
        return {
          status: "node_incompatible",
          installed_version: "10.2.0",
          latest_version: "11.13.0",
          required_node_engines: "^20.17.0 || >=22.9.0",
          node_version: "18.19.0",
          checked_at: "2026-12-05T05:10:00Z",
          can_upgrade: false,
          error_detail: null,
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsSettingsPanel />
      </LanguageContext.Provider>
    );

    await screen.findByTestId("npm-version-badge");
    await user.click(screen.getByTestId("btn-check-node-npm-updates"));

    const warnBanner = await screen.findByTestId("npm-update-warning-banner");
    expect(warnBanner).toHaveAttribute("data-status", "node_incompatible");
    expect(warnBanner).toHaveTextContent("^20.17.0 || >=22.9.0");
    expect(screen.queryByTestId("btn-upgrade-node-npm")).not.toBeInTheDocument();
  });

  it("defines all unified Node.js & npm i18n keys across all 8 locale files", async () => {
    const locales = await Promise.all([
      import("../i18n/lang/de"),
      import("../i18n/lang/en"),
      import("../i18n/lang/es"),
      import("../i18n/lang/fr"),
      import("../i18n/lang/ja"),
      import("../i18n/lang/ko"),
      import("../i18n/lang/zh-CN"),
      import("../i18n/lang/zh-TW"),
    ]);
    const keys = [
      "cliTools.nodeWingetCheckUpdates",
      "cliTools.nodeWingetChecking",
      "cliTools.nodeWingetInstallBtn",
      "cliTools.nodeWingetUpgradeBtn",
      "cliTools.nodeWingetUpToDate",
      "cliTools.nodeWingetUpdateAvailable",
      "cliTools.nodeWingetUnavailable",
      "cliTools.nodeWingetUnmanaged",
      "cliTools.nodeWingetCheckFailed",
      "cliTools.nodeWingetOpenOfficialSite",
      "cliTools.nodeWingetRunning",
      "cliTools.nodeWingetConfirmTitleInstall",
      "cliTools.nodeWingetConfirmTitleUpgrade",
      "cliTools.nodeWingetConfirmTarget",
      "cliTools.nodeWingetConfirmCurrent",
      "cliTools.nodeWingetConfirmNext",
      "cliTools.nodeWingetConfirmNotInstalled",
      "cliTools.nodeWingetConfirmUacNotice",
      "cliTools.nodeWingetConfirmRestartNotice",
      "cliTools.nodeWingetConfirmProceed",
      "cliTools.nodeWingetOutcomeInstalled",
      "cliTools.nodeWingetOutcomeUpgraded",
      "cliTools.nodeWingetOutcomeAlreadyUpToDate",
      "cliTools.nodeWingetOutcomeCancelled",
      "cliTools.nodeWingetOutcomeElevationRequired",
      "cliTools.nodeWingetOutcomeUnmanaged",
      "cliTools.nodeWingetOutcomeBusy",
      "cliTools.nodeWingetOutcomeFailed",
      "cliTools.nodeWingetOutcomeUnknown",
      "cliTools.nodeWingetRestartRecommendedBanner",
      "cliTools.npmUpdateCheck",
      "cliTools.npmUpdateChecking",
      "cliTools.npmUpdateBtn",
      "cliTools.npmUpdateUpToDate",
      "cliTools.npmUpdateAvailable",
      "cliTools.npmUpdateNodeIncompatible",
      "cliTools.npmUpdateNodeRequired",
      "cliTools.npmUpdateMissing",
      "cliTools.npmUpdateCheckFailed",
      "cliTools.npmUpdateRunning",
      "cliTools.npmUpdateConfirmTitle",
      "cliTools.npmUpdateConfirmTarget",
      "cliTools.npmUpdateConfirmCurrent",
      "cliTools.npmUpdateConfirmNext",
      "cliTools.npmUpdateConfirmNodeVersion",
      "cliTools.npmUpdateConfirmProceed",
      "cliTools.npmUpdateOutcomeUpgraded",
      "cliTools.npmUpdateOutcomeAlreadyUpToDate",
      "cliTools.npmUpdateOutcomeNodeIncompatible",
      "cliTools.npmUpdateOutcomeElevationRequired",
      "cliTools.npmUpdateOutcomeBusy",
      "cliTools.npmUpdateOutcomeFailed",
      "cliTools.npmUpdateOutcomeUnknown",
      "cliTools.nodeNpmInstallBtn",
      "cliTools.nodeNpmUpgradeBothBtn",
      "cliTools.nodeNpmConfirmTitleInstall",
      "cliTools.nodeNpmConfirmTitleUpgrade",
      "cliTools.nodeNpmRunning",
      "cliTools.nodeNpmSkipNpmUntilRestart",
    ] as const;

    for (const mod of locales) {
      expect(mod.translations["cliTools.nodePrerequisitesDesc"]).toContain("Antigravity");
      expect(mod.translations["cliTools.nodePrerequisitesDesc"]).not.toContain("Gemini");
      for (const k of keys) {
        const val = mod.translations[k];
        expect(typeof val).toBe("string");
        expect(val.trim().length).toBeGreaterThan(0);
      }
    }
  });
});
