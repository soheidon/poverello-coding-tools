use super::host::{self, ApplyOutcome, GatewayProfile};
use super::openrouter_profiles::normalize_profile_name;

pub fn validate_gateway_profile(
    profile: &GatewayProfile,
    cfg: &serde_json::Value,
) -> Result<(), String> {
    normalize_profile_name(&profile.display_name)?;

    for route in host::claude_routes() {
        if !profile.routes.contains_key(*route) {
            return Err(format!(
                "Gateway profile is missing required canonical route '{}'",
                route
            ));
        }
    }

    for (route_name, spec) in &profile.routes {
        if !host::is_eligible_gateway_provider(&spec.provider) {
            return Err(format!(
                "Route '{}' references unreviewed provider '{}'",
                route_name, spec.provider
            ));
        }

        if spec.provider == "openrouter" {
            let pid = spec.profile_id.as_deref().ok_or_else(|| {
                format!(
                    "OpenRouter route '{}' requires explicit profile_id",
                    route_name
                )
            })?;
            let or_profiles = cfg
                .get("providers")
                .and_then(|p| p.get("openrouter"))
                .and_then(|p| p.get("profiles"))
                .and_then(|p| p.as_array());
            let found_or_profile = or_profiles.and_then(|profs| {
                profs
                    .iter()
                    .find(|p| p.get("id").and_then(|i| i.as_str()) == Some(pid))
            });
            let or_profile = found_or_profile.ok_or_else(|| {
                format!(
                    "OpenRouter profile '{}' not found for route '{}'",
                    pid, route_name
                )
            })?;
            if host::resolve_from_models(or_profile, route_name).is_none() {
                return Err(format!(
                    "OpenRouter profile '{}' does not route '{}'",
                    pid, route_name
                ));
            }
        } else {
            let model = spec.model.as_deref().ok_or_else(|| {
                format!("Route '{}' requires explicit upstream model", route_name)
            })?;
            if !host::is_eligible_provider_model(&spec.provider, model) {
                return Err(format!(
                    "Route '{}' has unreviewed provider/model: {}/{}",
                    route_name, spec.provider, model
                ));
            }
        }

        if spec.provider == host::ZAI_PROVIDER_ID {
            let model = spec.model.as_deref().expect("GLM model was checked above");
            let allowed_efforts = host::zai_supported_reasoning_efforts(model);
            if let Some(effort) = spec.reasoning_effort.as_deref() {
                if !allowed_efforts.contains(&effort) {
                    return Err(format!(
                        "GLM route '{}' has unsupported reasoning_effort '{}' for '{}' ({})",
                        route_name,
                        effort,
                        model,
                        allowed_efforts.join(", ")
                    ));
                }
            }
            match spec.thinking_mode.as_deref() {
                None | Some("thinking") => {}
                Some("normal") if host::ZAI_MODELS_THINKING_OPTIONAL.contains(&model) => {}
                Some(mode) => {
                    return Err(format!(
                        "GLM route '{}' has unsupported thinking_mode '{}' for model '{}'",
                        route_name, mode, model
                    ));
                }
            }
        } else {
            if let Some(ref tm) = spec.thinking_mode {
                if !matches!(tm.as_str(), "normal" | "thinking" | "thinking_only") {
                    return Err(format!(
                        "Unsupported thinking_mode '{}' in route '{}'",
                        tm, route_name
                    ));
                }
            }

            if let Some(ref re) = spec.reasoning_effort {
                if !matches!(re.as_str(), "low" | "medium" | "high") {
                    return Err(format!(
                        "Unsupported reasoning_effort '{}' in route '{}'",
                        re, route_name
                    ));
                }
            }
        }
    }

    Ok(())
}

