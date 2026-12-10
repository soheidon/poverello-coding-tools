import type { OpenRouterModel, OpenRouterModelsResult } from "../../types/openrouter";
import type { OrchestratorConfig } from "../../types/orchestrator";
import type {
  ClaudeCodeProviderSection,
  ClaudeCodeRootSection,
  McpConfig,
  ServerConfig,
} from "../../types";

export type { OpenRouterModel, OpenRouterModelsResult };

export interface OpenRouterProfile {
  id: string;
  display_name: string;
  model_map: Record<string, string>;
  visible_models: string[];
  models: Record<string, ModelEntry>;
  hidden?: boolean;
  claude_code?: ClaudeCodeProviderSection;
}

export interface GatewayProfileRoute {
  provider: string;
  model?: string | null;
  /** Matches the serialized Rust GatewayProfileRoute field. */
  profile_id?: string | null;
  thinking_mode?: string | null;
  reasoning_effort?: string | null;
}

export interface GatewayProfile {
  id: string;
  display_name: string;
  routes: Record<string, GatewayProfileRoute>;
  hidden?: boolean;
  claude_code?: ClaudeCodeProviderSection;
}

export interface CommandResponse<T = unknown> {
  value: T;
  restartGateway: boolean;
  restartReason: string;
}

export interface ModelEntry {
  upstream_model: string;
  thinking_mode?: string; // "normal" | "thinking" | "thinking_only" — user choice
  // Deprecated capability fields — read for backward compat, not written on save.
  // Capabilities are resolved from MODEL_CAPABILITIES (app code) by upstream_model name.
  thinking?: string;
  supports_vision?: boolean;
  supports_video?: boolean;
  visible?: boolean;
  force_thinking?: boolean;
  supports_non_thinking?: boolean;
  reasoning_effort?: string;
  supports_image_url?: boolean;
  supports_image_base64?: boolean;
  supports_video_url?: boolean;
  supports_video_base64?: boolean;
}

export interface ProviderConfig {
  display_name: string;
  upstream_url: string;
  api_key_env: string;
  default_model: string;
  force_anthropic_version: string | null;
  supports_count_tokens: boolean;
  supports_vision: boolean;
  supports_video: boolean;
  supports_thinking: boolean;
  model_map: Record<string, string>;
  visible_models: string[];
  models?: Record<string, ModelEntry>;
  /** Legacy GLM contract/protocol block from older configs: preserved on disk, never read or written by the UI. */
  zai?: unknown;
  profiles?: OpenRouterProfile[];
  claude_code?: ClaudeCodeProviderSection;
  hidden?: boolean;
}

export interface GatewayConfig {
  config_version?: string;
  active_provider: string | null;
  active_openrouter_profile_id?: string | null;
  active_gateway_profile_id?: string | null;
  gateway_profiles?: GatewayProfile[];
  providers: Record<string, ProviderConfig>;
  server: ServerConfig;
  non_vision_image_policy?: string;
  normalize_response_model_identity?: boolean;
  claude_code?: ClaudeCodeRootSection;
  mcp?: McpConfig;
  orchestrator?: OrchestratorConfig;
}

export interface ApiKeyStatus {
  set: boolean;
  env_var: string;
}

export type AllApiKeyStatus = Record<string, ApiKeyStatus>;

export interface OllamaThirdPartySettingsPayload {
  show_on_dashboard: boolean;
  provider: "ollama";
  base_url: string;
  model: string;
  thinking_mode: "normal" | "thinking";
  supports_vision: boolean;
  context_window: number | null;
}
