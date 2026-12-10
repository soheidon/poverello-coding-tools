//! Host adapter for `gateway_api_settings`.
//!
//! All dependencies on the parent application crate (`crate::*`) are isolated here
//! so the rest of `gateway_api_settings` can be ported to another Tauri application
//! by replacing only this file.

pub(super) use crate::{
    zai_supported_reasoning_efforts, ApiKeyStatus, ApplyOutcome, ClaudeCodeThirdPartyConfig,
    GatewayConfigResponse, GatewayProfile, OpenRouterProfile, ZAI_MODELS_THINKING_OPTIONAL,
    ZAI_PROVIDER_ID,
};

pub(super) fn resolve_api_key_env_var(var_name: &str) -> Option<String> {
    crate::resolve_api_key_env_var(var_name)
}

pub(super) fn load_gateway_config() -> Result<GatewayConfigResponse, String> {
    crate::load_gateway_config()
}

pub(super) fn build_laguna_profile(name: &str) -> OpenRouterProfile {
    crate::build_laguna_profile(name)
}

pub(super) fn claude_routes() -> &'static [&'static str] {
    &crate::model_routing::CLAUDE_ROUTES
}

pub(super) fn is_eligible_gateway_provider(provider: &str) -> bool {
    crate::model_routing::ELIGIBLE_GATEWAY_PROVIDERS.contains(&provider)
}

pub(super) fn resolve_from_models(
    or_profile: &serde_json::Value,
    route_name: &str,
) -> Option<String> {
    crate::model_routing::resolve_from_models(or_profile, route_name)
}

pub(super) fn is_eligible_provider_model(provider: &str, model: &str) -> bool {
    crate::model_routing::is_eligible_provider_model(provider, model)
}

pub(super) fn validate_set_model_upstream_input(
    upstream_model: &str,
    thinking_mode: Option<&str>,
    reasoning_effort: Option<&str>,
) -> Result<(), String> {
    crate::validate_set_model_upstream_input(upstream_model, thinking_mode, reasoning_effort)
}

pub(super) fn apply_set_model_upstream(
    cfg: &mut serde_json::Value,
    provider_id: &str,
    profile_id: Option<&str>,
    model_key: &str,
    upstream_model: &str,
    thinking_mode: Option<&str>,
    reasoning_effort: Option<&str>,
) -> Result<ApplyOutcome<()>, String> {
    crate::apply_set_model_upstream(
        cfg,
        provider_id,
        profile_id,
        model_key,
        upstream_model,
        thinking_mode,
        reasoning_effort,
    )
}
