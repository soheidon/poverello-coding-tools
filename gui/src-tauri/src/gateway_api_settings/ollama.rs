use super::host::{ApplyOutcome, ClaudeCodeThirdPartyConfig};
use serde::Deserialize;

pub fn validate_ollama_loopback_endpoint(endpoint: Option<&str>) -> Result<String, String> {
    let raw_url = endpoint
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("http://127.0.0.1:11434");

    let parsed =
        reqwest::Url::parse(raw_url).map_err(|e| format!("Invalid Ollama endpoint URL: {e}"))?;

    let host_str = parsed.host_str().unwrap_or("").to_lowercase();
    let is_loopback = host_str == "127.0.0.1"
        || host_str == "localhost"
        || host_str == "::1"
        || host_str == "[::1]";

    if !is_loopback {
        return Err(
            "Only local loopback endpoints (127.0.0.1, localhost, [::1]) are supported."
                .to_string(),
        );
    }

    Ok(format!("{}/api/tags", raw_url.trim_end_matches('/')))
}

pub async fn list_ollama_models_core(endpoint: Option<String>) -> Result<Vec<String>, String> {
    let tags_url = validate_ollama_loopback_endpoint(endpoint.as_deref())?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .map_err(|error| error.to_string())?;

    let response = client
        .get(&tags_url)
        .send()
        .await
        .map_err(|error| format!("Could not connect to Ollama at {tags_url}: {error}"))?;

    if !response.status().is_success() {
        return Err(format!("Ollama returned HTTP error: {}", response.status()));
    }

    #[derive(Deserialize)]
    struct TagItem {
        name: String,
    }
    #[derive(Deserialize)]
    struct TagsResponse {
        models: Option<Vec<TagItem>>,
    }

    let body: TagsResponse = response
        .json()
        .await
        .map_err(|error| format!("Failed to parse Ollama tags response: {error}"))?;

    let mut names: Vec<String> = body
        .models
        .unwrap_or_default()
        .into_iter()
        .map(|item| item.name)
        .collect();
    names.sort();
    Ok(names)
}

pub fn apply_update_claude_code_third_party(
    cfg: &mut serde_json::Value,
    settings: &ClaudeCodeThirdPartyConfig,
) -> Result<ApplyOutcome<()>, String> {
    if !cfg.get("claude_code").map_or(false, |v| v.is_object()) {
        cfg["claude_code"] = serde_json::json!({});
    }
    let claude_code = cfg
        .get_mut("claude_code")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| "config 'claude_code' is not an object".to_string())?;

    let mut route_changed = false;
    let has_active_route = claude_code
        .get("active_route")
        .map_or(false, |v| !v.is_null());
    if !has_active_route {
        let legacy_enabled = claude_code
            .get("third_party_provider")
            .and_then(|tp| tp.get("enabled"))
            .and_then(|e| e.as_bool())
            .unwrap_or(false);
        let promoted_route = if legacy_enabled { "ollama" } else { "gateway" };
        claude_code.insert(
            "active_route".to_string(),
            serde_json::Value::String(promoted_route.to_string()),
        );
        route_changed = true;
    }

    let mut final_settings = settings.clone();
    final_settings.enabled = None;

    if final_settings.models.is_none() {
        if let Some(existing_models) = claude_code
            .get("third_party_provider")
            .and_then(|tp| tp.get("models"))
        {
            if let Ok(models_map) = serde_json::from_value::<
                std::collections::HashMap<String, String>,
            >(existing_models.clone())
            {
                final_settings.models = Some(models_map);
            }
        }
    }

    let new_val = serde_json::to_value(&final_settings)
        .map_err(|e| format!("Failed to serialize third_party_provider: {e}"))?;

    let tp_changed = match claude_code.get("third_party_provider") {
        Some(old) => old != &new_val,
        None => true,
    };

    if tp_changed {
        claude_code.insert("third_party_provider".to_string(), new_val);
    }

    let changed = tp_changed || route_changed;

    Ok(ApplyOutcome {
        value: (),
        config_changed: changed,
        restart_gateway: changed,
        restart_reason: "Claude Code 3P settings updated",
    })
}