pub fn apply_select_gateway_profile(
    cfg: &mut serde_json::Value,
    profile_id: &str,
) -> Result<ApplyOutcome<()>, String> {
    let profiles = cfg
        .get("gateway_profiles")
        .and_then(|p| p.as_array())
        .ok_or("No gateway profiles configured")?;
    let target = profiles
        .iter()
        .find(|p| p.get("id").and_then(|i| i.as_str()) == Some(profile_id))
        .ok_or_else(|| format!("Gateway profile '{}' not found", profile_id))?;
    let target_profile: GatewayProfile = serde_json::from_value(target.clone())
        .map_err(|e| format!("Invalid gateway profile format: {}", e))?;
    validate_gateway_profile(&target_profile, cfg)?;

    let current_provider = cfg
        .get("active_provider")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let current_profile = cfg
        .get("active_gateway_profile_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let already_active = current_provider == "gateway_profile" && current_profile == profile_id;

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

    if already_active && !route_changed {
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
        serde_json::Value::String("gateway_profile".into()),
    );
    root.insert(
        "active_gateway_profile_id".into(),
        serde_json::Value::String(profile_id.to_string()),
    );

    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: true,
        restart_reason: "active_gateway_profile_changed",
    })
}

pub fn apply_save_gateway_profile(
    cfg: &mut serde_json::Value,
    profile: &GatewayProfile,
) -> Result<ApplyOutcome<()>, String> {
    validate_gateway_profile(profile, cfg)?;

    let is_active = cfg.get("active_provider").and_then(|v| v.as_str()) == Some("gateway_profile")
        && cfg
            .get("active_gateway_profile_id")
            .and_then(|v| v.as_str())
            == Some(&profile.id);

    let root = cfg.as_object_mut().expect("root is object");
    if !root.contains_key("gateway_profiles") || !root["gateway_profiles"].is_array() {
        root.insert(
            "gateway_profiles".into(),
            serde_json::Value::Array(Vec::new()),
        );
    }
    let profiles = root
        .get_mut("gateway_profiles")
        .and_then(|p| p.as_array_mut())
        .unwrap();
    if let Some(idx) = profiles
        .iter()
        .position(|p| p.get("id").and_then(|i| i.as_str()) == Some(&profile.id))
    {
        merge_gateway_profile_preserving_unknown(&mut profiles[idx], profile)?;
    } else {
        let profile_val =
            serde_json::to_value(profile).map_err(|e| format!("JSON error: {}", e))?;
        profiles.push(profile_val);
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: is_active,
        restart_reason: if is_active {
            "active_gateway_profile_modified"
        } else {
            "gateway_profile_saved"
        },
    })
}

fn merge_gateway_profile_preserving_unknown(
    existing: &mut serde_json::Value,
    incoming: &GatewayProfile,
) -> Result<(), String> {
    let incoming_value =
        serde_json::to_value(incoming).map_err(|e| format!("JSON error: {}", e))?;
    let incoming_object = incoming_value
        .as_object()
        .ok_or("Serialized Gateway Profile was not an object")?;
    let existing_object = existing
        .as_object_mut()
        .ok_or("Existing Gateway Profile is not an object; refusing to replace it")?;

    for key in ["id", "display_name", "hidden", "claude_code"] {
        if let Some(value) = incoming_object.get(key) {
            existing_object.insert(key.to_string(), value.clone());
        } else {
            existing_object.remove(key);
        }
    }

    let incoming_routes = incoming_object
        .get("routes")
        .and_then(serde_json::Value::as_object)
        .ok_or("Serialized Gateway Profile routes were not an object")?;
    if !existing_object.contains_key("routes") {
        existing_object.insert("routes".to_string(), serde_json::json!({}));
    }
    let existing_routes = existing_object
        .get_mut("routes")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("Existing Gateway Profile routes are not an object; refusing to replace them")?;

    for (route_key, route_value) in incoming_routes {
        let incoming_route = route_value
            .as_object()
            .ok_or_else(|| format!("Serialized route '{}' was not an object", route_key))?;
        if !existing_routes.contains_key(route_key) {
            existing_routes.insert(route_key.clone(), serde_json::json!({}));
        }
        let existing_route = existing_routes
            .get_mut(route_key)
            .and_then(serde_json::Value::as_object_mut)
            .ok_or_else(|| {
                format!(
                    "Existing route '{}' is not an object; refusing to replace it",
                    route_key
                )
            })?;

        for key in [
            "provider",
            "model",
            "profile_id",
            "thinking_mode",
            "reasoning_effort",
        ] {
            if let Some(value) = incoming_route.get(key) {
                existing_route.insert(key.to_string(), value.clone());
            } else {
                existing_route.remove(key);
            }
        }
    }

    Ok(())
}

