import React, { createContext, useContext } from "react";
import { invoke } from "@tauri-apps/api/core";
import type {
  AllApiKeyStatus,
  CommandResponse,
  GatewayProfile,
  OllamaThirdPartySettingsPayload,
  OpenRouterModelsResult,
} from "./types";

/**
 * IPC boundary for Gateway API settings (18 commands).
 * Swap or inject a custom implementation when porting to another host/runtime.
 */
export interface GatewayApiSettingsClient {
  checkAllApiKeys(): Promise<AllApiKeyStatus>;
  setEnvApiKey(key: string, envVarName: string): Promise<void>;
  updateProviderApiKeyEnv(providerId: string, apiKeyEnv: string): Promise<void>;

  setModelUpstream(args: {
    providerId: string;
    modelKey: string;
    upstreamModel: string;
    thinkingMode?: string;
    reasoningEffort?: string;
    profileId?: string;
  }): Promise<CommandResponse<void>>;
  setProviderHidden(providerId: string, hidden: boolean): Promise<void>;

  listOllamaModels(endpoint: string): Promise<string[]>;
  updateClaudeCodeThirdPartySettings(
    settings: OllamaThirdPartySettingsPayload,
  ): Promise<CommandResponse<null>>;

  getOpenRouterModels(forceRefresh: boolean): Promise<OpenRouterModelsResult>;
  addOpenRouterProfile(name: string): Promise<CommandResponse>;
  renameOpenRouterProfile(profileId: string, newName: string): Promise<CommandResponse<void>>;
  deleteOpenRouterProfile(profileId: string): Promise<CommandResponse<void>>;
  reorderOpenRouterProfiles(profileIds: string[]): Promise<CommandResponse<void>>;
  setOpenRouterProfileHidden(profileId: string, hidden: boolean): Promise<void>;

  saveGatewayProfile(profile: GatewayProfile): Promise<CommandResponse<void>>;
  selectGatewayProfile(profileId: string): Promise<CommandResponse<void>>;
  duplicateGatewayProfile(
    profileId: string,
    newName?: string,
  ): Promise<CommandResponse<GatewayProfile>>;
  deleteGatewayProfile(profileId: string): Promise<CommandResponse<void>>;
  setGatewayProfileHidden(profileId: string, hidden: boolean): Promise<void>;
}

export const tauriGatewayApiSettingsClient: GatewayApiSettingsClient = {
  checkAllApiKeys: () => invoke<AllApiKeyStatus>("check_all_api_keys"),
  setEnvApiKey: (key, envVarName) =>
    invoke<void>("set_env_api_key", { key, envVarName }),
  updateProviderApiKeyEnv: (providerId, apiKeyEnv) =>
    invoke<void>("update_provider_api_key_env", { providerId, apiKeyEnv }),

  setModelUpstream: (args) =>
    invoke<CommandResponse<void>>("set_model_upstream", args),
  setProviderHidden: (providerId, hidden) =>
    invoke<void>("set_provider_hidden", { providerId, hidden }),

  listOllamaModels: (endpoint) =>
    invoke<string[]>("list_ollama_models", { endpoint }),
  updateClaudeCodeThirdPartySettings: (settings) =>
    invoke<CommandResponse<null>>("update_claude_code_third_party_settings", {
      settings,
    }),

  getOpenRouterModels: (forceRefresh) =>
    invoke<OpenRouterModelsResult>("openrouter_get_models", { forceRefresh }),
  addOpenRouterProfile: (name) =>
    invoke<CommandResponse>("add_openrouter_profile", { name }),
  renameOpenRouterProfile: (profileId, newName) =>
    invoke<CommandResponse<void>>("rename_openrouter_profile", {
      profileId,
      newName,
    }),
  deleteOpenRouterProfile: (profileId) =>
    invoke<CommandResponse<void>>("delete_openrouter_profile", { profileId }),
  reorderOpenRouterProfiles: (profileIds) =>
    invoke<CommandResponse<void>>("reorder_openrouter_profiles", {
      profileIds,
    }),
  setOpenRouterProfileHidden: (profileId, hidden) =>
    invoke<void>("set_openrouter_profile_hidden", { profileId, hidden }),

  saveGatewayProfile: (profile) =>
    invoke<CommandResponse<void>>("save_gateway_profile", { profile }),
  selectGatewayProfile: (profileId) =>
    invoke<CommandResponse<void>>("select_gateway_profile", { profileId }),
  duplicateGatewayProfile: (profileId, newName) =>
    invoke<CommandResponse<GatewayProfile>>("duplicate_gateway_profile", {
      profileId,
      ...(newName !== undefined ? { newName } : {}),
    }),
  deleteGatewayProfile: (profileId) =>
    invoke<CommandResponse<void>>("delete_gateway_profile", { profileId }),
  setGatewayProfileHidden: (profileId, hidden) =>
    invoke<void>("set_gateway_profile_hidden", { profileId, hidden }),
};

const GatewayApiSettingsClientContext = createContext<GatewayApiSettingsClient>(
  tauriGatewayApiSettingsClient,
);

export function GatewayApiSettingsClientProvider({
  client,
  children,
}: {
  client?: GatewayApiSettingsClient;
  children: React.ReactNode;
}) {
  return React.createElement(
    GatewayApiSettingsClientContext.Provider,
    { value: client ?? tauriGatewayApiSettingsClient },
    children,
  );
}

export function useGatewayApiSettingsClient(): GatewayApiSettingsClient {
  return useContext(GatewayApiSettingsClientContext);
}
