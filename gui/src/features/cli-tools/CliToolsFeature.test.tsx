import { describe, it, expect, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import {
  CliToolsSettingsPanel,
  type CliToolsClient,
  type CliToolInfo,
  type NodePrerequisiteStatus,
  type AntigravityCliPreflightStatus,
} from "./index";

vi.mock("../../i18n", () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    lang: "en",
  }),
}));

function makeMockClient(
  agyStatusOverride?: AntigravityCliPreflightStatus,
  installResult?: AntigravityCliPreflightStatus,
): CliToolsClient {
  const nodeStatus: NodePrerequisiteStatus = {
    node_installed: true,
    node_version: "22.14.0",
    node_major_version: 22,
    node_path: "C:\\Program Files\\nodejs\\node.exe",
    npm_installed: true,
    npm_version: "10.9.0",
    npm_path: "C:\\Program Files\\nodejs\\npm.cmd",
    node_npm_ready: true,
    gemini_node_ready: true,
    message: null,
  };
  const cliTools: CliToolInfo[] = [
    {
      name: "codex",
      display_name: "Codex CLI",
      installed: true,
      path: "C:\\npm\\codex.cmd",
      installed_version: "0.174.0",
      latest_version: null,
      latest_checked_at: null,
      package_name: "@openai/codex",
      is_preview: false,
      update_available: false,
      check_id: null,
      prerequisite_error: null,
      status: "installed",
    },
    {
      name: "dsh",
      display_name: "DeepSeek Harness",
      installed: false,
      path: null,
      installed_version: null,
      latest_version: null,
      latest_checked_at: null,
      package_name: "deepseek-harness",
      is_preview: false,
      update_available: false,
      check_id: null,
      prerequisite_error: null,
      status: "not_installed",
    },
  ];
  const agyStatus: AntigravityCliPreflightStatus = agyStatusOverride ?? {
    is_dev_channel: false,
    installed: true,
    install_supported: false,
    path: "C:\\agy\\agy.exe",
    sha256: "abc",
    installed_version: "1.0.0",
    readiness: "ready",
    auth_status: "authenticated",
    can_launch_login: false,
    reasons: [],
    profile_retention_notice: "",
  };

  return {
    getNodePrerequisitesStatus: vi.fn().mockResolvedValue(nodeStatus),
    openNodeDownloadPage: vi.fn().mockResolvedValue(undefined),
    checkNodeWingetStatus: vi.fn(),
    runNodeWingetAction: vi.fn(),
    checkNpmLatestStatus: vi.fn(),
    runNpmLatestUpgrade: vi.fn(),
    getCliToolsStatus: vi.fn().mockResolvedValue(cliTools),
    getCliAuthStatus: vi.fn().mockResolvedValue([]),
    checkCliToolsLatestVersion: vi.fn().mockResolvedValue(cliTools),
    installCliTool: vi.fn(),
    updateCliTool: vi.fn(),
    recoverCliToolState: vi.fn(),
    launchCliAuth: vi.fn().mockResolvedValue(undefined),
    testDshApiConnection: vi.fn(),
    getAntigravityCliStatus: vi.fn().mockResolvedValue(agyStatus),
    checkAntigravityCliLatestVersion: vi.fn().mockResolvedValue(agyStatus),
    installAntigravityCli: vi.fn().mockResolvedValue(installResult ?? agyStatus),
    updateAntigravityCli: vi.fn().mockResolvedValue(agyStatus),
  };
}

