use super::host::{self, ApplyOutcome};

pub fn normalize_profile_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("profile name cannot be empty".into());
    }
    if trimmed.chars().count() > 80 {
        return Err("profile name is too long".into());
    }
    Ok(trimmed.to_string())
}

pub fn new_unique_openrouter_profile_id(profiles: &[serde_json::Value]) -> String {
    let existing: std::collections::HashSet<&str> = profiles
        .iter()
        .filter_map(|p| p.get("id").and_then(|v| v.as_str()))
        .collect();
    loop {
        let id = uuid::Uuid::new_v4().to_string();
        if !existing.contains(id.as_str()) {
            return id;
        }
    }
}

pub fn apply_add_openrouter_profile(
    cfg: &mut serde_json::Value,
    name: &str,
) -> Result<ApplyOutcome<serde_json::Value>, String> {
    let normalized = normalize_profile_name(name)?;
    let provider = cfg["providers"]["openrouter"]
        .as_object_mut()
        .ok_or("OpenRouter provider not found")?;
    let profiles = provider["profiles"]
        .as_array_mut()
        .ok_or("no profiles array")?;
    let mut profile = host::build_laguna_profile(&normalized);
    profile.id = new_unique_openrouter_profile_id(profiles);
    let profile_value = serde_json::to_value(&profile).map_err(|e| format!("JSON error: {}", e))?;
    profiles.push(profile_value.clone());
    Ok(ApplyOutcome {
        value: profile_value,
        config_changed: true,
        restart_gateway: false,
        restart_reason: "profile_added",
    })
}

pub fn apply_delete_openrouter_profile(
    cfg: &mut serde_json::Value,
    profile_id: &str,
) -> Result<ApplyOutcome<()>, String> {
    let active_openrouter_id = cfg
        .get("active_openrouter_profile_id")
        .and_then(|v| v.as_str())
        .map(String::from);
    let active_provider = cfg
        .get("active_provider")
        .and_then(|v| v.as_str())
        .map(String::from);

    let provider = cfg["providers"]["openrouter"]
        .as_object_mut()
        .ok_or("OpenRouter provider not found")?;
    let profiles = provider["profiles"]
        .as_array_mut()
        .ok_or("OpenRouter provider has no 'profiles' array")?;

    if profiles.len() <= 1 {
        return Err("cannot delete the last OpenRouter profile".into());
    }

    let pos = profiles
        .iter()
        .position(|p| p.get("id").and_then(|i| i.as_str()) == Some(profile_id))
        .ok_or("profile not found")?;

    let was_selected_profile = active_openrouter_id.as_deref() == Some(profile_id);
    let affected_running_route =
        active_provider.as_deref() == Some("openrouter") && was_selected_profile;

    profiles.remove(pos);

    if was_selected_profile {
        let new_first_id = profiles[0]
            .get("id")
            .and_then(|i| i.as_str())
            .unwrap_or("")
            .to_string();
        cfg.as_object_mut().expect("root is object").insert(
            "active_openrouter_profile_id".into(),
            serde_json::Value::String(new_first_id),
        );
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: affected_running_route,
        restart_reason: if affected_running_route {
            "active_profile_deleted"
        } else {
            "profile_deleted"
        },
    })
}

pub fn apply_rename_openrouter_profile(
    cfg: &mut serde_json::Value,
    profile_id: &str,
    new_name: &str,
) -> Result<ApplyOutcome<()>, String> {
    let normalized = normalize_profile_name(new_name)?;
    let provider = cfg["providers"]["openrouter"]
        .as_object_mut()
        .ok_or("OpenRouter provider not found")?;
    let profiles = provider["profiles"]
        .as_array_mut()
        .ok_or("OpenRouter provider has no 'profiles' array")?;
    let profile = profiles
        .iter_mut()
        .find(|p| p.get("id").and_then(|i| i.as_str()) == Some(profile_id))
        .ok_or("profile not found")?;

    let current = profile["display_name"].as_str().unwrap_or("");
    let config_changed = current != normalized;
    if config_changed {
        profile["display_name"] = serde_json::Value::String(normalized);
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed,
        restart_gateway: false,
        restart_reason: if config_changed {
            "profile_renamed"
        } else {
            "already_named"
        },
    })
}

