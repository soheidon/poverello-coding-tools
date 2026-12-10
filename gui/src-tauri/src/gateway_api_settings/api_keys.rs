use super::host::{self, ApiKeyStatus, ApplyOutcome};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub fn validate_api_key_env_name(api_key_env: &str) -> Result<(), String> {
    if api_key_env.is_empty() {
        return Err("Environment variable name cannot be empty".into());
    }
    let valid = api_key_env
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !valid {
        return Err(
            "Environment variable name must be uppercase letters, digits, or underscores (e.g. MOONSHOT_API_KEY)"
                .into(),
        );
    }
    Ok(())
}

pub fn set_env_api_key_with<FPersist, FSetEnv>(
    key: &str,
    env_var_name: &str,
    persist: FPersist,
    set_process_env: FSetEnv,
) -> Result<(), String>
where
    FPersist: FnOnce(&str, &str) -> Result<(), String>,
    FSetEnv: FnOnce(&str, &str),
{
    let trimmed = key.trim();
    persist(env_var_name, trimmed)?;
    set_process_env(env_var_name, trimmed);
    Ok(())
}

pub fn set_env_api_key_setx(key: &str, env_var_name: &str) -> Result<(), String> {
    set_env_api_key_with(
        key,
        env_var_name,
        |var_name, trimmed| {
            let mut cmd = std::process::Command::new("setx");
            cmd.args([var_name, trimmed]);
            #[cfg(windows)]
            cmd.creation_flags(0x08000000);
            let output = cmd
                .output()
                .map_err(|e| format!("Failed to run setx: {}", e))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!("setx failed: {}", stderr));
            }
            Ok(())
        },
        |var_name, trimmed| {
            std::env::set_var(var_name, trimmed);
        },
    )
}

pub fn apply_update_provider_api_key_env(
    cfg: &mut serde_json::Value,
    provider_id: &str,
    api_key_env: &str,
) -> Result<ApplyOutcome<()>, String> {
    let providers = cfg["providers"]
        .as_object_mut()
        .ok_or("config.json missing 'providers' key")?;
    let provider = providers
        .get_mut(provider_id)
        .ok_or_else(|| format!("Provider '{}' not found in config", provider_id))?;
    provider["api_key_env"] = serde_json::Value::String(api_key_env.to_string());
    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: false,
        restart_reason: "",
    })
}

pub fn check_all_api_keys_core() -> Result<std::collections::HashMap<String, ApiKeyStatus>, String> {
    check_all_api_keys_with(host::load_gateway_config, host::resolve_api_key_env_var)
}

pub(crate) fn check_all_api_keys_with<FLoad, FResolve>(
    load_cfg: FLoad,
    resolve_env: FResolve,
) -> Result<std::collections::HashMap<String, ApiKeyStatus>, String>
where
    FLoad: FnOnce() -> Result<host::GatewayConfigResponse, String>,
    FResolve: Fn(&str) -> Option<String>,
{
    let cfg = load_cfg()?;
    let mut result = std::collections::HashMap::new();
    for (provider_id, provider) in &cfg.providers {
        let set = resolve_env(&provider.api_key_env).is_some();
        result.insert(
            provider_id.clone(),
            ApiKeyStatus {
                set,
                env_var: provider.api_key_env.clone(),
            },
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn test_api_key_set_env_with_trims_and_updates_process_env_on_success() {
        let persisted = RefCell::new(None::<(String, String)>);
        let process_env = RefCell::new(None::<(String, String)>);

        let res = set_env_api_key_with(
            "  sk-test-123  \n",
            "DEEPSEEK_API_KEY",
            |var_name, val| {
                *persisted.borrow_mut() = Some((var_name.to_string(), val.to_string()));
                Ok(())
            },
            |var_name, val| {
                *process_env.borrow_mut() = Some((var_name.to_string(), val.to_string()));
            },
        );

        assert!(res.is_ok());
        assert_eq!(
            *persisted.borrow(),
            Some(("DEEPSEEK_API_KEY".to_string(), "sk-test-123".to_string()))
        );
        assert_eq!(
            *process_env.borrow(),
            Some(("DEEPSEEK_API_KEY".to_string(), "sk-test-123".to_string()))
        );
    }

    #[test]
    fn test_api_key_set_env_with_fails_closed_without_updating_process_env() {
        let process_env_called = RefCell::new(false);

        let res = set_env_api_key_with(
            "sk-test-123",
            "DEEPSEEK_API_KEY",
            |_var_name, _val| Err("setx failed: simulated".to_string()),
            |_var_name, _val| {
                *process_env_called.borrow_mut() = true;
            },
        );

        assert!(res.is_err());
        assert!(!*process_env_called.borrow());
    }

    #[test]
    fn test_api_key_env_name_validation_and_apply_update() {
        assert!(validate_api_key_env_name("MOONSHOT_API_KEY").is_ok());
        assert!(validate_api_key_env_name("").is_err());
        assert!(validate_api_key_env_name("lowercase_key").is_err());
        assert!(validate_api_key_env_name("BAD-KEY").is_err());

        let mut cfg = serde_json::json!({
            "providers": {
                "kimi": {
                    "api_key_env": "KIMI_API_KEY"
                }
            }
        });
        let outcome = apply_update_provider_api_key_env(&mut cfg, "kimi", "MOONSHOT_API_KEY")
            .expect("should update existing provider");
        assert!(outcome.config_changed);
        assert_eq!(cfg["providers"]["kimi"]["api_key_env"], "MOONSHOT_API_KEY");
        assert!(apply_update_provider_api_key_env(&mut cfg, "missing", "X").is_err());
    }

    #[test]
    fn test_api_key_check_all_with_mock_config() {
        let json_cfg = serde_json::json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://api.deepseek.com/anthropic",
                    "api_key_env": "DEEPSEEK_API_KEY",
                    "default_model": "deepseek-chat",
                    "force_anthropic_version": null,
                    "supports_count_tokens": false,
                    "supports_vision": false,
                    "supports_video": false,
                    "supports_thinking": true,
                    "model_map": {},
                    "visible_models": []
                },
                "anthropic": {
                    "display_name": "Anthropic",
                    "upstream_url": "https://api.anthropic.com",
                    "api_key_env": "ANTHROPIC_API_KEY",
                    "default_model": "claude-sonnet-5-5",
                    "force_anthropic_version": null,
                    "supports_count_tokens": true,
                    "supports_vision": true,
                    "supports_video": false,
                    "supports_thinking": true,
                    "model_map": {},
                    "visible_models": []
                }
            },
            "server": {
                "host": "127.0.0.1",
                "port": 4000,
                "enable_cors": false
            }
        });
        let parsed: host::GatewayConfigResponse =
            serde_json::from_value(json_cfg).expect("valid config");

        let statuses = check_all_api_keys_with(
            || Ok(parsed),
            |env_name| {
                if env_name == "DEEPSEEK_API_KEY" {
                    Some("sk-ds".to_string())
                } else {
                    None
                }
            },
        )
        .expect("check should succeed");

        assert!(statuses["deepseek"].set);
        assert_eq!(statuses["deepseek"].env_var, "DEEPSEEK_API_KEY");
        assert!(!statuses["anthropic"].set);
        assert_eq!(statuses["anthropic"].env_var, "ANTHROPIC_API_KEY");
    }
}