pub fn apply_delete_gateway_profile(
    cfg: &mut serde_json::Value,
    profile_id: &str,
) -> Result<ApplyOutcome<()>, String> {
    let is_active = cfg.get("active_provider").and_then(|v| v.as_str()) == Some("gateway_profile")
        && cfg
            .get("active_gateway_profile_id")
            .and_then(|v| v.as_str())
            == Some(profile_id);

    let root = cfg.as_object_mut().expect("root is object");
    let profiles = root
        .get_mut("gateway_profiles")
        .and_then(|p| p.as_array_mut())
        .ok_or("No gateway profiles configured")?;
    let idx = profiles
        .iter()
        .position(|p| p.get("id").and_then(|i| i.as_str()) == Some(profile_id))
        .ok_or_else(|| format!("Gateway profile '{}' not found", profile_id))?;
    profiles.remove(idx);
    let next_id = profiles
        .first()
        .and_then(|p| p.get("id"))
        .and_then(|i| i.as_str())
        .map(String::from);

    if is_active {
        if let Some(first_id) = next_id {
            root.insert(
                "active_gateway_profile_id".into(),
                serde_json::Value::String(first_id),
            );
        } else {
            root.remove("active_gateway_profile_id");
            root.insert(
                "active_provider".into(),
                serde_json::Value::String("deepseek".into()),
            );
        }
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: is_active,
        restart_reason: if is_active {
            "active_gateway_profile_deleted"
        } else {
            "gateway_profile_deleted"
        },
    })
}

pub fn apply_duplicate_gateway_profile(
    cfg: &mut serde_json::Value,
    profile_id: &str,
    new_name: Option<&str>,
) -> Result<ApplyOutcome<GatewayProfile>, String> {
    let source_val = {
        let profiles = cfg
            .get("gateway_profiles")
            .and_then(|p| p.as_array())
            .ok_or("No gateway profiles configured")?;
        profiles
            .iter()
            .find(|p| p.get("id").and_then(|i| i.as_str()) == Some(profile_id))
            .ok_or_else(|| format!("Gateway profile '{}' not found", profile_id))?
            .clone()
    };

    let mut cloned: GatewayProfile =
        serde_json::from_value(source_val.clone()).map_err(|e| format!("JSON error: {}", e))?;
    cloned.id = uuid::Uuid::new_v4().to_string();
    cloned.display_name = match new_name {
        Some(name) if !name.trim().is_empty() => normalize_profile_name(name)?,
        _ => format!("{} (Copy)", cloned.display_name),
    };

    let root = cfg.as_object_mut().expect("root is object");
    if !root.contains_key("gateway_profiles") || !root["gateway_profiles"].is_array() {
        root.insert(
            "gateway_profiles".into(),
            serde_json::Value::Array(Vec::new()),
        );
    }
    let profiles = root
        .get_mut("gateway_profiles")
        .and_then(|p| p.as_array_mut())
        .unwrap();
    let mut cloned_value = source_val;
    let cloned_object = cloned_value
        .as_object_mut()
        .ok_or("Gateway Profile to duplicate is not an object")?;
    cloned_object.insert(
        "id".to_string(),
        serde_json::Value::String(cloned.id.clone()),
    );
    cloned_object.insert(
        "display_name".to_string(),
        serde_json::Value::String(cloned.display_name.clone()),
    );
    profiles.push(cloned_value);

    Ok(ApplyOutcome {
        value: cloned,
        config_changed: true,
        restart_gateway: false,
        restart_reason: "gateway_profile_duplicated",
    })
}

pub fn apply_set_gateway_profile_hidden(
    cfg: &mut serde_json::Value,
    profile_id: &str,
    hidden: bool,
) -> Result<ApplyOutcome<()>, String> {
    let root = cfg.as_object_mut().expect("root is object");
    let profiles = root
        .get_mut("gateway_profiles")
        .and_then(|p| p.as_array_mut())
        .ok_or("No gateway profiles configured")?;
    let profile = profiles
        .iter_mut()
        .find(|p| p.get("id").and_then(|i| i.as_str()) == Some(profile_id))
        .ok_or_else(|| format!("Gateway profile '{}' not found", profile_id))?;
    let current_hidden = profile
        .get("hidden")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let changed = current_hidden != hidden;
    if changed {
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
        config_changed: changed,
        restart_gateway: false,
        restart_reason: if changed {
            "gateway_profile_visibility_changed"
        } else {
            "already_desired_state"
        },
    })
}
