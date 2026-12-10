use super::host::{self, ApplyOutcome};

pub fn validate_and_apply_set_model_upstream(
    cfg: &mut serde_json::Value,
    provider_id: &str,
    profile_id: Option<&str>,
    model_key: &str,
    upstream_model: &str,
    thinking_mode: Option<&str>,
    reasoning_effort: Option<&str>,
) -> Result<ApplyOutcome<()>, String> {
    host::validate_set_model_upstream_input(upstream_model, thinking_mode, reasoning_effort)?;
    host::apply_set_model_upstream(
        cfg,
        provider_id,
        profile_id,
        model_key,
        upstream_model,
        thinking_mode,
        reasoning_effort,
    )
}

pub fn apply_set_provider_hidden(
    cfg: &mut serde_json::Value,
    provider_id: &str,
    hidden: bool,
) -> Result<ApplyOutcome<()>, String> {
    // OpenRouter provider visibility is managed per-profile (profile.hidden), not at
    // the provider level. Reject so we never write a stray "hidden" onto OpenRouter.
    if provider_id == "openrouter" {
        return Err("OpenRouter visibility is managed per-profile".into());
    }

    let providers = cfg["providers"]
        .as_object_mut()
        .ok_or("config.json missing 'providers' key")?;
    let provider = providers
        .get_mut(provider_id)
        .ok_or_else(|| format!("Provider '{}' not found in config", provider_id))?;

    let current_hidden = provider
        .get("hidden")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let config_changed = current_hidden != hidden;
    if config_changed {
        let provider_obj = provider
            .as_object_mut()
            .ok_or_else(|| format!("Provider '{}' config is not an object", provider_id))?;
        if hidden {
            provider_obj.insert("hidden".to_string(), serde_json::Value::Bool(true));
        } else {
            provider_obj.remove("hidden");
        }
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed,
        restart_gateway: false,
        restart_reason: if config_changed {
            "provider_visibility_changed"
        } else {
            "already_desired_state"
        },
    })
}
