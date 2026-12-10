import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import {
  ApiKeyPanel,
  type GatewayApiSettingsClient,
  type GatewayConfig,
} from "./index";

vi.mock("../../i18n", () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    lang: "en",
  }),
}));

function makeConfig(): GatewayConfig {
  return {
    active_provider: "deepseek",
    providers: {
      deepseek: {
        display_name: "DeepSeek",
        upstream_url: "https://api.deepseek.com/anthropic",
        api_key_env: "DEEPSEEK_API_KEY",
        default_model: "deepseek-chat",
        force_anthropic_version: null,
        supports_count_tokens: false,
        supports_vision: false,
        supports_video: false,
        supports_thinking: true,
        model_map: {},
        visible_models: [],
        models: {},
      },
      anthropic: {
        display_name: "Anthropic",
        upstream_url: "https://api.anthropic.com",
        api_key_env: "ANTHROPIC_API_KEY",
        default_model: "claude-sonnet-5-5",
        force_anthropic_version: null,
        supports_count_tokens: true,
        supports_vision: true,
        supports_video: false,
        supports_thinking: true,
        model_map: {},
        visible_models: [],
        models: {},
      },
      openrouter: {
        display_name: "OpenRouter",
        upstream_url: "https://openrouter.ai/api/v1",
        api_key_env: "OPENROUTER_API_KEY",
        default_model: "openrouter/auto",
        force_anthropic_version: null,
        supports_count_tokens: false,
        supports_vision: true,
        supports_video: false,
        supports_thinking: true,
        model_map: {},
        visible_models: [],
        profiles: [
          {
            id: "or-1",
            display_name: "Model 1",
            model_map: {},
            visible_models: [],
            models: {},
          },
        ],
      },
    },
    gateway_profiles: [],
    server: {
      host: "127.0.0.1",
      port: 4000,
      enable_cors: false,
    },
  };
}

function makeMockClient(): GatewayApiSettingsClient {
  return {
    checkAllApiKeys: vi.fn().mockResolvedValue({
      deepseek: { set: true, env_var: "DEEPSEEK_API_KEY" },
      anthropic: { set: false, env_var: "ANTHROPIC_API_KEY" },
      openrouter: { set: false, env_var: "OPENROUTER_API_KEY" },
    }),
    setEnvApiKey: vi.fn().mockResolvedValue(undefined),
    updateProviderApiKeyEnv: vi.fn().mockResolvedValue(undefined),
    setModelUpstream: vi.fn().mockResolvedValue({ value: undefined, restartGateway: false, restartReason: "" }),
    setProviderHidden: vi.fn().mockResolvedValue(undefined),
    listOllamaModels: vi.fn().mockResolvedValue([]),
    updateClaudeCodeThirdPartySettings: vi.fn().mockResolvedValue({ value: null, restartGateway: false, restartReason: "" }),
    getOpenRouterModels: vi.fn().mockResolvedValue({ models: [], stale: false }),
    addOpenRouterProfile: vi.fn().mockResolvedValue({ value: {}, restartGateway: false, restartReason: "" }),
    renameOpenRouterProfile: vi.fn().mockResolvedValue({ value: undefined, restartGateway: false, restartReason: "" }),
    deleteOpenRouterProfile: vi.fn().mockResolvedValue({ value: undefined, restartGateway: false, restartReason: "" }),
    reorderOpenRouterProfiles: vi.fn().mockResolvedValue({ value: undefined, restartGateway: false, restartReason: "" }),
    setOpenRouterProfileHidden: vi.fn().mockResolvedValue(undefined),
    saveGatewayProfile: vi.fn().mockResolvedValue({ value: undefined, restartGateway: false, restartReason: "" }),
    selectGatewayProfile: vi.fn().mockResolvedValue({ value: undefined, restartGateway: false, restartReason: "" }),
    duplicateGatewayProfile: vi.fn().mockResolvedValue({ value: { id: "gp-2", display_name: "Copy", routes: {} }, restartGateway: false, restartReason: "" }),
    deleteGatewayProfile: vi.fn().mockResolvedValue({ value: undefined, restartGateway: false, restartReason: "" }),
    setGatewayProfileHidden: vi.fn().mockResolvedValue(undefined),
  };
}

describe("features/gateway-api-settings portability props", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("uses injected client and filters providers and optional sections via props", async () => {
    const client = makeMockClient();
    const config = makeConfig();

    render(
      <ApiKeyPanel
        config={config}
        refreshConfig={vi.fn().mockResolvedValue(undefined)}
        gatewayRunning={false}
        restartGateway={vi.fn().mockResolvedValue(undefined)}
        client={client}
        enabledProviders={["deepseek"]}
        showOpenRouter={false}
        showOllamaSection={false}
        showGatewayProfiles={false}
      />,
    );

    await waitFor(() => {
      expect(client.checkAllApiKeys).toHaveBeenCalledTimes(1);
    });

    expect(screen.getByText("DeepSeek")).toBeInTheDocument();
    expect(screen.queryByText("Anthropic")).not.toBeInTheDocument();
    expect(screen.queryByText("OpenRouter")).not.toBeInTheDocument();
    expect(screen.queryByText("apiKeyPanel.ollamaLocal.title")).not.toBeInTheDocument();
    expect(screen.queryByText(/Gateway Profiles/i)).not.toBeInTheDocument();
  });
});