pub fn apply_reorder_openrouter_profiles(
    cfg: &mut serde_json::Value,
    profile_ids: &[String],
) -> Result<ApplyOutcome<()>, String> {
    let provider = cfg["providers"]["openrouter"]
        .as_object_mut()
        .ok_or("OpenRouter provider not found")?;
    let profiles = provider["profiles"]
        .as_array_mut()
        .ok_or("OpenRouter provider has no 'profiles' array")?;

    if profile_ids.len() != profiles.len() {
        return Err("profile id count does not match".into());
    }

    let supplied: std::collections::HashSet<&str> =
        profile_ids.iter().map(|s| s.as_str()).collect();
    if supplied.len() != profile_ids.len() {
        return Err("duplicate profile id".into());
    }

    let current_ids: std::collections::HashSet<&str> = profiles
        .iter()
        .filter_map(|p| p.get("id").and_then(|i| i.as_str()))
        .collect();
    if supplied != current_ids {
        return Err("profile id set does not match".into());
    }

    let current_order: Vec<&str> = profiles
        .iter()
        .filter_map(|p| p.get("id").and_then(|i| i.as_str()))
        .collect();
    let config_changed =
        current_order != profile_ids.iter().map(|s| s.as_str()).collect::<Vec<_>>();

    if config_changed {
        profiles.sort_by_key(|p| {
            let pid = p.get("id").and_then(|i| i.as_str()).unwrap_or("");
            profile_ids.iter().position(|id| id == pid).unwrap_or(0)
        });
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed,
        restart_gateway: false,
        restart_reason: if config_changed {
            "profiles_reordered"
        } else {
            "already_ordered"
        },
    })
}

pub fn apply_set_openrouter_profile_hidden(
    cfg: &mut serde_json::Value,
    profile_id: &str,
    hidden: bool,
) -> Result<ApplyOutcome<()>, String> {
    let provider = cfg["providers"]["openrouter"]
        .as_object_mut()
        .ok_or("OpenRouter provider not found")?;
    let profiles = provider["profiles"]
        .as_array_mut()
        .ok_or("OpenRouter provider has no 'profiles' array")?;
    let profile = profiles
        .iter_mut()
        .find(|p| p.get("id").and_then(|i| i.as_str()) == Some(profile_id))
        .ok_or("profile not found")?;

    let current_hidden = profile
        .get("hidden")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let config_changed = current_hidden != hidden;
    if config_changed {
        if hidden {
            profile
                .as_object_mut()
                .unwrap()
                .insert("hidden".to_string(), serde_json::Value::Bool(true));
        } else {
            profile.as_object_mut().unwrap().remove("hidden");
        }
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed,
        restart_gateway: false,
        restart_reason: if config_changed {
            "profile_visibility_changed"
        } else {
            "already_desired_state"
        },
    })
}

pub fn apply_activate_openrouter_profile(
    cfg: &mut serde_json::Value,
    profile_id: &str,
) -> Result<ApplyOutcome<()>, String> {
    let provider = cfg["providers"]["openrouter"]
        .as_object()
        .ok_or("OpenRouter provider not found")?;
    let profiles = provider["profiles"]
        .as_array()
        .ok_or("OpenRouter provider has no 'profiles' array")?;
    if !profiles
        .iter()
        .any(|p| p.get("id").and_then(|i| i.as_str()) == Some(profile_id))
    {
        return Err("profile not found".into());
    }

    let current_provider = cfg
        .get("active_provider")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let current_profile = cfg
        .get("active_openrouter_profile_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let already_openrouter = current_provider == "openrouter";
    let same_profile = already_openrouter && current_profile == profile_id;

    let mut route_changed = false;
    if let Some(cc) = cfg.get_mut("claude_code").and_then(|v| v.as_object_mut()) {
        let prev_route = cc.get("active_route").and_then(|v| v.as_str());
        let legacy_enabled = cc
            .get("third_party_provider")
            .and_then(|tp| tp.get("enabled"))
            .and_then(|e| e.as_bool())
            .unwrap_or(false);
        if prev_route == Some("ollama") || (prev_route.is_none() && legacy_enabled) {
            route_changed = true;
        }
        cc.insert(
            "active_route".to_string(),
            serde_json::Value::String("gateway".to_string()),
        );
        if let Some(tp) = cc
            .get_mut("third_party_provider")
            .and_then(|v| v.as_object_mut())
        {
            if tp.contains_key("enabled") {
                tp.insert("enabled".to_string(), serde_json::Value::Bool(false));
            }
        }
    }

    if same_profile && !route_changed {
        return Ok(ApplyOutcome {
            value: (),
            config_changed: false,
            restart_gateway: false,
            restart_reason: "already_active",
        });
    }

    let root = cfg.as_object_mut().expect("root is object");
    root.insert(
        "active_provider".into(),
        serde_json::Value::String("openrouter".into()),
    );
    root.insert(
        "active_openrouter_profile_id".into(),
        serde_json::Value::String(profile_id.to_string()),
    );

    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: true,
        restart_reason: "active_profile_changed",
    })
}