describe("features/cli-tools portability props", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("injects custom CliToolsClient and filters out disabled tools including antigravity", async () => {
    const client = makeMockClient();

    render(
      <CliToolsSettingsPanel
        client={client}
        enabledTools={["codex"]}
        showNodePrerequisites={true}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("cli-tool-item-codex")).toBeInTheDocument();
    });

    expect(screen.getByTestId("node-prerequisites-card")).toBeInTheDocument();
    expect(screen.queryByTestId("cli-tool-item-dsh")).not.toBeInTheDocument();
    expect(screen.queryByTestId("cli-tool-row-antigravity_cli")).not.toBeInTheDocument();
    expect(client.getNodePrerequisitesStatus).toHaveBeenCalledTimes(1);
    expect(client.getCliToolsStatus).toHaveBeenCalledTimes(1);
    expect(client.getAntigravityCliStatus).not.toHaveBeenCalled();
  });

  it("keeps DSH outcome unknown visible and blocks retry while allowing safe recheck", async () => {
    const client = makeMockClient();
    const base = (await client.getCliToolsStatus())!;
    client.getCliToolsStatus = vi.fn().mockResolvedValue(base.map((tool) =>
      tool.name === "dsh"
        ? { ...tool, installed: false, status: "not_installed", outcome_unknown: "Installation process timed out after 600 seconds" }
        : tool,
    ));

    render(<CliToolsSettingsPanel client={client} enabledTools={["dsh"]} showNodePrerequisites={false} />);

    await waitFor(() => expect(screen.getByTestId("outcome-unknown-box-dsh")).toBeInTheDocument());
    expect(screen.getByTestId("install-status-dsh")).toHaveTextContent("statusUnknownBadge");
    expect(screen.getByTestId("btn-install-dsh")).toBeDisabled();
    expect(screen.getByTestId("btn-recover-outcome-unknown-dsh")).toBeInTheDocument();
  });

  it("shows indeterminate progress while a DSH install is pending", async () => {
    const client = makeMockClient();
    let finishInstall!: () => void;
    client.installCliTool = vi.fn().mockReturnValue(new Promise<void>((resolve) => { finishInstall = resolve; }));

    render(<CliToolsSettingsPanel client={client} enabledTools={["dsh"]} showNodePrerequisites={false} />);
    await waitFor(() => expect(screen.getByTestId("btn-install-dsh")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("btn-install-dsh"));
    fireEvent.click(screen.getByTestId("cli-confirm-proceed"));

    expect(await screen.findByTestId("dsh-operation-progress")).toHaveTextContent("dshOperationInProgress");
    expect(screen.getByTestId("btn-install-dsh")).toBeDisabled();
    finishInstall();
  });

  it("suppresses NodePrerequisitesCard and npm tool fetches when showNodePrerequisites=false and only antigravity is enabled", async () => {
    const client = makeMockClient();

    render(
      <CliToolsSettingsPanel
        client={client}
        enabledTools={["antigravity"]}
        showNodePrerequisites={false}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("cli-tool-row-antigravity_cli")).toBeInTheDocument();
    });

    expect(screen.queryByTestId("node-prerequisites-card")).not.toBeInTheDocument();
    expect(screen.queryByTestId("cli-tool-item-codex")).not.toBeInTheDocument();
    expect(client.getNodePrerequisitesStatus).not.toHaveBeenCalled();
    expect(client.getCliToolsStatus).not.toHaveBeenCalled();
    expect(client.getCliAuthStatus).not.toHaveBeenCalled();
    expect(client.getAntigravityCliStatus).toHaveBeenCalledTimes(1);
  });

  it("installs Antigravity CLI only after confirmation and refreshes installed status", async () => {
    const notInstalled: AntigravityCliPreflightStatus = {
      is_dev_channel: true,
      installed: false,
      install_supported: true,
      path: "C:\\Users\\test\\AppData\\Local\\agy\\bin\\agy.exe",
      sha256: null,
      readiness: "unavailable",
      auth_status: "unknown",
      can_launch_login: false,
      reasons: ["agy.exe not found at fixed installation path."],
      profile_retention_notice: "",
    };
    const installed: AntigravityCliPreflightStatus = {
      ...notInstalled,
      installed: true,
      install_supported: false,
      installed_version: "1.0.0",
      path_source: "path",
      reasons: [],
    };
    const client = makeMockClient(notInstalled, installed);

    render(
      <CliToolsSettingsPanel
        client={client}
        enabledTools={["antigravity"]}
        showNodePrerequisites={false}
      />,
    );

    fireEvent.click(await screen.findByTestId("btn-install-antigravity_cli"));
    expect(screen.getByTestId("cli-confirm-modal")).toBeInTheDocument();
    expect(screen.getByText("cliTools.antigravityInstallConfirm")).toBeInTheDocument();
    expect(client.installAntigravityCli).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("cli-confirm-cancel"));
    expect(client.installAntigravityCli).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("btn-install-antigravity_cli"));
    fireEvent.click(screen.getByTestId("cli-confirm-proceed"));
    await waitFor(() => expect(client.installAntigravityCli).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByTestId("btn-install-antigravity_cli")).not.toBeInTheDocument());
    expect(screen.getByText("cliTools.antigravityPathEnvironment")).toBeInTheDocument();
    expect(screen.getByTestId("install-status-antigravity_cli")).toHaveTextContent("cliToolInstalled");
  });
});
