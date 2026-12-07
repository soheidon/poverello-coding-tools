import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import CliToolsCard from "./CliToolsCard";
import { LanguageContext } from "../i18n";
import type { CliToolInfo } from "../types";

const mockInvoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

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
    installed: false,
    path: null,
    installed_version: null,
    latest_version: null,
    latest_checked_at: null,
    package_name: "@deepseek-ai/dsh",
    is_preview: true,
    update_available: false,
    check_id: null,
    prerequisite_error: null,
  },
];

describe("CliToolsCard Component", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockInvoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "get_cli_tools_status") {
        return dummyCliTools;
      }
      if (command === "get_cli_auth_status") {
        return [
          {
            name: "codex",
            status: "authenticated",
            auth_type: "ChatGPT Plus",
            message: null,
            can_launch_login: true,
            account_identity: "soheidon@yahoo.co.jp",
            codex_home: "C:\\Users\\Sohei\\.codex",
            last_checked_at: "2026-11-01T15:00:00.000Z",
          },
          { name: "dsh", status: "unknown", auth_type: null, message: null, can_launch_login: true,
            dsh_api_key_status: "configured", dsh_api_connection_status: "not_tested",
            last_checked_at: "2026-11-01T15:00:00.000Z" },
        ];
      }
      if (command === "launch_cli_auth") {
        return null;
      }
      if (command === "check_cli_tools_latest_version") {
        return [
          {
            ...dummyCliTools[0],
            latest_version: "0.164.0",
            update_available: true,
            check_id: "check_valid_123",
          },
          {
            ...dummyCliTools[1],
            latest_version: "0.2.1-rc.5",
            update_available: false,
            check_id: "check_valid_123",
          },
        ];
      }
      if (command === "update_cli_tool") {
        const payload = args as { name: string; checkId: string };
        return {
          name: payload.name,
          display_name: "Codex CLI",
          installed: true,
          path: `C:\\dummy\\${payload.name}.cmd`,
          installed_version: "0.164.0",
          latest_version: "0.164.0",
          latest_checked_at: null,
          package_name: "@openai/codex",
          is_preview: false,
          update_available: false,
          check_id: null,
          prerequisite_error: null,
        };
      }
      if (command === "install_cli_tool") {
        const payload = args as { name: string };
        return {
          name: payload.name,
          display_name: payload.name === "codex" ? "Codex CLI" : payload.name === "dsh" ? "DeepSeek Harness" : "Gemini CLI",
          installed: true,
          path: `C:\\dummy\\${payload.name}.cmd`,
          installed_version: "1.0.0",
          latest_version: null,
          latest_checked_at: null,
          package_name: payload.name === "codex" ? "@openai/codex" : payload.name === "dsh" ? "@deepseek-ai/dsh" : "@google/gemini-cli",
          is_preview: payload.name === "dsh",
          update_available: false,
          prerequisite_error: null,
        };
      }
      return undefined;
    });
  });

  it("renders 2 CLI tools (Codex CLI and DeepSeek Harness) without Gemini CLI", async () => {
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("cli-tools-card")).toBeInTheDocument();
    });

    // Codex CLI (installed and up to date, no update button rendered initially)
    const codexItem = screen.getByTestId("cli-tool-item-codex");
    expect(codexItem).toHaveTextContent("Codex CLI");
    expect(codexItem).toHaveTextContent("0.163.0");
    expect(codexItem).toHaveTextContent("C:\\Users\\Sohei\\AppData\\Roaming\\npm\\codex.cmd");
    expect(screen.queryByTestId("btn-install-codex")).toBeNull();
    expect(screen.queryByTestId("btn-update-codex")).toBeNull();

    // DeepSeek Harness
    const dshItem = screen.getByTestId("cli-tool-item-dsh");
    expect(dshItem).toHaveTextContent("DeepSeek Harness");
    expect(dshItem.textContent).not.toMatch(/Developer Preview|cliToolPreviewNotice/);
    expect(screen.queryByTestId("preview-badge")).toBeNull();
    expect(screen.getByTestId("btn-install-dsh").textContent).toMatch(/Install|cliToolInstallBtn/);

    // Gemini CLI is removed
    expect(screen.queryByTestId("cli-tool-item-gemini")).toBeNull();
  });

  it("checks latest versions on Check for Updates button click and allows update", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("btn-check-latest")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("btn-check-latest"));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("check_cli_tools_latest_version");
      expect(screen.getByTestId("update-badge-codex").textContent).toMatch(/0\.164\.0/);
      expect(screen.getByTestId("btn-update-codex")).toBeInTheDocument();
    });

    // Click Update on Codex CLI
    await user.click(screen.getByTestId("btn-update-codex"));
    expect(screen.getByTestId("cli-confirm-modal")).toBeInTheDocument();
    expect(screen.getByTestId("cli-confirm-modal")).toHaveTextContent("@openai/codex@0.164.0");

    // Proceed with update
    await user.click(screen.getByTestId("cli-confirm-proceed"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("update_cli_tool", { name: "codex", checkId: "check_valid_123" });
    });
  });

  it("opens confirmation modal on click and proceeds with install on confirmation", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("btn-install-dsh")).toBeInTheDocument();
    });

    // Click Install on DeepSeek Harness
    await user.click(screen.getByTestId("btn-install-dsh"));

    expect(screen.getByTestId("cli-confirm-modal")).toBeInTheDocument();
    expect(screen.getByTestId("cli-confirm-modal")).toHaveTextContent("@deepseek-ai/dsh@latest");

    // Proceed
    await user.click(screen.getByTestId("cli-confirm-proceed"));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("install_cli_tool", { name: "dsh" });
    });
  });

  it("renders Codex auth badge, DSH readiness without login/WebUI/Gemini, and launches Codex auth modal", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      // Codex auth badge
      expect(screen.getByTestId("auth-badge-codex")).toHaveTextContent("ChatGPT Plus");
      // DSH readiness and Gateway API key state without login/WebUI controls
      expect(screen.queryByTestId("auth-badge-dsh")).toBeNull();
      expect(screen.queryByTestId("btn-launch-auth-dsh")).toBeNull();
      expect(screen.queryByTestId("btn-open-dsh-web")).toBeNull();
      expect(screen.queryByTestId("dsh-web-status")).toBeNull();
      expect(screen.queryByTestId("dsh-account-status")).toBeNull();
      expect(screen.getByTestId("dsh-readiness-badge")).toHaveAttribute("data-state", "not_installed");
      expect(screen.getByTestId("dsh-api-key-status")).toHaveTextContent("cliTools.dshApiKeyAutoApplied");
      expect(screen.getByTestId("dsh-api-connection-status")).toHaveTextContent("cliTools.dshApiNotTested");
      // Gemini CLI is removed
      expect(screen.queryByTestId("cli-tool-item-gemini")).toBeNull();
      expect(screen.queryByTestId("gemini-sandbox-warning")).toBeNull();
    });

    // Click launch auth on Codex
    const launchCodexBtn = screen.getByTestId("btn-launch-auth-codex");
    await user.click(launchCodexBtn);

    // Modal appears
    expect(screen.getByTestId("cli-auth-modal")).toBeInTheDocument();
    expect(screen.getByTestId("cli-auth-modal")).toHaveTextContent("Codex CLI");

    // Cancel modal
    await user.click(screen.getByTestId("cli-auth-cancel"));
    expect(screen.queryByTestId("cli-auth-modal")).toBeNull();
  });

  it("shows DSH setup-required readiness and disables API test when Gateway key is not configured", async () => {
    const dshInstalled = { ...dummyCliTools[1], installed: true, installed_version: "0.2.1-rc.5" };
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return [dshInstalled];
      if (command === "get_cli_auth_status") return [{
        name: "dsh",
        status: "unknown",
        auth_type: null,
        message: null,
        can_launch_login: true,
        dsh_api_key_status: "not_configured",
        dsh_api_connection_status: "not_tested",
      }];
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    expect(await screen.findByTestId("dsh-readiness-badge")).toHaveAttribute("data-state", "needs_api_key");
    expect(screen.getByTestId("dsh-api-key-status")).toHaveTextContent("cliTools.dshApiKeyNotConfiguredGateway");
    expect(screen.getByTestId("btn-test-dsh-api")).toBeDisabled();
  });

  it("renders Codex account identity, effective Codex Home, and supports re-checking auth status", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("auth-badge-codex")).toHaveTextContent("ChatGPT Plus");
      expect(screen.getByTestId("codex-account-identity")).toHaveTextContent("soheidon@yahoo.co.jp");
      expect(screen.getByTestId("codex-effective-home")).toHaveTextContent("C:\\Users\\Sohei\\.codex");
      expect(screen.getByTestId("btn-recheck-auth-codex")).toBeInTheDocument();
    });

    // Click Re-check button
    const recheckBtn = screen.getByTestId("btn-recheck-auth-codex");
    await user.click(recheckBtn);

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("get_cli_auth_status");
    });
  });

  it("omits redundant DSH recheck button and refreshes status via card Refresh without calling external API", async () => {
    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );
    await waitFor(() => expect(screen.getByTestId("dsh-api-connection-status")).toBeInTheDocument());
    expect(screen.queryByTestId("btn-recheck-auth-dsh")).toBeNull();

    await user.click(screen.getByRole("button", { name: "antigravity.btnRefresh" }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("get_cli_auth_status");
      expect(screen.getByTestId("dsh-api-connection-status")).toHaveTextContent("cliTools.dshApiNotTested");
    });
  });

  it("renders execution error badge and diagnostic message when tool has execution_error", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") {
        return [
          {
            name: "codex",
            display_name: "Codex CLI",
            installed: false,
            path: "C:\\broken\\codex.cmd",
            installed_version: null,
            latest_version: null,
            latest_checked_at: null,
            package_name: "@openai/codex",
            is_preview: false,
            update_available: false,
            check_id: null,
            prerequisite_error: null,
            execution_error: "Process exited with 0xC0000142 STATUS_DLL_INIT_FAILED",
          },
        ];
      }
      if (command === "get_cli_auth_status") return [];
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("install-status-codex")).toHaveTextContent("cliTools.executionErrorBadge");
      expect(screen.getByTestId("execution-error-codex")).toHaveTextContent("STATUS_DLL_INIT_FAILED");
    });
  });

  it("renders latest_check_error when registry update check fails for a tool", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") {
        return dummyCliTools;
      }
      if (command === "get_cli_auth_status") return [];
      if (command === "check_cli_tools_latest_version") {
        return [
          dummyCliTools[0],
          {
            ...dummyCliTools[1],
            latest_check_error: "EAI_AGAIN registry.npmjs.org network unreachable",
          },
        ];
      }
      return null;
    });

    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("btn-check-latest")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("btn-check-latest"));

    await waitFor(() => {
      expect(screen.getByTestId("latest-check-error-dsh")).toHaveTextContent("network unreachable");
      expect(screen.getByTestId("cli-tools-error")).toHaveTextContent("cliTools.latestCheckFailed");
    });
  });

  it("renders outcome_unknown warning and calls recover_cli_tool_state on safe recheck", async () => {
    mockInvoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "get_cli_tools_status") {
        return [
          {
            ...dummyCliTools[0],
            outcome_unknown: "Installation process timed out after 120 seconds",
          },
        ];
      }
      if (command === "get_cli_auth_status") return [];
      if (command === "recover_cli_tool_state") {
        return {
          ...dummyCliTools[0],
          outcome_unknown: null as string | null,
        };
      }
      return null;
    });

    const user = userEvent.setup();
    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("outcome-unknown-box-codex")).toBeInTheDocument();
      expect(screen.getByTestId("outcome-unknown-box-codex")).toHaveTextContent("timed out after 120 seconds");
      expect(screen.getByTestId("btn-recover-outcome-unknown-codex")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("btn-recover-outcome-unknown-codex"));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("recover_cli_tool_state", { name: "codex" });
    });
  });

  it("renders distinct badges for installed, execution_error, unknown, and not_installed statuses", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") {
        return [
          { ...dummyCliTools[0], status: "installed" },
          { ...dummyCliTools[1], status: "execution_error", execution_error: "spawn error" },
        ];
      }
      if (command === "get_cli_auth_status") return [];
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("install-status-codex")).toHaveTextContent("antigravity.cliToolInstalled");
      expect(screen.getByTestId("install-status-dsh")).toHaveTextContent("cliTools.executionErrorBadge");
    });
  });

  it("refetches status after update timeout failure, disables action, and preserves original error", async () => {
    const user = userEvent.setup();
    let toolsState: CliToolInfo[] = [
      {
        ...dummyCliTools[1],
        installed: true,
        path: "C:\\Users\\Sohei\\AppData\\Roaming\\npm\\dsh.cmd",
        installed_version: "0.2.0",
        latest_version: "0.2.1",
        update_available: true,
        check_id: "check_dsh_1",
        status: "installed",
      },
    ];
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return toolsState;
      if (command === "get_cli_auth_status") return [];
      if (command === "update_cli_tool") {
        toolsState = [
          {
            ...toolsState[0],
            status: "unknown",
            outcome_unknown: "Update process timed out after 120 seconds",
          },
        ];
        throw new Error("Update of 'dsh' timed out after 120 seconds. Outcome unknown.");
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const updateBtn = await screen.findByTestId("btn-update-dsh");
    await user.click(updateBtn);
    await user.click(await screen.findByTestId("cli-confirm-proceed"));

    await waitFor(() => {
      expect(screen.getByTestId("cli-tools-error")).toHaveTextContent(
        "Update of 'dsh' timed out after 120 seconds. Outcome unknown.",
      );
      expect(screen.getByTestId("outcome-unknown-box-dsh")).toBeInTheDocument();
      expect(screen.getByTestId("btn-recover-outcome-unknown-dsh")).toBeInTheDocument();
      expect(screen.getByTestId("btn-update-dsh")).toBeDisabled();
    });
  });

  it("preserves error display and keeps install enabled when failure does not record OUTCOME_UNKNOWN", async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return [dummyCliTools[1]];
      if (command === "get_cli_auth_status") return [];
      if (command === "install_cli_tool") {
        throw new Error("Cannot install 'dsh': invalid npm global prefix");
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const installBtn = await screen.findByTestId("btn-install-dsh");
    await user.click(installBtn);
    await user.click(await screen.findByTestId("cli-confirm-proceed"));

    await waitFor(() => {
      expect(screen.getByTestId("cli-tools-error")).toHaveTextContent(
        "Cannot install 'dsh': invalid npm global prefix",
      );
      expect(screen.queryByTestId("outcome-unknown-box-dsh")).not.toBeInTheDocument();
      expect(screen.getByTestId("btn-install-dsh")).not.toBeDisabled();
    });
  });


  it("runs test_dsh_api_connection only on explicit click and updates readiness across available, auth_error, and connection_error", async () => {
    const user = userEvent.setup();
    const dshInstalled = { ...dummyCliTools[1], installed: true, installed_version: "0.2.1-rc.5" };
    let testCalls = 0;
    const responses = [
      { status: "available", http_status: 200, checked_at: "2026-12-02T04:00:00Z", message: "DeepSeek API is available." },
      { status: "auth_error", http_status: 401, checked_at: "2026-12-02T04:01:00Z", message: "DeepSeek API key was rejected (HTTP 401)." },
      { status: "connection_error", http_status: null, checked_at: "2026-12-02T04:02:00Z", message: "Connection failed" },
    ];

    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return [dshInstalled];
      if (command === "get_cli_auth_status") {
        return [{
          name: "dsh",
          status: "unknown",
          auth_type: null,
          message: null,
          can_launch_login: true,
          dsh_api_key_status: "configured",
          dsh_api_connection_status: "not_tested",
        }];
      }
      if (command === "test_dsh_api_connection") {
        const idx = Math.min(testCalls, responses.length - 1);
        testCalls += 1;
        return responses[idx];
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    expect(await screen.findByTestId("dsh-readiness-badge")).toHaveAttribute("data-state", "untested");
    expect(screen.queryByTestId("btn-check-update-dsh")).toBeNull();
    expect(screen.getByTestId("btn-test-dsh-api")).not.toHaveClass("btn-primary");
    await user.click(screen.getByRole("button", { name: "antigravity.btnRefresh" }));
    expect(testCalls).toBe(0);

    // 1. available
    await user.click(screen.getByTestId("btn-test-dsh-api"));
    await waitFor(() => {
      expect(testCalls).toBe(1);
      expect(screen.getByTestId("dsh-readiness-badge")).toHaveAttribute("data-state", "available");
      expect(screen.getByTestId("dsh-api-connection-status")).toHaveTextContent("HTTP 200");
    });

    // 2. auth_error
    await user.click(screen.getByTestId("btn-test-dsh-api"));
    await waitFor(() => {
      expect(testCalls).toBe(2);
      expect(screen.getByTestId("dsh-readiness-badge")).toHaveAttribute("data-state", "unavailable");
      expect(screen.getByTestId("dsh-api-connection-status")).toHaveTextContent("cliTools.dshApiAuthError");
    });

    // 3. connection_error
    await user.click(screen.getByTestId("btn-test-dsh-api"));
    await waitFor(() => {
      expect(testCalls).toBe(3);
      expect(screen.getByTestId("dsh-readiness-badge")).toHaveAttribute("data-state", "unavailable");
      expect(screen.getByTestId("dsh-api-connection-status")).toHaveTextContent("cliTools.dshApiConnectionError");
    });
  });

  it("checks DSH update via top-level Check for Updates button and updates through btn-update-dsh modal", async () => {
    const user = userEvent.setup();
    const dshInstalled: CliToolInfo = {
      ...dummyCliTools[1],
      installed: true,
      path: "C:\\Users\\Sohei\\AppData\\Roaming\\npm\\dsh.cmd",
      installed_version: "0.2.1-rc.5",
    };
    let updateAvailable = false;

    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return [dshInstalled];
      if (command === "get_cli_auth_status") {
        return [{
          name: "dsh",
          status: "unknown",
          auth_type: null,
          message: null,
          can_launch_login: true,
          dsh_api_key_status: "configured",
          dsh_api_connection_status: "not_tested",
        }];
      }
      if (command === "check_cli_tools_latest_version") {
        if (!updateAvailable) {
          return [{
            ...dshInstalled,
            latest_version: "0.2.1-rc.5",
            update_available: false,
            check_id: "check_latest_1",
          }];
        }
        return [{
          ...dshInstalled,
          latest_version: "0.2.2",
          update_available: true,
          check_id: "check_update_2",
        }];
      }
      if (command === "update_cli_tool") {
        return {
          ...dshInstalled,
          installed_version: "0.2.2",
          latest_version: "0.2.2",
          update_available: false,
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    // Duplicate row button must not exist
    await screen.findByTestId("cli-tool-item-dsh");
    expect(screen.queryByTestId("btn-check-update-dsh")).toBeNull();

    // Case 1: up-to-date via top-level btn-check-latest -> no update button, shows success notice
    await user.click(screen.getByTestId("btn-check-latest"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("check_cli_tools_latest_version");
      expect(screen.queryByTestId("btn-update-dsh")).toBeNull();
      expect(screen.getByTestId("cli-success-msg")).toBeInTheDocument();
    });

    // Case 2: update available via top-level btn-check-latest -> btn-update-dsh appears -> modal -> update
    updateAvailable = true;
    await user.click(screen.getByTestId("btn-check-latest"));
    await user.click(await screen.findByTestId("btn-update-dsh"));
    expect(await screen.findByTestId("cli-confirm-modal")).toBeInTheDocument();
    expect(screen.getByTestId("cli-confirm-modal")).toHaveTextContent("@deepseek-ai/dsh@0.2.2");

    await user.click(screen.getByTestId("cli-confirm-proceed"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("update_cli_tool", {
        name: "dsh",
        checkId: "check_update_2",
      });
    });
  });

  it("preserves superseded check_id error on DSH update failure, refetches tools, and succeeds on retry via btn-check-latest", async () => {
    const user = userEvent.setup();
    const dshInstalled: CliToolInfo = {
      ...dummyCliTools[1],
      installed: true,
      path: "C:\\Users\\Sohei\\AppData\\Roaming\\npm\\dsh.cmd",
      installed_version: "0.2.1-rc.5",
    };
    let getStatusCalls = 0;
    let checkAttempt = 0;

    mockInvoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "get_cli_tools_status") {
        getStatusCalls += 1;
        return [dshInstalled];
      }
      if (command === "get_cli_auth_status") return [];
      if (command === "check_cli_tools_latest_version") {
        checkAttempt += 1;
        return [{
          ...dshInstalled,
          latest_version: "0.2.2",
          update_available: true,
          check_id: checkAttempt === 1 ? "stale_check_id" : "fresh_check_id",
        }];
      }
      if (command === "update_cli_tool") {
        const payload = args as { name: string; checkId: string };
        if (payload.checkId === "stale_check_id") {
          throw new Error("Invalid or superseded update check ID. Please check for updates again.");
        }
        return {
          ...dshInstalled,
          installed_version: "0.2.2",
          latest_version: "0.2.2",
          update_available: false,
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "en", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await user.click(await screen.findByTestId("btn-check-latest"));
    await user.click(await screen.findByTestId("btn-update-dsh"));
    await user.click(await screen.findByTestId("cli-confirm-proceed"));

    await waitFor(() => {
      expect(screen.getByTestId("cli-tools-error")).toHaveTextContent(
        "Invalid or superseded update check ID. Please check for updates again.",
      );
      expect(getStatusCalls).toBeGreaterThanOrEqual(2);
      expect(screen.getByTestId("btn-check-latest")).not.toBeDisabled();
    });

    // Retry via btn-check-latest with fresh check_id succeeds
    await user.click(screen.getByTestId("btn-check-latest"));
    await user.click(await screen.findByTestId("btn-update-dsh"));
    await user.click(await screen.findByTestId("cli-confirm-proceed"));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("update_cli_tool", {
        name: "dsh",
        checkId: "fresh_check_id",
      });
    });
  });

  it("displays Antigravity CLI unknown auth status, opens Antigravity-specific modal, cancels without launch, and launches on confirm", async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") {
        const req = args as { refresh?: boolean } | undefined;
        if (req?.refresh) {
          return {
            is_dev_channel: true,
            installed: true,
            path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
            sha256: "abc123",
            readiness: "available",
            auth_status: "authenticated",
            auth_check_supported: true,
            auth_checked_at: "2026-12-02T12:00:00Z",
            auth_generation: 2,
            can_launch_login: true,
            reasons: [],
            profile_retention_notice: "History is stored in ~/.gemini/antigravity-cli.",
          };
        }
        return {
          is_dev_channel: true,
          installed: true,
          path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
          sha256: "abc123",
          readiness: "available",
          auth_status: "unknown",
          auth_check_supported: true,
          auth_checked_at: null,
          auth_generation: 1,
          can_launch_login: true,
          reasons: [],
          profile_retention_notice: "History is stored in ~/.gemini/antigravity-cli.",
        };
      }
      if (command === "launch_cli_auth") return null;
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const authBadge = await screen.findByTestId("auth-badge-antigravity_cli");
    expect(authBadge.textContent).toContain("?");
    expect(screen.getByTestId("antigravity-cli-auth-status")).not.toHaveTextContent("公式の非対話確認手段は未確認");

    // Recheck calls get_antigravity_cli_status({ refresh: true }) and updates badge to authenticated
    const recheckBtn = screen.getByTestId("btn-recheck-auth-antigravity_cli");
    await user.click(recheckBtn);
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("get_antigravity_cli_status", { refresh: true });
      expect(screen.getByTestId("auth-badge-antigravity_cli").textContent).toContain("✓");
      expect(screen.queryByTestId("antigravity-cli-last-checked")).not.toBeInTheDocument();
    });

    const loginBtn = screen.getByTestId("btn-open-antigravity_cli");
    expect(loginBtn).toHaveTextContent("cliTools.btnLaunchAuth");
    await user.click(loginBtn);

    const modal = await screen.findByTestId("cli-auth-modal");
    expect(modal).toHaveTextContent("Antigravity CLI");
    expect(modal).not.toHaveTextContent("(agy)");
    const modalDesc = await screen.findByTestId("cli-auth-modal-desc");
    expect(modalDesc).toHaveTextContent("cliTools.antigravityOpenCliModalDesc");

    // Cancel closes modal without calling launch_cli_auth
    await user.click(screen.getByTestId("cli-auth-cancel"));
    expect(screen.queryByTestId("cli-auth-modal")).not.toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith("launch_cli_auth", expect.anything());

    // Confirm calls launch_cli_auth with antigravity_cli
    await user.click(loginBtn);
    await user.click(await screen.findByTestId("cli-auth-proceed"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("launch_cli_auth", {
        toolName: "antigravity_cli",
      });
    });
  });

  it("drops stale Antigravity CLI recheck response when login launch occurs while recheck is in flight", async () => {
    const user = userEvent.setup();
    let resolveStaleRecheck!: (val: unknown) => void;
    const staleRecheckPromise = new Promise((resolve) => {
      resolveStaleRecheck = resolve;
    });

    mockInvoke.mockImplementation((command: string, args?: unknown) => {
      if (command === "get_cli_tools_status") return Promise.resolve(dummyCliTools);
      if (command === "get_cli_auth_status") return Promise.resolve([]);
      if (command === "get_antigravity_cli_status") {
        const req = args as { refresh?: boolean } | undefined;
        if (req?.refresh) {
          return staleRecheckPromise;
        }
        return Promise.resolve({
          is_dev_channel: true,
          installed: true,
          path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
          sha256: "abc123",
          readiness: "available",
          auth_status: "unknown",
          auth_check_supported: true,
          auth_checked_at: null,
          auth_generation: 1,
          can_launch_login: true,
          reasons: [],
          profile_retention_notice: "History is stored in ~/.gemini/antigravity-cli.",
        });
      }
      if (command === "launch_cli_auth") return Promise.resolve(null);
      return Promise.resolve(null);
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await screen.findByTestId("auth-badge-antigravity_cli");

    // Start in-flight recheck
    await user.click(screen.getByTestId("btn-recheck-auth-antigravity_cli"));

    // Launch login while recheck is in flight
    await user.click(screen.getByTestId("btn-open-antigravity_cli"));
    await user.click(await screen.findByTestId("cli-auth-proceed"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("launch_cli_auth", { toolName: "antigravity_cli" });
    });

    // Resolve stale recheck with authenticated & old generation -> must be discarded!
    resolveStaleRecheck({
      is_dev_channel: true,
      installed: true,
      path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
      sha256: "abc123",
      readiness: "available",
      auth_status: "authenticated",
      auth_check_supported: true,
      auth_checked_at: "2026-12-02T12:00:00Z",
      auth_generation: 1,
      can_launch_login: true,
      reasons: [],
      profile_retention_notice: "History is stored in ~/.gemini/antigravity-cli.",
    });

    await waitFor(() => {
      expect(screen.getByTestId("auth-badge-antigravity_cli").textContent).toContain("?");
      expect(screen.queryByTestId("antigravity-cli-last-checked")).not.toBeInTheDocument();
    });
  });

  it("shows blue Update button on Antigravity CLI card when update_available is true, invokes update_antigravity_cli on confirm, and hides/disables appropriately", async () => {
    const user = userEvent.setup();
    let currentAgyStatus = {
      is_dev_channel: true,
      installed: true,
      path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
      sha256: "abc123",
      installed_version: "1.5.24",
      readiness: "available",
      auth_status: "authenticated",
      auth_check_supported: true,
      auth_checked_at: "2026-12-07T00:00:00Z",
      auth_generation: 1,
      status_generation: 1,
      latest_check_supported: true,
      latest_version: "1.5.25",
      update_available: true,
      latest_checked_at: "2026-12-07T00:00:00Z",
      latest_check_error: null,
      outcome_unknown: null as string | null,
      effective_home: "C:\\Users\\Test\\.gemini\\antigravity-cli",
      status_checked_at: "2026-12-07T00:00:00Z",
      can_launch_login: true,
      reasons: [],
      profile_retention_notice: "",
    };

    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") return currentAgyStatus;
      if (command === "update_antigravity_cli") {
        currentAgyStatus = {
          ...currentAgyStatus,
          installed_version: "1.5.25",
          latest_version: "1.5.25",
          update_available: false,
          auth_generation: 2,
          status_generation: 2,
        };
        return currentAgyStatus;
      }
      if (command === "get_node_prerequisites_status") return { node_installed: false, npm_installed: false };
      if (command === "check_node_winget_status") return null;
      if (command === "check_npm_latest_status") return null;
      return null;
    });

    const { rerender } = render(<CliToolsCard />);
    const updateBtn = await screen.findByTestId("btn-update-antigravity_cli");
    expect(updateBtn).toHaveClass("btn-primary");
    expect(updateBtn).not.toBeDisabled();

    await user.click(updateBtn);
    const modal = await screen.findByTestId("cli-confirm-modal");
    expect(modal.textContent).toContain("agy@1.5.25");
    await user.click(screen.getByTestId("cli-confirm-proceed"));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("update_antigravity_cli");
      expect(screen.getByTestId("install-status-antigravity_cli").textContent).toContain("1.5.25");
      expect(screen.queryByTestId("btn-update-antigravity_cli")).not.toBeInTheDocument();
    });

    // When outcome_unknown is set and update_available is true, button must be disabled
    currentAgyStatus = {
      ...currentAgyStatus,
      update_available: true,
      outcome_unknown: "Process termination unconfirmed",
    };
    mockInvoke.mockClear();
    rerender(<CliToolsCard key="outcome-unknown" />);
    const disabledBtn = await screen.findByTestId("btn-update-antigravity_cli");
    expect(disabledBtn).toBeDisabled();

    // When installed is false, button must not be rendered
    currentAgyStatus = {
      ...currentAgyStatus,
      installed: false,
      outcome_unknown: null as string | null,
    };
    rerender(<CliToolsCard key="not-installed" />);
    await screen.findByTestId("cli-tool-row-antigravity_cli");
    expect(screen.queryByTestId("btn-update-antigravity_cli")).not.toBeInTheDocument();
  });

  it("displays Antigravity CLI installed_version, falls back cleanly when null, and never shows Up-to-date when latest_check_supported is false", async () => {
    const user = userEvent.setup();
    let currentInstalledVersion: string | null = "1.5.22";
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") {
        return {
          is_dev_channel: true,
          installed: true,
          path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
          sha256: "abc123",
          installed_version: currentInstalledVersion,
          readiness: "available",
          auth_status: "unknown",
          auth_check_supported: true,
          auth_checked_at: null,
          auth_generation: 1,
          status_generation: 1,
          latest_check_supported: false,
          latest_version: null,
          update_available: false,
          latest_checked_at: null,
          latest_check_error: null,
          outcome_unknown: null as string | null,
          can_launch_login: true,
          reasons: [],
          profile_retention_notice: "History is stored in ~/.gemini/antigravity-cli.",
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const installBadge = await screen.findByTestId("install-status-antigravity_cli");
    expect(installBadge.textContent).toContain("✓");
    expect(installBadge.textContent).toContain("(1.5.22)");
    expect(screen.queryByTestId("uptodate-badge-antigravity_cli")).not.toBeInTheDocument();
    expect(screen.queryByTestId("update-badge-antigravity_cli")).not.toBeInTheDocument();

    // When installed_version is null, render installed badge without parenthetical version
    currentInstalledVersion = null;
    await user.click(screen.getByTestId("btn-recheck-auth-antigravity_cli"));
    await waitFor(() => {
      const updated = screen.getByTestId("install-status-antigravity_cli").textContent ?? "";
      expect(updated).toContain("✓");
      expect(updated).not.toContain("(null)");
      expect(updated).not.toContain("(1.5.22)");
    });
  });

  it("aligns Antigravity CLI card layout with Codex CLI, omits [Dev]/readiness/English notice and last-checked rows across all cards, and orders auth/effective_home/path", async () => {
    const user = userEvent.setup();
    const authTs = "2026-12-03T01:00:00Z";
    const statusTs = "2026-12-03T05:17:28Z";
    let mode: "auth_present" | "auth_null_status_present" = "auth_present";

    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") {
        return [
          {
            tool_name: "codex",
            status: "authenticated",
            auth_type: "chatgpt",
            can_launch_login: true,
            codex_home: "C:\\Users\\Test\\.codex",
            last_checked_at: authTs,
          },
          {
            tool_name: "dsh",
            status: "unknown",
            can_launch_login: false,
            dsh_api_key_status: "configured",
            last_checked_at: authTs,
          },
        ];
      }
      if (command === "get_antigravity_cli_status") {
        return {
          is_dev_channel: true,
          installed: true,
          path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
          sha256: "abc123",
          installed_version: "1.5.22",
          readiness: "available",
          auth_status: mode === "auth_present" ? "authenticated" : "unknown",
          auth_check_supported: true,
          auth_checked_at: mode === "auth_present" ? authTs : null,
          status_checked_at: statusTs,
          effective_home: mode === "auth_present" ? "C:\\Users\\Test\\.gemini\\antigravity-cli" : null,
          auth_generation: 1,
          status_generation: 1,
          latest_check_supported: true,
          latest_version: null,
          update_available: false,
          latest_checked_at: null,
          latest_check_error: null,
          outcome_unknown: null as string | null,
          can_launch_login: true,
          reasons: [],
          profile_retention_notice: "Antigravity CLI stores conversation history, cache, and logs in the standard user profile (~/.gemini/antigravity-cli) unless isolated profile separation is verified.",
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const card = await screen.findByTestId("cli-tool-row-antigravity_cli");
    expect(card).toHaveTextContent("Antigravity CLI");
    expect(card).not.toHaveTextContent("(agy)");
    expect(card).not.toHaveTextContent("[Dev]");
    expect(screen.queryByTestId("antigravity-cli-readiness-badge")).not.toBeInTheDocument();
    expect(card).not.toHaveTextContent("Antigravity CLI stores conversation history");

    // Last-checked rows are omitted on all 3 CLI tool cards even when timestamps exist
    expect(screen.queryByTestId("codex-last-checked")).not.toBeInTheDocument();
    expect(screen.queryByTestId("antigravity-cli-last-checked")).not.toBeInTheDocument();
    expect(screen.queryByTestId("dsh-last-checked")).not.toBeInTheDocument();
    expect(screen.getByTestId("cli-tool-item-codex")).not.toHaveTextContent("npm:");
    expect(screen.getByTestId("cli-tool-item-dsh")).not.toHaveTextContent("npm:");

    const authEl = screen.getByTestId("antigravity-cli-auth-status");
    const homeEl = screen.getByTestId("antigravity-cli-effective-home");
    const pathEl = screen.getByTestId("antigravity-cli-path");

    expect(homeEl).toHaveTextContent("C:\\Users\\Test\\.gemini\\antigravity-cli");
    expect(pathEl).toHaveTextContent("C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe");

    // Verify strict DOM order: auth -> effective_home -> path
    expect(authEl.compareDocumentPosition(homeEl) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(homeEl.compareDocumentPosition(pathEl) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    // When effective_home is null: omit effective_home row as well
    mode = "auth_null_status_present";
    await user.click(screen.getByTestId("btn-recheck-auth-antigravity_cli"));
    await waitFor(() => {
      expect(screen.queryByTestId("antigravity-cli-effective-home")).not.toBeInTheDocument();
      expect(screen.queryByTestId("antigravity-cli-last-checked")).not.toBeInTheDocument();
    });
  });

  it("checks Antigravity CLI latest version via btn-check-latest and displays up-to-date, update-available, and error badges", async () => {
    const user = userEvent.setup();
    let checkResponse: "uptodate" | "update" | "error" = "uptodate";

    const baseAgy = {
      is_dev_channel: true,
      installed: true,
      path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
      sha256: "abc123",
      installed_version: "1.5.22",
      readiness: "available",
      auth_status: "unknown" as const,
      auth_checked_at: null,
      status_checked_at: "2026-12-03T05:17:28Z",
      effective_home: "C:\\Users\\Test\\.gemini\\antigravity-cli",
      auth_generation: 1,
      status_generation: 1,
      latest_check_supported: true,
      latest_version: null as string | null,
      update_available: false,
      latest_checked_at: null as string | null,
      latest_check_error: null as string | null,
      outcome_unknown: null as string | null,
      can_launch_login: true,
      reasons: [] as string[],
      profile_retention_notice: "legacy",
    };

    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") return baseAgy;
      if (command === "check_cli_tools_latest_version") return dummyCliTools;
      if (command === "check_antigravity_cli_latest_version") {
        if (checkResponse === "uptodate") {
          return {
            ...baseAgy,
            latest_version: "1.5.22",
            update_available: false,
            latest_checked_at: "2026-12-03T05:30:00Z",
          };
        }
        if (checkResponse === "update") {
          return {
            ...baseAgy,
            latest_version: "1.6.0",
            update_available: true,
            latest_checked_at: "2026-12-03T05:31:00Z",
          };
        }
        return {
          ...baseAgy,
          latest_version: null,
          update_available: false,
          latest_check_error: "Timed out checking Antigravity CLI changelog.",
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    await screen.findByTestId("cli-tool-row-antigravity_cli");
    expect(screen.queryByTestId("uptodate-badge-antigravity_cli")).not.toBeInTheDocument();

    // 1. Up to date
    await user.click(screen.getByTestId("btn-check-latest"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("check_antigravity_cli_latest_version");
      expect(screen.getByTestId("uptodate-badge-antigravity_cli")).toBeInTheDocument();
    });

    // 2. Update available
    checkResponse = "update";
    await user.click(screen.getByTestId("btn-check-latest"));
    await waitFor(() => {
      expect(screen.getByTestId("update-badge-antigravity_cli")).toHaveTextContent("1.6.0");
    });

    // 3. Error
    checkResponse = "error";
    await user.click(screen.getByTestId("btn-check-latest"));
    await waitFor(() => {
      expect(screen.getByTestId("latest-check-error-antigravity_cli")).toHaveTextContent("Timed out");
      expect(screen.queryByTestId("uptodate-badge-antigravity_cli")).not.toBeInTheDocument();
    });
  });

  it("defines non-empty cliTools.defaultAntigravityHome across all 8 locale files", async () => {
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
    const agyKeys = [
      "cliTools.defaultAntigravityHome",
      "cliTools.antigravityAuthDetectionUnsupported",
      "cliTools.antigravityAuthDetectionUnsupportedHelp",
      "cliTools.btnOpenAntigravityCli",
      "cliTools.antigravityOpenCliModalDesc",
      "cliTools.antigravityStoredCredentialLabel",
      "cliTools.antigravityStoredCredentialNotChecked",
      "cliTools.antigravityStoredCredentialPresent",
      "cliTools.antigravityStoredCredentialNotFound",
      "cliTools.antigravityStoredCredentialUnknown",
      "cliTools.antigravityStoredCredentialHelp",
      "cliTools.btnCheckAntigravityStoredCredential",
      "cliTools.antigravityStoredCredentialChecking",
    ] as const;
    for (const mod of locales) {
      for (const key of agyKeys) {
        const val = mod.translations[key];
        expect(typeof val).toBe("string");
        expect(val.trim().length).toBeGreaterThan(0);
      }
      expect(mod.translations["cliTools.antigravityOpenCliModalDesc"]).not.toContain("(agy)");
    }
    const storedLoginInfoCopy = [
      { label: "Antigravity-Anmeldeinformationen (Windows)", present: "Gespeichert", absent: "Nicht gespeichert", unknown: "Prüfung nicht möglich" },
      { label: "Antigravity login information (Windows)", present: "Stored", absent: "Not stored", unknown: "Could not check" },
      { label: "Información de inicio de sesión de Antigravity (Windows)", present: "Guardada", absent: "No guardada", unknown: "No se pudo comprobar" },
      { label: "Informations de connexion Antigravity (Windows)", present: "Enregistrées", absent: "Non enregistrées", unknown: "Vérification impossible" },
      { label: "Antigravityログイン情報（Windows）", present: "保存あり", absent: "保存なし", unknown: "確認不可" },
      { label: "Antigravity 로그인 정보 (Windows)", present: "저장됨", absent: "저장되지 않음", unknown: "확인할 수 없음" },
      { label: "Antigravity 登录信息（Windows）", present: "已保存", absent: "未保存", unknown: "无法检查" },
      { label: "Antigravity 登入資訊（Windows）", present: "已儲存", absent: "未儲存", unknown: "無法檢查" },
    ] as const;
    locales.forEach((mod, index) => {
      expect(mod.translations["cliTools.antigravityStoredCredentialLabel"]).toBe(storedLoginInfoCopy[index].label);
      expect(mod.translations["cliTools.antigravityStoredCredentialPresent"]).toBe(storedLoginInfoCopy[index].present);
      expect(mod.translations["cliTools.antigravityStoredCredentialNotFound"]).toBe(storedLoginInfoCopy[index].absent);
      expect(mod.translations["cliTools.antigravityStoredCredentialUnknown"]).toBe(storedLoginInfoCopy[index].unknown);
    });
    const jaMod = locales[4];
    expect(jaMod.translations["cliTools.antigravityAuthDetectionUnsupported"]).toBe(
      "自動判定には未対応"
    );
    expect(jaMod.translations["cliTools.antigravityAuthDetectionUnsupportedHelp"]).toBe(
      "CLIを開くと、ログイン済みの場合はそのまま利用できます。未認証の場合はログイン操作が必要になることがあります。"
    );
    expect(jaMod.translations["cliTools.btnOpenAntigravityCli"]).toBe("CLIを開く");
    expect(jaMod.translations["cliTools.antigravityStoredCredentialLabel"]).toBe(
      "Antigravityログイン情報（Windows）"
    );
    expect(jaMod.translations["cliTools.antigravityStoredCredentialPresent"]).toBe("保存あり");
    expect(jaMod.translations["cliTools.antigravityStoredCredentialNotFound"]).toBe("保存なし");
    expect(jaMod.translations["cliTools.antigravityStoredCredentialUnknown"]).toBe("確認不可");
    expect(jaMod.translations["cliTools.antigravityOpenCliModalDesc"]).toContain("Google OAuth");
    expect(jaMod.translations["cliTools.antigravityOpenCliModalDesc"]).toContain("/login");
    expect(jaMod.translations["cliTools.antigravityOpenCliModalDesc"]).toContain("/logout");
  });

  it.each([false, undefined])(
    "renders Codex-aligned auth row (? badge, Launch Auth, Recheck) without unsupported clutter when auth_check_supported is %s",
    async (authCheckSupported) => {
      const user = userEvent.setup();
      mockInvoke.mockImplementation(async (command: string) => {
        if (command === "get_cli_tools_status") return dummyCliTools;
        if (command === "get_cli_auth_status") return [];
        if (command === "get_antigravity_cli_status") {
          return {
            is_dev_channel: true,
            installed: true,
            path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
            sha256: "abc123",
            installed_version: "1.5.22",
            readiness: "available",
            auth_status: "unknown",
            ...(authCheckSupported !== undefined
              ? { auth_check_supported: authCheckSupported }
              : {}),
            auth_checked_at: null,
            auth_generation: 1,
            status_generation: 1,
            latest_check_supported: true,
            can_launch_login: true,
            reasons: [],
            profile_retention_notice: "legacy",
          };
        }
        if (command === "launch_cli_auth") return null;
        return null;
      });

      render(
        <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
          <CliToolsCard />
        </LanguageContext.Provider>
      );

      const badge = await screen.findByTestId("auth-badge-antigravity_cli");
      expect(badge.textContent).toContain("?");
      expect(screen.queryByTestId("antigravity-cli-auth-unsupported-label")).not.toBeInTheDocument();
      expect(screen.queryByTestId("antigravity-cli-auth-unsupported-help")).not.toBeInTheDocument();
      expect(screen.queryByTestId("antigravity-stored-credential-check")).not.toBeInTheDocument();
      expect(screen.getByTestId("btn-recheck-auth-antigravity_cli")).toBeInTheDocument();

      const openBtn = screen.getByTestId("btn-open-antigravity_cli");
      expect(openBtn).toHaveTextContent("cliTools.btnLaunchAuth");
      await user.click(openBtn);
      await screen.findByTestId("cli-auth-modal");

      // Cancel -> 0 launch_cli_auth calls
      await user.click(screen.getByTestId("cli-auth-cancel"));
      expect(screen.queryByTestId("cli-auth-modal")).not.toBeInTheDocument();
      expect(mockInvoke).not.toHaveBeenCalledWith("launch_cli_auth", expect.anything());

      // Confirm -> launches antigravity_cli
      await user.click(openBtn);
      await user.click(await screen.findByTestId("cli-auth-proceed"));
      await waitFor(() => {
        expect(mockInvoke).toHaveBeenCalledWith("launch_cli_auth", {
          toolName: "antigravity_cli",
        });
      });
    }
  );

  it("hides Open CLI button and unsupported auth copy when Antigravity CLI is not installed / cannot launch", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") {
        return {
          is_dev_channel: true,
          installed: false,
          path: null,
          sha256: null,
          installed_version: null,
          readiness: "unavailable",
          auth_status: "unknown",
          auth_check_supported: false,
          auth_checked_at: null,
          auth_generation: 1,
          status_generation: 1,
          latest_check_supported: false,
          can_launch_login: false,
          reasons: ["agy.exe not found"],
          profile_retention_notice: "legacy",
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const card = await screen.findByTestId("cli-tool-row-antigravity_cli");
    expect(screen.queryByTestId("btn-open-antigravity_cli")).not.toBeInTheDocument();
    expect(screen.queryByTestId("antigravity-cli-auth-unsupported-label")).not.toBeInTheDocument();
    expect(screen.queryByTestId("antigravity-cli-auth-unsupported-help")).not.toBeInTheDocument();
    expect(card).toHaveTextContent("agy.exe not found");
  });

  it("hides Launch Auth button when installed but can_launch_login is false while keeping auth badge, recheck, and reasons", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") {
        return {
          is_dev_channel: true,
          installed: true,
          path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
          sha256: "abc123",
          installed_version: "1.5.22",
          readiness: "unavailable",
          auth_status: "unknown",
          auth_check_supported: false,
          auth_checked_at: null,
          auth_generation: 1,
          status_generation: 1,
          latest_check_supported: false,
          can_launch_login: false,
          reasons: ["agy.exe failed verification"],
          profile_retention_notice: "legacy",
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const card = await screen.findByTestId("cli-tool-row-antigravity_cli");
    expect(screen.getByTestId("auth-badge-antigravity_cli").textContent).toContain("?");
    expect(screen.queryByTestId("btn-open-antigravity_cli")).not.toBeInTheDocument();
    expect(screen.getByTestId("btn-recheck-auth-antigravity_cli")).toBeInTheDocument();
    expect(card).toHaveTextContent("agy.exe failed verification");
  });

  it("renders not_authenticated badge when auth_check_supported is true", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") {
        return {
          is_dev_channel: true,
          installed: true,
          path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
          sha256: "abc123",
          installed_version: "1.5.22",
          readiness: "available",
          auth_status: "not_authenticated",
          auth_check_supported: true,
          auth_checked_at: null,
          auth_generation: 1,
          status_generation: 1,
          latest_check_supported: true,
          can_launch_login: true,
          reasons: [],
          profile_retention_notice: "legacy",
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const badge = await screen.findByTestId("auth-badge-antigravity_cli");
    expect(badge.textContent).toContain("✗");
    expect(screen.getByTestId("btn-recheck-auth-antigravity_cli")).toBeInTheDocument();
    expect(screen.getByTestId("btn-open-antigravity_cli")).toBeInTheDocument();
  });

  it("renders CLI tool cards in order: Codex CLI -> Antigravity CLI -> DeepSeek Harness on dev channel", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") {
        return {
          is_dev_channel: true,
          installed: true,
          path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
          sha256: "abc123",
          installed_version: "1.5.22",
          readiness: "available",
          auth_status: "unknown",
          auth_check_supported: false,
          auth_checked_at: null,
          auth_generation: 1,
          status_generation: 1,
          latest_check_supported: true,
          can_launch_login: true,
          reasons: [],
          profile_retention_notice: "legacy",
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const codexEl = await screen.findByTestId("cli-tool-item-codex");
    const agyEl = await screen.findByTestId("cli-tool-row-antigravity_cli");
    const dshEl = await screen.findByTestId("cli-tool-item-dsh");

    expect(codexEl.compareDocumentPosition(agyEl) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(agyEl.compareDocumentPosition(dshEl) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it.each([
    ["authenticated", "✓ cliTools.authAuthenticated"],
    ["not_authenticated", "✗ cliTools.authNotAuthenticated"],
    ["unknown", "? cliTools.authUnknown"],
  ] as const)(
    "renders unified Codex-style auth badge (%s) with Launch Auth and Recheck buttons and no separate stored-credential block",
    async (authStatus, expectedText) => {
      const user = userEvent.setup();
      mockInvoke.mockImplementation(async (command: string) => {
        if (command === "get_cli_tools_status") return dummyCliTools;
        if (command === "get_cli_auth_status") return [];
        if (command === "get_antigravity_cli_status") {
          return {
            is_dev_channel: true,
            installed: true,
            path: "C:\\Users\\Test\\AppData\\Local\\agy\\bin\\agy.exe",
            sha256: "abc123",
            installed_version: "1.5.24",
            readiness: "available",
            auth_status: authStatus,
            auth_check_supported: true,
            auth_checked_at: "2026-12-04T12:00:00Z",
            auth_generation: 1,
            status_generation: 1,
            can_launch_login: true,
            reasons: [],
            profile_retention_notice: "legacy",
          };
        }
        return null;
      });

      render(
        <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
          <CliToolsCard />
        </LanguageContext.Provider>
      );

      const badge = await screen.findByTestId("auth-badge-antigravity_cli");
      expect(badge).toHaveTextContent(expectedText);
      expect(screen.getByTestId("btn-open-antigravity_cli")).toHaveTextContent("cliTools.btnLaunchAuth");
      expect(screen.getByTestId("btn-recheck-auth-antigravity_cli")).toHaveTextContent("cliTools.btnRecheckAuth");
      expect(screen.queryByTestId("antigravity-cli-last-checked")).not.toBeInTheDocument();
      expect(screen.queryByTestId("antigravity-stored-credential-check")).not.toBeInTheDocument();

      await user.click(screen.getByTestId("btn-recheck-auth-antigravity_cli"));
      await waitFor(() => {
        expect(mockInvoke).toHaveBeenCalledWith("get_antigravity_cli_status", { refresh: true });
      });
    }
  );

  it("renders Codex CLI -> Antigravity CLI -> DeepSeek Harness order even when is_dev_channel is false", async () => {
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_cli_tools_status") return dummyCliTools;
      if (command === "get_cli_auth_status") return [];
      if (command === "get_antigravity_cli_status") {
        return {
          is_dev_channel: false,
          installed: false,
          path: null,
          sha256: null,
          readiness: "unavailable",
          auth_status: "unknown",
          auth_check_supported: false,
          can_launch_login: false,
          reasons: ["agy.exe not found"],
          profile_retention_notice: "",
        };
      }
      return null;
    });

    render(
      <LanguageContext.Provider value={{ lang: "ja", setLang: vi.fn() }}>
        <CliToolsCard />
      </LanguageContext.Provider>
    );

    const codexEl = await screen.findByTestId("cli-tool-item-codex");
    const agyEl = await screen.findByTestId("cli-tool-row-antigravity_cli");
    const dshEl = await screen.findByTestId("cli-tool-item-dsh");

    expect(codexEl.compareDocumentPosition(agyEl) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(agyEl.compareDocumentPosition(dshEl) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});
