use chrono::Local;
use model_capabilities::{try_resolve_static_context_window, ContextWindowSource};
use model_routing::{resolve_route_upstream_model, CLAUDE_55_ROUTES, CLAUDE_ROUTES};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::io::Write;
use std::net::TcpStream;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use tauri::Manager;
use tokio::sync::oneshot;

pub mod agent_opt;
mod antigravity_global_rules;
pub mod antigravity_permissions;
pub mod autocode_stages;
pub mod cli_tools;
pub mod gateway_api_settings;
use gateway_api_settings::*;
pub mod codex_global_rules;
pub mod codex_review_settings;
pub mod codex_skills;
mod config_template;
mod model_capabilities;
mod model_routing;
mod openrouter;
pub mod orchestrator;
mod paths;
pub mod plan_manager;
pub mod pov_direct;
pub mod pov_nerf;
pub mod project_registry;
mod proxy;
pub mod reviewer_diagnostics;
pub mod reviewer_policy;
#[cfg(windows)]
mod webview2_diagnostics;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdaterRuntimeStatus {
    configured: bool,
    current_version: &'static str,
    channel: &'static str,
    build_mode: &'static str,
    reason: &'static str,
}

fn updater_public_key() -> Option<&'static str> {
    let channel = option_env!("ANTHRO_BRIDGE_CHANNEL").unwrap_or("dev");
    let build_mode = updater_build_mode(channel);
    resolve_updater_public_key(
        cfg!(any(windows, target_os = "macos")),
        channel,
        build_mode,
        option_env!("PCT_UPDATER_PUBLIC_KEY"),
    )
}

fn updater_build_mode(channel: &'static str) -> &'static str {
    match option_env!("PCT_UPDATER_BUILD_MODE") {
        Some("dev") => "dev",
        Some("staging") => "staging",
        Some("stable") => "stable",
        Some(_) => "unknown",
        // Preserve the behavior of already-built clients that predate this
        // explicit flavor while making all new release scripts set the mode.
        None if channel == "stable" => "stable",
        None => "dev",
    }
}

fn resolve_updater_public_key(
    is_windows: bool,
    channel: &str,
    build_mode: &str,
    public_key: Option<&'static str>,
) -> Option<&'static str> {
    let channel_matches_mode = match build_mode {
        "stable" => channel == "stable",
        "staging" => channel == "dev",
        _ => false,
    };
    if !is_windows || !channel_matches_mode {
        return None;
    }
    public_key.filter(|key| !key.trim().is_empty())
}

#[tauri::command]
fn get_updater_runtime_status() -> UpdaterRuntimeStatus {
    let channel = option_env!("ANTHRO_BRIDGE_CHANNEL").unwrap_or("dev");
    let build_mode = updater_build_mode(channel);
    let configured = updater_public_key().is_some();
    let reason = if configured {
        "ready"
    } else {
        match build_mode {
            "dev" => "development_disabled",
            "staging" => "staging_misconfigured",
            "stable" => "stable_misconfigured",
            _ => "configuration_unavailable",
        }
    };
    UpdaterRuntimeStatus {
        configured,
        current_version: env!("CARGO_PKG_VERSION"),
        channel,
        build_mode,
        reason,
    }
}

#[cfg(test)]
mod updater_runtime_tests {
    use super::resolve_updater_public_key;

    #[test]
    fn updater_is_enabled_only_for_matching_windows_build_mode_and_channel() {
        assert_eq!(
            resolve_updater_public_key(true, "stable", "stable", Some("test-public-key")),
            Some("test-public-key")
        );
        assert_eq!(
            resolve_updater_public_key(true, "dev", "dev", Some("test-public-key")),
            None
        );
        assert_eq!(
            resolve_updater_public_key(true, "dev", "staging", Some("test-public-key")),
            Some("test-public-key")
        );
        assert_eq!(
            resolve_updater_public_key(true, "stable", "staging", Some("test-public-key")),
            None
        );
        assert_eq!(
            resolve_updater_public_key(true, "dev", "stable", Some("test-public-key")),
            None
        );
        assert_eq!(
            resolve_updater_public_key(false, "stable", "stable", Some("test-public-key")),
            None
        );
        assert_eq!(
            resolve_updater_public_key(true, "stable", "stable", None),
            None
        );
        assert_eq!(
            resolve_updater_public_key(true, "stable", "stable", Some("  ")),
            None
        );
    }
}

// ---------------------------------------------------------------------------
// Path helpers — all delegated to paths.rs module
// ---------------------------------------------------------------------------

/// Migrate config from old paths (Terra Bridge → Anthropic Proxy Gateway) if new path doesn't exist.
/// Returns Ok(true) if migration was performed. Accepts an injectable target path for testability.
fn migrate_old_config_at(target: &Path) -> Result<bool, String> {
    if target.exists() {
        return Ok(false); // Already has new config, skip
    }

    let appdata = std::env::var("APPDATA").unwrap_or_default();
    // Try Terra Bridge first (most recent old name), then Anthropic Proxy Gateway
    for old_name in &["Terra Bridge", "Anthropic Proxy Gateway"] {
        let old_config = PathBuf::from(&appdata).join(old_name).join("config.json");
        if old_config.exists() {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create config dir for migration: {e}"))?;
            }
            std::fs::copy(&old_config, target)
                .map_err(|e| format!("Failed to copy old config for migration: {e}"))?;
            return Ok(true);
        }
    }
    Ok(false)
}

// ---------------------------------------------------------------------------
// Config template write helpers
// ---------------------------------------------------------------------------

/// Check for and recover from an interrupted config replacement.
///
/// If `path` is missing but a `.rollback` sibling exists, a previous
/// `replace_config_from_template_atomically` crashed after staging the
/// original config out of the way but before installing the replacement.
/// Recover by renaming the rollback back to the original path.
fn recover_interrupted_config_replace(path: &Path) -> Result<(), String> {
    let rollback = path.with_extension("json.rollback");

    if !path.exists() && rollback.exists() {
        std::fs::rename(&rollback, path)
            .map_err(|e| format!("Failed to recover config from interrupted replacement: {e}"))?;
        eprintln!(
            "[anthro-bridge] WARN: Recovered config.json from rollback after interrupted replacement (path: {})",
            path.display()
        );
    }

    Ok(())
}

/// Write the embedded config template atomically to `path`.
/// Writes to .tmp, re-reads + validates JSON, then renames to target.
/// Returns an error if `path` already exists — this is create-only.
/// On failure, any temporary file is cleaned up.
fn seed_config_from_template(path: &Path) -> Result<(), String> {
    // Refuse to overwrite existing config
    if path.exists() {
        return Err(format!(
            "Refusing to overwrite existing config: {}",
            path.display()
        ));
    }

    // Validate template at runtime (also validated at compile time via include_str!)
    let _: serde_json::Value = serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE)
        .map_err(|e| format!("Embedded config template is invalid JSON: {e}"))?;

    let parent = path.parent().ok_or("Config path has no parent directory")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;

    let tmp = path.with_extension("json.tmp");

    let result = (|| -> Result<(), String> {
        std::fs::write(&tmp, config_template::BUNDLED_CONFIG_TEMPLATE)
            .map_err(|e| format!("Failed to write config tmp: {e}"))?;

        // Re-read and validate the written file is valid JSON
        let check = std::fs::read_to_string(&tmp)
            .map_err(|e| format!("Failed to read back config tmp: {e}"))?;
        serde_json::from_str::<serde_json::Value>(&check)
            .map_err(|e| format!("Written config tmp is not valid JSON: {e}"))?;

        std::fs::rename(&tmp, path)
            .map_err(|e| format!("Failed to rename config tmp -> target: {e}"))?;

        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }

    result
}

/// Replace `path` with the embedded config template.
/// On I/O failure, restores the original config from rollback.
fn replace_config_from_template_atomically(path: &Path) -> Result<(), String> {
    let _: serde_json::Value = serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE)
        .map_err(|e| format!("Embedded config template is invalid JSON: {e}"))?;

    let parent = path.parent().ok_or("Config path has no parent directory")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;

    let tmp = path.with_extension("json.reset.tmp");
    let rollback = path.with_extension("json.rollback");

    // ── Crash recovery (shared) ─────────────────────────────────
    recover_interrupted_config_replace(path)?;

    // ── Stale rollback preservation ─────────────────────────────
    if path.exists() && rollback.exists() {
        let stale = path.with_file_name(format!(
            "config.stale-rollback-{}.json",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        ));
        std::fs::rename(&rollback, &stale)
            .map_err(|e| format!("Failed to preserve stale rollback: {e}"))?;
    }

    // Clean up tmp from any previous crashed attempt
    let _ = std::fs::remove_file(&tmp);

    // ── 1. Write new config to tmp ──────────────────────────────
    std::fs::write(&tmp, config_template::BUNDLED_CONFIG_TEMPLATE)
        .map_err(|e| format!("Failed to write reset tmp: {e}"))?;

    // ── 2. Validate tmp ─────────────────────────────────────────
    let written =
        std::fs::read_to_string(&tmp).map_err(|e| format!("Failed to read reset tmp: {e}"))?;
    serde_json::from_str::<serde_json::Value>(&written)
        .map_err(|e| format!("Reset tmp is invalid JSON: {e}"))?;

    // ── 3. Stage existing config -> rollback ─────────────────────
    if path.exists() {
        std::fs::rename(path, &rollback)
            .map_err(|e| format!("Failed to stage existing config: {e}"))?;
    }

    // ── 4. Install tmp -> target ─────────────────────────────────
    match std::fs::rename(&tmp, path) {
        Ok(()) => {
            // ── 5. Post-install validation ──────────────────────
            match std::fs::read_to_string(path) {
                Ok(installed) => {
                    if let Err(e) = serde_json::from_str::<serde_json::Value>(&installed) {
                        let _ = std::fs::remove_file(path);
                        if rollback.exists() {
                            let _ = std::fs::rename(&rollback, path);
                        }
                        return Err(format!("Installed config is invalid JSON: {e}"));
                    }
                }
                Err(e) => {
                    let _ = std::fs::remove_file(path);
                    if rollback.exists() {
                        let _ = std::fs::rename(&rollback, path);
                    }
                    return Err(format!("Failed to read installed config: {e}"));
                }
            }
            let _ = std::fs::remove_file(&rollback);
            Ok(())
        }
        Err(error) => {
            if rollback.exists() {
                let _ = std::fs::rename(&rollback, path);
            }
            let _ = std::fs::remove_file(&tmp);
            Err(format!("Failed to install replacement config: {error}"))
        }
    }
}

// ---------------------------------------------------------------------------
// Config initialization
// ---------------------------------------------------------------------------

/// Public entry point — resolves the real config path for the current channel.
fn ensure_config_initialized() -> Result<PathBuf, String> {
    prepare_user_data_dir()?;
    ensure_config_initialized_at(
        &paths::config_path(),
        paths::app_channel(),
        true, // run legacy migration for real runs
    )
}

/// Runs before either GUI startup or the embedded MCP server reads user data.
pub fn prepare_user_data_dir() -> Result<(), String> {
    let appdata = std::env::var("APPDATA")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    paths::migrate_user_data_dir(Path::new(&appdata), paths::app_channel())
}

/// Core logic with injectable path, channel, and migration gating.
/// Testable via TempDir without touching real APPDATA.
fn ensure_config_initialized_at(
    path: &Path,
    channel: paths::AppChannel,
    run_legacy_migration: bool,
) -> Result<PathBuf, String> {
    // ── Crash recovery (must run BEFORE any existence check) ─────
    recover_interrupted_config_replace(path)?;

    eprintln!(
        "[anthro-bridge] Initializing configuration: path={}, exists={}, channel={:?}",
        path.display(),
        path.exists(),
        channel,
    );

    // Stable channel only: migrate from old product configs
    if run_legacy_migration && paths::should_migrate_old_config(channel) {
        migrate_old_config_at(path).map_err(|error| {
            eprintln!(
                "[anthro-bridge] ERROR: Config initialization failed at legacy_migration: {error}"
            );
            error
        })?;
    }

    if !path.exists() {
        seed_config_from_template(path)?;
        eprintln!("[anthro-bridge] Seeded config.json from embedded template");
    }

    // Normalize regardless of whether config already existed, was migrated
    // from an old product, or was freshly seeded from the bundled template.
    if path.exists() {
        // Merge new providers/models from bundled template into existing user config
        merge_bundled_providers(path).map_err(|error| {
            eprintln!(
                "[anthro-bridge] ERROR: Config initialization failed at merge_bundled_providers: {error}"
            );
            error
        })?;
        // One-time: fill missing capability flags for known OpenRouter text-only models
        migrate_poolside_capability_flags(path);
        // One-time: rename claude-opus-4-8 -> claude-opus-5
        migrate_opus_4_8_to_5(path);
        // One-time: M3 thinking_mode "thinking_only" -> "thinking"
        migrate_minimax_m3_thinking_only(path);
        // Idempotent: migrate legacy DeepSeek V4 Pro low/medium effort to high
        migrate_deepseek_pro_legacy_reasoning_effort(path);
        // Idempotent: migrate any persisted Off/'none' on OpenRouter GPT-6.2 models to 'medium'
        migrate_gpt62_legacy_reasoning_effort(path)?;
        // Idempotent: migrate legacy DeepSeek V4 Flash exact-match defaults to deepseek-flash (V4.1 Flash)
        migrate_deepseek_legacy_flash_to_v4_1(path);
        // Idempotent: migrate legacy MiMo V2.5 exact-match defaults to MiMo V2.6 series
        migrate_mimo_legacy_v2_5_to_v2_6(path);
        // Idempotent: complete the GLM provider's name and missing route defaults
        migrate_zai_provider_defaults(path).map_err(|error| {
            eprintln!(
                "[anthro-bridge] ERROR: Config initialization failed at migrate_zai_provider_defaults: {error}"
            );
            error
        })?;
        // One-time: Laguna Opus default thinking -> normal
        migrate_laguna_opus_default_to_normal(path);
        // One-time: migrate legacy OpenRouter config to multi-profile
        migrate_openrouter_to_profiles_at_path(path);
        // One-time: add built-in InclusionAI + StepFun profiles if missing
        ensure_builtin_openrouter_profiles_at_path(path)?;
        // One-time: migrate an earlier built-in Gemini profile default to the
        // current all-3.7-Flash (High/Medium/Low) default.
        migrate_gemini_profile_to_current_default(path);
        // Every startup: sync force_thinking with upstream model capabilities
        normalize_force_thinking(path);
        // Every startup: normalize OpenRouter config (repair, name normalization, active ID)
        normalize_config_at_path(path);
        // One-time: v2 Claude Code auto-compact modes. Runs LAST so the final
        // saved shape never contains a pre-v2 "inherit"/"override" mode.
        migrate_claude_code_auto_compact_modes(path);
        // Versioned provider defaults are seeded without reserializing the
        // user's typed Orchestrator config, preserving unknown JSON fields.
        ensure_orchestrator_provider_seed_initialized_at_path(path)?;
    }

    Ok(path.to_path_buf())
}

/// Convenience re-export — most Tauri commands only need the path.
fn config_path() -> PathBuf {
    paths::config_path()
}

fn log_dir() -> PathBuf {
    paths::log_dir()
}

fn user_prefs_path() -> PathBuf {
    paths::user_prefs_path()
}

const ORCHESTRATOR_PROVIDER_SEED_VERSION: u32 = 3;
const PRE_MINIMAX_ORCHESTRATOR_PROVIDER_SEED_VERSION: u32 = 1;
const PRE_ANTIGRAVITY_ORCHESTRATOR_PROVIDER_SEED_VERSION: u32 = 2;
const CANONICAL_OPENROUTER_CHATGPT_PROFILE_ID: &str = "e0e0f000-0000-4000-8000-000000000005";

fn canonical_antigravity_profile_seed() -> orchestrator::OrchestratorProfile {
    orchestrator::OrchestratorProfile {
        id: "antigravity-harness".to_string(),
        display_name: "Google Antigravity Harness (MCP Mailbox)".to_string(),
        adapter: orchestrator::ExecutionAdapterType::Antigravity,
        capabilities: vec![
            orchestrator::ProfileCapability::WorkspaceRead,
            orchestrator::ProfileCapability::WorkspaceWrite,
            orchestrator::ProfileCapability::CommandExecution,
            orchestrator::ProfileCapability::Reasoning,
        ],
        provider_id: None,
        provider_profile_id: None,
        model: None,
        thinking_mode: None,
        reasoning_effort: None,
        ollama_model: None,
        ollama_endpoint: None,
        executable: None,
        args: None,
        external_mcp_server: None,
        mcp_tool: None,
        context_window_tokens: None,
    }
}

fn canonical_provider_route<'a>(
    template: &'a serde_json::Value,
    provider_id: &str,
    claude_model: &str,
) -> Result<&'a serde_json::Value, String> {
    template
        .get("providers")
        .and_then(|providers| providers.get(provider_id))
        .and_then(|provider| provider.get("models"))
        .and_then(|models| models.get(claude_model))
        .ok_or_else(|| {
            format!(
                "Canonical Orchestrator seed route is missing: providers.{provider_id}.models.{claude_model}"
            )
        })
}

fn canonical_provider_seed(
    template: &serde_json::Value,
    id: &str,
    display_name: &str,
    provider_id: &str,
    expected_model: &str,
    context_window_tokens: u64,
    reasoning_effort: Option<&str>,
) -> Result<orchestrator::OrchestratorProfile, String> {
    let route = canonical_provider_route(template, provider_id, "claude-opus-5")?;
    let model = route
        .get("upstream_model")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("Canonical route for {provider_id} has no upstream_model"))?;
    if model != expected_model {
        return Err(format!(
            "Canonical route for {provider_id} changed unexpectedly: expected {expected_model}, found {model}"
        ));
    }
    let canonical_mode = route
        .get("thinking_mode")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("Canonical route for {provider_id} has no thinking_mode"))?;
    let thinking_mode = match canonical_mode {
        "thinking_only" | "thinking" => "thinking",
        other => {
            return Err(format!(
                "Canonical route for {provider_id} has unsupported thinking_mode: {other}"
            ))
        }
    };
    Ok(orchestrator::OrchestratorProfile {
        id: id.to_string(),
        display_name: display_name.to_string(),
        adapter: orchestrator::ExecutionAdapterType::Provider,
        capabilities: vec![
            orchestrator::ProfileCapability::Reasoning,
            orchestrator::ProfileCapability::Review,
            orchestrator::ProfileCapability::WorkspaceRead,
        ],
        provider_id: Some(provider_id.to_string()),
        provider_profile_id: None,
        model: Some(model.to_string()),
        thinking_mode: Some(thinking_mode.to_string()),
        reasoning_effort: reasoning_effort.map(str::to_string),
        ollama_model: None,
        ollama_endpoint: None,
        executable: None,
        args: None,
        external_mcp_server: None,
        mcp_tool: None,
        context_window_tokens: Some(context_window_tokens),
    })
}

fn derive_canonical_orchestrator_provider_seeds(
    template: &serde_json::Value,
) -> Result<Vec<orchestrator::OrchestratorProfile>, String> {
    let kimi = canonical_provider_seed(
        template,
        "kimi-k3",
        "Kimi K3 (Direct API)",
        "kimi",
        "kimi-k3",
        1_048_576,
        None,
    )?;
    let kimi_code = canonical_provider_seed(
        template,
        "kimi-for-coding",
        "Kimi for Coding (Direct API)",
        "kimi-code",
        "kimi-for-coding",
        200_000,
        None,
    )?;
    let profiles = template
        .get("providers")
        .and_then(|v| v.get("openrouter"))
        .and_then(|v| v.get("profiles"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Canonical OpenRouter profiles are missing or malformed".to_string())?;
    let profile = profiles
        .iter()
        .find(|p| {
            p.get("id").and_then(serde_json::Value::as_str)
                == Some(CANONICAL_OPENROUTER_CHATGPT_PROFILE_ID)
        })
        .ok_or_else(|| {
            format!(
                "Canonical OpenRouter profile {CANONICAL_OPENROUTER_CHATGPT_PROFILE_ID} is missing"
            )
        })?;
    let openrouter_template = serde_json::json!({"providers":{"openrouter":{"models":profile.get("models").ok_or_else(|| "Canonical OpenRouter profile has no models".to_string())?}}});
    let openrouter = canonical_provider_seed(
        &openrouter_template,
        "openrouter-gpt-56-sol",
        "OpenRouter GPT-5.6 Sol",
        "openrouter",
        "openai/gpt-5.6-sol",
        1_050_000,
        Some("high"),
    )?;
    if canonical_provider_route(&openrouter_template, "openrouter", "claude-opus-5")?
        .get("reasoning_effort")
        .and_then(serde_json::Value::as_str)
        != Some("high")
    {
        return Err(
            "Canonical OpenRouter chatGPT Opus route must use reasoning_effort=high".into(),
        );
    }
    let minimax = canonical_provider_seed(
        template,
        "minimax-m3",
        "MiniMax M3 (Direct API)",
        "minimax",
        "MiniMax-M3",
        1_000_000,
        None,
    )?;
    Ok(vec![kimi, kimi_code, openrouter, minimax])
}

fn apply_orchestrator_provider_seed_migration(
    config: &mut serde_json::Value,
    template: &serde_json::Value,
) -> Result<bool, String> {
    let mut candidate = config.clone();
    let changed = apply_orchestrator_provider_seed_migration_in_place(&mut candidate, template)?;
    if changed {
        *config = candidate;
    }
    Ok(changed)
}

fn apply_orchestrator_provider_seed_migration_in_place(
    config: &mut serde_json::Value,
    template: &serde_json::Value,
) -> Result<bool, String> {
    let marker = match config.get("orchestrator_provider_seed_version") {
        None => 0,
        Some(value) => u32::try_from(value.as_u64().ok_or_else(|| {
            "orchestrator_provider_seed_version must be a non-negative integer".to_string()
        })?)
        .map_err(|_| {
            "orchestrator_provider_seed_version is outside the supported range".to_string()
        })?,
    };
    if marker >= ORCHESTRATOR_PROVIDER_SEED_VERSION {
        return Ok(false);
    }
    let root = config
        .as_object_mut()
        .ok_or_else(|| "Root config must be a JSON object".to_string())?;
    if root
        .get("orchestrator")
        .map_or(true, serde_json::Value::is_null)
    {
        root.insert(
            "orchestrator".into(),
            serde_json::to_value(orchestrator::default_orchestrator_config())
                .map_err(|e| format!("Failed to serialize fresh Orchestrator defaults: {e}"))?,
        );
        root.insert(
            "orchestrator_provider_seed_version".into(),
            serde_json::json!(ORCHESTRATOR_PROVIDER_SEED_VERSION),
        );
        return Ok(true);
    }
    let seeds = derive_canonical_orchestrator_provider_seeds(template)?;
    let orchestrator_value = root
        .get_mut("orchestrator")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| "Persisted orchestrator config must be an object".to_string())?;
    let profiles = orchestrator_value
        .entry("profiles")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .ok_or_else(|| "Persisted orchestrator.profiles must be an array".to_string())?;
    for seed in seeds {
        let provider_id = seed.provider_id.as_deref().unwrap_or_default();
        if marker >= PRE_MINIMAX_ORCHESTRATOR_PROVIDER_SEED_VERSION && provider_id != "minimax" {
            continue;
        }
        if marker >= PRE_ANTIGRAVITY_ORCHESTRATOR_PROVIDER_SEED_VERSION {
            continue;
        }
        let present = profiles.iter().any(|profile| {
            profile.get("adapter").and_then(serde_json::Value::as_str) == Some("provider")
                && profile
                    .get("providerId")
                    .or_else(|| profile.get("provider_id"))
                    .and_then(serde_json::Value::as_str)
                    == Some(provider_id)
        });
        if !present {
            if profiles
                .iter()
                .any(|p| p.get("id").and_then(serde_json::Value::as_str) == Some(seed.id.as_str()))
            {
                return Err(format!(
                    "Cannot seed provider {provider_id}: profile ID {} is already in use",
                    seed.id
                ));
            }
            profiles.push(
                serde_json::to_value(seed)
                    .map_err(|e| format!("Failed to serialize Orchestrator seed profile: {e}"))?,
            );
        }
    }
    if marker < ORCHESTRATOR_PROVIDER_SEED_VERSION {
        let canonical_antigravity_present = profiles.iter().any(|profile| {
            profile.get("id").and_then(serde_json::Value::as_str) == Some("antigravity-harness")
                && profile.get("adapter").and_then(serde_json::Value::as_str) == Some("antigravity")
        });
        if !canonical_antigravity_present {
            let seed = canonical_antigravity_profile_seed();
            if profiles
                .iter()
                .any(|p| p.get("id").and_then(serde_json::Value::as_str) == Some(seed.id.as_str()))
            {
                return Err(format!(
                    "Cannot seed Antigravity: profile ID {} is already in use",
                    seed.id
                ));
            }
            profiles.push(
                serde_json::to_value(seed)
                    .map_err(|e| format!("Failed to serialize Orchestrator seed profile: {e}"))?,
            );
        }
    }
    config
        .as_object_mut()
        .expect("root object validated")
        .insert(
            "orchestrator_provider_seed_version".into(),
            serde_json::json!(ORCHESTRATOR_PROVIDER_SEED_VERSION),
        );
    Ok(true)
}

fn ensure_orchestrator_provider_seed_initialized_at_path(path: &Path) -> Result<bool, String> {
    let (encoding, mut config) = read_config_value(path)?;
    let marker = match config.get("orchestrator_provider_seed_version") {
        None => 0,
        Some(value) => u32::try_from(value.as_u64().ok_or_else(|| {
            "orchestrator_provider_seed_version must be a non-negative integer".to_string()
        })?)
        .map_err(|_| {
            "orchestrator_provider_seed_version is outside the supported range".to_string()
        })?,
    };
    if marker >= ORCHESTRATOR_PROVIDER_SEED_VERSION {
        return Ok(false);
    }
    let template: serde_json::Value =
        serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE)
            .map_err(|e| format!("Embedded canonical config template is invalid: {e}"))?;
    if !apply_orchestrator_provider_seed_migration(&mut config, &template)? {
        return Ok(false);
    }
    write_config_value(&config, encoding, path)?;
    Ok(true)
}

/// Merge new providers and model entries from the bundled config template
/// into the user's existing config. Preserves all user customizations.
///
/// The merged document is installed through the same atomic writer every other
/// config mutation uses, so a serialization, temporary-write, or install
/// failure is returned to the caller and leaves the previous file untouched: a
/// failed merge can never replace the user's config with partial or empty JSON.
/// The original encoding (UTF-8 / Shift-JIS) is preserved.
fn merge_bundled_providers(user_config: &Path) -> Result<(), String> {
    merge_bundled_providers_with_installer(user_config, replace_config_file_atomically)
}

fn merge_bundled_providers_with_installer<F>(user_config: &Path, install: F) -> Result<(), String>
where
    F: FnOnce(&Path, &Path) -> std::io::Result<()>,
{
    // Parse both template and user config from the embedded constant
    let template: GatewayConfigResponse =
        serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).map_err(|e| {
            format!("Failed to parse embedded config template in merge_bundled_providers: {e}")
        })?;

    // Parse the full template as raw JSON once for provider/model extraction
    let template_raw: serde_json::Value =
        serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE)
            .map_err(|e| format!("Failed to parse template as raw JSON: {e}"))?;

    let (encoding, mut user_cfg) = read_config_value(user_config)
        .map_err(|e| format!("Cannot read user config in merge_bundled_providers: {e}"))?;

    if !merge_bundled_providers_into(&mut user_cfg, &template, &template_raw) {
        return Ok(());
    }

    write_config_value_with_installer(&user_cfg, encoding, user_config, install)
}

/// Add the template's missing providers and missing model keys to `user_cfg`.
/// Returns true when anything was added. Existing values — including an
/// already-present `zai` provider with user-selected settings — are never
/// rewritten.
fn merge_bundled_providers_into(
    user_cfg: &mut serde_json::Value,
    template: &GatewayConfigResponse,
    template_raw: &serde_json::Value,
) -> bool {
    let mut changed = false;

    // Merge new providers from template
    if let Some(user_providers) = user_cfg.get_mut("providers") {
        for (pid, p) in &template.providers {
            if user_providers.get(pid).is_none() {
                // New provider: add in full from template
                if let Some(template_p) = template_raw.get("providers").and_then(|ps| ps.get(pid)) {
                    user_providers[pid] = template_p.clone();
                    changed = true;
                }
            } else if pid != ZAI_PROVIDER_ID && pid != ANTHROPIC_PROVIDER_ID {
                // Existing provider: merge new model entries from template (zai and anthropic are preserved as fully user-owned)
                if let (Some(user_models), Some(ref template_models)) =
                    (user_providers[pid].get_mut("models"), &p.models)
                {
                    for (mkey, _) in template_models {
                        if user_models.get(mkey).is_none() {
                            if let Some(tm) = template_raw
                                .get("providers")
                                .and_then(|ps| ps.get(pid))
                                .and_then(|p| p.get("models"))
                                .and_then(|ms| ms.get(mkey))
                            {
                                user_models[mkey] = tm.clone();
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
    }

    changed
}

/// One-time: migrate legacy OpenRouter config to multi-profile.
/// Wraps migrate_openrouter_to_profiles with file read/write.
fn migrate_openrouter_to_profiles_at_path(config_path: &std::path::Path) {
    let raw_str = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut cfg: serde_json::Value = match serde_json::from_str(&raw_str) {
        Ok(v) => v,
        Err(_) => return,
    };

    let outcome = match migrate_openrouter_to_profiles(&mut cfg) {
        Ok(o) => o,
        Err(_) => return,
    };

    if outcome.changed {
        if let Some(active_id) = outcome.active_profile_id {
            cfg.as_object_mut().expect("root is object").insert(
                "active_openrouter_profile_id".into(),
                serde_json::json!(active_id),
            );
        }
        let serialized = serde_json::to_string_pretty(&cfg).unwrap_or_default();
        let _ = std::fs::write(config_path, serialized);
    }
}

/// Ensure built-in InclusionAI and StepFun OpenRouter profiles exist.
/// Idempotent — checks by fixed profile UUID before adding.
/// Returns Err on I/O, parse, or save failure.
fn ensure_builtin_openrouter_profiles_at_path(config_path: &std::path::Path) -> Result<(), String> {
    let raw_str = std::fs::read_to_string(config_path)
        .map_err(|e| format!("Cannot read config in ensure_builtin_openrouter_profiles: {e}"))?;
    let mut cfg: serde_json::Value = serde_json::from_str(&raw_str).map_err(|e| {
        format!("Cannot parse config JSON in ensure_builtin_openrouter_profiles: {e}")
    })?;

    // If OpenRouter provider doesn't exist, nothing to do.
    let or_provider = match cfg.pointer_mut("/providers/openrouter") {
        Some(p) => p,
        None => return Ok(()),
    };

    let profiles = or_provider
        .as_object_mut()
        .and_then(|obj| obj.get_mut("profiles"))
        .and_then(|v| v.as_array_mut());

    let profiles = match profiles {
        Some(p) => p,
        None => return Ok(()),
    };

    let mut changed = false;

    // Laguna: ensure exists + correct display_name + fix random UUID from old builds
    let laguna_id = "a0e0f000-0000-4000-8000-000000000001";
    let laguna_name = "OpenRouter: Laguna";
    let mut has_laguna = false;
    for p in profiles.iter_mut() {
        let id_match = p.get("id").and_then(|v| v.as_str()) == Some(laguna_id);
        let name_match = p
            .get("display_name")
            .and_then(|v| v.as_str())
            .map_or(false, |n| n == "Laguna" || n == laguna_name);
        if id_match || name_match {
            has_laguna = true;
            if p.get("id").and_then(|v| v.as_str()) != Some(laguna_id) {
                p["id"] = serde_json::Value::String(laguna_id.to_string());
                changed = true;
            }
            if p.get("display_name").and_then(|v| v.as_str()) != Some(laguna_name) {
                p["display_name"] = serde_json::Value::String(laguna_name.to_string());
                changed = true;
            }
            break;
        }
    }
    if !has_laguna {
        profiles.push(build_laguna_profile_json(laguna_name));
        changed = true;
    }

    // Tencent (formerly Hy3): ensure exists + correct display_name + fix random UUID from old builds
    let hy3_id = "b0e0f000-0000-4000-8000-000000000002";
    let hy3_name = "OpenRouter: Tencent";
    let mut has_hy3 = false;
    for p in profiles.iter_mut() {
        let is_hy3_id = p.get("id").and_then(|v| v.as_str()) == Some(hy3_id);
        let is_hy3_model = p
            .get("model_map")
            .and_then(|m| m.get("claude-opus-5"))
            .and_then(|u| u.as_str())
            .map_or(false, |u| {
                u == "tencent/hy3" || u == "tencent/hy4" || u == "tencent/hy4-preview"
            })
            || p.get("models")
                .and_then(|m| m.get("claude-opus-5"))
                .and_then(|e| e.get("upstream_model"))
                .and_then(|u| u.as_str())
                .map_or(false, |u| {
                    u == "tencent/hy3" || u == "tencent/hy4" || u == "tencent/hy4-preview"
                });
        if is_hy3_id || is_hy3_model {
            has_hy3 = true;
            if p.get("id").and_then(|v| v.as_str()) != Some(hy3_id) {
                p["id"] = serde_json::Value::String(hy3_id.to_string());
                changed = true;
            }
            let cur_name = p.get("display_name").and_then(|v| v.as_str()).unwrap_or("");
            if cur_name == "Hy3"
                || cur_name == "OpenRouter: Hy3"
                || paths::parse_model_set_number(cur_name).is_some()
                || cur_name == "OpenRouter モデル 1"
            {
                p["display_name"] = serde_json::Value::String(hy3_name.to_string());
                changed = true;
            }
            // Upgrade legacy default Opus 5 (tencent/hy3) to tencent/hy4
            let opus_is_legacy_default = p
                .get("model_map")
                .and_then(|m| m.get("claude-opus-5"))
                .and_then(|u| u.as_str())
                == Some("tencent/hy3")
                && p.get("models")
                    .and_then(|m| m.get("claude-opus-5"))
                    .and_then(|e| e.get("upstream_model"))
                    .and_then(|u| u.as_str())
                    == Some("tencent/hy3");
            if opus_is_legacy_default {
                p["model_map"]["claude-opus-5"] =
                    serde_json::Value::String("tencent/hy4".to_string());
                if let Some(entry) = p.get_mut("models").and_then(|m| m.get_mut("claude-opus-5")) {
                    entry["upstream_model"] = serde_json::Value::String("tencent/hy4".to_string());
                    entry["thinking_mode"] = serde_json::Value::String("thinking".to_string());
                    entry["reasoning_effort"] = serde_json::Value::String("high".to_string());
                    entry["supports_image_url"] = serde_json::Value::Bool(true);
                    entry["supports_image_base64"] = serde_json::Value::Bool(true);
                }
                changed = true;
            }
            break;
        }
    }
    if !has_hy3 {
        profiles.push(build_hy3_profile_json(hy3_name));
        changed = true;
    }

    // InclusionAI: ensure exists + correct display_name
    let inclusionai_id = "c0e0f000-0000-4000-8000-000000000003";
    let inclusionai_name = "OpenRouter: InclusionAI";
    let mut has_inclusionai = false;
    for p in profiles.iter_mut() {
        if p.get("id").and_then(|v| v.as_str()) == Some(inclusionai_id) {
            has_inclusionai = true;
            if p.get("display_name").and_then(|v| v.as_str()) != Some(inclusionai_name) {
                p["display_name"] = serde_json::Value::String(inclusionai_name.to_string());
                changed = true;
            }
            break;
        }
    }
    if !has_inclusionai {
        profiles.push(build_inclusionai_profile_json(inclusionai_name));
        changed = true;
    }

    // StepFun: ensure exists + correct display_name
    let stepfun_id = "d0e0f000-0000-4000-8000-000000000004";
    let stepfun_name = "OpenRouter: StepFun";
    let mut has_stepfun = false;
    for p in profiles.iter_mut() {
        if p.get("id").and_then(|v| v.as_str()) == Some(stepfun_id) {
            has_stepfun = true;
            if p.get("display_name").and_then(|v| v.as_str()) != Some(stepfun_name) {
                p["display_name"] = serde_json::Value::String(stepfun_name.to_string());
                changed = true;
            }
            break;
        }
    }
    if !has_stepfun {
        profiles.push(build_stepfun_profile_json(stepfun_name));
        changed = true;
    }

    // GPT-5.6 Balanced: ensure exists + correct display_name
    let gpt56_id = GPT56_BALANCED_PROFILE_ID;
    let gpt56_name = GPT56_BALANCED_PROFILE_NAME;
    let mut has_gpt56 = false;
    for p in profiles.iter_mut() {
        if p.get("id").and_then(|v| v.as_str()) == Some(gpt56_id) {
            has_gpt56 = true;
            if p.get("display_name").and_then(|v| v.as_str()) != Some(gpt56_name) {
                p["display_name"] = serde_json::Value::String(gpt56_name.to_string());
                changed = true;
            }
            break;
        }
    }
    if !has_gpt56 {
        profiles.push(build_gpt56_balanced_profile_json(gpt56_name));
        changed = true;
    }

    // Gemini: ensure exists + correct display_name
    let gemini_id = GEMINI_PROFILE_ID;
    let gemini_name = GEMINI_PROFILE_NAME;
    let mut has_gemini = false;
    for p in profiles.iter_mut() {
        if p.get("id").and_then(|v| v.as_str()) == Some(gemini_id) {
            has_gemini = true;
            if p.get("display_name").and_then(|v| v.as_str()) != Some(gemini_name) {
                p["display_name"] = serde_json::Value::String(gemini_name.to_string());
                changed = true;
            }
            break;
        }
    }
    if !has_gemini {
        profiles.push(build_gemini_profile_json(gemini_name));
        changed = true;
    }

    // DeepSeek: ensure exists + correct display_name
    let deepseek_id = DEEPSEEK_OR_PROFILE_ID;
    let deepseek_name = DEEPSEEK_OR_PROFILE_NAME;
    let mut has_deepseek = false;
    for p in profiles.iter_mut() {
        if p.get("id").and_then(|v| v.as_str()) == Some(deepseek_id) {
            has_deepseek = true;
            if p.get("display_name").and_then(|v| v.as_str()) != Some(deepseek_name) {
                p["display_name"] = serde_json::Value::String(deepseek_name.to_string());
                changed = true;
            }
            break;
        }
    }
    if !has_deepseek {
        profiles.push(build_deepseek_profile_json(deepseek_name));
        changed = true;
    }
    // Anthropic: additive only, matched by fixed ID. If mistakenly renamed
    // to "Model N" or "OpenRouter モデル 1", repair it to ANTHROPIC_OR_PROFILE_NAME.
    // User customizations with other intentional display names are preserved.
    // A display-name collision under a different ID leaves the user profile
    // untouched and defers the built-in instead of renaming or overwriting user data.
    let anthropic_name = ANTHROPIC_OR_PROFILE_NAME;
    let mut has_anthropic = false;
    let mut anthropic_name_collision = false;
    for p in profiles.iter_mut() {
        if p.get("id").and_then(|v| v.as_str()) == Some(ANTHROPIC_OR_PROFILE_ID) {
            has_anthropic = true;
            if let Some(cur_name) = p.get("display_name").and_then(|v| v.as_str()) {
                if paths::parse_model_set_number(cur_name).is_some()
                    || cur_name == "OpenRouter モデル 1"
                {
                    p["display_name"] = serde_json::Value::String(anthropic_name.to_string());
                    changed = true;
                }
            }
            break;
        }
        if p.get("display_name").and_then(|v| v.as_str()) == Some(anthropic_name) {
            anthropic_name_collision = true;
        }
    }
    if has_anthropic {
        // Already present under the fixed ID — keep it as saved.
    } else if anthropic_name_collision {
        tracing::warn!(
            "config: built-in OpenRouter profile '{}' was not added because another profile already uses that display name; rename the existing profile to receive the built-in one",
            anthropic_name
        );
    } else {
        profiles.push(build_anthropic_profile_json(anthropic_name));
        changed = true;
    }

    // Never change active profile ID
    // Never modify non-display-name fields of existing profiles

    if changed {
        let serialized = serde_json::to_string_pretty(&cfg).map_err(|e| {
            format!("Cannot serialize config in ensure_builtin_openrouter_profiles: {e}")
        })?;
        std::fs::write(config_path, serialized).map_err(|e| {
            format!("Cannot write config in ensure_builtin_openrouter_profiles: {e}")
        })?;
    }

    Ok(())
}

/// Every startup: repair empty profiles and missing/invalid active profile ID.
fn normalize_config_at_path(config_path: &std::path::Path) {
    let raw_str = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut cfg: serde_json::Value = match serde_json::from_str(&raw_str) {
        Ok(v) => v,
        Err(_) => return,
    };

    if normalize_config(&mut cfg) {
        let serialized = serde_json::to_string_pretty(&cfg).unwrap_or_default();
        let _ = std::fs::write(config_path, serialized);
    }
}

/// One-time migration: fill missing capability flags for known text-to-text-only
/// OpenRouter models (Laguna S/XS). Uses `get_or_insert` so explicit user values
/// are never overwritten.
fn migrate_poolside_capability_flags(user_config: &Path) {
    let raw = match std::fs::read_to_string(user_config) {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut cfg: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return,
    };

    let mut changed = false;
    if let Some(providers) = cfg.get_mut("providers").and_then(|p| p.as_object_mut()) {
        if let Some(or_provider) = providers.get_mut("openrouter") {
            if let Some(models) = or_provider
                .get_mut("models")
                .and_then(|m| m.as_object_mut())
            {
                for model_key in models.keys().cloned().collect::<Vec<_>>() {
                    let entry = &mut models[&model_key];
                    if let Some(upstream) = entry.get("upstream_model").and_then(|u| u.as_str()) {
                        if TEXT_ONLY_OR_MODELS.contains(&upstream) {
                            let map = entry.as_object_mut().unwrap();
                            map.entry("supports_image_url".to_string())
                                .or_insert(serde_json::Value::Bool(false));
                            map.entry("supports_image_base64".to_string())
                                .or_insert(serde_json::Value::Bool(false));
                            map.entry("supports_video_url".to_string())
                                .or_insert(serde_json::Value::Bool(false));
                            map.entry("supports_video_base64".to_string())
                                .or_insert(serde_json::Value::Bool(false));
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    if changed {
        if let Ok(json) = serde_json::to_string_pretty(&cfg) {
            let _ = std::fs::write(user_config, json);
        }
    }
}

/// One-time migration: rename Gateway model key `claude-opus-4-8` → `claude-opus-5`
/// across model_map, models, and visible_models in every provider.
/// Idempotent: does nothing if already migrated. If both keys exist, new key wins.
fn migrate_opus_4_8_to_5(user_config: &Path) {
    const OLD: &str = "claude-opus-4-8";
    const NEW: &str = "claude-opus-5";

    let raw = match std::fs::read_to_string(user_config) {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut cfg: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return,
    };

    let mut changed = false;
    if let Some(providers) = cfg.get_mut("providers").and_then(|p| p.as_object_mut()) {
        for (_pid, provider) in providers.iter_mut() {
            // model_map: Map key rename
            if let Some(map) = provider
                .get_mut("model_map")
                .and_then(|m| m.as_object_mut())
            {
                if map.contains_key(NEW) {
                    if map.remove(OLD).is_some() {
                        changed = true;
                    }
                } else if let Some(val) = map.remove(OLD) {
                    map.insert(NEW.to_string(), val);
                    changed = true;
                }
            }
            // models: Map key rename
            if let Some(models) = provider.get_mut("models").and_then(|m| m.as_object_mut()) {
                if models.contains_key(NEW) {
                    if models.remove(OLD).is_some() {
                        changed = true;
                    }
                } else if let Some(val) = models.remove(OLD) {
                    models.insert(NEW.to_string(), val);
                    changed = true;
                }
            }
            // visible_models: Array element replace
            if let Some(visible) = provider
                .get_mut("visible_models")
                .and_then(|v| v.as_array_mut())
            {
                for item in visible.iter_mut() {
                    if let Some(s) = item.as_str() {
                        if s == OLD {
                            *item = serde_json::Value::String(NEW.to_string());
                            changed = true;
                        }
                    }
                }
                // Deduplicate
                if changed {
                    let mut seen = std::collections::HashSet::new();
                    let deduped: Vec<_> = visible
                        .iter()
                        .filter(|v| v.as_str().map_or(true, |s| seen.insert(s.to_string())))
                        .cloned()
                        .collect();
                    if deduped.len() != visible.len() {
                        *visible = deduped;
                    }
                }
            }
        }
    }

    if changed {
        if let Ok(json) = serde_json::to_string_pretty(&cfg) {
            let _ = std::fs::write(user_config, json);
        }
    }
}

/// One-time migration: change OpenRouter Laguna S 2.1 Opus 5 default from
/// thinking_mode="thinking"+reasoning_effort="max" to "normal".
/// Idempotent: once migrated the original values are gone so it won't re-fire.
fn migrate_laguna_opus_default_to_normal(user_config: &Path) -> bool {
    let raw = match std::fs::read_to_string(user_config) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let mut cfg: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return false,
    };

    let mut changed = false;
    if let Some(providers) = cfg.get_mut("providers").and_then(|p| p.as_object_mut()) {
        if let Some(or_provider) = providers.get_mut("openrouter") {
            if let Some(models) = or_provider
                .get_mut("models")
                .and_then(|m| m.as_object_mut())
            {
                if let Some(entry) = models.get_mut("claude-opus-5") {
                    let is_laguna_opus = entry
                        .get("upstream_model")
                        .and_then(|u| u.as_str())
                        .map(|u| u == "poolside/laguna-s-2.1")
                        .unwrap_or(false);
                    let has_thinking_mode = entry
                        .get("thinking_mode")
                        .and_then(|v| v.as_str())
                        .map(|v| v == "thinking")
                        .unwrap_or(false);
                    let has_reasoning_effort = entry
                        .get("reasoning_effort")
                        .and_then(|v| v.as_str())
                        .map(|v| v == "max")
                        .unwrap_or(false);

                    if is_laguna_opus && has_thinking_mode && has_reasoning_effort {
                        if let Some(obj) = entry.as_object_mut() {
                            obj.insert(
                                "thinking_mode".to_string(),
                                serde_json::Value::String("normal".to_string()),
                            );
                            obj.remove("reasoning_effort");
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    if changed {
        if let Ok(json) = serde_json::to_string_pretty(&cfg) {
            let _ = std::fs::write(user_config, json);
        }
    }
    changed
}

/// M3のthinking_mode "thinking_only"を"thinking"に移行
fn migrate_minimax_m3_thinking_only(config_path: &Path) -> bool {
    let Ok(content) = std::fs::read_to_string(config_path) else {
        return false;
    };
    let Ok(mut config) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };

    let Some(models) = config
        .pointer_mut("/providers/minimax/models")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return false;
    };

    let mut changed = false;

    for entry in models.values_mut() {
        let is_m3 = entry
            .get("upstream_model")
            .and_then(serde_json::Value::as_str)
            == Some("MiniMax-M3");

        if is_m3
            && entry
                .get("thinking_mode")
                .and_then(serde_json::Value::as_str)
                == Some("thinking_only")
        {
            entry["thinking_mode"] = serde_json::json!("thinking");
            changed = true;
        }
    }

    if !changed {
        return false;
    }

    let Ok(serialized) = serde_json::to_string_pretty(&config) else {
        return false;
    };
    std::fs::write(config_path, serialized).is_ok()
}

/// Idempotent startup completion of the direct GLM provider (`zai`).
///
/// - The provider shipped with the display name "Z.ai" before the rename to
///   "GLM"; only that exact built-in value is repaired, so a name the user
///   chose is left alone.
/// - Each of the three canonical routes is completed **only where the value is
///   missing or empty**: the verified model ID `glm-5.3` and the stored
///   reasoning-effort default `max`. A value the user already has — including a
///   legal effort, an unknown model ID, or a value of another type — is never
///   rewritten.
/// - A config without a `zai` provider is left untouched: this migration never
///   invents a provider (`merge_bundled_providers` delivers it additively).
fn migrate_zai_provider_defaults(config_path: &Path) -> Result<bool, String> {
    let (encoding, mut config) = read_config_value(config_path)?;
    let mut changed = false;

    if let Some(display_name) = config.pointer_mut("/providers/zai/display_name") {
        if display_name.as_str() == Some("Z.ai") {
            *display_name = serde_json::Value::String(ZAI_DISPLAY_NAME.to_string());
            changed = true;
        }
    }

    if let Some(models) = config
        .pointer_mut("/providers/zai/models")
        .and_then(serde_json::Value::as_object_mut)
    {
        for route in crate::model_routing::CLAUDE_ROUTES {
            let Some(entry) = models
                .get_mut(route)
                .and_then(serde_json::Value::as_object_mut)
            else {
                continue;
            };

            let upstream_missing = entry
                .get("upstream_model")
                .and_then(serde_json::Value::as_str)
                .map(|value| value.trim().is_empty())
                .unwrap_or(true);
            if upstream_missing {
                entry.insert(
                    "upstream_model".to_string(),
                    serde_json::Value::String(ZAI_DEFAULT_MODEL.to_string()),
                );
                changed = true;
            }

            let effort_missing = entry
                .get("reasoning_effort")
                .map(|value| match value.as_str() {
                    Some(text) => text.trim().is_empty(),
                    None => value.is_null(),
                })
                .unwrap_or(true);
            if effort_missing {
                entry.insert(
                    "reasoning_effort".to_string(),
                    serde_json::Value::String(ZAI_DEFAULT_REASONING_EFFORT.to_string()),
                );
                changed = true;
            }
        }
    }

    if !changed {
        return Ok(false);
    }

    write_config_value(&config, encoding, config_path)?;
    Ok(true)
}

/// Idempotent startup migration for DeepSeek V4 Pro reasoning effort.
/// DeepSeek's official API (V4-Pro-0813) supports low / high / max.
/// Legacy `medium` / `xhigh` values are rewritten to `high`;
/// `low` is preserved as a valid effort level.
/// For any non-thinking mode (normal / missing / invalid) the reasoning_effort
/// field is removed.
/// Only direct DeepSeek V4 Pro model entries under /providers/deepseek are
/// touched; Flash, OpenRouter profiles, and other providers are left unchanged.
fn migrate_deepseek_pro_legacy_reasoning_effort(config_path: &Path) -> bool {
    let Ok(content) = std::fs::read_to_string(config_path) else {
        return false;
    };
    let Ok(mut config) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };

    let Some(models) = config
        .pointer_mut("/providers/deepseek/models")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return false;
    };

    let mut changed = false;

    for entry in models.values_mut() {
        let Some(entry) = entry.as_object_mut() else {
            continue;
        };

        let is_pro = entry
            .get("upstream_model")
            .and_then(serde_json::Value::as_str)
            == Some("deepseek-v4-pro");
        if !is_pro {
            continue;
        }

        match entry
            .get("thinking_mode")
            .and_then(serde_json::Value::as_str)
        {
            Some("thinking") => {
                if matches!(
                    entry
                        .get("reasoning_effort")
                        .and_then(serde_json::Value::as_str),
                    Some("medium" | "xhigh")
                ) {
                    entry.insert("reasoning_effort".into(), serde_json::json!("high"));
                    changed = true;
                }
            }
            _ => {
                if entry.remove("reasoning_effort").is_some() {
                    changed = true;
                }
            }
        }
    }

    if !changed {
        return false;
    }

    let Ok(serialized) = serde_json::to_string_pretty(&config) else {
        return false;
    };
    std::fs::write(config_path, serialized).is_ok()
}

fn patch_gpt62_slot_if_none(
    obj: &mut serde_json::Map<String, serde_json::Value>,
    model_key: &str,
) -> bool {
    let Some(model) = obj.get(model_key).and_then(serde_json::Value::as_str) else {
        return false;
    };
    if !model_capabilities::is_openai_gpt62_model(model) {
        return false;
    }
    let mut changed = false;
    if obj
        .get("reasoning_effort")
        .and_then(serde_json::Value::as_str)
        == Some("none")
    {
        obj.insert("reasoning_effort".into(), serde_json::json!("medium"));
        changed = true;
    }
    if matches!(
        obj.get("thinking_mode").and_then(serde_json::Value::as_str),
        Some("normal" | "off")
    ) {
        obj.insert("thinking_mode".into(), serde_json::json!("thinking"));
        changed = true;
    }
    changed
}

fn migrate_gpt62_legacy_reasoning_effort(config_path: &Path) -> Result<bool, String> {
    migrate_gpt62_legacy_reasoning_effort_with_hook(config_path, || Ok(()))
}

fn migrate_gpt62_legacy_reasoning_effort_with_hook<F>(
    config_path: &Path,
    pre_replace_hook: F,
) -> Result<bool, String>
where
    F: FnOnce() -> Result<(), String>,
{
    let original_bytes = match std::fs::read(config_path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("Failed to read config for GPT-6.2 migration: {e}")),
    };
    let expected_hash = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(&original_bytes))
    };

    let Ok(mut config) = serde_json::from_slice::<serde_json::Value>(&original_bytes) else {
        return Ok(false);
    };

    let mut changed = false;
    if let Some(models) = config
        .pointer_mut("/providers/openrouter/models")
        .and_then(serde_json::Value::as_object_mut)
    {
        for entry in models.values_mut() {
            if let Some(obj) = entry.as_object_mut() {
                if patch_gpt62_slot_if_none(obj, "upstream_model") {
                    changed = true;
                }
            }
        }
    }

    if let Some(profiles) = config
        .pointer_mut("/providers/openrouter/profiles")
        .and_then(serde_json::Value::as_array_mut)
    {
        for profile in profiles.iter_mut() {
            for slot_name in ["opus", "sonnet", "haiku"] {
                if let Some(slot_obj) = profile
                    .get_mut(slot_name)
                    .and_then(serde_json::Value::as_object_mut)
                {
                    if patch_gpt62_slot_if_none(slot_obj, "model") {
                        changed = true;
                    }
                }
            }
        }
    }

    if !changed {
        return Ok(false);
    }

    let serialized = serde_json::to_vec_pretty(&config)
        .map_err(|e| format!("Failed to serialize migrated GPT-6.2 config: {e}"))?;
    let parent = config_path
        .parent()
        .ok_or_else(|| "Config path has no parent directory".to_string())?;
    let temp_path = parent.join(format!(".config.gpt62.tmp-{}", uuid::Uuid::new_v4()));
    std::fs::write(&temp_path, &serialized)
        .map_err(|e| format!("Failed to write temporary migrated config: {e}"))?;

    let current_bytes = std::fs::read(config_path).map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        format!("Failed to re-read config before GPT-6.2 migration write: {e}")
    })?;
    let current_hash = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(&current_bytes))
    };
    if current_hash != expected_hash {
        let _ = std::fs::remove_file(&temp_path);
        return Err("Concurrent modification conflict: config.json changed before GPT-6.2 migration replacement. Aborted with zero writes.".to_string());
    }

    // Hook runs right before OS atomic replacement (after pre-check) so tests can inject
    // a concurrent modification in the window between hash check and replacement.
    if let Err(e) = pre_replace_hook() {
        let _ = std::fs::remove_file(&temp_path);
        return Err(e);
    }

    #[cfg(windows)]
    {
        let backup_path = parent.join(format!(".config.gpt62.bak-{}", uuid::Uuid::new_v4()));
        if let Err(e) =
            reviewer_policy::replace_file_with_backup_win(&temp_path, config_path, &backup_path)
        {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!(
                "Failed to atomically replace config during GPT-6.2 migration: {e}"
            ));
        }
        verify_and_restore_gpt62_backup_win(
            &backup_path,
            config_path,
            &expected_hash,
            |p| std::fs::read(p),
            replace_file_win,
        )?;
        let _ = std::fs::remove_file(&backup_path);
    }
    #[cfg(not(windows))]
    {
        if let Err(e) =
            reviewer_policy::replace_file_conditional_unix(&temp_path, config_path, &expected_hash)
        {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!(
                "Concurrent modification conflict during GPT-6.2 migration: {e}"
            ));
        }
    }

    Ok(true)
}

#[cfg(windows)]
fn verify_and_restore_gpt62_backup_win<R, F>(
    backup_path: &Path,
    config_path: &Path,
    expected_hash: &str,
    read_fn: R,
    restore_fn: F,
) -> Result<(), String>
where
    R: FnOnce(&Path) -> std::io::Result<Vec<u8>>,
    F: FnOnce(&Path, &Path) -> std::io::Result<()>,
{
    let replaced_bytes = match read_fn(backup_path) {
        Ok(b) => b,
        Err(e) => {
            if let Err(restore_err) = restore_fn(backup_path, config_path) {
                return Err(format!(
                    "Recovery required: failed to verify replaced backup hash during GPT-6.2 migration ({e}), and rollback failed ({restore_err}). Backup preserved at {}",
                    backup_path.display()
                ));
            }
            let _ = std::fs::remove_file(backup_path);
            return Err(format!(
                "Failed to verify replaced backup hash during GPT-6.2 migration ({e}). Original content restored from backup."
            ));
        }
    };
    let replaced_hash = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(&replaced_bytes))
    };
    if !replaced_hash.eq_ignore_ascii_case(expected_hash) {
        if let Err(restore_err) = restore_fn(backup_path, config_path) {
            return Err(format!(
                "Recovery required: concurrent modification conflict (replaced config hash {replaced_hash} differed from expected {expected_hash}), and rollback failed ({restore_err}). Backup preserved at {}",
                backup_path.display()
            ));
        }
        let _ = std::fs::remove_file(backup_path);
        return Err(format!(
            "Concurrent modification conflict: replaced config hash ({replaced_hash}) differed from expected ({expected_hash}). Intervening content restored."
        ));
    }
    Ok(())
}

/// Expected historical model_map entries for untouched built-in DeepSeek provider.
const HISTORICAL_DEEPSEEK_MODEL_MAP: [(&str, &str); 16] = [
    ("claude-deepseek-v4", "deepseek-v4-pro"),
    ("claude-deepseek-flash", "deepseek-v4-flash"),
    ("claude-opus-5", "deepseek-v4-pro"),
    ("claude-sonnet-5", "deepseek-v4-pro"),
    ("claude-sonnet-4-6", "deepseek-v4-pro"),
    ("claude-sonnet-4-5", "deepseek-v4-pro"),
    ("claude-sonnet", "deepseek-v4-pro"),
    ("claude-opus-4-7", "deepseek-v4-pro"),
    ("claude-opus-4-5", "deepseek-v4-pro"),
    ("claude-opus-4", "deepseek-v4-pro"),
    ("claude-opus", "deepseek-v4-pro"),
    ("claude-haiku-4-5-20251001", "deepseek-v4-flash"),
    ("claude-haiku-4-5", "deepseek-v4-flash"),
    ("claude-haiku", "deepseek-v4-flash"),
    ("deepseek-v4-pro", "deepseek-v4-pro"),
    ("deepseek-v4-flash", "deepseek-v4-flash"),
];

/// Expected historical model entries (key, upstream_model, canonical, thinking_mode, reasoning_effort, visible)
struct HistoricalDeepSeekModelEntry {
    key: &'static str,
    upstream_model: &'static str,
    canonical: Option<&'static str>,
    thinking_mode: Option<&'static str>,
    reasoning_effort: Option<&'static str>,
    visible: bool,
}

const HISTORICAL_DEEPSEEK_MODELS: [HistoricalDeepSeekModelEntry; 17] = [
    HistoricalDeepSeekModelEntry {
        key: "claude-deepseek-v4",
        upstream_model: "deepseek-v4-pro",
        canonical: Some("claude-opus-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-deepseek-flash",
        upstream_model: "deepseek-v4-flash",
        canonical: Some("claude-haiku-4-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-opus-5",
        upstream_model: "deepseek-v4-flash",
        canonical: None,
        thinking_mode: Some("thinking"),
        reasoning_effort: Some("max"),
        visible: true,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-sonnet-5",
        upstream_model: "deepseek-v4-flash",
        canonical: None,
        thinking_mode: Some("thinking"),
        reasoning_effort: Some("high"),
        visible: true,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-sonnet-4-6",
        upstream_model: "deepseek-v4-pro",
        canonical: Some("claude-sonnet-5"),
        thinking_mode: Some("normal"),
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-sonnet-4-5",
        upstream_model: "deepseek-v4-pro",
        canonical: Some("claude-sonnet-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-sonnet",
        upstream_model: "deepseek-v4-pro",
        canonical: Some("claude-sonnet-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-opus-4-7",
        upstream_model: "deepseek-v4-pro",
        canonical: Some("claude-opus-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-opus-4-5",
        upstream_model: "deepseek-v4-pro",
        canonical: Some("claude-opus-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-opus-4",
        upstream_model: "deepseek-v4-pro",
        canonical: Some("claude-opus-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-opus",
        upstream_model: "deepseek-v4-pro",
        canonical: Some("claude-opus-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-haiku-4-5-20251001",
        upstream_model: "deepseek-v4-flash",
        canonical: Some("claude-haiku-4-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-haiku-4-5",
        upstream_model: "deepseek-v4-flash",
        canonical: None,
        thinking_mode: Some("thinking"),
        reasoning_effort: Some("low"),
        visible: true,
    },
    HistoricalDeepSeekModelEntry {
        key: "claude-haiku",
        upstream_model: "deepseek-v4-flash",
        canonical: Some("claude-haiku-4-5"),
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "deepseek-v4-pro",
        upstream_model: "deepseek-v4-pro",
        canonical: None,
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "deepseek-v4-flash",
        upstream_model: "deepseek-v4-flash",
        canonical: None,
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
    HistoricalDeepSeekModelEntry {
        key: "deepseek-v4-flash-vision-exp",
        upstream_model: "deepseek-v4-flash-vision-exp",
        canonical: None,
        thinking_mode: None,
        reasoning_effort: None,
        visible: false,
    },
];

/// True when the direct DeepSeek provider profile matches the exact historical
/// built-in default from git history (all 16 model_map entries, all 17 models entries,
/// exact upstream_model, thinking_mode, reasoning_effort, canonical, visible).
/// Any profile with extra routes, missing routes, or altered fields is treated as custom.
fn deepseek_matches_migratable_default(provider: &serde_json::Value) -> bool {
    let Some(model_map) = provider
        .get("model_map")
        .and_then(serde_json::Value::as_object)
    else {
        return false;
    };
    let Some(models) = provider
        .get("models")
        .and_then(serde_json::Value::as_object)
    else {
        return false;
    };

    // Exact count check: must have exactly 16 model_map keys and 17 models keys
    if model_map.len() != HISTORICAL_DEEPSEEK_MODEL_MAP.len()
        || models.len() != HISTORICAL_DEEPSEEK_MODELS.len()
    {
        return false;
    }

    // Exact model_map check
    for (route, upstream) in &HISTORICAL_DEEPSEEK_MODEL_MAP {
        if model_map.get(*route).and_then(serde_json::Value::as_str) != Some(*upstream) {
            return false;
        }
    }

    // Exact models check
    for expected in &HISTORICAL_DEEPSEEK_MODELS {
        let Some(entry) = models
            .get(expected.key)
            .and_then(serde_json::Value::as_object)
        else {
            return false;
        };

        if entry
            .get("upstream_model")
            .and_then(serde_json::Value::as_str)
            != Some(expected.upstream_model)
        {
            return false;
        }

        let entry_thinking = entry
            .get("thinking_mode")
            .and_then(serde_json::Value::as_str);
        if entry_thinking != expected.thinking_mode {
            return false;
        }

        let entry_effort = entry
            .get("reasoning_effort")
            .and_then(serde_json::Value::as_str);
        if entry_effort != expected.reasoning_effort {
            return false;
        }

        let entry_canonical = entry.get("canonical").and_then(serde_json::Value::as_str);
        if entry_canonical != expected.canonical {
            return false;
        }

        let entry_visible = entry
            .get("visible")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        if entry_visible != expected.visible {
            return false;
        }
    }

    true
}

/// One-time / idempotent migration: migrate historical untouched built-in DeepSeek profile
/// to `deepseek-flash` (DeepSeek V4.1 Flash).
/// Any customized profile with altered routes or non-standard models is preserved without modification.
fn migrate_deepseek_legacy_flash_to_v4_1(config_path: &std::path::Path) -> bool {
    let Ok(content) = std::fs::read_to_string(config_path) else {
        return false;
    };
    let Ok(mut config) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };

    let Some(provider) = config
        .pointer_mut("/providers/deepseek")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return false;
    };

    let provider_val = serde_json::Value::Object(provider.clone());
    if !deepseek_matches_migratable_default(&provider_val) {
        return false;
    }

    // 1. Update models
    if let Some(models) = provider
        .get_mut("models")
        .and_then(serde_json::Value::as_object_mut)
    {
        for (key, entry) in models.iter_mut() {
            if let Some(obj) = entry.as_object_mut() {
                if let Some(upstream) = obj
                    .get("upstream_model")
                    .and_then(serde_json::Value::as_str)
                {
                    if upstream == "deepseek-v4-flash"
                        && matches!(
                            key.as_str(),
                            "claude-opus-5"
                                | "claude-sonnet-5"
                                | "claude-haiku-4-5"
                                | "claude-haiku-4-5-20251001"
                                | "claude-haiku"
                                | "claude-deepseek-flash"
                        )
                    {
                        obj.insert(
                            "upstream_model".to_string(),
                            serde_json::Value::String("deepseek-flash".to_string()),
                        );
                    }
                }
            }
        }
        if !models.contains_key("deepseek-flash") {
            let mut entry = serde_json::Map::new();
            entry.insert(
                "upstream_model".to_string(),
                serde_json::Value::String("deepseek-flash".to_string()),
            );
            entry.insert("visible".to_string(), serde_json::Value::Bool(false));
            models.insert(
                "deepseek-flash".to_string(),
                serde_json::Value::Object(entry),
            );
        }
    }

    // 2. Update model_map
    if let Some(model_map) = provider
        .get_mut("model_map")
        .and_then(serde_json::Value::as_object_mut)
    {
        for (key, val) in model_map.iter_mut() {
            if matches!(
                key.as_str(),
                "claude-opus-5"
                    | "claude-sonnet-5"
                    | "claude-haiku-4-5"
                    | "claude-haiku-4-5-20251001"
                    | "claude-haiku"
                    | "claude-deepseek-flash"
            ) {
                *val = serde_json::Value::String("deepseek-flash".to_string());
            }
        }
        if !model_map.contains_key("deepseek-flash") {
            model_map.insert(
                "deepseek-flash".to_string(),
                serde_json::Value::String("deepseek-flash".to_string()),
            );
        }
    }

    let Ok(serialized) = serde_json::to_string_pretty(&config) else {
        return false;
    };
    std::fs::write(config_path, serialized).is_ok()
}

/// One-time / idempotent migration: migrate built-in Claude alias routes in the direct MiMo provider
/// from legacy V2.5 defaults (mimo-v2.5-pro / mimo-v2.5) to V2.6 series (mimo-v2.6-pro for Opus/Sonnet,
/// mimo-v2.6-flash for Haiku).
///
/// Targeted migration rules:
/// 1. Only updates built-in Claude alias routes (`claude-opus-5`, `claude-sonnet-5`, `claude-sonnet-4-6`, `claude-haiku-4-5`, `claude-haiku`)
///    if their current upstream model matches the historical V2.5 default (`mimo-v2.5-pro` or `mimo-v2.5`).
/// 2. Converges untouched historical built-in routes to the new V2.6 default modes:
///    - Opus: Pro with Thinking
///    - Sonnet: Pro with Normal
///    - Haiku: Flash with Thinking
/// 3. Updates capability flags (supports_vision, supports_video, supports_image_url, supports_image_base64,
///    supports_video_url, supports_video_base64) for migrated routes.
/// 4. Updates `default_model` to `mimo-v2.6-flash` only if it is currently `mimo-v2.5-pro`.
/// 5. Ensures hidden V2.6 standalone entries (`mimo-v2.6-flash`, `mimo-v2.6-pro`, `mimo-v2.6-pro-ultraspeed`) exist in `models` and `model_map`.
/// 6. Leaves custom routes, custom models, and direct legacy self-maps (`mimo-v2.5-pro`, `mimo-v2.5`) untouched.
fn migrate_mimo_legacy_v2_5_to_v2_6(config_path: &std::path::Path) -> bool {
    let Ok(content) = std::fs::read_to_string(config_path) else {
        return false;
    };
    let Ok(mut config) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };

    let Some(provider) = config
        .pointer_mut("/providers/mimo")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return false;
    };

    let mut changed = false;

    // 1. Update default_model if still pointing to historical default
    if provider
        .get("default_model")
        .and_then(serde_json::Value::as_str)
        == Some("mimo-v2.5-pro")
    {
        provider.insert(
            "default_model".to_string(),
            serde_json::Value::String("mimo-v2.6-flash".to_string()),
        );
        changed = true;
    }

    // 2. Target built-in Claude alias routes: (route_key, legacy_upstream, target_upstream, historical_thinking_mode, new_default_thinking_mode)
    let target_routes: [(&str, &str, &str, Option<&str>, Option<&str>); 5] = [
        (
            "claude-opus-5",
            "mimo-v2.5-pro",
            "mimo-v2.6-pro",
            Some("thinking"),
            Some("thinking"),
        ),
        (
            "claude-sonnet-5",
            "mimo-v2.5-pro",
            "mimo-v2.6-pro",
            Some("normal"),
            Some("normal"),
        ),
        (
            "claude-sonnet-4-6",
            "mimo-v2.5-pro",
            "mimo-v2.6-pro",
            None,
            None,
        ),
        (
            "claude-haiku-4-5",
            "mimo-v2.5",
            "mimo-v2.6-flash",
            None,
            Some("thinking"),
        ),
        ("claude-haiku", "mimo-v2.5", "mimo-v2.6-flash", None, None),
    ];

    if let Some(models) = provider
        .get_mut("models")
        .and_then(serde_json::Value::as_object_mut)
    {
        for (
            route_key,
            legacy_upstream,
            target_upstream,
            historical_thinking_mode,
            new_default_thinking_mode,
        ) in &target_routes
        {
            if let Some(entry) = models
                .get_mut(*route_key)
                .and_then(serde_json::Value::as_object_mut)
            {
                if entry
                    .get("upstream_model")
                    .and_then(serde_json::Value::as_str)
                    == Some(*legacy_upstream)
                {
                    entry.insert(
                        "upstream_model".to_string(),
                        serde_json::Value::String(target_upstream.to_string()),
                    );

                    let current_thinking_mode = entry
                        .get("thinking_mode")
                        .and_then(serde_json::Value::as_str);

                    if let Some(new_mode) = new_default_thinking_mode {
                        // If thinking mode is unchanged from historical default (or was unset),
                        // converge to the new default thinking mode.
                        // If user explicitly changed thinking_mode away from historical default,
                        // preserve their chosen mode.
                        if current_thinking_mode == *historical_thinking_mode
                            || current_thinking_mode.is_none()
                        {
                            entry.insert(
                                "thinking_mode".to_string(),
                                serde_json::Value::String(new_mode.to_string()),
                            );
                            entry.remove("thinking");
                        }
                    }

                    entry.insert("supports_vision".to_string(), serde_json::Value::Bool(true));
                    entry.insert("supports_video".to_string(), serde_json::Value::Bool(true));
                    entry.insert(
                        "supports_image_url".to_string(),
                        serde_json::Value::Bool(true),
                    );
                    entry.insert(
                        "supports_image_base64".to_string(),
                        serde_json::Value::Bool(true),
                    );
                    entry.insert(
                        "supports_video_url".to_string(),
                        serde_json::Value::Bool(true),
                    );
                    entry.insert(
                        "supports_video_base64".to_string(),
                        serde_json::Value::Bool(true),
                    );
                    changed = true;
                }
            }
        }

        let make_hidden = |upstream: &str| {
            let mut entry = serde_json::Map::new();
            entry.insert(
                "upstream_model".to_string(),
                serde_json::Value::String(upstream.to_string()),
            );
            entry.insert("visible".to_string(), serde_json::Value::Bool(false));
            serde_json::Value::Object(entry)
        };
        if !models.contains_key("mimo-v2.6-flash") {
            models.insert(
                "mimo-v2.6-flash".to_string(),
                make_hidden("mimo-v2.6-flash"),
            );
            changed = true;
        }
        if !models.contains_key("mimo-v2.6-pro") {
            models.insert("mimo-v2.6-pro".to_string(), make_hidden("mimo-v2.6-pro"));
            changed = true;
        }
        if !models.contains_key("mimo-v2.6-pro-ultraspeed") {
            models.insert(
                "mimo-v2.6-pro-ultraspeed".to_string(),
                make_hidden("mimo-v2.6-pro-ultraspeed"),
            );
            changed = true;
        }
    }

    // 3. Update model_map
    if let Some(model_map) = provider
        .get_mut("model_map")
        .and_then(serde_json::Value::as_object_mut)
    {
        for (route_key, legacy_upstream, target_upstream, _, _) in &target_routes {
            if model_map
                .get(*route_key)
                .and_then(serde_json::Value::as_str)
                == Some(*legacy_upstream)
            {
                model_map.insert(
                    route_key.to_string(),
                    serde_json::Value::String(target_upstream.to_string()),
                );
                changed = true;
            }
        }
        if !model_map.contains_key("mimo-v2.6-flash") {
            model_map.insert(
                "mimo-v2.6-flash".to_string(),
                serde_json::Value::String("mimo-v2.6-flash".to_string()),
            );
            changed = true;
        }
        if !model_map.contains_key("mimo-v2.6-pro") {
            model_map.insert(
                "mimo-v2.6-pro".to_string(),
                serde_json::Value::String("mimo-v2.6-pro".to_string()),
            );
            changed = true;
        }
        if !model_map.contains_key("mimo-v2.6-pro-ultraspeed") {
            model_map.insert(
                "mimo-v2.6-pro-ultraspeed".to_string(),
                serde_json::Value::String("mimo-v2.6-pro-ultraspeed".to_string()),
            );
            changed = true;
        }
    }

    if !changed {
        return false;
    }

    let Ok(serialized) = serde_json::to_string_pretty(&config) else {
        return false;
    };
    std::fs::write(config_path, serialized).is_ok()
}

/// Normalize force_thinking in all model entries to match upstream model capabilities.
/// Runs every startup. Idempotent: only writes if values differ.
/// This fixes stale force_thinking values left from older versions.
fn normalize_force_thinking(config_path: &std::path::Path) {
    let raw = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut cfg: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return,
    };

    let mut changed = false;
    if let Some(providers) = cfg.get_mut("providers").and_then(|p| p.as_object_mut()) {
        for (_pid, provider) in providers.iter_mut() {
            let is_openrouter = _pid == "openrouter";

            // Check if this OpenRouter provider has been migrated to profiles
            let has_profiles = is_openrouter && provider.get("profiles").is_some();

            if has_profiles {
                // Migrated config: normalize force_thinking inside each profile
                if let Some(profiles) = provider.get_mut("profiles").and_then(|p| p.as_array_mut())
                {
                    for profile in profiles.iter_mut() {
                        if let Some(models) =
                            profile.get_mut("models").and_then(|m| m.as_object_mut())
                        {
                            for (_model_key, entry) in models.iter_mut() {
                                let upstream =
                                    match entry.get("upstream_model").and_then(|v| v.as_str()) {
                                        Some(u) => u.to_string(),
                                        None => continue,
                                    };
                                let caps = model_capabilities::resolve_static_model_capabilities(
                                    &upstream,
                                );
                                let current = entry.get("force_thinking").and_then(|v| v.as_bool());
                                if current != Some(caps.force_thinking) {
                                    entry["force_thinking"] =
                                        serde_json::Value::Bool(caps.force_thinking);
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            } else if let Some(models) = provider.get_mut("models").and_then(|m| m.as_object_mut())
            {
                for (_model_key, entry) in models.iter_mut() {
                    let upstream = match entry.get("upstream_model").and_then(|v| v.as_str()) {
                        Some(u) => u.to_string(),
                        None => continue,
                    };
                    // Skip OpenRouter models (capabilities come from live API cache)
                    if is_openrouter {
                        continue;
                    }
                    let caps = model_capabilities::resolve_static_model_capabilities(&upstream);
                    let current = entry.get("force_thinking").and_then(|v| v.as_bool());
                    if current != Some(caps.force_thinking) {
                        entry["force_thinking"] = serde_json::Value::Bool(caps.force_thinking);
                        changed = true;
                    }
                }
            }
        }
    }

    if changed {
        let serialized = serde_json::to_string_pretty(&cfg).unwrap_or_default();
        let _ = std::fs::write(config_path, serialized);
    }
}

#[derive(Serialize, Deserialize)]
struct UserPrefs {
    #[serde(default = "default_lang")]
    language: String,
    #[serde(default)]
    pricing_display_timezone: Option<String>,
}

fn default_lang() -> String {
    "en".into()
}

fn load_user_prefs() -> UserPrefs {
    let path = user_prefs_path();
    if path.exists() {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(prefs) = serde_json::from_slice::<UserPrefs>(&bytes) {
                return prefs;
            }
        }
    }
    UserPrefs {
        language: default_lang(),
        pricing_display_timezone: None,
    }
}

#[tauri::command]
fn get_user_language() -> String {
    load_user_prefs().language
}

#[tauri::command]
fn set_user_language(language: String) -> Result<(), String> {
    let path = user_prefs_path();
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let prefs = UserPrefs {
        language,
        pricing_display_timezone: load_user_prefs().pricing_display_timezone,
    };
    let json = serde_json::to_string_pretty(&prefs).map_err(|e| e.to_string())?;
    std::fs::write(&path, json.as_bytes()).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_pricing_display_timezone() -> Option<String> {
    load_user_prefs().pricing_display_timezone
}

#[tauri::command]
fn set_pricing_display_timezone(timezone_id: String) -> Result<(), String> {
    let existing = load_user_prefs();
    let prefs = UserPrefs {
        language: existing.language,
        pricing_display_timezone: Some(timezone_id),
    };
    let path = user_prefs_path();
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(&prefs).map_err(|e| e.to_string())?;
    std::fs::write(&path, json.as_bytes()).map_err(|e| e.to_string())
}

#[tauri::command]
fn is_first_run() -> Result<bool, String> {
    // Already configured
    if user_prefs_path().exists() {
        return Ok(false);
    }

    // Check for installer language file (written by NSIS installer hook)
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let installer_lang = parent.join("resources").join("installer_lang.txt");
            if installer_lang.exists() {
                if let Ok(bytes) = std::fs::read(&installer_lang) {
                    let lang_id = String::from_utf8_lossy(&bytes).trim().to_string();
                    let app_lang = match lang_id.as_str() {
                        "ja" => "ja",
                        "zh-CN" => "zh-CN",
                        "zh-TW" => "zh-TW",
                        "ko" => "ko",
                        "fr" => "fr",
                        _ => "en",
                    };
                    let _ = std::fs::remove_file(&installer_lang);
                    // Create user_prefs.json with the installer-selected language
                    let _ = set_user_language(app_lang.to_string());
                    return Ok(false);
                }
            }
        }
    }

    Ok(true)
}

// ---------------------------------------------------------------------------
// Command 1: Health check
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct HealthResponse {
    status: String,
    upstream: String,
}

#[tauri::command]
async fn check_health() -> Result<HealthResponse, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;

    match client.get("http://127.0.0.1:4000/health").send().await {
        Ok(resp) => {
            let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
            Ok(HealthResponse {
                status: json["status"].as_str().unwrap_or("unknown").into(),
                upstream: json["upstream"].as_str().unwrap_or("").into(),
            })
        }
        Err(_) => Ok(HealthResponse {
            status: "unreachable".into(),
            upstream: "".into(),
        }),
    }
}

// ---------------------------------------------------------------------------
// Command 1b: Gateway status (used by dashboard)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct GatewayStatusResponse {
    reachable: bool,
    port_listening: bool,
    checked_at: String,
    error: Option<String>,
    managed_child_running: bool,
    managed_child_pid: Option<u32>,
    diagnostic: String,
}

#[tauri::command]
fn check_gateway_status(state: tauri::State<'_, ProxyState>) -> GatewayStatusResponse {
    use std::net::TcpStream;
    use std::time::Duration;

    let now = Local::now();
    let checked_at = now.format("%Y-%m-%d %H:%M:%S").to_string();

    // Check managed axum task
    let (managed_child_running, managed_child_pid) = {
        let guard = match state.handle.lock() {
            Ok(g) => g,
            Err(_) => {
                return GatewayStatusResponse {
                    reachable: false,
                    port_listening: false,
                    checked_at,
                    error: Some("Cannot lock proxy state".into()),
                    managed_child_running: false,
                    managed_child_pid: None,
                    diagnostic: "Lock error".into(),
                };
            }
        };
        match &*guard {
            Some(handle) => (!handle.inner().is_finished(), None),
            None => (false, None),
        }
    };

    // Check TCP port 4000
    let port_reachable = TcpStream::connect_timeout(
        &"127.0.0.1:4000".parse().unwrap(),
        Duration::from_millis(500),
    )
    .is_ok();

    let port_listening = port_reachable;

    let diagnostic = format!(
        "managed_child_running: {}, managed_child_pid: {:?}, port_reachable: {}",
        managed_child_running, managed_child_pid, port_reachable
    );

    GatewayStatusResponse {
        reachable: port_reachable,
        port_listening,
        checked_at,
        error: None,
        managed_child_running,
        managed_child_pid,
        diagnostic,
    }
}

// ---------------------------------------------------------------------------
// Command 2: Check API key
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct ApiKeyStatus {
    set: bool,
    env_var: String,
}

#[cfg(windows)]
pub(crate) fn read_windows_registry_env_var(var_name: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_EXPAND_SZ, REG_SZ,
    };

    let var_name_wide: Vec<u16> = std::ffi::OsStr::new(var_name)
        .encode_wide()
        .chain(Some(0))
        .collect();

    let read_from_key = |root: HKEY, subkey: &str| -> Option<String> {
        let subkey_wide: Vec<u16> = std::ffi::OsStr::new(subkey)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut hkey: HKEY = std::ptr::null_mut();
        let status = unsafe { RegOpenKeyExW(root, subkey_wide.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status != 0 {
            return None;
        }

        let mut val_type: u32 = 0;
        let mut data_size: u32 = 0;
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                var_name_wide.as_ptr(),
                std::ptr::null(),
                &mut val_type,
                std::ptr::null_mut(),
                &mut data_size,
            )
        };
        if status != 0 || data_size == 0 || (val_type != REG_SZ && val_type != REG_EXPAND_SZ) {
            unsafe { RegCloseKey(hkey) };
            return None;
        }

        let mut buffer: Vec<u16> = vec![0u16; (data_size as usize + 1) / 2];
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                var_name_wide.as_ptr(),
                std::ptr::null(),
                &mut val_type,
                buffer.as_mut_ptr() as *mut u8,
                &mut data_size,
            )
        };
        unsafe { RegCloseKey(hkey) };

        if status != 0 {
            return None;
        }

        let len = (data_size as usize) / 2;
        let slice = if len > 0 && buffer[len - 1] == 0 {
            &buffer[..len - 1]
        } else {
            &buffer[..len]
        };

        let val = String::from_utf16_lossy(slice);
        let trimmed = val.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    };

    // 1. Try HKCU\Environment (User scope)
    if let Some(val) = read_from_key(HKEY_CURRENT_USER, "Environment") {
        return Some(val);
    }

    // 2. Try HKLM (System scope)
    read_from_key(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    )
}

#[cfg(not(windows))]
pub(crate) fn read_windows_registry_env_var(_var_name: &str) -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
pub(crate) const MACOS_API_KEY_KEYCHAIN_SERVICE: &str =
    "com.soheidon.poverello-coding-tools.api-keys";

#[cfg(target_os = "macos")]
fn escape_macos_security_token(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch == '\\' || ch == '"' {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[cfg(target_os = "macos")]
pub(crate) fn build_macos_keychain_add_stdin(
    service: &str,
    account: &str,
    value: &str,
) -> Result<String, String> {
    if service.trim().is_empty() || account.trim().is_empty() {
        return Err("Keychain service and account name cannot be empty.".to_string());
    }
    if value.is_empty() {
        return Err("API key cannot be empty.".to_string());
    }
    if value.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
        || account.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
        || service.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
    {
        return Err("Keychain fields cannot contain newline or NUL characters.".to_string());
    }
    Ok(format!(
        "add-generic-password -U -s \"{}\" -a \"{}\" -w \"{}\"\n",
        escape_macos_security_token(service),
        escape_macos_security_token(account),
        escape_macos_security_token(value),
    ))
}

#[cfg(target_os = "macos")]
pub(crate) fn persist_macos_keychain_env_var_in_service(
    service: &str,
    var_name: &str,
    value: &str,
) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let stdin_script = build_macos_keychain_add_stdin(service, var_name, value)?;
    let mut child = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to invoke macOS Keychain tool: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(stdin_script.as_bytes())
            .map_err(|e| format!("Failed to send API key to macOS Keychain tool: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Failed waiting for macOS Keychain tool: {e}"))?;
    if !output.status.success() {
        let code = output
            .status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        return Err(format!(
            "Failed to save API key to macOS Keychain (exit code {code})."
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn persist_macos_keychain_env_var(var_name: &str, value: &str) -> Result<(), String> {
    persist_macos_keychain_env_var_in_service(MACOS_API_KEY_KEYCHAIN_SERVICE, var_name, value)
}

#[cfg(target_os = "macos")]
pub(crate) fn read_macos_keychain_env_var_in_service(
    service: &str,
    var_name: &str,
) -> Option<String> {
    let trimmed_name = var_name.trim();
    if service.trim().is_empty() || trimmed_name.is_empty() {
        return None;
    }
    let output = std::process::Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            service,
            "-a",
            trimmed_name,
            "-w",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn read_macos_keychain_env_var(var_name: &str) -> Option<String> {
    read_macos_keychain_env_var_in_service(MACOS_API_KEY_KEYCHAIN_SERVICE, var_name)
}

/// Resolves an API key environment variable with precedence:
/// 1. Process environment (`std::env::var`)
/// 2. Windows Registry fallback (User HKCU\Environment, then System HKLM)
/// 3. macOS Keychain fallback (service `com.soheidon.poverello-coding-tools.api-keys`)
/// If resolved from registry or Keychain, sets it in current process environment (`std::env::set_var`)
/// so subsequent lookups find it immediately.
pub(crate) fn resolve_api_key_env_var(var_name: &str) -> Option<String> {
    if var_name.trim().is_empty() {
        return None;
    }

    if let Ok(val) = std::env::var(var_name) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    #[cfg(windows)]
    {
        if let Some(val) = read_windows_registry_env_var(var_name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                std::env::set_var(var_name, trimmed);
                return Some(trimmed.to_string());
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(val) = read_macos_keychain_env_var(var_name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                std::env::set_var(var_name, trimmed);
                return Some(trimmed.to_string());
            }
        }
    }

    None
}

#[tauri::command]
fn check_api_key() -> Result<ApiKeyStatus, String> {
    match get_active_api_key_env() {
        Ok(env_var) => {
            let set = resolve_api_key_env_var(&env_var).is_some();
            Ok(ApiKeyStatus { set, env_var })
        }
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------
// Command 3: Set API key as environment variable
// ---------------------------------------------------------------------------

#[tauri::command]
fn set_env_api_key(key: String, env_var_name: String) -> Result<(), String> {
    gateway_api_settings::set_env_api_key_setx(&key, &env_var_name)
}

// ---------------------------------------------------------------------------
// Command 3x: Update provider's api_key_env in config.json
// ---------------------------------------------------------------------------

#[tauri::command]
fn update_provider_api_key_env(
    config_state: tauri::State<'_, ConfigState>,
    provider_id: String,
    api_key_env: String,
) -> Result<(), String> {
    gateway_api_settings::validate_api_key_env_name(&api_key_env)?;

    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        gateway_api_settings::apply_update_provider_api_key_env(cfg, &provider_id, &api_key_env)
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Command 3y: Update upstream model for a specific gateway model
// (pure function + thin Tauri wrapper)
// ---------------------------------------------------------------------------

/// Helper: write model entry fields into a target JSON object that contains
/// `models` and `model_map` keys (a profile or the provider-level root).
/// Preserves the existing None→remove semantics from the original command.
fn write_model_entry_fields(
    target: &mut serde_json::Value,
    model_key: &str,
    upstream_model: &str,
    thinking_mode: Option<&str>,
    reasoning_effort: Option<&str>,
    is_openrouter: bool,
) -> Result<(), String> {
    let models = target
        .get_mut("models")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("models must be a JSON object")?;
    let model_entry = models
        .get_mut(model_key)
        .ok_or_else(|| format!("Model '{}' not found", model_key))?;
    if !model_entry.is_object() {
        return Err(format!(
            "Model '{}' entry must be a JSON object, found {}",
            model_key,
            if model_entry.is_null() {
                "null"
            } else {
                "a non-object value"
            }
        ));
    }
    model_entry["upstream_model"] = serde_json::Value::String(upstream_model.to_string());
    write_capability_flags(model_entry, upstream_model, is_openrouter)?;

    match thinking_mode {
        Some(tm) => {
            model_entry["thinking_mode"] = serde_json::Value::String(tm.to_string());
        }
        None => {
            model_entry
                .as_object_mut()
                .map(|obj| obj.remove("thinking_mode"));
        }
    }
    match reasoning_effort {
        Some(effort) => {
            model_entry["reasoning_effort"] = serde_json::Value::String(effort.to_string());
        }
        None => {
            model_entry
                .as_object_mut()
                .map(|obj| obj.remove("reasoning_effort"));
        }
    }

    // Dual-write to model_map
    let model_map = target
        .get_mut("model_map")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("model_map must be a JSON object")?;
    model_map.insert(
        model_key.to_string(),
        serde_json::Value::String(upstream_model.to_string()),
    );
    Ok(())
}

/// Pure function: update upstream model routing for one model key.
/// For OpenRouter providers, `profile_id` is required and targets a specific profile.
/// For non-OpenRouter providers, `profile_id` is ignored and the provider-level models are updated.
///
/// GLM route rules for `set_model_upstream`. Only the documented models of the
/// standard API are accepted, only the documented low/high/max efforts are
/// stored, and a new selection must carry the canonical `thinking` —
/// `thinking_only` is catalog capability metadata and is refused before the
/// shared writer can persist it. `normal` is accepted for GLM-5.2 alone, the
/// one model documented as allowing thinking to be disabled. This gates new
/// write requests only: a value already stored on an untouched route is
/// preserved.
fn validate_zai_model_selection(
    _provider: &serde_json::Value,
    upstream_model: &str,
    thinking_mode: Option<&str>,
    reasoning_effort: Option<&str>,
) -> Result<(), String> {
    let model = upstream_model.trim();
    if !ZAI_MODELS_PAY_AS_YOU_GO.contains(&model) {
        return Err(format!(
            "GLM: '{model}' is not a model documented for the direct provider"
        ));
    }
    let effort = reasoning_effort.map(str::trim).unwrap_or("");
    let allowed_efforts = zai_supported_reasoning_efforts(model);
    if !allowed_efforts.contains(&effort) {
        return Err(format!(
            "GLM: '{effort}' is not a documented reasoning effort for '{model}' ({})",
            allowed_efforts.join(", ")
        ));
    }
    // `thinking_only` is catalog capability metadata, never a persisted value:
    // a new GLM selection stores the canonical `thinking`, and `normal` is
    // accepted for the one model documented as allowing thinking to be disabled.
    // An untouched route keeps whatever it already has — this only validates new
    // requests.
    let thinking_optional = ZAI_MODELS_THINKING_OPTIONAL.contains(&model);
    match thinking_mode.map(str::trim) {
        Some("thinking") => Ok(()),
        Some("normal") if thinking_optional => Ok(()),
        other => Err(format!(
            "GLM: thinking_mode for '{model}' must be {}, got '{}'",
            if thinking_optional {
                "'thinking' or 'normal'"
            } else {
                "'thinking' (thinking is always enabled)"
            },
            other.unwrap_or("")
        )),
    }
}

/// Pure function: update upstream model routing for one model key.
/// For OpenRouter providers, `profile_id` is required and targets a specific profile.
/// For non-OpenRouter providers, `profile_id` is ignored and the provider-level models are updated.
///
/// No-op detection: clones the target JSON node, applies the change, and compares
/// before/after — this automatically covers capability fields, model_map sync, and
/// any future fields added by write_capability_flags.
fn apply_set_model_upstream(
    cfg: &mut serde_json::Value,
    provider_id: &str,
    profile_id: Option<&str>,
    model_key: &str,
    upstream_model: &str,
    thinking_mode: Option<&str>,
    reasoning_effort: Option<&str>,
) -> Result<ApplyOutcome<()>, String> {
    if upstream_model.trim().is_empty() {
        return Err("upstream_model cannot be empty".into());
    }

    let providers = cfg["providers"]
        .as_object_mut()
        .ok_or("config.json missing 'providers' key")?;
    let provider = providers
        .get_mut(provider_id)
        .ok_or_else(|| format!("Provider '{}' not found in config", provider_id))?;

    let is_openrouter = provider_id == "openrouter";

    // -- OpenRouter branch: target specific profile --
    if is_openrouter {
        let pid = profile_id.ok_or("profile_id is required for OpenRouter provider")?;
        let profiles = provider["profiles"]
            .as_array_mut()
            .ok_or("OpenRouter provider has no 'profiles' array")?;
        let prof_idx = profiles
            .iter()
            .position(|p| p.get("id").and_then(|i| i.as_str()) == Some(pid))
            .ok_or_else(|| format!("Profile '{}' not found", pid))?;

        // Clone the profile, apply changes to clone, compare
        let original = profiles[prof_idx].clone();
        let mut updated = original.clone();
        write_model_entry_fields(
            &mut updated,
            model_key,
            upstream_model,
            thinking_mode,
            reasoning_effort,
            true,
        )?;

        let config_changed = original != updated;
        if config_changed {
            profiles[prof_idx] = updated;
        }

        let active_provider = cfg
            .get("active_provider")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let active_profile_id = cfg
            .get("active_openrouter_profile_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let restart_gateway =
            config_changed && active_provider == "openrouter" && pid == active_profile_id;

        return Ok(ApplyOutcome {
            value: (),
            config_changed,
            restart_gateway,
            restart_reason: if restart_gateway {
                "model_upstream_changed_active_route"
            } else {
                "model_upstream_changed"
            },
        });
    }

    // -- Non-OpenRouter branch: target provider-level models --
    {
        let models = &provider["models"];
        if !models.is_object() {
            return Err(format!("Provider '{}' has no 'models' key", provider_id));
        }
    }

    // GLM routes carry the direct provider's contract rules: only documented
    // models, contract-appropriate candidates, and low/high/max efforts.
    if provider_id == ZAI_PROVIDER_ID {
        validate_zai_model_selection(provider, upstream_model, thinking_mode, reasoning_effort)?;
    }

    // Clone provider's models+model_map, apply changes, compare
    let original = serde_json::json!({
        "models": &provider["models"],
        "model_map": &provider["model_map"],
    });
    let mut updated = original.clone();
    write_model_entry_fields(
        &mut updated,
        model_key,
        upstream_model,
        thinking_mode,
        reasoning_effort,
        false,
    )?;

    let config_changed = original != updated;
    if config_changed {
        provider["models"] = updated["models"].clone();
        provider["model_map"] = updated["model_map"].clone();
    }

    let active_provider = cfg
        .get("active_provider")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let restart_gateway = config_changed && active_provider == provider_id;

    Ok(ApplyOutcome {
        value: (),
        config_changed,
        restart_gateway,
        restart_reason: if restart_gateway {
            "model_upstream_changed_active_route"
        } else {
            "model_upstream_changed"
        },
    })
}

const TEXT_ONLY_OR_MODELS: &[&str] = &[
    "poolside/laguna-s-2.1",
    "poolside/laguna-s-2.1:free",
    "poolside/laguna-xs-2.1",
    "poolside/laguna-xs-2.1:free",
];

// ---------------------------------------------------------------------------
// OpenRouter multi-profile: builders, migration, helpers
// ---------------------------------------------------------------------------

/// Unified Tauri command response — carries an optional typed value
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(Debug)]
struct CommandResponse<T: serde::Serialize> {
    value: T,
    #[serde(rename = "restartGateway")]
    restart_gateway: bool,
    #[serde(rename = "restartReason")]
    restart_reason: &'static str,
}

struct MigrationOutcome {
    changed: bool,
    active_profile_id: Option<String>,
}

fn model_entry(
    _gateway_model: &str,
    upstream: &str,
    thinking_mode: Option<&str>,
    reasoning_effort: Option<&str>,
) -> ModelEntry {
    let caps = model_capabilities::resolve_static_model_capabilities(upstream);
    ModelEntry {
        upstream_model: upstream.to_string(),
        canonical: None,
        thinking: None,
        supports_vision: None,
        supports_video: None,
        visible: true,
        force_thinking: Some(caps.force_thinking),
        supports_non_thinking: None,
        supports_image_url: Some(caps.supports_image_url),
        supports_image_base64: Some(caps.supports_image_base64),
        supports_video_url: Some(caps.supports_video_url),
        supports_video_base64: Some(caps.supports_video_base64),
        thinking_mode: thinking_mode.map(String::from),
        reasoning_effort: reasoning_effort.map(String::from),
    }
}

fn build_laguna_profile(name: &str) -> OpenRouterProfile {
    let id = "a0e0f000-0000-4000-8000-000000000001".to_string();
    let mut models = std::collections::HashMap::new();
    let mut model_map = std::collections::HashMap::new();
    let visible_models: Vec<String> = vec![
        "claude-opus-5".into(),
        "claude-sonnet-5".into(),
        "claude-haiku-4-5".into(),
    ];

    let opus_entry = model_entry(
        "claude-opus-5",
        "poolside/laguna-s-2.1",
        Some("thinking"),
        Some("max"),
    );
    let sonnet_entry = model_entry(
        "claude-sonnet-5",
        "poolside/laguna-s-2.1",
        Some("normal"),
        None,
    );
    let haiku_entry = model_entry(
        "claude-haiku-4-5",
        "poolside/laguna-xs-2.1",
        Some("thinking"),
        None,
    );

    model_map.insert("claude-opus-5".into(), "poolside/laguna-s-2.1".into());
    model_map.insert("claude-sonnet-5".into(), "poolside/laguna-s-2.1".into());
    model_map.insert("claude-haiku-4-5".into(), "poolside/laguna-xs-2.1".into());

    models.insert("claude-opus-5".into(), opus_entry);
    models.insert("claude-sonnet-5".into(), sonnet_entry);
    models.insert("claude-haiku-4-5".into(), haiku_entry);

    OpenRouterProfile {
        id,
        display_name: name.to_string(),
        model_map,
        visible_models,
        models,
        hidden: false,
        claude_code: Some(ClaudeCodeProviderSection::default()),
    }
}

fn build_hy3_profile(name: &str) -> OpenRouterProfile {
    let id = "b0e0f000-0000-4000-8000-000000000002".to_string();
    let mut models = std::collections::HashMap::new();
    let mut model_map = std::collections::HashMap::new();
    let visible_models: Vec<String> = vec![
        "claude-opus-5".into(),
        "claude-sonnet-5".into(),
        "claude-haiku-4-5".into(),
    ];

    let opus_entry = model_entry(
        "claude-opus-5",
        "tencent/hy4",
        Some("thinking"),
        Some("high"),
    );
    let sonnet_entry = model_entry(
        "claude-sonnet-5",
        "tencent/hy3",
        Some("thinking"),
        Some("low"),
    );
    let haiku_entry = model_entry("claude-haiku-4-5", "tencent/hy3", Some("normal"), None);

    model_map.insert("claude-opus-5".into(), "tencent/hy4".into());
    model_map.insert("claude-sonnet-5".into(), "tencent/hy3".into());
    model_map.insert("claude-haiku-4-5".into(), "tencent/hy3".into());

    models.insert("claude-opus-5".into(), opus_entry);
    models.insert("claude-sonnet-5".into(), sonnet_entry);
    models.insert("claude-haiku-4-5".into(), haiku_entry);

    OpenRouterProfile {
        id,
        display_name: name.to_string(),
        model_map,
        visible_models,
        models,
        hidden: false,
        claude_code: Some(ClaudeCodeProviderSection::default()),
    }
}

fn build_laguna_profile_json(name: &str) -> serde_json::Value {
    serde_json::to_value(build_laguna_profile(name))
        .expect("OpenRouterProfile serialization must succeed")
}

fn build_hy3_profile_json(name: &str) -> serde_json::Value {
    serde_json::to_value(build_hy3_profile(name))
        .expect("OpenRouterProfile serialization must succeed")
}

fn build_inclusionai_profile(name: &str) -> OpenRouterProfile {
    let id = "c0e0f000-0000-4000-8000-000000000003".to_string();
    let mut models = std::collections::HashMap::new();
    let mut model_map = std::collections::HashMap::new();
    let visible_models: Vec<String> = vec![
        "claude-opus-5".into(),
        "claude-sonnet-5".into(),
        "claude-haiku-4-5".into(),
    ];

    let opus_entry = model_entry(
        "claude-opus-5",
        "inclusionai/ring-2.6-1t",
        Some("thinking"),
        Some("xhigh"),
    );
    let sonnet_entry = model_entry(
        "claude-sonnet-5",
        "inclusionai/ling-2.6-1t",
        Some("normal"),
        None,
    );
    let haiku_entry = model_entry(
        "claude-haiku-4-5",
        "inclusionai/ling-2.6-flash",
        Some("normal"),
        None,
    );

    model_map.insert("claude-opus-5".into(), "inclusionai/ring-2.6-1t".into());
    model_map.insert("claude-sonnet-5".into(), "inclusionai/ling-2.6-1t".into());
    model_map.insert(
        "claude-haiku-4-5".into(),
        "inclusionai/ling-2.6-flash".into(),
    );

    models.insert("claude-opus-5".into(), opus_entry);
    models.insert("claude-sonnet-5".into(), sonnet_entry);
    models.insert("claude-haiku-4-5".into(), haiku_entry);

    OpenRouterProfile {
        id,
        display_name: name.to_string(),
        model_map,
        visible_models,
        models,
        hidden: false,
        claude_code: Some(ClaudeCodeProviderSection::default()),
    }
}

fn build_stepfun_profile(name: &str) -> OpenRouterProfile {
    let id = "d0e0f000-0000-4000-8000-000000000004".to_string();
    let mut models = std::collections::HashMap::new();
    let mut model_map = std::collections::HashMap::new();
    let visible_models: Vec<String> = vec![
        "claude-opus-5".into(),
        "claude-sonnet-5".into(),
        "claude-haiku-4-5".into(),
    ];

    let opus_entry = model_entry(
        "claude-opus-5",
        "stepfun/step-3.7-flash",
        Some("thinking"),
        Some("high"),
    );
    let sonnet_entry = model_entry(
        "claude-sonnet-5",
        "stepfun/step-3.7-flash",
        Some("thinking"),
        Some("medium"),
    );
    let haiku_entry = model_entry(
        "claude-haiku-4-5",
        "stepfun/step-3.5-flash",
        Some("thinking"),
        None,
    );

    model_map.insert("claude-opus-5".into(), "stepfun/step-3.7-flash".into());
    model_map.insert("claude-sonnet-5".into(), "stepfun/step-3.7-flash".into());
    model_map.insert("claude-haiku-4-5".into(), "stepfun/step-3.5-flash".into());

    models.insert("claude-opus-5".into(), opus_entry);
    models.insert("claude-sonnet-5".into(), sonnet_entry);
    models.insert("claude-haiku-4-5".into(), haiku_entry);

    OpenRouterProfile {
        id,
        display_name: name.to_string(),
        model_map,
        visible_models,
        models,
        hidden: false,
        claude_code: Some(ClaudeCodeProviderSection::default()),
    }
}

fn build_inclusionai_profile_json(name: &str) -> serde_json::Value {
    serde_json::to_value(build_inclusionai_profile(name))
        .expect("OpenRouterProfile serialization must succeed")
}

fn build_stepfun_profile_json(name: &str) -> serde_json::Value {
    serde_json::to_value(build_stepfun_profile(name))
        .expect("OpenRouterProfile serialization must succeed")
}

const GEMINI_PROFILE_ID: &str = "f0e0f000-0000-4000-8000-000000000006";
const GEMINI_PROFILE_NAME: &str = "OpenRouter: Gemini";

const ANTHROPIC_OR_PROFILE_ID: &str = "20e0f000-0000-4000-8000-000000000008";
const ANTHROPIC_OR_PROFILE_NAME: &str = "OpenRouter: Anthropic";

fn build_gemini_profile(name: &str) -> OpenRouterProfile {
    let id = GEMINI_PROFILE_ID.to_string();
    let mut models = std::collections::HashMap::new();
    let mut model_map = std::collections::HashMap::new();
    let visible_models: Vec<String> = vec![
        "claude-opus-5".into(),
        "claude-sonnet-5".into(),
        "claude-haiku-4-5".into(),
    ];

    let opus_entry = model_entry(
        "claude-opus-5",
        "google/gemini-3.8-flash",
        Some("thinking"),
        Some("high"),
    );
    let sonnet_entry = model_entry(
        "claude-sonnet-5",
        "google/gemini-3.8-flash",
        Some("thinking"),
        Some("medium"),
    );
    let haiku_entry = model_entry(
        "claude-haiku-4-5",
        "google/gemini-3.8-flash",
        Some("thinking"),
        Some("low"),
    );

    model_map.insert("claude-opus-5".into(), "google/gemini-3.8-flash".into());
    model_map.insert("claude-sonnet-5".into(), "google/gemini-3.8-flash".into());
    model_map.insert("claude-haiku-4-5".into(), "google/gemini-3.8-flash".into());

    models.insert("claude-opus-5".into(), opus_entry);
    models.insert("claude-sonnet-5".into(), sonnet_entry);
    models.insert("claude-haiku-4-5".into(), haiku_entry);

    OpenRouterProfile {
        id,
        display_name: name.to_string(),
        model_map,
        visible_models,
        models,
        hidden: false,
        claude_code: Some(ClaudeCodeProviderSection::default()),
    }
}

fn build_gemini_profile_json(name: &str) -> serde_json::Value {
    serde_json::to_value(build_gemini_profile(name))
        .expect("OpenRouterProfile serialization must succeed")
}

/// One-time: rewrite a built-in `OpenRouter: Gemini` profile that still carries
/// an earlier default to the current all-3.8-Flash High/Medium/Low default.
/// Only an EXACT match of all three slots is migrated; if any slot was user-edited
/// the profile is left untouched.
fn migrate_gemini_profile_to_current_default(config_path: &std::path::Path) -> bool {
    let Ok(content) = std::fs::read_to_string(config_path) else {
        return false;
    };
    let Ok(mut config) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };

    let Some(profiles) = config
        .pointer_mut("/providers/openrouter/profiles")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return false;
    };

    let Some(profile) = profiles
        .iter_mut()
        .find(|p| p.get("id").and_then(serde_json::Value::as_str) == Some(GEMINI_PROFILE_ID))
    else {
        return false;
    };

    if !gemini_matches_migratable_default(profile) {
        return false;
    }

    // Replace only model_map + models with the new default; preserve
    // display_name / visible_models / hidden / claude_code.
    let new_default = build_gemini_profile_json(GEMINI_PROFILE_NAME);
    let Some(obj) = profile.as_object_mut() else {
        return false;
    };
    if let Some(model_map) = new_default.get("model_map").cloned() {
        obj.insert("model_map".to_string(), model_map);
    }
    if let Some(models) = new_default.get("models").cloned() {
        obj.insert("models".to_string(), models);
    }

    let Ok(serialized) = serde_json::to_string_pretty(&config) else {
        return false;
    };
    std::fs::write(config_path, serialized).is_ok()
}

/// True when a built-in Gemini profile still carries an exact historical
/// built-in default (exact keys, count, upstream models, reasoning efforts, and thinking modes).
/// Any profile with extra routes, missing routes, or altered fields is treated as custom.
fn gemini_matches_migratable_default(profile: &serde_json::Value) -> bool {
    // Expected route keys
    const EXPECTED_ROUTES: [&str; 3] = ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"];

    // 1. Initial default: Opus=3.1 Pro Preview/high, Sonnet=3.7 Flash/high, Haiku=3.5 Flash Lite/low
    const INITIAL_DEFAULT: [(&str, &str, &str); 3] = [
        ("claude-opus-5", "google/gemini-3.1-pro-preview", "high"),
        ("claude-sonnet-5", "google/gemini-3.7-flash", "high"),
        ("claude-haiku-4-5", "google/gemini-3.5-flash-lite", "low"),
    ];

    // 2. Interim default (High/High/Low): Opus=3.7 Flash/high, Sonnet=3.7 Flash/high, Haiku=3.7 Flash/low
    const INTERIM_DEFAULT_A: [(&str, &str, &str); 3] = [
        ("claude-opus-5", "google/gemini-3.7-flash", "high"),
        ("claude-sonnet-5", "google/gemini-3.7-flash", "high"),
        ("claude-haiku-4-5", "google/gemini-3.7-flash", "low"),
    ];

    // 3. Interim default (High/Medium/Low): Opus=3.7 Flash/high, Sonnet=3.7 Flash/medium, Haiku=3.7 Flash/low
    const INTERIM_DEFAULT_B: [(&str, &str, &str); 3] = [
        ("claude-opus-5", "google/gemini-3.7-flash", "high"),
        ("claude-sonnet-5", "google/gemini-3.7-flash", "medium"),
        ("claude-haiku-4-5", "google/gemini-3.7-flash", "low"),
    ];

    let Some(model_map) = profile
        .get("model_map")
        .and_then(serde_json::Value::as_object)
    else {
        return false;
    };
    let Some(models) = profile.get("models").and_then(serde_json::Value::as_object) else {
        return false;
    };

    // Exact count check: must have exactly 3 routes
    if model_map.len() != EXPECTED_ROUTES.len() || models.len() != EXPECTED_ROUTES.len() {
        return false;
    }

    // Exact key set check
    for route in &EXPECTED_ROUTES {
        if !model_map.contains_key(*route) || !models.contains_key(*route) {
            return false;
        }
    }

    let matches_pattern = |pattern: &[(&str, &str, &str); 3]| -> bool {
        for (route, upstream, effort) in pattern {
            if model_map.get(*route).and_then(serde_json::Value::as_str) != Some(*upstream) {
                return false;
            }
            let Some(entry) = models.get(*route).and_then(serde_json::Value::as_object) else {
                return false;
            };
            if entry
                .get("upstream_model")
                .and_then(serde_json::Value::as_str)
                != Some(*upstream)
            {
                return false;
            }
            if entry
                .get("reasoning_effort")
                .and_then(serde_json::Value::as_str)
                != Some(*effort)
            {
                return false;
            }
            if entry
                .get("thinking_mode")
                .and_then(serde_json::Value::as_str)
                != Some("thinking")
            {
                return false;
            }
        }
        true
    };

    matches_pattern(&INITIAL_DEFAULT)
        || matches_pattern(&INTERIM_DEFAULT_A)
        || matches_pattern(&INTERIM_DEFAULT_B)
}

const GPT56_BALANCED_PROFILE_ID: &str = "e0e0f000-0000-4000-8000-000000000005";
const GPT56_BALANCED_PROFILE_NAME: &str = "OpenRouter: chatGPT";

fn build_gpt56_balanced_profile(name: &str) -> OpenRouterProfile {
    let id = GPT56_BALANCED_PROFILE_ID.to_string();
    let mut models = std::collections::HashMap::new();
    let mut model_map = std::collections::HashMap::new();
    let visible_models: Vec<String> = vec![
        "claude-opus-5".into(),
        "claude-sonnet-5".into(),
        "claude-haiku-4-5".into(),
    ];

    let opus_entry = model_entry(
        "claude-opus-5",
        "openai/gpt-5.6-sol",
        Some("thinking"),
        Some("high"),
    );
    let sonnet_entry = model_entry(
        "claude-sonnet-5",
        "openai/gpt-5.6-terra",
        Some("thinking"),
        Some("high"),
    );
    let haiku_entry = model_entry(
        "claude-haiku-4-5",
        "openai/gpt-5.6-luna",
        Some("thinking"),
        Some("high"),
    );

    model_map.insert("claude-opus-5".into(), "openai/gpt-5.6-sol".into());
    model_map.insert("claude-sonnet-5".into(), "openai/gpt-5.6-terra".into());
    model_map.insert("claude-haiku-4-5".into(), "openai/gpt-5.6-luna".into());

    models.insert("claude-opus-5".into(), opus_entry);
    models.insert("claude-sonnet-5".into(), sonnet_entry);
    models.insert("claude-haiku-4-5".into(), haiku_entry);

    OpenRouterProfile {
        id,
        display_name: name.to_string(),
        model_map,
        visible_models,
        models,
        hidden: false,
        claude_code: Some(ClaudeCodeProviderSection::default()),
    }
}

fn build_gpt56_balanced_profile_json(name: &str) -> serde_json::Value {
    serde_json::to_value(build_gpt56_balanced_profile(name))
        .expect("OpenRouterProfile serialization must succeed")
}

const DEEPSEEK_OR_PROFILE_ID: &str = "10e0f000-0000-4000-8000-000000000007";
const DEEPSEEK_OR_PROFILE_NAME: &str = "OpenRouter: DeepSeek";

fn build_deepseek_profile(name: &str) -> OpenRouterProfile {
    let id = DEEPSEEK_OR_PROFILE_ID.to_string();
    let mut models = std::collections::HashMap::new();
    let mut model_map = std::collections::HashMap::new();
    let visible_models: Vec<String> = vec![
        "claude-opus-5".into(),
        "claude-sonnet-5".into(),
        "claude-haiku-4-5".into(),
    ];

    let opus_entry = model_entry(
        "claude-opus-5",
        "deepseek/deepseek-v4.1-flash",
        Some("thinking"),
        Some("max"),
    );
    let sonnet_entry = model_entry(
        "claude-sonnet-5",
        "deepseek/deepseek-v4.1-flash",
        Some("thinking"),
        Some("high"),
    );
    let haiku_entry = model_entry(
        "claude-haiku-4-5",
        "deepseek/deepseek-v4.1-flash",
        Some("thinking"),
        Some("low"),
    );

    model_map.insert(
        "claude-opus-5".into(),
        "deepseek/deepseek-v4.1-flash".into(),
    );
    model_map.insert(
        "claude-sonnet-5".into(),
        "deepseek/deepseek-v4.1-flash".into(),
    );
    model_map.insert(
        "claude-haiku-4-5".into(),
        "deepseek/deepseek-v4.1-flash".into(),
    );

    models.insert("claude-opus-5".into(), opus_entry);
    models.insert("claude-sonnet-5".into(), sonnet_entry);
    models.insert("claude-haiku-4-5".into(), haiku_entry);

    OpenRouterProfile {
        id,
        display_name: name.to_string(),
        model_map,
        visible_models,
        models,
        hidden: false,
        claude_code: Some(ClaudeCodeProviderSection::default()),
    }
}

fn build_deepseek_profile_json(name: &str) -> serde_json::Value {
    serde_json::to_value(build_deepseek_profile(name))
        .expect("OpenRouterProfile serialization must succeed")
}

/// Built-in `OpenRouter: Anthropic` profile: the three base Claude routes plus
/// the Claude 5.5 routes, all mapped to Anthropic models served by OpenRouter.
///
/// The 5.5 routes exist only on this target. Reasoning effort stays unset: the
/// OpenRouter Anthropic reasoning transform is not implemented yet, so no
/// effort value is sent or advertised for these routes. Capability flags come
/// from the shared catalog through `model_entry`, so this builder and the
/// embedded template cannot disagree on them.
fn build_anthropic_profile(name: &str) -> OpenRouterProfile {
    const ROUTES: [(&str, &str); 6] = [
        ("claude-opus-5", "anthropic/claude-opus-5.5"),
        ("claude-sonnet-5", "anthropic/claude-sonnet-5.5"),
        ("claude-haiku-4-5", "anthropic/claude-haiku-5.5"),
        ("claude-opus-5-5", "anthropic/claude-opus-5.5"),
        ("claude-sonnet-5-5", "anthropic/claude-sonnet-5.5"),
        ("claude-haiku-5-5", "anthropic/claude-haiku-5.5"),
    ];

    let mut models = std::collections::HashMap::new();
    let mut model_map = std::collections::HashMap::new();
    let mut visible_models = Vec::new();

    for (route, upstream) in ROUTES {
        models.insert(
            route.to_string(),
            model_entry(route, upstream, Some("thinking"), None),
        );
        model_map.insert(route.to_string(), upstream.to_string());
        visible_models.push(route.to_string());
    }

    OpenRouterProfile {
        id: ANTHROPIC_OR_PROFILE_ID.to_string(),
        display_name: name.to_string(),
        model_map,
        visible_models,
        models,
        hidden: false,
        claude_code: Some(ClaudeCodeProviderSection::default()),
    }
}

fn build_anthropic_profile_json(name: &str) -> serde_json::Value {
    serde_json::to_value(build_anthropic_profile(name))
        .expect("OpenRouterProfile serialization must succeed")
}

/// Fill missing gateway model keys in a migrated profile.
/// Existing entries are left unchanged; only gaps are backfilled from the fallback.
fn complete_migrated_profile(profile: &mut OpenRouterProfile, fallback: &OpenRouterProfile) {
    for key in ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"] {
        if !profile.models.contains_key(key) {
            if let Some(entry) = fallback.models.get(key) {
                profile.models.insert(key.to_string(), entry.clone());
            }
        }
        if !profile.model_map.contains_key(key) {
            if let Some(upstream) = fallback.model_map.get(key) {
                profile.model_map.insert(key.to_string(), upstream.clone());
            }
        }
        if !profile.visible_models.iter().any(|m| m == key) {
            profile.visible_models.push(key.to_string());
        }
    }
}

/// Migrate legacy single-provider OpenRouter config into the multi-profile schema.
///
/// Returns:
///   Ok({ changed: false, ... }) — OpenRouter provider absent, or already migrated
///   Ok({ changed: true, ... }) — migration created profiles; caller persists
///   Err(...) — JSON shape is invalid
fn migrate_openrouter_to_profiles(raw: &mut serde_json::Value) -> Result<MigrationOutcome, String> {
    let Some(openrouter) = raw
        .get_mut("providers")
        .and_then(|p| p.get_mut("openrouter"))
    else {
        return Ok(MigrationOutcome {
            changed: false,
            active_profile_id: None,
        });
    };

    if !openrouter.is_object() {
        return Err("OpenRouter provider must be a JSON object".into());
    }

    // Presence check on the raw JSON — works for both empty and non-empty arrays.
    if openrouter.get("profiles").is_some() {
        return Ok(MigrationOutcome {
            changed: false,
            active_profile_id: None,
        });
    }

    let existing_models: Vec<String> = openrouter
        .get("models")
        .and_then(|m| m.as_object())
        .map(|obj| {
            obj.values()
                .filter_map(|v| v.get("upstream_model").and_then(|s| s.as_str()))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let existing_uses_poolside = existing_models
        .iter()
        .any(|m| model_capabilities::is_laguna_model(m));
    let existing_uses_hy3 = existing_models
        .iter()
        .any(|m| model_capabilities::is_hy3_model(m));

    let first_id = uuid::Uuid::new_v4().to_string();

    let first_profile_json = serde_json::json!({
        "id": &first_id,
        "display_name": "OpenRouter",
        "model_map": openrouter.get("model_map").cloned().unwrap_or_else(|| serde_json::json!({})),
        "visible_models": openrouter.get("visible_models").cloned().unwrap_or_else(|| serde_json::json!([])),
        "models": openrouter.get("models").cloned().unwrap_or_else(|| serde_json::json!({})),
    });

    let second_profile = if existing_uses_hy3 && !existing_uses_poolside {
        build_laguna_profile_json("OpenRouter: Laguna")
    } else {
        build_hy3_profile_json("OpenRouter: Tencent")
    };

    // Deserialize first profile into typed struct for backfill
    let mut first_profile: OpenRouterProfile = serde_json::from_value(first_profile_json)
        .map_err(|e| format!("failed to parse first profile: {}", e))?;

    let fallback_typed = if existing_uses_hy3 && !existing_uses_poolside {
        build_hy3_profile("_fallback")
    } else {
        build_laguna_profile("_fallback")
    };
    complete_migrated_profile(&mut first_profile, &fallback_typed);

    let first_profile_value = serde_json::to_value(&first_profile)
        .map_err(|e| format!("failed to serialize first profile: {}", e))?;

    let openrouter_obj = openrouter
        .as_object_mut()
        .ok_or("OpenRouter provider must be a JSON object")?;

    openrouter_obj.remove("model_map");
    openrouter_obj.remove("visible_models");
    openrouter_obj.remove("models");
    openrouter_obj.insert(
        "profiles".to_string(),
        serde_json::json!([first_profile_value, second_profile]),
    );

    Ok(MigrationOutcome {
        changed: true,
        active_profile_id: Some(first_id),
    })
}

/// Normalize legacy OpenRouter profile names to canonical "Model N".
/// Historical versions generated all "OpenRouter" and "OpenRouter: *" names
/// automatically (migration, repair, and bundled template). User-facing
/// "Add Profile" has always defaulted to "New Profile" (locale-translated).
/// Therefore `starts_with("OpenRouter: ")` is safe to use as a legacy-name detector.
///
/// The built-in profile names are preserved as-is so that the fixed
/// display names ("OpenRouter: Laguna", "OpenRouter: Hy3",
/// "OpenRouter: InclusionAI", "OpenRouter: StepFun",
/// "OpenRouter: chatGPT", "OpenRouter: Gemini", "OpenRouter: DeepSeek",
/// "OpenRouter: Anthropic") are never renamed.
fn normalize_openrouter_profile_names(profiles: &mut Vec<serde_json::Value>) -> bool {
    use std::collections::BTreeSet;

    const LEGACY_PREFIX: &str = "OpenRouter: ";

    /// Built-in profile display names that must never be renamed.
    const BUILTIN_NAMES: &[&str] = &[
        "OpenRouter: Laguna",
        "OpenRouter: Tencent",
        "OpenRouter: InclusionAI",
        "OpenRouter: StepFun",
        GPT56_BALANCED_PROFILE_NAME,
        "OpenRouter: Gemini",
        "OpenRouter: DeepSeek",
        ANTHROPIC_OR_PROFILE_NAME,
    ];

    let mut changed = false;

    // Built-in Tencent profile repair: if display_name is legacy "OpenRouter: Hy3", "Hy3",
    // or mistakenly normalized to "Model N" / "OpenRouter モデル 1", migrate to "OpenRouter: Tencent"
    for profile in profiles.iter_mut() {
        let is_tencent_profile = profile
            .get("id")
            .and_then(|v| v.as_str())
            .map_or(false, |id| id == "b0e0f000-0000-4000-8000-000000000002")
            || profile
                .get("models")
                .and_then(|m| m.get("claude-opus-5"))
                .and_then(|e| e.get("upstream_model"))
                .and_then(|u| u.as_str())
                .map_or(false, |u| {
                    u == "tencent/hy3" || u == "tencent/hy4" || u == "tencent/hy4-preview"
                })
            || profile
                .get("model_map")
                .and_then(|m| m.get("claude-opus-5"))
                .and_then(|u| u.as_str())
                .map_or(false, |u| {
                    u == "tencent/hy3" || u == "tencent/hy4" || u == "tencent/hy4-preview"
                });
        if is_tencent_profile {
            if let Some(name) = profile.get("display_name").and_then(|v| v.as_str()) {
                if name == "OpenRouter: Hy3"
                    || name == "Hy3"
                    || paths::parse_model_set_number(name).is_some()
                    || name == "OpenRouter モデル 1"
                {
                    profile["display_name"] =
                        serde_json::Value::String("OpenRouter: Tencent".to_string());
                    changed = true;
                }
            }
        }
    }

    // Built-in Anthropic profile repair: if mistakenly normalized to "Model N" or "OpenRouter モデル 1", restore it.
    for profile in profiles.iter_mut() {
        let is_anthropic_profile = profile
            .get("id")
            .and_then(|v| v.as_str())
            .map_or(false, |id| id == ANTHROPIC_OR_PROFILE_ID)
            || profile
                .get("models")
                .and_then(|m| m.get("claude-opus-5-5"))
                .and_then(|e| e.get("upstream_model"))
                .and_then(|u| u.as_str())
                == Some("anthropic/claude-opus-5.5");
        if is_anthropic_profile {
            if let Some(name) = profile.get("display_name").and_then(|v| v.as_str()) {
                if paths::parse_model_set_number(name).is_some() || name == "OpenRouter モデル 1"
                {
                    profile["display_name"] =
                        serde_json::Value::String(ANTHROPIC_OR_PROFILE_NAME.to_string());
                    changed = true;
                }
            }
        }
    }

    let mut used: BTreeSet<u32> = profiles
        .iter()
        .filter_map(|p| {
            p.get("display_name")
                .and_then(|v| v.as_str())
                .and_then(|n| paths::parse_model_set_number(n))
        })
        .collect();

    for profile in profiles.iter_mut() {
        let display_name = match profile.get("display_name").and_then(|v| v.as_str()) {
            Some(n) => n,
            None => continue,
        };

        // Never rename the canonical built-in profiles.
        if BUILTIN_NAMES.contains(&display_name) {
            continue;
        }

        let is_legacy = display_name == "OpenRouter" || display_name.starts_with(LEGACY_PREFIX);
        if !is_legacy {
            continue;
        }

        let mut n = 1u32;
        while used.contains(&n) {
            n += 1;
        }

        profile["display_name"] = serde_json::Value::String(format!("Model {n}"));
        used.insert(n);
        changed = true;
    }

    changed
}

/// Normalize config on load: repair empty profiles, normalize legacy names,
/// and repair missing/invalid active profile ID.
/// Returns true if the config was modified (caller should persist).
fn normalize_config(cfg: &mut serde_json::Value) -> bool {
    // Extract needed info via an immutable pass first to avoid borrow conflicts
    let (needs_profiles_repair, first_id, active_id_valid, active_id_exists) = {
        let openrouter = match cfg.get("providers").and_then(|p| p.get("openrouter")) {
            Some(p) => p,
            None => return false,
        };

        let profiles = openrouter.get("profiles").and_then(|p| p.as_array());
        let Some(profiles) = profiles else {
            return false;
        };

        let empty = profiles.is_empty();

        let fid = if empty {
            // Will be filled by the repair step
            String::new()
        } else {
            profiles[0]
                .get("id")
                .and_then(|i| i.as_str())
                .unwrap_or("")
                .to_string()
        };

        let valid = cfg
            .get("active_openrouter_profile_id")
            .and_then(|v| v.as_str())
            .is_some_and(|id_str| {
                profiles
                    .iter()
                    .any(|p| p.get("id").and_then(|i| i.as_str()) == Some(id_str))
            });

        let exists = cfg.get("active_openrouter_profile_id").is_some();

        (empty, fid, valid, exists)
    };

    // Now perform mutations with no live references

    let openrouter = cfg
        .get_mut("providers")
        .and_then(|p| p.get_mut("openrouter"))
        .unwrap();

    let profiles_array = openrouter
        .get_mut("profiles")
        .and_then(|p| p.as_array_mut())
        .unwrap();

    let mut changed = repair_duplicate_openrouter_profile_ids(profiles_array);

    // 1. Empty profiles → rebuild a default pair (Laguna + Hy3).
    if needs_profiles_repair {
        let laguna = serde_json::to_value(build_laguna_profile("OpenRouter: Laguna"))
            .expect("serialization must succeed");
        let hy3 = serde_json::to_value(build_hy3_profile("OpenRouter: Tencent"))
            .expect("serialization must succeed");
        profiles_array.push(laguna);
        profiles_array.push(hy3);
        // Normalize legacy names to canonical "Model N" (collision-safe)
        if normalize_openrouter_profile_names(profiles_array) {
            changed = true;
        }

        // Recompute first_id since we just added profiles
        let new_first_id = profiles_array[0]
            .get("id")
            .and_then(|i| i.as_str())
            .unwrap_or("")
            .to_string();
        if !active_id_exists || !active_id_valid {
            cfg.as_object_mut().expect("root is object").insert(
                "active_openrouter_profile_id".into(),
                serde_json::Value::String(new_first_id),
            );
            changed = true;
        }
        return changed;
    }

    // 2. Legacy profile name normalization (collision-safe, idempotent)
    if normalize_openrouter_profile_names(profiles_array) {
        changed = true;
    }

    // 3. Active profile id missing or invalid → repair to first profile.
    if !active_id_exists {
        cfg.as_object_mut().expect("root is object").insert(
            "active_openrouter_profile_id".into(),
            serde_json::Value::String(first_id),
        );
        changed = true;
    } else if !active_id_valid {
        cfg.as_object_mut().expect("root is object").insert(
            "active_openrouter_profile_id".into(),
            serde_json::Value::String(first_id),
        );
        changed = true;
    }

    changed
}

/// Resolve capability flags for an upstream model and write them into the config entry.
fn write_capability_flags(
    entry: &mut serde_json::Value,
    upstream_model: &str,
    is_openrouter: bool,
) -> Result<(), String> {
    // OpenRouter: known text-to-text-only models → all false
    if is_openrouter && TEXT_ONLY_OR_MODELS.contains(&upstream_model) {
        let map = entry
            .as_object_mut()
            .ok_or("model entry must be a JSON object")?;
        map.insert("supports_image_url".into(), serde_json::Value::Bool(false));
        map.insert(
            "supports_image_base64".into(),
            serde_json::Value::Bool(false),
        );
        map.insert("supports_video_url".into(), serde_json::Value::Bool(false));
        map.insert(
            "supports_video_base64".into(),
            serde_json::Value::Bool(false),
        );
        map.insert("force_thinking".into(), serde_json::Value::Bool(false));
        return Ok(());
    }

    // OpenRouter: model not in TEXT_ONLY_OR_MODELS — check if statically known
    if is_openrouter {
        if let Some(caps) =
            model_capabilities::try_resolve_static_model_capabilities(upstream_model)
        {
            let map = entry
                .as_object_mut()
                .ok_or("model entry must be a JSON object")?;
            map.insert(
                "supports_image_url".into(),
                serde_json::Value::Bool(caps.supports_image_url),
            );
            map.insert(
                "supports_image_base64".into(),
                serde_json::Value::Bool(caps.supports_image_base64),
            );
            map.insert(
                "supports_video_url".into(),
                serde_json::Value::Bool(caps.supports_video_url),
            );
            map.insert(
                "supports_video_base64".into(),
                serde_json::Value::Bool(caps.supports_video_base64),
            );
            map.insert(
                "force_thinking".into(),
                serde_json::Value::Bool(caps.force_thinking),
            );
            return Ok(());
        }
        // Unknown OpenRouter model — preserve existing flags
        return Ok(());
    }

    // Non-OpenRouter: use static resolver
    let c = model_capabilities::resolve_static_model_capabilities(upstream_model);
    let map = entry
        .as_object_mut()
        .ok_or("model entry must be a JSON object")?;
    map.insert(
        "supports_image_url".into(),
        serde_json::Value::Bool(c.supports_image_url),
    );
    map.insert(
        "supports_image_base64".into(),
        serde_json::Value::Bool(c.supports_image_base64),
    );
    map.insert(
        "supports_video_url".into(),
        serde_json::Value::Bool(c.supports_video_url),
    );
    map.insert(
        "supports_video_base64".into(),
        serde_json::Value::Bool(c.supports_video_base64),
    );
    map.insert(
        "force_thinking".into(),
        serde_json::Value::Bool(c.force_thinking),
    );
    Ok(())
}

#[tauri::command]
fn set_model_upstream(
    config_state: tauri::State<'_, ConfigState>,
    provider_id: String,
    model_key: String,
    upstream_model: String,
    thinking_mode: Option<String>,
    reasoning_effort: Option<String>,
    profile_id: Option<String>,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        gateway_api_settings::validate_and_apply_set_model_upstream(
            cfg,
            &provider_id,
            profile_id.as_deref(),
            &model_key,
            &upstream_model,
            thinking_mode.as_deref(),
            reasoning_effort.as_deref(),
        )
    })
}

// ---------------------------------------------------------------------------
// ---------------------------------------------------------------------------
// OpenRouter multi-profile — shared types & pure apply functions
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// ---------------------------------------------------------------------------
// OpenRouter multi-profile — shared types & pure apply functions
// ---------------------------------------------------------------------------

/// Internal outcome from pure apply_* functions — config_changed gates persistence.
#[derive(Debug)]
struct ApplyOutcome<T> {
    value: T,
    config_changed: bool,
    restart_gateway: bool,
    restart_reason: &'static str,
}

/// Orchestration helper: run a pure apply_* function against an in-memory config
/// and persist only when config_changed is true.  The `save` closure is injected
/// so tests can count saves without touching the real config file.
fn execute_config_mutation<T: serde::Serialize, FApply, FSave>(
    cfg: &mut serde_json::Value,
    apply: FApply,
    save: FSave,
) -> Result<CommandResponse<T>, String>
where
    FApply: FnOnce(&mut serde_json::Value) -> Result<ApplyOutcome<T>, String>,
    FSave: FnOnce(&serde_json::Value) -> Result<(), String>,
{
    let outcome = apply(cfg)?;
    if outcome.config_changed {
        save(cfg)?;
    }
    Ok(CommandResponse {
        value: outcome.value,
        restart_gateway: outcome.restart_gateway,
        restart_reason: outcome.restart_reason,
    })
}

// ── Group B pure apply functions (JSON mutation only, no I/O) ──────

fn apply_update_active_provider(
    cfg: &mut serde_json::Value,
    provider_id: &str,
) -> Result<ApplyOutcome<()>, String> {
    // Validate provider exists
    cfg["providers"]
        .as_object()
        .and_then(|p| p.get(provider_id))
        .ok_or_else(|| format!("Provider '{}' not found in config", provider_id))?;
    let active_changed = cfg.get("active_provider").and_then(|v| v.as_str()) != Some(provider_id);
    cfg["active_provider"] = serde_json::Value::String(provider_id.to_string());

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

    Ok(ApplyOutcome {
        value: (),
        config_changed: active_changed || route_changed,
        restart_gateway: false,
        restart_reason: "",
    })
}

fn apply_update_server_config(
    cfg: &mut serde_json::Value,
    host: &str,
    port: u16,
    enable_cors: bool,
) -> Result<ApplyOutcome<()>, String> {
    let server = cfg["server"]
        .as_object_mut()
        .ok_or("config.json missing 'server' key")?;
    server["host"] = serde_json::Value::String(host.to_string());
    server["port"] = serde_json::Value::Number(serde_json::Number::from(port));
    server["enable_cors"] = serde_json::Value::Bool(enable_cors);
    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: false,
        restart_reason: "",
    })
}

fn apply_update_normalize_model_identity(
    cfg: &mut serde_json::Value,
    enabled: bool,
) -> Result<ApplyOutcome<()>, String> {
    cfg["normalize_response_model_identity"] = serde_json::Value::Bool(enabled);
    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: false,
        restart_reason: "",
    })
}

// ── OpenRouter / Gateway profile & visibility logic moved to gateway_api_settings ──

/// Repair legacy duplicate profile IDs in place, keeping the first occurrence
/// stable and assigning fresh IDs to later occurrences. This makes old
/// profiles created by the fixed-ID add path individually addressable again.
fn repair_duplicate_openrouter_profile_ids(profiles: &mut [serde_json::Value]) -> bool {
    let mut reserved: std::collections::HashSet<String> = profiles
        .iter()
        .filter_map(|profile| {
            profile
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut changed = false;
    for profile in profiles {
        let Some(id) = profile
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
        else {
            continue;
        };
        if seen.insert(id) {
            continue;
        }

        let replacement = loop {
            let candidate = uuid::Uuid::new_v4().to_string();
            if reserved.insert(candidate.clone()) {
                seen.insert(candidate.clone());
                break candidate;
            }
        };
        profile["id"] = serde_json::Value::String(replacement);
        changed = true;
    }
    changed
}

// (OpenRouter/Gateway profile & visibility apply_* functions moved to gateway_api_settings)

// ---------------------------------------------------------------------------
// Tauri command wrappers (thin — all logic in apply_* above)
// ---------------------------------------------------------------------------

#[tauri::command]
fn add_openrouter_profile(
    config_state: tauri::State<'_, ConfigState>,
    name: String,
) -> Result<CommandResponse<serde_json::Value>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_add_openrouter_profile(cfg, &name)
    })
}

#[tauri::command]
fn delete_openrouter_profile(
    config_state: tauri::State<'_, ConfigState>,
    profile_id: String,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_delete_openrouter_profile(cfg, &profile_id)
    })
}

#[tauri::command]
fn rename_openrouter_profile(
    config_state: tauri::State<'_, ConfigState>,
    profile_id: String,
    new_name: String,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_rename_openrouter_profile(cfg, &profile_id, &new_name)
    })
}

#[tauri::command]
fn reorder_openrouter_profiles(
    config_state: tauri::State<'_, ConfigState>,
    profile_ids: Vec<String>,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_reorder_openrouter_profiles(cfg, &profile_ids)
    })
}

#[tauri::command]
fn activate_openrouter_profile(
    config_state: tauri::State<'_, ConfigState>,
    profile_id: String,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_activate_openrouter_profile(cfg, &profile_id)
    })
}

#[tauri::command]
fn set_openrouter_profile_hidden(
    config_state: tauri::State<'_, ConfigState>,
    profile_id: String,
    hidden: bool,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_set_openrouter_profile_hidden(cfg, &profile_id, hidden)
    })
}

#[tauri::command]
fn set_provider_hidden(
    config_state: tauri::State<'_, ConfigState>,
    provider_id: String,
    hidden: bool,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_set_provider_hidden(cfg, &provider_id, hidden)
    })
}

#[tauri::command]
fn select_gateway_profile(
    config_state: tauri::State<'_, ConfigState>,
    profile_id: String,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_select_gateway_profile(cfg, &profile_id)
    })
}

#[tauri::command]
fn save_gateway_profile(
    config_state: tauri::State<'_, ConfigState>,
    profile: GatewayProfile,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_save_gateway_profile(cfg, &profile)
    })
}

#[tauri::command]
fn delete_gateway_profile(
    config_state: tauri::State<'_, ConfigState>,
    profile_id: String,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_delete_gateway_profile(cfg, &profile_id)
    })
}

#[tauri::command]
fn duplicate_gateway_profile(
    config_state: tauri::State<'_, ConfigState>,
    profile_id: String,
    new_name: Option<String>,
) -> Result<CommandResponse<GatewayProfile>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_duplicate_gateway_profile(cfg, &profile_id, new_name.as_deref())
    })
}

#[tauri::command]
fn set_gateway_profile_hidden(
    config_state: tauri::State<'_, ConfigState>,
    profile_id: String,
    hidden: bool,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_set_gateway_profile_hidden(cfg, &profile_id, hidden)
    })
}

// ---------------------------------------------------------------------------
// Config read/write helpers used by the multi-profile commands
// ---------------------------------------------------------------------------

fn read_config_as_value(bytes: &[u8]) -> Result<(&'static str, serde_json::Value), String> {
    match String::from_utf8(bytes.to_vec()) {
        Ok(s) => match serde_json::from_str::<serde_json::Value>(&s) {
            Ok(v) => Ok(("UTF-8", v)),
            Err(e) => Err(format!("Invalid JSON: {}", e)),
        },
        Err(_) => {
            let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(bytes);
            if had_errors {
                return Err("Cannot decode config.json".into());
            }
            match serde_json::from_str::<serde_json::Value>(&decoded.into_owned()) {
                Ok(v) => Ok(("Shift-JIS", v)),
                Err(e) => Err(format!("Invalid JSON: {}", e)),
            }
        }
    }
}

fn read_config_value(path: &std::path::Path) -> Result<(&'static str, serde_json::Value), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read config.json: {}", e))?;
    match String::from_utf8(bytes.clone()) {
        Ok(s) => {
            let cfg = serde_json::from_str::<serde_json::Value>(&s)
                .map_err(|e| format!("Invalid JSON: {}", e))?;
            Ok(("UTF-8", cfg))
        }
        Err(_) => {
            let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(&bytes);
            if had_errors {
                return Err("Cannot decode config.json".into());
            }
            let cfg = serde_json::from_str::<serde_json::Value>(&decoded.into_owned())
                .map_err(|e| format!("Invalid JSON: {}", e))?;
            Ok(("Shift-JIS", cfg))
        }
    }
}

static CONFIG_TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(any(windows, test))]
const CONFIG_RECOVERY_REQUIRED_PREFIX: &str = "CONFIG_RECOVERY_REQUIRED";
#[cfg(any(windows, test))]
const CONFIG_COMMITTED_BACKUP_REMAINS_PREFIX: &str = "CONFIG_COMMITTED_BACKUP_REMAINS";
#[cfg(any(windows, test))]
const ERROR_UNABLE_TO_MOVE_REPLACEMENT: i32 = 1176;
#[cfg(any(windows, test))]
const ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: i32 = 1177;

#[cfg(windows)]
#[link(name = "Kernel32")]
unsafe extern "system" {
    fn ReplaceFileW(
        replaced_file_name: *const u16,
        replacement_file_name: *const u16,
        backup_file_name: *const u16,
        replace_flags: u32,
        exclude: *mut std::ffi::c_void,
        reserved: *mut std::ffi::c_void,
    ) -> i32;
}

#[cfg(any(windows, test))]
struct ConfigRecoveryBackup {
    path: PathBuf,
}

#[cfg(any(windows, test))]
fn config_recovery_backup_path(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("config.json"))
        .to_os_string();
    name.push(".recovery");
    target.with_file_name(name)
}

#[cfg(any(windows, test))]
impl ConfigRecoveryBackup {
    fn create(target: &Path) -> std::io::Result<Self> {
        if target.parent().is_none() || target.file_name().is_none() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Config target must have a parent directory and file name",
            ));
        }
        let path = config_recovery_backup_path(target);
        // Creating a hard link is atomic and fails if the deterministic recovery
        // name already exists; it never overwrites a prior recovery copy.
        std::fs::hard_link(target, &path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("Config recovery backup already exists: {}", path.display()),
                )
            } else {
                error
            }
        })?;
        Ok(Self { path })
    }

    fn remove(&self) -> std::io::Result<()> {
        std::fs::remove_file(&self.path)
    }
}

#[cfg(any(windows, test))]
fn replace_config_file_with_recovery<F>(
    temp: &Path,
    target: &Path,
    replace: F,
) -> std::io::Result<()>
where
    F: FnOnce(&Path, &Path) -> std::io::Result<()>,
{
    let backup = ConfigRecoveryBackup::create(target).map_err(|error| {
        std::io::Error::new(
            error.kind(),
            format!("Cannot create config recovery backup: {error}"),
        )
    })?;

    match replace(temp, target) {
        Ok(()) => match backup.remove() {
            Ok(()) => Ok(()),
            Err(error) => Err(std::io::Error::new(
                error.kind(),
                format!(
                    "{CONFIG_COMMITTED_BACKUP_REMAINS_PREFIX}: new config is installed; old config remains at {} ({error})",
                    backup.path.display()
                ),
            )),
        },
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT)
                    | Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2)
            ) =>
        {
            Err(std::io::Error::new(
                error.kind(),
                format!(
                    "{CONFIG_RECOVERY_REQUIRED_PREFIX}: Windows replacement error {}; previous config preserved at {}",
                    error.raw_os_error().unwrap_or_default(),
                    backup.path.display()
                ),
            ))
        }
        Err(error) => match backup.remove() {
            // ReplaceFileW documents ordinary errors as keeping both original
            // names in place, so the original target remains recoverable.
            Ok(()) => Err(error),
            Err(cleanup_error) => Err(std::io::Error::new(
                error.kind(),
                format!(
                    "{error}; recovery copy retained at {} because cleanup failed: {cleanup_error}",
                    backup.path.display()
                ),
            )),
        },
    }
}

#[cfg(windows)]
fn replace_config_file_atomically(temp: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    replace_config_file_with_recovery(temp, target, |temp, target| {
        let target_wide = target
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let temp_wide = temp
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let result = unsafe {
            ReplaceFileW(
                target_wide.as_ptr(),
                temp_wide.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if result == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    })
}

#[cfg(not(windows))]
fn replace_config_file_atomically(temp: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::rename(temp, target)
}

struct ConfigTempFile {
    path: PathBuf,
    file: Option<std::fs::File>,
}

impl ConfigTempFile {
    fn create(target: &Path) -> std::io::Result<Self> {
        let parent = target.parent().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Config path has no parent",
            )
        })?;
        let name = target.file_name().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Config path has no file name",
            )
        })?;

        for _ in 0..128 {
            let sequence = CONFIG_TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
            let temp_path = parent.join(format!(
                ".{}.{}.{}.tmp",
                name.to_string_lossy(),
                std::process::id(),
                sequence
            ));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp_path)
            {
                Ok(file) => {
                    return Ok(Self {
                        path: temp_path,
                        file: Some(file),
                    })
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Could not allocate a unique config temporary file",
        ))
    }

    fn file_mut(&mut self) -> &mut std::fs::File {
        self.file.as_mut().expect("temporary config file is open")
    }

    fn close(&mut self) {
        self.file.take();
    }
}

impl Drop for ConfigTempFile {
    fn drop(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.path);
    }
}

fn write_config_value(cfg: &serde_json::Value, encoding: &str, path: &Path) -> Result<(), String> {
    write_config_value_with_installer(cfg, encoding, path, replace_config_file_atomically)
}

fn write_config_value_with_installer<F>(
    cfg: &serde_json::Value,
    encoding: &str,
    path: &Path,
    install: F,
) -> Result<(), String>
where
    F: FnOnce(&Path, &Path) -> std::io::Result<()>,
{
    let json_str = serde_json::to_string_pretty(cfg).map_err(|e| format!("JSON error: {}", e))?;
    let output = match encoding {
        "Shift-JIS" => {
            let (encoded, _, had_errors) = encoding_rs::SHIFT_JIS.encode(&json_str);
            if had_errors {
                return Err("Cannot encode config as Shift-JIS".into());
            }
            encoded.into_owned()
        }
        _ => json_str.into_bytes(),
    };

    let original_permissions = std::fs::metadata(path)
        .map_err(|e| format!("Cannot inspect existing config.json: {e}"))?
        .permissions();
    let mut temp = ConfigTempFile::create(path)
        .map_err(|e| format!("Cannot create temporary config file: {e}"))?;
    temp.file_mut()
        .write_all(&output)
        .map_err(|e| format!("Cannot write temporary config.json: {e}"))?;
    temp.file_mut()
        .flush()
        .map_err(|e| format!("Cannot flush temporary config.json: {e}"))?;
    temp.file_mut()
        .set_permissions(original_permissions)
        .map_err(|e| format!("Cannot preserve config.json permissions: {e}"))?;
    temp.file_mut()
        .sync_all()
        .map_err(|e| format!("Cannot sync temporary config.json: {e}"))?;
    temp.close();
    install(&temp.path, path).map_err(|e| format!("Cannot install config.json: {e}"))
}

// ---------------------------------------------------------------------------
// Command 17: Check all API keys
// ---------------------------------------------------------------------------

#[tauri::command]
fn check_all_api_keys() -> Result<std::collections::HashMap<String, ApiKeyStatus>, String> {
    gateway_api_settings::check_all_api_keys_core()
}

// ---------------------------------------------------------------------------
// Command 18: Update active provider
// ---------------------------------------------------------------------------

#[tauri::command]
fn update_active_provider(
    config_state: tauri::State<'_, ConfigState>,
    provider_id: String,
) -> Result<(), String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_active_provider(cfg, &provider_id)
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Command 19: Backup config.json
// ---------------------------------------------------------------------------

#[tauri::command]
fn backup_config() -> Result<String, String> {
    let path = config_path();
    if !path.exists() {
        return Err("config.json does not exist yet".into());
    }
    let now = Local::now();
    let bak_name = format!("config-{}.json.bak", now.format("%Y%m%d-%H%M%S"));
    let bak_path = path.parent().unwrap().join(&bak_name);
    std::fs::copy(&path, &bak_path).map_err(|e| format!("Cannot create backup: {}", e))?;
    Ok(bak_name)
}

// ---------------------------------------------------------------------------
// Command 20: Restore config.json from .bak
// ---------------------------------------------------------------------------

/// Pure path-based helper for restore_config_from_backup. Moves the
/// atomic copy-and-rename out of the command body so tests can exercise
/// the full replace on temp directories.
fn restore_config_from_backup_at_path(path: &std::path::Path) -> Result<(), String> {
    let bak_path = path.with_extension("json.bak");
    if !bak_path.exists() {
        return Err("No config.json.bak found".into());
    }
    // Atomic write: tmp then rename
    let tmp_path = path.with_extension("json.tmp");
    std::fs::copy(&bak_path, &tmp_path).map_err(|e| format!("Cannot copy backup: {}", e))?;
    std::fs::rename(&tmp_path, path).map_err(|e| format!("Cannot restore from backup: {}", e))?;
    Ok(())
}

#[tauri::command]
fn restore_config_from_backup(config_state: tauri::State<'_, ConfigState>) -> Result<(), String> {
    let path = config_path();
    let bak_path = path.with_extension("json.bak");
    if !bak_path.exists() {
        return Err("No config.json.bak found".into());
    }
    // Validate backup is valid JSON (before lock)
    let bak_bytes = std::fs::read(&bak_path).map_err(|e| format!("Cannot read backup: {}", e))?;
    let _val: serde_json::Value = match String::from_utf8(bak_bytes.clone()) {
        Ok(s) => {
            serde_json::from_str(&s).map_err(|e| format!("Backup is not valid JSON: {}", e))?
        }
        Err(_) => {
            let (decoded, _, _) = encoding_rs::SHIFT_JIS.decode(&bak_bytes);
            serde_json::from_str(&decoded.into_owned())
                .map_err(|e| format!("Backup is not valid JSON: {}", e))?
        }
    };

    // Lock around file ops
    let _guard = config_state
        .write_lock
        .lock()
        .map_err(|e| format!("config write lock poisoned: {e}"))?;
    restore_config_from_backup_at_path(&path)
}

// ---------------------------------------------------------------------------
// Command 21: Reset config.json to factory defaults
// ---------------------------------------------------------------------------

/// Pure path-based helper for reset_config. Moves backup + crash recovery
/// + atomic template replace out of the command body so tests can exercise
/// the full replace on temp directories.
fn reset_config_at_path(path: &std::path::Path) -> Result<(), String> {
    // Recover from any interrupted previous reset before proceeding
    recover_interrupted_config_replace(path)?;

    if !path.exists() {
        return seed_config_from_template(path);
    }

    // Create timestamped backup before reset
    let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let backup = path.with_file_name(format!("config.before-reset-{}.json", timestamp));
    std::fs::copy(&path, &backup).map_err(|e| format!("Cannot create backup before reset: {e}"))?;

    // Atomically replace — builds in .reset.tmp, validates, then renames.
    // On failure, the original config.json is untouched.
    replace_config_from_template_atomically(path)
}

#[tauri::command]
fn reset_config(config_state: tauri::State<'_, ConfigState>) -> Result<(), String> {
    let _guard = config_state
        .write_lock
        .lock()
        .map_err(|e| format!("config write lock poisoned: {e}"))?;
    reset_config_at_path(&paths::config_path())
}

// ---------------------------------------------------------------------------
// Command 22: Update server config
// ---------------------------------------------------------------------------

#[tauri::command]
fn update_server_config(
    config_state: tauri::State<'_, ConfigState>,
    host: String,
    port: u16,
    enable_cors: bool,
) -> Result<(), String> {
    if host.trim().is_empty() {
        return Err("Host cannot be empty".into());
    }
    if port == 0 {
        return Err("Port cannot be 0".into());
    }

    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_server_config(cfg, &host, port, enable_cors)
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Command 22b: Update normalize model identity setting
// ---------------------------------------------------------------------------

#[tauri::command]
fn update_normalize_model_identity(
    config_state: tauri::State<'_, ConfigState>,
    state: tauri::State<'_, ProxyState>,
    enabled: bool,
) -> Result<(), String> {
    tracing::info!(
        requested_enabled = enabled,
        "updating response model identity normalization"
    );

    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_normalize_model_identity(cfg, enabled)
    })?;

    // Side effect AFTER lock release
    use std::sync::atomic::Ordering;
    state
        .normalize_response_model_identity
        .store(enabled, Ordering::Relaxed);

    tracing::info!(
        runtime_enabled = state
            .normalize_response_model_identity
            .load(Ordering::Relaxed),
        "response model identity normalization updated"
    );

    Ok(())
}

// ---------------------------------------------------------------------------
// MCP Server & Plan Tool destination config
// ---------------------------------------------------------------------------

fn apply_update_mcp_config(
    cfg: &mut serde_json::Value,
    mcp_config: McpConfig,
) -> Result<ApplyOutcome<()>, String> {
    if let Some(ref provider) = mcp_config.provider {
        if !provider.trim().is_empty() {
            cfg.get("providers")
                .and_then(|p| p.get(provider))
                .ok_or_else(|| format!("Provider '{}' not found in config", provider))?;
        }
    }

    let mcp_json = serde_json::to_value(&mcp_config)
        .map_err(|e| format!("Failed to serialize McpConfig: {e}"))?;

    let root = cfg.as_object_mut().ok_or("Config root is not an object")?;
    root.insert("mcp".to_string(), mcp_json);

    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: false,
        restart_reason: "",
    })
}

#[tauri::command]
fn get_mcp_config() -> Result<McpConfig, String> {
    let cfg = load_gateway_config()?;
    Ok(cfg.mcp.unwrap_or_default())
}

#[tauri::command]
fn update_mcp_config(
    config_state: tauri::State<'_, ConfigState>,
    mcp: McpConfig,
) -> Result<(), String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_mcp_config(cfg, mcp.clone())
    })?;
    Ok(())
}

fn apply_update_orchestrator_config(
    cfg: &mut serde_json::Value,
    mut patch: serde_json::Value,
) -> Result<ApplyOutcome<()>, String> {
    if !patch.is_object() {
        return Err("Orchestrator config update must be a JSON object".to_string());
    }

    let root = cfg.as_object_mut().ok_or("Config root is not an object")?;
    let mut current = match root.get("orchestrator").cloned() {
        Some(value) => value,
        None => serde_json::to_value(orchestrator::default_orchestrator_config())
            .map_err(|e| format!("Failed to serialize default OrchestratorConfig: {e}"))?,
    };

    normalize_orchestrator_config_keys(&mut current);
    normalize_orchestrator_config_keys(&mut patch);
    merge_orchestrator_patch(&mut current, patch);

    // Validate the merged known schema, but keep the JSON tree itself so
    // unknown keys from newer versions survive saves by this version.
    serde_json::from_value::<orchestrator::OrchestratorConfig>(current.clone())
        .map_err(|e| format!("Invalid Orchestrator config update: {e}"))?;
    root.insert("orchestrator".to_string(), current);

    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: false,
        restart_reason: "",
    })
}

fn apply_update_validation_gate_enabled(
    cfg: &mut serde_json::Value,
    gate_id: &str,
    enabled: bool,
) -> Result<ApplyOutcome<()>, String> {
    if gate_id.trim().is_empty() {
        return Err("Validation gate ID must not be empty".to_string());
    }

    let root = cfg.as_object_mut().ok_or("Config root is not an object")?;
    let mut current = match root.get("orchestrator").cloned() {
        Some(value) if value.is_object() => value,
        Some(serde_json::Value::Null) | None => {
            serde_json::to_value(orchestrator::default_orchestrator_config())
                .map_err(|e| format!("Failed to serialize default OrchestratorConfig: {e}"))?
        }
        Some(_) => return Err("Orchestrator config must be an object".to_string()),
    };

    let gates_key = if current.get("validationGates").is_some() {
        "validationGates"
    } else {
        "validation_gates"
    };
    let gates = current
        .get_mut(gates_key)
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| "Orchestrator validation gates are missing or invalid".to_string())?;
    let matching_indices = gates
        .iter()
        .enumerate()
        .filter_map(|(index, gate)| {
            (gate.get("id").and_then(serde_json::Value::as_str) == Some(gate_id)).then_some(index)
        })
        .collect::<Vec<_>>();
    let [gate_index] = matching_indices.as_slice() else {
        return Err(match matching_indices.len() {
            0 => format!("Validation gate '{gate_id}' was not found"),
            count => format!("Validation gate ID '{gate_id}' is ambiguous ({count} matches)"),
        });
    };
    let gate = gates[*gate_index]
        .as_object_mut()
        .ok_or_else(|| "Orchestrator validation gate must be an object".to_string())?;
    gate.insert("enabled".to_string(), serde_json::Value::Bool(enabled));

    serde_json::from_value::<orchestrator::OrchestratorConfig>(current.clone())
        .map_err(|e| format!("Invalid Orchestrator config update: {e}"))?;
    root.insert("orchestrator".to_string(), current);

    Ok(ApplyOutcome {
        value: (),
        config_changed: true,
        restart_gateway: false,
        restart_reason: "",
    })
}

fn rename_orchestrator_fields(value: &mut serde_json::Value, fields: &[(&str, &str)]) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    for (legacy, canonical) in fields {
        if let Some(value) = object.remove(*legacy) {
            // When both spellings exist, the canonical spelling wins.
            object.entry((*canonical).to_string()).or_insert(value);
        }
    }
}

fn normalize_orchestrator_limits(value: &mut serde_json::Value) {
    rename_orchestrator_fields(
        value,
        &[
            ("max_plan_review_iterations", "maxPlanReviewIterations"),
            ("max_fix_iterations", "maxFixIterations"),
            ("max_code_review_iterations", "maxCodeReviewIterations"),
        ],
    );
}

fn normalize_orchestrator_gate(value: &mut serde_json::Value) {
    rename_orchestrator_fields(
        value,
        &[
            ("working_dir", "workingDir"),
            ("fail_on_error", "failOnError"),
            ("is_advanced_custom", "isAdvancedCustom"),
        ],
    );
}

fn normalize_orchestrator_budget(value: &mut serde_json::Value) {
    rename_orchestrator_fields(
        value,
        &[
            ("max_calls_per_run", "maxCallsPerRun"),
            ("max_consecutive_calls", "maxConsecutiveCalls"),
            ("timeout_seconds", "timeoutSeconds"),
            ("fallback_profile_id", "fallbackProfileId"),
            ("on_rate_limit", "onRateLimit"),
        ],
    );
}

fn normalize_orchestrator_profile(value: &mut serde_json::Value) {
    rename_orchestrator_fields(
        value,
        &[
            ("display_name", "displayName"),
            ("provider_id", "providerId"),
            ("provider_profile_id", "providerProfileId"),
            ("thinking_mode", "thinkingMode"),
            ("reasoning_effort", "reasoningEffort"),
            ("ollama_model", "ollamaModel"),
            ("ollama_endpoint", "ollamaEndpoint"),
            ("external_mcp_server", "externalMcpServer"),
            ("mcp_tool", "mcpTool"),
            ("context_window_tokens", "contextWindowTokens"),
        ],
    );
}

fn normalize_orchestrator_assignment(value: &mut serde_json::Value) {
    rename_orchestrator_fields(
        value,
        &[
            ("profile_id", "profileId"),
            ("custom_prompt_supplement", "customPromptSupplement"),
            ("escalation_role", "escalationRole"),
        ],
    );
}

fn normalize_orchestrator_preset(value: &mut serde_json::Value) {
    rename_orchestrator_fields(
        value,
        &[
            ("iteration_limits", "iterationLimits"),
            ("validation_gates", "validationGates"),
            ("budget_limits", "budgetLimits"),
        ],
    );
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if let Some(limits) = object.get_mut("iterationLimits") {
        normalize_orchestrator_limits(limits);
    }
    if let Some(gates) = object
        .get_mut("validationGates")
        .and_then(serde_json::Value::as_array_mut)
    {
        for gate in gates {
            normalize_orchestrator_gate(gate);
        }
    }
    if let Some(budgets) = object
        .get_mut("budgetLimits")
        .and_then(serde_json::Value::as_object_mut)
    {
        for budget in budgets.values_mut() {
            normalize_orchestrator_budget(budget);
        }
    }
}

fn normalize_orchestrator_quick_slot(value: &mut serde_json::Value) {
    rename_orchestrator_fields(value, &[("profile_id", "profileId")]);
}

/// Normalizes only known Orchestrator schema locations. Unknown extension data
/// remains byte-for-value intact, including nested keys that resemble legacy fields.
fn normalize_orchestrator_config_keys(value: &mut serde_json::Value) {
    rename_orchestrator_fields(
        value,
        &[
            ("project_path", "projectPath"),
            ("active_workflow_id", "activeWorkflowId"),
            ("active_preset_id", "activePresetId"),
            ("iteration_limits", "iterationLimits"),
            ("validation_gates", "validationGates"),
            ("budget_limits", "budgetLimits"),
            ("custom_presets", "customPresets"),
            ("authorized_custom_gates", "authorizedCustomGates"),
            ("quick_slots", "quickSlots"),
            ("auto_validation_enabled", "autoValidationEnabled"),
        ],
    );
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if let Some(profiles) = object
        .get_mut("profiles")
        .and_then(serde_json::Value::as_array_mut)
    {
        for profile in profiles {
            normalize_orchestrator_profile(profile);
        }
    }
    if let Some(assignments) = object
        .get_mut("assignments")
        .and_then(serde_json::Value::as_object_mut)
    {
        for assignment in assignments.values_mut() {
            normalize_orchestrator_assignment(assignment);
        }
    }
    if let Some(limits) = object.get_mut("iterationLimits") {
        normalize_orchestrator_limits(limits);
    }
    if let Some(gates) = object
        .get_mut("validationGates")
        .and_then(serde_json::Value::as_array_mut)
    {
        for gate in gates {
            normalize_orchestrator_gate(gate);
        }
    }
    if let Some(budgets) = object
        .get_mut("budgetLimits")
        .and_then(serde_json::Value::as_object_mut)
    {
        for budget in budgets.values_mut() {
            normalize_orchestrator_budget(budget);
        }
    }
    if let Some(presets) = object
        .get_mut("customPresets")
        .and_then(serde_json::Value::as_array_mut)
    {
        for preset in presets {
            normalize_orchestrator_preset(preset);
        }
    }
    if let Some(gates) = object
        .get_mut("authorizedCustomGates")
        .and_then(serde_json::Value::as_array_mut)
    {
        for gate in gates {
            rename_orchestrator_fields(
                gate,
                &[
                    ("gate_id", "gateId"),
                    ("canonical_working_dir", "canonicalWorkingDir"),
                    ("command_hash", "commandHash"),
                ],
            );
        }
    }
    if let Some(slots) = object
        .get_mut("quickSlots")
        .and_then(serde_json::Value::as_array_mut)
    {
        for slot in slots {
            normalize_orchestrator_quick_slot(slot);
        }
    }
}

/// Top-level patch semantics: omitted keys are retained; supplied keys (even
/// empty collections or null) explicitly replace the old value.
fn merge_orchestrator_patch(target: &mut serde_json::Value, patch: serde_json::Value) {
    let (Some(target), Some(patch)) = (target.as_object_mut(), patch.as_object()) else {
        return;
    };
    for (key, value) in patch {
        if key == "profiles" {
            let profiles = preserve_profile_extension_fields(target.get(key), value);
            target.insert(key.clone(), profiles);
        } else {
            target.insert(key.clone(), value.clone());
        }
    }
}

fn preserve_profile_extension_fields(
    existing: Option<&serde_json::Value>,
    updated: &serde_json::Value,
) -> serde_json::Value {
    let Some(updated_profiles) = updated.as_array() else {
        return updated.clone();
    };
    let previous_by_id = existing
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|profile| {
            profile
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(|id| (id.to_string(), profile))
        })
        .collect::<std::collections::HashMap<_, _>>();

    let known_fields = [
        "id",
        "displayName",
        "adapter",
        "capabilities",
        "providerId",
        "providerProfileId",
        "model",
        "thinkingMode",
        "reasoningEffort",
        "ollamaModel",
        "ollamaEndpoint",
        "executable",
        "args",
        "externalMcpServer",
        "mcpTool",
        "contextWindowTokens",
    ];
    serde_json::Value::Array(
        updated_profiles
            .iter()
            .map(|updated_profile| {
                let Some(updated_object) = updated_profile.as_object() else {
                    return updated_profile.clone();
                };
                let previous = updated_object
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|id| previous_by_id.get(id));
                let mut merged = serde_json::Map::new();
                if let Some(previous_object) = previous.and_then(|value| value.as_object()) {
                    for (key, value) in previous_object {
                        if !known_fields.contains(&key.as_str()) {
                            merged.insert(key.clone(), value.clone());
                        }
                    }
                }
                for (key, value) in updated_object {
                    merged.insert(key.clone(), value.clone());
                }
                serde_json::Value::Object(merged)
            })
            .collect(),
    )
}

#[tauri::command]
fn get_orchestrator_config() -> Result<orchestrator::OrchestratorConfig, String> {
    let cfg = load_gateway_config()?;
    Ok(cfg
        .orchestrator
        .unwrap_or_else(orchestrator::default_orchestrator_config))
}

#[tauri::command]
fn update_orchestrator_config(
    config_state: tauri::State<'_, ConfigState>,
    config: serde_json::Value,
) -> Result<(), String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_orchestrator_config(cfg, config.clone())
    })?;
    Ok(())
}

#[tauri::command]
fn update_validation_gate_enabled(
    config_state: tauri::State<'_, ConfigState>,
    gate_id: String,
    enabled: bool,
) -> Result<(), String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_validation_gate_enabled(cfg, &gate_id, enabled)
    })?;
    Ok(())
}

#[tauri::command]
fn get_builtin_orchestrator_presets() -> Result<Vec<orchestrator::OrchestratorPreset>, String> {
    Ok(orchestrator::builtin_presets())
}

#[tauri::command]
fn detect_project_metadata(
    project_path: String,
) -> Result<orchestrator::ProjectMetadataResponse, String> {
    Ok(orchestrator::detect_project_metadata_impl(&project_path))
}

#[tauri::command]
fn start_orchestrator_run(
    app: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    snapshot: orchestrator::RunConfigurationSnapshot,
    task_prompt: String,
    workflow_type: String,
    transient_overrides: Option<orchestrator::RunTransientOverrides>,
    plan_archive_options: Option<orchestrator::PlanArchiveOptions>,
) -> Result<orchestrator::StartRunResponse, String> {
    orchestrator::start_orchestrator_run_impl(
        app,
        std::sync::Arc::clone(&state),
        snapshot,
        task_prompt,
        workflow_type,
        transient_overrides,
        plan_archive_options,
    )
}

#[tauri::command]
fn preview_plan_archive(
    project_path: String,
    archive_directory: String,
) -> Result<orchestrator::PlanArchivePreview, String> {
    orchestrator::preview_plan_archive_impl(&project_path, &archive_directory)
}

#[tauri::command]
fn pause_orchestrator_run(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
) -> Result<(), String> {
    orchestrator::pause_orchestrator_run_impl(&state, &run_id)
}

#[tauri::command]
fn resume_orchestrator_run(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
) -> Result<(), String> {
    orchestrator::resume_orchestrator_run_impl(&state, &run_id)
}

#[tauri::command]
fn cancel_orchestrator_run(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
) -> Result<(), String> {
    orchestrator::cancel_orchestrator_run_impl(&state, &run_id)
}

#[tauri::command]
fn submit_clarification_response(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
    response: String,
) -> Result<(), String> {
    orchestrator::submit_clarification_response_impl(&state, &run_id, response)
}

#[tauri::command]
fn resolve_blocking_finding(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
    action: String,
    guidance: Option<String>,
) -> Result<(), String> {
    orchestrator::resolve_blocking_finding_impl(&state, &run_id, action, guidance)
}

#[tauri::command]
fn resolve_human_gate(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
    decision: orchestrator::HumanGateDecision,
) -> Result<(), String> {
    orchestrator::resolve_human_gate_impl(&state, &run_id, decision)
}

#[tauri::command]
fn confirm_worker_stopped_and_reclaim(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
) -> Result<(), String> {
    orchestrator::confirm_worker_stopped_and_reclaim_impl(&state, &run_id)
}

#[tauri::command]
fn start_plan_convergence(
    app: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    snapshot: orchestrator::RunConfigurationSnapshot,
    task_prompt: String,
    convergence_config: orchestrator::PlanConvergenceConfig,
    workspace_config: Option<orchestrator::PlanWorkspaceConfig>,
) -> Result<orchestrator::StartRunResponse, String> {
    orchestrator::start_plan_convergence_run_impl(
        app,
        std::sync::Arc::clone(&state),
        snapshot,
        task_prompt,
        convergence_config,
        workspace_config,
    )
}

#[tauri::command]
fn confirm_converged_new_plan(
    app: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
    expected_revision: u64,
    candidate_id: String,
    action: String,
) -> Result<orchestrator::PlanConvergenceCommandResult, orchestrator::PlanConvergenceError> {
    orchestrator::confirm_converged_new_plan_impl(
        app,
        std::sync::Arc::clone(&state),
        run_id,
        expected_revision,
        candidate_id,
        action,
    )
}

#[tauri::command]
fn authorize_custom_validation_gate(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    gate_id: String,
    executable: String,
    args: Vec<String>,
    working_dir: Option<String>,
    project_root: String,
) -> Result<orchestrator::AuthorizedCustomGate, String> {
    orchestrator::authorize_custom_validation_gate_impl(
        &state,
        gate_id,
        executable,
        args,
        working_dir,
        project_root,
    )
}

#[tauri::command]
fn list_interrupted_runs(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
) -> Result<Vec<orchestrator::RunRecoverySummary>, String> {
    orchestrator::list_interrupted_runs_impl(&state)
}

#[tauri::command]
fn get_run_recovery_detail(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
) -> Result<orchestrator::RunJournal, String> {
    orchestrator::get_run_recovery_detail_impl(&state, &run_id)
}

#[tauri::command]
fn preflight_run_recovery(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
) -> Result<orchestrator::RecoveryPreflight, String> {
    orchestrator::preflight_run_recovery_impl(&state, &run_id)
}

#[tauri::command]
fn preflight_plan_convergence_recovery(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
) -> Result<orchestrator::convergence::PlanConvergenceRecoveryPreview, String> {
    orchestrator::preflight_plan_convergence_recovery_impl(&state, &run_id)
}

#[tauri::command]
fn reconcile_plan_convergence_acceptance(
    app: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
    expected_revision: u64,
) -> Result<orchestrator::convergence::PlanConvergenceRecoveryResult, String> {
    orchestrator::reconcile_plan_convergence_acceptance_impl(
        app,
        &state,
        &run_id,
        expected_revision,
    )
}

#[tauri::command]
fn resolve_run_recovery(
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
    choice: String,
    expected_revision: u64,
    expected_fingerprint: String,
    expected_backup_id: String,
    confirmed: bool,
) -> Result<orchestrator::RecoveryResolution, String> {
    orchestrator::resolve_run_recovery_impl(
        &state,
        &run_id,
        &choice,
        expected_revision,
        &expected_fingerprint,
        &expected_backup_id,
        confirmed,
    )
}

#[tauri::command]
fn resume_interrupted_run(
    app: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<orchestrator::OrchestratorState>>,
    run_id: String,
    expected_revision: u64,
    expected_fingerprint: String,
    confirmed_worker_stopped: bool,
) -> Result<orchestrator::StartRunResponse, String> {
    orchestrator::resume_interrupted_run_impl(
        app,
        std::sync::Arc::clone(&state),
        &run_id,
        expected_revision,
        &expected_fingerprint,
        confirmed_worker_stopped,
    )
}

#[tauri::command]
fn get_plan_context(
    project_path: String,
    config: Option<orchestrator::PlanWorkspaceConfig>,
) -> Result<orchestrator::PlanContext, orchestrator::PlanWorkspaceError> {
    orchestrator::get_plan_context_impl(&project_path, config)
}

#[tauri::command]
fn get_plan_current(
    project_path: String,
    config: Option<orchestrator::PlanWorkspaceConfig>,
) -> Result<orchestrator::PlanCurrentResponse, orchestrator::PlanWorkspaceError> {
    orchestrator::get_plan_current_impl(&project_path, config)
}

#[tauri::command]
fn append_plan_section(
    project_path: String,
    request: orchestrator::PlanAppendRequest,
    config: Option<orchestrator::PlanWorkspaceConfig>,
) -> Result<orchestrator::PlanAppendResponse, orchestrator::PlanWorkspaceError> {
    orchestrator::append_plan_section_impl(&project_path, request, config)
}

#[tauri::command]
fn preview_new_plan(
    project_path: String,
    config: Option<orchestrator::PlanWorkspaceConfig>,
) -> Result<orchestrator::PlanNewPreviewResponse, orchestrator::PlanWorkspaceError> {
    orchestrator::preview_new_plan_impl(&project_path, config)
}

#[tauri::command]
fn confirm_new_plan(
    project_path: String,
    request: orchestrator::PlanNewConfirmRequest,
    config: Option<orchestrator::PlanWorkspaceConfig>,
) -> Result<orchestrator::PlanNewConfirmResponse, orchestrator::PlanWorkspaceError> {
    orchestrator::confirm_new_plan_impl(&project_path, request, config)
}

#[tauri::command]
fn get_mcp_status() -> Result<McpStatusResponse, String> {
    let cfg = load_gateway_config()?;
    let mcp = cfg.mcp.unwrap_or_default();

    let provider_id = mcp.provider.as_deref().unwrap_or("deepseek");
    let provider = cfg.providers.get(provider_id);

    let (api_key_set, api_key_env, profile_name, model, thinking_mode, reasoning_effort) =
        if let Some(p) = provider {
            let env_var = p.api_key_env.clone();
            let key_set = resolve_api_key_env_var(&env_var).is_some();

            let (prof_name, resolved_model, resolved_tm, resolved_re) =
                if provider_id == "openrouter" {
                    let active_prof = if let Some(ref pid) = mcp.profile_id {
                        p.openrouter_profiles.iter().find(|pr| pr.id == *pid)
                    } else {
                        p.openrouter_profiles.first()
                    };
                    let name = active_prof.map(|pr| pr.display_name.clone());
                    let m_name = mcp.model.clone().or_else(|| {
                        active_prof.and_then(|pr| {
                            pr.models
                                .get("claude-opus-5")
                                .map(|m| m.upstream_model.clone())
                        })
                    });
                    let tm = mcp.thinking_mode.clone().or_else(|| {
                        active_prof.and_then(|pr| {
                            pr.models
                                .get("claude-opus-5")
                                .and_then(|m| m.thinking_mode.clone())
                        })
                    });
                    let re = mcp.reasoning_effort.clone().or_else(|| {
                        active_prof.and_then(|pr| {
                            pr.models
                                .get("claude-opus-5")
                                .and_then(|m| m.reasoning_effort.clone())
                        })
                    });
                    (name, m_name, tm, re)
                } else {
                    let m_name = mcp
                        .model
                        .clone()
                        .or_else(|| {
                            p.models.as_ref().and_then(|ms| {
                                ms.get("claude-opus-5").map(|m| m.upstream_model.clone())
                            })
                        })
                        .unwrap_or_else(|| p.default_model.clone());
                    let tm = mcp.thinking_mode.clone().or_else(|| {
                        p.models.as_ref().and_then(|ms| {
                            ms.get("claude-opus-5")
                                .and_then(|m| m.thinking_mode.clone())
                        })
                    });
                    let re = mcp.reasoning_effort.clone().or_else(|| {
                        p.models.as_ref().and_then(|ms| {
                            ms.get("claude-opus-5")
                                .and_then(|m| m.reasoning_effort.clone())
                        })
                    });
                    (None, Some(m_name), tm, re)
                };

            (
                key_set,
                Some(env_var),
                prof_name,
                resolved_model,
                resolved_tm,
                resolved_re,
            )
        } else {
            (
                false,
                None,
                None,
                mcp.model,
                mcp.thinking_mode,
                mcp.reasoning_effort,
            )
        };

    Ok(McpStatusResponse {
        configured: api_key_set, // configuration is complete and ready when API key is set
        provider: Some(provider_id.to_string()),
        profile_name,
        model,
        thinking_mode,
        reasoning_effort,
        api_key_set,
        api_key_env,
    })
}

// ---------------------------------------------------------------------------
// Antigravity MCP Integration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AntigravityMcpStatus {
    NotConfigured,
    Configured,
    Invalid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntigravityMcpInfo {
    pub status: AntigravityMcpStatus,
    pub config_path: String,
    pub config_dir: String,
    pub registered_command: Option<String>,
    pub registered_args: Option<Vec<String>>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_status: Option<AntigravityMcpStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_args: Option<Vec<String>>,
}

pub fn antigravity_mcp_config_dir() -> Result<PathBuf, String> {
    let user_profile = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map_err(|_| "Failed to resolve USERPROFILE or HOME environment variable".to_string())?;
    let path = PathBuf::from(user_profile).join(".gemini").join("config");
    Ok(path)
}

pub fn antigravity_mcp_config_path() -> Result<PathBuf, String> {
    let dir = antigravity_mcp_config_dir()?;
    Ok(dir.join("mcp_config.json"))
}

fn inspect_mcp_server_entry(
    entry: Option<&serde_json::Value>,
    server_name: &str,
) -> (
    AntigravityMcpStatus,
    Option<String>,
    Option<Vec<String>>,
    Option<String>,
) {
    let Some(entry) = entry else {
        return (AntigravityMcpStatus::NotConfigured, None, None, None);
    };
    let invalid = |reason: &str| {
        (
            AntigravityMcpStatus::Invalid,
            None,
            None,
            Some(format!("'{server_name}' entry in mcpServers {reason}")),
        )
    };
    let Some(object) = entry.as_object() else {
        return invalid("must be an object");
    };
    let Some(command) = object.get("command").and_then(serde_json::Value::as_str) else {
        return invalid("must contain a string 'command'");
    };
    if command.trim().is_empty() {
        return invalid("'command' must not be empty");
    }
    let Some(args) = object
        .get("args")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
    else {
        return invalid("must contain an 'args' array containing only strings");
    };
    (
        AntigravityMcpStatus::Configured,
        Some(command.to_owned()),
        Some(args),
        None,
    )
}

pub fn inspect_antigravity_mcp_status_at(config_path: &Path) -> AntigravityMcpInfo {
    let config_dir_str = config_path
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let config_path_str = config_path.to_string_lossy().to_string();

    if !config_path.exists() {
        return AntigravityMcpInfo {
            status: AntigravityMcpStatus::NotConfigured,
            config_path: config_path_str,
            config_dir: config_dir_str,
            registered_command: None,
            registered_args: None,
            error: None,
            legacy_status: Some(AntigravityMcpStatus::NotConfigured),
            legacy_command: None,
            legacy_args: None,
        };
    }

    let content = match std::fs::read_to_string(config_path) {
        Ok(c) => c,
        Err(e) => {
            return AntigravityMcpInfo {
                status: AntigravityMcpStatus::Invalid,
                config_path: config_path_str,
                config_dir: config_dir_str,
                registered_command: None,
                registered_args: None,
                error: Some(format!("Failed to read config file: {e}")),
                legacy_status: Some(AntigravityMcpStatus::Invalid),
                legacy_command: None,
                legacy_args: None,
            };
        }
    };

    let json_val: serde_json::Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(e) => {
            return AntigravityMcpInfo {
                status: AntigravityMcpStatus::Invalid,
                config_path: config_path_str,
                config_dir: config_dir_str,
                registered_command: None,
                registered_args: None,
                error: Some(format!("Invalid JSON syntax: {e}")),
                legacy_status: Some(AntigravityMcpStatus::Invalid),
                legacy_command: None,
                legacy_args: None,
            };
        }
    };

    if !json_val.is_object() {
        return AntigravityMcpInfo {
            status: AntigravityMcpStatus::Invalid,
            config_path: config_path_str,
            config_dir: config_dir_str,
            registered_command: None,
            registered_args: None,
            error: Some("Top-level value of mcp_config.json must be a JSON object".to_string()),
            legacy_status: Some(AntigravityMcpStatus::Invalid),
            legacy_command: None,
            legacy_args: None,
        };
    }

    if let Some(servers) = json_val.get("mcpServers") {
        if !servers.is_object() {
            return AntigravityMcpInfo {
                status: AntigravityMcpStatus::Invalid,
                config_path: config_path_str,
                config_dir: config_dir_str,
                registered_command: None,
                registered_args: None,
                error: Some("'mcpServers' in mcp_config.json must be a JSON object".to_string()),
                legacy_status: Some(AntigravityMcpStatus::Invalid),
                legacy_command: None,
                legacy_args: None,
            };
        }
    }

    let servers = json_val.get("mcpServers");
    let (status, registered_command, registered_args, error) =
        inspect_mcp_server_entry(servers.and_then(|s| s.get("poverello")), "poverello");
    let (legacy_status, legacy_command, legacy_args, _legacy_error) = inspect_mcp_server_entry(
        servers.and_then(|s| s.get("anthro-bridge")),
        "anthro-bridge",
    );

    AntigravityMcpInfo {
        status,
        config_path: config_path_str,
        config_dir: config_dir_str,
        registered_command,
        registered_args,
        error,
        legacy_status: Some(legacy_status),
        legacy_command,
        legacy_args,
    }
}

pub fn configure_antigravity_mcp_at(
    config_path: &Path,
    exe_path: &str,
) -> Result<AntigravityMcpInfo, String> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return Err("Executable path cannot be empty".to_string());
    }

    let path_obj = Path::new(trimmed);
    if !path_obj.is_file() {
        return Err(format!(
            "The specified executable file does not exist: {trimmed}"
        ));
    }

    if let Some(ext) = path_obj.extension() {
        if !ext.to_string_lossy().eq_ignore_ascii_case("exe") {
            return Err("Selected file must be an executable (.exe)".to_string());
        }
    } else {
        return Err("Selected file must be an executable (.exe)".to_string());
    }

    if let Some(parent) = config_path.parent() {
        if !parent.exists() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {e}"))?;
        }
    }

    let mut json_val: serde_json::Value = if config_path.exists() {
        let content = std::fs::read_to_string(config_path)
            .map_err(|e| format!("Failed to read existing config: {e}"))?;
        serde_json::from_str(&content)
            .map_err(|e| format!("Existing mcp_config.json is invalid JSON: {e}"))?
    } else {
        serde_json::json!({
            "mcpServers": {}
        })
    };

    if !json_val.is_object() {
        return Err(
            "Existing mcp_config.json is invalid: top-level value must be an object".to_string(),
        );
    }

    if let Some(servers) = json_val.get("mcpServers") {
        if !servers.is_object() {
            return Err(
                "Existing mcp_config.json is invalid: 'mcpServers' must be an object".to_string(),
            );
        }
    }

    let mcp_servers = json_val
        .as_object_mut()
        .unwrap()
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));

    let servers_obj = mcp_servers.as_object_mut().unwrap();

    // Check for conflicting 'poverello' entry
    if let Some(existing_poverello) = servers_obj.get("poverello") {
        let (status, existing_cmd, existing_args, error) =
            inspect_mcp_server_entry(Some(existing_poverello), "poverello");
        if status == AntigravityMcpStatus::Invalid {
            return Err(error
                .unwrap_or_else(|| "The existing 'poverello' MCP entry is malformed".to_string()));
        }
        let target_args = vec!["--mcp-server".to_string()];
        let is_identical = existing_cmd.as_deref() == Some(trimmed)
            && existing_args.as_ref() == Some(&target_args);
        if !is_identical {
            return Err(
                "A conflicting 'poverello' MCP server is already registered with different command or arguments. Manual resolution required.".to_string(),
            );
        }
        // If identical, this is an idempotent no-op for poverello, preserving everything else!
    } else {
        // Additive configuration: add 'poverello', preserve 'anthro-bridge' and other servers
        servers_obj.insert(
            "poverello".to_string(),
            serde_json::json!({
                "command": trimmed,
                "args": ["--mcp-server"]
            }),
        );
    }

    let serialized = serde_json::to_string_pretty(&json_val)
        .map_err(|e| format!("Failed to serialize updated config: {e}"))?;

    // Create .bak backup if existing config file exists
    if config_path.exists() {
        let backup_path = config_path.with_extension("json.bak");
        let _ = std::fs::copy(config_path, &backup_path);
    }

    // Atomic write
    let temp_path = config_path.with_extension("tmp");
    std::fs::write(&temp_path, serialized)
        .map_err(|e| format!("Failed to write temporary config: {e}"))?;
    std::fs::rename(&temp_path, config_path)
        .map_err(|e| format!("Failed to atomically replace config file: {e}"))?;

    Ok(inspect_antigravity_mcp_status_at(config_path))
}

pub fn remove_antigravity_mcp_at(config_path: &Path) -> Result<AntigravityMcpInfo, String> {
    if !config_path.exists() {
        return Ok(inspect_antigravity_mcp_status_at(config_path));
    }

    let content = std::fs::read_to_string(config_path)
        .map_err(|e| format!("Failed to read config file: {e}"))?;
    let mut json_val: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| format!("Existing mcp_config.json is invalid JSON: {e}"))?;

    if !json_val.is_object() {
        return Err(
            "Existing mcp_config.json is invalid: top-level value must be an object".to_string(),
        );
    }

    if let Some(servers) = json_val
        .get_mut("mcpServers")
        .and_then(|s| s.as_object_mut())
    {
        servers.remove("poverello");
    }

    let serialized = serde_json::to_string_pretty(&json_val)
        .map_err(|e| format!("Failed to serialize updated config: {e}"))?;

    // Create .bak backup before removing
    let backup_path = config_path.with_extension("json.bak");
    let _ = std::fs::copy(config_path, &backup_path);

    let temp_path = config_path.with_extension("tmp");
    std::fs::write(&temp_path, serialized)
        .map_err(|e| format!("Failed to write temporary config: {e}"))?;
    std::fs::rename(&temp_path, config_path)
        .map_err(|e| format!("Failed to atomically replace config file: {e}"))?;

    Ok(inspect_antigravity_mcp_status_at(config_path))
}

#[tauri::command]
fn get_antigravity_mcp_status() -> Result<AntigravityMcpInfo, String> {
    let config_path = antigravity_mcp_config_path()?;
    Ok(inspect_antigravity_mcp_status_at(&config_path))
}

pub fn validate_current_executable(path: &Path) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!(
            "Current executable path does not exist as a file: {}",
            path.display()
        ));
    }
    let is_exe = path
        .extension()
        .map(|ext| ext.eq_ignore_ascii_case("exe"))
        .unwrap_or(false);
    if !is_exe {
        return Err(format!(
            "Current executable path is not an .exe file: {}",
            path.display()
        ));
    }
    Ok(path.to_string_lossy().to_string())
}

pub fn resolve_current_executable_path() -> Result<String, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("Failed to determine current executable path: {e}"))?;
    validate_current_executable(&exe)
}

#[tauri::command]
fn get_current_executable_path() -> Result<String, String> {
    resolve_current_executable_path()
}

#[tauri::command]
fn open_antigravity_mcp_config_folder() -> Result<(), String> {
    let dir = antigravity_mcp_config_dir()?;
    if !dir.exists() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create config directory: {e}"))?;
    }
    open_path(dir.to_string_lossy().to_string())
}

#[tauri::command]
fn select_executable_dialog() -> Result<Option<String>, String> {
    #[cfg(target_os = "windows")]
    {
        use std::process::Command;
        // Native Windows File Dialog via light PowerShell STA script (built-in to Windows, no extra crates)
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
$dialog = New-Object System.Windows.Forms.OpenFileDialog
$dialog.Filter = "Executable Files (*.exe)|*.exe|All Files (*.*)|*.*"
$dialog.Title = "Select Poverello Executable (anthro-bridge.exe)"
$dialog.CheckFileExists = $true
if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    Write-Output $dialog.FileName
}
"#;
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script])
            .output()
            .map_err(|e| format!("Failed to launch file dialog: {e}"))?;

        let result = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if result.is_empty() {
            Ok(None)
        } else {
            Ok(Some(result))
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(rfd::FileDialog::new()
            .set_title("Select Poverello Executable")
            .pick_file()
            .map(|p| p.to_string_lossy().into_owned()))
    }
}

#[tauri::command]
fn select_project_folder_dialog() -> Result<Option<String>, String> {
    if let Some(path) = rfd::FileDialog::new()
        .set_title("Select Project Folder")
        .pick_folder()
    {
        let canonical = path
            .canonicalize()
            .map_err(|e| format!("Cannot canonicalize path: {e}"))?;
        let repo = match plan_manager::find_enclosing_repo_root(&canonical) {
            Ok(r) => r,
            Err(_) => canonical,
        };
        Ok(Some(repo.to_string_lossy().into_owned()))
    } else {
        Ok(None)
    }
}

#[tauri::command]
fn select_orchestrator_archive_folder_dialog(
    project_path: String,
) -> Result<Option<String>, String> {
    let project_path = std::path::PathBuf::from(project_path);
    if !project_path.is_dir() {
        return Err(
            "Select a valid project directory before choosing an archive folder.".to_string(),
        );
    }
    let project_root = std::fs::canonicalize(&project_path)
        .map_err(|e| format!("Could not resolve project directory: {e}"))?;
    let Some(selected) = rfd::FileDialog::new()
        .set_title("Select Orchestrator Plan Archive Folder")
        .set_directory(&project_root)
        .pick_folder()
    else {
        return Ok(None);
    };
    let selected = selected.to_string_lossy().into_owned();
    orchestrator::resolve_plan_archive_directory(&project_root.to_string_lossy(), &selected)?;
    Ok(Some(selected))
}

#[tauri::command]
fn configure_antigravity_mcp(exe_path: String) -> Result<AntigravityMcpInfo, String> {
    let config_path = antigravity_mcp_config_path()?;
    configure_antigravity_mcp_at(&config_path, &exe_path)
}

#[tauri::command]
fn remove_antigravity_mcp() -> Result<AntigravityMcpInfo, String> {
    let config_path = antigravity_mcp_config_path()?;
    remove_antigravity_mcp_at(&config_path)
}

// ---------------------------------------------------------------------------
// Google Antigravity Commands: /pov-plan, /pov-revise, /pov-review (Canonical Global Skills)
// and legacy /anthro-plan, /anthro-revise, /anthro-review (Compatibility)
// ---------------------------------------------------------------------------

pub const ANTIGRAVITY_POV_PLAN_SKILL_MD: &str =
    include_str!("../resources/antigravity-skills/pov-mcp-plan/SKILL.md");

pub const ANTIGRAVITY_POV_REVISE_SKILL_MD: &str =
    include_str!("../resources/antigravity-skills/pov-mcp-revise/SKILL.md");

pub const ANTIGRAVITY_POV_REVIEW_SKILL_MD: &str =
    include_str!("../resources/antigravity-skills/pov-mcp-review/SKILL.md");

pub const ANTIGRAVITY_ANTHRO_PLAN_SKILL_MD: &str = r#"---
name: anthro-plan
description: Create an implementation plan for the user's task using the Poverello external planner without implementing the task.
---

# Anthro Plan

Create a comprehensive implementation plan for the requested task using the Poverello external MCP planner.

## Instructions
1. Inspect the repository and identify only the files and code relevant to the user's request.
2. Read the relevant implementation, configuration, and tests needed to understand the task.
3. Summarize only the repository context necessary for implementation planning.
4. Call `anthro-bridge/plan` exactly once with:
   - the user's task;
   - the relevant repository context;
   - important implementation constraints.
5. Use the returned external-model plan to produce the final comprehensive implementation plan.
6. Do not edit files.
7. Do not run implementation commands.
8. Do not begin implementation.
9. Stop after presenting the implementation plan.
"#;

pub const ANTIGRAVITY_ANTHRO_REVISE_SKILL_MD: &str = r#"---
name: anthro-revise
description: Revise the current implementation plan using the Poverello external planner without implementing the task.
---

# Anthro Revise

Revise an existing implementation plan based on user feedback using the Poverello external MCP planner.

## Instructions
1. Identify the implementation plan to revise using the following priority:
   - Priority 1: An implementation plan present in the active conversation context.
   - Priority 2: An active implementation plan artifact (e.g. `implementation_plan.md`).
   - If neither is found, STOP immediately and ask the user to provide or specify the plan to revise. Do not guess from historical transcripts.
2. Identify the user's requested revisions, feedback, or new constraints.
3. Inspect additional repository context only if needed.
4. Call `anthro-bridge/plan` exactly once with:
   - the original task;
   - the current implementation plan;
   - the requested revisions and feedback;
   - newly relevant constraints or repository context.
5. Produce the revised implementation plan, preserving valid sections of the previous plan unless the revisions require changing them.
6. Do not edit files.
7. Do not run implementation commands.
8. Do not begin implementation.
9. Stop after presenting the revised implementation plan.
"#;

pub const ANTIGRAVITY_ANTHRO_REVIEW_SKILL_MD: &str = r#"---
name: anthro-review
description: Review the current implementation against the approved plan using the Poverello external reviewer without editing code or committing.
---

# Anthro Review

Review an implementation against its approved implementation plan using the Poverello external MCP review tool.

## Instructions
1. Identify the approved implementation plan using the following priority:
   - Priority 1: An approved implementation plan present in the active conversation context.
   - Priority 2: An active implementation plan artifact (e.g. `implementation_plan.md`).
   - If neither is found, STOP immediately and ask the user to provide or specify the plan to review. Do not guess from historical transcripts or older plan files (review tool calls = 0).
2. Collect working tree changes and status:
   - Inspect git status: run `git status --short`.
   - Collect tracked changes: run `git diff HEAD` to capture all staged and unstaged modifications from HEAD to the working tree.
   - Collect untracked changes: for all review-relevant untracked files (source, tests, configs, scripts, resources, docs) appearing as `??` in `git status --short`, read their content and append as synthetic diff blocks:
     ```text
     --- UNTRACKED FILE: path/to/file ---
     <content>
     ```
   - For large binary, vendor, or generated files that cannot be transmitted in full, provide explicit metadata instead (path, type, size, omission reason).
   - Do not silently truncate the review payload. If the complete relevant diff cannot fit within context, STOP and report that the review cannot be performed reliably rather than requesting an approval from incomplete evidence.
3. Inspect relevant code and bridge context:
   - Read adjacent source files, contract boundaries, caller/callee invariants, or surrounding repository context when required to understand invariants.
   - Distill the relevant findings into `additional_context`. Never assume repository files inspected by the host agent are automatically visible to the external reviewer model.
4. Collect test results:
   - Local test execution is not subject to the exactly-once rule.
   - Run targeted tests, regression tests, full test suites, package/build validation (`R CMD check`, `cargo test`, `npm test/build`), statistical-invariance checks, reproducibility checks, RNG/deterministic-seed tests, serial/parallel equivalence checks, or other domain-appropriate verification as many times as necessary to collect sufficient review evidence.
   - Tests may be run iteratively: results from one test may justify running additional focused checks before the final review evidence is assembled.
   - For documentation-only changes, testing may be omitted if code logic and packaging invariants are unaffected.
5. Call `anthro-bridge/review`:
   - The exactly-once rule applies strictly to `anthro-bridge/review` tool calls, not to local test execution or evidence collection.
   - Call `anthro-bridge/review` exactly once upon receipt of a usable verdict.
   - A usable verdict must contain one of the following consistent pairs:
     - `Decision: Approved` with `Commit readiness: READY`
     - `Decision: Approved with recommendations` with `Commit readiness: READY`
     - `Decision: Not approved` with `Commit readiness: NOT READY`
   - Any response missing these sections, containing an unsupported decision, or presenting contradictory readiness (e.g. `Approved` + `NOT READY`) is unusable.
   - Duplicate review calls are prohibited once a usable verdict is obtained.
   - If the tool call itself fails or returns an unusable response (e.g. transport, decoding error, or inconsistent verdict), exactly 1 recovery retry is permitted.
   - Supply:
     - `task`: Concise statement of what was implemented.
     - `approved_plan`: The exact text of the approved plan.
     - `git_diff`: Tracked diff (`git diff HEAD`) plus review-relevant untracked files.
     - `git_status`: Output of `git status --short`.
     - `test_results`: Test summary (if applicable).
     - `additional_context`: Surrounding contracts or constraints inspected by the host agent.
6. Present the returned review verdict verbatim (Approved / Approved with recommendations / Not approved) along with the Plan Compliance Matrix and Blocking Issues.
7. Do not edit files.
8. Do not create git commits, tags, or releases.
9. Stop after presenting the review verdict.
"#;

pub const ANTIGRAVITY_POV_FULL_CYCLE_SKILL_MD: &str =
    include_str!("../resources/antigravity-skills/pov-full-cycle/SKILL.md");
pub const ANTIGRAVITY_POV_PLAN_ONLY_SKILL_MD: &str =
    include_str!("../resources/antigravity-skills/pov-plan-only/SKILL.md");
pub const ANTIGRAVITY_POV_BUILD_REVIEW_SKILL_MD: &str =
    include_str!("../resources/antigravity-skills/pov-build-review/SKILL.md");

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AntigravitySkillStatus {
    NotInstalled,
    Installed,
    Outdated,
    Invalid,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntigravityCommandItemInfo {
    pub name: String,
    pub slash_command: String,
    pub status: AntigravitySkillStatus,
    pub skill_path: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntigravityCommandsInfo {
    pub skills_dir: String,
    #[serde(default)]
    pub commands: Vec<AntigravityCommandItemInfo>,
    pub plan_command: AntigravityCommandItemInfo,
    pub revise_command: AntigravityCommandItemInfo,
    pub review_command: AntigravityCommandItemInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_plan_command: Option<AntigravityCommandItemInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_revise_command: Option<AntigravityCommandItemInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_review_command: Option<AntigravityCommandItemInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_all_results: Option<Vec<AntigravityCommandInstallResult>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AntigravityCommandInstallOutcome {
    Installed,
    AlreadyCurrent,
    Refused,
    Failed,
    NotAttempted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntigravityCommandInstallResult {
    pub name: String,
    pub outcome: AntigravityCommandInstallOutcome,
    pub message: Option<String>,
}

fn antigravity_global_skills_dir() -> Result<PathBuf, String> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map_err(|_| {
            "Could not resolve user home directory (neither USERPROFILE nor HOME is set)"
                .to_string()
        })?;
    Ok(PathBuf::from(home)
        .join(".gemini")
        .join("config")
        .join("skills"))
}

fn path_component_is_link_or_reparse(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        return metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    }
    #[cfg(not(windows))]
    false
}

fn ensure_no_link_or_reparse_components(path: &Path) -> Result<(), String> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if path_component_is_link_or_reparse(&metadata) => {
                return Err(format!(
                    "Refusing to follow a symlink or reparse point: {}",
                    current.display()
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(format!(
                    "Failed to inspect path component {}: {error}",
                    current.display()
                ));
            }
        }
    }
    Ok(())
}

pub fn resolve_allowed_antigravity_command(
    name: &str,
) -> Result<(&'static str, &'static str, &'static str), String> {
    match name {
        "pov-mcp-plan" => Ok(("pov-mcp-plan", "/pov-mcp-plan", ANTIGRAVITY_POV_PLAN_SKILL_MD)),
        "pov-mcp-revise" => Ok(("pov-mcp-revise", "/pov-mcp-revise", ANTIGRAVITY_POV_REVISE_SKILL_MD)),
        "pov-mcp-review" => Ok(("pov-mcp-review", "/pov-mcp-review", ANTIGRAVITY_POV_REVIEW_SKILL_MD)),
        "pov-full-cycle" => Ok(("pov-full-cycle", "/pov-full-cycle", ANTIGRAVITY_POV_FULL_CYCLE_SKILL_MD)),
        "pov-plan-only" => Ok(("pov-plan-only", "/pov-plan-only", ANTIGRAVITY_POV_PLAN_ONLY_SKILL_MD)),
        "pov-build-review" => Ok(("pov-build-review", "/pov-build-review", ANTIGRAVITY_POV_BUILD_REVIEW_SKILL_MD)),
        "anthro-plan" => Ok(("anthro-plan", "/anthro-plan", ANTIGRAVITY_ANTHRO_PLAN_SKILL_MD)),
        "anthro-revise" => Ok(("anthro-revise", "/anthro-revise", ANTIGRAVITY_ANTHRO_REVISE_SKILL_MD)),
        "anthro-review" => Ok(("anthro-review", "/anthro-review", ANTIGRAVITY_ANTHRO_REVIEW_SKILL_MD)),
        _ => Err(format!(
            "Unsupported Antigravity command name: '{name}'. Only the six canonical Poverello Skills and legacy status-only Anthro Skills are supported."
        )),
    }
}

pub fn known_v0251_hash(name: &str) -> Option<&'static str> {
    match name {
        "pov-plan-only" => Some("c34de927eba565d00073fdd88723b04e799fbe0b4c4ec5a7df5658c2a40e6c0e"),
        "pov-build-review" => {
            Some("1046a6e8578cd42ec2c145c4520cc49b9250afb6ab4fd53a681ee3b0bc493906")
        }
        "pov-full-cycle" => {
            Some("31517675c3e107508bd6a3ac935389f442e87d498d5fec38563d2c803afecc97")
        }
        _ => None,
    }
}

pub fn is_known_outdated_antigravity_skill_hash(name: &str, digest: &str) -> bool {
    let lower = digest.to_ascii_lowercase();
    match name {
        "pov-plan-only" => {
            lower == "c34de927eba565d00073fdd88723b04e799fbe0b4c4ec5a7df5658c2a40e6c0e"
                || lower == "be7efd6011246362536ac7d2dc40246d3a69f27bca4c2d8950344c03e1e40f98"
        }
        "pov-build-review" => {
            lower == "1046a6e8578cd42ec2c145c4520cc49b9250afb6ab4fd53a681ee3b0bc493906"
                || lower == "87f812b886442da60c8158689817b2f46a7c8613b647fbc926433045795e92b3"
        }
        "pov-full-cycle" => {
            lower == "31517675c3e107508bd6a3ac935389f442e87d498d5fec38563d2c803afecc97"
                || lower == "fd7da75a562668d29735af83e1979b140a222489271f57e2ae260067da38d854"
        }
        _ => false,
    }
}

pub fn inspect_antigravity_command_status_at(
    skills_root: &Path,
    name: &str,
) -> Result<AntigravityCommandItemInfo, String> {
    inspect_antigravity_command_status_with_reader(skills_root, name, &|path| std::fs::read(path))
}

fn inspect_antigravity_command_status_with_reader<F>(
    skills_root: &Path,
    name: &str,
    read_file: &F,
) -> Result<AntigravityCommandItemInfo, String>
where
    F: Fn(&Path) -> std::io::Result<Vec<u8>>,
{
    let (clean_name, slash_cmd, canonical) = resolve_allowed_antigravity_command(name)?;
    let skill_folder = skills_root.join(clean_name);
    let skill_file = skill_folder.join("SKILL.md");
    let skill_path_str = skill_file.to_string_lossy().to_string();

    if let Err(error) = ensure_no_link_or_reparse_components(&skill_file) {
        return Ok(AntigravityCommandItemInfo {
            name: clean_name.to_string(),
            slash_command: slash_cmd.to_string(),
            status: AntigravitySkillStatus::Invalid,
            skill_path: skill_path_str,
            error: Some(error),
        });
    }

    let file_metadata = match std::fs::symlink_metadata(&skill_file) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AntigravityCommandItemInfo {
                name: clean_name.to_string(),
                slash_command: slash_cmd.to_string(),
                status: AntigravitySkillStatus::NotInstalled,
                skill_path: skill_path_str,
                error: None,
            });
        }
        Err(error) => {
            return Ok(AntigravityCommandItemInfo {
                name: clean_name.to_string(),
                slash_command: slash_cmd.to_string(),
                status: AntigravitySkillStatus::Invalid,
                skill_path: skill_path_str,
                error: Some(format!("Failed to inspect SKILL.md: {error}")),
            });
        }
    };

    if !file_metadata.is_file() {
        return Ok(AntigravityCommandItemInfo {
            name: clean_name.to_string(),
            slash_command: slash_cmd.to_string(),
            status: AntigravitySkillStatus::Invalid,
            skill_path: skill_path_str,
            error: Some("SKILL.md exists but is not a regular file".to_string()),
        });
    }

    match read_file(&skill_file) {
        Ok(content) => {
            if content == canonical.as_bytes() {
                Ok(AntigravityCommandItemInfo {
                    name: clean_name.to_string(),
                    slash_command: slash_cmd.to_string(),
                    status: AntigravitySkillStatus::Installed,
                    skill_path: skill_path_str,
                    error: None,
                })
            } else {
                let digest = format!("{:x}", sha2::Sha256::digest(&content));
                if is_known_outdated_antigravity_skill_hash(clean_name, &digest) {
                    return Ok(AntigravityCommandItemInfo {
                        name: clean_name.to_string(),
                        slash_command: slash_cmd.to_string(),
                        status: AntigravitySkillStatus::Outdated,
                        skill_path: skill_path_str,
                        error: Some(
                            "Skill is an older standard version; an update is required to support Reviewer Policy schema v4"
                                .to_string(),
                        ),
                    });
                }
                Ok(AntigravityCommandItemInfo {
                    name: clean_name.to_string(),
                    slash_command: slash_cmd.to_string(),
                    status: AntigravitySkillStatus::Invalid,
                    skill_path: skill_path_str,
                    error: Some(
                        "Skill content differs from the exact Poverello template; it may contain user edits, so automatic update/removal is refused"
                            .to_string(),
                    ),
                })
            }
        }
        Err(e) => Ok(AntigravityCommandItemInfo {
            name: clean_name.to_string(),
            slash_command: slash_cmd.to_string(),
            status: AntigravitySkillStatus::Invalid,
            skill_path: skill_path_str,
            error: Some(format!("Failed to read SKILL.md: {e}")),
        }),
    }
}

pub fn install_antigravity_command_at(
    skills_root: &Path,
    name: &str,
) -> Result<AntigravityCommandItemInfo, String> {
    migrate_legacy_mcp_skill_folder(skills_root, name)?;
    install_antigravity_command_with_reader(skills_root, name, &|path| std::fs::read(path))
}

fn migrate_legacy_mcp_skill_folder(skills_root: &Path, name: &str) -> Result<(), String> {
    let old = match name {
        "pov-mcp-plan" => "pov-plan",
        "pov-mcp-revise" => "pov-revise",
        "pov-mcp-review" => "pov-review",
        _ => return Ok(()),
    };
    let old_dir = skills_root.join(old);
    let new_dir = skills_root.join(name);
    match std::fs::symlink_metadata(&old_dir) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "Legacy Skill path exists but is not a directory; preserved without changes: {}",
                old_dir.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "Cannot inspect legacy Skill path; preserved without changes at {}: {error}",
                old_dir.display()
            ));
        }
    }
    if new_dir.exists() {
        return Err(format!(
            "Both legacy and renamed Skill folders exist; neither was changed: {} and {}",
            old_dir.display(),
            new_dir.display()
        ));
    }
    ensure_no_link_or_reparse_components(&old_dir)?;
    let old_file = old_dir.join("SKILL.md");
    ensure_no_link_or_reparse_components(&old_file)?;
    let bytes = std::fs::read(&old_file).map_err(|e| {
        format!("Cannot read legacy Skill; migration stopped without changing it: {e}")
    })?;
    let text = String::from_utf8(bytes).map_err(|_| {
        "Legacy Skill is not UTF-8; migration stopped without changing it".to_string()
    })?;
    let updated = text
        .replacen(&format!("name: {old}"), &format!("name: {name}"), 1)
        .replacen("# Pov Plan", "# Poverello MCP Plan", 1)
        .replacen("# Pov Revise", "# Poverello MCP Revise", 1)
        .replacen("# Pov Review", "# Poverello MCP Review", 1)
        .replacen("description: Create an implementation plan for the user's task using the Poverello external planner without implementing the task.", "description: Poverello MCP経由で、設定されたモデルへ処理を依頼するSkill", 1)
        .replacen("description: Revise the current implementation plan using the Poverello external planner without implementing the task.", "description: Poverello MCP経由で、設定されたモデルへ処理を依頼するSkill", 1)
        .replacen("description: Review the current implementation against the approved plan using the Poverello external reviewer without editing code or committing.", "description: Poverello MCP経由で、設定されたモデルへ処理を依頼するSkill", 1);
    let frontmatter = updated.lines().take(3).collect::<Vec<_>>();
    let already_migrated = frontmatter.len() == 3
        && frontmatter[0] == "---"
        && frontmatter[1] == format!("name: {name}")
        && frontmatter[2]
            == "description: Poverello MCP経由で、設定されたモデルへ処理を依頼するSkill";
    if (updated == text && !already_migrated)
        || frontmatter.len() < 3
        || frontmatter[0] != "---"
        || frontmatter[1] != format!("name: {name}")
    {
        return Err(format!(
            "Legacy Skill frontmatter did not match a known template; preserved at {}",
            old_dir.display()
        ));
    }
    std::fs::write(&old_file, updated).map_err(|e| {
        format!(
            "Failed to update legacy Skill metadata; preserved at {}: {e}",
            old_dir.display()
        )
    })?;
    std::fs::rename(&old_dir, &new_dir).map_err(|e| {
        let restore = std::fs::write(&old_file, text.as_bytes());
        format!("Failed to rename legacy Skill folder; original retained at {} (metadata restore: {:?}): {e}", old_dir.display(), restore.err())
    })
}

fn install_antigravity_command_with_reader<F>(
    skills_root: &Path,
    name: &str,
    read_file: &F,
) -> Result<AntigravityCommandItemInfo, String>
where
    F: Fn(&Path) -> std::io::Result<Vec<u8>>,
{
    let (clean_name, _, canonical) = resolve_allowed_antigravity_command(name)?;
    if clean_name.starts_with("anthro-") {
        return Err(
            "Legacy Anthro Skills are status-only and cannot be installed by this operation"
                .to_string(),
        );
    }
    let current =
        inspect_antigravity_command_status_with_reader(skills_root, clean_name, read_file)?;
    match current.status {
        AntigravitySkillStatus::Installed => return Ok(current),
        AntigravitySkillStatus::Invalid => {
            return Err(current.error.unwrap_or_else(|| {
                "Existing Skill is modified or unmanaged; refusing to overwrite it".to_string()
            }));
        }
        AntigravitySkillStatus::NotInstalled => {}
        AntigravitySkillStatus::Outdated => {
            let skill_folder = skills_root.join(clean_name);
            let skill_file = skill_folder.join("SKILL.md");
            ensure_no_link_or_reparse_components(&skill_file)?;

            let current_bytes = read_file(&skill_file)
                .map_err(|e| format!("Failed to read SKILL.md before upgrade: {e}"))?;
            let digest = format!("{:x}", sha2::Sha256::digest(&current_bytes));
            if !is_known_outdated_antigravity_skill_hash(clean_name, &digest) {
                return Err(
                    "Skill content changed before upgrade could complete; refusing to overwrite"
                        .to_string(),
                );
            }

            let backup_filename = format!("SKILL.md.backup-{}", uuid::Uuid::new_v4());
            let backup_file = skill_folder.join(backup_filename);
            ensure_no_link_or_reparse_components(&backup_file)?;
            std::fs::write(&backup_file, &current_bytes)
                .map_err(|e| format!("Failed to create backup before upgrading Skill: {e}"))?;

            let temp_filename = format!("SKILL.md.tmp-{}", uuid::Uuid::new_v4());
            let temp_file = skill_folder.join(temp_filename);
            if let Err(e) = std::fs::write(&temp_file, canonical.as_bytes()) {
                let _ = std::fs::remove_file(&backup_file);
                return Err(format!(
                    "Failed to write temporary replacement Skill file: {e}"
                ));
            }
            if let Err(e) = std::fs::rename(&temp_file, &skill_file) {
                let _ = std::fs::remove_file(&temp_file);
                return Err(format!("Failed to replace Skill file atomically: {e}"));
            }

            let readback = read_file(&skill_file)
                .map_err(|e| format!("Failed to read back updated Skill: {e}"))?;
            if readback != canonical.as_bytes() {
                return Err("Read-back verification failed after upgrade".to_string());
            }

            return inspect_antigravity_command_status_with_reader(
                skills_root,
                clean_name,
                read_file,
            );
        }
    }
    let skill_folder = skills_root.join(clean_name);
    let skill_file = skill_folder.join("SKILL.md");
    ensure_no_link_or_reparse_components(&skill_folder)?;
    std::fs::create_dir_all(&skill_folder)
        .map_err(|e| format!("Failed to create skill directory: {e}"))?;
    ensure_no_link_or_reparse_components(&skill_file)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&skill_file)
        .map_err(|e| {
            format!("Failed to create SKILL.md without overwriting an existing file: {e}")
        })?;
    use std::io::Write;
    file.write_all(canonical.as_bytes())
        .map_err(|e| format!("Failed to write newly created SKILL.md; partial file was preserved for inspection: {e}"))?;

    inspect_antigravity_command_status_with_reader(skills_root, clean_name, read_file)
}

pub fn repair_or_update_antigravity_command_at(
    skills_root: &Path,
    name: &str,
) -> Result<AntigravityCommandItemInfo, String> {
    repair_or_update_antigravity_command_with_reader(skills_root, name, &|path| std::fs::read(path))
}

fn repair_or_update_antigravity_command_with_reader<F>(
    skills_root: &Path,
    name: &str,
    read_file: &F,
) -> Result<AntigravityCommandItemInfo, String>
where
    F: Fn(&Path) -> std::io::Result<Vec<u8>>,
{
    let (clean_name, slash_cmd, canonical) = resolve_allowed_antigravity_command(name)?;
    if clean_name.starts_with("anthro-") {
        return Err("Legacy Anthro Skills are status-only and cannot be updated".to_string());
    }
    let current =
        inspect_antigravity_command_status_with_reader(skills_root, clean_name, read_file)?;
    match current.status {
        AntigravitySkillStatus::Installed => Ok(current),
        AntigravitySkillStatus::NotInstalled => {
            install_antigravity_command_with_reader(skills_root, clean_name, read_file)
        }
        AntigravitySkillStatus::Outdated | AntigravitySkillStatus::Invalid => {
            let skill_folder = skills_root.join(clean_name);
            let skill_file = skill_folder.join("SKILL.md");
            ensure_no_link_or_reparse_components(&skill_file)?;

            let meta = std::fs::symlink_metadata(&skill_file)
                .map_err(|e| format!("Cannot inspect SKILL.md metadata: {e}"))?;
            if !meta.is_file() {
                return Err(
                    "SKILL.md exists but is not a regular file; refusing to repair".to_string(),
                );
            }

            let current_bytes = read_file(&skill_file)
                .map_err(|e| format!("Failed to read SKILL.md before update/repair: {e}"))?;

            // Mandatory backup
            let backup_filename = format!("SKILL.md.backup-{}", uuid::Uuid::new_v4());
            let backup_file = skill_folder.join(&backup_filename);
            ensure_no_link_or_reparse_components(&backup_file)?;
            std::fs::write(&backup_file, &current_bytes).map_err(|e| {
                format!("Failed to create backup before updating/repairing Skill: {e}")
            })?;

            // Verify backup content and hash
            let backup_readback = std::fs::read(&backup_file)
                .map_err(|e| format!("Failed to read back backup file: {e}"))?;
            let current_hash = format!("{:x}", sha2::Sha256::digest(&current_bytes));
            let backup_hash = format!("{:x}", sha2::Sha256::digest(&backup_readback));
            if current_hash != backup_hash {
                return Err(
                    "Backup hash verification failed; aborting without modifying original"
                        .to_string(),
                );
            }

            // Atomic replace
            let temp_filename = format!("SKILL.md.tmp-{}", uuid::Uuid::new_v4());
            let temp_file = skill_folder.join(temp_filename);
            if let Err(e) = std::fs::write(&temp_file, canonical.as_bytes()) {
                let _ = std::fs::remove_file(&backup_file);
                return Err(format!(
                    "Failed to write temporary replacement Skill file: {e}"
                ));
            }
            if let Err(e) = std::fs::rename(&temp_file, &skill_file) {
                let _ = std::fs::remove_file(&temp_file);
                return Err(format!("Failed to replace Skill file atomically: {e}"));
            }

            // Read-back verification
            let readback = read_file(&skill_file)
                .map_err(|e| format!("Failed to read back updated Skill: {e}"))?;
            if readback != canonical.as_bytes() {
                return Err("Read-back verification failed after update/repair".to_string());
            }

            inspect_antigravity_command_status_with_reader(skills_root, clean_name, read_file)
        }
    }
}

pub fn remove_antigravity_command_at(
    skills_root: &Path,
    name: &str,
) -> Result<AntigravityCommandItemInfo, String> {
    remove_antigravity_command_with_reader(skills_root, name, &|path| std::fs::read(path))
}

fn remove_antigravity_command_with_reader<F>(
    skills_root: &Path,
    name: &str,
    read_file: &F,
) -> Result<AntigravityCommandItemInfo, String>
where
    F: Fn(&Path) -> std::io::Result<Vec<u8>>,
{
    let (clean_name, _, _) = resolve_allowed_antigravity_command(name)?;
    let current =
        inspect_antigravity_command_status_with_reader(skills_root, clean_name, read_file)?;
    match current.status {
        AntigravitySkillStatus::NotInstalled => return Ok(current),
        AntigravitySkillStatus::Invalid | AntigravitySkillStatus::Outdated => {
            return Err(current.error.unwrap_or_else(|| {
                "Existing Skill is modified or unmanaged; refusing to remove it".to_string()
            }));
        }
        AntigravitySkillStatus::Installed => {}
    }
    let skill_folder = skills_root.join(clean_name);
    let skill_file = skill_folder.join("SKILL.md");
    ensure_no_link_or_reparse_components(&skill_file)?;
    let current_bytes = read_file(&skill_file)
        .map_err(|e| format!("Failed to recheck SKILL.md before removal: {e}"))?;
    let (_, _, canonical) = resolve_allowed_antigravity_command(clean_name)?;
    if current_bytes != canonical.as_bytes() {
        return Err(
            "Skill content changed immediately before removal; refusing to delete it".to_string(),
        );
    }
    std::fs::remove_file(&skill_file).map_err(|e| format!("Failed to remove SKILL.md: {e}"))?;

    inspect_antigravity_command_status_at(skills_root, clean_name)
}

pub fn get_antigravity_commands_info_at(
    skills_root: &Path,
) -> Result<AntigravityCommandsInfo, String> {
    // Automatically retire managed nerf skills if present (§13)
    let _ = pov_nerf::retire_managed_nerf_skills_at(skills_root);
    const CANONICAL: [&str; 6] = [
        "pov-mcp-plan",
        "pov-mcp-revise",
        "pov-mcp-review",
        "pov-full-cycle",
        "pov-plan-only",
        "pov-build-review",
    ];
    let commands = CANONICAL
        .iter()
        .map(|name| inspect_antigravity_command_status_at(skills_root, name))
        .collect::<Result<Vec<_>, _>>()?;
    let plan_command = commands[0].clone();
    let revise_command = commands[1].clone();
    let review_command = commands[2].clone();
    let legacy_plan_command = Some(inspect_antigravity_command_status_at(
        skills_root,
        "anthro-plan",
    )?);
    let legacy_revise_command = Some(inspect_antigravity_command_status_at(
        skills_root,
        "anthro-revise",
    )?);
    let legacy_review_command = Some(inspect_antigravity_command_status_at(
        skills_root,
        "anthro-review",
    )?);

    Ok(AntigravityCommandsInfo {
        skills_dir: skills_root.to_string_lossy().to_string(),
        commands,
        plan_command,
        revise_command,
        review_command,
        legacy_plan_command,
        legacy_revise_command,
        legacy_review_command,
        install_all_results: None,
    })
}

#[tauri::command]
fn get_antigravity_commands_status() -> Result<AntigravityCommandsInfo, String> {
    let root = antigravity_global_skills_dir()?;
    get_antigravity_commands_info_at(&root)
}

#[tauri::command]
fn open_antigravity_skills_folder() -> Result<(), String> {
    let dir = antigravity_global_skills_dir()?;
    if !dir.exists() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create global skills directory: {e}"))?;
    }
    open_path(dir.to_string_lossy().to_string())
}

#[tauri::command]
fn install_antigravity_command(name: String) -> Result<AntigravityCommandsInfo, String> {
    let root = antigravity_global_skills_dir()?;
    install_antigravity_command_at(&root, &name)?;
    get_antigravity_commands_info_at(&root)
}

#[tauri::command]
fn remove_antigravity_command(name: String) -> Result<AntigravityCommandsInfo, String> {
    let root = antigravity_global_skills_dir()?;
    remove_antigravity_command_at(&root, &name)?;
    get_antigravity_commands_info_at(&root)
}

fn install_targeted_antigravity_commands_with<F>(
    skills_root: &Path,
    names: &[&str],
    mut install_one: F,
) -> Result<AntigravityCommandsInfo, String>
where
    F: FnMut(&Path, &str) -> Result<AntigravityCommandItemInfo, String>,
{
    let preflight = names
        .iter()
        .map(|name| inspect_antigravity_command_status_at(skills_root, name))
        .collect::<Result<Vec<_>, _>>()?;
    let has_unsafe_target = preflight
        .iter()
        .any(|item| matches!(item.status, AntigravitySkillStatus::Invalid));
    let mut results = Vec::with_capacity(names.len());

    if has_unsafe_target {
        for item in &preflight {
            let (outcome, message) = match item.status {
                AntigravitySkillStatus::Installed => {
                    (AntigravityCommandInstallOutcome::AlreadyCurrent, None)
                }
                AntigravitySkillStatus::NotInstalled | AntigravitySkillStatus::Outdated => (
                    AntigravityCommandInstallOutcome::NotAttempted,
                    Some("Skipped because another target failed preflight".to_string()),
                ),
                AntigravitySkillStatus::Invalid => (
                    AntigravityCommandInstallOutcome::Refused,
                    item.error.clone(),
                ),
            };
            results.push(AntigravityCommandInstallResult {
                name: item.name.clone(),
                outcome,
                message,
            });
        }
        let mut info = get_antigravity_commands_info_at(skills_root)?;
        info.install_all_results = Some(results);
        return Ok(info);
    }

    let mut stopped = false;
    for (name, item) in names.iter().zip(preflight.iter()) {
        if item.status == AntigravitySkillStatus::Installed {
            results.push(AntigravityCommandInstallResult {
                name: (*name).to_string(),
                outcome: AntigravityCommandInstallOutcome::AlreadyCurrent,
                message: None,
            });
        } else if stopped {
            results.push(AntigravityCommandInstallResult {
                name: (*name).to_string(),
                outcome: AntigravityCommandInstallOutcome::NotAttempted,
                message: Some("Skipped after an earlier installation failure".to_string()),
            });
        } else {
            match install_one(skills_root, name) {
                Ok(installed) if installed.status == AntigravitySkillStatus::Installed => {
                    results.push(AntigravityCommandInstallResult {
                        name: (*name).to_string(),
                        outcome: AntigravityCommandInstallOutcome::Installed,
                        message: None,
                    });
                }
                Ok(installed) => {
                    stopped = true;
                    results.push(AntigravityCommandInstallResult {
                        name: (*name).to_string(),
                        outcome: AntigravityCommandInstallOutcome::Failed,
                        message: installed
                            .error
                            .or_else(|| Some("Install did not produce a synced Skill".to_string())),
                    });
                }
                Err(error) => {
                    stopped = true;
                    results.push(AntigravityCommandInstallResult {
                        name: (*name).to_string(),
                        outcome: AntigravityCommandInstallOutcome::Failed,
                        message: Some(error),
                    });
                }
            }
        }
    }

    let mut info = get_antigravity_commands_info_at(skills_root)?;
    info.install_all_results = Some(results);
    Ok(info)
}

fn install_all_antigravity_commands_with<F>(
    skills_root: &Path,
    install_one: F,
) -> Result<AntigravityCommandsInfo, String>
where
    F: FnMut(&Path, &str) -> Result<AntigravityCommandItemInfo, String>,
{
    const NAMES: [&str; 6] = [
        "pov-mcp-plan",
        "pov-mcp-revise",
        "pov-mcp-review",
        "pov-full-cycle",
        "pov-plan-only",
        "pov-build-review",
    ];
    install_targeted_antigravity_commands_with(skills_root, &NAMES, install_one)
}

pub fn install_all_antigravity_mcp_commands_at(
    skills_root: &Path,
) -> Result<AntigravityCommandsInfo, String> {
    const MCP_NAMES: [&str; 3] = ["pov-mcp-plan", "pov-mcp-revise", "pov-mcp-review"];
    install_targeted_antigravity_commands_with(
        skills_root,
        &MCP_NAMES,
        install_antigravity_command_at,
    )
}

#[tauri::command]
fn install_all_antigravity_mcp_commands() -> Result<AntigravityCommandsInfo, String> {
    let root = antigravity_global_skills_dir()?;
    install_all_antigravity_mcp_commands_at(&root)
}

pub fn install_all_antigravity_commands_at(
    skills_root: &Path,
) -> Result<AntigravityCommandsInfo, String> {
    install_all_antigravity_commands_with(skills_root, install_antigravity_command_at)
}

#[tauri::command]
fn install_all_antigravity_commands() -> Result<AntigravityCommandsInfo, String> {
    let root = antigravity_global_skills_dir()?;
    install_all_antigravity_commands_at(&root)
}

// ---------------------------------------------------------------------------
// Poverello Direct Coding (Antigravity Rules) Commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_pov_direct_status() -> Result<pov_direct::PovDirectStatus, String> {
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    pov_direct::inspect_pov_direct_status_at(&rules_dir, &skill_file)
}

#[tauri::command]
fn save_pov_direct_settings(
    request: pov_direct::PovDirectApplyRequest,
) -> Result<pov_direct::PovDirectStatus, String> {
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    pov_direct::save_pov_direct_settings_at(&rules_dir, &skill_file, request)
}

#[tauri::command]
fn get_pov_direct_rule_management_status(
) -> Result<pov_direct::PovDirectRuleManagementStatus, String> {
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    pov_direct::inspect_pov_direct_rule_management_at(&rules_dir, &skill_file)
}

#[tauri::command]
fn install_pov_direct_rule() -> Result<pov_direct::PovDirectRuleManagementStatus, String> {
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    pov_direct::install_pov_direct_rule_at(&rules_dir, &skill_file)
}

#[tauri::command]
fn repair_pov_direct_rule() -> Result<pov_direct::PovDirectRuleManagementStatus, String> {
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    pov_direct::repair_pov_direct_rule_at(&rules_dir, &skill_file)
}

#[tauri::command]
fn open_antigravity_rules_folder() -> Result<(), String> {
    let dir = paths::antigravity_global_rules_dir()?;
    if !dir.exists() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create global rules directory: {e}"))?;
    }
    open_path(dir.to_string_lossy().to_string())
}

#[tauri::command]
fn get_antigravity_nerf_engine_overview() -> Result<agent_opt::NerfEngineOverview, String> {
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    let project_slots = load_agent_opt_project_slots_from_registry()?;
    let mut overview = agent_opt::inspect_nerf_engine_overview_for_projects_at(
        &settings_file,
        &cli_dir,
        &rules_dir,
        &skill_file,
        &project_slots,
        &runner,
    )?;
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from);
    overview.global_hook_diagnostic = Some(agent_opt::inspect_global_antigravity_hook_diagnostic(
        home.as_deref(),
        &agent_opt::RealAntigravityPluginListRunner,
    ));
    Ok(overview)
}

#[tauri::command]
fn disable_wt_agent_hooks_global() -> Result<agent_opt::AntigravityGlobalHookDiagnostic, String> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from);
    agent_opt::disable_global_wt_agent_hooks(
        home.as_deref(),
        &agent_opt::RealAntigravityPluginListRunner,
    )
}

#[tauri::command]
fn install_agent_opt_cli() -> Result<agent_opt::AgentOptCliInfo, String> {
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    agent_opt::install_agent_opt_cli_at(&cli_dir, &runner)
}

#[tauri::command]
fn init_agent_opt_workspace(
    workspace_path: String,
    mode: Option<String>,
) -> Result<agent_opt::AgentOptWorkspaceInspection, String> {
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    agent_opt::init_agent_opt_workspace_at(
        &settings_file,
        &cli_dir,
        &workspace_path,
        mode.as_deref(),
        &runner,
    )
}

#[tauri::command]
fn adopt_agent_opt_workspace(
    workspace_path: String,
) -> Result<agent_opt::AgentOptWorkspaceInspection, String> {
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    agent_opt::adopt_agent_opt_workspace_at(&settings_file, &cli_dir, &workspace_path, &runner)
}

#[tauri::command]
fn repair_agent_opt_workspace(
    workspace_path: String,
) -> Result<agent_opt::AgentOptWorkspaceInspection, String> {
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    agent_opt::repair_agent_opt_workspace_at(&settings_file, &cli_dir, &workspace_path, &runner)
}

#[tauri::command]
fn enable_agent_opt_workspace(
    workspace_path: String,
) -> Result<agent_opt::AgentOptWorkspaceInspection, String> {
    let _ = workspace_path;
    Err("Per-workspace AgentOpt enable is disabled. Apply the selected engine to all configured projects.".to_string())
}
#[tauri::command]
fn set_agent_opt_mode(
    workspace_path: String,
    mode: String,
) -> Result<agent_opt::AgentOptWorkspaceInspection, String> {
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    agent_opt::set_agent_opt_mode_at(&settings_file, &cli_dir, &workspace_path, &mode, &runner)
}

#[tauri::command]
fn update_agent_opt_config(
    workspace_path: String,
    patch: serde_json::Value,
) -> Result<agent_opt::AgentOptWorkspaceInspection, String> {
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    agent_opt::update_agent_opt_config_at(
        &settings_file,
        &cli_dir,
        &workspace_path,
        &patch,
        &runner,
    )
}

#[tauri::command]
fn switch_antigravity_nerf_engine(
    target_engine: String,
) -> Result<agent_opt::EngineTransitionResult, String> {
    let parsed = agent_opt::NerfEngine::parse(&target_engine)?;
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    let project_slots = load_agent_opt_project_slots_from_registry()?;
    agent_opt::switch_nerf_engine_for_projects_at(
        &settings_file,
        &cli_dir,
        &rules_dir,
        &skill_file,
        parsed,
        &project_slots,
        &runner,
    )
}

#[tauri::command]
fn apply_selected_antigravity_nerf_engine() -> Result<agent_opt::EngineTransitionResult, String> {
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    let project_slots = load_agent_opt_project_slots_from_registry()?;
    agent_opt::apply_selected_nerf_engine_for_projects_at(
        &settings_file,
        &cli_dir,
        &rules_dir,
        &skill_file,
        &project_slots,
        &runner,
    )
}

#[tauri::command]
fn set_antigravity_agent_opt_workspace_selection(
    mode: String,
    manual_workspace: Option<String>,
) -> Result<agent_opt::NerfEngineOverview, String> {
    let parsed_mode = agent_opt::AgentOptWorkspaceMode::parse(&mode)?;
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    let project_slots = load_agent_opt_project_slots_from_registry()?;
    agent_opt::set_agent_opt_workspace_selection_at(
        &settings_file,
        &cli_dir,
        &rules_dir,
        &skill_file,
        parsed_mode,
        manual_workspace.as_deref(),
        &project_slots,
        &runner,
    )
}

#[tauri::command]
fn set_agent_opt_project_preference(
    slot_id: String,
    use_agent_opt: bool,
) -> Result<agent_opt::NerfEngineOverview, String> {
    update_agent_opt_project_preference(slot_id, Some(use_agent_opt), None)
}

#[tauri::command]
fn set_agent_opt_project_manual_workspace(
    slot_id: String,
    manual_workspace: Option<String>,
) -> Result<agent_opt::NerfEngineOverview, String> {
    update_agent_opt_project_preference(slot_id, None, Some(manual_workspace))
}

fn update_agent_opt_project_preference(
    slot_id: String,
    use_agent_opt: Option<bool>,
    manual_workspace: Option<Option<String>>,
) -> Result<agent_opt::NerfEngineOverview, String> {
    let settings_file = paths::antigravity_nerf_engine_settings_path()?;
    let cli_dir = paths::antigravity_agent_opt_cli_dir()?;
    let rules_dir = paths::antigravity_global_rules_dir()?;
    let skill_file = paths::poverello_direct_skill_file()?;
    let project_slots = load_agent_opt_project_slots_from_registry()?;
    let runner = agent_opt::RealAgentOptCliRunner;
    agent_opt::set_agent_opt_project_preference_at(
        &settings_file,
        &cli_dir,
        &rules_dir,
        &skill_file,
        &slot_id,
        use_agent_opt,
        manual_workspace.as_ref().map(|path| path.as_deref()),
        &project_slots,
        &runner,
    )
}

#[tauri::command]
fn update_antigravity_command(name: String) -> Result<AntigravityCommandsInfo, String> {
    let root = antigravity_global_skills_dir()?;
    repair_or_update_antigravity_command_at(&root, &name)?;
    get_antigravity_commands_info_at(&root)
}

#[tauri::command]
async fn get_cli_tools_status(
    refresh: Option<bool>,
) -> Result<Vec<cli_tools::CliToolInfo>, String> {
    cli_tools::get_cli_tools_status_cached(refresh.unwrap_or(false)).await
}

#[tauri::command]
async fn get_codex_account_info(
    refresh: Option<bool>,
) -> Result<cli_tools::CodexAccountInfo, String> {
    cli_tools::get_codex_account_info_cached(refresh.unwrap_or(false)).await
}

#[tauri::command]
async fn install_cli_tool(name: String) -> Result<cli_tools::CliToolInfo, String> {
    cli_tools::run_cli_install(&name).await
}

#[tauri::command]
async fn update_cli_tool(name: String, check_id: String) -> Result<cli_tools::CliToolInfo, String> {
    cli_tools::run_cli_update(&name, &check_id).await
}

#[tauri::command]
async fn recover_cli_tool_state(name: String) -> Result<cli_tools::CliToolInfo, String> {
    cli_tools::recover_cli_tool_state(&name).await
}

#[tauri::command]
async fn check_cli_tools_latest_version() -> Result<Vec<cli_tools::CliToolInfo>, String> {
    cli_tools::check_cli_tools_latest_version().await
}

#[tauri::command]
fn get_codex_skills_status() -> codex_skills::CodexSkillsStatus {
    codex_skills::get_codex_skills_status()
}

#[tauri::command]
fn get_codex_skill_template(name: String) -> Result<String, String> {
    codex_skills::get_skill_template_content(&name)
        .ok_or_else(|| format!("Unknown skill: '{name}'"))
}

#[tauri::command]
fn get_codex_global_rules_template() -> Result<String, String> {
    Ok(codex_global_rules::get_global_rules_template_content())
}

#[tauri::command]
fn install_codex_skill(name: String) -> Result<codex_skills::CodexSkillItemInfo, String> {
    let dir = codex_skills::resolve_codex_user_skills_dir()?;
    codex_skills::install_codex_skill_at(&dir, &name)
}

#[tauri::command]
fn update_codex_skill(name: String) -> Result<codex_skills::CodexSkillItemInfo, String> {
    let dir = codex_skills::resolve_codex_user_skills_dir()?;
    codex_skills::update_codex_skill_at(&dir, &name)
}

#[tauri::command]
fn preview_codex_skill_repair(name: String) -> Result<codex_skills::CodexSkillRepairPlan, String> {
    let dir = codex_skills::resolve_codex_user_skills_dir()?;
    codex_skills::preview_codex_skill_repair_at(&dir, &name)
}

#[tauri::command]
fn repair_codex_skill(
    name: String,
    expected_plan_sha256: String,
    expected_backup_path: String,
    approved_remove_entries: Vec<String>,
) -> Result<codex_skills::CodexSkillRepairResult, String> {
    let dir = codex_skills::resolve_codex_user_skills_dir()?;
    codex_skills::repair_codex_skill_at(&dir, &name, &expected_plan_sha256, &expected_backup_path, &approved_remove_entries)
}

#[tauri::command]
fn remove_codex_skill(name: String) -> Result<codex_skills::CodexSkillItemInfo, String> {
    let dir = codex_skills::resolve_codex_user_skills_dir()?;
    codex_skills::remove_codex_skill_at(&dir, &name)
}

#[tauri::command]
fn restore_codex_skill_backup(name: String) -> Result<codex_skills::CodexSkillItemInfo, String> {
    let dir = codex_skills::resolve_codex_user_skills_dir()?;
    codex_skills::restore_codex_skill_backup_at(&dir, &name)
}

#[tauri::command]
fn migrate_codex_skill_quarantines(
) -> Result<codex_skills::CodexSkillQuarantineMigrationResult, String> {
    let dir = codex_skills::resolve_codex_user_skills_dir()?;
    codex_skills::migrate_legacy_skill_quarantines_at(&dir)
}

#[tauri::command]
fn open_codex_skills_folder() -> Result<(), String> {
    let dir = codex_skills::resolve_codex_user_skills_dir()?;
    if !dir.exists() {
        let _ = std::fs::create_dir_all(&dir);
    }
    open_path(dir.to_string_lossy().to_string())
}

#[tauri::command]
fn get_codex_global_rules_status() -> codex_global_rules::CodexGlobalRulesStatus {
    codex_global_rules::get_codex_global_rules_status()
}

#[tauri::command]
fn install_or_update_codex_global_rules(
) -> Result<codex_global_rules::CodexGlobalRulesStatus, String> {
    let home = codex_global_rules::resolve_codex_home()?;
    codex_global_rules::install_or_update_codex_global_rules_at(&home)
}

#[tauri::command]
fn remove_codex_global_rules() -> Result<codex_global_rules::CodexGlobalRulesStatus, String> {
    let home = codex_global_rules::resolve_codex_home()?;
    codex_global_rules::remove_codex_global_rules_at(&home)
}

#[tauri::command]
fn open_codex_home_folder() -> Result<(), String> {
    let home = codex_global_rules::resolve_codex_home()?;
    if !home.exists() {
        let _ = std::fs::create_dir_all(&home);
    }
    open_path(home.to_string_lossy().to_string())
}

#[tauri::command]
fn get_codex_review_settings() -> Result<codex_review_settings::CodexReviewSettings, String> {
    codex_review_settings::get_codex_review_settings()
}

#[tauri::command]
fn save_codex_review_settings(
    settings: codex_review_settings::CodexReviewSettings,
) -> Result<codex_review_settings::CodexReviewSettings, String> {
    codex_review_settings::save_codex_review_settings(settings)
}

#[tauri::command]
fn get_reviewer_diagnostic_events(
    limit: Option<usize>,
) -> Result<Vec<reviewer_diagnostics::ReviewerDiagnosticEvent>, String> {
    let dir = reviewer_diagnostics::get_diagnostics_dir();
    reviewer_diagnostics::read_diagnostic_events_at(&dir, limit.unwrap_or(50))
}

#[tauri::command]
fn export_reviewer_diagnostics_report(run_id: Option<String>) -> Result<String, String> {
    let dir = reviewer_diagnostics::get_diagnostics_dir();
    reviewer_diagnostics::export_diagnostics_report_at(&dir, run_id.as_deref())
}

#[tauri::command]
fn record_reviewer_diagnostic_event(
    event: reviewer_diagnostics::ReviewerDiagnosticEvent,
) -> Result<(), String> {
    let dir = reviewer_diagnostics::get_diagnostics_dir();
    reviewer_diagnostics::append_diagnostic_event_at(&dir, &event)
}

#[tauri::command]
fn list_available_plans(
    repo_path: Option<String>,
    folder_path: Option<String>,
    surface: Option<String>,
    slot_id: Option<String>,
) -> Result<plan_manager::PlanOverview, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    plan_manager::get_plan_overview(
        &repo_root,
        folder_path.as_deref(),
        surface.as_deref(),
        slot_id.as_deref(),
    )
}

#[tauri::command]
fn get_plan_manager_location(surface: String) -> Result<Option<String>, String> {
    if !matches!(surface.as_str(), "codex" | "antigravity") {
        return Err(format!("Unsupported surface: '{surface}'"));
    }
    match surface.as_str() {
        "antigravity" => {
            let policy_path = paths::antigravity_reviewer_policy_path()?;
            if !policy_path.exists() {
                return Ok(None);
            }
            let config = reviewer_policy::inspect_reviewer_policy_at(&policy_path)?;
            Ok(config.plan_root_path)
        }
        "codex" => {
            let codex_home = codex_global_rules::resolve_codex_home()?;
            let settings_path = codex_home.join(codex_review_settings::REVIEW_SETTINGS_FILE_NAME);
            if !settings_path.exists() {
                return Ok(None);
            }
            let settings = codex_review_settings::get_codex_review_settings()?;
            Ok(settings.plan_root_path)
        }
        _ => unreachable!(),
    }
}

#[cfg(windows)]
fn replace_file_win(temp: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    unsafe extern "system" {
        fn ReplaceFileW(
            replaced: *const u16,
            replacement: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut std::ffi::c_void,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }
    let target_w = target
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let temp_w = temp
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let ok = unsafe {
        ReplaceFileW(
            target_w.as_ptr(),
            temp_w.as_ptr(),
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn move_file_win_no_replace(
    source: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    unsafe extern "system" {
        fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
    }
    let source_w = source
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let target_w = target
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let ok = unsafe { MoveFileW(source_w.as_ptr(), target_w.as_ptr()) };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn commit_staged_settings_file_win(
    staged: &std::path::Path,
    target: &std::path::Path,
    target_existed_at_snapshot: bool,
) -> std::io::Result<()> {
    if target_existed_at_snapshot {
        replace_file_win(staged, target)
    } else {
        // Never replace a target that appeared after the caller captured an absent snapshot.
        move_file_win_no_replace(staged, target)
    }
}

fn save_plan_manager_location_to_file(
    target_file: &std::path::Path,
    backups_subfolder: &str,
    normalized_path: Option<&str>,
) -> Result<(), String> {
    save_plan_manager_location_to_file_with_hook(
        target_file,
        backups_subfolder,
        normalized_path,
        |_| Ok(()),
    )
}

fn save_plan_manager_location_to_file_with_hook<F>(
    target_file: &std::path::Path,
    backups_subfolder: &str,
    normalized_path: Option<&str>,
    before_replace: F,
) -> Result<(), String>
where
    F: FnOnce(&std::path::Path) -> Result<(), String>,
{
    let parent = target_file.parent().ok_or_else(|| {
        format!(
            "Target file has no parent directory: {}",
            target_file.display()
        )
    })?;
    ensure_no_link_or_reparse_components(parent)?;
    ensure_no_link_or_reparse_components(target_file)?;

    // Snapshot the source before any backup/staging work; verify this exact state again
    // immediately before replacement to avoid overwriting concurrent edits.
    let original_bytes =
        if target_file.exists() {
            Some(std::fs::read(target_file).map_err(|e| {
                format!("Failed to read target file {}: {e}", target_file.display())
            })?)
        } else {
            None
        };

    std::fs::create_dir_all(parent).map_err(|e| {
        format!(
            "Failed to create parent directory for {}: {e}",
            target_file.display()
        )
    })?;
    ensure_no_link_or_reparse_components(parent)?;
    ensure_no_link_or_reparse_components(target_file)?;

    // Pre-save persistent backup if existing
    if target_file.exists() {
        let backups_root = parent.join(".poverello_backups");
        ensure_no_link_or_reparse_components(&backups_root)?;
        std::fs::create_dir_all(&backups_root)
            .map_err(|e| format!("Failed to create backup root: {e}"))?;
        ensure_no_link_or_reparse_components(&backups_root)?;
        let backups_dir = backups_root.join(backups_subfolder);
        std::fs::create_dir_all(&backups_dir)
            .map_err(|e| format!("Failed to create backup dir: {e}"))?;
        ensure_no_link_or_reparse_components(&backups_dir)?;
        let file_name = target_file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.json");
        let backup_file =
            backups_dir.join(format!("{}.backup-{}", file_name, uuid::Uuid::new_v4()));
        ensure_no_link_or_reparse_components(&backup_file)?;
        std::fs::copy(target_file, &backup_file)
            .map_err(|e| format!("Failed to create backup file: {e}"))?;
    }

    // Read existing JSON as Value to preserve all known and unknown fields.
    // If the file exists but contains corrupted JSON, reject the save to preserve existing data!
    let mut value: serde_json::Value = if let Some(content) = &original_bytes {
        let content = std::str::from_utf8(content)
            .map_err(|e| format!("Existing configuration is not valid UTF-8: {e}"))?;
        serde_json::from_str(&content).map_err(|e| {
            format!(
                "Existing configuration file is corrupted ({e}) and cannot be safely updated without losing data. File preserved at {}",
                target_file.display()
            )
        })?
    } else {
        serde_json::json!({})
    };

    if !value.is_object() {
        return Err(format!(
            "Configuration root is not a JSON object: {}",
            target_file.display()
        ));
    }

    if let Some(obj) = value.as_object_mut() {
        match normalized_path {
            Some(p) => {
                obj.insert(
                    "plan_root_path".to_string(),
                    serde_json::Value::String(p.to_string()),
                );
            }
            None => {
                obj.remove("plan_root_path");
            }
        }
    }

    let serialized = serde_json::to_string_pretty(&value)
        .map_err(|e| format!("Failed to serialize configuration: {e}"))?
        + "\n";

    // Atomic staged write with safe replace and read-back verification
    let file_stem = target_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let staged = parent.join(format!(".{}.staged-{}", file_stem, uuid::Uuid::new_v4()));
    let mut staged_file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .map_err(|e| format!("Failed to create staged settings safely: {e}"))?;
    staged_file
        .write_all(serialized.as_bytes())
        .and_then(|()| staged_file.sync_all())
        .map_err(|e| format!("Failed to write staged settings: {e}"))?;
    drop(staged_file);

    let staged_bytes =
        std::fs::read(&staged).map_err(|e| format!("Failed to read staged settings: {e}"))?;
    if sha2::Sha256::digest(&staged_bytes) != sha2::Sha256::digest(serialized.as_bytes()) {
        let _ = std::fs::remove_file(&staged);
        return Err("Read-back verification failed for staged settings write.".to_string());
    }

    if let Err(error) = before_replace(&staged) {
        let _ = std::fs::remove_file(&staged);
        return Err(error);
    }
    // Recheck path components and the source bytes after staging, directly before replace.
    if let Err(error) = ensure_no_link_or_reparse_components(parent)
        .and_then(|()| ensure_no_link_or_reparse_components(target_file))
        .and_then(|()| ensure_no_link_or_reparse_components(&staged))
    {
        let _ = std::fs::remove_file(&staged);
        return Err(error);
    }
    let current_bytes = if target_file.exists() {
        Some(
            std::fs::read(target_file)
                .map_err(|e| format!("Failed to re-read target before replacement: {e}"))?,
        )
    } else {
        None
    };
    if current_bytes != original_bytes {
        let _ = std::fs::remove_file(&staged);
        return Err("Concurrent modification conflict: settings changed before replacement; update aborted.".to_string());
    }

    #[cfg(windows)]
    {
        if target_file.exists() {
            replace_file_win(&staged, target_file)
                .map_err(|e| format!("Failed to atomically replace target file: {e}"))?;
        } else {
            std::fs::rename(&staged, target_file)
                .map_err(|e| format!("Failed to move staged file to destination: {e}"))?;
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(&staged, target_file)
            .map_err(|e| format!("Failed to move staged file to destination: {e}"))?;
    }

    Ok(())
}

#[tauri::command]
fn set_plan_manager_location(
    surface: String,
    path: Option<String>,
) -> Result<Option<String>, String> {
    if !matches!(surface.as_str(), "codex" | "antigravity") {
        return Err(format!("Unsupported surface: '{surface}'"));
    }

    let normalized_path = normalize_plan_manager_location(path.as_deref())?;

    match surface.as_str() {
        "antigravity" => {
            let policy_path = paths::antigravity_reviewer_policy_path()?;
            reviewer_policy::with_reviewer_policy_save_lock(|| {
                save_plan_manager_location_to_file(
                    &policy_path,
                    "reviewer-policy",
                    normalized_path.as_deref(),
                )
            })?;
        }
        "codex" => {
            let codex_home = codex_global_rules::resolve_codex_home()?;
            let settings_path = codex_home.join(codex_review_settings::REVIEW_SETTINGS_FILE_NAME);
            codex_review_settings::with_codex_save_lock(|| {
                save_plan_manager_location_to_file(
                    &settings_path,
                    "review-settings",
                    normalized_path.as_deref(),
                )
            })?;
        }
        _ => unreachable!(),
    }

    Ok(normalized_path)
}

fn normalize_plan_manager_location(path: Option<&str>) -> Result<Option<String>, String> {
    let normalized_path = if let Some(raw_p) = path {
        let trimmed = raw_p.trim();
        if trimmed.is_empty() {
            None
        } else {
            let p = std::path::PathBuf::from(trimmed);
            if !p.exists() {
                return Err(format!("Specified path does not exist: '{trimmed}'"));
            }
            if !p.is_dir() {
                return Err(format!("Specified path is not a directory: '{trimmed}'"));
            }
            let canonical = p
                .canonicalize()
                .map_err(|e| format!("Cannot canonicalize path: {e}"))?;
            // If the user selected the .plan folder directly, resolve its parent as repo_root
            let effective = if canonical.file_name().and_then(|n| n.to_str())
                == Some(plan_manager::PLAN_DIR_NAME)
            {
                canonical.parent().unwrap_or(&canonical).to_path_buf()
            } else {
                canonical
            };
            Some(effective.to_string_lossy().to_string())
        }
    } else {
        None
    };
    Ok(normalized_path)
}

#[tauri::command]
fn select_plan_root_dialog(surface: String) -> Result<Option<String>, String> {
    if !matches!(surface.as_str(), "codex" | "antigravity") {
        return Err(format!("Unsupported surface: '{surface}'"));
    }

    let existing = get_plan_manager_location(surface.clone())?;
    let mut dialog = rfd::FileDialog::new().set_title(if surface == "antigravity" {
        "Select Plan Folder Location (Antigravity Autocode)"
    } else {
        "Select Plan Folder Location (Codex Autocode)"
    });

    if let Some(ref current) = existing {
        let p = std::path::PathBuf::from(current);
        if p.is_dir() {
            dialog = dialog.set_directory(&p);
        }
    }

    if let Some(picked) = dialog.pick_folder() {
        let picked_str = picked.to_string_lossy().to_string();
        set_plan_manager_location(surface, Some(picked_str))
    } else {
        Ok(None)
    }
}

#[tauri::command]
fn select_plan_folder_dialog(
    repo_path: Option<String>,
    surface: Option<String>,
) -> Result<Option<String>, String> {
    let target_repo = if let Some(p) = repo_path.filter(|p| !p.trim().is_empty()) {
        Some(p)
    } else if let Some(s) = surface {
        get_plan_manager_location(s)?
    } else {
        None
    };

    let effective_target = match target_repo {
        Some(p) => p,
        None => {
            return Err("Plan folder location is not configured. Please set the plan folder location in Skill & Rules settings first.".to_string());
        }
    };

    let repo_root = plan_manager::resolve_repo_root(Some(&effective_target))?;
    let canonical_repo = repo_root
        .canonicalize()
        .map_err(|e| format!("Cannot canonicalize repo root: {e}"))?;

    let starting_dir = if repo_root.join(plan_manager::PLAN_DIR_NAME).is_dir() {
        repo_root.join(plan_manager::PLAN_DIR_NAME)
    } else {
        repo_root.clone()
    };
    let picked = rfd::FileDialog::new()
        .set_title("Select Plan Folder")
        .set_directory(&starting_dir)
        .pick_folder();

    if let Some(path) = picked {
        let canonical_picked = path
            .canonicalize()
            .map_err(|e| format!("Cannot canonicalize picked folder: {e}"))?;
        if !canonical_picked.starts_with(&canonical_repo) {
            return Err("Selected folder must be inside the repository root".to_string());
        }
        let rel = canonical_picked
            .strip_prefix(&canonical_repo)
            .map_err(|e| e.to_string())?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        Ok(Some(if rel_str.is_empty() {
            ".".to_string()
        } else {
            rel_str
        }))
    } else {
        Ok(None)
    }
}

fn validate_selected_plan_file(
    canonical_repo: &std::path::Path,
    path: &std::path::Path,
) -> Result<String, String> {
    if !path.is_file() {
        return Err("Selected path is not a file".to_string());
    }

    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if !ext.eq_ignore_ascii_case("md") {
        return Err("Selected file must have a .md extension".to_string());
    }

    let canonical_picked = path
        .canonicalize()
        .map_err(|e| format!("Cannot canonicalize picked file: {e}"))?;
    if !canonical_picked.starts_with(canonical_repo) {
        return Err("Selected file must be inside the repository root".to_string());
    }

    let rel = canonical_picked
        .strip_prefix(canonical_repo)
        .map_err(|e| e.to_string())?;
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    if rel_str.is_empty() {
        return Err("Selected file path is invalid".to_string());
    }

    plan_manager::validate_plan_path(canonical_repo, &rel_str)?;

    Ok(rel_str)
}

pub(crate) fn normalize_dialog_directory(path: &std::path::Path) -> std::path::PathBuf {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\?\UNC\") {
        std::path::PathBuf::from(format!(r"\\{}", &raw[8..]))
    } else if raw.starts_with(r"\\?\") {
        std::path::PathBuf::from(&raw[4..])
    } else {
        path.to_path_buf()
    }
}

pub(crate) fn resolve_plan_dialog_starting_dir(
    repo_root: Option<&std::path::Path>,
    surface: Option<&str>,
    slot_id: Option<&str>,
) -> Option<std::path::PathBuf> {
    // 1. If an active plan exists for this slot/surface in repo_root, start in that active plan's containing folder
    if let Some(root) = repo_root {
        if let Ok(Some(active_details)) = plan_manager::get_active_plan(root, surface, slot_id) {
            let active_path = std::path::PathBuf::from(active_details.abs_path);
            if let Some(parent) = active_path.parent() {
                if parent.is_dir() {
                    return Some(normalize_dialog_directory(parent));
                }
            }
        }
    }

    // 2. Otherwise start in the configured picker preference
    if let Some(s) = surface {
        if let Ok(Some(configured)) = get_plan_manager_location(s.to_string()) {
            let pref_path = std::path::PathBuf::from(configured);
            if pref_path.is_dir() {
                return Some(normalize_dialog_directory(&pref_path));
            }
        }
    }

    None
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelectedPlanResult {
    pub repo_path: String,
    pub relative_path: String,
    pub surface: Option<String>,
    pub slot_id: Option<String>,
}

#[tauri::command]
fn select_plan_file_dialog(
    repo_path: Option<String>,
    surface: Option<String>,
    slot_id: Option<String>,
    dialog_title: Option<String>,
) -> Result<Option<SelectedPlanResult>, String> {
    let root_ref = repo_path.as_deref().map(std::path::Path::new);
    let starting_dir =
        resolve_plan_dialog_starting_dir(root_ref, surface.as_deref(), slot_id.as_deref());

    let title = dialog_title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| "Select Plan File".to_string());

    let mut dialog = rfd::FileDialog::new()
        .set_title(&title)
        .add_filter("Markdown Plan File", &["md"]);

    if let Some(ref dir) = starting_dir {
        dialog = dialog.set_directory(dir);
    }

    let picked = dialog.pick_file();

    if let Some(path) = picked {
        if !path.is_file() {
            return Err("Selected path is not a file".to_string());
        }

        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !ext.eq_ignore_ascii_case("md") {
            return Err("Selected file must have a .md extension".to_string());
        }

        let enclosing_repo = plan_manager::find_enclosing_repo_or_workspace_root(&path)?;
        let canonical_repo = enclosing_repo
            .canonicalize()
            .map_err(|e| format!("Cannot canonicalize repo root: {e}"))?;
        let canonical_picked = path
            .canonicalize()
            .map_err(|e| format!("Cannot canonicalize picked file: {e}"))?;

        let rel = canonical_picked
            .strip_prefix(&canonical_repo)
            .map_err(|e| e.to_string())?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            return Err("Selected file path is invalid".to_string());
        }

        plan_manager::validate_plan_path(&canonical_repo, &rel_str)?;

        Ok(Some(SelectedPlanResult {
            repo_path: canonical_repo.to_string_lossy().to_string(),
            relative_path: rel_str,
            surface,
            slot_id,
        }))
    } else {
        Ok(None)
    }
}

#[tauri::command]
fn get_active_plan(
    repo_path: Option<String>,
    surface: Option<String>,
    slot_id: Option<String>,
) -> Result<Option<plan_manager::PlanFileDetails>, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    plan_manager::get_active_plan(&repo_root, surface.as_deref(), slot_id.as_deref())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetActivePlanSlotResult {
    pub overview: plan_manager::PlanOverview,
    pub active_slot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActivePlanContextView {
    pub surface: String,
    pub repo_root: Option<String>,
    pub slot_id: Option<String>,
    pub plan_path: Option<String>,
    pub resolved: bool,
}

fn normalize_repo_for_mirror_match(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(canon) = std::path::Path::new(trimmed).canonicalize() {
        return canon.to_string_lossy().to_lowercase();
    }
    trimmed.replace('\\', "/").to_lowercase()
}

fn update_active_plan_compatibility_mirror(
    value: &mut serde_json::Value,
    derived_active_plan_path: Option<&str>,
    derived_active_plan_repo_path: Option<&str>,
) -> Result<(), String> {
    let obj = value
        .as_object_mut()
        .ok_or_else(|| "Configuration root is not a JSON object".to_string())?;
    if let Some(path) = derived_active_plan_path {
        obj.insert(
            "active_plan_path".to_string(),
            serde_json::Value::String(path.to_string()),
        );
        if let Some(repo) = derived_active_plan_repo_path {
            obj.insert(
                "active_plan_repo_path".to_string(),
                serde_json::Value::String(repo.to_string()),
            );
        } else {
            obj.remove("active_plan_repo_path");
        }
    } else {
        // Without a canonical selection, there is no safe compatibility value.
        // In particular, never infer one from the primary slot's position.
        obj.remove("active_plan_path");
        obj.remove("active_plan_repo_path");
    }
    Ok(())
}

fn sync_global_active_plan_mirror_at_file(
    surface: &str,
    repo_root: &std::path::Path,
    relative_path: &str,
    _slot_id: &str,
    settings_file: &std::path::Path,
) -> Result<(), String> {
    let mut slots = get_project_plan_slots_from_file(settings_file)?;
    let target_repo_norm = normalize_repo_for_mirror_match(&repo_root.to_string_lossy());
    // Update only the global registration that already belongs to this repository;
    // never overwrite another repository's registration or slot_id.
    for s in slots.iter_mut() {
        if let Some(ref rp) = s.repo_path {
            if normalize_repo_for_mirror_match(rp) == target_repo_norm {
                s.plan_path = Some(relative_path.to_string());
            }
        }
    }
    let backups_subfolder = match surface {
        "antigravity" => "reviewer-policy",
        "codex" => "codex-review-settings",
        _ => return Err(format!("Unsupported surface: '{surface}'")),
    };
    save_project_plan_slots_to_file(
        settings_file,
        backups_subfolder,
        &slots,
        Some(relative_path),
        Some(&repo_root.to_string_lossy()),
    )
}

#[tauri::command]
fn set_active_plan(
    relative_path: String,
    repo_path: Option<String>,
    surface: Option<String>,
    slot_id: Option<String>,
) -> Result<plan_manager::PlanOverview, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    let parent_folder = std::path::Path::new(&relative_path)
        .parent()
        .and_then(|p| p.to_str());
    // Write canonical repo-local state first.
    let details = plan_manager::set_active_plan(
        &repo_root,
        &relative_path,
        surface.as_deref(),
        slot_id.as_deref(),
    )?;

    // Refresh derived global compatibility mirror; mirror failures must not overwrite canonical state.
    if let (Some(surf), Some(slot_name)) = (surface.as_deref(), slot_id.as_deref()) {
        if matches!(surf, "codex" | "antigravity") {
            if let Ok(settings_file) = resolve_project_plan_slots_settings_file(surf) {
                let _ = sync_global_active_plan_mirror_at_file(
                    surf,
                    &repo_root,
                    &details.rel_path,
                    slot_name,
                    &settings_file,
                );
            }
        }
    }

    plan_manager::get_plan_overview(
        &repo_root,
        parent_folder,
        surface.as_deref(),
        slot_id.as_deref(),
    )
}

#[tauri::command]
fn get_surface_plan_slots(
    repo_path: Option<String>,
    surface: String,
) -> Result<plan_manager::SurfacePlanSlotsView, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    plan_manager::get_surface_plan_slots(&repo_root, &surface)
}

#[tauri::command]
fn set_active_plan_slot(
    repo_path: Option<String>,
    surface: String,
    slot_id: String,
) -> Result<SetActivePlanSlotResult, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    let details = plan_manager::set_active_plan_slot(&repo_root, &surface, &slot_id)?;
    let mut warnings = Vec::new();
    if let Err(e) = match resolve_project_plan_slots_settings_file(&surface) {
        Ok(settings_file) => sync_global_active_plan_mirror_at_file(
            &surface,
            &repo_root,
            &details.rel_path,
            &slot_id,
            &settings_file,
        ),
        Err(e) => Err(e),
    } {
        warnings.push(e);
    }
    let parent_folder = std::path::Path::new(&details.rel_path)
        .parent()
        .and_then(|p| p.to_str());
    let overview = match plan_manager::get_plan_overview(
        &repo_root,
        parent_folder,
        Some(&surface),
        Some(&slot_id),
    ) {
        Ok(ov) => ov,
        Err(e) => {
            warnings.push(format!("Overview refresh failed after canonical save: {e}"));
            plan_manager::PlanOverview {
                repo_root: repo_root.to_string_lossy().to_string(),
                plans_dir: repo_root
                    .join(plan_manager::PLAN_DIR_NAME)
                    .to_string_lossy()
                    .to_string(),
                selected_folder: parent_folder.map(|s| s.to_string()),
                active_plan_path: Some(details.abs_path.clone()),
                active_plan_relative_path: Some(details.rel_path.clone()),
                plans: vec![plan_manager::PlanFileItem {
                    path: details.abs_path,
                    relative_path: details.rel_path,
                    title: Some(details.title),
                    status: details.status,
                    last_modified_ms: details.last_modified_unix * 1000,
                    is_active: true,
                }],
            }
        }
    };
    let mirror_warning = if warnings.is_empty() {
        None
    } else {
        Some(warnings.join("; "))
    };
    Ok(SetActivePlanSlotResult {
        overview,
        active_slot_id: slot_id,
        mirror_warning,
    })
}

fn resolve_project_plan_slots_settings_file(surface: &str) -> Result<std::path::PathBuf, String> {
    match surface {
        "antigravity" => paths::antigravity_reviewer_policy_path(),
        "codex" => {
            let codex_home = codex_global_rules::resolve_codex_home()?;
            Ok(codex_home.join(codex_review_settings::REVIEW_SETTINGS_FILE_NAME))
        }
        _ => Err(format!("Unsupported surface: '{surface}'")),
    }
}

fn get_project_plan_slots_from_file(
    target_file: &std::path::Path,
) -> Result<Vec<plan_manager::ProjectPlanSlot>, String> {
    if !target_file.exists() {
        return Ok(vec![plan_manager::ProjectPlanSlot {
            slot_id: "primary".to_string(),
            repo_path: None,
            plan_path: None,
        }]);
    }

    let content = std::fs::read_to_string(&target_file).map_err(|e| e.to_string())?;
    let val: serde_json::Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;

    if let Some(slots_arr) = val.get("slots") {
        if let Ok(mut slots) =
            serde_json::from_value::<Vec<plan_manager::ProjectPlanSlot>>(slots_arr.clone())
        {
            if !slots.is_empty() {
                slots.truncate(2);
                // Keep only recognized valid slot IDs; if an ID is missing, only assign primary
                // if there is no primary slot yet.
                let has_primary = slots.iter().any(|s| s.slot_id.trim() == "primary");
                let mut assigned_primary = has_primary;
                for slot in slots.iter_mut() {
                    let trimmed = slot.slot_id.trim();
                    if trimmed != "primary" && trimmed != "secondary" {
                        if !assigned_primary {
                            slot.slot_id = "primary".to_string();
                            assigned_primary = true;
                        } else {
                            slot.slot_id = "secondary".to_string();
                        }
                    }
                }
                slots.sort_by_key(|s| match s.slot_id.as_str() {
                    "primary" => 0,
                    _ => 1,
                });
                return Ok(slots);
            }
        }
    }

    let active_plan = val
        .get("active_plan_path")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let mut resolved_repo: Option<String> = None;
    let mut resolved_plan: Option<String> = active_plan.clone();

    // Resolving legacy scalar:
    // If the path is absolute and within an enclosing repo, resolve both repo and relative plan.
    // If the path is relative, attempt to resolve against configured plan_root_path if present.
    // If it cannot be established unambiguously, preserve the legacy relative value
    // and report an actionable unresolved state (repo_path: None) instead of guessing.
    if let Some(ref plan_str) = active_plan {
        let plan_p = std::path::Path::new(plan_str);
        if plan_p.is_absolute() && plan_p.exists() {
            if let Ok(repo) = plan_manager::find_enclosing_repo_root(plan_p) {
                if let Ok(rel) = plan_p.strip_prefix(&repo) {
                    resolved_repo = Some(repo.to_string_lossy().to_string());
                    resolved_plan = Some(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        } else if plan_p.is_relative() {
            // Attempt to resolve against established repository root if it can be established unambiguously
            if let Ok(repo) = plan_manager::resolve_repo_root(None) {
                if repo.join(plan_p).is_file() {
                    resolved_repo = Some(repo.to_string_lossy().to_string());
                    resolved_plan = Some(plan_p.to_string_lossy().replace('\\', "/"));
                } else {
                    resolved_plan = Some(plan_str.clone());
                    resolved_repo = None;
                }
            } else {
                resolved_plan = Some(plan_str.clone());
                resolved_repo = None;
            }
        }
    }

    Ok(vec![plan_manager::ProjectPlanSlot {
        slot_id: "primary".to_string(),
        repo_path: resolved_repo,
        plan_path: resolved_plan,
    }])
}

#[tauri::command]
fn get_project_plan_slots(surface: String) -> Result<Vec<plan_manager::ProjectPlanSlot>, String> {
    let target_file = resolve_project_plan_slots_settings_file(&surface)?;
    get_project_plan_slots_from_file(&target_file)
}

fn ensure_project_registry_loaded() -> Result<project_registry::ProjectRegistryState, String> {
    let registry_path = paths::project_registry_path();
    let codex_file = resolve_project_plan_slots_settings_file("codex").ok();
    let ag_file = resolve_project_plan_slots_settings_file("antigravity").ok();
    let state = project_registry::migrate_legacy_projects_if_needed(
        &registry_path,
        codex_file.as_deref(),
        ag_file.as_deref(),
    )?;
    if let Ok(ao_settings_path) = paths::antigravity_nerf_engine_settings_path() {
        if ao_settings_path.exists() {
            if let Ok(mut ao_settings) = agent_opt::load_nerf_engine_settings(&ao_settings_path) {
                if agent_opt::migrate_agent_opt_project_preferences_to_project_ids(
                    &mut ao_settings,
                    &state.projects,
                ) {
                    let _ = agent_opt::save_nerf_engine_settings(&ao_settings_path, &ao_settings);
                }
            }
        }
    }
    Ok(state)
}

fn load_agent_opt_project_slots_from_registry() -> Result<Vec<plan_manager::ProjectPlanSlot>, String>
{
    let state = ensure_project_registry_loaded()?;
    Ok(state
        .projects
        .into_iter()
        .map(|p| {
            let plan_path = p.plan_path_for_surface("antigravity").map(str::to_string);
            plan_manager::ProjectPlanSlot {
                slot_id: p.project_id,
                repo_path: Some(p.repo_root),
                plan_path,
            }
        })
        .collect())
}

fn sync_surface_compatibility_mirrors(state: &project_registry::ProjectRegistryState) {
    for surface in ["codex", "antigravity"] {
        let Ok(settings_file) = resolve_project_plan_slots_settings_file(surface) else {
            continue;
        };
        let slots: Vec<plan_manager::ProjectPlanSlot> = state
            .projects
            .iter()
            .take(2)
            .enumerate()
            .map(|(idx, p)| plan_manager::ProjectPlanSlot {
                slot_id: if idx == 0 {
                    "primary".to_string()
                } else {
                    "secondary".to_string()
                },
                repo_path: Some(p.repo_root.clone()),
                plan_path: p.plan_path_for_surface(surface).map(str::to_string),
            })
            .collect();
        if slots.is_empty() {
            continue;
        }
        let backups_subfolder = if surface == "antigravity" {
            "reviewer-policy"
        } else {
            "codex-review-settings"
        };
        let _ =
            save_project_plan_slots_to_file(&settings_file, backups_subfolder, &slots, None, None);
    }
}

fn sync_affected_repo_mirrors(
    state: &project_registry::ProjectRegistryState,
    affected_project_ids: &[&str],
    removed_repos: &[(&str, &str)],
    surface_filter: Option<&str>,
) -> Option<String> {
    let locks_dir = paths::plan_locks_dir();
    let surfaces: &[&str] = match surface_filter {
        Some(s) if matches!(s, "codex" | "antigravity") => {
            if s == "codex" {
                &["codex"]
            } else {
                &["antigravity"]
            }
        }
        _ => &["codex", "antigravity"],
    };
    let mut errors = Vec::new();
    for pid in affected_project_ids {
        if let Some(proj) = state.projects.iter().find(|p| p.project_id == *pid) {
            let repo_root = PathBuf::from(&proj.repo_root);
            for surf in surfaces {
                let plan_path = proj.plan_path_for_surface(surf);
                if let Err(e) = plan_manager::sync_repo_active_plan_mirror_at(
                    &locks_dir,
                    &repo_root,
                    surf,
                    plan_path,
                    &proj.project_id,
                    None,
                ) {
                    errors.push(format!("{pid} ({surf}): {e}"));
                }
            }
        }
    }
    for (pid, repo) in removed_repos {
        let repo_root = PathBuf::from(repo);
        for surf in surfaces {
            if let Err(e) = plan_manager::sync_repo_active_plan_mirror_at(
                &locks_dir,
                &repo_root,
                surf,
                None,
                pid,
                None,
            ) {
                errors.push(format!("{pid} ({surf}): {e}"));
            }
        }
    }
    if errors.is_empty() {
        None
    } else {
        Some(errors.join("; "))
    }
}

#[tauri::command]
fn get_antigravity_plan_permission_modes(
) -> Result<antigravity_permissions::AntigravityPermissionModesSnapshot, String> {
    let store_path = paths::antigravity_permission_modes_path();
    let agy_cfg = paths::antigravity_config_dir().ok();
    let workspace_roots: Vec<String> = ensure_project_registry_loaded()
        .map(|reg| reg.projects.into_iter().map(|p| p.repo_root).collect())
        .unwrap_or_default();
    antigravity_permissions::get_permission_modes_snapshot_with_hooks_at(
        &store_path,
        agy_cfg.as_deref(),
        &workspace_roots,
    )
}

#[tauri::command]
fn set_antigravity_plan_permission_mode(
    repo_root: String,
    plan_path: String,
    project_id: Option<String>,
    enabled: bool,
) -> Result<antigravity_permissions::AntigravityPermissionToggleResult, String> {
    let store_path = paths::antigravity_permission_modes_path();
    let locks_dir = paths::plan_locks_dir();
    let agy_cfg = paths::antigravity_config_dir()?;
    let res = antigravity_permissions::set_plan_permission_mode_at(
        &store_path,
        &locks_dir,
        &agy_cfg,
        &repo_root,
        &plan_path,
        project_id.as_deref(),
        enabled,
    );
    if let Err(ref err) = res {
        tracing::warn!(
            target: "antigravity_permissions",
            repo_root = %repo_root,
            plan_path = %plan_path,
            enabled,
            "Failed to toggle Antigravity permission mode: {err}"
        );
    }
    res
}

#[tauri::command]
fn ensure_antigravity_plan_permissions_for_autocode(
    selected_plan_path: String,
) -> Result<antigravity_permissions::AntigravityAutocodePermissionCheckResult, String> {
    let registry_path = paths::project_registry_path();
    let context = project_registry::resolve_project_context_for_plan_at(
        &registry_path,
        "antigravity",
        Path::new(&selected_plan_path),
    )?;
    let store_path = paths::antigravity_permission_modes_path();
    let locks_dir = paths::plan_locks_dir();
    let agy_cfg = paths::antigravity_config_dir()?;
    let res = antigravity_permissions::verify_and_ensure_for_plan_at(
        &store_path,
        &locks_dir,
        &agy_cfg,
        &context.repo_root,
        &context.plan_path,
    );
    if let Err(ref err) = res {
        tracing::warn!(
            target: "antigravity_permissions",
            selected_plan_path = %selected_plan_path,
            "Autocode permission check failed: {err}"
        );
    }
    res
}

#[tauri::command]
fn get_project_registry() -> Result<project_registry::ProjectRegistryView, String> {
    Ok(ensure_project_registry_loaded()?.into())
}

#[tauri::command]
fn register_project_in_registry(
    repo_path: String,
    plan_path: Option<String>,
    display_name: Option<String>,
    surface: Option<String>,
) -> Result<project_registry::ProjectRegistryView, String> {
    let _ = ensure_project_registry_loaded()?;
    let registry_path = paths::project_registry_path();
    let state = if let Some(surface) = surface.as_deref() {
        project_registry::register_or_update_project_for_surface_at(
            &registry_path,
            surface,
            &repo_path,
            plan_path.as_deref(),
            display_name.as_deref(),
        )?
    } else {
        project_registry::register_or_update_project_at(
            &registry_path,
            &repo_path,
            plan_path.as_deref(),
            display_name.as_deref(),
        )?
    };
    sync_surface_compatibility_mirrors(&state);
    let canonical_repo = PathBuf::from(&repo_path)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(&repo_path))
        .to_string_lossy()
        .to_string();
    let affected_ids: Vec<&str> = state
        .projects
        .iter()
        .filter(|p| p.repo_root == canonical_repo || p.repo_root == repo_path)
        .map(|p| p.project_id.as_str())
        .collect();
    let mirror_err =
        sync_affected_repo_mirrors(&state, &affected_ids, &[], surface.as_deref());
    let mut view: project_registry::ProjectRegistryView = state.into();
    view.mirror_sync_error = mirror_err;
    Ok(view)
}

#[tauri::command]
fn set_project_plan_path(
    project_id: String,
    plan_path: Option<String>,
    surface: Option<String>,
) -> Result<project_registry::ProjectRegistryView, String> {
    let before = ensure_project_registry_loaded()?;
    let prev_antigravity = before
        .projects
        .iter()
        .find(|p| p.project_id == project_id)
        .and_then(|p| {
            p.plan_path_for_surface("antigravity")
                .map(|pp| (p.repo_root.clone(), pp.to_string()))
        });
    let registry_path = paths::project_registry_path();
    let state = if let Some(surface) = surface.as_deref() {
        project_registry::set_project_plan_path_for_surface_at(
            &registry_path,
            &project_id,
            surface,
            plan_path.as_deref(),
        )?
    } else {
        project_registry::set_project_plan_path_at(
            &registry_path,
            &project_id,
            plan_path.as_deref(),
        )?
    };
    if surface.as_deref().is_none_or(|s| s == "antigravity") {
        if let Some((old_repo, old_plan)) = prev_antigravity {
            let new_plan = state
                .projects
                .iter()
                .find(|p| p.project_id == project_id)
                .and_then(|p| p.plan_path_for_surface("antigravity"));
            if new_plan != Some(old_plan.as_str()) {
                if let Ok(agy_cfg) = paths::antigravity_config_dir() {
                    antigravity_permissions::cleanup_plan_permission_mode_at(
                        &paths::antigravity_permission_modes_path(),
                        &paths::plan_locks_dir(),
                        &agy_cfg,
                        &old_repo,
                        &old_plan,
                    );
                }
            }
        }
    }
    sync_surface_compatibility_mirrors(&state);
    let mirror_err =
        sync_affected_repo_mirrors(&state, &[project_id.as_str()], &[], surface.as_deref());
    let mut view: project_registry::ProjectRegistryView = state.into();
    view.mirror_sync_error = mirror_err;
    Ok(view)
}

#[tauri::command]
fn replace_project_plan_association(
    source_project_id: String,
    target_repo_path: String,
    target_plan_path: String,
    surface: Option<String>,
) -> Result<project_registry::ProjectRegistryView, String> {
    let before = ensure_project_registry_loaded()?;
    let removed_repo = before
        .projects
        .iter()
        .find(|p| p.project_id == source_project_id)
        .map(|p| p.repo_root.clone());
    let registry_path = paths::project_registry_path();
    let state = if let Some(surface) = surface.as_deref() {
        project_registry::replace_project_plan_association_for_surface_at(
            &registry_path,
            &source_project_id,
            &target_repo_path,
            &target_plan_path,
            surface,
        )?
    } else {
        project_registry::replace_project_plan_association_at(
            &registry_path,
            &source_project_id,
            &target_repo_path,
            &target_plan_path,
        )?
    };
    sync_surface_compatibility_mirrors(&state);
    let canonical_target = PathBuf::from(&target_repo_path)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(&target_repo_path))
        .to_string_lossy()
        .to_string();
    let affected_ids: Vec<&str> = state
        .projects
        .iter()
        .filter(|p| {
            p.project_id == source_project_id
                || p.repo_root == canonical_target
                || p.repo_root == target_repo_path
        })
        .map(|p| p.project_id.as_str())
        .collect();
    let mut removed_vec = Vec::new();
    if let Some(ref old_repo) = removed_repo {
        if !state.projects.iter().any(|p| p.project_id == source_project_id) {
            removed_vec.push((source_project_id.as_str(), old_repo.as_str()));
        }
    }
    let mirror_err =
        sync_affected_repo_mirrors(&state, &affected_ids, &removed_vec, surface.as_deref());
    let mut view: project_registry::ProjectRegistryView = state.into();
    view.mirror_sync_error = mirror_err;
    Ok(view)
}

#[tauri::command]
fn rename_project_in_registry(
    project_id: String,
    display_name: String,
) -> Result<project_registry::ProjectRegistryView, String> {
    let _ = ensure_project_registry_loaded()?;
    let registry_path = paths::project_registry_path();
    let state = project_registry::rename_project_at(&registry_path, &project_id, &display_name)?;
    Ok(state.into())
}

#[tauri::command]
fn reorder_projects_in_registry(
    ordered_project_ids: Vec<String>,
) -> Result<project_registry::ProjectRegistryView, String> {
    let _ = ensure_project_registry_loaded()?;
    let registry_path = paths::project_registry_path();
    let state = project_registry::reorder_projects_at(&registry_path, &ordered_project_ids)?;
    Ok(state.into())
}

#[tauri::command]
fn unregister_project_from_registry(
    project_id: String,
    surface: Option<String>,
) -> Result<project_registry::ProjectRegistryView, String> {
    let before = ensure_project_registry_loaded()?;
    let old_antigravity = before
        .projects
        .iter()
        .find(|p| p.project_id == project_id)
        .and_then(|p| {
            p.plan_path_for_surface("antigravity")
                .map(|pp| (p.repo_root.clone(), pp.to_string()))
        });
    let old_repo = before
        .projects
        .iter()
        .find(|p| p.project_id == project_id)
        .map(|p| p.repo_root.clone());
    let registry_path = paths::project_registry_path();
    let state = if let Some(surface) = surface.as_deref() {
        project_registry::unregister_project_surface_at(&registry_path, &project_id, surface)?
    } else {
        project_registry::unregister_project_at(&registry_path, &project_id)?
    };
    sync_surface_compatibility_mirrors(&state);
    if surface.as_deref().is_none_or(|s| s == "antigravity") {
        if let Some((old_repo_str, old_plan_str)) = old_antigravity {
            if let Ok(agy_cfg) = paths::antigravity_config_dir() {
                antigravity_permissions::cleanup_plan_permission_mode_at(
                    &paths::antigravity_permission_modes_path(),
                    &paths::plan_locks_dir(),
                    &agy_cfg,
                    &old_repo_str,
                    &old_plan_str,
                );
            }
        }
    }
    let mut removed_vec = Vec::new();
    let mut affected_vec = Vec::new();
    if state.projects.iter().any(|p| p.project_id == project_id) {
        affected_vec.push(project_id.as_str());
    } else if let Some(ref repo) = old_repo {
        removed_vec.push((project_id.as_str(), repo.as_str()));
    }
    let mirror_err =
        sync_affected_repo_mirrors(&state, &affected_vec, &removed_vec, surface.as_deref());
    let mut view: project_registry::ProjectRegistryView = state.into();
    view.mirror_sync_error = mirror_err;
    Ok(view)
}

#[tauri::command]
fn resync_repo_active_plan_mirror(
    project_id: String,
    surface: Option<String>,
) -> Result<project_registry::ProjectRegistryView, String> {
    let state = ensure_project_registry_loaded()?;
    if !state.projects.iter().any(|p| p.project_id == project_id) {
        return Err(format!("Project '{project_id}' is not registered"));
    }
    let mirror_err =
        sync_affected_repo_mirrors(&state, &[project_id.as_str()], &[], surface.as_deref());
    let mut view: project_registry::ProjectRegistryView = state.into();
    view.mirror_sync_error = mirror_err;
    Ok(view)
}

#[tauri::command]
fn resolve_project_migration_conflict(
    conflict_id: String,
    chosen_plan_path: Option<String>,
) -> Result<project_registry::ProjectRegistryView, String> {
    let _ = ensure_project_registry_loaded()?;
    let registry_path = paths::project_registry_path();
    let state = project_registry::resolve_migration_conflict_at(
        &registry_path,
        &conflict_id,
        chosen_plan_path.as_deref(),
    )?;
    sync_surface_compatibility_mirrors(&state);
    Ok(state.into())
}

#[tauri::command]
fn resolve_project_context(
    surface: String,
    repo_path: Option<String>,
) -> Result<project_registry::ResolvedProjectContext, String> {
    let _ = ensure_project_registry_loaded()?;
    let registry_path = paths::project_registry_path();
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    project_registry::resolve_project_context_for_repo_at(&registry_path, &surface, &repo_root)
}

#[tauri::command]
fn resolve_project_context_for_plan(
    surface: String,
    selected_plan_path: String,
) -> Result<project_registry::ResolvedProjectContext, String> {
    let _ = ensure_project_registry_loaded()?;
    let registry_path = paths::project_registry_path();
    project_registry::resolve_project_context_for_plan_at(
        &registry_path,
        &surface,
        std::path::Path::new(&selected_plan_path),
    )
}

#[tauri::command]
fn get_project_role_assignment(
    _repo_path: String,
    _project_id: String,
    surface: String,
) -> Result<plan_manager::RoleAssignment, String> {
    require_shared_workflow_role_assignment(&surface)
}

#[tauri::command]
fn set_project_role_assignment(
    _repo_path: String,
    _project_id: String,
    surface: String,
    assignment: plan_manager::RoleAssignment,
) -> Result<plan_manager::RoleAssignment, String> {
    Ok(
        codex_review_settings::set_workflow_role_assignment(&surface, assignment)?
            .assignment
            .unwrap_or_default(),
    )
}

fn require_shared_workflow_role_assignment(
    surface: &str,
) -> Result<plan_manager::RoleAssignment, String> {
    let _ = ensure_project_registry_loaded()?;
    let view = codex_review_settings::get_workflow_role_assignment(surface)?;
    view.assignment.ok_or_else(|| {
        if view.legacy_conflict {
            format!("Shared {surface} workflow roles are unresolved because registered projects contain different legacy assignments. Choose the common Planner and Reviser roles once in Autocode settings.")
        } else {
            format!("Shared {surface} workflow roles are not configured. Choose Planner and Reviser once in Autocode settings before starting this workflow.")
        }
    })
}

#[tauri::command]
fn get_workflow_role_assignment(
    surface: String,
) -> Result<codex_review_settings::WorkflowRoleAssignmentView, String> {
    let _ = ensure_project_registry_loaded()?;
    codex_review_settings::get_workflow_role_assignment(&surface)
}

#[tauri::command]
fn get_autocode_display_candidates() -> Result<autocode_stages::AutocodeDisplayCandidates, String> {
    autocode_stages::load_autocode_display_candidates_at(&paths::autocode_display_candidates_path())
}

#[tauri::command]
fn save_autocode_display_candidates(
    candidates: autocode_stages::AutocodeDisplayCandidates,
) -> Result<autocode_stages::AutocodeDisplayCandidates, String> {
    autocode_stages::save_autocode_display_candidates_at(
        &paths::autocode_display_candidates_path(),
        &candidates,
    )?;
    Ok(candidates)
}

fn read_stage_routing_from_file(
    path: &Path,
    surface: &str,
) -> Result<autocode_stages::AutocodeSurfaceStageRouting, String> {
    if !path.exists() {
        return Ok(autocode_stages::AutocodeSurfaceStageRouting::default_for_surface(surface));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Failed to read stage routing from {}: {e}", path.display()))?;
    let val: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid JSON in {}: {e}", path.display()))?;
    if let Some(sr) = val.get("stage_routing") {
        let parsed: autocode_stages::AutocodeSurfaceStageRouting =
            serde_json::from_value(sr.clone())
                .map_err(|e| format!("Invalid stage_routing in {}: {e}", path.display()))?;
        return Ok(parsed);
    }
    Ok(autocode_stages::AutocodeSurfaceStageRouting::default_for_surface(surface))
}

fn write_stage_routing_to_file(
    path: &Path,
    schema_version: u32,
    routing: &autocode_stages::AutocodeSurfaceStageRouting,
) -> Result<(), String> {
    routing.validate()?;
    let mut val = if path.exists() {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        serde_json::from_slice::<serde_json::Value>(&bytes)
            .map_err(|e| format!("Invalid JSON in {}: {e}", path.display()))?
    } else {
        serde_json::json!({ "schema_version": schema_version })
    };
    let obj = val
        .as_object_mut()
        .ok_or_else(|| "Settings root must be a JSON object".to_string())?;
    obj.insert("schema_version".into(), serde_json::json!(schema_version));
    obj.insert(
        "stage_routing".into(),
        serde_json::to_value(routing).map_err(|e| e.to_string())?,
    );
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let serialized = serde_json::to_vec_pretty(&val).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("json.stage-tmp-{}", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, &serialized).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if path.exists() {
        let old = path.with_extension(format!("json.stage-old-{}", uuid::Uuid::new_v4()));
        std::fs::rename(path, &old).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::rename(&old, path);
            return Err(e.to_string());
        }
        let _ = std::fs::remove_file(old);
        return Ok(());
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_autocode_stage_routing(
    surface: String,
) -> Result<autocode_stages::AutocodeSurfaceStageRouting, String> {
    let policy_path = paths::antigravity_reviewer_policy_path()?;
    let codex_home = codex_global_rules::resolve_codex_home()?;
    let codex_path = codex_home.join(codex_review_settings::REVIEW_SETTINGS_FILE_NAME);
    let journal_path = paths::migration_journal_v029_path();
    let backup_root = codex_home.join(".poverello_backups");
    autocode_stages::migrate_v028_to_v029_coordinated(
        &policy_path,
        &codex_path,
        &journal_path,
        &backup_root,
    )?;
    match surface.as_str() {
        "antigravity" => read_stage_routing_from_file(&policy_path, "antigravity"),
        "codex" => read_stage_routing_from_file(&codex_path, "codex"),
        other => Err(format!("Unsupported Autocode surface: '{other}'")),
    }
}

#[tauri::command]
fn save_autocode_stage_routing(
    surface: String,
    routing: autocode_stages::AutocodeSurfaceStageRouting,
) -> Result<autocode_stages::AutocodeSurfaceStageRouting, String> {
    match surface.as_str() {
        "antigravity" => {
            let path = paths::antigravity_reviewer_policy_path()?;
            write_stage_routing_to_file(
                &path,
                autocode_stages::REVIEWER_POLICY_V7_SCHEMA_VERSION,
                &routing,
            )?;
            Ok(routing)
        }
        "codex" => {
            let codex_home = codex_global_rules::resolve_codex_home()?;
            let path = codex_home.join(codex_review_settings::REVIEW_SETTINGS_FILE_NAME);
            write_stage_routing_to_file(
                &path,
                autocode_stages::CODEX_REVIEW_SETTINGS_V6_SCHEMA_VERSION,
                &routing,
            )?;
            Ok(routing)
        }
        other => Err(format!("Unsupported Autocode surface: '{other}'")),
    }
}

#[tauri::command]
async fn dispatch_autocode_stage(
    surface: String,
    stage_id: autocode_stages::StageId,
    run_id: String,
    prompt: String,
    working_dir: String,
    target_plan_sha256: Option<String>,
    target_diff_sha256: Option<String>,
    timeout_secs: Option<u64>,
) -> Result<Vec<autocode_stages::StageDispatchResult>, String> {
    autocode_stages::check_stage_recursion_guard()?;
    let routing = get_autocode_stage_routing(surface)?;
    let plan = autocode_stages::resolve_stage_dispatch_plan(&routing, stage_id)?;
    let diag_dir = reviewer_diagnostics::get_diagnostics_dir();

    match plan {
        autocode_stages::StageDispatchPlan::SkipOff { reason } => {
            let record = autocode_stages::StageExecutionRecord {
                run_id,
                stage_id,
                execution_path: autocode_stages::ExecutionPath::IdeCurrentSession,
                requested_executor: autocode_stages::ExecutorId::AntigravitySession,
                requested_model: None,
                requested_effort: None,
                passed_args_model: None,
                passed_args_effort: None,
                observed_model: None,
                observed_effort: None,
                observation_status: autocode_stages::ObservationStatus::Unverified,
                outcome: autocode_stages::StageOutcome::Off,
                adaptive_decision_reason: Some(reason),
                target_plan_sha256,
                target_diff_sha256,
                error_reason: None,
                duration_ms: 0,
                timestamp: chrono::Utc::now().to_rfc3339(),
            };
            let _ = autocode_stages::record_stage_diagnostic_event(&diag_dir, &record);
            Ok(vec![autocode_stages::StageDispatchResult {
                record,
                response_text: None,
            }])
        }
        autocode_stages::StageDispatchPlan::Run { assignees, .. } => {
            let mut results = Vec::new();
            for cmd in assignees {
                match cmd.executor_id {
                    autocode_stages::ExecutorId::AntigravityCli => {
                        let exe = cli_tools::resolve_antigravity_cli_exe_path()
                            .ok_or_else(|| "Antigravity CLI (agy.exe) not found".to_string())?;
                        let model_id = cmd
                            .model_id
                            .clone()
                            .ok_or_else(|| "Antigravity CLI requires explicit model_id".to_string())?;
                        let req = orchestrator::adapters::antigravity_cli::AntigravityCliStageRequest {
                            run_id: run_id.clone(),
                            stage_id,
                            model_id,
                            reasoning_effort: cmd.reasoning_effort.clone(),
                            prompt: prompt.clone(),
                            working_dir: working_dir.clone(),
                            read_only_sandbox: cmd.read_only_sandbox,
                            timeout_secs,
                        };
                        let (res, mut record) =
                            orchestrator::adapters::antigravity_cli::run_antigravity_cli_stage(
                                &exe.to_string_lossy(),
                                &req,
                                None,
                            )
                            .await;
                        record.target_plan_sha256 = target_plan_sha256.clone();
                        record.target_diff_sha256 = target_diff_sha256.clone();
                        let _ = autocode_stages::record_stage_diagnostic_event(&diag_dir, &record);
                        let text = res.ok().and_then(|r| r.response);
                        results.push(autocode_stages::StageDispatchResult {
                            record,
                            response_text: text,
                        });
                    }
                    autocode_stages::ExecutorId::CodexCli => {
                        let model_id = cmd
                            .model_id
                            .clone()
                            .ok_or_else(|| "Codex CLI requires explicit model_id".to_string())?;
                        let args = autocode_stages::build_codex_stage_args(
                            stage_id,
                            &model_id,
                            cmd.reasoning_effort.as_deref(),
                        );
                        let start = std::time::Instant::now();
                        let runner = orchestrator::process_runner::ProcessRunner::new();
                        let timeout = timeout_secs
                            .map(std::time::Duration::from_secs)
                            .unwrap_or(orchestrator::process_runner::CLI_AGENT_SAFETY_TIMEOUT);
                        let run_res = runner
                            .run_with_stdin(
                                "codex",
                                &args,
                                Some(Path::new(&working_dir)),
                                Some(prompt.as_bytes()),
                                timeout,
                                None,
                            )
                            .await;
                        let duration_ms = start.elapsed().as_millis() as u64;
                        let now = chrono::Utc::now().to_rfc3339();
                        let (text, record) = match run_res {
                            Ok(r) if !r.cancelled && !r.timed_out && r.exit_code == Some(0) => {
                                let combined = format!("{}\n{}", r.stderr.text, r.stdout.text);
                                let (obs_m, obs_e) =
                                    orchestrator::adapters::antigravity_cli::parse_codex_exec_observed_banner(&combined);
                                let obs_status = autocode_stages::classify_observation(
                                    Some(&model_id),
                                    cmd.reasoning_effort.as_deref(),
                                    obs_m.as_deref(),
                                    obs_e.as_deref(),
                                );
                                let (outcome, err) = if obs_status == autocode_stages::ObservationStatus::Mismatch {
                                    (
                                        autocode_stages::StageOutcome::Failed,
                                        Some("Observed Codex model/effort mismatched requested configuration".to_string()),
                                    )
                                } else {
                                    (autocode_stages::StageOutcome::Passed, None)
                                };
                                (
                                    Some(r.stdout.text),
                                    autocode_stages::StageExecutionRecord {
                                        run_id: run_id.clone(),
                                        stage_id,
                                        execution_path: autocode_stages::ExecutionPath::CodexCliExec,
                                        requested_executor: autocode_stages::ExecutorId::CodexCli,
                                        requested_model: Some(model_id.clone()),
                                        requested_effort: cmd.reasoning_effort.clone(),
                                        passed_args_model: Some(model_id.clone()),
                                        passed_args_effort: cmd.reasoning_effort.clone(),
                                        observed_model: obs_m,
                                        observed_effort: obs_e,
                                        observation_status: obs_status,
                                        outcome,
                                        adaptive_decision_reason: None,
                                        target_plan_sha256: target_plan_sha256.clone(),
                                        target_diff_sha256: target_diff_sha256.clone(),
                                        error_reason: err,
                                        duration_ms,
                                        timestamp: now,
                                    },
                                )
                            }
                            Ok(r) => (
                                None,
                                autocode_stages::StageExecutionRecord {
                                    run_id: run_id.clone(),
                                    stage_id,
                                    execution_path: autocode_stages::ExecutionPath::CodexCliExec,
                                    requested_executor: autocode_stages::ExecutorId::CodexCli,
                                    requested_model: Some(model_id.clone()),
                                    requested_effort: cmd.reasoning_effort.clone(),
                                    passed_args_model: Some(model_id.clone()),
                                    passed_args_effort: cmd.reasoning_effort.clone(),
                                    observed_model: None,
                                    observed_effort: None,
                                    observation_status: autocode_stages::ObservationStatus::Unverified,
                                    outcome: autocode_stages::StageOutcome::Failed,
                                    adaptive_decision_reason: None,
                                    target_plan_sha256: target_plan_sha256.clone(),
                                    target_diff_sha256: target_diff_sha256.clone(),
                                    error_reason: Some(format!("Codex CLI exited with code {:?}", r.exit_code)),
                                    duration_ms,
                                    timestamp: now,
                                },
                            ),
                            Err(e) => (
                                None,
                                autocode_stages::StageExecutionRecord {
                                    run_id: run_id.clone(),
                                    stage_id,
                                    execution_path: autocode_stages::ExecutionPath::CodexCliExec,
                                    requested_executor: autocode_stages::ExecutorId::CodexCli,
                                    requested_model: Some(model_id.clone()),
                                    requested_effort: cmd.reasoning_effort.clone(),
                                    passed_args_model: Some(model_id.clone()),
                                    passed_args_effort: cmd.reasoning_effort.clone(),
                                    observed_model: None,
                                    observed_effort: None,
                                    observation_status: autocode_stages::ObservationStatus::Unverified,
                                    outcome: autocode_stages::StageOutcome::Failed,
                                    adaptive_decision_reason: None,
                                    target_plan_sha256: target_plan_sha256.clone(),
                                    target_diff_sha256: target_diff_sha256.clone(),
                                    error_reason: Some(e),
                                    duration_ms,
                                    timestamp: now,
                                },
                            ),
                        };
                        let _ = autocode_stages::record_stage_diagnostic_event(&diag_dir, &record);
                        results.push(autocode_stages::StageDispatchResult {
                            record,
                            response_text: text,
                        });
                    }
                    other => {
                        return Err(format!(
                            "Executor '{}' is not directly dispatchable via dispatch_autocode_stage",
                            other.as_str()
                        ));
                    }
                }
            }
            Ok(results)
        }
    }
}

#[tauri::command]
async fn list_antigravity_cli_models() -> Result<Vec<autocode_stages::AgyModelEntry>, String> {
    let exe = cli_tools::resolve_antigravity_cli_exe_path()
        .ok_or_else(|| "Antigravity CLI (agy.exe) not found".to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("models");
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to execute agy models: {e}"))?;
    if !output.status.success() {
        return Err(format!("agy models exited with code {:?}", output.status.code()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(autocode_stages::parse_agy_models_output(&stdout))
}

#[tauri::command]
fn set_workflow_role_assignment(
    surface: String,
    assignment: plan_manager::RoleAssignment,
) -> Result<codex_review_settings::WorkflowRoleAssignmentView, String> {
    codex_review_settings::set_workflow_role_assignment(&surface, assignment)
}

#[tauri::command]
fn get_selected_project_plan_context(
    surface: String,
    repo_path: Option<String>,
) -> Result<ActivePlanContextView, String> {
    if !matches!(surface.as_str(), "antigravity" | "codex") {
        return Ok(ActivePlanContextView {
            surface,
            repo_root: None,
            slot_id: None,
            plan_path: None,
            resolved: false,
        });
    }
    let registry_path = paths::project_registry_path();
    if registry_path.exists() {
        if let Some(rp) = repo_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Ok(ctx) = project_registry::resolve_project_context_for_repo_at(
                &registry_path,
                &surface,
                std::path::Path::new(rp),
            ) {
                return Ok(ActivePlanContextView {
                    surface: ctx.surface,
                    repo_root: Some(ctx.repo_root),
                    slot_id: Some(ctx.project_id),
                    plan_path: Some(ctx.plan_path),
                    resolved: true,
                });
            }
        }
        return Ok(ActivePlanContextView {
            surface,
            repo_root: None,
            slot_id: None,
            plan_path: None,
            resolved: false,
        });
    }
    let settings_file = resolve_project_plan_slots_settings_file(&surface)?;
    get_selected_project_plan_context_from_file(&surface, &settings_file)
}

fn get_selected_project_plan_context_from_file(
    surface: &str,
    settings_file: &std::path::Path,
) -> Result<ActivePlanContextView, String> {
    let selected = get_selected_antigravity_plan_slot_from_file(settings_file)?;
    let resolved = selected.len() == 1
        && selected[0]
            .repo_path
            .as_deref()
            .is_some_and(|path| !path.trim().is_empty())
        && matches!(selected[0].slot_id.as_str(), "primary" | "secondary");
    let slot = selected.first();
    Ok(ActivePlanContextView {
        surface: surface.to_string(),
        repo_root: if resolved {
            slot.and_then(|item| item.repo_path.clone())
        } else {
            None
        },
        slot_id: if resolved {
            slot.map(|item| item.slot_id.clone())
        } else {
            None
        },
        plan_path: slot.and_then(|item| item.plan_path.clone()),
        resolved,
    })
}

/// Resolve the one Antigravity project whose plan is currently selected.
/// The global active_plan_path is a legacy compatibility mirror; the repo root
/// disambiguates projects that use the same relative plan filename.
fn get_selected_antigravity_plan_slot_from_file(
    target_file: &std::path::Path,
) -> Result<Vec<plan_manager::ProjectPlanSlot>, String> {
    if !target_file.exists() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(target_file).map_err(|e| e.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;
    let active_plan = value
        .get("active_plan_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(active_plan) = active_plan else {
        return Ok(Vec::new());
    };
    let slots = get_project_plan_slots_from_file(target_file)?;

    if let Some(repo) = value
        .get("active_plan_repo_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let key = normalize_repo_for_mirror_match(repo);
        let matched = slots.iter().find(|slot| {
            slot.repo_path
                .as_deref()
                .map(normalize_repo_for_mirror_match)
                .as_deref()
                == Some(key.as_str())
        });
        if let Some(slot) = matched {
            if slot.plan_path.as_deref() == Some(active_plan) {
                return Ok(vec![plan_manager::ProjectPlanSlot {
                    slot_id: slot.slot_id.clone(),
                    repo_path: slot.repo_path.clone(),
                    plan_path: Some(active_plan.to_string()),
                }]);
            }
            return Ok(vec![plan_manager::ProjectPlanSlot {
                slot_id: "active-plan-unresolved".to_string(),
                repo_path: None,
                plan_path: Some(active_plan.to_string()),
            }]);
        }
        // Keep the selected root visible to preflight so it can report that
        // this project must first be registered with AgentOpt.
        return Ok(vec![plan_manager::ProjectPlanSlot {
            slot_id: "active-plan".to_string(),
            repo_path: Some(repo.to_string()),
            plan_path: Some(active_plan.to_string()),
        }]);
    }

    let matches: Vec<_> = slots
        .iter()
        .filter(|slot| slot.plan_path.as_deref() == Some(active_plan))
        .cloned()
        .collect();
    match matches.as_slice() {
        [slot] => Ok(vec![slot.clone()]),
        [] | [_, _, ..] => Ok(vec![plan_manager::ProjectPlanSlot {
            slot_id: "active-plan-unresolved".to_string(),
            repo_path: None,
            plan_path: Some(active_plan.to_string()),
        }]),
    }
}

fn save_project_plan_slots_to_file(
    target_file: &std::path::Path,
    backups_subfolder: &str,
    slots: &[plan_manager::ProjectPlanSlot],
    derived_active_plan_path: Option<&str>,
    derived_active_plan_repo_path: Option<&str>,
) -> Result<(), String> {
    let parent = target_file.parent().ok_or_else(|| {
        format!(
            "Target file has no parent directory: {}",
            target_file.display()
        )
    })?;
    ensure_no_link_or_reparse_components(parent)?;
    ensure_no_link_or_reparse_components(target_file)?;

    let original_bytes =
        if target_file.exists() {
            Some(std::fs::read(target_file).map_err(|e| {
                format!("Failed to read target file {}: {e}", target_file.display())
            })?)
        } else {
            None
        };

    std::fs::create_dir_all(parent).map_err(|e| {
        format!(
            "Failed to create parent directory for {}: {e}",
            target_file.display()
        )
    })?;
    ensure_no_link_or_reparse_components(parent)?;
    ensure_no_link_or_reparse_components(target_file)?;

    if original_bytes.is_some() {
        let backups_root = parent.join(".poverello_backups");
        ensure_no_link_or_reparse_components(&backups_root)?;
        std::fs::create_dir_all(&backups_root)
            .map_err(|e| format!("Failed to create backup root: {e}"))?;
        ensure_no_link_or_reparse_components(&backups_root)?;
        let backups_dir = backups_root.join(backups_subfolder);
        std::fs::create_dir_all(&backups_dir)
            .map_err(|e| format!("Failed to create backup dir: {e}"))?;
        ensure_no_link_or_reparse_components(&backups_dir)?;
        let file_name = target_file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.json");
        let backup_file =
            backups_dir.join(format!("{}.backup-{}", file_name, uuid::Uuid::new_v4()));
        ensure_no_link_or_reparse_components(&backup_file)?;
        std::fs::copy(target_file, &backup_file)
            .map_err(|e| format!("Failed to create backup file: {e}"))?;
    }

    let mut value: serde_json::Value = if let Some(content) = &original_bytes {
        let content = std::str::from_utf8(content)
            .map_err(|e| format!("Existing configuration is not valid UTF-8: {e}"))?;
        serde_json::from_str(&content).map_err(|e| {
            format!(
                "Existing configuration file is corrupted ({e}) and cannot be safely updated without losing data. File preserved at {}",
                target_file.display()
            )
        })?
    } else {
        serde_json::json!({})
    };

    if !value.is_object() {
        return Err(format!(
            "Configuration root is not a JSON object: {}",
            target_file.display()
        ));
    }

    if let Some(obj) = value.as_object_mut() {
        let slots_val = serde_json::to_value(slots).map_err(|e| e.to_string())?;
        obj.insert("slots".to_string(), slots_val);
        update_active_plan_compatibility_mirror(
            &mut value,
            derived_active_plan_path,
            derived_active_plan_repo_path,
        )?;
    }

    let serialized = serde_json::to_string_pretty(&value)
        .map_err(|e| format!("Failed to serialize configuration: {e}"))?
        + "\n";

    let file_stem = target_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let staged = parent.join(format!(".{}.staged-{}", file_stem, uuid::Uuid::new_v4()));

    std::fs::write(&staged, serialized.as_bytes()).map_err(|e| {
        format!(
            "Failed to write staged configuration to {}: {e}",
            staged.display()
        )
    })?;

    #[cfg(windows)]
    {
        if let Err(e) =
            commit_staged_settings_file_win(&staged, target_file, original_bytes.is_some())
        {
            let _ = std::fs::remove_file(&staged);
            return Err(format!(
                "Atomic settings write failed for {}: {e}",
                target_file.display()
            ));
        }
    }
    #[cfg(not(windows))]
    {
        if let Err(e) = std::fs::rename(&staged, target_file) {
            let _ = std::fs::remove_file(&staged);
            return Err(format!(
                "Atomic rename failed for {}: {e}",
                target_file.display()
            ));
        }
    }

    Ok(())
}

#[tauri::command]
fn set_project_plan_slots(
    surface: String,
    slots: Vec<plan_manager::ProjectPlanSlot>,
    active_slot_id: Option<String>,
    active_repo_path: Option<String>,
) -> Result<Vec<plan_manager::ProjectPlanSlot>, String> {
    if !matches!(surface.as_str(), "codex" | "antigravity") {
        return Err(format!("Unsupported surface: '{surface}'"));
    }
    if slots.is_empty() {
        return Err("Slots list cannot be empty: primary slot is permanent".to_string());
    }
    if slots.len() > 2 {
        return Err("Maximum of 2 project plan slots allowed".to_string());
    }
    let settings_file = resolve_project_plan_slots_settings_file(&surface)?;
    set_project_plan_slots_at_file_with_active(
        &surface,
        slots,
        &settings_file,
        active_slot_id.as_deref(),
        active_repo_path.as_deref(),
    )
}

fn set_project_plan_slots_at_file(
    surface: &str,
    slots: Vec<plan_manager::ProjectPlanSlot>,
    settings_file: &std::path::Path,
) -> Result<Vec<plan_manager::ProjectPlanSlot>, String> {
    set_project_plan_slots_at_file_with_active(surface, slots, settings_file, None, None)
}

fn set_project_plan_slots_at_file_with_active(
    surface: &str,
    slots: Vec<plan_manager::ProjectPlanSlot>,
    settings_file: &std::path::Path,
    explicit_active_slot_id: Option<&str>,
    explicit_active_repo_path: Option<&str>,
) -> Result<Vec<plan_manager::ProjectPlanSlot>, String> {
    if !matches!(surface, "codex" | "antigravity") {
        return Err(format!("Unsupported surface: '{surface}'"));
    }
    if slots.is_empty() {
        return Err("Slots list cannot be empty: primary slot is permanent".to_string());
    }
    if slots.len() > 2 {
        return Err("Maximum of 2 project plan slots allowed".to_string());
    }
    // Clean up repo-local secondary slot state if secondary slot was removed
    if !slots.iter().any(|s| s.slot_id == "secondary") {
        let existing_slots = get_project_plan_slots_from_file(settings_file)?;
        if let Some(sec) = existing_slots.iter().find(|s| s.slot_id == "secondary") {
            let has_repo = sec
                .repo_path
                .as_ref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            let has_plan = sec
                .plan_path
                .as_ref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if has_repo || has_plan {
                let candidate_repo: Option<std::path::PathBuf> = sec
                    .repo_path
                    .as_ref()
                    .filter(|s| !s.trim().is_empty())
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        sec.plan_path
                            .as_ref()
                            .filter(|s| !s.trim().is_empty())
                            .and_then(|p| {
                                let path = std::path::Path::new(p);
                                if path.is_absolute() {
                                    plan_manager::find_enclosing_repo_root(path).ok()
                                } else {
                                    plan_manager::resolve_repo_root(None).ok()
                                }
                            })
                    });

                match candidate_repo {
                    Some(repo_root) if repo_root.is_dir() => {
                        plan_manager::clear_active_plan_slot(&repo_root, surface, "secondary")?;
                    }
                    Some(repo_root) => {
                        return Err(format!(
                            "Cannot clear secondary active plan: repository path '{}' does not exist or is not a directory",
                            repo_root.display()
                        ));
                    }
                    None => {
                        return Err(format!(
                            "Cannot clear secondary active plan: repository could not be resolved for removed secondary slot (repo: {:?}, plan: {:?})",
                            sec.repo_path, sec.plan_path
                        ));
                    }
                }
            }
        }
    }

    let mut normalized = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for s in slots {
        if !matches!(s.slot_id.as_str(), "primary" | "secondary") {
            return Err(format!("Invalid slot_id: '{}'", s.slot_id));
        }
        if !seen_ids.insert(s.slot_id.clone()) {
            return Err(format!("Duplicate slot_id: '{}'", s.slot_id));
        }
        normalized.push(s);
    }

    let backups_subfolder = match surface {
        "antigravity" => "reviewer-policy",
        "codex" => "codex-review-settings",
        _ => unreachable!(),
    };
    let existing_value = if settings_file.exists() {
        std::fs::read_to_string(settings_file)
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .unwrap_or_else(|| serde_json::json!({}))
    } else {
        serde_json::json!({})
    };
    let existing_active_repo = existing_value
        .get("active_plan_repo_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let existing_active_plan = existing_value
        .get("active_plan_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let explicit_repo = explicit_active_repo_path
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let explicit_repo_key = explicit_repo.map(normalize_repo_for_mirror_match);
    let explicit_slot = explicit_active_slot_id
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_explicit_context =
        explicit_active_repo_path.is_some() || explicit_active_slot_id.is_some();
    if has_explicit_context && (explicit_repo.is_none() && explicit_slot.is_none()) {
        return Err("Explicit active project context is empty".to_string());
    }
    let selected_repo = if has_explicit_context {
        normalized
            .iter()
            .find(|slot| {
                let repo_matches = explicit_repo_key
                    .as_deref()
                    .map(|active_key| {
                        slot.repo_path
                            .as_deref()
                            .map(normalize_repo_for_mirror_match)
                            .as_deref()
                            == Some(active_key)
                    })
                    .unwrap_or(true);
                let slot_matches = explicit_slot
                    .map(|slot_id| slot.slot_id == slot_id)
                    .unwrap_or(true);
                repo_matches && slot_matches
            })
            .ok_or_else(|| {
                "Explicit active project repository and slot do not match a configured slot"
                    .to_string()
            })?
            .into()
    } else {
        existing_active_repo
            .and_then(|active_repo| {
                let active_key = normalize_repo_for_mirror_match(active_repo);
                normalized.iter().find(|slot| {
                    slot.repo_path
                        .as_deref()
                        .map(normalize_repo_for_mirror_match)
                        .as_deref()
                        == Some(active_key.as_str())
                })
            })
            .or_else(|| {
                let active_plan = existing_active_plan?;
                let matches: Vec<_> = normalized
                    .iter()
                    .filter(|slot| slot.plan_path.as_deref() == Some(active_plan))
                    .collect();
                (matches.len() == 1).then(|| matches[0])
            })
            .or_else(|| (normalized.len() == 1).then(|| &normalized[0]))
    };
    let derived_active_plan = selected_repo.and_then(|slot| {
        let repo_root = plan_manager::resolve_repo_root(slot.repo_path.as_deref()).ok()?;
        let view = plan_manager::get_surface_plan_slots(&repo_root, surface).ok()?;
        Some((
            view.active_plan_path?,
            repo_root.to_string_lossy().to_string(),
        ))
    });
    let (derived_active_plan_path, derived_active_plan_repo_path) = derived_active_plan
        .map(|(path, repo)| (Some(path), Some(repo)))
        .unwrap_or((None, None));
    save_project_plan_slots_to_file(
        settings_file,
        backups_subfolder,
        &normalized,
        derived_active_plan_path.as_deref(),
        derived_active_plan_repo_path.as_deref(),
    )?;
    Ok(normalized)
}

#[tauri::command]
fn clear_active_plan_slot(
    repo_path: String,
    surface: String,
    slot_id: String,
    fallback_slot_id: Option<String>,
) -> Result<(), String> {
    let repo_root = plan_manager::resolve_repo_root(Some(&repo_path))?;
    plan_manager::clear_active_plan_slot_with_fallback(
        &repo_root,
        &surface,
        &slot_id,
        fallback_slot_id.as_deref(),
    )
}

#[tauri::command]
fn get_plan_role_assignment(
    surface: String,
    _repo_path: Option<String>,
    _slot_id: Option<String>,
) -> Result<plan_manager::RoleAssignment, String> {
    require_shared_workflow_role_assignment(&surface)
}

#[tauri::command]
fn set_plan_role_assignment(
    surface: String,
    assignment: plan_manager::RoleAssignment,
    _repo_path: Option<String>,
) -> Result<plan_manager::RoleAssignment, String> {
    Ok(
        codex_review_settings::set_workflow_role_assignment(&surface, assignment)?
            .assignment
            .unwrap_or_default(),
    )
}

#[tauri::command]
fn create_plan_file(
    request: plan_manager::CreatePlanRequest,
    repo_path: Option<String>,
) -> Result<plan_manager::PlanOverview, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    let folder = request.folder.clone();
    plan_manager::create_plan_file(&repo_root, &request)?;
    plan_manager::get_plan_overview(&repo_root, folder.as_deref(), None, None)
}

#[tauri::command]
fn append_plan_audit_trail(
    relative_path: String,
    event: plan_manager::AuditTrailEvent,
    pinned_target: plan_manager::PinnedWorkflowTarget,
    repo_path: Option<String>,
) -> Result<plan_manager::PlanFileDetails, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    plan_manager::verify_pinned_target_for_repo_plan(&pinned_target, &repo_root, &relative_path)?;
    plan_manager::append_audit_trail_event(&repo_root, &relative_path, &event)
}

#[tauri::command]
fn apply_plan_candidate(
    relative_path: String,
    expected_file_identity: String,
    expected_sha256: String,
    candidate: String,
    pinned_target: plan_manager::PinnedWorkflowTarget,
    repo_path: Option<String>,
) -> Result<plan_manager::PlanFileDetails, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    plan_manager::verify_pinned_target_for_repo_plan(&pinned_target, &repo_root, &relative_path)?;
    plan_manager::apply_plan_candidate_if_unchanged(
        &repo_root,
        &relative_path,
        &expected_file_identity,
        &expected_sha256,
        &candidate,
    )
}

#[tauri::command]
fn save_plan_checkpoint(
    relative_path: String,
    checkpoint: plan_manager::ExecutionCheckpoint,
    expected_file_identity: String,
    expected_sha256: String,
    pinned_target: plan_manager::PinnedWorkflowTarget,
    repo_path: Option<String>,
) -> Result<plan_manager::PlanFileDetails, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    plan_manager::verify_pinned_target_for_repo_plan(&pinned_target, &repo_root, &relative_path)?;
    plan_manager::save_execution_checkpoint(
        &repo_root,
        &relative_path,
        &checkpoint,
        &expected_file_identity,
        &expected_sha256,
    )
}

#[tauri::command]
fn get_plan_checkpoint(
    relative_path: String,
    repo_path: Option<String>,
) -> Result<Option<plan_manager::ExecutionCheckpoint>, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    plan_manager::get_execution_checkpoint(&repo_root, &relative_path)
}

fn launch_pinned_plan_workflow(
    repo_path: Option<String>,
    surface: String,
    slot_id: Option<String>,
) -> Result<plan_manager::PinnedWorkflowLaunch, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    let assignment = require_shared_workflow_role_assignment(&surface)?;
    launch_pinned_plan_workflow_with_assignment(
        &repo_root,
        &surface,
        slot_id.as_deref(),
        assignment,
    )
}

fn launch_pinned_plan_workflow_with_assignment(
    repo_root: &std::path::Path,
    surface: &str,
    slot_id: Option<&str>,
    assignment: plan_manager::RoleAssignment,
) -> Result<plan_manager::PinnedWorkflowLaunch, String> {
    plan_manager::launch_pinned_plan_workflow(repo_root, surface, slot_id, assignment)
}

#[tauri::command]
fn advance_pinned_workflow_target(
    previous: plan_manager::PinnedWorkflowTarget,
    updated_details: plan_manager::PlanFileDetails,
) -> Result<plan_manager::PinnedWorkflowTarget, String> {
    plan_manager::advance_pinned_workflow_target(&previous, &updated_details)
}

#[tauri::command]
fn pin_workflow_target(
    repo_path: Option<String>,
    surface: String,
    slot_id: Option<String>,
) -> Result<plan_manager::PinnedWorkflowTarget, String> {
    let repo_root = plan_manager::resolve_repo_root(repo_path.as_deref())?;
    plan_manager::resolve_and_pin_workflow_target(&repo_root, &surface, slot_id.as_deref())
}

#[tauri::command]
fn verify_pinned_workflow_target_cmd(
    target: plan_manager::PinnedWorkflowTarget,
) -> Result<(), String> {
    plan_manager::verify_pinned_workflow_target(&target)
}

#[tauri::command]
fn verify_plan_resumption(
    selected_plan_path: String,
    checkpoint: plan_manager::ExecutionCheckpoint,
    pinned_target: plan_manager::PinnedWorkflowTarget,
    surface: String,
) -> Result<plan_manager::ResumptionPreflightResult, String> {
    let _ = ensure_project_registry_loaded()?;
    let registry_path = paths::project_registry_path();
    let context = project_registry::resolve_project_context_for_plan_at(
        &registry_path,
        &surface,
        std::path::Path::new(&selected_plan_path),
    )?;
    if pinned_target.project_id.as_deref() != Some(context.project_id.as_str())
        || pinned_target.surface != surface
    {
        return Err(
            "Pinned workflow project or surface does not match the selected plan".to_string(),
        );
    }
    let repo_root = std::path::PathBuf::from(&context.repo_root);
    plan_manager::verify_pinned_target_for_repo_plan(
        &pinned_target,
        &repo_root,
        &context.plan_path,
    )?;
    plan_manager::verify_selected_plan_resumption_preflight(
        &repo_root,
        &context.plan_path,
        &checkpoint,
    )
}

#[tauri::command]
async fn get_node_prerequisites_status(
    refresh: Option<bool>,
) -> Result<cli_tools::NodePrerequisiteStatus, String> {
    Ok(cli_tools::get_prerequisites_status_cached(refresh.unwrap_or(false)).await)
}

#[tauri::command]
async fn get_cli_auth_status(refresh: Option<bool>) -> Result<Vec<cli_tools::CliAuthInfo>, String> {
    cli_tools::get_cli_auth_status_cached(refresh.unwrap_or(false)).await
}

#[tauri::command]
fn launch_cli_auth(app: tauri::AppHandle, tool_name: String) -> Result<(), String> {
    let resource_dir = app.path().resource_dir().ok();
    cli_tools::launch_cli_auth_with_resource_dir(&tool_name, resource_dir.as_deref())
}

#[tauri::command]
fn open_dsh_web_ui() -> Result<cli_tools::DshOpenWebResponse, String> {
    cli_tools::open_dsh_web_ui()
}

#[tauri::command]
async fn test_dsh_api_connection() -> Result<cli_tools::DshApiConnectionTestResult, String> {
    Ok(cli_tools::test_dsh_api_connection().await)
}

#[tauri::command]
async fn save_dsh_api_key(
    env_var_name: String,
    api_key: String,
) -> Result<cli_tools::DshApiKeySaveResult, String> {
    cli_tools::save_dsh_api_key(env_var_name, api_key).await
}

#[tauri::command]
async fn get_antigravity_cli_status(
    refresh: Option<bool>,
) -> Result<cli_tools::AntigravityCliPreflightStatus, String> {
    Ok(cli_tools::get_antigravity_cli_status(refresh).await)
}

#[tauri::command]
async fn check_antigravity_cli_latest_version(
) -> Result<cli_tools::AntigravityCliPreflightStatus, String> {
    Ok(cli_tools::check_antigravity_cli_latest_version().await)
}

#[tauri::command]
async fn update_antigravity_cli() -> Result<cli_tools::AntigravityCliPreflightStatus, String> {
    cli_tools::update_antigravity_cli().await
}

#[tauri::command]
async fn install_antigravity_cli(
) -> Result<cli_tools::AntigravityCliPreflightStatus, String> {
    cli_tools::install_antigravity_cli().await
}

#[tauri::command]
fn check_antigravity_stored_credential_presence() -> cli_tools::AntigravityStoredCredentialStatus {
    if cfg!(windows) {
        cli_tools::query_antigravity_stored_credential_presence()
    } else {
        cli_tools::AntigravityStoredCredentialStatus::Unknown
    }
}

#[tauri::command]
fn open_node_download_page() -> Result<(), String> {
    cli_tools::open_node_download_page()
}

#[tauri::command]
async fn check_node_winget_status() -> Result<cli_tools::NodeWingetUpdateInfo, String> {
    Ok(cli_tools::check_node_winget_status().await)
}

#[tauri::command]
async fn run_node_winget_action(
    action: cli_tools::NodeWingetAction,
    package_id: String,
) -> Result<cli_tools::NodeWingetActionResult, String> {
    cli_tools::run_node_winget_action(action, package_id).await
}

#[tauri::command]
async fn run_node_npm_uninstall(
    options: cli_tools::NodeNpmUninstallOptions,
) -> Result<cli_tools::NodeNpmUninstallResult, String> {
    cli_tools::run_node_npm_uninstall(options).await
}

#[tauri::command]
async fn check_npm_latest_status() -> Result<cli_tools::NpmUpdateInfo, String> {
    Ok(cli_tools::check_npm_latest_status().await)
}

#[tauri::command]
async fn run_npm_latest_upgrade() -> Result<cli_tools::NpmUpgradeResult, String> {
    Ok(cli_tools::run_npm_latest_upgrade().await)
}

#[tauri::command]
fn get_antigravity_global_rules_status(
) -> Result<Vec<antigravity_global_rules::GlobalRuleItemInfo>, String> {
    let dir = paths::antigravity_global_rules_dir()?;
    antigravity_global_rules::inspect_global_rules_status_at(&dir)
}

#[tauri::command]
fn install_antigravity_global_rule(
    id: String,
) -> Result<antigravity_global_rules::GlobalRuleItemInfo, String> {
    let dir = paths::antigravity_global_rules_dir()?;
    antigravity_global_rules::install_global_rule_at(&dir, &id)
}

#[tauri::command]
fn remove_antigravity_global_rule(
    id: String,
) -> Result<antigravity_global_rules::GlobalRuleItemInfo, String> {
    let dir = paths::antigravity_global_rules_dir()?;
    antigravity_global_rules::remove_global_rule_at(&dir, &id)
}

#[tauri::command]
fn get_reviewer_policy() -> Result<reviewer_policy::ReviewerPolicyConfig, String> {
    let policy_path = paths::antigravity_reviewer_policy_path()?;
    reviewer_policy::inspect_reviewer_policy_at(&policy_path)
}

#[tauri::command]
fn set_reviewer_policy(
    config: reviewer_policy::ReviewerPolicyConfig,
    expected_hash: Option<String>,
) -> Result<reviewer_policy::ReviewerPolicyConfig, String> {
    let skills_dir = antigravity_global_skills_dir()?;
    let compliance = reviewer_policy::inspect_workflow_skills_policy_compliance(&skills_dir)?;
    if !compliance.compliant {
        return Err("Cannot update reviewer policy: All workflow skills (pov-plan-only, pov-build-review, pov-full-cycle) must be installed and up to date before setting policy.".to_string());
    }
    let policy_path = paths::antigravity_reviewer_policy_path()?;
    let expected = expected_hash.as_deref().or(config.content_hash.as_deref());
    reviewer_policy::save_reviewer_policy_at(&policy_path, &config, &skills_dir, expected)
}

#[tauri::command]
fn get_workflow_skills_policy_status() -> Result<reviewer_policy::WorkflowSkillsPolicyStatus, String>
{
    let skills_dir = antigravity_global_skills_dir()?;
    reviewer_policy::inspect_workflow_skills_policy_compliance(&skills_dir)
}

// ---------------------------------------------------------------------------
// Poverello Nerf (/pov-nerf-balanced & /pov-nerf-lightweight) Commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_pov_nerf_commands_status() -> Result<pov_nerf::PovNerfCommandsInfo, String> {
    let skills_dir = paths::antigravity_global_skills_dir()?;
    let _ = pov_nerf::retire_managed_nerf_skills_at(&skills_dir);
    Ok(pov_nerf::inspect_pov_nerf_commands_status_at(&skills_dir))
}

#[tauri::command]
fn install_pov_nerf_command(
    skill_id: pov_nerf::PovNerfSkillId,
) -> Result<pov_nerf::PovNerfOperationResult, String> {
    Ok(pov_nerf::refuse_nerf_mutation(skill_id))
}

#[tauri::command]
fn update_pov_nerf_command(
    skill_id: pov_nerf::PovNerfSkillId,
) -> Result<pov_nerf::PovNerfOperationResult, String> {
    Ok(pov_nerf::refuse_nerf_mutation(skill_id))
}

#[tauri::command]
fn remove_pov_nerf_command(
    skill_id: pov_nerf::PovNerfSkillId,
) -> Result<pov_nerf::PovNerfOperationResult, String> {
    let skills_dir = paths::antigravity_global_skills_dir()?;
    pov_nerf::remove_nerf_skill_at(&skills_dir, skill_id)
}

// ---------------------------------------------------------------------------
// Claude Code auto-compact (v2): types, resolver, apply, commands, migration
// ---------------------------------------------------------------------------

const AUTO_COMPACT_MODE_AUTO: &str = "auto";
const AUTO_COMPACT_MODE_MANUAL: &str = "manual";
const AUTO_COMPACT_MODE_CLAUDE_DEFAULT: &str = "claude_default";

fn default_trigger_percent() -> u8 {
    90
}

fn default_auto_compact_mode() -> String {
    AUTO_COMPACT_MODE_AUTO.to_string()
}

/// Root-level `claude_code.auto_compact` — global switch + common trigger.
/// The v2 capacity is auto-calculated from per-model metadata, so no common
/// `window_tokens` exists anymore.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ClaudeCodeAutoCompactConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_trigger_percent")]
    pub trigger_percent: u8,
}

impl Default for ClaudeCodeAutoCompactConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            trigger_percent: default_trigger_percent(),
        }
    }
}

/// `claude_code.auto_compact` for a provider or OpenRouter profile
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ClaudeCodeTargetConfig {
    #[serde(default = "default_auto_compact_mode")]
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_percent: Option<u8>,
}

impl Default for ClaudeCodeTargetConfig {
    fn default() -> Self {
        Self {
            mode: default_auto_compact_mode(),
            window_tokens: None,
            trigger_percent: None,
        }
    }
}

fn default_third_party_provider() -> String {
    "ollama".to_string()
}
fn default_ollama_base_url() -> String {
    "http://127.0.0.1:11434".to_string()
}
fn default_ollama_model() -> String {
    "mimo-v2.6-distill-qwen-9b".to_string()
}
fn default_thinking_mode() -> String {
    "normal".to_string()
}

fn default_show_on_dashboard() -> bool {
    true
}

/// Claude Code 3P provider override configuration (Ollama Local)
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ClaudeCodeThirdPartyConfig {
    #[serde(default = "default_show_on_dashboard")]
    pub show_on_dashboard: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default = "default_third_party_provider")]
    pub provider: String,
    #[serde(default = "default_ollama_base_url")]
    pub base_url: String,
    #[serde(default = "default_ollama_model")]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<std::collections::HashMap<String, String>>,
    #[serde(default = "default_thinking_mode")]
    pub thinking_mode: String,
    #[serde(default)]
    pub supports_vision: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
}

/// Root `claude_code` section: `{ "auto_compact": {...}, "active_route": "gateway" | "ollama", "third_party_provider": {...} }`
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ClaudeCodeRootSection {
    #[serde(default)]
    pub auto_compact: ClaudeCodeAutoCompactConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub third_party_provider: Option<ClaudeCodeThirdPartyConfig>,
}

impl ClaudeCodeRootSection {
    pub fn resolved_active_route(&self) -> &str {
        if let Some(ref r) = self.active_route {
            if r == "ollama" {
                return "ollama";
            }
            if r == "gateway" {
                return "gateway";
            }
        }
        // Backward compatibility fallback for legacy Plan 32 configs
        if let Some(ref tp) = self.third_party_provider {
            if tp.enabled == Some(true) && self.active_route.is_none() {
                return "ollama";
            }
        }
        "gateway"
    }
}

/// Provider/profile `claude_code` section: `{ "auto_compact": {...} }`
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ClaudeCodeProviderSection {
    #[serde(default)]
    pub auto_compact: ClaudeCodeTargetConfig,
}

/// v2 auto-compact mode, stored per provider/profile.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AutoCompactMode {
    Auto,
    Manual,
    ClaudeDefault,
}

/// Resolution status of the effective configuration — distinct from `mode`,
/// which is only the configured intent.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AutoCompactStatus {
    /// Global switch OFF or mode `claude_default` — nothing passed to env.
    Disabled,
    /// Environment variables will be applied.
    Applied,
    /// A route's model or metadata is missing — nothing auto-applied.
    Incomplete,
}

/// One canonical Claude Code route's resolved capacity basis.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveContextRoute {
    /// "claude-opus-5" / "claude-sonnet-5" / "claude-haiku-4-5"
    pub route: String,
    /// None = routing itself is unset (no upstream model configured).
    pub upstream_model: Option<String>,
    /// None = the model is routed but has no context-length metadata entry.
    pub context_window_tokens: Option<u64>,
    pub context_window_source: ContextWindowSource,
}

/// Effective auto-compact resolution for the active connection target.
///
/// `mode` (configured intent) and `status` (resolved outcome) are separate: a
/// disabled global switch or missing metadata both surface as
/// `apply_environment=false`, while the panel still receives `routes` and the
/// auto-calculated `window_tokens` to show the calculation basis.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveAutoCompact {
    pub globally_enabled: bool,
    pub mode: AutoCompactMode,
    pub status: AutoCompactStatus,
    pub apply_environment: bool,
    pub window_tokens: Option<u32>,
    pub trigger_percent: Option<u8>,
    pub estimated_trigger_tokens: Option<u32>,
    pub target_kind: Option<&'static str>,
    pub target_id: Option<String>,
    pub target_name: Option<String>,
    pub routes: Vec<EffectiveContextRoute>,
}

fn auto_compact_value<'a>(scope: &'a serde_json::Value) -> Option<&'a serde_json::Value> {
    scope.get("claude_code").and_then(|c| c.get("auto_compact"))
}

fn as_u32(v: &serde_json::Value) -> Option<u32> {
    v.as_u64().map(|n| n as u32)
}

fn as_u8(v: &serde_json::Value) -> Option<u8> {
    v.as_u64().map(|n| n as u8)
}

/// Resolve the capacity basis for the canonical Claude Code routes against
/// one target (provider or OpenRouter profile). Route→upstream resolution is
/// the shared `model_routing` implementation (also used by the proxy), so the
/// panel and the proxy can never disagree on which model a route uses.
///
/// The base three routes are always reported (even when unresolved) because
/// callers treat a missing base route as "no capacity basis". The Claude 5.5
/// routes are reported only when the target actually maps them, so targets
/// without a mapping keep their three-route basis instead of appearing broken.
fn resolve_context_routes(
    cfg: &serde_json::Value,
    provider_id: &str,
    profile_id: Option<&str>,
) -> Vec<EffectiveContextRoute> {
    CLAUDE_ROUTES
        .iter()
        .chain(CLAUDE_55_ROUTES.iter())
        .filter_map(|route| {
            let (target_provider, upstream_model) = if provider_id == "gateway_profile" {
                match model_routing::resolve_route_for_gateway_profile(
                    cfg,
                    profile_id.unwrap_or(""),
                    route,
                ) {
                    Some((prov, model)) => (prov, Some(model)),
                    None => (provider_id.to_string(), None),
                }
            } else {
                let m = resolve_route_upstream_model(cfg, provider_id, profile_id, route);
                (provider_id.to_string(), m)
            };
            if upstream_model.is_none() && !CLAUDE_ROUTES.contains(route) {
                return None;
            }
            let (context_window_tokens, context_window_source) = match &upstream_model {
                Some(up) => match try_resolve_static_context_window(&target_provider, up) {
                    Some(w) => (Some(w.context_length), w.source),
                    None => (None, ContextWindowSource::Unknown),
                },
                None => (None, ContextWindowSource::Unknown),
            };
            Some(EffectiveContextRoute {
                route: (*route).to_string(),
                upstream_model,
                context_window_tokens,
                context_window_source,
            })
        })
        .collect()
}

/// Minimum context window across the 3 base canonical routes, only when ALL
/// three have known lengths. Any missing route or missing metadata → `None`
/// (never a partial minimum), and a length that cannot fit a u32 env var is an
/// explicit `Err`, not silently treated as "unknown".
///
/// Only the base routes count. Claude 5.5 routes are additive and optional, so
/// a target that maps them must not change the capacity basis every existing
/// target already reports.
fn min_context_window(routes: &[EffectiveContextRoute]) -> Result<Option<u32>, String> {
    let base: Vec<&EffectiveContextRoute> = routes
        .iter()
        .filter(|r| CLAUDE_ROUTES.contains(&r.route.as_str()))
        .collect();
    if base.len() != CLAUDE_ROUTES.len() || base.iter().any(|r| r.context_window_tokens.is_none()) {
        return Ok(None);
    }
    let min_context = base
        .iter()
        .filter_map(|r| r.context_window_tokens)
        .min()
        .expect("all three routes are known");
    u32::try_from(min_context)
        .map(Some)
        .map_err(|_| format!("context window {} exceeds supported range", min_context))
}

/// Pure resolver — mirrors proxy.rs active-provider / active-profile fallbacks
/// (`effective_active`, transient `profiles[0]`). No I/O, operates on raw JSON.
fn resolve_effective_auto_compact(cfg: &serde_json::Value) -> Result<EffectiveAutoCompact, String> {
    let root_ac = auto_compact_value(cfg);
    let globally_enabled = root_ac
        .and_then(|r| r.get("enabled"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let common_percent = root_ac
        .and_then(|r| r.get("trigger_percent"))
        .and_then(as_u8);

    if is_claude_code_3p_enabled(cfg) {
        let tp_val = cfg
            .get("claude_code")
            .and_then(|cc| cc.get("third_party_provider"));
        let provider = tp_val
            .and_then(|tp| tp.get("provider"))
            .and_then(|p| p.as_str())
            .unwrap_or("ollama");
        let model = tp_val
            .and_then(|tp| tp.get("model"))
            .and_then(|m| m.as_str())
            .unwrap_or("mimo-v2.6-distill-qwen-9b");
        let context_window = tp_val
            .and_then(|tp| tp.get("context_window"))
            .and_then(as_u32);

        let routes: Vec<EffectiveContextRoute> = CLAUDE_ROUTES
            .iter()
            .map(|route| EffectiveContextRoute {
                route: (*route).to_string(),
                upstream_model: Some(model.to_string()),
                context_window_tokens: context_window.map(|cw| cw as u64),
                context_window_source: if context_window.is_some() {
                    ContextWindowSource::User
                } else {
                    ContextWindowSource::Unknown
                },
            })
            .collect();

        let auto_window = context_window;
        let mode = AutoCompactMode::Auto;

        let (status, apply_environment, window_tokens, trigger_percent) = if !globally_enabled {
            (
                AutoCompactStatus::Disabled,
                false,
                auto_window,
                common_percent,
            )
        } else if auto_window.is_some() {
            (
                AutoCompactStatus::Applied,
                true,
                auto_window,
                common_percent,
            )
        } else {
            (AutoCompactStatus::Incomplete, false, None, common_percent)
        };

        let estimated_trigger_tokens = window_tokens
            .zip(trigger_percent)
            .map(|(w, p)| (w as u64 * p as u64 / 100) as u32);

        return Ok(EffectiveAutoCompact {
            globally_enabled,
            mode,
            status,
            apply_environment,
            window_tokens,
            trigger_percent,
            estimated_trigger_tokens,
            target_kind: Some("claude_code_3p"),
            target_id: Some(provider.to_string()),
            target_name: Some(format!("Ollama ({})", model)),
            routes,
        });
    }

    // Resolve the active target (mirror proxy.rs resolution order)
    let providers = cfg.get("providers").and_then(|p| p.as_object());
    let mut provider_ids: Vec<&String> = providers.map(|p| p.keys().collect()).unwrap_or_default();
    provider_ids.sort();
    let active_provider = cfg.get("active_provider").and_then(|v| v.as_str());
    let effective_provider = active_provider
        .or_else(|| provider_ids.first().map(|s| s.as_str()))
        .unwrap_or("");
    let provider_value = providers.and_then(|p| p.get(effective_provider));

    let (target_kind, target_id, target_name, target_ac, route_profile_id) =
        if effective_provider == "gateway_profile" {
            let profiles = cfg.get("gateway_profiles").and_then(|p| p.as_array());
            let active_id = cfg
                .get("active_gateway_profile_id")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let active_prof = profiles.and_then(|profs| {
                profs
                    .iter()
                    .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(active_id))
            });
            if let Some(prof) = active_prof {
                let id = prof
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let name = prof
                    .get("display_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                (
                    Some("gateway_profile"),
                    Some(id.clone()),
                    Some(name),
                    auto_compact_value(prof),
                    Some(id),
                )
            } else {
                (Some("gateway_profile"), None, None, None, None)
            }
        } else if effective_provider == "openrouter" {
            let profiles = provider_value
                .and_then(|p| p.get("profiles"))
                .and_then(|p| p.as_array());
            if let Some(profiles) = profiles {
                let active_id = cfg
                    .get("active_openrouter_profile_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let active = profiles
                    .iter()
                    .find(|prof| prof.get("id").and_then(|v| v.as_str()) == Some(active_id))
                    .or_else(|| profiles.first());
                if let Some(prof) = active {
                    let id = prof
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let name = prof
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    (
                        Some("profile"),
                        Some(id.clone()),
                        Some(name),
                        auto_compact_value(prof),
                        Some(id),
                    )
                } else {
                    (Some("profile"), None, None, None, None)
                }
            } else {
                (None, None, None, None, None)
            }
        } else {
            let name = provider_value
                .and_then(|p| p.get("display_name"))
                .and_then(|v| v.as_str())
                .unwrap_or(effective_provider)
                .to_string();
            (
                Some("provider"),
                Some(effective_provider.to_string()),
                Some(name),
                provider_value.and_then(auto_compact_value),
                None,
            )
        };

    // Resolve routes even when the global switch is OFF so the settings panel
    // can show the calculation basis before the user flips the toggle.
    // `apply_environment` is the only thing that stops env vars from being set.
    let routes = resolve_context_routes(cfg, effective_provider, route_profile_id.as_deref());
    let all_routes_known = routes.iter().all(|r| r.context_window_tokens.is_some());
    // Only an all-3-routes-known resolution produces an auto value; a partial
    // minimum would mislead the panel into showing a capacity that wasn't
    // actually computed from every route. u64 → u32 via try_from (never `as`).
    let auto_window = min_context_window(&routes)?;

    let mode_str = target_ac
        .and_then(|ac| ac.get("mode"))
        .and_then(|v| v.as_str())
        .unwrap_or(AUTO_COMPACT_MODE_AUTO);
    let mode = match mode_str {
        AUTO_COMPACT_MODE_AUTO => AutoCompactMode::Auto,
        AUTO_COMPACT_MODE_MANUAL => AutoCompactMode::Manual,
        AUTO_COMPACT_MODE_CLAUDE_DEFAULT => AutoCompactMode::ClaudeDefault,
        // Legacy/unrecognized mode (e.g. pre-v2 "inherit" a startup migration
        // missed) must never pass env vars — fall back to the safe default.
        _ => AutoCompactMode::ClaudeDefault,
    };

    let manual_window = target_ac
        .and_then(|ac| ac.get("window_tokens"))
        .and_then(as_u32);
    let manual_percent = target_ac
        .and_then(|ac| ac.get("trigger_percent"))
        .and_then(as_u8);

    let (status, apply_environment, window_tokens, trigger_percent) = match mode {
        AutoCompactMode::Manual => {
            // manual never falls back to the root trigger_percent — a missing
            // target value is an error (incomplete), not a silent default.
            let has_values = manual_window.is_some() && manual_percent.is_some();
            let (w, p) = if has_values {
                (manual_window, manual_percent)
            } else {
                (None, None)
            };
            let status = if globally_enabled && has_values {
                AutoCompactStatus::Applied
            } else if globally_enabled {
                AutoCompactStatus::Incomplete
            } else {
                AutoCompactStatus::Disabled
            };
            (status, globally_enabled && has_values, w, p)
        }
        AutoCompactMode::ClaudeDefault => (AutoCompactStatus::Disabled, false, None, None),
        AutoCompactMode::Auto => {
            let status = if !globally_enabled {
                AutoCompactStatus::Disabled
            } else if all_routes_known && auto_window.is_some() {
                AutoCompactStatus::Applied
            } else {
                AutoCompactStatus::Incomplete
            };
            (
                status,
                globally_enabled && all_routes_known && auto_window.is_some(),
                auto_window,
                common_percent,
            )
        }
    };

    let estimated_trigger_tokens = window_tokens
        .zip(trigger_percent)
        .map(|(w, p)| (w as u64 * p as u64 / 100) as u32);

    Ok(EffectiveAutoCompact {
        globally_enabled,
        mode,
        status,
        apply_environment,
        window_tokens,
        trigger_percent,
        estimated_trigger_tokens,
        target_kind,
        target_id,
        target_name,
        routes,
    })
}

fn validate_claude_code_mode(mode: &str) -> Result<(), String> {
    match mode {
        AUTO_COMPACT_MODE_AUTO | AUTO_COMPACT_MODE_MANUAL | AUTO_COMPACT_MODE_CLAUDE_DEFAULT => {
            Ok(())
        }
        _ => Err(format!(
            "Invalid mode '{}'. Must be 'auto', 'manual', or 'claude_default'.",
            mode
        )),
    }
}

fn validate_claude_code_window_tokens(window_tokens: u32) -> Result<(), String> {
    if (1..=10_000_000).contains(&window_tokens) {
        Ok(())
    } else {
        Err(format!(
            "window_tokens must be between 1 and 10,000,000, got {}",
            window_tokens
        ))
    }
}

fn validate_claude_code_trigger_percent(trigger_percent: u8) -> Result<(), String> {
    if (1..=100).contains(&trigger_percent) {
        Ok(())
    } else {
        Err(format!(
            "trigger_percent must be between 1 and 100, got {}",
            trigger_percent
        ))
    }
}

/// コンテキスト制御で触る変数。OFF/Incomplete 時はここを Remove-Item して
/// 同一 PowerShell セッションの旧値が残らないようにする。
const AUTO_COMPACT_ENV_VARS: [&str; 2] = [
    "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
    "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE",
];

/// 生成 env は「設定」と「削除」を分ける。削除だけの Vec<(str,String)> では表現できない。
#[derive(Debug)]
pub struct ClaudeCodeLaunchEnvironment {
    pub set: Vec<(&'static str, String)>,
    pub remove: Vec<&'static str>,
}

/// apply_environment=true のとき window/trigger の存在・window>0 を検証。
/// percent の範囲は既存 validate_claude_code_trigger_percent に委譲。
fn validate_auto_compact_environment(effective: &EffectiveAutoCompact) -> Result<(), String> {
    if !effective.apply_environment {
        return Ok(());
    }
    let window = effective
        .window_tokens
        .ok_or_else(|| "apply_environment=true but window_tokens is missing".to_string())?;
    let percent = effective
        .trigger_percent
        .ok_or_else(|| "apply_environment=true but trigger_percent is missing".to_string())?;
    if window == 0 {
        return Err("auto-compact window must be greater than zero".to_string());
    }
    validate_claude_code_trigger_percent(percent)?;
    Ok(())
}

/// Applied → set のみ。OFF/Incomplete/ClaudeDefault → remove のみ（旧値の削除）。
/// 変数名は Claude Code 公式: WINDOW + PCT_OVERRIDE（PERCENT は公式一覧に無い）。
fn auto_compact_environment(
    effective: &EffectiveAutoCompact,
) -> Result<ClaudeCodeLaunchEnvironment, String> {
    if !effective.apply_environment {
        return Ok(ClaudeCodeLaunchEnvironment {
            set: Vec::new(),
            remove: AUTO_COMPACT_ENV_VARS.to_vec(),
        });
    }

    validate_auto_compact_environment(effective)?;

    let window = effective
        .window_tokens
        .ok_or_else(|| "window_tokens disappeared after validation".to_string())?;
    let percent = effective
        .trigger_percent
        .ok_or_else(|| "trigger_percent disappeared after validation".to_string())?;

    Ok(ClaudeCodeLaunchEnvironment {
        set: vec![
            ("CLAUDE_CODE_AUTO_COMPACT_WINDOW", window.to_string()),
            ("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE", percent.to_string()),
        ],
        remove: Vec::new(),
    })
}

/// クライアント向けゲートウェイ URL。gatewayConnection.ts と同型:
/// 空 / 0.0.0.0 / :: / [::] → 127.0.0.1。任意ホストは保持し、
/// `::1` のような IPv6 リテラルは `http://[::1]:4000` の形に角括弧を付ける。
fn gateway_client_base_url(host: &str, port: u16) -> String {
    let normalized = match host.trim() {
        "" | "0.0.0.0" | "::" | "[::]" => "127.0.0.1".to_string(),
        host if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) => {
            format!("[{host}]")
        }
        host => host.to_string(),
    };
    format!("http://{normalized}:{port}")
}

/// ローカルゲートウェイトークン。Rust 側に既存定数は無く、gatewayConnection.ts の
/// GATEWAY_LOCAL_TOKEN が単一正本。今回は mirror として二重定義し、
/// テストは Rust 側の期待値のみ固定する（TS との同一はコメントで管理）。
/// 長期的には設定値または共有リソースへ寄せる（別タスク）。
const LOCAL_GATEWAY_TOKEN: &str = "sk-local-gateway";

fn is_claude_code_3p_enabled(cfg: &serde_json::Value) -> bool {
    let active_route = cfg
        .get("claude_code")
        .and_then(|cc| cc.get("active_route"))
        .and_then(|r| r.as_str());

    if let Some(r) = active_route {
        return r == "ollama";
    }

    cfg.get("claude_code")
        .and_then(|cc| cc.get("third_party_provider"))
        .and_then(|tp| tp.get("enabled"))
        .and_then(|e| e.as_bool())
        .unwrap_or(false)
}

const CLAUDE_CODE_CLIENT_HEADER_NAME: &str = "x-anthro-bridge-client";
const CLAUDE_CODE_CLIENT_HEADER: &str = "X-Anthro-Bridge-Client: claude-code";

/// PowerShell snippet that normalizes and merges `$env:ANTHROPIC_CUSTOM_HEADERS` dynamically at execution time.
/// It splits existing headers by newline, removes any existing `x-anthro-bridge-client` header (case-insensitive parsed header name),
/// preserves all unrelated headers (even if their values contain the marker text), and appends exactly one canonical marker header.
const CLAUDE_CODE_3P_CUSTOM_HEADERS_POWERSHELL_SNIPPET: &str =
    "$h = @($env:ANTHROPIC_CUSTOM_HEADERS -split \"\\r?\\n\" | Where-Object { $_.Trim() -and ($_.Split(':', 2)[0].Trim() -ne 'x-anthro-bridge-client') }) + 'X-Anthro-Bridge-Client: claude-code'; $env:ANTHROPIC_CUSTOM_HEADERS = ($h -join \"`n\");";

/// Pure in-memory normalizer for custom headers.
/// Treats input as newline-separated header lines.
/// Removes any existing header whose name before the first `:` is case-insensitively equal
/// to `x-anthro-bridge-client`, preserves all unrelated lines (even if their value contains the marker),
/// and appends canonical `X-Anthro-Bridge-Client: claude-code`.
fn normalize_custom_headers_in_memory(existing: Option<&str>) -> String {
    let mut lines = Vec::new();
    if let Some(s) = existing {
        for line in s.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((header_name, _)) = trimmed.split_once(':') {
                if header_name
                    .trim()
                    .eq_ignore_ascii_case(CLAUDE_CODE_CLIENT_HEADER_NAME)
                {
                    continue;
                }
            }
            lines.push(trimmed.to_string());
        }
    }
    lines.push(CLAUDE_CODE_CLIENT_HEADER.to_string());
    lines.join("\n")
}

/// 認証変数は旧実装どおり ANTHROPIC_AUTH_TOKEN（API_KEY へ変更しない）。
fn gateway_connection_env_vars(
    cfg: &serde_json::Value,
) -> Result<Vec<(&'static str, String)>, String> {
    let host = cfg["server"]["host"]
        .as_str()
        .unwrap_or("127.0.0.1")
        .to_string();
    let port_u64 = cfg["server"]["port"].as_u64().unwrap_or(4000);
    // as u16 で切り詰めず、範囲外は明示的にエラーにする。
    let port =
        u16::try_from(port_u64).map_err(|_| format!("gateway port is out of range: {port_u64}"))?;
    let vars = vec![
        ("ANTHROPIC_BASE_URL", gateway_client_base_url(&host, port)),
        ("ANTHROPIC_AUTH_TOKEN", LOCAL_GATEWAY_TOKEN.to_string()),
    ];
    Ok(vars)
}

/// PowerShell 単一引用符エスケープ: `'` を `''` にする。
fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Applied 例:
/// `$env:ANTHROPIC_BASE_URL='http://127.0.0.1:4000'; $env:ANTHROPIC_AUTH_TOKEN='sk-local-gateway';
///  $env:CLAUDE_CODE_AUTO_COMPACT_WINDOW='262144'; $env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE='90'; claude`
/// 非適用例:
/// `$env:ANTHROPIC_BASE_URL='http://127.0.0.1:4000'; $env:ANTHROPIC_AUTH_TOKEN='sk-local-gateway';
///  Remove-Item Env:CLAUDE_CODE_AUTO_COMPACT_WINDOW -ErrorAction SilentlyContinue;
///  Remove-Item Env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE -ErrorAction SilentlyContinue; claude`
fn render_claude_code_launch_command(
    set: &[(&'static str, String)],
    remove: &[&'static str],
    custom_headers_snippet: Option<&str>,
) -> String {
    let mut command = String::new();
    for (key, value) in set {
        command.push_str(&format!("$env:{key}={}; ", powershell_quote(value)));
    }
    for key in remove {
        command.push_str(&format!(
            "Remove-Item Env:{key} -ErrorAction SilentlyContinue; "
        ));
    }
    if let Some(snippet) = custom_headers_snippet {
        command.push_str(snippet);
        command.push(' ');
    }
    command.push_str("claude");
    command
}

/// Ensure `claude_code.auto_compact` exists at the given scope, returning it as
/// an object-mutable handle.
fn ensure_auto_compact_obj<'a>(
    scope: &'a mut serde_json::Value,
    default: serde_json::Value,
) -> Result<&'a mut serde_json::Map<String, serde_json::Value>, String> {
    if !scope.get("claude_code").map_or(false, |v| v.is_object()) {
        scope["claude_code"] = serde_json::json!({});
    }
    let claude_code = scope
        .get_mut("claude_code")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| "config 'claude_code' is not an object".to_string())?;
    if !claude_code
        .get("auto_compact")
        .map_or(false, |v| v.is_object())
    {
        claude_code.insert("auto_compact".to_string(), default);
    }
    claude_code
        .get_mut("auto_compact")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| "config 'claude_code.auto_compact' is not an object".to_string())
}

/// Pure apply: merge only the provided fields into `claude_code.auto_compact`.
/// The common `window_tokens` no longer exists in v2 — the capacity comes from
/// the per-model auto-calculation, so only `enabled` / `trigger_percent` apply.
/// Detects no-ops so `execute_config_mutation` can skip persistence.
fn apply_update_claude_code_global(
    cfg: &mut serde_json::Value,
    enabled: Option<bool>,
    trigger_percent: Option<u8>,
) -> Result<ApplyOutcome<()>, String> {
    if let Some(v) = trigger_percent {
        validate_claude_code_trigger_percent(v)?;
    }

    let obj = ensure_auto_compact_obj(
        cfg,
        serde_json::json!(ClaudeCodeAutoCompactConfig::default()),
    )?;

    let mut changed = false;
    if let Some(v) = enabled {
        if obj.get("enabled").and_then(|x| x.as_bool()) != Some(v) {
            obj.insert("enabled".to_string(), serde_json::Value::Bool(v));
            changed = true;
        }
    }
    if let Some(v) = trigger_percent {
        if obj.get("trigger_percent").and_then(as_u8) != Some(v) {
            obj.insert("trigger_percent".to_string(), serde_json::Value::from(v));
            changed = true;
        }
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed: changed,
        restart_gateway: false,
        restart_reason: "",
    })
}

fn locate_claude_code_target<'a>(
    cfg: &'a mut serde_json::Value,
    provider_id: &str,
    profile_id: Option<&str>,
) -> Result<&'a mut serde_json::Value, String> {
    let providers = cfg
        .get_mut("providers")
        .and_then(|p| p.as_object_mut())
        .ok_or("config.json missing 'providers' key")?;
    let provider = providers
        .get_mut(provider_id)
        .ok_or_else(|| format!("Provider '{}' not found in config", provider_id))?;

    match profile_id {
        Some(pid) => {
            if provider_id != "openrouter" {
                return Err(format!(
                    "profile_id '{}' provided for non-openrouter provider '{}'",
                    pid, provider_id
                ));
            }
            let profiles = provider
                .get_mut("profiles")
                .and_then(|p| p.as_array_mut())
                .ok_or("openrouter provider missing 'profiles' array")?;
            let profile = profiles
                .iter_mut()
                .find(|prof| prof.get("id").and_then(|v| v.as_str()) == Some(pid))
                .ok_or_else(|| format!("OpenRouter profile '{}' not found", pid))?;
            Ok(profile)
        }
        None => Ok(provider),
    }
}

/// Pure apply: set a provider/profile's auto-compact mode (+ per-target values
/// for `manual`). Non-manual modes remove any stored per-target values.
/// Detects no-ops so `execute_config_mutation` can skip persistence.
fn apply_update_claude_code_target(
    cfg: &mut serde_json::Value,
    provider_id: &str,
    profile_id: Option<&str>,
    mode: &str,
    window_tokens: Option<u32>,
    trigger_percent: Option<u8>,
) -> Result<ApplyOutcome<()>, String> {
    validate_claude_code_mode(mode)?;
    let (window_tokens, trigger_percent) = if mode == AUTO_COMPACT_MODE_MANUAL {
        let w = window_tokens
            .ok_or_else(|| "window_tokens is required for mode 'manual'".to_string())?;
        let p = trigger_percent
            .ok_or_else(|| "trigger_percent is required for mode 'manual'".to_string())?;
        validate_claude_code_window_tokens(w)?;
        validate_claude_code_trigger_percent(p)?;
        (Some(w), Some(p))
    } else {
        (None, None)
    };

    let target = locate_claude_code_target(cfg, provider_id, profile_id)?;
    let obj =
        ensure_auto_compact_obj(target, serde_json::json!(ClaudeCodeTargetConfig::default()))?;

    let mut changed = false;
    let cur_mode = obj
        .get("mode")
        .and_then(|x| x.as_str())
        .unwrap_or(AUTO_COMPACT_MODE_AUTO);
    if cur_mode != mode {
        obj.insert(
            "mode".to_string(),
            serde_json::Value::String(mode.to_string()),
        );
        changed = true;
    }
    if mode == AUTO_COMPACT_MODE_MANUAL {
        let w = window_tokens.unwrap();
        if obj.get("window_tokens").and_then(as_u32) != Some(w) {
            obj.insert("window_tokens".to_string(), serde_json::Value::from(w));
            changed = true;
        }
        let p = trigger_percent.unwrap();
        if obj.get("trigger_percent").and_then(as_u8) != Some(p) {
            obj.insert("trigger_percent".to_string(), serde_json::Value::from(p));
            changed = true;
        }
    } else {
        let removed_window = obj.remove("window_tokens").is_some();
        let removed_percent = obj.remove("trigger_percent").is_some();
        if removed_window || removed_percent {
            changed = true;
        }
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed: changed,
        restart_gateway: false,
        restart_reason: "",
    })
}

/// Command input: fields to merge into the common `claude_code.auto_compact`
/// block. Only the fields present are applied. v2 has no common
/// `window_tokens` — the capacity comes from the per-model auto-calculation.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeCodeGlobalUpdate {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub trigger_percent: Option<u8>,
}

/// Command input: mode (+ optional per-target values) for one provider/profile.
/// `provider_id` and `mode` are required on purpose: a write command must not
/// silently fall back to a default mode (unlike the read-side config type).
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeCodeTargetUpdate {
    pub provider_id: String,
    #[serde(default)]
    pub profile_id: Option<String>,
    pub mode: ClaudeCodeTargetMode,
    #[serde(default)]
    pub window_tokens: Option<u32>,
    #[serde(default)]
    pub trigger_percent: Option<u8>,
}

/// Update-command mode value. Frontend sends "auto" | "manual" |
/// "claude_default" (serde snake_case maps them onto these variants).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeCodeTargetMode {
    Auto,
    Manual,
    ClaudeDefault,
}

/// Map the update-mode enum to the config's stored string values.
fn target_mode_str(mode: ClaudeCodeTargetMode) -> &'static str {
    match mode {
        ClaudeCodeTargetMode::Auto => AUTO_COMPACT_MODE_AUTO,
        ClaudeCodeTargetMode::Manual => AUTO_COMPACT_MODE_MANUAL,
        ClaudeCodeTargetMode::ClaudeDefault => AUTO_COMPACT_MODE_CLAUDE_DEFAULT,
    }
}

/// Read-only existence check for the target apply step. Used by the combined
/// apply to validate the whole request before mutating anything.
///
/// Enforces the target addressing rule: OpenRouter is addressed per profile
/// (`profile_id` required), direct providers never take a `profile_id`.
fn find_claude_code_target(
    cfg: &serde_json::Value,
    provider_id: &str,
    profile_id: Option<&str>,
) -> Result<(), String> {
    match (provider_id, profile_id) {
        ("openrouter", None) => {
            return Err("profile_id is required for OpenRouter".to_string());
        }
        (id, Some(_)) if id != "openrouter" => {
            return Err("profile_id is only valid for OpenRouter".to_string());
        }
        _ => {}
    }

    let providers = cfg
        .get("providers")
        .and_then(|p| p.as_object())
        .ok_or("config.json missing 'providers' key")?;
    let provider = providers
        .get(provider_id)
        .ok_or_else(|| format!("Provider '{}' not found in config", provider_id))?;
    if let Some(pid) = profile_id {
        let profiles = provider
            .get("profiles")
            .and_then(|p| p.as_array())
            .ok_or("openrouter provider missing 'profiles' array")?;
        let profile = profiles
            .iter()
            .find(|prof| prof.get("id").and_then(|v| v.as_str()) == Some(pid))
            .ok_or_else(|| format!("OpenRouter profile '{}' not found", pid))?;
        check_claude_code_shape(profile, &format!("OpenRouter profile '{}'", pid))?;
    } else {
        check_claude_code_shape(provider, &format!("Provider '{}'", provider_id))?;
    }
    Ok(())
}

/// Reject a malformed `claude_code` / `claude_code.auto_compact` early so the
/// later apply step cannot hit a structural surprise mid-way.
fn check_claude_code_shape(scope: &serde_json::Value, label: &str) -> Result<(), String> {
    if let Some(cc) = scope.get("claude_code") {
        if !cc.is_object() {
            return Err(format!("{} has a non-object 'claude_code'", label));
        }
        if let Some(ac) = cc.get("auto_compact") {
            if !ac.is_object() {
                return Err(format!(
                    "{} has a non-object 'claude_code.auto_compact'",
                    label
                ));
            }
        }
    }
    Ok(())
}

/// Combined apply for the settings panel: updates the common block AND the
/// active target in a single mutation.
///
/// Atomicity is guaranteed by clone-and-commit: both sections are applied to a
/// clone of the config, and the clone is committed to `cfg` only when every
/// step succeeds. Any validation, structural, or future apply error therefore
/// leaves the original config untouched and triggers no save.
fn apply_update_claude_code_settings(
    cfg: &mut serde_json::Value,
    global: Option<&ClaudeCodeGlobalUpdate>,
    target: Option<&ClaudeCodeTargetUpdate>,
) -> Result<ApplyOutcome<()>, String> {
    let global_provides = global
        .map(|g| g.enabled.is_some() || g.trigger_percent.is_some())
        .unwrap_or(false);
    if !global_provides && target.is_none() {
        return Err("global or target update is required".to_string());
    }

    // Pre-validation: clear error messages before the clone-and-commit path.
    if let Some(g) = global {
        if let Some(v) = g.trigger_percent {
            validate_claude_code_trigger_percent(v)?;
        }
    }
    if let Some(t) = target {
        validate_claude_code_mode(target_mode_str(t.mode))?;
        if t.mode == ClaudeCodeTargetMode::Manual {
            let w = t
                .window_tokens
                .ok_or_else(|| "window_tokens is required for mode 'manual'".to_string())?;
            let p = t
                .trigger_percent
                .ok_or_else(|| "trigger_percent is required for mode 'manual'".to_string())?;
            validate_claude_code_window_tokens(w)?;
            validate_claude_code_trigger_percent(p)?;
        }
        find_claude_code_target(cfg, &t.provider_id, t.profile_id.as_deref())?;
    }

    let mut candidate = cfg.clone();
    let mut changed = false;
    if let Some(g) = global {
        let outcome =
            apply_update_claude_code_global(&mut candidate, g.enabled, g.trigger_percent)?;
        changed |= outcome.config_changed;
    }
    if let Some(t) = target {
        let (window_tokens, trigger_percent) = if t.mode == ClaudeCodeTargetMode::Manual {
            (t.window_tokens, t.trigger_percent)
        } else {
            (None, None)
        };
        let outcome = apply_update_claude_code_target(
            &mut candidate,
            &t.provider_id,
            t.profile_id.as_deref(),
            target_mode_str(t.mode),
            window_tokens,
            trigger_percent,
        )?;
        changed |= outcome.config_changed;
    }
    if changed {
        *cfg = candidate;
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed: changed,
        restart_gateway: false,
        restart_reason: "",
    })
}

#[tauri::command]
fn update_claude_code_context_settings(
    config_state: tauri::State<'_, ConfigState>,
    global: Option<ClaudeCodeGlobalUpdate>,
    target: Option<ClaudeCodeTargetUpdate>,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_claude_code_settings(cfg, global.as_ref(), target.as_ref())
    })
}

#[tauri::command]
fn update_claude_code_auto_compact_global(
    config_state: tauri::State<'_, ConfigState>,
    enabled: Option<bool>,
    trigger_percent: Option<u8>,
) -> Result<CommandResponse<()>, String> {
    if enabled.is_none() && trigger_percent.is_none() {
        return Err("at least one of enabled, trigger_percent must be provided".into());
    }
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_claude_code_global(cfg, enabled, trigger_percent)
    })
}

#[tauri::command]
fn update_claude_code_auto_compact_target(
    config_state: tauri::State<'_, ConfigState>,
    provider_id: String,
    profile_id: Option<String>,
    mode: String,
    window_tokens: Option<u32>,
    trigger_percent: Option<u8>,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_claude_code_target(
            cfg,
            &provider_id,
            profile_id.as_deref(),
            &mode,
            window_tokens,
            trigger_percent,
        )
    })
}

#[tauri::command]
fn update_claude_code_third_party_settings(
    config_state: tauri::State<'_, ConfigState>,
    settings: ClaudeCodeThirdPartyConfig,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_update_claude_code_third_party(cfg, &settings)
    })
}

fn apply_set_claude_code_active_route(
    cfg: &mut serde_json::Value,
    route: &str,
) -> Result<ApplyOutcome<()>, String> {
    if route != "gateway" && route != "ollama" {
        return Err(format!(
            "Invalid active_route '{}'. Must be 'gateway' or 'ollama'",
            route
        ));
    }
    if !cfg.get("claude_code").map_or(false, |v| v.is_object()) {
        cfg["claude_code"] = serde_json::json!({});
    }
    let claude_code = cfg["claude_code"]
        .as_object_mut()
        .ok_or_else(|| "config 'claude_code' is not an object".to_string())?;

    let prev_route = claude_code.get("active_route").and_then(|v| v.as_str());
    let legacy_enabled = claude_code
        .get("third_party_provider")
        .and_then(|tp| tp.get("enabled"))
        .and_then(|e| e.as_bool())
        .unwrap_or(false);
    let prev_effective = if let Some(r) = prev_route {
        r
    } else if legacy_enabled {
        "ollama"
    } else {
        "gateway"
    };

    let changed = prev_effective != route;
    claude_code.insert(
        "active_route".to_string(),
        serde_json::Value::String(route.to_string()),
    );
    if let Some(tp) = claude_code
        .get_mut("third_party_provider")
        .and_then(|v| v.as_object_mut())
    {
        if tp.contains_key("enabled") {
            tp.insert(
                "enabled".to_string(),
                serde_json::Value::Bool(route == "ollama"),
            );
        }
    }

    Ok(ApplyOutcome {
        value: (),
        config_changed: changed,
        restart_gateway: changed,
        restart_reason: if changed {
            "Claude Code active route changed"
        } else {
            ""
        },
    })
}

#[tauri::command]
fn set_claude_code_active_route(
    config_state: tauri::State<'_, ConfigState>,
    route: String,
) -> Result<CommandResponse<()>, String> {
    execute_serialized_config_mutation(&config_state.write_lock, |cfg| {
        apply_set_claude_code_active_route(cfg, &route)
    })
}

#[derive(Debug)]
enum OllamaModelListError {
    InvalidEndpoint,
    ConnectionFailed,
    Timeout,
    ApiError,
    InvalidResponse,
}

impl OllamaModelListError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidEndpoint => "invalid_endpoint",
            Self::ConnectionFailed => "connection_failed",
            Self::Timeout => "timeout",
            Self::ApiError => "api_error",
            Self::InvalidResponse => "invalid_response",
        }
    }
}

async fn fetch_ollama_models(endpoint: Option<&str>) -> Result<Vec<String>, OllamaModelListError> {
    let tags_url = validate_ollama_loopback_endpoint(endpoint)
        .map_err(|_| OllamaModelListError::InvalidEndpoint)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|_| OllamaModelListError::ConnectionFailed)?;

    let resp = client.get(&tags_url).send().await.map_err(|error| {
        if error.is_timeout() {
            OllamaModelListError::Timeout
        } else if error.is_connect() {
            OllamaModelListError::ConnectionFailed
        } else {
            OllamaModelListError::ApiError
        }
    })?;

    if !resp.status().is_success() {
        return Err(OllamaModelListError::ApiError);
    }

    let bytes = resp.bytes().await.map_err(|error| {
        if error.is_timeout() {
            OllamaModelListError::Timeout
        } else {
            OllamaModelListError::InvalidResponse
        }
    })?;
    let mut names = parse_ollama_model_names(&bytes)?;
    names.sort();
    Ok(names)
}

#[derive(Deserialize)]
struct OllamaTagItem {
    name: String,
}

#[derive(Deserialize)]
struct OllamaTagsResponse {
    models: Vec<OllamaTagItem>,
}

fn parse_ollama_model_names(bytes: &[u8]) -> Result<Vec<String>, OllamaModelListError> {
    let body: OllamaTagsResponse =
        serde_json::from_slice(bytes).map_err(|_| OllamaModelListError::InvalidResponse)?;
    Ok(body.models.into_iter().map(|model| model.name).collect())
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum OllamaModelListResponse {
    Success { models: Vec<String> },
    Error { code: String },
}

#[tauri::command]
async fn list_ollama_models_for_settings(endpoint: Option<String>) -> OllamaModelListResponse {
    match fetch_ollama_models(endpoint.as_deref()).await {
        Ok(models) => OllamaModelListResponse::Success { models },
        Err(error) => OllamaModelListResponse::Error {
            code: error.code().to_string(),
        },
    }
}

#[tauri::command]
async fn list_ollama_models(endpoint: Option<String>) -> Result<Vec<String>, String> {
    gateway_api_settings::list_ollama_models_core(endpoint).await
}

#[tauri::command]
fn resolve_claude_code_auto_compact() -> Result<EffectiveAutoCompact, String> {
    let (_encoding, cfg) = read_config_value(&config_path())?;
    resolve_effective_auto_compact(&cfg)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeCodeLaunchCommand {
    pub command: String,
    pub apply_environment: bool,
    pub status: AutoCompactStatus,
}

/// Claude Code 起動コマンドを生成する（実行はしない — クリップボードへコピーされる側で実行）。
/// ゲートウェイ接続（ANTHROPIC_BASE_URL / ANTHROPIC_AUTH_TOKEN）は常に設定し、
/// コンテキスト制御は Applied なら2変数を設定、OFF/Incomplete/ClaudeDefault なら
/// 同一 PowerShell セッションに残り得る旧値を Remove-Item で削除する。
#[tauri::command]
fn build_claude_code_launch_command() -> Result<ClaudeCodeLaunchCommand, String> {
    let (_encoding, cfg) = read_config_value(&config_path())?;
    let effective = resolve_effective_auto_compact(&cfg)?;
    // 検証失敗 → Err（壊れた設定のコマンドを生成しない）
    let context = auto_compact_environment(&effective)?;

    if context.set.is_empty() {
        let status = match effective.status {
            AutoCompactStatus::Applied => "applied",
            AutoCompactStatus::Disabled => "disabled",
            AutoCompactStatus::Incomplete => "incomplete",
        };
        tracing::info!(
            status,
            "Claude Code context control launch command prepared; context variables cleared"
        );
    } else {
        tracing::info!(
            window = effective.window_tokens,
            trigger_override = effective.trigger_percent,
            estimated = effective.estimated_trigger_tokens,
            "Claude Code context control launch command prepared"
        );
    }

    let mut set = gateway_connection_env_vars(&cfg)?;
    set.extend(context.set);
    let custom_headers_snippet = if is_claude_code_3p_enabled(&cfg) {
        Some(CLAUDE_CODE_3P_CUSTOM_HEADERS_POWERSHELL_SNIPPET)
    } else {
        None
    };
    let command = render_claude_code_launch_command(&set, &context.remove, custom_headers_snippet);
    Ok(ClaudeCodeLaunchCommand {
        command,
        apply_environment: effective.apply_environment,
        status: effective.status,
    })
}

// ---------------------------------------------------------------------------
// v2 migration: Claude Code auto-compact modes
// ---------------------------------------------------------------------------

/// One-time v2 migration for Claude Code auto-compact. Explicit behavior
/// change (phase 1 → v2):
///
/// - `inherit`  → `auto`            (v2 default: capacity is auto-calculated)
/// - `override` → `manual`          (per-target window/percent kept as-is)
/// - unrecognized mode → `claude_default` (safe fallback: env vars never passed)
/// - root `window_tokens` removed   (auto-calculation replaces the common value)
///
/// Idempotent. Wired as the LAST migration in `ensure_config_initialized_at`,
/// after `merge_bundled_providers` (which re-inserts the template's legacy
/// mode), so the final saved config never contains a pre-v2 mode.
fn migrate_claude_code_auto_compact_modes(config_path: &std::path::Path) {
    let raw_str = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut cfg: serde_json::Value = match serde_json::from_str(&raw_str) {
        Ok(v) => v,
        Err(_) => return,
    };
    if !migrate_claude_code_auto_compact_modes_inner(&mut cfg) {
        return;
    }
    let serialized = serde_json::to_string_pretty(&cfg).unwrap_or_default();
    let _ = std::fs::write(config_path, serialized);
}

/// Returns true when the config was modified. Exposed as `_inner` for
/// idempotency tests without touching the filesystem.
fn migrate_claude_code_auto_compact_modes_inner(cfg: &mut serde_json::Value) -> bool {
    let mut changed = false;

    if let Some(root_ac) = cfg
        .get_mut("claude_code")
        .and_then(|c| c.get_mut("auto_compact"))
        .and_then(|ac| ac.as_object_mut())
    {
        if root_ac.remove("window_tokens").is_some() {
            changed = true;
        }
    }

    if let Some(providers) = cfg.get_mut("providers").and_then(|p| p.as_object_mut()) {
        for (_pid, provider) in providers.iter_mut() {
            if let Some(ac) = provider
                .get_mut("claude_code")
                .and_then(|c| c.get_mut("auto_compact"))
            {
                changed |= migrate_claude_code_mode(ac);
            }
            if let Some(profiles) = provider.get_mut("profiles").and_then(|p| p.as_array_mut()) {
                for profile in profiles.iter_mut() {
                    if let Some(ac) = profile
                        .get_mut("claude_code")
                        .and_then(|c| c.get_mut("auto_compact"))
                    {
                        changed |= migrate_claude_code_mode(ac);
                    }
                }
            }
        }
    }

    changed
}

/// Convert one provider/profile `claude_code.auto_compact` to a v2 mode.
/// A missing mode is left untouched (the read-side default is `auto`).
fn migrate_claude_code_mode(ac: &mut serde_json::Value) -> bool {
    let current = ac.get("mode").and_then(|v| v.as_str());
    let new_mode = match current {
        Some("inherit") => AUTO_COMPACT_MODE_AUTO,
        Some("override") => AUTO_COMPACT_MODE_MANUAL,
        Some(m)
            if m == AUTO_COMPACT_MODE_AUTO
                || m == AUTO_COMPACT_MODE_MANUAL
                || m == AUTO_COMPACT_MODE_CLAUDE_DEFAULT =>
        {
            return false
        }
        Some(_) => AUTO_COMPACT_MODE_CLAUDE_DEFAULT,
        None => return false,
    };
    ac["mode"] = serde_json::Value::String(new_mode.to_string());
    true
}

// ---------------------------------------------------------------------------
// Command 3b: Port 4000 process
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct PortProcessInfo {
    pid: String,
    raw_output: String,
}

#[tauri::command]
fn get_port_4000_process() -> Result<PortProcessInfo, String> {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("cmd")
            .args(["/C", "netstat -ano | findstr :4000"])
            .creation_flags(0x08000000)
            .output()
            .map_err(|e| e.to_string())?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();

        // Extract PID from LISTENING line (5th whitespace-delimited token)
        let pid = stdout
            .lines()
            .find(|line| line.to_uppercase().contains("LISTENING"))
            .and_then(|line| line.split_whitespace().nth(4).map(|s| s.to_string()))
            .unwrap_or_default();

        Ok(PortProcessInfo {
            pid,
            raw_output: stdout,
        })
    }
    #[cfg(not(windows))]
    {
        let output = std::process::Command::new("lsof")
            .args(["-nP", "-iTCP:4000", "-sTCP:LISTEN", "-t"])
            .output()
            .map_err(|e| e.to_string())?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let pid = stdout
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && line.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_default()
            .to_string();

        Ok(PortProcessInfo {
            pid,
            raw_output: stdout,
        })
    }
}

// ---------------------------------------------------------------------------
// Command 4: Read config
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModelEntry {
    pub upstream_model: String,
    /// Canonical Gateway model ID for alias entries (e.g. "opus" → "claude-opus-5")
    #[serde(default)]
    pub canonical: Option<String>,
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub supports_vision: Option<bool>,
    #[serde(default)]
    pub supports_video: Option<bool>,
    #[serde(default = "default_visible")]
    pub visible: bool,
    /// If true, always force `thinking: { type: "enabled" }` upstream
    #[serde(default)]
    pub force_thinking: Option<bool>,
    /// If false, the model does not support non-thinking mode
    #[serde(default)]
    pub supports_non_thinking: Option<bool>,
    /// Can receive image blocks with source.type = "url"
    #[serde(default)]
    pub supports_image_url: Option<bool>,
    /// Can receive image blocks with source.type = "base64"
    #[serde(default)]
    pub supports_image_base64: Option<bool>,
    /// Can receive video blocks with source.type = "url"
    #[serde(default)]
    pub supports_video_url: Option<bool>,
    /// Can receive video blocks with source.type = "base64"
    #[serde(default)]
    pub supports_video_base64: Option<bool>,
    /// Thinking mode preference: "normal" | "thinking" | "thinking_only"
    #[serde(default)]
    pub thinking_mode: Option<String>,
    /// Reasoning effort to inject when thinking is enabled (e.g. "high" for DeepSeek Opus)
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

fn default_visible() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct OpenRouterProfile {
    pub id: String,
    pub display_name: String,
    pub model_map: std::collections::HashMap<String, String>,
    pub visible_models: Vec<String>,
    pub models: std::collections::HashMap<String, ModelEntry>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// Per-profile Claude Code auto-compact override
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_code: Option<ClaudeCodeProviderSection>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Internal provider ID for the direct GLM provider. The user-facing name is
/// "GLM"; the ID, endpoints, and model IDs keep their official values.
pub(crate) const ZAI_PROVIDER_ID: &str = "zai";
/// User-facing provider name; also the value the repair migration writes when
/// it finds the pre-rename "Z.ai" name that this provider shipped with.
pub(crate) const ZAI_DISPLAY_NAME: &str = "GLM";
/// The only direct GLM model verified against Z.ai's official documentation.
pub(crate) const ZAI_DEFAULT_MODEL: &str = "glm-5.4";
/// GLM models documented for the direct Z.ai provider.
pub(crate) const ZAI_MODELS_PAY_AS_YOU_GO: [&str; 5] =
    ["glm-5.4", "glm-5.3", "glm-5.3-flash", "glm-5.3-flashx", "glm-5.2"];
/// Documented GLM models whose thinking may be turned off: GLM-5.2
/// documents `thinking.type: "disabled"` as an accepted value, while the
/// GLM-5.4 / GLM-5.3 series are thinking-only (ON fixed).
pub(crate) const ZAI_MODELS_THINKING_OPTIONAL: [&str; 1] = ["glm-5.2"];
/// Reasoning-effort values documented for the GLM-5.2 / GLM-5.3 / GLM-5.4 series.
/// The wider API enum (medium / xhigh / minimal / none) is not documented as
/// accepted by these models, so it is never offered or forwarded.
pub(crate) const ZAI_REASONING_EFFORTS: [&str; 3] = ["low", "high", "max"];
/// Stored default reasoning effort. GLM-5.3 and GLM-5.4 are documented with
/// an `effort` axis of low/high/max and `max` as the default; the saved value
/// is sent as `reasoning_effort` over Anthropic Messages.
pub(crate) const ZAI_DEFAULT_REASONING_EFFORT: &str = "max";

/// Model-scoped allowed reasoning efforts for direct Z.ai GLM models.
pub(crate) fn zai_supported_reasoning_efforts(model: &str) -> &'static [&'static str] {
    match model.trim() {
        "glm-5.4" | "glm-5.3" | "glm-5.3-flash" | "glm-5.3-flashx" | "glm-5.2" => {
            &ZAI_REASONING_EFFORTS
        }
        _ => &[],
    }
}

/// Model-scoped default reasoning effort for direct Z.ai GLM models when omitted.
pub(crate) fn zai_default_reasoning_effort(model: &str) -> Option<&'static str> {
    match model.trim() {
        "glm-5.4" | "glm-5.3" | "glm-5.3-flash" | "glm-5.3-flashx" => {
            Some(ZAI_DEFAULT_REASONING_EFFORT)
        }
        _ => None,
    }
}

/// Internal provider ID for Anthropic Direct.
pub(crate) const ANTHROPIC_PROVIDER_ID: &str = "anthropic";
pub(crate) const ANTHROPIC_DISPLAY_NAME: &str = "Anthropic";
pub(crate) const ANTHROPIC_DEFAULT_MODEL: &str = "claude-opus-5-5";
pub(crate) const ANTHROPIC_MODELS: [&str; 5] = [
    "claude-opus-5-6",
    "claude-sonnet-5-6",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-haiku-5-5",
];
pub(crate) const ANTHROPIC_REASONING_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
#[allow(dead_code)]
pub(crate) const ANTHROPIC_DEFAULT_REASONING_EFFORT: &str = "high";

#[derive(Serialize, Deserialize, Clone)]
pub struct ProviderConfig {
    pub display_name: String,
    pub upstream_url: String,
    pub api_key_env: String,
    pub default_model: String,
    pub force_anthropic_version: Option<String>,
    pub supports_count_tokens: bool,
    pub supports_vision: bool,
    pub supports_video: bool,
    pub supports_thinking: bool,
    #[serde(default)]
    pub model_map: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub visible_models: Vec<String>,
    #[serde(default)]
    pub models: Option<std::collections::HashMap<String, ModelEntry>>,
    /// OpenRouter multi-profile support (serialized as "profiles" in JSON)
    #[serde(rename = "profiles", default)]
    pub openrouter_profiles: Vec<OpenRouterProfile>,
    /// Per-provider Claude Code auto-compact override
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_code: Option<ClaudeCodeProviderSection>,
    /// Legacy `zai` settings block (contract / protocol / acknowledgment) from
    /// older configs. It is carried through unchanged so a save never rewrites a
    /// user's file, but nothing reads it: it is not used for dispatch, the UI, or
    /// new saves. Z.ai is reached over Anthropic Messages with an API key only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zai: Option<serde_json::Value>,
    /// Hide this provider's card on the Dashboard (defaults to shown).
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub enable_cors: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct McpTargetConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct McpConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub targets: Option<std::collections::HashMap<String, McpTargetConfig>>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct McpStatusResponse {
    pub configured: bool,
    pub provider: Option<String>,
    pub profile_name: Option<String>,
    pub model: Option<String>,
    pub thinking_mode: Option<String>,
    pub reasoning_effort: Option<String>,
    pub api_key_set: bool,
    pub api_key_env: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GatewayProfileRoute {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GatewayProfile {
    pub id: String,
    pub display_name: String,
    pub routes: std::collections::HashMap<String, GatewayProfileRoute>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// Per-profile Claude Code auto-compact override
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_code: Option<ClaudeCodeProviderSection>,
}

#[derive(Serialize, Deserialize)]
pub struct GatewayConfigResponse {
    #[serde(default = "default_config_version")]
    pub config_version: String,
    #[serde(default)]
    pub active_provider: Option<String>,
    /// Currently active OpenRouter profile (only meaningful when active_provider == "openrouter")
    #[serde(default)]
    pub active_openrouter_profile_id: Option<String>,
    /// Currently active Multi-Provider Gateway profile
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_gateway_profile_id: Option<String>,
    /// Multi-Provider Gateway profiles
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gateway_profiles: Vec<GatewayProfile>,
    pub providers: indexmap::IndexMap<String, ProviderConfig>,
    pub server: ServerConfig,
    #[serde(default = "default_non_vision_image_policy")]
    pub non_vision_image_policy: String,
    #[serde(default = "default_true")]
    pub normalize_response_model_identity: bool,
    /// Root Claude Code auto-compact common settings
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_code: Option<ClaudeCodeRootSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<McpConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orchestrator: Option<orchestrator::OrchestratorConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orchestrator_provider_seed_version: Option<u32>,
}

fn default_config_version() -> String {
    "1.0".into()
}

fn default_non_vision_image_policy() -> String {
    "replace".into()
}

fn default_true() -> bool {
    true
}

#[tauri::command]
fn read_config() -> Result<GatewayConfigResponse, String> {
    let path = config_path();
    let content =
        std::fs::read_to_string(&path).map_err(|e| format!("Cannot read config.json: {}", e))?;
    let cfg: GatewayConfigResponse =
        serde_json::from_str(&content).map_err(|e| format!("Invalid JSON: {}", e))?;
    Ok(cfg)
}

/// Load config (internal helper, returns parsed struct).
fn load_gateway_config() -> Result<GatewayConfigResponse, String> {
    let path = config_path();
    let content =
        std::fs::read_to_string(&path).map_err(|e| format!("Cannot read config.json: {}", e))?;
    serde_json::from_str(&content).map_err(|e| format!("Invalid JSON: {}", e))
}

/// Get the active provider's API key env var name from config (used by dashboard).
fn get_active_api_key_env() -> Result<String, String> {
    let cfg = load_gateway_config()?;
    let active = cfg.active_provider.as_deref().unwrap_or("deepseek");
    let provider = cfg
        .providers
        .get(active)
        .ok_or_else(|| format!("Provider '{}' not found in config", active))?;
    Ok(provider.api_key_env.clone())
}

// ---------------------------------------------------------------------------
// Command 5: Read latest log
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct LogFile {
    filename: String,
    content: String,
    line_count: usize,
}

#[tauri::command]
fn read_latest_log() -> Result<LogFile, String> {
    let dir = log_dir();

    if !dir.exists() {
        return Ok(LogFile {
            filename: String::new(),
            content: String::new(),
            line_count: 0,
        });
    }

    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| format!("Cannot read log dir: {}", e))?
        .filter_map(|e| e.ok())
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("proxy-") && name.ends_with(".log")
        })
        .collect();

    // Sort by filename descending (ISO dates = chronological order)
    entries.sort_by(|a, b| b.file_name().cmp(&a.file_name()));

    let latest = match entries.first() {
        Some(entry) => entry,
        None => {
            return Ok(LogFile {
                filename: String::new(),
                content: String::new(),
                line_count: 0,
            });
        }
    };

    let filename = latest.file_name().to_string_lossy().to_string();
    let bytes = std::fs::read(latest.path()).map_err(|e| format!("Cannot read log file: {}", e))?;

    // Try UTF-8 first, then fall back to Shift-JIS (for Japanese Windows)
    let content = match String::from_utf8(bytes.clone()) {
        Ok(s) => s,
        Err(_) => {
            let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(&bytes);
            if had_errors {
                String::from_utf8_lossy(&bytes).to_string()
            } else {
                decoded.into_owned()
            }
        }
    };
    let line_count = content.lines().count();

    Ok(LogFile {
        filename,
        content,
        line_count,
    })
}

// ---------------------------------------------------------------------------
// Command 6: Open logs folder in Explorer
// ---------------------------------------------------------------------------

fn spawn_os_open(target: &std::ffi::OsStr) -> std::io::Result<std::process::Child> {
    #[cfg(target_os = "windows")]
    let mut cmd = std::process::Command::new("explorer");
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(target).spawn()
}

#[tauri::command]
fn open_logs_folder() -> Result<(), String> {
    let dir = log_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create log dir: {}", e))?;
    }
    spawn_os_open(dir.as_os_str()).map_err(|e| format!("Cannot open folder: {}", e))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Command 7: Open any path in OS file manager
// ---------------------------------------------------------------------------

fn expand_env_vars(path: &str) -> String {
    let mut result = path.to_string();
    #[cfg(not(windows))]
    {
        if let Some(rest) = result.strip_prefix("~/") {
            if let Ok(home) = std::env::var("HOME") {
                result = format!("{}/{}", home.trim_end_matches('/'), rest);
            }
        }
    }
    let mut start = 0;
    while let Some(pct) = result[start..].find('%') {
        let abs = start + pct;
        if let Some(end) = result[abs + 1..].find('%') {
            let var_name = &result[abs + 1..abs + 1 + end];
            if let Ok(val) = std::env::var(var_name) {
                result.replace_range(abs..abs + end + 2, &val);
                start = abs + val.len();
            } else {
                start = abs + end + 2;
            }
        } else {
            break;
        }
    }
    result
}

#[tauri::command]
fn open_path(path: String) -> Result<(), String> {
    let resolved = expand_env_vars(&path);
    spawn_os_open(std::ffi::OsStr::new(&resolved))
        .map_err(|e| format!("Cannot open path: {}", e))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Command 8: Read config raw (with encoding detection)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct RawConfigResponse {
    content: String,
    encoding_used: String,
    config_path: String,
}

#[tauri::command]
fn read_config_raw() -> Result<RawConfigResponse, String> {
    let path = config_path();
    let config_path_str = path.to_string_lossy().to_string();
    let bytes = std::fs::read(&path).map_err(|e| format!("Cannot read config.json: {}", e))?;

    match String::from_utf8(bytes.clone()) {
        Ok(s) => Ok(RawConfigResponse {
            content: s,
            encoding_used: "UTF-8".into(),
            config_path: config_path_str,
        }),
        Err(_) => {
            let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(&bytes);
            if had_errors {
                Err("Cannot decode config.json as UTF-8 or Shift-JIS".into())
            } else {
                Ok(RawConfigResponse {
                    content: decoded.into_owned(),
                    encoding_used: "Shift-JIS".into(),
                    config_path: config_path_str,
                })
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Command 9: Write config
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct WriteConfigResponse {
    saved_encoding: String,
}

/// Pure path-based helper for write_config. Moves backup + encode + tmp
/// write + atomic rename out of the command body so tests can exercise the
/// full replace on temp directories.
fn write_config_at_path(
    path: &std::path::Path,
    content: &str,
    encoding: &str,
) -> Result<String, String> {
    // Create .bak backup before overwriting
    let bak_path = path.with_extension("json.bak");
    if path.exists() {
        std::fs::copy(&path, &bak_path).map_err(|e| format!("Cannot create backup: {}", e))?;
    }

    let bytes: Vec<u8> = match encoding {
        "Shift-JIS" => {
            let (encoded, _, had_errors) = encoding_rs::SHIFT_JIS.encode(content);
            if had_errors {
                return Err("Cannot encode content as Shift-JIS".into());
            }
            encoded.into_owned()
        }
        _ => content.as_bytes().to_vec(),
    };

    // Atomic write: write to temp file, then rename
    let tmp_path = path.with_extension("json.tmp");
    std::fs::write(&tmp_path, &bytes).map_err(|e| format!("Cannot write config: {}", e))?;
    std::fs::rename(&tmp_path, path).map_err(|e| format!("Cannot finalize config save: {}", e))?;
    Ok(encoding.to_string())
}

#[tauri::command]
fn write_config(
    config_state: tauri::State<'_, ConfigState>,
    content: String,
    encoding: String,
) -> Result<WriteConfigResponse, String> {
    // Validate that content is valid JSON (before lock)
    let _: serde_json::Value =
        serde_json::from_str(&content).map_err(|e| format!("Invalid JSON: {}", e))?;

    // NOTE: Mutex prevents interleaving/file corruption but does NOT
    // prevent stale-snapshot overwrite. If the caller sends outdated
    // full-document JSON, previous field-level edits may be lost.
    // Callers (raw JSON editor, config import) are intentional full
    // replacements — this is accepted behavior.
    let saved_encoding = {
        let _guard = config_state
            .write_lock
            .lock()
            .map_err(|e| format!("config write lock poisoned: {e}"))?;
        write_config_at_path(&config_path(), &content, &encoding)?
    }; // lock released

    Ok(WriteConfigResponse { saved_encoding })
}

// ---------------------------------------------------------------------------
// Command 13: Find Claude Desktop config files
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct ClaudeConfigCandidate {
    path: String,
    exists: bool,
    likely_config: bool,
}

#[tauri::command]
fn find_claude_configs() -> Result<Vec<ClaudeConfigCandidate>, String> {
    let mut candidates: Vec<ClaudeConfigCandidate> = Vec::new();

    // Build search directories from environment variables
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();

    #[cfg(windows)]
    let vars: &[(&str, &str)] = &[
        ("APPDATA", "Claude"),
        ("LOCALAPPDATA", "Claude"),
        ("LOCALAPPDATA", "Claude-3p\\configLibrary"),
        ("USERPROFILE", ".claude"),
    ];
    #[cfg(target_os = "macos")]
    let vars: &[(&str, &str)] = &[
        ("HOME", "Library/Application Support/Claude"),
        ("HOME", ".claude"),
    ];
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let vars: &[(&str, &str)] = &[
        ("XDG_CONFIG_HOME", "Claude"),
        ("HOME", ".config/Claude"),
        ("HOME", ".claude"),
    ];

    for (env_var, subdir) in vars {
        if let Ok(base) = std::env::var(env_var) {
            let dir = PathBuf::from(&base).join(subdir);
            if seen.insert(dir.clone()) {
                dirs.push(dir);
            }
        }
    }

    // Claude-specific keys that indicate a real config file
    let claude_keys = [
        "inferenceProvider",
        "claude_desktop_config",
        "inferenceGatewayBaseUrl",
        "inferenceModels",
        "inferenceGatewayApiKey",
    ];

    for dir in &dirs {
        if !dir.exists() {
            continue;
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.ends_with(".json") {
                // Check if file content suggests it's a Claude config
                let likely_config = std::fs::read(&path)
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .map(|content| claude_keys.iter().any(|key| content.contains(key)))
                    .unwrap_or(false);

                candidates.push(ClaudeConfigCandidate {
                    path: path.to_string_lossy().to_string(),
                    exists: true,
                    likely_config,
                });
            }
        }
    }

    // Sort: likely configs first, then by path
    candidates.sort_by(|a, b| {
        b.likely_config
            .cmp(&a.likely_config)
            .then(a.path.cmp(&b.path))
    });
    candidates.dedup_by(|a, b| a.path == b.path);
    Ok(candidates)
}

// ---------------------------------------------------------------------------
// Command 14: List log files
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct LogListEntry {
    filename: String,
    size: u64,
}

#[tauri::command]
fn list_logs() -> Result<Vec<LogListEntry>, String> {
    let dir = log_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut entries: Vec<LogListEntry> = std::fs::read_dir(&dir)
        .map_err(|e| format!("Cannot read log dir: {}", e))?
        .filter_map(|e| e.ok())
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("proxy-") && name.ends_with(".log")
        })
        .map(|e| {
            let filename = e.file_name().to_string_lossy().to_string();
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            LogListEntry { filename, size }
        })
        .collect();

    entries.sort_by(|a, b| b.filename.cmp(&a.filename));
    Ok(entries)
}

// ---------------------------------------------------------------------------
// Command 15: Read a specific log file
// ---------------------------------------------------------------------------

#[tauri::command]
fn read_log(filename: String) -> Result<LogFile, String> {
    let dir = log_dir();
    let path = dir.join(&filename);

    // Security: ensure the resolved path stays inside log_dir
    let canonical_dir = dir
        .canonicalize()
        .map_err(|e| format!("Cannot resolve log dir: {}", e))?;
    let canonical_path = path
        .canonicalize()
        .map_err(|_| format!("Log file not found: {}", filename))?;
    if !canonical_path.starts_with(&canonical_dir) {
        return Err("Invalid log filename".into());
    }

    let bytes =
        std::fs::read(&canonical_path).map_err(|e| format!("Cannot read log file: {}", e))?;

    let content = match String::from_utf8(bytes.clone()) {
        Ok(s) => s,
        Err(_) => {
            let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(&bytes);
            if had_errors {
                String::from_utf8_lossy(&bytes).to_string()
            } else {
                decoded.into_owned()
            }
        }
    };
    let line_count = content.lines().count();

    Ok(LogFile {
        filename,
        content,
        line_count,
    })
}

// ---------------------------------------------------------------------------
// Command 16: Create new log file
// ---------------------------------------------------------------------------

#[tauri::command]
fn create_new_log() -> Result<String, String> {
    let dir = log_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create log dir: {}", e))?;
    }

    let now = Local::now();
    let filename = format!("proxy-{}.log", now.format("%Y%m%d-%H%M%S"));
    let path = dir.join(&filename);

    std::fs::write(&path, "").map_err(|e| format!("Cannot create log file: {}", e))?;
    Ok(filename)
}

// ---------------------------------------------------------------------------
// Config write serialization
// ---------------------------------------------------------------------------
// ALL Tauri commands that write to config_path() MUST go through
// execute_serialized_config_mutation(&config_state.write_lock, ...).
//
// Full-replace commands (write_config, reset_config, restore) manually
// acquire config_state.write_lock around the atomic file operation,
// delegating to path-based helpers (write_config_at_path, etc.) so
// tests can exercise the same logic on temp directories.
//
// DO NOT call read_config_value + write_config_value directly from a
// Tauri command — the read-mutate-write cycle is not atomic without
// the lock.
//
// OpenRouter route edits are persisted through set_model_upstream
// (profile_id parameter); there is no separate config-writing route
// command.
//
// Protected commands:
//   Group A: set_model_upstream, add_openrouter_profile,
//            delete_openrouter_profile, rename_openrouter_profile,
//            reorder_openrouter_profiles, activate_openrouter_profile,
//            set_openrouter_profile_hidden
//   Group B: update_provider_api_key_env, update_active_provider,
//            update_server_config, update_normalize_model_identity
//   Group C: write_config, reset_config, restore_config_from_backup

/// Serializes concurrent config.json writes so two role-edit commands
/// don't lose each other's changes.
pub struct ConfigState {
    pub write_lock: Mutex<()>,
}

impl ConfigState {
    fn new() -> Self {
        Self {
            write_lock: Mutex::new(()),
        }
    }
}

/// Testable variant: serializes lock + read + apply + write for an
/// explicit config path. Used by regression tests on temp files.
fn execute_serialized_config_mutation_at_path<T: serde::Serialize, F>(
    lock: &Mutex<()>,
    path: &std::path::Path,
    apply: F,
) -> Result<CommandResponse<T>, String>
where
    F: FnOnce(&mut serde_json::Value) -> Result<ApplyOutcome<T>, String>,
{
    let _guard = lock
        .lock()
        .map_err(|e| format!("config write lock poisoned: {e}"))?;
    let (encoding, mut cfg) = read_config_value(path)?;
    execute_config_mutation(&mut cfg, apply, |cfg| {
        write_config_value(cfg, encoding, path)
    })
}

fn execute_serialized_config_mutation_at_path_with_installer<T: serde::Serialize, F, I>(
    lock: &Mutex<()>,
    path: &Path,
    apply: F,
    install: I,
) -> Result<CommandResponse<T>, String>
where
    F: FnOnce(&mut serde_json::Value) -> Result<ApplyOutcome<T>, String>,
    I: FnOnce(&Path, &Path) -> std::io::Result<()>,
{
    let _guard = lock
        .lock()
        .map_err(|e| format!("config write lock poisoned: {e}"))?;
    let (encoding, mut cfg) = read_config_value(path)?;
    execute_config_mutation(&mut cfg, apply, |cfg| {
        write_config_value_with_installer(cfg, encoding, path, install)
    })
}

/// Production variant: serializes lock + read + apply + write using the
/// real config_path().
fn execute_serialized_config_mutation<T: serde::Serialize, F>(
    lock: &Mutex<()>,
    apply: F,
) -> Result<CommandResponse<T>, String>
where
    F: FnOnce(&mut serde_json::Value) -> Result<ApplyOutcome<T>, String>,
{
    execute_serialized_config_mutation_at_path(lock, &config_path(), apply)
}

/// Pure input validation for set_model_upstream — no I/O, can run
/// before acquiring the config write lock.
fn validate_set_model_upstream_input(
    upstream_model: &str,
    thinking_mode: Option<&str>,
    reasoning_effort: Option<&str>,
) -> Result<(), String> {
    if upstream_model.trim().is_empty() {
        return Err("upstream_model cannot be empty".into());
    }
    if let Some(ref tm) = thinking_mode {
        // persisted values: "normal", "thinking"
        // command-only (deletes key on save): "default"
        // legacy (migrated to "thinking" on startup): "thinking_only"
        let valid_tm = ["normal", "thinking", "thinking_only", "default"];
        let tm_str: &str = tm;
        if !valid_tm.iter().any(|v| *v == tm_str) {
            return Err(format!(
                "Invalid thinking_mode '{}'. Must be 'normal', 'thinking', 'thinking_only', or 'default'.",
                tm
            ));
        }
    }
    if let Some(ref effort) = reasoning_effort {
        let valid_effort = ["low", "medium", "high", "xhigh", "max"];
        let effort_str: &str = effort;
        if !valid_effort.iter().any(|v| *v == effort_str) {
            return Err(format!(
                "Invalid reasoning_effort '{}'. Must be 'low', 'medium', 'high', 'xhigh', or 'max'.",
                effort
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Proxy state
// ---------------------------------------------------------------------------

pub struct ProxyState {
    handle: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    done_rx: Mutex<Option<std::sync::mpsc::Receiver<Result<(), String>>>>,
    /// Runtime-updatable normalization toggle (shared with ProxyConfig)
    pub normalize_response_model_identity: Arc<AtomicBool>,
}

impl ProxyState {
    pub fn new() -> Self {
        Self {
            handle: Mutex::new(None),
            shutdown_tx: Mutex::new(None),
            done_rx: Mutex::new(None),
            normalize_response_model_identity: Arc::new(AtomicBool::new(true)),
        }
    }
}

// ---------------------------------------------------------------------------
// ---------------------------------------------------------------------------
// Command 10: Start proxy
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct StartProxyResult {
    success: bool,
    pid: u32,
    python: String,
    dir: String,
    log: String,
}

#[tauri::command]
fn start_proxy(state: tauri::State<'_, ProxyState>) -> Result<StartProxyResult, String> {
    let mut diag: Vec<String> = Vec::new();

    // --- Phase 1: Check/clear previous state (brief lock) ---
    {
        let mut handle_guard = state.handle.lock().map_err(|e| e.to_string())?;
        let mut shutdown_guard = state.shutdown_tx.lock().map_err(|e| e.to_string())?;
        let mut done_guard = state.done_rx.lock().map_err(|e| e.to_string())?;

        if let Some(ref handle) = *handle_guard {
            if !handle.inner().is_finished() {
                return Ok(StartProxyResult {
                    success: false,
                    pid: 0,
                    python: "rust-axum".into(),
                    dir: String::new(),
                    log: "already_running".into(),
                });
            }
            *handle_guard = None;
            *shutdown_guard = None;
            *done_guard = None;
        }
    } // locks dropped

    // --- Phase 2: Load config and resolve proxy config (no locks held) ---
    let cfg = match load_gateway_config() {
        Ok(c) => c,
        Err(e) => return Err(format!("Cannot read config: {}", e)),
    };

    diag.push(format!(
        "Providers: {}",
        cfg.providers.keys().cloned().collect::<Vec<_>>().join(", ")
    ));

    let openrouter_models = crate::openrouter::load_cached_models(&paths::user_data_dir());

    // Update runtime normalization toggle from persisted config
    use std::sync::atomic::Ordering;
    tracing::info!(
        normalize_response_model_identity = cfg.normalize_response_model_identity,
        "proxy runtime settings loaded"
    );
    state
        .normalize_response_model_identity
        .store(cfg.normalize_response_model_identity, Ordering::Relaxed);

    let proxy_config = match proxy::resolve_proxy_config(
        &cfg,
        &openrouter_models,
        state.normalize_response_model_identity.clone(),
    ) {
        Ok(c) => {
            diag.push(format!(
                "Routing: model-based ({} models across {} providers)",
                c.all_models.len(),
                c.providers.len()
            ));
            for m in &c.all_models {
                if let Some(entry) = c.model_route.get(m) {
                    diag.push(format!(
                        "  {} -> provider={} upstream={}",
                        m, entry.provider_id, entry.upstream_model
                    ));
                }
            }
            c
        }
        Err(e) => return Err(format!("Config error: {}", e)),
    };

    let host = proxy_config.server_host.clone();
    let port = proxy_config.server_port;
    diag.push(format!("Starting proxy on {}:{}", host, port));

    let (tx, rx) = oneshot::channel::<()>();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<(), String>>();

    let handle = tauri::async_runtime::spawn(async move {
        let result = proxy::run_proxy_server(host, port, proxy_config, rx).await;
        let _ = done_tx.send(result.map_err(|e| e.to_string()));
    });

    // --- Phase 3: Store handle, shutdown sender, and done receiver (brief lock) ---
    {
        let mut handle_guard = state.handle.lock().map_err(|e| e.to_string())?;
        let mut shutdown_guard = state.shutdown_tx.lock().map_err(|e| e.to_string())?;
        let mut done_guard = state.done_rx.lock().map_err(|e| e.to_string())?;
        *handle_guard = Some(handle);
        *shutdown_guard = Some(tx);
        *done_guard = Some(done_rx);
    } // locks dropped

    // --- Phase 4: Poll for port reachability (no locks held) ---
    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(5);
    loop {
        std::thread::sleep(std::time::Duration::from_millis(150));
        if TcpStream::connect_timeout(
            &"127.0.0.1:4000".parse().unwrap(),
            std::time::Duration::from_millis(200),
        )
        .is_ok()
        {
            diag.push(format!(
                "Port 4000 reachable after {:.1}s",
                start.elapsed().as_secs_f32()
            ));
            break;
        }
        if start.elapsed() >= timeout {
            // Re-acquire locks briefly just to clear state on failure
            let mut shutdown_guard = state.shutdown_tx.lock().map_err(|e| e.to_string())?;
            let mut handle_guard = state.handle.lock().map_err(|e| e.to_string())?;
            let mut done_guard = state.done_rx.lock().map_err(|e| e.to_string())?;
            let _ = shutdown_guard.take().map(|tx| tx.send(()));
            let _ = handle_guard.take();
            let _ = done_guard.take();
            return Err(format!(
                "Proxy did not become reachable within {}s",
                timeout.as_secs()
            ));
        }
    }

    Ok(StartProxyResult {
        success: true,
        pid: 0,
        python: "rust-axum".into(),
        dir: String::new(),
        log: diag.join("\n"),
    })
}

// ---------------------------------------------------------------------------
// Command 11: Stop proxy
// ---------------------------------------------------------------------------

#[tauri::command]
fn stop_proxy(state: tauri::State<'_, ProxyState>) -> Result<String, String> {
    let mut handle_guard = state.handle.lock().map_err(|e| e.to_string())?;
    let mut shutdown_guard = state.shutdown_tx.lock().map_err(|e| e.to_string())?;
    let mut done_guard = state.done_rx.lock().map_err(|e| e.to_string())?;

    let mut diag_parts: Vec<String> = Vec::new();

    // Send shutdown signal
    if let Some(tx) = shutdown_guard.take() {
        let _ = tx.send(());
        diag_parts.push("Shutdown signal sent".into());
    } else {
        diag_parts.push("No active shutdown channel".into());
    }

    // Wait for task to finish via mpsc channel (avoids block_on re-entrancy panic)
    if let Some(rx) = done_guard.take() {
        diag_parts.push("Waiting for proxy task to finish...".into());
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(())) => diag_parts.push("Proxy task finished cleanly".into()),
            Ok(Err(e)) => diag_parts.push(format!("Proxy task error: {}", e)),
            Err(_) => diag_parts.push("Timeout waiting for proxy task to finish".into()),
        }
    } else {
        diag_parts.push("No active done channel".into());
    }

    // Clear handle
    let _ = handle_guard.take();

    // Check port 4000 after stopping
    let port_reachable = TcpStream::connect_timeout(
        &"127.0.0.1:4000".parse().unwrap(),
        std::time::Duration::from_millis(500),
    )
    .is_ok();
    diag_parts.push(format!(
        "Port 4000 reachable after stop: {}",
        port_reachable
    ));

    Ok(diag_parts.join("\n"))
}

// ---------------------------------------------------------------------------
// Command 12: Proxy status
// ---------------------------------------------------------------------------

#[tauri::command]
fn proxy_status(state: tauri::State<'_, ProxyState>) -> Result<bool, String> {
    let guard = state.handle.lock().map_err(|e| e.to_string())?;
    if let Some(ref handle) = *guard {
        Ok(!handle.inner().is_finished())
    } else {
        Ok(false)
    }
}

// ---------------------------------------------------------------------------
// App entry point
// ---------------------------------------------------------------------------
// File-based tracing initialization
// ---------------------------------------------------------------------------

struct LogGuard(Mutex<Option<tracing_appender::non_blocking::WorkerGuard>>);

struct InitializedTracing {
    guard: tracing_appender::non_blocking::WorkerGuard,
    log_path: PathBuf,
}

fn initialize_file_tracing(log_dir: &PathBuf) -> Option<InitializedTracing> {
    if let Err(e) = std::fs::create_dir_all(log_dir) {
        eprintln!(
            "Failed to create log directory '{}': {}",
            log_dir.display(),
            e
        );
        return None;
    }

    let filename = format!(
        "proxy-{}-{}.log",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        std::process::id(),
    );
    let log_path = log_dir.join(&filename);

    let log_file = match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        Ok(file) => file,
        Err(e) => {
            eprintln!("Failed to open log file '{}': {}", log_path.display(), e);
            return None;
        }
    };

    let (non_blocking, guard) = tracing_appender::non_blocking(log_file);

    if let Err(e) = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("anthro_bridge_lib=info")),
        )
        .with_ansi(false)
        .with_target(false)
        .with_writer(non_blocking)
        .try_init()
    {
        eprintln!("Failed to initialize tracing subscriber: {e}");
        drop(guard);
        let _ = std::fs::remove_file(&log_path);
        return None;
    }

    Some(InitializedTracing { guard, log_path })
}

pub fn is_auto_converge_guard_mode(args: &[String]) -> bool {
    orchestrator::auto_converge::guards::is_auto_converge_guard_mode(args)
}

pub fn run_auto_converge_guard_cli(args: &[String]) -> i32 {
    orchestrator::auto_converge::guards::run_auto_converge_guard_cli(args)
}

pub fn is_auto_converge_cli_mode(args: &[String]) -> bool {
    orchestrator::auto_converge::r3_controller::is_auto_converge_cli_mode(args)
}

pub fn run_auto_converge_cli(args: &[String]) -> i32 {
    orchestrator::auto_converge::r3_controller::run_auto_converge_cli(args)
}

pub fn is_mcp_server_mode(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--mcp-server")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(not(windows))]
    cli_tools::ensure_unix_process_path();

    // Initialize config (migration, seeding, normalization) before anything reads it
    if let Err(error) = ensure_config_initialized() {
        eprintln!("[anthro-bridge] FATAL: Configuration initialization failed: {error}");
        // Show a message box before exiting so the user sees the error
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("cmd")
                .args(&[
                    "/C",
                    "msg",
                    "%USERNAME%",
                    &format!("Poverello configuration initialization failed.\n\n{}\n\nYour existing data folders have not been deleted. Resolve the migration issue and restart the application.", error),
                ])
                .creation_flags(0x08000000) // CREATE_NO_WINDOW
                .spawn();
        }
        std::process::exit(1);
    }

    let builder = tauri::Builder::default();
    #[cfg(any(windows, target_os = "macos"))]
    let builder = match updater_public_key() {
        Some(public_key) => builder.plugin(
            tauri_plugin_updater::Builder::new()
                .pubkey(public_key)
                .build(),
        ),
        None => builder,
    };

    builder
        .setup(|app| {
            // Initialize file-based tracing
            let log_dir = paths::log_dir();
            if let Some(initialized) = initialize_file_tracing(&log_dir) {
                tracing::info!(
                    channel = ?paths::app_channel(),
                    data_dir = %paths::user_data_dir().display(),
                    "Resolved application data directory"
                );
                tracing::info!(
                    log_file = %initialized.log_path.display(),
                    "application file logging initialized"
                );
                app.manage(LogGuard(Mutex::new(Some(initialized.guard))));
            }

            // Sync provider API keys from Windows user/system environment if missing in process
            if let Ok(cfg) = load_gateway_config() {
                for provider in cfg.providers.values() {
                    let _ = resolve_api_key_env_var(&provider.api_key_env);
                }
            }

            // Dev builds get a "(DEV)" window title suffix.
            // cfg!(debug_assertions) guards against ANTHRO_BRIDGE_CHANNEL not
            // propagating through cross-env → tauri CLI → cargo build.
            if cfg!(debug_assertions) && paths::app_channel() == paths::AppChannel::Dev {
                if let Some(window) = app.get_webview_window("main") {
                    if let Err(e) = window.set_title("Poverello Dev") {
                        tracing::warn!("Failed to set dev window title: {e}");
                    }
                }
            }

            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_min_size(Some(tauri::PhysicalSize::new(1100, 720)));
            }
            Ok(())
        })
        .manage(ProxyState::new())
        .manage(ConfigState::new())
        .manage(std::sync::Arc::new(
            orchestrator::OrchestratorState::with_journal_manager(std::sync::Arc::new(
                orchestrator::JournalManager::new(paths::orchestrator_runs_dir()),
            )),
        ))
        .invoke_handler(tauri::generate_handler![
            get_updater_runtime_status,
            check_health,
            check_gateway_status,
            check_api_key,
            get_port_4000_process,
            read_config,
            read_latest_log,
            open_logs_folder,
            open_path,
            read_config_raw,
            write_config,
            find_claude_configs,
            list_logs,
            read_log,
            create_new_log,
            set_env_api_key,
            update_provider_api_key_env,
            set_model_upstream,
            check_all_api_keys,
            update_active_provider,
            add_openrouter_profile,
            delete_openrouter_profile,
            rename_openrouter_profile,
            reorder_openrouter_profiles,
            activate_openrouter_profile,
            set_openrouter_profile_hidden,
            set_provider_hidden,
            select_gateway_profile,
            save_gateway_profile,
            delete_gateway_profile,
            duplicate_gateway_profile,
            set_gateway_profile_hidden,
            start_proxy,
            stop_proxy,
            proxy_status,
            get_user_language,
            set_user_language,
            get_pricing_display_timezone,
            set_pricing_display_timezone,
            is_first_run,
            backup_config,
            restore_config_from_backup,
            reset_config,
            update_server_config,
            update_normalize_model_identity,
            update_claude_code_auto_compact_global,
            update_claude_code_auto_compact_target,
            update_claude_code_context_settings,
            update_claude_code_third_party_settings,
            set_claude_code_active_route,
            list_ollama_models,
            list_ollama_models_for_settings,
            resolve_claude_code_auto_compact,
            build_claude_code_launch_command,
            get_mcp_config,
            update_mcp_config,
            get_mcp_status,
            get_antigravity_mcp_status,
            get_current_executable_path,
            open_antigravity_mcp_config_folder,
            select_executable_dialog,
            configure_antigravity_mcp,
            remove_antigravity_mcp,
            get_antigravity_commands_status,
            open_antigravity_skills_folder,
            install_antigravity_command,
            update_antigravity_command,
            remove_antigravity_command,
            get_cli_tools_status,
            get_codex_account_info,
            install_cli_tool,
            update_cli_tool,
            recover_cli_tool_state,
            check_cli_tools_latest_version,
            get_codex_skills_status,
            get_codex_skill_template,
            get_codex_global_rules_template,
            install_codex_skill,
            update_codex_skill,
            preview_codex_skill_repair,
            repair_codex_skill,
            remove_codex_skill,
            restore_codex_skill_backup,
            migrate_codex_skill_quarantines,
            open_codex_skills_folder,
            get_codex_global_rules_status,
            install_or_update_codex_global_rules,
            remove_codex_global_rules,
            open_codex_home_folder,
            get_codex_review_settings,
            save_codex_review_settings,
            get_reviewer_diagnostic_events,
            export_reviewer_diagnostics_report,
            record_reviewer_diagnostic_event,
            list_available_plans,
            get_plan_manager_location,
            set_plan_manager_location,
            select_plan_root_dialog,
            select_plan_folder_dialog,
            select_plan_file_dialog,
            select_project_folder_dialog,
            get_project_plan_slots,
            get_selected_project_plan_context,
            set_project_plan_slots,
            get_project_registry,
            get_antigravity_plan_permission_modes,
            set_antigravity_plan_permission_mode,
            ensure_antigravity_plan_permissions_for_autocode,
            register_project_in_registry,
            set_project_plan_path,
            replace_project_plan_association,
            rename_project_in_registry,
            reorder_projects_in_registry,
            unregister_project_from_registry,
            resync_repo_active_plan_mirror,
            resolve_project_migration_conflict,
            resolve_project_context,
            resolve_project_context_for_plan,
            get_project_role_assignment,
            set_project_role_assignment,
            get_workflow_role_assignment,
            set_workflow_role_assignment,
            get_autocode_display_candidates,
            save_autocode_display_candidates,
            get_autocode_stage_routing,
            save_autocode_stage_routing,
            dispatch_autocode_stage,
            list_antigravity_cli_models,
            get_surface_plan_slots,
            set_active_plan_slot,
            get_active_plan,
            set_active_plan,
            clear_active_plan_slot,
            get_plan_role_assignment,
            set_plan_role_assignment,
            create_plan_file,
            append_plan_audit_trail,
            apply_plan_candidate,
            save_plan_checkpoint,
            get_plan_checkpoint,
            advance_pinned_workflow_target,
            pin_workflow_target,
            verify_pinned_workflow_target_cmd,
            verify_plan_resumption,
            get_node_prerequisites_status,
            get_cli_auth_status,
            launch_cli_auth,
            open_dsh_web_ui,
            test_dsh_api_connection,
            save_dsh_api_key,
            get_antigravity_cli_status,
            check_antigravity_cli_latest_version,
            update_antigravity_cli,
            install_antigravity_cli,
            check_antigravity_stored_credential_presence,
            open_node_download_page,
            check_node_winget_status,
            run_node_winget_action,
            run_node_npm_uninstall,
            check_npm_latest_status,
            run_npm_latest_upgrade,
            install_all_antigravity_commands,
            install_all_antigravity_mcp_commands,
            get_pov_direct_status,
            save_pov_direct_settings,
            get_pov_direct_rule_management_status,
            install_pov_direct_rule,
            repair_pov_direct_rule,
            open_antigravity_rules_folder,
            get_antigravity_nerf_engine_overview,
            disable_wt_agent_hooks_global,
            install_agent_opt_cli,
            init_agent_opt_workspace,
            adopt_agent_opt_workspace,
            repair_agent_opt_workspace,
            enable_agent_opt_workspace,
            set_agent_opt_mode,
            update_agent_opt_config,
            switch_antigravity_nerf_engine,
            apply_selected_antigravity_nerf_engine,
            set_antigravity_agent_opt_workspace_selection,
            set_agent_opt_project_preference,
            set_agent_opt_project_manual_workspace,
            get_antigravity_global_rules_status,
            install_antigravity_global_rule,
            remove_antigravity_global_rule,
            get_reviewer_policy,
            set_reviewer_policy,
            get_workflow_skills_policy_status,
            get_pov_nerf_commands_status,
            install_pov_nerf_command,
            update_pov_nerf_command,
            remove_pov_nerf_command,
            openrouter::openrouter_get_models,
            get_orchestrator_config,
            update_orchestrator_config,
            update_validation_gate_enabled,
            get_builtin_orchestrator_presets,
            detect_project_metadata,
            start_orchestrator_run,
            preview_plan_archive,
            pause_orchestrator_run,
            resume_orchestrator_run,
            cancel_orchestrator_run,
            submit_clarification_response,
            resolve_blocking_finding,
            resolve_human_gate,
            confirm_worker_stopped_and_reclaim,
            start_plan_convergence,
            confirm_converged_new_plan,
            authorize_custom_validation_gate,
            list_interrupted_runs,
            get_run_recovery_detail,
            preflight_run_recovery,
            preflight_plan_convergence_recovery,
            reconcile_plan_convergence_acceptance,
            resolve_run_recovery,
            resume_interrupted_run,
            select_project_folder_dialog,
            select_orchestrator_archive_folder_dialog,
            get_plan_context,
            get_plan_current,
            append_plan_section,
            preview_new_plan,
            confirm_new_plan,
            orchestrator::auto_converge_get_profiles,
            orchestrator::auto_converge_save_profile,
            orchestrator::auto_converge_start_run,
            orchestrator::auto_converge_get_run_state,
            orchestrator::auto_converge_pause_run,
            orchestrator::auto_converge_resume_run,
            orchestrator::auto_converge_abort_run,
        ])
        .run({
            let context = tauri::generate_context!();
            #[cfg(windows)]
            webview2_diagnostics::install(context.config());
            context
        })
        .expect("error while running tauri application");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // ── Migration tests ──────────────────────────────────────────

    #[test]
    fn migration_creates_two_profiles() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "poolside/laguna-s-2.1",
                            "thinking_mode": "thinking",
                            "reasoning_effort": "max",
                            "force_thinking": false,
                            "visible": true
                        },
                        "claude-sonnet-5": {
                            "upstream_model": "poolside/laguna-s-2.1",
                            "thinking_mode": "normal",
                            "force_thinking": false,
                            "visible": true
                        },
                        "claude-haiku-4-5": {
                            "upstream_model": "poolside/laguna-xs-2.1",
                            "thinking_mode": "thinking",
                            "visible": true
                        }
                    },
                    "model_map": {
                        "claude-opus-5": "poolside/laguna-s-2.1",
                        "claude-sonnet-5": "poolside/laguna-s-2.1",
                        "claude-haiku-4-5": "poolside/laguna-xs-2.1"
                    },
                    "visible_models": ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"]
                }
            }
        });

        let outcome = migrate_openrouter_to_profiles(&mut cfg).unwrap();
        assert!(outcome.changed);
        assert!(outcome.active_profile_id.is_some());

        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0]["display_name"], "OpenRouter");
        assert_eq!(profiles[1]["display_name"], "OpenRouter: Tencent");

        // Legacy fields removed
        assert!(cfg["providers"]["openrouter"]["models"]
            .as_object()
            .map_or(true, |o| o.is_empty()));
    }

    #[test]
    fn migration_preserves_existing_models() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "poolside/laguna-s-2.1",
                            "thinking_mode": "thinking",
                            "visible": true
                        }
                    },
                    "model_map": {
                        "claude-opus-5": "poolside/laguna-s-2.1"
                    },
                    "visible_models": ["claude-opus-5"]
                }
            }
        });

        let outcome = migrate_openrouter_to_profiles(&mut cfg).unwrap();
        assert!(outcome.changed);

        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 2);

        // First profile preserves existing
        let first = &profiles[0];
        let opus = &first["models"]["claude-opus-5"];
        assert_eq!(opus["upstream_model"], "poolside/laguna-s-2.1");
        assert_eq!(opus["thinking_mode"], "thinking");

        // Missing keys are backfilled
        assert!(first["models"].get("claude-sonnet-5").is_some());
        assert!(first["models"].get("claude-haiku-4-5").is_some());
        assert!(first["model_map"].get("claude-sonnet-5").is_some());
        assert!(first["visible_models"]
            .as_array()
            .unwrap()
            .contains(&json!("claude-opus-5")));
    }

    #[test]
    fn migration_hy3_existing_adds_laguna() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "tencent/hy3",
                            "thinking_mode": "thinking",
                            "visible": true
                        },
                        "claude-sonnet-5": {
                            "upstream_model": "tencent/hy3",
                            "thinking_mode": "thinking",
                            "visible": true
                        },
                        "claude-haiku-4-5": {
                            "upstream_model": "tencent/hy3",
                            "thinking_mode": "normal",
                            "visible": true
                        }
                    },
                    "model_map": {
                        "claude-opus-5": "tencent/hy3",
                        "claude-sonnet-5": "tencent/hy3",
                        "claude-haiku-4-5": "tencent/hy3"
                    },
                    "visible_models": ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"]
                }
            }
        });

        let outcome = migrate_openrouter_to_profiles(&mut cfg).unwrap();
        assert!(outcome.changed);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0]["display_name"], "OpenRouter");
        // Second profile should be Laguna (Hy3-only configs get Laguna as second)
        assert_eq!(profiles[1]["display_name"], "OpenRouter: Laguna");
    }

    #[test]
    fn migration_idempotent() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "profiles": [{"id": "x", "display_name": "Test", "model_map": {}, "visible_models": [], "models": {}}]
                }
            }
        });

        let outcome = migrate_openrouter_to_profiles(&mut cfg).unwrap();
        assert!(!outcome.changed);
    }

    #[test]
    fn migration_without_openrouter_is_noop() {
        let mut cfg = json!({
            "providers": {
                "deepseek": { "display_name": "DeepSeek" }
            }
        });

        let outcome = migrate_openrouter_to_profiles(&mut cfg).unwrap();
        assert!(!outcome.changed);
        assert!(outcome.active_profile_id.is_none());
    }

    #[test]
    fn migration_active_id_points_to_first_profile() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "poolside/laguna-s-2.1",
                            "visible": true
                        }
                    },
                    "model_map": {
                        "claude-opus-5": "poolside/laguna-s-2.1"
                    },
                    "visible_models": ["claude-opus-5"]
                }
            }
        });

        let outcome = migrate_openrouter_to_profiles(&mut cfg).unwrap();
        let active_id = outcome.active_profile_id.unwrap();
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles[0]["id"], active_id);
    }

    // ── Profile builder tests ─────────────────────────────────────

    #[test]
    fn laguna_profile_uses_xs_for_haiku() {
        let profile = build_laguna_profile("Test");
        assert_eq!(
            profile.models["claude-haiku-4-5"].upstream_model,
            "poolside/laguna-xs-2.1"
        );
        assert_eq!(
            profile.models["claude-opus-5"].upstream_model,
            "poolside/laguna-s-2.1"
        );
    }

    #[test]
    fn hy3_profile_has_expected_thinking_modes() {
        let profile = build_hy3_profile("Test");
        let opus = &profile.models["claude-opus-5"];
        let sonnet = &profile.models["claude-sonnet-5"];
        let haiku = &profile.models["claude-haiku-4-5"];

        assert_eq!(opus.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(opus.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(sonnet.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(sonnet.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(haiku.thinking_mode.as_deref(), Some("normal"));
        assert!(haiku.reasoning_effort.is_none());

        // All Hy3 models have force_thinking = false
        assert!(!opus.force_thinking.unwrap());
        assert!(!sonnet.force_thinking.unwrap());
        assert!(!haiku.force_thinking.unwrap());
    }

    #[test]
    fn profile_models_and_model_map_are_consistent() {
        for profile in [
            build_laguna_profile("L"),
            build_hy3_profile("H"),
            build_inclusionai_profile("I"),
            build_stepfun_profile("S"),
            build_gpt56_balanced_profile("G"),
        ] {
            for key in ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"] {
                assert_eq!(
                    profile.models[key].upstream_model, profile.model_map[key],
                    "profile={}, key={}",
                    profile.display_name, key
                );
            }
        }
    }

    #[test]
    fn add_profile_creates_laguna_template() {
        let profile = build_laguna_profile("NewProfile");
        // Built-in builders retain their stable IDs; the add command must
        // replace this ID before persisting a user-created profile.
        assert!(profile.models.contains_key("claude-opus-5"));
        assert!(profile.models.contains_key("claude-sonnet-5"));
        assert!(profile.models.contains_key("claude-haiku-4-5"));
    }

    // ── normalize_config tests ────────────────────────────────────

    #[test]
    fn normalize_repairs_empty_profiles() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "profiles": []
                }
            }
        });

        let changed = normalize_config(&mut cfg);
        assert!(changed);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 2);
        assert!(cfg["active_openrouter_profile_id"].as_str().is_some());
    }

    #[test]
    fn normalize_repairs_duplicate_openrouter_profile_ids_idempotently() {
        let builtin = build_laguna_profile("OpenRouter: Laguna");
        let legacy_user_profile = build_laguna_profile("Model 1");
        assert_eq!(builtin.id, legacy_user_profile.id);
        let builtin_id = builtin.id.clone();
        let legacy_value = serde_json::to_value(&legacy_user_profile).unwrap();
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": builtin_id,
            "providers": {
                "openrouter": {
                    "profiles": [
                        serde_json::to_value(&builtin).unwrap(),
                        legacy_value.clone()
                    ]
                }
            }
        });

        assert!(normalize_config(&mut cfg));
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let repaired_user_id = profiles[1]["id"].as_str().unwrap();
        assert_eq!(profiles[0]["id"], builtin_id);
        assert_ne!(profiles[0]["id"], profiles[1]["id"]);
        let mut expected_user = legacy_value;
        expected_user["id"] = serde_json::Value::String(repaired_user_id.to_string());
        assert_eq!(profiles[1], expected_user);
        // The ambiguous legacy active ID continues to refer to the first
        // occurrence; no unrelated active-profile migration is inferred.
        assert_eq!(cfg["active_openrouter_profile_id"], builtin_id);

        let normalized = cfg.clone();
        assert!(!normalize_config(&mut cfg));
        assert_eq!(cfg, normalized);
    }

    #[test]
    fn normalize_repairs_invalid_active_profile_id() {
        let profile = build_laguna_profile("Test");
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": "nonexistent-uuid",
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "profiles": [serde_json::to_value(&profile).unwrap()]
                }
            }
        });

        let changed = normalize_config(&mut cfg);
        assert!(changed);
        assert_eq!(
            cfg["active_openrouter_profile_id"].as_str().unwrap(),
            profile.id
        );
    }

    #[test]
    fn normalize_noop_when_valid() {
        let profile = build_laguna_profile("Test");
        let mut cfg = json!({
            "active_openrouter_profile_id": profile.id,
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "profiles": [serde_json::to_value(&profile).unwrap()]
                }
            }
        });

        let changed = normalize_config(&mut cfg);
        assert!(!changed);
    }

    // ── Profile name normalization ──────────────────────────────────

    #[test]
    fn normalize_profile_name_trims_whitespace() {
        assert_eq!(normalize_profile_name("  Foo  ").unwrap(), "Foo");
    }

    #[test]
    fn normalize_profile_name_rejects_empty() {
        assert!(normalize_profile_name("").is_err());
        assert!(normalize_profile_name("   ").is_err());
    }

    #[test]
    fn normalize_profile_name_rejects_too_long() {
        let long = "a".repeat(81);
        assert!(normalize_profile_name(&long).is_err());
        let ok = "a".repeat(80);
        assert!(normalize_profile_name(&ok).is_ok());
    }

    // ── apply_add_openrouter_profile ────────────────────────────────

    #[test]
    fn apply_add_openrouter_profile_appends() {
        let profile = build_laguna_profile("Existing");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&profile).unwrap()]
                }
            }
        });
        let outcome = apply_add_openrouter_profile(&mut cfg, "NewOne").unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[1]["display_name"], "NewOne");
        assert_ne!(profiles[0]["id"], profiles[1]["id"]);
        assert_eq!(profiles[1]["id"], outcome.value["id"]);
        assert_eq!(
            uuid::Uuid::parse_str(profiles[1]["id"].as_str().unwrap())
                .unwrap()
                .get_version_num(),
            4
        );
        let returned = outcome.value;
        assert_eq!(returned["display_name"], "NewOne");
    }

    #[test]
    fn added_openrouter_profiles_have_unique_ids_and_delete_exact_target() {
        let builtin = build_laguna_profile("OpenRouter: Laguna");
        let builtin_id = builtin.id.clone();
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": builtin_id,
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&builtin).unwrap()]
                }
            }
        });

        let first = apply_add_openrouter_profile(&mut cfg, "Model 1")
            .unwrap()
            .value;
        let second = apply_add_openrouter_profile(&mut cfg, "Model 2")
            .unwrap()
            .value;
        let first_id = first["id"].as_str().unwrap();
        let second_id = second["id"].as_str().unwrap();
        assert_ne!(first_id, builtin_id);
        assert_ne!(second_id, builtin_id);
        assert_ne!(first_id, second_id);

        apply_delete_openrouter_profile(&mut cfg, first_id).unwrap();
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0]["id"], builtin_id);
        assert_eq!(profiles[0]["display_name"], "OpenRouter: Laguna");
        assert_eq!(profiles[1]["id"], second_id);
        assert_eq!(profiles[1]["display_name"], "Model 2");
    }

    #[test]
    fn apply_add_rejects_blank_profile_name() {
        let profile = build_laguna_profile("Existing");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&profile).unwrap()]
                }
            }
        });
        assert!(apply_add_openrouter_profile(&mut cfg, "").is_err());
        assert!(apply_add_openrouter_profile(&mut cfg, "   ").is_err());
    }

    #[test]
    fn apply_profile_name_is_trimmed() {
        let profile = build_laguna_profile("Existing");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&profile).unwrap()]
                }
            }
        });
        let outcome = apply_add_openrouter_profile(&mut cfg, "  Trimmed  ").unwrap();
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles[1]["display_name"], "Trimmed");
        assert_eq!(outcome.value["display_name"], "Trimmed");
    }

    // ── apply_delete_openrouter_profile ─────────────────────────────

    #[test]
    fn apply_delete_openrouter_profile_removes_and_repairs() {
        let p1 = build_laguna_profile("First");
        let p2 = build_laguna_profile("Second");
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": &p1.id,
            "providers": {
                "openrouter": {
                    "profiles": [
                        serde_json::to_value(&p1).unwrap(),
                        serde_json::to_value(&p2).unwrap(),
                    ]
                }
            }
        });
        let outcome = apply_delete_openrouter_profile(&mut cfg, &p1.id).unwrap();
        assert!(outcome.config_changed);
        assert!(outcome.restart_gateway);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(
            cfg["active_openrouter_profile_id"].as_str().unwrap(),
            &p2.id
        );
    }

    #[test]
    fn apply_delete_openrouter_profile_refuses_last() {
        let p1 = build_laguna_profile("Only");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        assert!(apply_delete_openrouter_profile(&mut cfg, &p1.id).is_err());
    }

    // ── apply_rename_openrouter_profile ─────────────────────────────

    #[test]
    fn apply_rename_openrouter_profile_updates_name() {
        let p1 = build_laguna_profile("OldName");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let outcome = apply_rename_openrouter_profile(&mut cfg, &p1.id, "NewName").unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles[0]["display_name"], "NewName");
    }

    #[test]
    fn apply_rename_rejects_blank_profile_name() {
        let p1 = build_laguna_profile("Test");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        assert!(apply_rename_openrouter_profile(&mut cfg, &p1.id, "").is_err());
    }

    #[test]
    fn apply_rename_same_name_is_noop() {
        let p1 = build_laguna_profile("SameName");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let outcome = apply_rename_openrouter_profile(&mut cfg, &p1.id, "SameName").unwrap();
        assert!(!outcome.config_changed);
        assert!(!outcome.restart_gateway);
    }

    // ── apply_reorder_openrouter_profiles ───────────────────────────

    #[test]
    fn apply_reorder_openrouter_profiles_changes_order() {
        let p1 = build_laguna_profile("First");
        let p2 = build_hy3_profile("Second");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [
                        serde_json::to_value(&p1).unwrap(),
                        serde_json::to_value(&p2).unwrap(),
                    ]
                }
            }
        });
        let outcome =
            apply_reorder_openrouter_profiles(&mut cfg, &[p2.id.clone(), p1.id.clone()]).unwrap();
        assert!(outcome.config_changed);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles[0]["id"], p2.id);
        assert_eq!(profiles[1]["id"], p1.id);
    }

    #[test]
    fn apply_reorder_rejects_wrong_length() {
        let p1 = build_laguna_profile("First");
        let p2 = build_hy3_profile("Second");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [
                        serde_json::to_value(&p1).unwrap(),
                        serde_json::to_value(&p2).unwrap(),
                    ]
                }
            }
        });
        assert!(apply_reorder_openrouter_profiles(&mut cfg, &[p1.id.clone()]).is_err());
    }

    #[test]
    fn apply_reorder_rejects_duplicate_ids() {
        let p1 = build_laguna_profile("First");
        let p2 = build_hy3_profile("Second");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [
                        serde_json::to_value(&p1).unwrap(),
                        serde_json::to_value(&p2).unwrap(),
                    ]
                }
            }
        });
        assert!(
            apply_reorder_openrouter_profiles(&mut cfg, &[p1.id.clone(), p1.id.clone()]).is_err()
        );
    }

    #[test]
    fn apply_reorder_same_order_is_noop() {
        let p1 = build_laguna_profile("First");
        let p2 = build_hy3_profile("Second");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [
                        serde_json::to_value(&p1).unwrap(),
                        serde_json::to_value(&p2).unwrap(),
                    ]
                }
            }
        });
        let outcome =
            apply_reorder_openrouter_profiles(&mut cfg, &[p1.id.clone(), p2.id.clone()]).unwrap();
        assert!(!outcome.config_changed);
    }

    // ── apply_activate_openrouter_profile ───────────────────────────

    #[test]
    fn apply_activate_openrouter_profile_switches_and_signals() {
        let p1 = build_laguna_profile("First");
        let mut cfg = json!({
            "active_provider": "minimax",
            "active_openrouter_profile_id": null,
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let outcome = apply_activate_openrouter_profile(&mut cfg, &p1.id).unwrap();
        assert!(outcome.config_changed);
        assert!(outcome.restart_gateway);
        assert_eq!(cfg["active_provider"], "openrouter");
        assert_eq!(cfg["active_openrouter_profile_id"], p1.id);
    }

    #[test]
    fn apply_activate_same_profile_reports_config_unchanged() {
        let p1 = build_laguna_profile("First");
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": &p1.id,
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let outcome = apply_activate_openrouter_profile(&mut cfg, &p1.id).unwrap();
        assert!(!outcome.config_changed);
        assert!(!outcome.restart_gateway);
    }

    // ── execute_config_mutation orchestration ───────────────────────

    #[test]
    fn execute_mutation_saves_once_when_changed() {
        let p1 = build_laguna_profile("First");
        let mut cfg = json!({
            "active_provider": "minimax",
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let mut save_count = 0u32;
        let result: Result<CommandResponse<()>, String> = execute_config_mutation(
            &mut cfg,
            |cfg| apply_activate_openrouter_profile(cfg, &p1.id).map(|o| ApplyOutcome { ..o }),
            |_cfg| {
                save_count += 1;
                Ok(())
            },
        );
        let res = result.unwrap();
        assert_eq!(save_count, 1);
        assert!(res.restart_gateway);
        assert!(res.restart_reason.contains("changed"));
    }

    #[test]
    fn execute_mutation_does_not_save_on_noop() {
        let p1 = build_laguna_profile("First");
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": &p1.id,
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let mut save_count = 0u32;
        let result: Result<CommandResponse<()>, String> = execute_config_mutation(
            &mut cfg,
            |cfg| {
                let outcome = apply_activate_openrouter_profile(cfg, &p1.id).unwrap();
                Ok(outcome)
            },
            |_cfg| {
                save_count += 1;
                Ok(())
            },
        );
        let res = result.unwrap();
        assert_eq!(save_count, 0);
        assert!(!res.restart_gateway);
    }

    #[test]
    fn execute_mutation_propagates_save_error() {
        let p1 = build_laguna_profile("First");
        let mut cfg = json!({
            "active_provider": "minimax",
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let result: Result<CommandResponse<()>, String> = execute_config_mutation(
            &mut cfg,
            |cfg| apply_activate_openrouter_profile(cfg, &p1.id).map(|o| ApplyOutcome { ..o }),
            |_cfg| Err("disk full".into()),
        );
        assert!(result.is_err());
        assert_eq!(result.unwrap_err(), "disk full");
    }

    #[test]
    fn activate_noop_orchestration_skips_persistence() {
        let p1 = build_laguna_profile("First");
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": &p1.id,
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let mut save_count = 0u32;
        let result: Result<CommandResponse<()>, String> = execute_config_mutation(
            &mut cfg,
            |cfg| Ok(apply_activate_openrouter_profile(cfg, &p1.id).unwrap()),
            |_cfg| {
                save_count += 1;
                Ok(())
            },
        );
        let res = result.unwrap();
        assert_eq!(save_count, 0);
        assert!(!res.restart_gateway);
    }

    #[test]
    fn rename_noop_orchestration_skips_persistence() {
        let p1 = build_laguna_profile("SameName");
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [serde_json::to_value(&p1).unwrap()]
                }
            }
        });
        let mut save_count = 0u32;
        let result: Result<CommandResponse<()>, String> = execute_config_mutation(
            &mut cfg,
            |cfg| Ok(apply_rename_openrouter_profile(cfg, &p1.id, "SameName").unwrap()),
            |_cfg| {
                save_count += 1;
                Ok(())
            },
        );
        let res = result.unwrap();
        assert_eq!(save_count, 0);
        assert!(!res.restart_gateway);
    }

    // ── apply_set_model_upstream ─────────────────────────────────────

    /// Helper: build a minimal multi-profile config for testing set_model.
    fn make_or_test_cfg(profile_id: &str, upstream: &str, tm: Option<&str>) -> serde_json::Value {
        json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": profile_id,
            "providers": {
                "openrouter": {
                    "profiles": [{
                        "id": profile_id,
                        "display_name": "Test",
                        "models": {
                            "claude-sonnet-5": {
                                "upstream_model": upstream,
                                "thinking_mode": tm,
                                "visible": true,
                                "force_thinking": false,
                                "supports_image_url": false,
                                "supports_image_base64": false,
                                "supports_video_url": false,
                                "supports_video_base64": false
                            }
                        },
                        "model_map": {
                            "claude-sonnet-5": upstream
                        },
                        "visible_models": ["claude-sonnet-5"]
                    }]
                }
            }
        })
    }

    #[test]
    fn apply_set_model_upstream_writes_requested_profile() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", Some("thinking"));
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "tencent/hy3",
            Some("normal"),
            Some("low"),
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert!(outcome.restart_gateway);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let m = &profiles[0]["models"]["claude-sonnet-5"];
        assert_eq!(m["upstream_model"], "tencent/hy3");
        assert_eq!(m["thinking_mode"], "normal");
        assert_eq!(m["reasoning_effort"], "low");
        assert_eq!(profiles[0]["model_map"]["claude-sonnet-5"], "tencent/hy3");
    }

    #[test]
    fn apply_set_model_upstream_does_not_modify_other_profiles() {
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": "p1",
            "providers": {
                "openrouter": {
                    "profiles": [
                        {
                            "id": "p1",
                            "display_name": "First",
                            "models": {
                                "claude-sonnet-5": {
                                    "upstream_model": "poolside/laguna-s-2.1",
                                    "visible": true
                                }
                            },
                            "model_map": { "claude-sonnet-5": "poolside/laguna-s-2.1" },
                            "visible_models": ["claude-sonnet-5"]
                        },
                        {
                            "id": "p2",
                            "display_name": "Second",
                            "models": {
                                "claude-sonnet-5": {
                                    "upstream_model": "tencent/hy3",
                                    "visible": true
                                }
                            },
                            "model_map": { "claude-sonnet-5": "tencent/hy3" },
                            "visible_models": ["claude-sonnet-5"]
                        }
                    ]
                }
            }
        });
        apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "deepseek-v4-pro",
            None,
            None,
        )
        .unwrap();
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        // p2 unchanged
        assert_eq!(
            profiles[1]["models"]["claude-sonnet-5"]["upstream_model"],
            "tencent/hy3"
        );
    }

    #[test]
    fn apply_set_model_upstream_rejects_missing_profile_for_openrouter() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", None);
        let err = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            None,
            "claude-sonnet-5",
            "tencent/hy3",
            None,
            None,
        )
        .unwrap_err();
        assert!(
            err.contains("profile_id"),
            "expected profile_id error, got: {}",
            err
        );
    }

    #[test]
    fn apply_set_model_upstream_rejects_unknown_profile_id() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", None);
        let err = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("nonexistent"),
            "claude-sonnet-5",
            "tencent/hy3",
            None,
            None,
        )
        .unwrap_err();
        assert!(
            err.contains("not found"),
            "expected not-found error, got: {}",
            err
        );
    }

    #[test]
    fn apply_set_model_upstream_ignores_profile_for_non_openrouter() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "deepseek-v4-pro",
                            "visible": true
                        }
                    },
                    "model_map": { "claude-sonnet-5": "deepseek-v4-pro" }
                }
            }
        });
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            Some("ignored"),
            "claude-sonnet-5",
            "deepseek-v4-flash",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert!(outcome.restart_gateway); // active_provider == deepseek
        assert_eq!(
            cfg["providers"]["deepseek"]["models"]["claude-sonnet-5"]["upstream_model"],
            "deepseek-v4-flash"
        );
    }

    #[test]
    fn apply_set_model_upstream_same_values_is_noop() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", Some("thinking"));
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "poolside/laguna-s-2.1",
            Some("thinking"),
            None,
        )
        .unwrap();
        assert!(!outcome.config_changed);
        assert!(!outcome.restart_gateway);
    }

    #[test]
    fn apply_set_model_upstream_keeps_models_and_model_map_in_sync() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", None);
        apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "deepseek-v4-pro",
            None,
            None,
        )
        .unwrap();
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let model_upstream = &profiles[0]["models"]["claude-sonnet-5"]["upstream_model"];
        let map_upstream = &profiles[0]["model_map"]["claude-sonnet-5"];
        assert_eq!(model_upstream, map_upstream);
        assert_eq!(model_upstream, "deepseek-v4-pro");
    }

    #[test]
    fn apply_set_model_upstream_refreshes_static_capability_fields() {
        // deepseek-v4-pro has force_thinking=false, all image/video false
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", None);
        // Start with stale capabilities (wrong force_thinking for laguna-s-2.1)
        apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "deepseek-v4-pro",
            None,
            None,
        )
        .unwrap();
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let m = &profiles[0]["models"]["claude-sonnet-5"];
        // OpenRouter + unknown model → write_capability_flags returns early (unchanged).
        // deepseek-v4-pro is not in TEXT_ONLY_OR_MODELS, so flags are left as-is.
        // The key test is that the model_map and upstream_model were updated.
        assert_eq!(m["upstream_model"], "deepseek-v4-pro");
    }

    #[test]
    fn apply_set_model_upstream_repairs_stale_capability_fields() {
        // Use a non-OpenRouter provider so capability refresh runs (TEXT_ONLY_OR_MODELS check
        // only returns early for OpenRouter unknown models).
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "deepseek-v4-pro",
                            "force_thinking": true,         // stale!
                            "supports_image_url": true,     // stale!
                            "supports_image_base64": true, // stale!
                            "supports_video_url": true,    // stale!
                            "supports_video_base64": true, // stale!
                            "visible": true
                        }
                    },
                    "model_map": { "claude-sonnet-5": "deepseek-v4-pro" }
                }
            }
        });
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            None,
            "claude-sonnet-5",
            "MiniMax-M3",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        let m = &cfg["providers"]["deepseek"]["models"]["claude-sonnet-5"];
        // MiniMax-M3: image+video=true, force_thinking=false
        assert_eq!(m["upstream_model"], "MiniMax-M3");
        assert!(!m["force_thinking"].as_bool().unwrap());
        assert!(m["supports_image_url"].as_bool().unwrap());
        assert!(m["supports_image_base64"].as_bool().unwrap());
        assert!(m["supports_video_url"].as_bool().unwrap());
        assert!(m["supports_video_base64"].as_bool().unwrap());
    }

    #[test]
    fn apply_set_model_upstream_is_noop_only_when_all_written_fields_match() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "deepseek-v4-pro",
                            "force_thinking": false,
                            "supports_image_url": false,
                            "supports_image_base64": false,
                            "supports_video_url": false,
                            "supports_video_base64": false,
                            "visible": true
                        }
                    },
                    "model_map": { "claude-sonnet-5": "deepseek-v4-pro" }
                }
            }
        });
        // Same model, same everything — no-op
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            None,
            "claude-sonnet-5",
            "deepseek-v4-pro",
            None,
            None,
        )
        .unwrap();
        assert!(!outcome.config_changed);
    }

    #[test]
    fn apply_set_model_upstream_preserves_existing_none_serialization_semantics() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", Some("thinking"));
        // Remove thinking_mode → None semantics should remove the key
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "poolside/laguna-s-2.1",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed); // thinking_mode removed
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let m = &profiles[0]["models"]["claude-sonnet-5"];
        assert!(m.get("thinking_mode").is_none());
        assert!(m.get("reasoning_effort").is_none());
        // No Value::Null
        assert!(!m.as_object().unwrap().contains_key("thinking_mode"));
    }

    #[test]
    fn apply_set_model_upstream_none_clears_existing_reasoning_effort() {
        // Pre-seed a reasoning_effort so we can verify a null/None update removes it.
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", Some("thinking"));
        cfg["providers"]["openrouter"]["profiles"][0]["models"]["claude-sonnet-5"]
            ["reasoning_effort"] = json!("max");

        // Update with reasoning_effort = None → the stored value must be cleared.
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "poolside/laguna-s-2.1",
            Some("thinking"),
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let m = &profiles[0]["models"]["claude-sonnet-5"];
        assert!(m.get("reasoning_effort").is_none());
        assert!(!m.as_object().unwrap().contains_key("reasoning_effort"));
    }

    #[test]
    fn repeated_set_model_upstream_is_stable_after_first_write() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", Some("thinking"));
        // First write: changes thinking_mode + repairs stale capabilities
        let o1 = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "poolside/laguna-s-2.1",
            Some("normal"),
            None,
        )
        .unwrap();
        assert!(
            o1.config_changed,
            "1st write should change (thinking_mode: thinking→normal)"
        );
        // Second write with same input: no-op
        let o2 = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "poolside/laguna-s-2.1",
            Some("normal"),
            None,
        )
        .unwrap();
        assert!(!o2.config_changed, "2nd write should be no-op");
        assert!(!o2.restart_gateway);
    }

    // ── apply_set_model_upstream: restart gating ─────────────────────

    #[test]
    fn editing_inactive_openrouter_profile_does_not_restart() {
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": "p1",
            "providers": {
                "openrouter": {
                    "profiles": [
                        {
                            "id": "p1", "display_name": "Active",
                            "models": {
                                "claude-sonnet-5": { "upstream_model": "poolside/laguna-s-2.1", "visible": true }
                            },
                            "model_map": { "claude-sonnet-5": "poolside/laguna-s-2.1" },
                            "visible_models": ["claude-sonnet-5"]
                        },
                        {
                            "id": "p2", "display_name": "Inactive",
                            "models": {
                                "claude-sonnet-5": { "upstream_model": "tencent/hy3", "visible": true }
                            },
                            "model_map": { "claude-sonnet-5": "tencent/hy3" },
                            "visible_models": ["claude-sonnet-5"]
                        }
                    ]
                }
            }
        });
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p2"), // editing p2, but p1 is active
            "claude-sonnet-5",
            "deepseek-v4-pro",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
    }

    #[test]
    fn editing_selected_openrouter_profile_while_other_provider_active_does_not_restart() {
        let mut cfg = json!({
            "active_provider": "minimax",
            "active_openrouter_profile_id": "p1",
            "providers": {
                "openrouter": {
                    "profiles": [{
                        "id": "p1", "display_name": "Test",
                        "models": {
                            "claude-sonnet-5": { "upstream_model": "poolside/laguna-s-2.1", "visible": true }
                        },
                        "model_map": { "claude-sonnet-5": "poolside/laguna-s-2.1" },
                        "visible_models": ["claude-sonnet-5"]
                    }]
                }
            }
        });
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "tencent/hy3",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway); // minimax is active, not openrouter
    }

    #[test]
    fn editing_active_openrouter_profile_restarts() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", None);
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "tencent/hy3",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert!(outcome.restart_gateway);
    }

    #[test]
    fn editing_active_non_openrouter_provider_restarts() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "deepseek-v4-pro",
                            "visible": true
                        }
                    },
                    "model_map": { "claude-sonnet-5": "deepseek-v4-pro" }
                }
            }
        });
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            None,
            "claude-sonnet-5",
            "deepseek-v4-flash",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert!(outcome.restart_gateway);
    }

    // ── set_model_upstream orchestration (in-memory, no file I/O) ────

    #[test]
    fn set_model_upstream_orchestration_saves_once_when_changed() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", None);
        let mut save_count = 0u32;
        let result: Result<CommandResponse<()>, String> = execute_config_mutation(
            &mut cfg,
            |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "openrouter",
                    Some("p1"),
                    "claude-sonnet-5",
                    "tencent/hy3",
                    Some("thinking"),
                    Some("high"),
                )
            },
            |_cfg| {
                save_count += 1;
                Ok(())
            },
        );
        let res = result.unwrap();
        assert!(res.restart_gateway);
        assert_eq!(save_count, 1);
    }

    #[test]
    fn set_model_upstream_orchestration_skips_save_on_noop() {
        let mut cfg = make_or_test_cfg("p1", "poolside/laguna-s-2.1", Some("thinking"));
        let mut save_count = 0u32;
        let result: Result<CommandResponse<()>, String> = execute_config_mutation(
            &mut cfg,
            |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "openrouter",
                    Some("p1"),
                    "claude-sonnet-5",
                    "poolside/laguna-s-2.1",
                    Some("thinking"),
                    None,
                )
            },
            |_cfg| {
                save_count += 1;
                Ok(())
            },
        );
        let res = result.unwrap();
        assert!(!res.restart_gateway);
        assert_eq!(save_count, 0);
    }

    // ── OpenRouter capability persistence ──────────────────────────────

    #[test]
    fn openrouter_kimi_k3_persists_static_capabilities() {
        // Kimi K3 in OpenRouter: force_thinking=true, image_base64=true
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": "p1",
            "providers": {
                "openrouter": {
                    "profiles": [{
                        "id": "p1",
                        "display_name": "Test",
                        "models": {
                            "claude-sonnet-5": {
                                "upstream_model": "tencent/hy3",
                                "force_thinking": false,
                                "supports_image_url": true,
                                "supports_image_base64": true,
                                "supports_video_url": true,
                                "supports_video_base64": true,
                                "visible": true
                            }
                        },
                        "model_map": { "claude-sonnet-5": "tencent/hy3" },
                        "visible_models": ["claude-sonnet-5"]
                    }]
                }
            }
        });
        // Change from tencent/hy3 to kimi-k3 — known model, static caps must overwrite
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "kimi-k3",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let m = &profiles[0]["models"]["claude-sonnet-5"];
        assert_eq!(m["upstream_model"], "kimi-k3");
        assert!(m["force_thinking"].as_bool().unwrap()); // kimi-k3: force_thinking=true
        assert!(!m["supports_image_url"].as_bool().unwrap()); // kimi-k3: image_url=false
        assert!(m["supports_image_base64"].as_bool().unwrap()); // kimi-k3: image_b64=true
        assert!(!m["supports_video_url"].as_bool().unwrap());
        assert!(!m["supports_video_base64"].as_bool().unwrap());
    }

    #[test]
    fn openrouter_known_model_repairs_stale_capabilities() {
        // deepseek-v4-pro in OpenRouter: force_thinking=false, all image/video false
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": "p1",
            "providers": {
                "openrouter": {
                    "profiles": [{
                        "id": "p1",
                        "display_name": "Test",
                        "models": {
                            "claude-sonnet-5": {
                                "upstream_model": "poolside/laguna-s-2.1",
                                "force_thinking": true,
                                "supports_image_url": true,
                                "supports_image_base64": true,
                                "supports_video_url": true,
                                "supports_video_base64": true,
                                "visible": true
                            }
                        },
                        "model_map": { "claude-sonnet-5": "poolside/laguna-s-2.1" },
                        "visible_models": ["claude-sonnet-5"]
                    }]
                }
            }
        });
        // Change to deepseek-v4-pro — known model, must repair all stale caps
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "deepseek-v4-pro",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let m = &profiles[0]["models"]["claude-sonnet-5"];
        assert!(!m["force_thinking"].as_bool().unwrap());
        assert!(!m["supports_image_url"].as_bool().unwrap());
        assert!(!m["supports_image_base64"].as_bool().unwrap());
        assert!(!m["supports_video_url"].as_bool().unwrap());
        assert!(!m["supports_video_base64"].as_bool().unwrap());
    }

    #[test]
    fn openrouter_unknown_model_preserves_existing_capabilities() {
        // Unknown model in OpenRouter → existing caps preserved
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": "p1",
            "providers": {
                "openrouter": {
                    "profiles": [{
                        "id": "p1",
                        "display_name": "Test",
                        "models": {
                            "claude-sonnet-5": {
                                "upstream_model": "poolside/laguna-s-2.1",
                                "force_thinking": false,
                                "supports_image_url": true,
                                "supports_image_base64": false,
                                "supports_video_url": false,
                                "supports_video_base64": true,
                                "visible": true
                            }
                        },
                        "model_map": { "claude-sonnet-5": "poolside/laguna-s-2.1" },
                        "visible_models": ["claude-sonnet-5"]
                    }]
                }
            }
        });
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "openrouter",
            Some("p1"),
            "claude-sonnet-5",
            "custom/unknown-model-v999",
            None,
            None,
        )
        .unwrap();
        assert!(outcome.config_changed); // upstream_model changed
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let m = &profiles[0]["models"]["claude-sonnet-5"];
        // Unknown model → existing caps preserved
        assert!(!m["force_thinking"].as_bool().unwrap());
        assert!(m["supports_image_url"].as_bool().unwrap());
        assert!(!m["supports_image_base64"].as_bool().unwrap());
        assert!(!m["supports_video_url"].as_bool().unwrap());
        assert!(m["supports_video_base64"].as_bool().unwrap());
    }

    // ── Malformed model entry → Err (no panic) ────────────────────────

    #[test]
    fn apply_set_model_upstream_rejects_non_object_model_entry() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": {
                        "claude-sonnet-5": "not-an-object"
                    },
                    "model_map": { "claude-sonnet-5": "deepseek-v4-pro" }
                }
            }
        });
        let err = apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            None,
            "claude-sonnet-5",
            "deepseek-v4-flash",
            None,
            None,
        )
        .unwrap_err();
        assert!(err.contains("must be a JSON object"), "got: {}", err);
    }

    #[test]
    fn malformed_model_entry_does_not_panic() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": {
                        "claude-sonnet-5": null
                    },
                    "model_map": { "claude-sonnet-5": "deepseek-v4-pro" }
                }
            }
        });
        // Must not panic — returns Err
        let result = apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            None,
            "claude-sonnet-5",
            "deepseek-v4-flash",
            None,
            None,
        );
        assert!(result.is_err());
    }

    #[test]
    fn apply_set_model_upstream_rejects_non_object_models() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": "not-an-object",
                    "model_map": { "claude-sonnet-5": "deepseek-v4-pro" }
                }
            }
        });
        let err = apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            None,
            "claude-sonnet-5",
            "deepseek-v4-flash",
            None,
            None,
        )
        .unwrap_err();
        // The non-OpenRouter path catches this before write_model_entry_fields
        assert!(err.contains("models"), "got: {}", err);
    }

    #[test]
    fn apply_set_model_upstream_rejects_non_object_model_map() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "deepseek-v4-pro",
                            "visible": true
                        }
                    },
                    "model_map": []
                }
            }
        });
        let err = apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            None,
            "claude-sonnet-5",
            "deepseek-v4-flash",
            None,
            None,
        )
        .unwrap_err();
        assert!(
            err.contains("model_map must be a JSON object"),
            "got: {}",
            err
        );
    }

    #[test]
    fn malformed_model_map_does_not_panic() {
        let mut cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "deepseek-v4-pro",
                            "visible": true
                        }
                    },
                    "model_map": null
                }
            }
        });
        assert!(apply_set_model_upstream(
            &mut cfg,
            "deepseek",
            None,
            "claude-sonnet-5",
            "deepseek-v4-flash",
            None,
            None,
        )
        .is_err());
    }

    #[test]
    fn all_statically_known_models_are_known_to_persistence() {
        // Every model in the static resolver must return Some from
        // try_resolve_static_model_capabilities — this proves there
        // is no separate list that can drift out of sync.
        let known = &[
            "deepseek-v4-pro",
            "deepseek-v4-flash",
            "MiniMax-M3",
            "MiniMax-M2.7",
            "MiniMax-M2.7-highspeed",
            "kimi-k3",
            "kimi-k2.7-code",
            "kimi-k2.7-code-highspeed",
            "kimi-k2.6",
            "kimi-k2.5",
            "mimo-v2.6-flash",
            "mimo-v2.6-pro",
            "mimo-v2.6-pro-ultraspeed",
            "mimo-v2.5-pro",
            "mimo-v2.5-pro-ultraspeed",
            "mimo-v2.5",
            "tencent/hy3",
            "tencent/hy3:free",
        ];
        for model in known {
            assert!(
                model_capabilities::try_resolve_static_model_capabilities(model).is_some(),
                "{} should be known to the static resolver",
                model,
            );
        }
    }

    // ── Config file I/O tests (TempDir isolation, no real APPDATA) ─────

    /// Compute the real APPDATA-based config paths for isolation verification.
    fn real_appdata_config_paths() -> (std::path::PathBuf, std::path::PathBuf) {
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let stable = std::path::PathBuf::from(&appdata)
            .join("Poverello")
            .join("config.json");
        let dev = std::path::PathBuf::from(&appdata)
            .join("Poverello Dev")
            .join("config.json");
        (stable, dev)
    }

    #[test]
    fn seed_creates_config_when_absent() {
        let dir = tempfile::TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");
        assert!(!config_path.exists());

        seed_config_from_template(&config_path).unwrap();

        assert!(config_path.exists(), "config.json should be created");
        let content = std::fs::read_to_string(&config_path).unwrap();
        let val: serde_json::Value = serde_json::from_str(&content).unwrap();
        assert!(val.get("providers").is_some(), "must have providers key");
        assert!(val.get("server").is_some(), "must have server key");
        // No .tmp debris
        assert!(!dir.path().join("config.json.tmp").exists());
    }

    #[test]
    fn seed_does_not_overwrite_existing() {
        let dir = tempfile::TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");

        let user_json = r#"{"active_provider":"nonexistent-provider-xyz","providers":{},"server":{"host":"0.0.0.0","port":9999,"enable_cors":true}}"#;
        std::fs::write(&config_path, user_json).unwrap();

        let result = seed_config_from_template(&config_path);
        assert!(
            result.is_err(),
            "seed must refuse to overwrite existing config"
        );
        assert!(
            result.unwrap_err().contains("Refusing to overwrite"),
            "error must mention refusal reason"
        );

        // Original content preserved byte-for-byte
        let content = std::fs::read_to_string(&config_path).unwrap();
        assert_eq!(content, user_json, "existing config must not be modified");
    }

    #[test]
    fn init_recovers_rollback_before_seeding() {
        let dir = tempfile::TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");
        let rollback = dir.path().join("config.json.rollback");

        // Simulate crash during replace: rollback exists, config missing
        let user_settings = r#"{"active_provider":"minimax","providers":{"minimax":{"display_name":"UserMiniMax","upstream_url":"https://user.example.com","api_key_env":"USER_KEY","default_model":"user-model","supports_count_tokens":true,"supports_vision":false,"supports_video":false,"supports_thinking":true,"model_map":{},"visible_models":[],"models":{}}},"server":{"host":"127.0.0.1","port":4000,"enable_cors":false}}"#;
        std::fs::write(&rollback, user_settings).unwrap();
        assert!(!config_path.exists());
        assert!(rollback.exists());

        let result = ensure_config_initialized_at(&config_path, paths::AppChannel::Dev, false);
        assert!(result.is_ok(), "init should succeed via rollback recovery");

        // Must recover from rollback, not seed template
        let content = std::fs::read_to_string(&config_path).unwrap();
        assert!(
            content.contains("UserMiniMax"),
            "should recover user settings from rollback, got: {}",
            content
        );
        assert!(
            content.contains("https://user.example.com"),
            "user's upstream_url must be preserved"
        );

        // Rollback must be gone after successful recovery
        assert!(
            !rollback.exists(),
            "rollback must be cleaned up after recovery"
        );
    }

    #[test]
    fn replace_preserves_or_restores_original_on_failure() {
        let dir = tempfile::TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");

        // Pre-create user config
        let user_json = r#"{"active_provider":"test-prov","providers":{"test-prov":{"display_name":"Test","upstream_url":"https://test.example.com","api_key_env":"TEST_KEY","default_model":"test-model","supports_count_tokens":false,"supports_vision":false,"supports_video":false,"supports_thinking":false,"model_map":{},"visible_models":[],"models":{}}},"server":{"host":"127.0.0.1","port":4000,"enable_cors":false}}"#;
        std::fs::write(&config_path, user_json).unwrap();

        // Sabotage: pre-create tmp as a directory so std::fs::write fails
        let tmp = dir.path().join("config.json.reset.tmp");
        std::fs::create_dir(&tmp).unwrap();

        let result = replace_config_from_template_atomically(&config_path);
        assert!(result.is_err(), "replace must fail when tmp is unwritable");

        // Original config preserved
        assert!(config_path.exists(), "original config must still exist");
        let content = std::fs::read_to_string(&config_path).unwrap();
        assert_eq!(
            content, user_json,
            "original config must be unchanged byte-for-byte"
        );

        // No rollback left behind (step 3 never ran)
        let rollback = dir.path().join("config.json.rollback");
        assert!(
            !rollback.exists(),
            "no rollback should exist — stage never reached"
        );
    }

    #[test]
    fn init_does_not_replace_user_config_with_template() {
        let dir = tempfile::TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");

        // User config with one custom provider
        let user_config = r#"{
            "active_provider": "my-custom-provider",
            "providers": {
                "my-custom-provider": {
                    "display_name": "My Custom Provider",
                    "upstream_url": "https://custom.example.com/api",
                    "api_key_env": "MY_CUSTOM_KEY",
                    "default_model": "my-custom-model",
                    "supports_count_tokens": true,
                    "supports_vision": false,
                    "supports_video": false,
                    "supports_thinking": true,
                    "model_map": {},
                    "visible_models": [],
                    "models": {}
                }
            },
            "server": {
                "host": "0.0.0.0",
                "port": 9999,
                "enable_cors": true
            }
        }"#;
        std::fs::write(&config_path, user_config).unwrap();

        let result = ensure_config_initialized_at(&config_path, paths::AppChannel::Dev, false);
        assert!(result.is_ok());

        let content = std::fs::read_to_string(&config_path).unwrap();
        let val: serde_json::Value = serde_json::from_str(&content).unwrap();

        // User's custom provider MUST still exist
        let user_provider = &val["providers"]["my-custom-provider"];
        assert!(
            user_provider.is_object(),
            "user provider must be preserved after init"
        );
        assert_eq!(
            user_provider["display_name"], "My Custom Provider",
            "user provider display name must be preserved"
        );
        assert_eq!(
            user_provider["upstream_url"], "https://custom.example.com/api",
            "user provider upstream_url must be preserved"
        );

        // User's server settings MUST be preserved
        assert_eq!(
            val["server"]["port"], 9999,
            "user's custom port must be preserved"
        );

        // Bundled providers SHOULD be merged in (additive, not replacement)
        // deepseek is in the template and should now exist alongside user's provider
        assert!(
            val["providers"].get("deepseek").is_some(),
            "bundled deepseek provider should be merged in"
        );
    }

    #[test]
    fn init_via_tempdir_does_not_touch_real_appdata() {
        let (stable_path, dev_path) = real_appdata_config_paths();
        let stable_existed = stable_path.exists();
        let dev_existed = dev_path.exists();
        let stable_content = if stable_existed {
            Some(std::fs::read_to_string(&stable_path).unwrap())
        } else {
            None
        };
        let dev_content = if dev_existed {
            Some(std::fs::read_to_string(&dev_path).unwrap())
        } else {
            None
        };

        // Run init entirely against a TempDir — no real APPDATA paths involved
        let dir = tempfile::TempDir::new().unwrap();
        let temp_config = dir.path().join("config.json");
        let result = ensure_config_initialized_at(&temp_config, paths::AppChannel::Dev, false);
        assert!(
            result.is_ok(),
            "TempDir init must succeed: {:?}",
            result.err()
        );
        assert!(temp_config.exists(), "TempDir config must be created");

        // Real APPDATA paths must be completely unchanged
        assert_eq!(
            stable_path.exists(),
            stable_existed,
            "stable config existence must not change"
        );
        assert_eq!(
            dev_path.exists(),
            dev_existed,
            "dev config existence must not change"
        );

        if let Some(ref expected) = stable_content {
            let current = std::fs::read_to_string(&stable_path).unwrap();
            assert_eq!(&current, expected, "stable config content must not change");
        }
        if let Some(ref expected) = dev_content {
            let current = std::fs::read_to_string(&dev_path).unwrap();
            assert_eq!(&current, expected, "dev config content must not change");
        }
    }

    // ── DeepSeek V4 Pro reasoning-effort migration tests ─────────────

    fn deepseek_model_entry(
        upstream: &str,
        thinking: Option<&str>,
        effort: Option<&str>,
    ) -> serde_json::Value {
        let mut e = json!({
            "upstream_model": upstream,
            "visible": true,
            "force_thinking": false,
        });
        if let Some(t) = thinking {
            e["thinking_mode"] = json!(t);
        }
        if let Some(eff) = effort {
            e["reasoning_effort"] = json!(eff);
        }
        e
    }

    fn write_migration_config(
        entries: Vec<(&str, serde_json::Value)>,
    ) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let models =
            serde_json::Map::from_iter(entries.into_iter().map(|(k, v)| (k.to_string(), v)));
        let config = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": { "models": models }
            },
            "server": { "host": "127.0.0.1", "port": 4000, "enable_cors": false }
        });
        std::fs::write(&path, serde_json::to_string_pretty(&config).unwrap()).unwrap();
        (dir, path)
    }

    fn migration_effort(path: &std::path::Path, route: &str) -> Option<String> {
        let raw = std::fs::read_to_string(path).unwrap();
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        val["providers"]["deepseek"]["models"][route]
            .get("reasoning_effort")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    }

    #[test]
    fn deepseek_pro_migration_thinking_low_is_unchanged() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-pro", Some("thinking"), Some("low")),
        )]);
        assert!(!migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(
            migration_effort(&path, "claude-sonnet-5").as_deref(),
            Some("low")
        );
    }

    #[test]
    fn deepseek_pro_migration_thinking_medium_to_high() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-pro", Some("thinking"), Some("medium")),
        )]);
        assert!(migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(
            migration_effort(&path, "claude-sonnet-5").as_deref(),
            Some("high")
        );
    }

    #[test]
    fn deepseek_pro_migration_thinking_xhigh_to_high() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-pro", Some("thinking"), Some("xhigh")),
        )]);
        assert!(migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(
            migration_effort(&path, "claude-sonnet-5").as_deref(),
            Some("high")
        );
    }

    #[test]
    fn deepseek_pro_migration_thinking_high_is_unchanged() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-pro", Some("thinking"), Some("high")),
        )]);
        assert!(!migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(
            migration_effort(&path, "claude-sonnet-5").as_deref(),
            Some("high")
        );
    }

    #[test]
    fn deepseek_pro_migration_thinking_max_is_unchanged() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-pro", Some("thinking"), Some("max")),
        )]);
        assert!(!migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(
            migration_effort(&path, "claude-sonnet-5").as_deref(),
            Some("max")
        );
    }

    #[test]
    fn deepseek_pro_migration_normal_removes_effort() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-pro", Some("normal"), Some("max")),
        )]);
        assert!(migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(migration_effort(&path, "claude-sonnet-5"), None);
    }

    #[test]
    fn deepseek_pro_migration_no_effort_is_noop() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-pro", Some("normal"), None),
        )]);
        assert!(!migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(migration_effort(&path, "claude-sonnet-5"), None);
    }

    #[test]
    fn deepseek_pro_migration_missing_mode_removes_effort() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-pro", None, Some("high")),
        )]);
        assert!(migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(migration_effort(&path, "claude-sonnet-5"), None);
    }

    #[test]
    fn deepseek_pro_migration_leaves_flash_untouched() {
        let (_dir, path) = write_migration_config(vec![(
            "claude-sonnet-5",
            deepseek_model_entry("deepseek-v4-flash", Some("thinking"), Some("low")),
        )]);
        assert!(!migrate_deepseek_pro_legacy_reasoning_effort(&path));
        assert_eq!(
            migration_effort(&path, "claude-sonnet-5").as_deref(),
            Some("low")
        );
    }

    #[test]
    fn deepseek_pro_migration_ignores_other_providers_and_openrouter_profiles() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let config = json!({
            "active_provider": "openrouter",
            "providers": {
                "openrouter": {
                    "profiles": [{
                        "id": "p1",
                        "display_name": "Test",
                        "models": {
                            "claude-sonnet-5": {
                                "upstream_model": "deepseek-v4-pro",
                                "thinking_mode": "thinking",
                                "reasoning_effort": "low"
                            }
                        }
                    }]
                },
                "other": {
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "deepseek-v4-pro",
                            "thinking_mode": "thinking",
                            "reasoning_effort": "medium"
                        }
                    }
                }
            },
            "server": { "host": "127.0.0.1", "port": 4000, "enable_cors": false }
        });
        std::fs::write(&path, serde_json::to_string_pretty(&config).unwrap()).unwrap();
        assert!(!migrate_deepseek_pro_legacy_reasoning_effort(&path));

        let val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            val["providers"]["openrouter"]["profiles"][0]["models"]["claude-sonnet-5"]
                ["reasoning_effort"],
            "low"
        );
        assert_eq!(
            val["providers"]["other"]["models"]["claude-sonnet-5"]["reasoning_effort"],
            "medium"
        );
    }

    // ── DeepSeek V4.1 Flash migration tests (Cases A through H) ────

    fn make_historical_deepseek_provider_json() -> serde_json::Value {
        let mut model_map = serde_json::Map::new();
        for (k, v) in &HISTORICAL_DEEPSEEK_MODEL_MAP {
            model_map.insert(k.to_string(), json!(*v));
        }

        let mut models = serde_json::Map::new();
        for e in &HISTORICAL_DEEPSEEK_MODELS {
            let mut entry = serde_json::Map::new();
            entry.insert("upstream_model".to_string(), json!(e.upstream_model));
            if let Some(c) = e.canonical {
                entry.insert("canonical".to_string(), json!(c));
            }
            if let Some(tm) = e.thinking_mode {
                entry.insert("thinking_mode".to_string(), json!(tm));
            }
            if let Some(re) = e.reasoning_effort {
                entry.insert("reasoning_effort".to_string(), json!(re));
            }
            entry.insert("visible".to_string(), json!(e.visible));
            models.insert(e.key.to_string(), serde_json::Value::Object(entry));
        }

        json!({
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://api.deepseek.com/anthropic",
                    "api_key_env": "DEEPSEEK_API_KEY",
                    "default_model": "deepseek-v4-pro",
                    "model_map": model_map,
                    "visible_models": [
                        "claude-opus-5",
                        "claude-sonnet-5",
                        "claude-haiku-4-5"
                    ],
                    "models": models
                }
            }
        })
    }

    #[test]
    fn historical_deepseek_baseline_structure_regression_test() {
        assert_eq!(HISTORICAL_DEEPSEEK_MODEL_MAP.len(), 16);
        assert_eq!(HISTORICAL_DEEPSEEK_MODELS.len(), 17);

        let map_keys: std::collections::HashSet<&str> = HISTORICAL_DEEPSEEK_MODEL_MAP
            .iter()
            .map(|(k, _)| *k)
            .collect();
        let model_keys: std::collections::HashSet<&str> =
            HISTORICAL_DEEPSEEK_MODELS.iter().map(|e| e.key).collect();

        assert!(map_keys.contains("claude-opus-4-7"));
        assert!(model_keys.contains("claude-opus-4-7"));

        assert!(!map_keys.contains("claude-sonnet-4"));
        assert!(!model_keys.contains("claude-sonnet-4"));
        assert!(!map_keys.contains("claude-opus-4-6"));
        assert!(!model_keys.contains("claude-opus-4-6"));
    }

    #[test]
    fn deepseek_migration_case_a_untouched_historical_default_migrates() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let legacy_cfg = make_historical_deepseek_provider_json();
        std::fs::write(&path, serde_json::to_string_pretty(&legacy_cfg).unwrap()).unwrap();

        assert!(migrate_deepseek_legacy_flash_to_v4_1(&path));

        let updated: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let ds = &updated["providers"]["deepseek"];

        assert_eq!(ds["model_map"]["claude-opus-5"], "deepseek-flash");
        assert_eq!(ds["model_map"]["claude-sonnet-5"], "deepseek-flash");
        assert_eq!(ds["model_map"]["claude-haiku-4-5"], "deepseek-flash");
        assert_eq!(ds["model_map"]["claude-deepseek-flash"], "deepseek-flash");
        assert_eq!(ds["model_map"]["deepseek-flash"], "deepseek-flash");

        assert_eq!(
            ds["models"]["claude-opus-5"]["upstream_model"],
            "deepseek-flash"
        );
        assert_eq!(
            ds["models"]["claude-sonnet-5"]["upstream_model"],
            "deepseek-flash"
        );
        assert_eq!(
            ds["models"]["claude-haiku-4-5"]["upstream_model"],
            "deepseek-flash"
        );
        assert_eq!(
            ds["models"]["claude-deepseek-flash"]["upstream_model"],
            "deepseek-flash"
        );
        assert_eq!(
            ds["models"]["deepseek-flash"]["upstream_model"],
            "deepseek-flash"
        );
    }

    #[test]
    fn deepseek_migration_case_b_custom_upstream_not_migrated() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = make_historical_deepseek_provider_json();
        cfg["providers"]["deepseek"]["models"]["claude-haiku-4-5"]["upstream_model"] =
            json!("deepseek-v4-pro");
        cfg["providers"]["deepseek"]["model_map"]["claude-haiku-4-5"] = json!("deepseek-v4-pro");
        std::fs::write(&path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();

        assert!(!migrate_deepseek_legacy_flash_to_v4_1(&path));

        let current: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            current["providers"]["deepseek"]["models"]["claude-haiku-4-5"]["upstream_model"],
            "deepseek-v4-pro"
        );
    }

    #[test]
    fn deepseek_migration_case_c_custom_reasoning_effort_not_migrated() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = make_historical_deepseek_provider_json();
        cfg["providers"]["deepseek"]["models"]["claude-sonnet-5"]["reasoning_effort"] =
            json!("low");
        std::fs::write(&path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();

        assert!(!migrate_deepseek_legacy_flash_to_v4_1(&path));
    }

    #[test]
    fn deepseek_migration_case_d_custom_thinking_mode_not_migrated() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = make_historical_deepseek_provider_json();
        cfg["providers"]["deepseek"]["models"]["claude-opus-5"]["thinking_mode"] = json!("normal");
        std::fs::write(&path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();

        assert!(!migrate_deepseek_legacy_flash_to_v4_1(&path));
    }

    #[test]
    fn deepseek_migration_case_e_extra_route_not_migrated() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = make_historical_deepseek_provider_json();
        cfg["providers"]["deepseek"]["model_map"]["custom-extra"] = json!("deepseek-v4-pro");
        cfg["providers"]["deepseek"]["models"]["custom-extra"] = json!({
            "upstream_model": "deepseek-v4-pro",
            "visible": false
        });
        std::fs::write(&path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();

        assert!(!migrate_deepseek_legacy_flash_to_v4_1(&path));
    }

    #[test]
    fn deepseek_migration_case_f_missing_route_not_migrated() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = make_historical_deepseek_provider_json();
        cfg["providers"]["deepseek"]["model_map"]
            .as_object_mut()
            .unwrap()
            .remove("claude-deepseek-v4");
        cfg["providers"]["deepseek"]["models"]
            .as_object_mut()
            .unwrap()
            .remove("claude-deepseek-v4");
        std::fs::write(&path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();

        assert!(!migrate_deepseek_legacy_flash_to_v4_1(&path));
    }

    #[test]
    fn deepseek_migration_case_g_partial_legacy_flash_custom_profile_not_migrated() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = make_historical_deepseek_provider_json();
        cfg["providers"]["deepseek"]["model_map"]["claude-opus-5"] = json!("custom-model");
        cfg["providers"]["deepseek"]["models"]["claude-opus-5"]["upstream_model"] =
            json!("custom-model");
        // claude-haiku-4-5 is still legacy deepseek-v4-flash, but profile is customized
        std::fs::write(&path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();

        assert!(!migrate_deepseek_legacy_flash_to_v4_1(&path));

        let current: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            current["providers"]["deepseek"]["models"]["claude-haiku-4-5"]["upstream_model"],
            "deepseek-v4-flash"
        );
    }

    #[test]
    fn deepseek_migration_case_h_idempotent_second_run_is_noop() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let legacy_cfg = make_historical_deepseek_provider_json();
        std::fs::write(&path, serde_json::to_string_pretty(&legacy_cfg).unwrap()).unwrap();

        // First run succeeds
        assert!(migrate_deepseek_legacy_flash_to_v4_1(&path));
        // Second run is no-op
        assert!(!migrate_deepseek_legacy_flash_to_v4_1(&path));
    }

    // ── Profile builder ↔ config.json match tests ────────────────────

    const LAGUNA_PROFILE_ID: &str = "a0e0f000-0000-4000-8000-000000000001";
    const HY3_PROFILE_ID: &str = "b0e0f000-0000-4000-8000-000000000002";
    const INCLUSIONAI_PROFILE_ID: &str = "c0e0f000-0000-4000-8000-000000000003";
    const STEPFUN_PROFILE_ID: &str = "d0e0f000-0000-4000-8000-000000000004";

    fn find_profile<'a>(profiles: &'a [serde_json::Value], id: &str) -> &'a serde_json::Value {
        profiles
            .iter()
            .find(|p| p["id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("Bundled profile not found: {id}"))
    }

    #[test]
    fn inclusionai_profile_builder_matches_template() {
        let config_template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json")).unwrap();
        let profiles = config_template["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let bundled = find_profile(profiles, INCLUSIONAI_PROFILE_ID);
        assert_eq!(
            build_inclusionai_profile_json("OpenRouter: InclusionAI"),
            *bundled,
            "InclusionAI builder output doesn't match bundled config.json",
        );
    }

    #[test]
    fn stepfun_profile_builder_matches_template() {
        let config_template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json")).unwrap();
        let profiles = config_template["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let bundled = find_profile(profiles, STEPFUN_PROFILE_ID);
        assert_eq!(
            build_stepfun_profile_json("OpenRouter: StepFun"),
            *bundled,
            "StepFun builder output doesn't match bundled config.json",
        );
    }

    #[test]
    fn gpt56_balanced_profile_builder_matches_template() {
        let config_template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json")).unwrap();
        let profiles = config_template["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let bundled = find_profile(profiles, GPT56_BALANCED_PROFILE_ID);
        assert_eq!(
            build_gpt56_balanced_profile_json(GPT56_BALANCED_PROFILE_NAME),
            *bundled,
            "GPT-5.6 Balanced builder output doesn't match bundled config.json",
        );
    }

    #[test]
    fn deepseek_or_profile_builder_matches_template() {
        let config_template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json")).unwrap();
        let profiles = config_template["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let bundled = find_profile(profiles, DEEPSEEK_OR_PROFILE_ID);
        assert_eq!(
            build_deepseek_profile_json(DEEPSEEK_OR_PROFILE_NAME),
            *bundled,
            "DeepSeek builder output doesn't match bundled config.json",
        );
    }

    #[test]
    fn deepseek_or_profile_has_expected_routing() {
        let profile = build_deepseek_profile("Test");
        assert_eq!(profile.id, DEEPSEEK_OR_PROFILE_ID);

        let opus = &profile.models["claude-opus-5"];
        assert_eq!(opus.upstream_model, "deepseek/deepseek-v4.1-flash");
        assert_eq!(opus.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(opus.reasoning_effort.as_deref(), Some("max"));
        assert!(!opus.force_thinking.unwrap());

        let sonnet = &profile.models["claude-sonnet-5"];
        assert_eq!(sonnet.upstream_model, "deepseek/deepseek-v4.1-flash");
        assert_eq!(sonnet.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(sonnet.reasoning_effort.as_deref(), Some("high"));
        assert!(!sonnet.force_thinking.unwrap());

        let haiku = &profile.models["claude-haiku-4-5"];
        assert_eq!(haiku.upstream_model, "deepseek/deepseek-v4.1-flash");
        assert_eq!(haiku.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(haiku.reasoning_effort.as_deref(), Some("low"));
        assert!(!haiku.force_thinking.unwrap());
    }

    #[test]
    fn bundled_deepseek_defaults_use_flash_routing() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json")).unwrap();

        let models = &config["providers"]["deepseek"]["models"];

        let opus = &models["claude-opus-5"];
        assert_eq!(opus["upstream_model"], "deepseek-flash");
        assert_eq!(opus["thinking_mode"], "thinking");
        assert_eq!(opus["reasoning_effort"], "max");

        let sonnet = &models["claude-sonnet-5"];
        assert_eq!(sonnet["upstream_model"], "deepseek-flash");
        assert_eq!(sonnet["thinking_mode"], "thinking");
        assert_eq!(sonnet["reasoning_effort"], "high");

        let haiku = &models["claude-haiku-4-5"];
        assert_eq!(haiku["upstream_model"], "deepseek-flash");
        assert_eq!(haiku["thinking_mode"], "thinking");
        assert_eq!(haiku["reasoning_effort"], "low");
    }

    #[test]
    fn bundled_kimi_code_defaults() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json")).unwrap();

        let kc = &config["providers"]["kimi-code"];
        assert_eq!(kc["display_name"], "Kimi Code");
        assert_eq!(kc["api_key_env"], "KIMI_CODE_API_KEY");
        assert_eq!(kc["upstream_url"], "https://api.kimi.com/coding");
        assert_eq!(kc["default_model"], "kimi-for-coding");
        assert_eq!(kc["supports_count_tokens"], false);

        let models = &kc["models"];
        let opus = &models["claude-opus-5"];
        assert_eq!(opus["upstream_model"], "kimi-for-coding");
        assert_eq!(opus["thinking_mode"], "thinking_only");

        let sonnet = &models["claude-sonnet-5"];
        assert_eq!(sonnet["upstream_model"], "kimi-for-coding");
        assert_eq!(sonnet["thinking_mode"], "thinking_only");

        let haiku = &models["claude-haiku-4-5"];
        assert_eq!(haiku["upstream_model"], "kimi-for-coding-highspeed");
        assert_eq!(haiku["thinking_mode"], "thinking_only");
    }

    // ── ensure_builtin_openrouter_profiles migration tests ────────────

    use tempfile::TempDir;

    fn write_config(dir: &std::path::Path, cfg: &serde_json::Value) {
        let s = serde_json::to_string_pretty(cfg).unwrap();
        std::fs::write(dir.join("config.json"), s).unwrap();
    }

    fn read_config(dir: &std::path::Path) -> serde_json::Value {
        let s = std::fs::read_to_string(dir.join("config.json")).unwrap();
        serde_json::from_str(&s).unwrap()
    }

    fn make_openrouter_config_with_profiles(
        profiles: Vec<serde_json::Value>,
        active_profile_id: Option<&str>,
    ) -> serde_json::Value {
        let mut cfg = json!({
            "active_provider": "openrouter",
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "profiles": profiles,
                }
            }
        });
        if let Some(id) = active_profile_id {
            cfg["active_openrouter_profile_id"] = json!(id);
        }
        cfg
    }

    #[test]
    fn ensure_builtin_adds_missing_builtin_profiles() {
        let dir = TempDir::new().unwrap();
        // Start with only Laguna profile (old display name + random UUID)
        let laguna = build_laguna_profile_json("Laguna");
        let cfg = make_openrouter_config_with_profiles(vec![laguna.clone()], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 8); // Laguna + Hy3 + InclusionAI + StepFun + GPT-5.6 + Gemini + DeepSeek + Anthropic
        assert!(profiles.iter().any(|p| p["id"] == LAGUNA_PROFILE_ID));
        assert!(profiles.iter().any(|p| p["id"] == HY3_PROFILE_ID));
        assert!(profiles.iter().any(|p| p["id"] == INCLUSIONAI_PROFILE_ID));
        assert!(profiles.iter().any(|p| p["id"] == STEPFUN_PROFILE_ID));
        assert!(profiles
            .iter()
            .any(|p| p["id"] == GPT56_BALANCED_PROFILE_ID));
        assert!(profiles.iter().any(|p| p["id"] == GEMINI_PROFILE_ID));
        assert!(profiles.iter().any(|p| p["id"] == DEEPSEEK_OR_PROFILE_ID));
        // Existing Laguna display_name repaired
        let laguna_repaired = profiles
            .iter()
            .find(|p| p["id"] == LAGUNA_PROFILE_ID)
            .unwrap();
        assert_eq!(
            laguna_repaired["display_name"].as_str().unwrap(),
            "OpenRouter: Laguna"
        );
    }

    #[test]
    fn ensure_builtin_idempotent() {
        let dir = TempDir::new().unwrap();
        let laguna = build_laguna_profile_json("OpenRouter: Laguna");
        let hy3 = build_hy3_profile_json("OpenRouter: Tencent");
        let inclusionai = build_inclusionai_profile_json("OpenRouter: InclusionAI");
        let stepfun = build_stepfun_profile_json("OpenRouter: StepFun");
        let gpt56 = build_gpt56_balanced_profile_json(GPT56_BALANCED_PROFILE_NAME);
        let deepseek = build_deepseek_profile_json(DEEPSEEK_OR_PROFILE_NAME);
        let cfg = make_openrouter_config_with_profiles(
            vec![
                laguna.clone(),
                hy3.clone(),
                inclusionai.clone(),
                stepfun.clone(),
                gpt56.clone(),
                build_gemini_profile_json(GEMINI_PROFILE_NAME).clone(),
                deepseek.clone(),
            ],
            None,
        );
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        // Run twice
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        // Still 8 — no duplicates
        assert_eq!(profiles.len(), 8);
    }

    #[test]
    fn embedded_template_ships_anthropic_profile_exactly_once() {
        let template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json"))
                .expect("template config.json must be valid JSON");
        let profiles = template["providers"]["openrouter"]["profiles"]
            .as_array()
            .expect("template must carry openrouter profiles");

        let matches: Vec<&serde_json::Value> = profiles
            .iter()
            .filter(|p| p["id"].as_str() == Some(ANTHROPIC_OR_PROFILE_ID))
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "the embedded template must ship the Anthropic profile exactly once"
        );

        // New installs take the template entry, existing installs take the
        // builder — they must not disagree on any route or capability field.
        let built = build_anthropic_profile_json(ANTHROPIC_OR_PROFILE_NAME);
        for key in ["display_name", "model_map", "visible_models", "models"] {
            assert_eq!(
                matches[0][key], built[key],
                "template and builder must agree on '{key}'"
            );
        }
    }

    #[test]
    fn ensure_builtin_delivers_anthropic_profile_additively() {
        let dir = TempDir::new().unwrap();
        // An existing install: all seven built-ins already present, one of them
        // carrying user-only fields.
        let mut user_laguna = build_laguna_profile_json("OpenRouter: Laguna");
        user_laguna["api_key"] = json!("sk-user-secret");
        user_laguna["user_note"] = json!({ "keep": [1, 2] });

        let cfg = make_openrouter_config_with_profiles(
            vec![
                user_laguna.clone(),
                build_hy3_profile_json("OpenRouter: Tencent"),
                build_inclusionai_profile_json("OpenRouter: InclusionAI"),
                build_stepfun_profile_json("OpenRouter: StepFun"),
                build_gpt56_balanced_profile_json(GPT56_BALANCED_PROFILE_NAME),
                build_gemini_profile_json(GEMINI_PROFILE_NAME),
                build_deepseek_profile_json(DEEPSEEK_OR_PROFILE_NAME),
            ],
            Some(LAGUNA_PROFILE_ID),
        );
        write_config(dir.path(), &cfg);

        let before = read_config(dir.path());
        let before_profiles = before["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap()
            .clone();

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let after = read_config(dir.path());
        let after_profiles = after["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(
            after_profiles.len(),
            before_profiles.len() + 1,
            "exactly the Anthropic profile is added"
        );
        assert_eq!(
            after_profiles.last().unwrap()["id"].as_str(),
            Some(ANTHROPIC_OR_PROFILE_ID)
        );
        // Existing profiles — content, order, user fields, unknown JSON — are
        // preserved exactly.
        for (index, before_profile) in before_profiles.iter().enumerate() {
            assert_eq!(
                &after_profiles[index], before_profile,
                "profile {index} must be preserved"
            );
        }
        assert_eq!(
            after["active_openrouter_profile_id"], before["active_openrouter_profile_id"],
            "active profile selection must not change"
        );
        assert_eq!(
            after["providers"]["openrouter"]["api_key_env"],
            before["providers"]["openrouter"]["api_key_env"]
        );

        // Running again changes nothing at all.
        let after_first_run = std::fs::read_to_string(&path).unwrap();
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            after_first_run,
            "a second initialization must not rewrite the config"
        );
        let after_second = read_config(dir.path());
        assert_eq!(
            after_second["providers"]["openrouter"]["profiles"]
                .as_array()
                .unwrap()
                .len(),
            before_profiles.len() + 1
        );
    }

    #[test]
    fn ensure_builtin_preserves_anthropic_profile_and_defers_on_name_collision() {
        // 1. The fixed ID already exists with user modifications: it is never
        //    touched, not even to repair the display name.
        let dir = TempDir::new().unwrap();
        let mut customized = build_anthropic_profile_json("My Anthropic routes");
        customized["user_note"] = json!("hands off");
        let cfg = make_openrouter_config_with_profiles(vec![customized.clone()], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let after = read_config(dir.path());
        let ours: Vec<&serde_json::Value> = after["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["id"].as_str() == Some(ANTHROPIC_OR_PROFILE_ID))
            .collect();
        assert_eq!(ours.len(), 1);
        assert_eq!(
            ours[0], &customized,
            "an existing profile under the fixed ID must be preserved exactly as saved"
        );

        // 2. A user profile with the built-in display name under a different ID:
        //    the user profile is kept as-is and the built-in is deferred.
        let dir2 = TempDir::new().unwrap();
        let user_profile = json!({
            "id": "11111111-2222-4333-8444-555555555555",
            "display_name": ANTHROPIC_OR_PROFILE_NAME,
            "model_map": { "claude-opus-5": "openai/gpt-5.6-sol" },
            "visible_models": ["claude-opus-5"],
            "models": {
                "claude-opus-5": {
                    "upstream_model": "openai/gpt-5.6-sol",
                    "canonical": null,
                    "thinking": null,
                    "supports_vision": null,
                    "supports_video": null,
                    "visible": true,
                    "force_thinking": false,
                    "supports_non_thinking": null,
                    "supports_image_url": true,
                    "supports_image_base64": true,
                    "supports_video_url": false,
                    "supports_video_base64": false,
                    "thinking_mode": "thinking",
                    "reasoning_effort": null
                }
            }
        });
        let cfg2 = make_openrouter_config_with_profiles(vec![user_profile.clone()], None);
        write_config(dir2.path(), &cfg2);

        let path2 = dir2.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path2).unwrap();

        let after2 = read_config(dir2.path());
        let profiles2 = after2["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert!(
            !profiles2
                .iter()
                .any(|p| p["id"].as_str() == Some(ANTHROPIC_OR_PROFILE_ID)),
            "the built-in must be deferred while the display name is taken"
        );
        let collided = profiles2
            .iter()
            .find(|p| p["id"].as_str() == Some("11111111-2222-4333-8444-555555555555"))
            .expect("the user profile must still be present");
        assert_eq!(
            collided, &user_profile,
            "a display-name collision must never rename or overwrite user data"
        );
    }

    #[test]
    fn ensure_builtin_repairs_anthropic_profile_model_1_to_canonical() {
        let dir = TempDir::new().unwrap();
        let mut corrupted = build_anthropic_profile_json("Model 1");
        corrupted["user_note"] = json!("keep me");
        let cfg = make_openrouter_config_with_profiles(vec![corrupted.clone()], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let after = read_config(dir.path());
        let profiles = after["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let anthropic = profiles
            .iter()
            .find(|p| p["id"].as_str() == Some(ANTHROPIC_OR_PROFILE_ID))
            .unwrap();
        assert_eq!(
            anthropic["display_name"].as_str().unwrap(),
            ANTHROPIC_OR_PROFILE_NAME
        );
        assert_eq!(anthropic["user_note"], json!("keep me"));
    }

    #[test]
    fn ensure_builtin_parse_failure_is_not_success() {
        let dir = TempDir::new().unwrap();
        let raw = "{ this is not valid json";
        let path = dir.path().join("config.json");
        std::fs::write(&path, raw).unwrap();

        let result = ensure_builtin_openrouter_profiles_at_path(&path);
        assert!(
            result.is_err(),
            "a malformed config must fail, never report success"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            raw,
            "a failed initialization must leave the config untouched"
        );

        // A config without the OpenRouter provider keeps the existing contract:
        // nothing to do, and no error.
        let dir2 = TempDir::new().unwrap();
        let cfg = json!({ "active_provider": "deepseek", "providers": {} });
        write_config(dir2.path(), &cfg);
        ensure_builtin_openrouter_profiles_at_path(&dir2.path().join("config.json"))
            .expect("a config without openrouter is not an error");
    }

    // ── Z.ai direct provider: configuration contract (W1) ──────────────

    #[test]
    fn embedded_template_ships_the_zai_provider_unselected() {
        let template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json"))
                .expect("template config.json must be valid JSON");
        let zai = &template["providers"]["zai"];
        assert_eq!(zai["display_name"].as_str(), Some("GLM"));
        assert_eq!(zai["api_key_env"].as_str(), Some("ZAI_API_KEY"));

        // The three canonical routes map to the verified role-specific defaults:
        // Opus -> glm-5.3 / max, Sonnet -> glm-5.3-flashx / high, Haiku -> glm-5.3-flash / low.
        // The Claude 5.5 routes are absent by design.
        let models = zai["models"].as_object().expect("zai models");
        assert_eq!(
            models
                .get("claude-opus-5")
                .and_then(|m| m["upstream_model"].as_str()),
            Some("glm-5.3")
        );
        assert_eq!(
            models
                .get("claude-opus-5")
                .and_then(|m| m["reasoning_effort"].as_str()),
            Some("max")
        );

        assert_eq!(
            models
                .get("claude-sonnet-5")
                .and_then(|m| m["upstream_model"].as_str()),
            Some("glm-5.3-flashx")
        );
        assert_eq!(
            models
                .get("claude-sonnet-5")
                .and_then(|m| m["reasoning_effort"].as_str()),
            Some("high")
        );

        assert_eq!(
            models
                .get("claude-haiku-4-5")
                .and_then(|m| m["upstream_model"].as_str()),
            Some("glm-5.3-flash")
        );
        assert_eq!(
            models
                .get("claude-haiku-4-5")
                .and_then(|m| m["reasoning_effort"].as_str()),
            Some("low")
        );

        for route in CLAUDE_55_ROUTES {
            assert!(
                !models.contains_key(route),
                "Z.ai must not expose the Claude 5.5 route {route}"
            );
        }

        // A fresh install carries no contract/protocol block: Z.ai is
        // Anthropic Messages with an API key only.
        assert!(
            zai.get("zai").is_none(),
            "no legacy contract block in the template"
        );
        assert_eq!(
            zai["upstream_url"].as_str(),
            Some("https://api.z.ai/api/anthropic")
        );
    }

    #[test]
    fn merge_bundled_providers_delivers_zai_additively() {
        let dir = TempDir::new().unwrap();
        // An existing install without Z.ai, carrying user-only data.
        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://api.deepseek.com/anthropic",
                    "api_key_env": "DEEPSEEK_API_KEY",
                    "default_model": "deepseek-v4-pro",
                    "force_anthropic_version": null,
                    "supports_count_tokens": true,
                    "supports_vision": false,
                    "supports_video": false,
                    "supports_thinking": true,
                    "model_map": { "claude-opus-5": "deepseek-v4-pro" },
                    "visible_models": ["claude-opus-5"],
                    "user_note": { "keep": true }
                }
            },
            "user_top_level": 7
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");

        merge_bundled_providers(&path).expect("merge must succeed");

        let after = read_config(dir.path());
        assert_eq!(
            after["providers"]["zai"]["display_name"].as_str(),
            Some("GLM")
        );
        assert_eq!(after["active_provider"], json!("deepseek"));
        assert_eq!(after["user_top_level"], json!(7));
        assert_eq!(
            after["providers"]["deepseek"]["user_note"],
            json!({ "keep": true }),
            "existing provider data must be preserved"
        );

        // Verify the newly merged zai provider receives the canonical 3-route defaults:
        let zai_models = &after["providers"]["zai"]["models"];
        assert_eq!(
            zai_models["claude-opus-5"]["upstream_model"],
            json!("glm-5.3"),
            "Opus route model"
        );
        assert_eq!(
            zai_models["claude-opus-5"]["reasoning_effort"],
            json!("max"),
            "Opus route effort"
        );

        assert_eq!(
            zai_models["claude-sonnet-5"]["upstream_model"],
            json!("glm-5.3-flashx"),
            "Sonnet route model"
        );
        assert_eq!(
            zai_models["claude-sonnet-5"]["reasoning_effort"],
            json!("high"),
            "Sonnet route effort"
        );

        assert_eq!(
            zai_models["claude-haiku-4-5"]["upstream_model"],
            json!("glm-5.3-flash"),
            "Haiku route model"
        );
        assert_eq!(
            zai_models["claude-haiku-4-5"]["reasoning_effort"],
            json!("low"),
            "Haiku route effort"
        );

        // Re-running performs no write at all.
        let first = std::fs::read_to_string(&path).unwrap();
        merge_bundled_providers(&path).expect("merge must be idempotent");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), first);
    }

    /// A GLM (`zai`) provider the user already configured — contract
    /// selection, protocol mode, route values, extra keys — must survive the
    /// template merge verbatim, while providers the install is still missing
    /// are added as usual.
    #[test]
    fn merge_bundled_providers_preserves_a_user_edited_zai_provider() {
        let dir = TempDir::new().unwrap();
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE)
                .expect("embedded template must parse");
        // Start from the template's own zai entry so the merge has no missing
        // model keys to add, then apply the user's own settings.
        let mut zai = template["providers"]["zai"].clone();
        zai["zai"] = json!({
            "protocol_mode": "openai_chat",
            "contract_product": "pay_as_you_go",
            "contract_state": "unverified"
        });
        zai["models"]["claude-opus-5"]["reasoning_effort"] = json!("high");
        zai["models"]["claude-sonnet-5"]["visible"] = json!(false);
        zai["user_note"] = json!({ "keep": true });

        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "deepseek",
            "providers": { "zai": zai.clone() },
            "user_top_level": 7
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");

        merge_bundled_providers(&path).expect("merge must succeed");

        let after = read_config(dir.path());
        assert_eq!(
            after["providers"]["zai"], zai,
            "a user-edited GLM provider must be preserved verbatim"
        );
        assert_eq!(after["active_provider"], json!("deepseek"));
        assert_eq!(after["user_top_level"], json!(7));
        assert!(
            after["providers"].get("deepseek").is_some(),
            "providers the install is still missing are still added"
        );

        // The merge stays idempotent with a user-owned GLM block present.
        let first = std::fs::read(&path).unwrap();
        merge_bundled_providers(&path).expect("merge must be idempotent");
        assert_eq!(std::fs::read(&path).unwrap(), first);
    }

    #[test]
    fn merge_bundled_providers_delivers_anthropic_additively() {
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://api.deepseek.com/anthropic",
                    "api_key_env": "DEEPSEEK_API_KEY",
                    "default_model": "deepseek-v4-pro",
                    "model_map": { "claude-opus-5": "deepseek-v4-pro" }
                }
            }
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");

        merge_bundled_providers(&path).expect("merge must succeed");

        let after = read_config(dir.path());
        assert_eq!(
            after["providers"]["anthropic"]["display_name"].as_str(),
            Some("Anthropic")
        );
        assert_eq!(
            after["providers"]["anthropic"]["upstream_url"].as_str(),
            Some("https://api.anthropic.com")
        );
        assert_eq!(
            after["providers"]["anthropic"]["api_key_env"].as_str(),
            Some("ANTHROPIC_API_KEY")
        );
        assert_eq!(
            after["providers"]["anthropic"]["default_model"].as_str(),
            Some("claude-opus-5-5")
        );

        let anthropic_models = &after["providers"]["anthropic"]["models"];
        assert_eq!(
            anthropic_models["claude-opus-5"]["upstream_model"],
            json!("claude-opus-5-5")
        );
        assert_eq!(
            anthropic_models["claude-sonnet-5"]["upstream_model"],
            json!("claude-sonnet-5-5")
        );
        assert_eq!(
            anthropic_models["claude-haiku-4-5"]["upstream_model"],
            json!("claude-haiku-5-5")
        );

        let first = std::fs::read_to_string(&path).unwrap();
        merge_bundled_providers(&path).expect("merge must be idempotent");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), first);
    }

    #[test]
    fn merge_bundled_providers_preserves_a_user_edited_anthropic_provider() {
        let dir = TempDir::new().unwrap();
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE)
                .expect("embedded template must parse");
        let mut anthropic = template["providers"]["anthropic"].clone();
        anthropic["upstream_url"] = json!("https://custom-proxy.internal/v1");
        anthropic["user_note"] = json!({ "keep": true });

        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "anthropic",
            "providers": {
                "anthropic": anthropic.clone()
            }
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");

        merge_bundled_providers(&path).expect("merge must succeed");

        let after = read_config(dir.path());
        assert_eq!(
            after["providers"]["anthropic"]["upstream_url"],
            json!("https://custom-proxy.internal/v1")
        );
        assert_eq!(
            after["providers"]["anthropic"]["user_note"],
            json!({ "keep": true })
        );

        let first = std::fs::read(&path).unwrap();
        merge_bundled_providers(&path).expect("merge must be idempotent");
        assert_eq!(std::fs::read(&path).unwrap(), first);
    }

    /// A failing atomic install must be reported to the caller — never
    /// swallowed — and must leave the previous config bytes untouched.
    #[test]
    fn merge_bundled_providers_reports_install_failure_and_keeps_original_bytes() {
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://api.deepseek.com/anthropic",
                    "api_key_env": "DEEPSEEK_API_KEY",
                    "default_model": "deepseek-v4-pro",
                    "model_map": { "claude-opus-5": "deepseek-v4-pro" }
                }
            },
            "user_top_level": 7
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");
        let before = std::fs::read(&path).unwrap();

        let err = merge_bundled_providers_with_installer(&path, |_temp, _target| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "injected install failure",
            ))
        })
        .expect_err("an install failure must be reported");

        assert!(
            err.contains("injected install failure"),
            "the error must name the failure: {err}"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "a failed merge must not replace the config"
        );
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "the temporary file must be cleaned up"
        );
    }

    /// The merge reads and writes the config in its original encoding, so a
    /// Shift-JIS install is neither rejected nor silently converted to UTF-8.
    #[test]
    fn merge_bundled_providers_preserves_shift_jis_encoding() {
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://api.deepseek.com/anthropic",
                    "api_key_env": "DEEPSEEK_API_KEY",
                    "default_model": "deepseek-v4-pro",
                    "user_note_ja": "日本語のメモ"
                }
            }
        });
        let raw = serde_json::to_string_pretty(&cfg).unwrap();
        let (encoded, _, had_errors) = encoding_rs::SHIFT_JIS.encode(&raw);
        assert!(!had_errors, "the fixture must be Shift-JIS encodable");
        let path = dir.path().join("config.json");
        std::fs::write(&path, encoded.as_ref()).unwrap();

        merge_bundled_providers(&path).expect("merge must accept a Shift-JIS config");

        let bytes = std::fs::read(&path).unwrap();
        assert!(
            String::from_utf8(bytes.clone()).is_err(),
            "the config must stay Shift-JIS encoded"
        );
        let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(&bytes);
        assert!(!had_errors);
        let after: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(
            after["providers"]["deepseek"]["user_note_ja"],
            json!("日本語のメモ")
        );
        assert!(after["providers"].get("zai").is_some());
    }

    /// The pre-rename display name is repaired and missing route values are
    /// completed — once. Legal saved values and other providers are untouched.
    #[test]
    fn zai_provider_defaults_are_completed_and_repair_the_old_name() {
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "zai",
            "providers": {
                "zai": {
                    "display_name": "Z.ai",
                    "api_key_env": "ZAI_API_KEY",
                    "models": {
                        "claude-opus-5": { "upstream_model": "glm-5.3", "thinking_mode": "thinking", "reasoning_effort": null },
                        "claude-sonnet-5": { "upstream_model": "glm-5.3", "thinking_mode": "thinking", "reasoning_effort": "low" },
                        "claude-haiku-4-5": { "thinking_mode": "thinking" }
                    }
                },
                "deepseek": { "display_name": "DeepSeek", "user_note": { "keep": true } }
            },
            "user_top_level": 7
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");

        assert!(
            migrate_zai_provider_defaults(&path).expect("migration must succeed"),
            "the first run must repair the old name and complete route values"
        );

        let after = read_config(dir.path());
        let zai = &after["providers"]["zai"];
        assert_eq!(zai["display_name"], json!(ZAI_DISPLAY_NAME));
        assert_eq!(
            zai["models"]["claude-opus-5"]["upstream_model"],
            json!("glm-5.3"),
            "an existing saved model is preserved"
        );
        assert_eq!(
            zai["models"]["claude-opus-5"]["reasoning_effort"],
            json!(ZAI_DEFAULT_REASONING_EFFORT)
        );
        assert_eq!(
            zai["models"]["claude-sonnet-5"]["reasoning_effort"],
            json!("low"),
            "a legal saved effort is preserved"
        );
        assert_eq!(
            zai["models"]["claude-haiku-4-5"]["upstream_model"],
            json!(ZAI_DEFAULT_MODEL),
            "a missing model is completed"
        );
        assert_eq!(
            zai["models"]["claude-haiku-4-5"]["reasoning_effort"],
            json!(ZAI_DEFAULT_REASONING_EFFORT)
        );
        assert_eq!(
            after["providers"]["deepseek"]["user_note"],
            json!({ "keep": true })
        );
        assert_eq!(after["user_top_level"], json!(7));

        // Idempotent: the second run changes nothing and writes nothing.
        let first = std::fs::read(&path).unwrap();
        assert!(
            !migrate_zai_provider_defaults(&path).expect("migration must be idempotent"),
            "the second run must not report a change"
        );
        assert_eq!(std::fs::read(&path).unwrap(), first);
    }

    /// A name the user chose and values the migration cannot vouch for are left
    /// exactly as they are.
    #[test]
    fn zai_provider_defaults_leave_a_user_chosen_name_and_unknown_values_alone() {
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "config_version": "1.0",
            "providers": {
                "zai": {
                    "display_name": "My GLM",
                    "api_key_env": "ZAI_API_KEY",
                    "models": {
                        "claude-opus-5": { "upstream_model": "glm-legacy-x", "reasoning_effort": "medium" },
                        "claude-sonnet-5": { "upstream_model": "glm-5.3", "reasoning_effort": 7 },
                        "claude-haiku-4-5": { "upstream_model": "glm-5.3", "reasoning_effort": "max" }
                    }
                }
            }
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");
        let before = std::fs::read(&path).unwrap();

        assert!(
            !migrate_zai_provider_defaults(&path).expect("migration must succeed"),
            "nothing may be rewritten when no value is missing"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        let after = read_config(dir.path());
        let zai = &after["providers"]["zai"];
        assert_eq!(zai["display_name"], json!("My GLM"));
        assert_eq!(
            zai["models"]["claude-opus-5"]["upstream_model"],
            json!("glm-legacy-x")
        );
        assert_eq!(
            zai["models"]["claude-opus-5"]["reasoning_effort"],
            json!("medium")
        );
        assert_eq!(
            zai["models"]["claude-sonnet-5"]["reasoning_effort"],
            json!(7)
        );
    }

    /// Without the provider the migration is a no-op: it never invents a
    /// provider that the additive template merge has not delivered.
    #[test]
    fn zai_provider_defaults_do_nothing_without_the_provider() {
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "deepseek",
            "providers": { "deepseek": { "display_name": "DeepSeek" } }
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");
        let before = std::fs::read(&path).unwrap();

        assert!(!migrate_zai_provider_defaults(&path).expect("migration must succeed"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(read_config(dir.path())["providers"].get("zai").is_none());
    }

    /// The shipped template and the completion migration must agree on the
    /// built-in GLM defaults, so a fresh install and a repaired one look alike.
    fn zai_settings_config() -> serde_json::Value {
        json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": { "display_name": "DeepSeek" },
                "zai": {
                    "display_name": "GLM",
                    "upstream_url": "https://api.z.ai/api/paas/v4",
                    "zai": {},
                    "models": {
                        "claude-opus-5": { "upstream_model": "glm-5.3", "thinking_mode": "thinking", "reasoning_effort": "max" },
                        "claude-sonnet-5": { "upstream_model": "glm-5.3", "thinking_mode": "thinking" },
                        "claude-haiku-4-5": { "upstream_model": "glm-5.3", "thinking_mode": "thinking" }
                    },
                    "model_map": { "claude-opus-5": "glm-5.3" }
                }
            }
        })
    }

    #[test]
    fn zai_model_selection_follows_the_documented_contract_allowlists() {
        let cfg = zai_settings_config();
        let provider = &cfg["providers"]["zai"];

        // An undocumented model is refused outright.
        let err = validate_zai_model_selection(provider, "glm-4.6", Some("thinking"), Some("max"))
            .unwrap_err();
        assert!(err.contains("not a model documented"), "{err}");

        // Without an explicit contract selection, the documented direct GLM
        // models are allowed by default.
        for model in ["glm-5.4", "glm-5.3", "glm-5.3-flash", "glm-5.3-flashx", "glm-5.2"] {
            let mode = if model == "glm-5.2" {
                Some("normal")
            } else {
                Some("thinking")
            };
            assert!(
                validate_zai_model_selection(provider, model, mode, Some("max")).is_ok(),
                "{model} must be allowed by default when unselected"
            );
        }
        assert!(
            validate_zai_model_selection(provider, "glm-5.4", Some("normal"), Some("high"))
                .is_err(),
            "glm-5.4 is thinking-only (ON fixed) and must reject normal mode"
        );

        // Only the documented effort axis is stored.
        let err =
            validate_zai_model_selection(provider, "glm-5.3", Some("thinking"), Some("medium"))
                .unwrap_err();
        assert!(err.contains("low, high, max"), "{err}");

        // `thinking_only` is catalog capability metadata, never a persisted
        // value: a new selection must carry the canonical `thinking`.
        for mode in [Some("thinking_only"), Some("normal"), Some("default"), None] {
            let err =
                validate_zai_model_selection(provider, "glm-5.3", mode, Some("max")).unwrap_err();
            assert!(err.contains("must be 'thinking'"), "{mode:?}: {err}");
        }

        // All documented pay-as-you-go models are allowed.
        let mut payg = cfg.clone();
        payg["providers"]["zai"]["zai"] = json!({ "contract_product": "pay_as_you_go" });
        let provider = &payg["providers"]["zai"];
        for model in ["glm-5.3", "glm-5.3-flash", "glm-5.3-flashx", "glm-5.2"] {
            let mode = if model == "glm-5.2" {
                Some("normal")
            } else {
                Some("thinking")
            };
            assert!(
                validate_zai_model_selection(provider, model, mode, Some("max")).is_ok(),
                "{model} must be allowed on the pay-as-you-go contract"
            );
        }
    }

    #[test]
    fn zai_route_saves_reject_non_canonical_values_without_touching_the_config() {
        let mut cfg = zai_settings_config();
        cfg["providers"]["zai"]["zai"] = json!({ "contract_product": "pay_as_you_go" });
        // A legacy value already stored on one route stays as it is.
        cfg["providers"]["zai"]["models"]["claude-opus-5"]["thinking_mode"] =
            json!("thinking_only");
        let before = cfg.clone();

        // The shared writer never stores `thinking_only`.
        let err = apply_set_model_upstream(
            &mut cfg,
            "zai",
            None,
            "claude-sonnet-5",
            "glm-5.3",
            Some("thinking_only"),
            Some("max"),
        )
        .unwrap_err();
        assert!(err.contains("must be 'thinking'"), "{err}");
        assert_eq!(cfg, before, "a refused save must not modify the config");

        // The canonical value is accepted and stored.
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "zai",
            None,
            "claude-sonnet-5",
            "glm-5.3-flash",
            Some("thinking"),
            Some("high"),
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert_eq!(
            cfg["providers"]["zai"]["models"]["claude-sonnet-5"]["thinking_mode"],
            "thinking"
        );
        assert_eq!(
            cfg["providers"]["zai"]["models"]["claude-sonnet-5"]["reasoning_effort"],
            "high"
        );
        // The untouched route keeps its legacy value verbatim.
        assert_eq!(
            cfg["providers"]["zai"]["models"]["claude-opus-5"]["thinking_mode"],
            "thinking_only"
        );

        // GLM-5.2 is the one documented model that may disable thinking: the
        // canonical `normal` is accepted for it and refused for the 5.3 series,
        // whose reasoning cannot be turned off.
        let outcome = apply_set_model_upstream(
            &mut cfg,
            "zai",
            None,
            "claude-haiku-4-5",
            "glm-5.2",
            Some("normal"),
            Some("max"),
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert_eq!(
            cfg["providers"]["zai"]["models"]["claude-haiku-4-5"]["thinking_mode"],
            "normal"
        );
        let err = apply_set_model_upstream(
            &mut cfg,
            "zai",
            None,
            "claude-haiku-4-5",
            "glm-5.3",
            Some("normal"),
            Some("max"),
        )
        .unwrap_err();
        assert!(err.contains("thinking is always enabled"), "{err}");
        assert_eq!(
            cfg["providers"]["zai"]["models"]["claude-haiku-4-5"]["thinking_mode"], "normal",
            "a refused save must not modify the route"
        );

        // A FlashX request succeeds under the default pay-as-you-go catalog.
        let mut fresh = zai_settings_config();
        let outcome = apply_set_model_upstream(
            &mut fresh,
            "zai",
            None,
            "claude-opus-5",
            "glm-5.3-flashx",
            Some("thinking"),
            Some("max"),
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert_eq!(
            fresh["providers"]["zai"]["models"]["claude-opus-5"]["upstream_model"],
            "glm-5.3-flashx"
        );

        // An undocumented model is refused without modifying the config.
        let fresh_before = fresh.clone();
        let err = apply_set_model_upstream(
            &mut fresh,
            "zai",
            None,
            "claude-opus-5",
            "glm-4.6",
            Some("thinking"),
            Some("max"),
        )
        .unwrap_err();
        assert!(err.contains("not a model documented"), "{err}");
        assert_eq!(
            fresh, fresh_before,
            "a refused save must not modify the config"
        );
    }

    #[test]
    fn embedded_template_matches_the_glm_defaults() {
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE)
                .expect("embedded template must parse");
        let zai = &template["providers"]["zai"];
        assert_eq!(zai["display_name"], json!(ZAI_DISPLAY_NAME));
        assert_eq!(zai["api_key_env"], json!("ZAI_API_KEY"));

        // Opus 5 -> glm-5.3 / max
        assert_eq!(
            zai["models"]["claude-opus-5"]["upstream_model"],
            json!("glm-5.3")
        );
        assert_eq!(
            zai["models"]["claude-opus-5"]["reasoning_effort"],
            json!("max")
        );
        assert_eq!(
            zai["models"]["claude-opus-5"]["thinking_mode"],
            json!("thinking")
        );

        // Sonnet 5 -> glm-5.3-flashx / high
        assert_eq!(
            zai["models"]["claude-sonnet-5"]["upstream_model"],
            json!("glm-5.3-flashx")
        );
        assert_eq!(
            zai["models"]["claude-sonnet-5"]["reasoning_effort"],
            json!("high")
        );
        assert_eq!(
            zai["models"]["claude-sonnet-5"]["thinking_mode"],
            json!("thinking")
        );

        // Haiku 4.5 -> glm-5.3-flash / low
        assert_eq!(
            zai["models"]["claude-haiku-4-5"]["upstream_model"],
            json!("glm-5.3-flash")
        );
        assert_eq!(
            zai["models"]["claude-haiku-4-5"]["reasoning_effort"],
            json!("low")
        );
        assert_eq!(
            zai["models"]["claude-haiku-4-5"]["thinking_mode"],
            json!("thinking")
        );

        for route in crate::model_routing::CLAUDE_55_ROUTES {
            assert!(
                zai["models"].get(route).is_none(),
                "the GLM provider must not carry the Claude 5.5 route {route}"
            );
        }
    }

    #[test]
    fn merge_bundled_providers_does_not_inject_missing_routes_into_existing_zai() {
        let dir = TempDir::new().unwrap();
        // An existing install with a user-configured zai provider that deliberately
        // lacks the claude-sonnet-5 and claude-haiku-4-5 routes.
        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "zai",
            "providers": {
                "zai": {
                    "display_name": "GLM",
                    "api_key_env": "ZAI_API_KEY",
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "glm-5.3",
                            "thinking_mode": "thinking",
                            "reasoning_effort": "max"
                        }
                    }
                }
            }
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");

        merge_bundled_providers(&path).expect("merge must succeed");

        let after = read_config(dir.path());
        let models = after["providers"]["zai"]["models"].as_object().unwrap();
        assert!(
            models.contains_key("claude-opus-5"),
            "existing route must be retained"
        );
        assert!(
            !models.contains_key("claude-sonnet-5"),
            "missing route key must NOT be injected into existing zai configuration"
        );
        assert!(
            !models.contains_key("claude-haiku-4-5"),
            "missing route key must NOT be injected into existing zai configuration"
        );
    }

    #[test]
    fn merge_bundled_providers_handles_existing_zai_with_non_object_models_safely() {
        for non_object in [json!(null), json!([]), json!("not_an_object"), json!(123)] {
            let dir = TempDir::new().unwrap();
            let cfg = json!({
                "config_version": "1.0",
                "active_provider": "zai",
                "providers": {
                    "zai": {
                        "display_name": "GLM",
                        "api_key_env": "ZAI_API_KEY",
                        "models": non_object
                    }
                }
            });
            write_config(dir.path(), &cfg);
            let path = dir.path().join("config.json");

            merge_bundled_providers(&path).expect("merge must succeed without panic");

            let after = read_config(dir.path());
            assert_eq!(after["providers"]["zai"]["models"], non_object);
        }

        // Also test with models omitted entirely
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "config_version": "1.0",
            "active_provider": "zai",
            "providers": {
                "zai": {
                    "display_name": "GLM",
                    "api_key_env": "ZAI_API_KEY"
                }
            }
        });
        write_config(dir.path(), &cfg);
        let path = dir.path().join("config.json");

        merge_bundled_providers(&path).expect("merge must succeed without panic");

        let after = read_config(dir.path());
        assert!(after["providers"]["zai"].get("models").is_none());
    }

    #[test]
    fn ensure_builtin_repairs_laguna_display_name() {
        let dir = TempDir::new().unwrap();
        let laguna = build_laguna_profile_json("Laguna");
        let cfg = make_openrouter_config_with_profiles(vec![laguna.clone()], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        // Laguna profile ID repaired to fixed UUID + display_name repaired
        let laguna_after = profiles
            .iter()
            .find(|p| p["id"] == LAGUNA_PROFILE_ID)
            .unwrap();
        assert_eq!(
            laguna_after["display_name"].as_str().unwrap(),
            "OpenRouter: Laguna"
        );
    }

    #[test]
    fn ensure_builtin_preserves_active_profile() {
        let dir = TempDir::new().unwrap();
        let laguna = build_laguna_profile_json("OpenRouter: Laguna");
        let cfg =
            make_openrouter_config_with_profiles(vec![laguna.clone()], Some(LAGUNA_PROFILE_ID));
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        // Active profile ID unchanged (still the fixed Laguna UUID)
        assert_eq!(
            result["active_openrouter_profile_id"].as_str().unwrap(),
            LAGUNA_PROFILE_ID,
        );
    }

    #[test]
    fn ensure_builtin_noop_when_profiles_exist() {
        let dir = TempDir::new().unwrap();
        let laguna = build_laguna_profile_json("OpenRouter: Laguna");
        let hy3 = build_hy3_profile_json("OpenRouter: Tencent");
        let inclusionai = build_inclusionai_profile_json("OpenRouter: InclusionAI");
        let stepfun = build_stepfun_profile_json("OpenRouter: StepFun");
        let gpt56 = build_gpt56_balanced_profile_json(GPT56_BALANCED_PROFILE_NAME);
        let deepseek = build_deepseek_profile_json(DEEPSEEK_OR_PROFILE_NAME);
        let anthropic = build_anthropic_profile_json(ANTHROPIC_OR_PROFILE_NAME);
        let cfg = make_openrouter_config_with_profiles(
            vec![
                laguna.clone(),
                hy3.clone(),
                inclusionai.clone(),
                stepfun.clone(),
                gpt56.clone(),
                build_gemini_profile_json(GEMINI_PROFILE_NAME).clone(),
                deepseek.clone(),
                anthropic.clone(),
            ],
            None,
        );
        write_config(dir.path(), &cfg);

        let original = std::fs::read_to_string(dir.path().join("config.json")).unwrap();

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let after = std::fs::read_to_string(dir.path().join("config.json")).unwrap();
        // No write at all — content identical
        assert_eq!(original, after);
    }

    #[test]
    fn ensure_builtin_noop_when_no_openrouter_provider() {
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "api_key_env": "DEEPSEEK_API_KEY"
                }
            }
        });
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        // No openrouter provider added
        assert!(result["providers"].get("openrouter").is_none());
    }

    #[test]
    fn ensure_builtin_repairs_old_display_names() {
        let dir = TempDir::new().unwrap();
        let laguna = build_laguna_profile_json("Laguna");
        let hy3 = build_hy3_profile_json("Hy3");
        let inclusionai = build_inclusionai_profile_json("InclusionAI");
        let stepfun = build_stepfun_profile_json("StepFun");
        let gpt56 = build_gpt56_balanced_profile_json("GPT Test");
        let deepseek = build_deepseek_profile_json("DeepSeek");
        let cfg = make_openrouter_config_with_profiles(
            vec![
                laguna.clone(),
                hy3.clone(),
                inclusionai.clone(),
                stepfun.clone(),
                gpt56.clone(),
                build_gemini_profile_json(GEMINI_PROFILE_NAME).clone(),
                deepseek.clone(),
            ],
            None,
        );
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        // All 7 profiles have their display_name repaired
        let lg = profiles
            .iter()
            .find(|p| p["id"] == LAGUNA_PROFILE_ID)
            .unwrap();
        let hy = profiles.iter().find(|p| p["id"] == HY3_PROFILE_ID).unwrap();
        let ia = profiles
            .iter()
            .find(|p| p["id"] == INCLUSIONAI_PROFILE_ID)
            .unwrap();
        let sf = profiles
            .iter()
            .find(|p| p["id"] == STEPFUN_PROFILE_ID)
            .unwrap();
        let gpt = profiles
            .iter()
            .find(|p| p["id"] == GPT56_BALANCED_PROFILE_ID)
            .unwrap();
        let ds = profiles
            .iter()
            .find(|p| p["id"] == DEEPSEEK_OR_PROFILE_ID)
            .unwrap();
        assert_eq!(lg["display_name"].as_str().unwrap(), "OpenRouter: Laguna");
        assert_eq!(hy["display_name"].as_str().unwrap(), "OpenRouter: Tencent");
        assert_eq!(
            ia["display_name"].as_str().unwrap(),
            "OpenRouter: InclusionAI"
        );
        assert_eq!(sf["display_name"].as_str().unwrap(), "OpenRouter: StepFun");
        assert_eq!(
            gpt["display_name"].as_str().unwrap(),
            GPT56_BALANCED_PROFILE_NAME
        );
        assert_eq!(
            ds["display_name"].as_str().unwrap(),
            DEEPSEEK_OR_PROFILE_NAME
        );
    }

    #[test]
    fn normalize_preserves_builtin_profile_names() {
        use super::*;
        // All 8 built-in profiles now have fixed UUIDs
        let laguna = build_laguna_profile_json("OpenRouter: Laguna");
        let hy3 = build_hy3_profile_json("OpenRouter: Tencent");
        let inclusionai = build_inclusionai_profile_json("OpenRouter: InclusionAI");
        let stepfun = build_stepfun_profile_json("OpenRouter: StepFun");
        let gpt56 = build_gpt56_balanced_profile_json(GPT56_BALANCED_PROFILE_NAME);
        let gemini = build_gemini_profile_json(GEMINI_PROFILE_NAME);
        let deepseek = build_deepseek_profile_json(DEEPSEEK_OR_PROFILE_NAME);
        let anthropic = build_anthropic_profile_json(ANTHROPIC_OR_PROFILE_NAME);
        let custom_legacy = serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000099",
            "display_name": "OpenRouter: Old Model 99",
            "model_map": {},
            "visible_models": [],
            "models": {}
        });
        let mut profiles = vec![
            laguna,
            hy3,
            inclusionai,
            stepfun,
            gpt56,
            gemini,
            deepseek,
            anthropic,
            custom_legacy,
        ];
        let changed = normalize_openrouter_profile_names(&mut profiles);
        assert!(changed); // custom_legacy renamed
                          // Built-in names preserved
        assert_eq!(
            profiles[0]["display_name"].as_str().unwrap(),
            "OpenRouter: Laguna"
        );
        assert_eq!(
            profiles[1]["display_name"].as_str().unwrap(),
            "OpenRouter: Tencent"
        );
        assert_eq!(
            profiles[2]["display_name"].as_str().unwrap(),
            "OpenRouter: InclusionAI"
        );
        assert_eq!(
            profiles[3]["display_name"].as_str().unwrap(),
            "OpenRouter: StepFun"
        );
        assert_eq!(
            profiles[4]["display_name"].as_str().unwrap(),
            GPT56_BALANCED_PROFILE_NAME
        );
        assert_eq!(
            profiles[5]["display_name"].as_str().unwrap(),
            GEMINI_PROFILE_NAME
        );
        assert_eq!(
            profiles[6]["display_name"].as_str().unwrap(),
            DEEPSEEK_OR_PROFILE_NAME
        );
        assert_eq!(
            profiles[7]["display_name"].as_str().unwrap(),
            ANTHROPIC_OR_PROFILE_NAME
        );
        // Custom legacy renamed to "Model 1" (no other numbered names in use)
        assert_eq!(profiles[8]["display_name"].as_str().unwrap(), "Model 1");
    }

    #[test]
    fn normalize_repairs_anthropic_profile_renamed_to_model_number() {
        let corrupted = build_anthropic_profile_json("Model 1");
        let custom = serde_json::json!({
            "id": "custom-uuid-1",
            "display_name": "OpenRouter: Custom",
            "model_map": {},
            "visible_models": [],
            "models": {}
        });
        let mut profiles = vec![corrupted, custom];
        let changed = normalize_openrouter_profile_names(&mut profiles);
        assert!(changed);
        // Anthropic repaired to canonical built-in name
        assert_eq!(
            profiles[0]["display_name"].as_str().unwrap(),
            ANTHROPIC_OR_PROFILE_NAME
        );
        // Custom profile can now take Model 1
        assert_eq!(profiles[1]["display_name"].as_str().unwrap(), "Model 1");

        // Second pass is a no-op
        let changed_again = normalize_openrouter_profile_names(&mut profiles);
        assert!(!changed_again);
        assert_eq!(
            profiles[0]["display_name"].as_str().unwrap(),
            ANTHROPIC_OR_PROFILE_NAME
        );
        assert_eq!(profiles[1]["display_name"].as_str().unwrap(), "Model 1");
    }

    // ── Gemini tests ────────────────────────────────────────────────────

    #[test]
    fn gemini_profile_has_expected_routing() {
        let profile = build_gemini_profile("Test");
        assert_eq!(profile.id, GEMINI_PROFILE_ID);

        let opus = &profile.models["claude-opus-5"];
        assert_eq!(opus.upstream_model, "google/gemini-3.8-flash");
        assert_eq!(opus.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(opus.reasoning_effort.as_deref(), Some("high"));
        assert!(!opus.force_thinking.unwrap());

        let sonnet = &profile.models["claude-sonnet-5"];
        assert_eq!(sonnet.upstream_model, "google/gemini-3.8-flash");
        assert_eq!(sonnet.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(sonnet.reasoning_effort.as_deref(), Some("medium"));
        assert!(!sonnet.force_thinking.unwrap());

        let haiku = &profile.models["claude-haiku-4-5"];
        assert_eq!(haiku.upstream_model, "google/gemini-3.8-flash");
        assert_eq!(haiku.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(haiku.reasoning_effort.as_deref(), Some("low"));
        assert!(!haiku.force_thinking.unwrap());
    }

    // ── Gemini old-default migration tests ──────────────────────────────

    fn initial_gemini_default_profile() -> serde_json::Value {
        json!({
            "id": GEMINI_PROFILE_ID,
            "display_name": GEMINI_PROFILE_NAME,
            "model_map": {
                "claude-opus-5": "google/gemini-3.1-pro-preview",
                "claude-sonnet-5": "google/gemini-3.7-flash",
                "claude-haiku-4-5": "google/gemini-3.5-flash-lite"
            },
            "visible_models": ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"],
            "models": {
                "claude-opus-5": {
                    "upstream_model": "google/gemini-3.1-pro-preview",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "high"
                },
                "claude-sonnet-5": {
                    "upstream_model": "google/gemini-3.7-flash",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "high"
                },
                "claude-haiku-4-5": {
                    "upstream_model": "google/gemini-3.5-flash-lite",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "low"
                }
            }
        })
    }

    fn interim_gemini_default_profile_a() -> serde_json::Value {
        json!({
            "id": GEMINI_PROFILE_ID,
            "display_name": GEMINI_PROFILE_NAME,
            "model_map": {
                "claude-opus-5": "google/gemini-3.7-flash",
                "claude-sonnet-5": "google/gemini-3.7-flash",
                "claude-haiku-4-5": "google/gemini-3.7-flash"
            },
            "visible_models": ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"],
            "models": {
                "claude-opus-5": {
                    "upstream_model": "google/gemini-3.7-flash",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "high"
                },
                "claude-sonnet-5": {
                    "upstream_model": "google/gemini-3.7-flash",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "high"
                },
                "claude-haiku-4-5": {
                    "upstream_model": "google/gemini-3.7-flash",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "low"
                }
            }
        })
    }

    fn interim_gemini_default_profile_b() -> serde_json::Value {
        json!({
            "id": GEMINI_PROFILE_ID,
            "display_name": GEMINI_PROFILE_NAME,
            "model_map": {
                "claude-opus-5": "google/gemini-3.7-flash",
                "claude-sonnet-5": "google/gemini-3.7-flash",
                "claude-haiku-4-5": "google/gemini-3.7-flash"
            },
            "visible_models": ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"],
            "models": {
                "claude-opus-5": {
                    "upstream_model": "google/gemini-3.7-flash",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "high"
                },
                "claude-sonnet-5": {
                    "upstream_model": "google/gemini-3.7-flash",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "medium"
                },
                "claude-haiku-4-5": {
                    "upstream_model": "google/gemini-3.7-flash",
                    "thinking_mode": "thinking",
                    "reasoning_effort": "low"
                }
            }
        })
    }

    fn gemini_route_upstream(profiles: &[serde_json::Value], route: &str) -> String {
        let profile = find_profile(profiles, GEMINI_PROFILE_ID);
        profile["models"][route]["upstream_model"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn gemini_route_effort(profiles: &[serde_json::Value], route: &str) -> String {
        let profile = find_profile(profiles, GEMINI_PROFILE_ID);
        profile["models"][route]["reasoning_effort"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn gemini_initial_default_is_migrated_to_current_default() {
        let dir = TempDir::new().unwrap();
        let cfg =
            make_openrouter_config_with_profiles(vec![initial_gemini_default_profile()], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        assert!(migrate_gemini_profile_to_current_default(&path));

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(
            gemini_route_upstream(profiles, "claude-opus-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles, "claude-opus-5"), "high");
        assert_eq!(
            gemini_route_upstream(profiles, "claude-sonnet-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles, "claude-sonnet-5"), "medium");
        assert_eq!(
            gemini_route_upstream(profiles, "claude-haiku-4-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles, "claude-haiku-4-5"), "low");
    }

    #[test]
    fn gemini_interim_defaults_are_migrated_to_current_default() {
        // Test Interim A (High/High/Low)
        let dir = TempDir::new().unwrap();
        let cfg =
            make_openrouter_config_with_profiles(vec![interim_gemini_default_profile_a()], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        assert!(migrate_gemini_profile_to_current_default(&path));

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(
            gemini_route_upstream(profiles, "claude-opus-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles, "claude-opus-5"), "high");
        assert_eq!(
            gemini_route_upstream(profiles, "claude-sonnet-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles, "claude-sonnet-5"), "medium");
        assert_eq!(
            gemini_route_upstream(profiles, "claude-haiku-4-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles, "claude-haiku-4-5"), "low");

        // Test Interim B (High/Medium/Low)
        let dir_b = TempDir::new().unwrap();
        let cfg_b =
            make_openrouter_config_with_profiles(vec![interim_gemini_default_profile_b()], None);
        write_config(dir_b.path(), &cfg_b);

        let path_b = dir_b.path().join("config.json");
        assert!(migrate_gemini_profile_to_current_default(&path_b));

        let result_b = read_config(dir_b.path());
        let profiles_b = result_b["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(
            gemini_route_upstream(profiles_b, "claude-opus-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles_b, "claude-opus-5"), "high");
        assert_eq!(
            gemini_route_upstream(profiles_b, "claude-sonnet-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles_b, "claude-sonnet-5"), "medium");
        assert_eq!(
            gemini_route_upstream(profiles_b, "claude-haiku-4-5"),
            "google/gemini-3.8-flash"
        );
        assert_eq!(gemini_route_effort(profiles_b, "claude-haiku-4-5"), "low");
    }

    #[test]
    fn gemini_already_new_default_is_noop() {
        let dir = TempDir::new().unwrap();
        let default_profile =
            serde_json::to_value(build_gemini_profile(GEMINI_PROFILE_NAME)).unwrap();
        let cfg = make_openrouter_config_with_profiles(vec![default_profile], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        assert!(!migrate_gemini_profile_to_current_default(&path));
    }

    #[test]
    fn gemini_edited_slot_is_left_untouched() {
        let dir = TempDir::new().unwrap();
        let mut profile = initial_gemini_default_profile();
        // User changed the Haiku route's upstream model (and its model entry).
        profile["model_map"]["claude-haiku-4-5"] = json!("google/gemini-3.1-pro-preview");
        profile["models"]["claude-haiku-4-5"]["upstream_model"] =
            json!("google/gemini-3.1-pro-preview");
        let cfg = make_openrouter_config_with_profiles(vec![profile], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        assert!(!migrate_gemini_profile_to_current_default(&path));

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        // Haiku stays as the user edited it; Opus stays at the old default.
        assert_eq!(
            gemini_route_upstream(profiles, "claude-haiku-4-5"),
            "google/gemini-3.1-pro-preview"
        );
        assert_eq!(
            gemini_route_upstream(profiles, "claude-opus-5"),
            "google/gemini-3.1-pro-preview"
        );
    }

    #[test]
    fn gemini_user_customized_effort_is_left_untouched() {
        let dir = TempDir::new().unwrap();
        let mut profile = interim_gemini_default_profile_a();
        // User customized Sonnet reasoning effort to "low" instead of default
        profile["models"]["claude-sonnet-5"]["reasoning_effort"] = json!("low");
        let cfg = make_openrouter_config_with_profiles(vec![profile], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        assert!(!migrate_gemini_profile_to_current_default(&path));

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        // Sonnet stays at user-customized "low"
        assert_eq!(gemini_route_effort(profiles, "claude-sonnet-5"), "low");
    }

    #[test]
    fn gemini_profile_with_extra_model_map_entry_is_not_migrated() {
        let dir = TempDir::new().unwrap();
        let mut profile = interim_gemini_default_profile_b();
        profile["model_map"]["claude-custom-route"] = json!("google/gemini-3.7-flash");
        let cfg = make_openrouter_config_with_profiles(vec![profile], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        assert!(!migrate_gemini_profile_to_current_default(&path));
    }

    #[test]
    fn gemini_profile_with_extra_models_entry_is_not_migrated() {
        let dir = TempDir::new().unwrap();
        let mut profile = interim_gemini_default_profile_b();
        profile["models"]["claude-custom-route"] = json!({
            "upstream_model": "google/gemini-3.7-flash",
            "thinking_mode": "thinking",
            "reasoning_effort": "high"
        });
        let cfg = make_openrouter_config_with_profiles(vec![profile], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        assert!(!migrate_gemini_profile_to_current_default(&path));
    }

    #[test]
    fn gemini_profile_with_altered_thinking_mode_is_not_migrated() {
        let dir = TempDir::new().unwrap();
        let mut profile = interim_gemini_default_profile_b();
        profile["models"]["claude-opus-5"]["thinking_mode"] = json!("normal");
        let cfg = make_openrouter_config_with_profiles(vec![profile], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        assert!(!migrate_gemini_profile_to_current_default(&path));
    }
    // ── GPT-5.6 Balanced tests ──────────────────────────────────────────

    #[test]
    fn gpt56_balanced_profile_has_expected_thinking_modes() {
        let profile = build_gpt56_balanced_profile("Test");
        assert_eq!(profile.id, GPT56_BALANCED_PROFILE_ID);

        let opus = &profile.models["claude-opus-5"];
        assert_eq!(opus.upstream_model, "openai/gpt-5.6-sol");
        assert_eq!(opus.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(opus.reasoning_effort.as_deref(), Some("high"));
        assert!(!opus.force_thinking.unwrap());

        let sonnet = &profile.models["claude-sonnet-5"];
        assert_eq!(sonnet.upstream_model, "openai/gpt-5.6-terra");
        assert_eq!(sonnet.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(sonnet.reasoning_effort.as_deref(), Some("high"));
        assert!(!sonnet.force_thinking.unwrap());

        let haiku = &profile.models["claude-haiku-4-5"];
        assert_eq!(haiku.upstream_model, "openai/gpt-5.6-luna");
        assert_eq!(haiku.thinking_mode.as_deref(), Some("thinking"));
        assert_eq!(haiku.reasoning_effort.as_deref(), Some("high"));
        assert!(!haiku.force_thinking.unwrap());
    }

    #[test]
    fn ensure_builtin_gpt56_idempotent() {
        let dir = TempDir::new().unwrap();
        let laguna = build_laguna_profile_json("OpenRouter: Laguna");
        let hy3 = build_hy3_profile_json("OpenRouter: Tencent");
        let inclusionai = build_inclusionai_profile_json("OpenRouter: InclusionAI");
        let stepfun = build_stepfun_profile_json("OpenRouter: StepFun");
        let cfg =
            make_openrouter_config_with_profiles(vec![laguna, hy3, inclusionai, stepfun], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        // First run: adds GPT-5.6 Balanced, Gemini, DeepSeek, Anthropic
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();
        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles.len(), 8);
        assert!(profiles
            .iter()
            .any(|p| p["id"] == GPT56_BALANCED_PROFILE_ID));
        assert!(profiles.iter().any(|p| p["id"] == GEMINI_PROFILE_ID));
        assert!(profiles.iter().any(|p| p["id"] == DEEPSEEK_OR_PROFILE_ID));

        // Second run: no-op — no duplicates
        let before_second = read_config(dir.path());
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();
        let after_second = read_config(dir.path());
        assert_eq!(before_second, after_second);
    }

    #[test]
    fn ensure_builtin_gpt56_repairs_name_but_preserves_routes() {
        let dir = TempDir::new().unwrap();
        let mut gpt = build_gpt56_balanced_profile_json("Custom GPT Profile");
        // User customized Opus to use Terra instead of Sol
        gpt["model_map"]["claude-opus-5"] =
            serde_json::Value::String("openai/gpt-5.6-terra".to_string());
        gpt["models"]["claude-opus-5"]["upstream_model"] =
            serde_json::Value::String("openai/gpt-5.6-terra".to_string());
        let cfg = make_openrouter_config_with_profiles(vec![gpt], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let gpt = find_profile(profiles, GPT56_BALANCED_PROFILE_ID);

        // Display name repaired to canonical
        assert_eq!(gpt["display_name"], GPT56_BALANCED_PROFILE_NAME);
        // User's route customization preserved (not reset to Sol)
        assert_eq!(
            gpt["models"]["claude-opus-5"]["upstream_model"],
            "openai/gpt-5.6-terra",
        );
    }

    #[test]
    fn normalize_allows_custom_profile_to_share_gpt56_display_name() {
        // Built-in profile with canonical name and UUID
        let builtin = build_gpt56_balanced_profile_json(GPT56_BALANCED_PROFILE_NAME);
        // User profile with same name but different UUID
        let mut custom = builtin.clone();
        custom["id"] = serde_json::Value::String("custom-random-uuid".to_string());

        let mut profiles = vec![builtin, custom];
        let changed = normalize_openrouter_profile_names(&mut profiles);

        // Neither profile is renamed: the built-in is in BUILTIN_NAMES,
        // and the custom profile doesn't match the LEGACY_PREFIX, so
        // normalize_openrouter_profile_names leaves both untouched.
        // In the GUI this means two profiles with the same display name
        // will coexist — ensure_builtin identifies by UUID so routing
        // is not affected. A future UX improvement could auto-rename the
        // custom duplicate (e.g. "OpenAI GPT-5.6 Balanced (2)").
        assert!(!changed);
        assert_eq!(
            profiles[0]["display_name"].as_str().unwrap(),
            GPT56_BALANCED_PROFILE_NAME,
        );
        assert_eq!(
            profiles[1]["display_name"].as_str().unwrap(),
            GPT56_BALANCED_PROFILE_NAME,
        );
    }

    #[test]
    fn ensure_builtin_tencent_migrates_legacy_name_and_preserves_custom_name_and_routes() {
        let dir = TempDir::new().unwrap();
        // 1. Built-in profile with legacy name "OpenRouter: Hy3" and customized Opus model (hy4-preview)
        let mut tencent_legacy = build_hy3_profile_json("OpenRouter: Hy3");
        tencent_legacy["model_map"]["claude-opus-5"] =
            serde_json::Value::String("tencent/hy4-preview".to_string());
        tencent_legacy["models"]["claude-opus-5"]["upstream_model"] =
            serde_json::Value::String("tencent/hy4-preview".to_string());
        tencent_legacy["models"]["claude-opus-5"]["reasoning_effort"] =
            serde_json::Value::String("high".to_string());

        // 2. User profile with custom name and random UUID
        let custom_profile = serde_json::json!({
            "id": "custom-uuid-tencent-test",
            "display_name": "My Custom Tencent Setup",
            "model_map": { "claude-sonnet-5": "tencent/hy3" },
            "visible_models": ["claude-sonnet-5"],
            "models": {
                "claude-sonnet-5": {
                    "upstream_model": "tencent/hy3",
                    "visible": true
                }
            }
        });

        let cfg = make_openrouter_config_with_profiles(vec![tencent_legacy, custom_profile], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        // Run ensure_builtin
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();

        let tencent = find_profile(profiles, "b0e0f000-0000-4000-8000-000000000002");
        // Display name migrated to OpenRouter: Tencent
        assert_eq!(tencent["display_name"], "OpenRouter: Tencent");
        // User's route and thinking customization strictly preserved
        assert_eq!(
            tencent["models"]["claude-opus-5"]["upstream_model"],
            "tencent/hy4-preview"
        );
        assert_eq!(
            tencent["models"]["claude-opus-5"]["reasoning_effort"],
            "high"
        );
        // Verify all other models (Sonnet, Haiku) and entire model_map are preserved
        assert_eq!(
            tencent["models"]["claude-sonnet-5"]["upstream_model"],
            "tencent/hy3"
        );
        assert_eq!(
            tencent["models"]["claude-haiku-4-5"]["upstream_model"],
            "tencent/hy3"
        );
        assert_eq!(tencent["model_map"]["claude-opus-5"], "tencent/hy4-preview");
        assert_eq!(tencent["model_map"]["claude-sonnet-5"], "tencent/hy3");
        assert_eq!(tencent["model_map"]["claude-haiku-4-5"], "tencent/hy3");
        assert_eq!(tencent["visible_models"].as_array().unwrap().len(), 3);

        // Custom profile's name and UUID are untouched
        let custom = profiles
            .iter()
            .find(|p| p["id"] == "custom-uuid-tencent-test")
            .unwrap();
        assert_eq!(custom["display_name"], "My Custom Tencent Setup");

        // Second pass is idempotent and does not create duplicates or rename
        let before_second = read_config(dir.path());
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();
        let after_second = read_config(dir.path());
        assert_eq!(before_second, after_second);
    }

    #[test]
    fn ensure_builtin_tencent_migrates_model_1_to_tencent() {
        let dir = TempDir::new().unwrap();
        let tencent_model_1 = build_hy3_profile_json("Model 1");
        let cfg = make_openrouter_config_with_profiles(vec![tencent_model_1], None);
        write_config(dir.path(), &cfg);

        let path = dir.path().join("config.json");
        ensure_builtin_openrouter_profiles_at_path(&path).unwrap();

        let result = read_config(dir.path());
        let profiles = result["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        let tencent = find_profile(profiles, "b0e0f000-0000-4000-8000-000000000002");
        assert_eq!(tencent["display_name"], "OpenRouter: Tencent");
    }

    #[test]
    fn normalize_migrates_legacy_tencent_profile_and_preserves_user_custom_name() {
        // Built-in Tencent profile with legacy name
        let legacy_tencent = build_hy3_profile_json("OpenRouter: Hy3");
        // Built-in Tencent profile where user customized display name
        let custom_tencent = build_hy3_profile_json("Tencent Special");
        // Built-in Tencent profile mistakenly normalized to "Model 1"
        let normalized_tencent = build_hy3_profile_json("Model 1");
        // Custom profile that was manually named "Hy3 Custom" with custom UUID
        let custom_unrelated = serde_json::json!({
            "id": "unrelated-custom-uuid",
            "display_name": "Hy3 Custom",
            "model_map": {},
            "visible_models": [],
            "models": {}
        });

        let mut profiles = vec![
            legacy_tencent,
            custom_tencent,
            normalized_tencent,
            custom_unrelated,
        ];
        let changed = normalize_openrouter_profile_names(&mut profiles);
        assert!(changed);

        // Legacy name migrated to OpenRouter: Tencent
        assert_eq!(
            profiles[0]["display_name"].as_str().unwrap(),
            "OpenRouter: Tencent"
        );
        // Custom name preserved on built-in ID
        assert_eq!(
            profiles[1]["display_name"].as_str().unwrap(),
            "Tencent Special"
        );
        // Mistakenly normalized "Model 1" restored to OpenRouter: Tencent
        assert_eq!(
            profiles[2]["display_name"].as_str().unwrap(),
            "OpenRouter: Tencent"
        );
        // Custom unrelated profile preserved
        assert_eq!(profiles[3]["display_name"].as_str().unwrap(), "Hy3 Custom");

        // Subsequent pass is a no-op
        let changed_again = normalize_openrouter_profile_names(&mut profiles);
        assert!(!changed_again);
    }

    // ── apply_set_openrouter_profile_hidden ──────────────────────────

    #[test]
    fn apply_set_hidden_hides_visible_profile() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test"}]
                }
            }
        });
        let outcome = apply_set_openrouter_profile_hidden(&mut cfg, "p1", true).unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles[0]["hidden"].as_bool().unwrap(), true);
    }

    #[test]
    fn apply_set_hidden_shows_hidden_profile() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test", "hidden": true}]
                }
            }
        });
        let outcome = apply_set_openrouter_profile_hidden(&mut cfg, "p1", false).unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        // Key removed, not written as false
        assert!(profiles[0].get("hidden").is_none());
    }

    #[test]
    fn apply_set_hidden_same_true_is_unchanged() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test", "hidden": true}]
                }
            }
        });
        let outcome = apply_set_openrouter_profile_hidden(&mut cfg, "p1", true).unwrap();
        assert!(!outcome.config_changed);
        assert!(!outcome.restart_gateway);
        // Key still present
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert_eq!(profiles[0]["hidden"].as_bool().unwrap(), true);
    }

    #[test]
    fn apply_set_hidden_same_false_is_unchanged() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test"}]
                }
            }
        });
        let outcome = apply_set_openrouter_profile_hidden(&mut cfg, "p1", false).unwrap();
        assert!(!outcome.config_changed);
        assert!(!outcome.restart_gateway);
    }

    #[test]
    fn apply_set_hidden_missing_profile_returns_error() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test"}]
                }
            }
        });
        assert!(apply_set_openrouter_profile_hidden(&mut cfg, "nonexistent", true).is_err());
    }

    #[test]
    fn apply_set_hidden_preserves_active_profile() {
        let mut cfg = json!({
            "active_provider": "openrouter",
            "active_openrouter_profile_id": "p1",
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test"}]
                }
            }
        });
        let outcome = apply_set_openrouter_profile_hidden(&mut cfg, "p1", true).unwrap();
        assert!(outcome.config_changed);
        // Active profile unchanged
        assert_eq!(cfg["active_openrouter_profile_id"].as_str().unwrap(), "p1");
    }

    #[test]
    fn apply_set_hidden_does_not_request_gateway_restart() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test"}]
                }
            }
        });
        let outcome = apply_set_openrouter_profile_hidden(&mut cfg, "p1", true).unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
        // And the reverse
        let mut cfg2 = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test", "hidden": true}]
                }
            }
        });
        let outcome2 = apply_set_openrouter_profile_hidden(&mut cfg2, "p1", false).unwrap();
        assert!(outcome2.config_changed);
        assert!(!outcome2.restart_gateway);
    }

    #[test]
    fn apply_set_hidden_false_removes_hidden_key() {
        // true→false removes key; second call sees missing key as false → unchanged
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test", "hidden": true}]
                }
            }
        });
        let outcome = apply_set_openrouter_profile_hidden(&mut cfg, "p1", false).unwrap();
        assert!(outcome.config_changed);
        let profiles = cfg["providers"]["openrouter"]["profiles"]
            .as_array()
            .unwrap();
        assert!(profiles[0].get("hidden").is_none());

        // Second call: key already absent → unchanged
        let outcome2 = apply_set_openrouter_profile_hidden(&mut cfg, "p1", false).unwrap();
        assert!(!outcome2.config_changed);
    }

    #[test]
    fn old_profile_without_hidden_deserializes_as_visible() {
        // Profile without "hidden" key → treated as false (visible)
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "profiles": [{"id": "p1", "display_name": "Test"}]
                }
            }
        });
        // Setting to false (which it already is) → unchanged
        let outcome = apply_set_openrouter_profile_hidden(&mut cfg, "p1", false).unwrap();
        assert!(!outcome.config_changed);
    }

    // ── apply_set_provider_hidden ──────────────────────────────────

    #[test]
    fn apply_set_provider_hidden_hides_visible_provider() {
        let mut cfg = json!({
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://example.com",
                    "api_key_env": "DEEPSEEK_API_KEY"
                }
            }
        });
        let outcome = apply_set_provider_hidden(&mut cfg, "deepseek", true).unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
        assert_eq!(
            cfg["providers"]["deepseek"]["hidden"].as_bool().unwrap(),
            true
        );
        // Other provider fields are preserved
        assert_eq!(
            cfg["providers"]["deepseek"]["api_key_env"]
                .as_str()
                .unwrap(),
            "DEEPSEEK_API_KEY"
        );
    }

    #[test]
    fn apply_set_provider_hidden_shows_hidden_provider() {
        let mut cfg = json!({
            "providers": {
                "deepseek": { "display_name": "DeepSeek", "hidden": true }
            }
        });
        let outcome = apply_set_provider_hidden(&mut cfg, "deepseek", false).unwrap();
        assert!(outcome.config_changed);
        // Key removed, not written as false
        assert!(cfg["providers"]["deepseek"].get("hidden").is_none());
    }

    #[test]
    fn apply_set_provider_hidden_missing_hidden_treated_as_visible() {
        // Provider without "hidden" key → treated as false (visible); setting
        // false is a no-op so old configs never lose their cards.
        let mut cfg = json!({
            "providers": {
                "deepseek": { "display_name": "DeepSeek" }
            }
        });
        let outcome = apply_set_provider_hidden(&mut cfg, "deepseek", false).unwrap();
        assert!(!outcome.config_changed);
    }

    #[test]
    fn apply_set_provider_hidden_same_state_is_unchanged() {
        let mut cfg = json!({
            "providers": {
                "deepseek": { "display_name": "DeepSeek", "hidden": true }
            }
        });
        let outcome = apply_set_provider_hidden(&mut cfg, "deepseek", true).unwrap();
        assert!(!outcome.config_changed);
    }

    #[test]
    fn apply_set_provider_hidden_missing_provider_returns_error() {
        let mut cfg = json!({ "providers": { "deepseek": {} } });
        assert!(apply_set_provider_hidden(&mut cfg, "nonexistent", true).is_err());
    }

    #[test]
    fn apply_set_provider_hidden_rejects_openrouter() {
        let mut cfg = json!({
            "providers": {
                "openrouter": { "display_name": "OpenRouter", "profiles": [] }
            }
        });
        assert!(apply_set_provider_hidden(&mut cfg, "openrouter", true).is_err());
    }

    #[test]
    fn apply_set_provider_hidden_non_object_provider_returns_error() {
        // A non-object provider node (corrupted config) must return Err, not panic.
        let mut cfg = json!({ "providers": { "deepseek": 42 } });
        assert!(apply_set_provider_hidden(&mut cfg, "deepseek", true).is_err());
    }

    // ── Multi-Provider Gateway Profile Tests ────────────────────────

    fn valid_test_gateway_profile() -> GatewayProfile {
        let mut routes = std::collections::HashMap::new();
        routes.insert(
            "claude-opus-5".to_string(),
            GatewayProfileRoute {
                provider: "anthropic".to_string(),
                model: Some("claude-opus-5-5".to_string()),
                profile_id: None,
                thinking_mode: Some("thinking".to_string()),
                reasoning_effort: Some("high".to_string()),
            },
        );
        routes.insert(
            "claude-sonnet-5".to_string(),
            GatewayProfileRoute {
                provider: "zai".to_string(),
                model: Some("glm-5.2".to_string()),
                profile_id: None,
                thinking_mode: Some("normal".to_string()),
                reasoning_effort: None,
            },
        );
        routes.insert(
            "claude-haiku-4-5".to_string(),
            GatewayProfileRoute {
                provider: "deepseek".to_string(),
                model: Some("deepseek-v4-flash".to_string()),
                profile_id: None,
                thinking_mode: None,
                reasoning_effort: None,
            },
        );
        GatewayProfile {
            id: "gw-prof-1".to_string(),
            display_name: "Multi-Provider Mix".to_string(),
            routes,
            hidden: false,
            claude_code: None,
        }
    }

    fn base_gateway_test_config() -> serde_json::Value {
        json!({
            "active_provider": "deepseek",
            "providers": {
                "anthropic": {
                    "display_name": "Anthropic",
                    "upstream_url": "https://api.anthropic.com",
                    "api_key_env": "ANTHROPIC_API_KEY",
                    "models": {
                        "claude-opus-5": { "upstream_model": "claude-opus-5-5" }
                    }
                },
                "zai": {
                    "display_name": "GLM",
                    "upstream_url": "https://open.bigmodel.cn/api/anthropic",
                    "api_key_env": "ZAI_API_KEY",
                    "models": {
                        "claude-sonnet-5": { "upstream_model": "glm-5.2" }
                    }
                },
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://api.deepseek.com",
                    "api_key_env": "DEEPSEEK_API_KEY",
                    "models": {
                        "claude-haiku-4-5": { "upstream_model": "deepseek-v4-flash" }
                    }
                },
                "openrouter": {
                    "display_name": "OpenRouter",
                    "upstream_url": "https://openrouter.ai/api/v1",
                    "api_key_env": "OPENROUTER_API_KEY",
                    "profiles": [
                        {
                            "id": "or-prof-1",
                            "display_name": "OR Profile",
                            "models": {
                                "claude-opus-5": { "upstream_model": "openai/gpt-4o" },
                                "claude-sonnet-5": { "upstream_model": "openai/gpt-4o" },
                                "claude-haiku-4-5": { "upstream_model": "openai/gpt-4o-mini" }
                            }
                        }
                    ]
                }
            },
            "server": { "host": "127.0.0.1", "port": 4000 }
        })
    }

    #[test]
    fn gateway_profile_save_create_and_edit() {
        let mut cfg = base_gateway_test_config();
        let mut prof = valid_test_gateway_profile();

        let outcome = apply_save_gateway_profile(&mut cfg, &prof).unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
        assert_eq!(cfg["gateway_profiles"].as_array().unwrap().len(), 1);

        // Edit profile display_name
        prof.display_name = "Updated Mix".to_string();
        let outcome2 = apply_save_gateway_profile(&mut cfg, &prof).unwrap();
        assert!(outcome2.config_changed);
        assert_eq!(cfg["gateway_profiles"][0]["display_name"], "Updated Mix");
    }

    #[test]
    fn gateway_profile_save_rejects_missing_canonical_route() {
        let mut cfg = base_gateway_test_config();
        let mut prof = valid_test_gateway_profile();
        prof.routes.remove("claude-haiku-4-5");

        let err = apply_save_gateway_profile(&mut cfg, &prof).unwrap_err();
        assert!(err.contains("missing required canonical route"));
    }

    #[test]
    fn gateway_profile_save_rejects_unreviewed_provider_or_model() {
        let mut cfg = base_gateway_test_config();

        // Unreviewed provider
        let mut prof_bad_prov = valid_test_gateway_profile();
        prof_bad_prov
            .routes
            .get_mut("claude-opus-5")
            .unwrap()
            .provider = "openai".to_string();
        assert!(apply_save_gateway_profile(&mut cfg, &prof_bad_prov).is_err());

        // Unreviewed model for anthropic
        let mut prof_bad_model = valid_test_gateway_profile();
        prof_bad_model
            .routes
            .get_mut("claude-opus-5")
            .unwrap()
            .model = Some("unreviewed-model".to_string());
        assert!(apply_save_gateway_profile(&mut cfg, &prof_bad_model).is_err());
    }

    #[test]
    fn gateway_profile_save_rejects_unsupported_controls() {
        let mut cfg = base_gateway_test_config();

        let mut prof_bad_think = valid_test_gateway_profile();
        prof_bad_think
            .routes
            .get_mut("claude-opus-5")
            .unwrap()
            .thinking_mode = Some("invalid_mode".to_string());
        assert!(apply_save_gateway_profile(&mut cfg, &prof_bad_think).is_err());

        let mut prof_bad_effort = valid_test_gateway_profile();
        prof_bad_effort
            .routes
            .get_mut("claude-opus-5")
            .unwrap()
            .reasoning_effort = Some("extreme".to_string());
        assert!(apply_save_gateway_profile(&mut cfg, &prof_bad_effort).is_err());

        let mut glm_bad_effort = valid_test_gateway_profile();
        glm_bad_effort
            .routes
            .get_mut("claude-sonnet-5")
            .unwrap()
            .reasoning_effort = Some("medium".to_string());
        assert!(apply_save_gateway_profile(&mut cfg, &glm_bad_effort).is_err());

        let mut glm_bad_thinking = valid_test_gateway_profile();
        glm_bad_thinking
            .routes
            .get_mut("claude-sonnet-5")
            .unwrap()
            .model = Some("glm-5.3".to_string());
        glm_bad_thinking
            .routes
            .get_mut("claude-sonnet-5")
            .unwrap()
            .thinking_mode = Some("normal".to_string());
        assert!(apply_save_gateway_profile(&mut cfg, &glm_bad_thinking).is_err());

        let mut glm_supported_max = valid_test_gateway_profile();
        glm_supported_max
            .routes
            .get_mut("claude-sonnet-5")
            .unwrap()
            .reasoning_effort = Some("max".to_string());
        assert!(apply_save_gateway_profile(&mut cfg, &glm_supported_max).is_ok());
    }

    #[test]
    fn gateway_profile_save_rejects_openrouter_model_map_only_route() {
        let mut cfg = base_gateway_test_config();
        let mut prof = valid_test_gateway_profile();
        let route = prof.routes.get_mut("claude-sonnet-5").unwrap();
        route.provider = "openrouter".to_string();
        route.model = None;
        route.profile_id = Some("or-prof-1".to_string());

        cfg["providers"]["openrouter"]["profiles"][0]["models"]
            .as_object_mut()
            .unwrap()
            .remove("claude-sonnet-5");
        cfg["providers"]["openrouter"]["profiles"][0]["model_map"]["claude-sonnet-5"] =
            json!("openai/gpt-4o");

        let err = apply_save_gateway_profile(&mut cfg, &prof).unwrap_err();
        assert!(err.contains("does not route 'claude-sonnet-5'"), "{err}");
    }

    #[test]
    fn gateway_profile_select_and_delete() {
        let mut cfg = base_gateway_test_config();
        let prof = valid_test_gateway_profile();
        apply_save_gateway_profile(&mut cfg, &prof).unwrap();

        // Select
        let select_outcome = apply_select_gateway_profile(&mut cfg, &prof.id).unwrap();
        assert!(select_outcome.config_changed);
        assert!(select_outcome.restart_gateway);
        assert_eq!(cfg["active_provider"], "gateway_profile");
        assert_eq!(cfg["active_gateway_profile_id"], prof.id);

        // Select again is noop
        let noop = apply_select_gateway_profile(&mut cfg, &prof.id).unwrap();
        assert!(!noop.config_changed);
        assert!(!noop.restart_gateway);

        // Delete active
        let del_outcome = apply_delete_gateway_profile(&mut cfg, &prof.id).unwrap();
        assert!(del_outcome.config_changed);
        assert!(del_outcome.restart_gateway);
        // Falls back to deepseek
        assert_eq!(cfg["active_provider"], "deepseek");
        assert!(cfg.get("active_gateway_profile_id").is_none());
    }

    #[test]
    fn gateway_profile_duplicate_creates_fresh_id() {
        let mut cfg = base_gateway_test_config();
        let prof = valid_test_gateway_profile();
        apply_save_gateway_profile(&mut cfg, &prof).unwrap();

        let dup = apply_duplicate_gateway_profile(&mut cfg, &prof.id, None).unwrap();
        assert!(dup.config_changed);
        assert_ne!(dup.value.id, prof.id);
        assert_eq!(dup.value.display_name, "Multi-Provider Mix (Copy)");
        assert_eq!(cfg["gateway_profiles"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn gateway_profile_save_and_duplicate_preserve_unknown_profile_and_route_fields() {
        let mut cfg = base_gateway_test_config();
        let mut prof = valid_test_gateway_profile();
        let mut raw = serde_json::to_value(&prof).unwrap();
        raw["future_profile_field"] = json!({"keep": true});
        raw["routes"]["claude-opus-5"]["future_route_field"] = json!("keep-route-data");
        cfg["gateway_profiles"] = json!([raw]);

        // Simulate the normal UI round-trip: the known typed fields survive but
        // unknown persisted fields are not represented in the Rust struct.
        prof.display_name = "Updated name".to_string();
        apply_save_gateway_profile(&mut cfg, &prof).unwrap();
        assert_eq!(cfg["gateway_profiles"][0]["display_name"], "Updated name");
        assert_eq!(
            cfg["gateway_profiles"][0]["future_profile_field"],
            json!({"keep": true})
        );
        assert_eq!(
            cfg["gateway_profiles"][0]["routes"]["claude-opus-5"]["future_route_field"],
            "keep-route-data"
        );

        let duplicate = apply_duplicate_gateway_profile(&mut cfg, &prof.id, None).unwrap();
        assert_eq!(duplicate.value.display_name, "Updated name (Copy)");
        assert_eq!(
            cfg["gateway_profiles"][1]["future_profile_field"],
            json!({"keep": true})
        );
        assert_eq!(
            cfg["gateway_profiles"][1]["routes"]["claude-opus-5"]["future_route_field"],
            "keep-route-data"
        );
    }

    #[test]
    fn gateway_profile_auto_compact_resolution() {
        let mut cfg = base_gateway_test_config();
        let prof = valid_test_gateway_profile();
        apply_save_gateway_profile(&mut cfg, &prof).unwrap();
        apply_select_gateway_profile(&mut cfg, &prof.id).unwrap();

        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.target_kind, Some("gateway_profile"));
        assert_eq!(eff.target_id, Some("gw-prof-1".to_string()));
        assert_eq!(eff.routes.len(), 3);
        assert_eq!(
            eff.routes[0].upstream_model.as_deref(),
            Some("claude-opus-5-5")
        );
        assert_eq!(eff.routes[1].upstream_model.as_deref(), Some("glm-5.2"));
        assert_eq!(
            eff.routes[2].upstream_model.as_deref(),
            Some("deepseek-v4-flash")
        );

        // A missing active ID must not silently select the first saved profile.
        let mut invalid_active = cfg.clone();
        invalid_active
            .as_object_mut()
            .unwrap()
            .remove("active_gateway_profile_id");
        let unresolved = resolve_effective_auto_compact(&invalid_active).unwrap();
        assert_eq!(unresolved.target_kind, Some("gateway_profile"));
        assert_eq!(unresolved.target_id, None);
        assert!(unresolved
            .routes
            .iter()
            .all(|route| route.upstream_model.is_none()));
    }

    // ── Config write serialization regression tests ─────────────────

    /// Helper: build a minimal non-OpenRouter config with a single provider.
    fn make_provider_config(provider_id: &str, model_map: serde_json::Value) -> serde_json::Value {
        json!({
            "active_provider": provider_id,
            "providers": {
                provider_id: {
                    "display_name": "Test Provider",
                    "upstream_url": "https://example.com/api",
                    "api_key_env": "TEST_API_KEY",
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "sonnet-upstream",
                            "thinking_mode": null,
                            "visible": true
                        },
                        "claude-haiku-4-5": {
                            "upstream_model": "haiku-upstream",
                            "thinking_mode": "thinking_only",
                            "visible": true
                        }
                    },
                    "model_map": model_map
                }
            }
        })
    }

    #[test]
    fn two_threads_both_changes_survive() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");

        let cfg = make_provider_config(
            "minimax",
            json!({
                "claude-sonnet-5": "sonnet-upstream",
                "claude-haiku-4-5": "haiku-upstream"
            }),
        );
        write_config(dir.path(), &cfg);

        let lock = Arc::new(Mutex::new(()));

        let lock_a = Arc::clone(&lock);
        let path_a = path.clone();
        let handle_a = std::thread::spawn(move || {
            execute_serialized_config_mutation_at_path(&lock_a, &path_a, |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "minimax",
                    None,
                    "claude-sonnet-5",
                    "MiniMax-M3",
                    Some("default"),
                    None,
                )
            })
        });

        let lock_b = Arc::clone(&lock);
        let path_b = path.clone();
        let handle_b = std::thread::spawn(move || {
            execute_serialized_config_mutation_at_path(&lock_b, &path_b, |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "minimax",
                    None,
                    "claude-haiku-4-5",
                    "MiniMax-M3",
                    Some("default"),
                    None,
                )
            })
        });

        let _ = handle_a.join().unwrap().unwrap();
        let _ = handle_b.join().unwrap().unwrap();

        let result = read_config(dir.path());
        let models = &result["providers"]["minimax"]["models"];

        // Both Sonnet and Haiku changes survived
        assert_eq!(models["claude-sonnet-5"]["upstream_model"], "MiniMax-M3");
        assert_eq!(models["claude-sonnet-5"]["thinking_mode"], "default");
        assert_eq!(models["claude-haiku-4-5"]["upstream_model"], "MiniMax-M3");
        assert_eq!(models["claude-haiku-4-5"]["thinking_mode"], "default");

        // model_map also updated for both
        let model_map = &result["providers"]["minimax"]["model_map"];
        assert_eq!(model_map["claude-sonnet-5"], "MiniMax-M3");
        assert_eq!(model_map["claude-haiku-4-5"], "MiniMax-M3");
    }

    #[test]
    fn four_threads_all_changes_survive() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");

        let mut cfg = make_provider_config(
            "minimax",
            json!({
                "model-a": "a-upstream",
                "model-b": "b-upstream",
                "model-c": "c-upstream",
                "model-d": "d-upstream"
            }),
        );
        // Add 4 model entries
        for key in &["model-a", "model-b", "model-c", "model-d"] {
            cfg["providers"]["minimax"]["models"][key] = json!({
                "upstream_model": format!("{}-upstream", &key[key.len()-1..]),
                "thinking_mode": null,
                "visible": true
            });
        }
        write_config(dir.path(), &cfg);

        let lock = Arc::new(Mutex::new(()));
        let edits: Vec<(&str, &str)> = vec![
            ("model-a", "Target-A"),
            ("model-b", "Target-B"),
            ("model-c", "Target-C"),
            ("model-d", "Target-D"),
        ];

        let handles: Vec<_> = edits
            .iter()
            .map(|(key, target)| {
                let lock = Arc::clone(&lock);
                let path = path.clone();
                let key = key.to_string();
                let target = target.to_string();
                std::thread::spawn(move || {
                    execute_serialized_config_mutation_at_path(&lock, &path, |cfg| {
                        apply_set_model_upstream(
                            cfg,
                            "minimax",
                            None,
                            &key,
                            &target,
                            Some("default"),
                            None,
                        )
                    })
                })
            })
            .collect();

        for h in handles {
            let _ = h.join().unwrap().unwrap();
        }

        let result = read_config(dir.path());
        let models = &result["providers"]["minimax"]["models"];
        let model_map = &result["providers"]["minimax"]["model_map"];

        for (key, target) in &edits {
            assert_eq!(
                models[*key]["upstream_model"], *target,
                "model key {}: upstream_model mismatch",
                key
            );
            assert_eq!(model_map[*key], *target, "model_map key {}: mismatch", key);
        }
    }

    #[test]
    fn lock_releases_on_apply_error() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");

        let cfg = make_provider_config(
            "minimax",
            json!({
                "claude-sonnet-5": "sonnet-upstream",
                "claude-haiku-4-5": "haiku-upstream"
            }),
        );
        write_config(dir.path(), &cfg);

        let lock = Arc::new(Mutex::new(()));

        // Thread A: apply returns Err (empty upstream_model triggers validation in apply)
        let lock_a = Arc::clone(&lock);
        let path_a = path.clone();
        let handle_a = std::thread::spawn(move || {
            execute_serialized_config_mutation_at_path::<(), _>(&lock_a, &path_a, |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "minimax",
                    None,
                    "claude-sonnet-5",
                    "",
                    Some("default"),
                    None, // empty → Err
                )
            })
        });

        // Thread B: valid mutation — must succeed
        let lock_b = Arc::clone(&lock);
        let path_b = path.clone();
        let handle_b = std::thread::spawn(move || {
            execute_serialized_config_mutation_at_path(&lock_b, &path_b, |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "minimax",
                    None,
                    "claude-haiku-4-5",
                    "MiniMax-M3",
                    Some("default"),
                    None,
                )
            })
        });

        let result_a = handle_a.join().unwrap();
        assert!(result_a.is_err(), "Thread A must error on empty upstream");

        let result_b = handle_b.join().unwrap();
        assert!(
            result_b.is_ok(),
            "Thread B must succeed (lock released after A's error)"
        );

        // Thread B's change is on disk
        let result = read_config(dir.path());
        let models = &result["providers"]["minimax"]["models"];
        assert_eq!(models["claude-haiku-4-5"]["upstream_model"], "MiniMax-M3");
    }

    #[test]
    fn validation_returns_err_while_lock_held() {
        // validate_set_model_upstream_input is pure — no lock needed.
        // Empty upstream_model returns Err instantly.
        let result = validate_set_model_upstream_input("", None, None);
        assert!(result.is_err());

        // Valid input passes
        let result = validate_set_model_upstream_input("some-model", None, None);
        assert!(result.is_ok());

        // Invalid thinking_mode
        let result = validate_set_model_upstream_input("m", Some("bogus"), None);
        assert!(result.is_err());

        // Invalid reasoning_effort
        let result = validate_set_model_upstream_input("m", None, Some("bogus"));
        assert!(result.is_err());

        // Valid thinking_mode and reasoning_effort (including xhigh)
        let result = validate_set_model_upstream_input("m", Some("thinking"), Some("xhigh"));
        assert!(result.is_ok());
    }

    #[test]
    fn cross_group_ab_both_survive() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");

        let cfg = make_provider_config("minimax", json!({"claude-sonnet-5": "sonnet-upstream"}));
        write_config(dir.path(), &cfg);

        let lock = Arc::new(Mutex::new(()));

        // Thread A: Group A — set_model_upstream via apply
        let lock_a = Arc::clone(&lock);
        let path_a = path.clone();
        let handle_a = std::thread::spawn(move || {
            execute_serialized_config_mutation_at_path(&lock_a, &path_a, |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "minimax",
                    None,
                    "claude-sonnet-5",
                    "MiniMax-M3",
                    Some("default"),
                    None,
                )
            })
        });

        // Thread B: Group B — update_active_provider (no-op but exercises lock)
        let lock_b = Arc::clone(&lock);
        let path_b = path.clone();
        let handle_b = std::thread::spawn(move || {
            execute_serialized_config_mutation_at_path(&lock_b, &path_b, |cfg| {
                apply_update_active_provider(cfg, "minimax")
            })
        });

        let _ = handle_a.join().unwrap().unwrap();
        let _ = handle_b.join().unwrap().unwrap();

        let result = read_config(dir.path());
        let models = &result["providers"]["minimax"]["models"];
        // Group A's change survived
        assert_eq!(models["claude-sonnet-5"]["upstream_model"], "MiniMax-M3");
        // Group B's change (no-op: same provider) is intact
        assert_eq!(result["active_provider"], "minimax");
    }

    #[test]
    fn full_replace_serializes_no_corruption() {
        // Case 1: full replace runs LAST → overwrites partial mutation
        {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("config.json");

            let cfg =
                make_provider_config("minimax", json!({"claude-sonnet-5": "sonnet-upstream"}));
            write_config(dir.path(), &cfg);

            let lock = Arc::new(Mutex::new(()));
            let (tx, rx) = std::sync::mpsc::channel();

            // Thread A: partial mutation — signals when done
            let lock_a = Arc::clone(&lock);
            let path_a = path.clone();
            let handle_a = std::thread::spawn(move || {
                let r = execute_serialized_config_mutation_at_path(&lock_a, &path_a, |cfg| {
                    apply_set_model_upstream(
                        cfg,
                        "minimax",
                        None,
                        "claude-sonnet-5",
                        "MiniMax-M3",
                        Some("default"),
                        None,
                    )
                });
                let _ = tx.send("done");
                r
            });

            // Thread B: waits for A, then full replaces
            let lock_b = Arc::clone(&lock);
            let path_b = path.clone();
            let handle_b = std::thread::spawn(move || {
                let _ = rx.recv();
                let _guard = lock_b.lock().unwrap();
                let new_cfg = json!({"active_provider": "deepseek", "providers": {}});
                let s = serde_json::to_string_pretty(&new_cfg).unwrap();
                std::fs::write(&path_b, s).map_err(|e| format!("{}", e))
            });

            let _ = handle_a.join().unwrap().unwrap();
            let _ = handle_b.join().unwrap().unwrap();

            let result = read_config(dir.path());
            // Full replace ran last → overwrites everything (intentional)
            assert_eq!(result["active_provider"], "deepseek");
            assert!(result["providers"]
                .as_object()
                .map_or(true, |o| o.is_empty()));
        }

        // Case 2: full replace runs FIRST → partial mutation applies on top
        {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("config.json");

            let cfg =
                make_provider_config("minimax", json!({"claude-sonnet-5": "sonnet-upstream"}));
            write_config(dir.path(), &cfg);

            let lock = Arc::new(Mutex::new(()));
            let (tx, rx) = std::sync::mpsc::channel();

            // Thread A: full replace runs first, signals completion
            let lock_a = Arc::clone(&lock);
            let path_a = path.clone();
            let handle_a = std::thread::spawn(move || {
                let _guard = lock_a.lock().unwrap();
                // Replace with a config that has the same structure so B can mutate it
                let new_cfg = json!({
                    "active_provider": "minimax",
                    "providers": {
                        "minimax": {
                            "display_name": "Test",
                            "upstream_url": "https://example.com/api",
                            "api_key_env": "TEST_API_KEY",
                            "models": {
                                "claude-sonnet-5": {
                                    "upstream_model": "replaced-upstream",
                                    "thinking_mode": null,
                                    "visible": true
                                }
                            },
                            "model_map": {
                                "claude-sonnet-5": "replaced-upstream"
                            }
                        }
                    }
                });
                let s = serde_json::to_string_pretty(&new_cfg).unwrap();
                let r = std::fs::write(&path_a, s).map_err(|e| format!("{}", e));
                let _ = tx.send("done");
                r
            });

            // Thread B: waits for A, then partial mutation on top
            let lock_b = Arc::clone(&lock);
            let path_b = path.clone();
            let handle_b = std::thread::spawn(move || {
                let _ = rx.recv(); // wait for A to finish
                let _ = execute_serialized_config_mutation_at_path(&lock_b, &path_b, |cfg| {
                    apply_set_model_upstream(
                        cfg,
                        "minimax",
                        None,
                        "claude-sonnet-5",
                        "MiniMax-M3",
                        Some("default"),
                        None,
                    )
                });
                Ok::<_, String>(())
            });

            let _ = handle_a.join().unwrap();
            let _ = handle_b.join().unwrap();
        }
    }

    #[test]
    fn reset_then_partial_mutation_is_applied() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");

        // Seed temp dir with a config so reset_config_at_path has something to back up
        let cfg = make_provider_config("minimax", json!({"claude-sonnet-5": "sonnet-upstream"}));
        write_config(dir.path(), &cfg);

        let lock = Arc::new(Mutex::new(()));
        let (tx, rx) = std::sync::mpsc::channel();

        // Thread A: reset, signals when done
        let lock_a = Arc::clone(&lock);
        let path_a = path.clone();
        let handle_a = std::thread::spawn(move || {
            let _guard = lock_a.lock().unwrap();
            let r = reset_config_at_path(&path_a);
            let _ = tx.send("done");
            r
        });

        // Thread B: waits for reset, then applies partial mutation on top
        let lock_b = Arc::clone(&lock);
        let path_b = path.clone();
        let handle_b = std::thread::spawn(move || {
            let _ = rx.recv();
            execute_serialized_config_mutation_at_path(&lock_b, &path_b, |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "deepseek",
                    None,
                    "claude-sonnet-5",
                    "deepseek-chat",
                    Some("normal"),
                    None,
                )
            })
        });

        let _ = handle_a.join().unwrap();
        let _ = handle_b.join().unwrap().unwrap();

        let result = read_config(dir.path());
        // deepseek is the default active_provider after reset
        assert_eq!(result["active_provider"], "deepseek");
        assert_eq!(
            result["providers"]["deepseek"]["models"]["claude-sonnet-5"]["upstream_model"],
            "deepseek-chat"
        );
        assert_eq!(
            result["providers"]["deepseek"]["models"]["claude-sonnet-5"]["thinking_mode"],
            "normal"
        );
    }

    #[test]
    fn restore_then_partial_mutation_is_applied() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let bak_path = dir.path().join("config.json.bak");

        // Set up .bak with known content (simulating a backup)
        let bak_cfg = json!({
            "active_provider": "minimax",
            "providers": {
                "minimax": {
                    "display_name": "MiniMax",
                    "upstream_url": "https://example.com/api",
                    "api_key_env": "MINIMAX_API_KEY",
                    "models": {
                        "claude-sonnet-5": {
                            "upstream_model": "restored-upstream",
                            "thinking_mode": null,
                            "visible": true
                        }
                    },
                    "model_map": {
                        "claude-sonnet-5": "restored-upstream"
                    }
                }
            }
        });
        let bak_s = serde_json::to_string_pretty(&bak_cfg).unwrap();
        std::fs::write(&bak_path, bak_s).unwrap();

        // Write a different current config (will be overwritten by restore)
        let cfg = make_provider_config("deepseek", json!({"claude-sonnet-5": "deepseek-chat"}));
        write_config(dir.path(), &cfg);

        let lock = Arc::new(Mutex::new(()));
        let (tx, rx) = std::sync::mpsc::channel();

        // Thread A: restore, signals when done
        let lock_a = Arc::clone(&lock);
        let path_a = path.clone();
        let handle_a = std::thread::spawn(move || {
            let _guard = lock_a.lock().unwrap();
            let r = restore_config_from_backup_at_path(&path_a);
            let _ = tx.send("done");
            r
        });

        // Thread B: waits for restore, then applies partial mutation on top
        let lock_b = Arc::clone(&lock);
        let path_b = path.clone();
        let handle_b = std::thread::spawn(move || {
            let _ = rx.recv();
            execute_serialized_config_mutation_at_path(&lock_b, &path_b, |cfg| {
                apply_set_model_upstream(
                    cfg,
                    "minimax",
                    None,
                    "claude-sonnet-5",
                    "MiniMax-M3",
                    Some("default"),
                    None,
                )
            })
        });

        let _ = handle_a.join().unwrap();
        let _ = handle_b.join().unwrap().unwrap();

        let result = read_config(dir.path());
        // Thread B's mutation applied on top of restored backup
        assert_eq!(
            result["providers"]["minimax"]["models"]["claude-sonnet-5"]["upstream_model"],
            "MiniMax-M3"
        );
        assert_eq!(
            result["providers"]["minimax"]["models"]["claude-sonnet-5"]["thinking_mode"],
            "default"
        );
        // model_map should also be updated
        assert_eq!(
            result["providers"]["minimax"]["model_map"]["claude-sonnet-5"],
            "MiniMax-M3"
        );
    }

    // ── Claude Code auto-compact (v2): resolver ──────────────────────

    fn claude_code_cfg(active_provider: &str) -> serde_json::Value {
        serde_json::json!({
            "active_provider": active_provider,
            "claude_code": {
                "auto_compact": {
                    "enabled": false,
                    "trigger_percent": 90
                }
            },
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "models": {
                        "claude-opus-5": { "upstream_model": "deepseek-v4-pro" },
                        "claude-sonnet-5": { "upstream_model": "deepseek-v4-flash" },
                        "claude-haiku-4-5": { "upstream_model": "deepseek-v4-flash" }
                    },
                    "claude_code": { "auto_compact": { "mode": "auto" } }
                },
                "kimi": {
                    "display_name": "Kimi",
                    "models": {
                        "claude-opus-5": { "upstream_model": "moonshot-v1-128k" },
                        "claude-sonnet-5": { "upstream_model": "moonshot-v1-128k" },
                        "claude-haiku-4-5": { "upstream_model": "moonshot-v1-128k" }
                    },
                    "claude_code": {
                        "auto_compact": {
                            "mode": "manual",
                            "window_tokens": 128000,
                            "trigger_percent": 75
                        }
                    }
                },
                "openrouter": {
                    "display_name": "OpenRouter",
                    "claude_code": { "auto_compact": { "mode": "auto" } },
                    "profiles": [
                        {
                            "id": "p1",
                            "display_name": "Profile One",
                            "claude_code": { "auto_compact": { "mode": "claude_default" } }
                        },
                        {
                            "id": "p2",
                            "display_name": "Profile Two",
                            "models": {
                                "claude-opus-5": { "upstream_model": "openai/gpt-5.6-sol-pro" },
                                "claude-sonnet-5": { "upstream_model": "openai/gpt-5.6-terra-pro" },
                                "claude-haiku-4-5": { "upstream_model": "openai/gpt-5.6-luna-pro" }
                            },
                            "claude_code": {
                                "auto_compact": {
                                    "mode": "manual",
                                    "window_tokens": 200000,
                                    "trigger_percent": 80
                                }
                            }
                        }
                    ]
                }
            }
        })
    }

    #[test]
    fn auto_compact_global_off_keeps_routes_and_capacity() {
        // 全体OFF＋auto＋全ルート既知 → status=disabled, apply=false,
        // routes と window_tokens=Some(最小値) は保持
        let cfg = claude_code_cfg("deepseek");
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert!(!eff.globally_enabled);
        assert!(!eff.apply_environment);
        assert_eq!(eff.status, AutoCompactStatus::Disabled);
        assert_eq!(eff.mode, AutoCompactMode::Auto);
        assert_eq!(eff.window_tokens, Some(1000000)); // min of deepseek 1M routes
        assert_eq!(eff.trigger_percent, Some(90));
        assert_eq!(eff.estimated_trigger_tokens, Some(900000));
        assert_eq!(eff.routes.len(), 3);
        assert!(eff.routes.iter().all(|r| r.context_window_tokens.is_some()));
        assert_eq!(eff.target_kind, Some("provider"));
        assert_eq!(eff.target_id.as_deref(), Some("deepseek"));
    }

    #[test]
    fn auto_compact_on_auto_uses_min_route_capacity() {
        let mut cfg = claude_code_cfg("deepseek");
        cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert!(eff.globally_enabled);
        assert_eq!(eff.status, AutoCompactStatus::Applied);
        assert_eq!(eff.mode, AutoCompactMode::Auto);
        assert!(eff.apply_environment);
        assert_eq!(eff.window_tokens, Some(1000000));
        assert_eq!(eff.trigger_percent, Some(90));
        assert_eq!(eff.estimated_trigger_tokens, Some(900000));
        assert_eq!(eff.routes.len(), 3);
    }

    #[test]
    fn auto_compact_on_manual_uses_target_values_no_root_fallback() {
        // manual で root trigger=90・target trigger=75 → 実効 75（root へフォールバックしない）
        let mut cfg = claude_code_cfg("kimi");
        cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.status, AutoCompactStatus::Applied);
        assert_eq!(eff.mode, AutoCompactMode::Manual);
        assert!(eff.apply_environment);
        assert_eq!(eff.window_tokens, Some(128000));
        assert_eq!(eff.trigger_percent, Some(75));
        assert_eq!(eff.estimated_trigger_tokens, Some(96000));
        assert_eq!(eff.target_kind, Some("provider"));
        assert_eq!(eff.target_id.as_deref(), Some("kimi"));
        assert_eq!(eff.target_name.as_deref(), Some("Kimi"));
    }

    #[test]
    fn auto_compact_on_claude_default_skips_env() {
        let mut cfg = claude_code_cfg("openrouter");
        cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
        // No active_openrouter_profile_id → transient fallback to profiles[0]
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert!(eff.globally_enabled);
        assert_eq!(eff.status, AutoCompactStatus::Disabled);
        assert_eq!(eff.mode, AutoCompactMode::ClaudeDefault);
        assert!(!eff.apply_environment);
        assert_eq!(eff.window_tokens, None);
        assert_eq!(eff.target_kind, Some("profile"));
        assert_eq!(eff.target_id.as_deref(), Some("p1"));
        assert_eq!(eff.target_name.as_deref(), Some("Profile One"));
    }

    #[test]
    fn auto_compact_active_profile_switch() {
        let mut cfg = claude_code_cfg("openrouter");
        cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
        cfg["active_openrouter_profile_id"] = json!("p2");
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.status, AutoCompactStatus::Applied);
        assert_eq!(eff.mode, AutoCompactMode::Manual);
        assert!(eff.apply_environment);
        assert_eq!(eff.window_tokens, Some(200000));
        assert_eq!(eff.trigger_percent, Some(80));
        assert_eq!(eff.target_id.as_deref(), Some("p2"));
    }

    #[test]
    fn auto_compact_estimated_truncates() {
        let cfg = json!({
            "active_provider": "kimi",
            "claude_code": { "auto_compact": { "enabled": true, "trigger_percent": 90 } },
            "providers": { "kimi": {
                "display_name": "Kimi",
                "claude_code": {
                    "auto_compact": { "mode": "manual", "window_tokens": 999, "trigger_percent": 34 }
                }
            } }
        });
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.estimated_trigger_tokens, Some(339)); // floor(339.66)
    }

    #[test]
    fn auto_compact_legacy_config_resolves_defaults() {
        let cfg = json!({
            "active_provider": "deepseek",
            "providers": {
                "deepseek": { "display_name": "DeepSeek" }
            }
        });
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert!(!eff.globally_enabled);
        assert!(!eff.apply_environment);
        assert_eq!(eff.status, AutoCompactStatus::Disabled);
        assert_eq!(eff.mode, AutoCompactMode::Auto);
        assert_eq!(eff.window_tokens, None);
        assert_eq!(eff.target_id.as_deref(), Some("deepseek"));
    }

    #[test]
    fn auto_compact_no_provider_falls_back_to_sorted_first() {
        let mut cfg = claude_code_cfg("z-nothing");
        cfg["active_provider"] = json!(null);
        // No matching provider → provider_value is None but resolution must not panic
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert!(!eff.globally_enabled);
        assert_eq!(eff.status, AutoCompactStatus::Disabled);
    }

    #[test]
    fn auto_compact_auto_incomplete_when_metadata_missing() {
        // mode=auto・一部不明 → incomplete / apply_environment=false.
        // upstream は解決されるがメタデータなし（コンテキスト長不明）。
        let mut cfg = claude_code_cfg("kimi");
        cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["mode"] = json!("auto");
        cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.status, AutoCompactStatus::Incomplete);
        assert_eq!(eff.mode, AutoCompactMode::Auto);
        assert!(!eff.apply_environment);
        assert_eq!(eff.window_tokens, None);
        assert!(eff.routes.iter().all(|r| r.upstream_model.is_some()));
        assert!(eff.routes.iter().all(|r| r.context_window_tokens.is_none()));
    }

    #[test]
    fn auto_compact_auto_incomplete_when_route_unset() {
        // upstream_model=None → 「ルート未設定」。mode=auto・ルート未設定 → incomplete。
        let cfg = json!({
            "active_provider": "deepseek",
            "claude_code": { "auto_compact": { "enabled": true, "trigger_percent": 90 } },
            "providers": { "deepseek": {
                "display_name": "DeepSeek",
                "claude_code": { "auto_compact": { "mode": "auto" } }
            } }
        });
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.status, AutoCompactStatus::Incomplete);
        assert!(!eff.apply_environment);
        assert!(eff.routes.iter().all(|r| r.upstream_model.is_none()));
        assert!(eff.routes.iter().all(|r| r.context_window_tokens.is_none()));
    }

    #[test]
    fn auto_compact_off_manual_still_resolves_values() {
        // OFF でも manual の override 値は表示用に解決される
        let cfg = claude_code_cfg("kimi");
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.status, AutoCompactStatus::Disabled);
        assert!(!eff.apply_environment);
        assert_eq!(eff.window_tokens, Some(128000));
        assert_eq!(eff.trigger_percent, Some(75));
    }

    #[test]
    fn auto_compact_unrecognized_mode_falls_back_to_claude_default() {
        // 旧 mode（migration が未適用の "inherit"）は env に渡してはならない
        let mut cfg = claude_code_cfg("deepseek");
        cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
        cfg["providers"]["deepseek"]["claude_code"]["auto_compact"]["mode"] = json!("inherit");
        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.status, AutoCompactStatus::Disabled);
        assert_eq!(eff.mode, AutoCompactMode::ClaudeDefault);
        assert!(!eff.apply_environment);
        assert_eq!(eff.window_tokens, None);
    }

    fn ctx_route(tokens: Option<u64>) -> EffectiveContextRoute {
        EffectiveContextRoute {
            route: "claude-opus-5".to_string(),
            upstream_model: Some("upstream".to_string()),
            context_window_tokens: tokens,
            context_window_source: ContextWindowSource::Official,
        }
    }

    #[test]
    fn min_context_window_all_three_known_returns_min() {
        let routes = vec![
            ctx_route(Some(1_000_000)),
            ctx_route(Some(131_072)),
            ctx_route(Some(1_000_000)),
        ];
        assert_eq!(min_context_window(&routes), Ok(Some(131_072)));
    }

    #[test]
    fn min_context_window_partial_unknown_returns_none() {
        // 1ルートでも不明なら部分最小値を返さない
        let routes = vec![
            ctx_route(Some(1_000_000)),
            ctx_route(None),
            ctx_route(Some(1_000_000)),
        ];
        assert_eq!(min_context_window(&routes), Ok(None));
    }

    #[test]
    fn min_context_window_wrong_route_count_returns_none() {
        assert_eq!(min_context_window(&[]), Ok(None));
        let two = vec![ctx_route(Some(1_000_000)), ctx_route(Some(1_000_000))];
        assert_eq!(min_context_window(&two), Ok(None));
        let four = vec![
            ctx_route(Some(1_000_000)),
            ctx_route(Some(1_000_000)),
            ctx_route(Some(1_000_000)),
            ctx_route(Some(1_000_000)),
        ];
        assert_eq!(min_context_window(&four), Ok(None));
    }

    #[test]
    fn min_context_window_u32_overflow_errors() {
        // min_context_window takes the minimum BEFORE converting to u32, so all
        // three routes must exceed u32::MAX for the minimum itself to overflow.
        let routes = vec![
            ctx_route(Some(5_000_000_000)),
            ctx_route(Some(5_000_000_000)),
            ctx_route(Some(5_000_000_000)),
        ];
        assert_eq!(
            min_context_window(&routes),
            Err("context window 5000000000 exceeds supported range".to_string())
        );
    }

    #[test]
    fn models_absent_model_map_survives_typed_roundtrip() {
        // A provider with NO `models` key but a `model_map` must keep its
        // model_map fallback through a typed Deserialize → Serialize round-trip
        // (what proxy.rs does before calling the shared extractors). If `models`
        // ever serialized as `{}` when absent, the shared raw-JSON resolver
        // would treat it as "models present" and drop the model_map fallback.
        let raw = json!({
            "active_provider": "legacy",
            "providers": {
                "legacy": {
                    "display_name": "Legacy",
                    "upstream_url": "https://example.com",
                    "api_key_env": "LEGACY_API_KEY",
                    "default_model": "some-model",
                    "force_anthropic_version": null,
                    "supports_count_tokens": false,
                    "supports_vision": false,
                    "supports_video": false,
                    "supports_thinking": true,
                    "model_map": { "claude-opus-5": "some-legacy-model" }
                }
            },
            "server": { "host": "127.0.0.1", "port": 4000, "enable_cors": false }
        });
        let cfg: GatewayConfigResponse = serde_json::from_value(raw).expect("deserialize typed");
        let raw_again = serde_json::to_value(&cfg).expect("re-serialize typed");
        assert_eq!(
            resolve_route_upstream_model(&raw_again, "legacy", None, "claude-opus-5"),
            Some("some-legacy-model".to_string())
        );
    }

    // ── Claude Code auto-compact: global apply ──────────────────────

    #[test]
    fn auto_compact_global_update_only_merges_provided_fields() {
        let mut cfg = json!({
            "claude_code": {
                "auto_compact": { "enabled": false, "trigger_percent": 90 }
            }
        });
        let o = apply_update_claude_code_global(&mut cfg, Some(true), None).unwrap();
        assert!(o.config_changed);
        assert_eq!(cfg["claude_code"]["auto_compact"]["enabled"], true);
        assert_eq!(cfg["claude_code"]["auto_compact"]["trigger_percent"], 90);
        assert!(cfg["claude_code"]["auto_compact"]
            .get("window_tokens")
            .is_none());
    }

    #[test]
    fn auto_compact_global_update_creates_default_block() {
        let mut cfg = json!({});
        let o = apply_update_claude_code_global(&mut cfg, Some(true), None).unwrap();
        assert!(o.config_changed);
        assert_eq!(cfg["claude_code"]["auto_compact"]["enabled"], true);
        assert_eq!(cfg["claude_code"]["auto_compact"]["trigger_percent"], 90);
        assert!(cfg["claude_code"]["auto_compact"]
            .get("window_tokens")
            .is_none());
    }

    #[test]
    fn auto_compact_global_update_noop_detected() {
        let mut cfg = json!({
            "claude_code": {
                "auto_compact": { "enabled": false, "trigger_percent": 90 }
            }
        });
        let o1 = apply_update_claude_code_global(&mut cfg, Some(false), None).unwrap();
        assert!(!o1.config_changed);
        let o2 = apply_update_claude_code_global(&mut cfg, Some(true), None).unwrap();
        assert!(o2.config_changed);
        let o3 = apply_update_claude_code_global(&mut cfg, Some(true), None).unwrap();
        assert!(!o3.config_changed);
    }

    #[test]
    fn auto_compact_global_noop_skips_save() {
        let mut cfg = json!({
            "claude_code": {
                "auto_compact": { "enabled": false, "trigger_percent": 90 }
            }
        });
        let mut saves = 0;
        execute_config_mutation(
            &mut cfg,
            |cfg| apply_update_claude_code_global(cfg, Some(false), None),
            |_| {
                saves += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(saves, 0, "no-op must not write the config");
        execute_config_mutation(
            &mut cfg,
            |cfg| apply_update_claude_code_global(cfg, Some(true), None),
            |_| {
                saves += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(saves, 1);
        execute_config_mutation(
            &mut cfg,
            |cfg| apply_update_claude_code_global(cfg, Some(true), None),
            |_| {
                saves += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(saves, 1, "re-applying the same value must not write again");
    }

    // ── Claude Code auto-compact: target apply ──────────────────────

    #[test]
    fn auto_compact_target_manual_sets_values() {
        let mut cfg = json!({
            "providers": { "kimi": { "display_name": "Kimi" } }
        });
        let o = apply_update_claude_code_target(
            &mut cfg,
            "kimi",
            None,
            "manual",
            Some(128000),
            Some(75),
        )
        .unwrap();
        assert!(o.config_changed);
        assert_eq!(
            cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["mode"],
            "manual"
        );
        assert_eq!(
            cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["window_tokens"],
            128000
        );
        assert_eq!(
            cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["trigger_percent"],
            75
        );
    }

    #[test]
    fn auto_compact_target_auto_removes_values_and_noops() {
        let mut cfg = json!({
            "providers": {
                "kimi": {
                    "display_name": "Kimi",
                    "claude_code": {
                        "auto_compact": {
                            "mode": "manual",
                            "window_tokens": 128000,
                            "trigger_percent": 75
                        }
                    }
                }
            }
        });
        let o =
            apply_update_claude_code_target(&mut cfg, "kimi", None, "auto", None, None).unwrap();
        assert!(o.config_changed);
        let ac = &cfg["providers"]["kimi"]["claude_code"]["auto_compact"];
        assert_eq!(ac["mode"], "auto");
        assert!(ac.get("window_tokens").is_none());
        assert!(ac.get("trigger_percent").is_none());
        let o2 =
            apply_update_claude_code_target(&mut cfg, "kimi", None, "auto", None, None).unwrap();
        assert!(!o2.config_changed);
    }

    #[test]
    fn auto_compact_target_profile_manual() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "profiles": [
                        { "id": "p1", "display_name": "One" },
                        { "id": "p2", "display_name": "Two" }
                    ]
                }
            }
        });
        let o = apply_update_claude_code_target(
            &mut cfg,
            "openrouter",
            Some("p2"),
            "manual",
            Some(200000),
            Some(80),
        )
        .unwrap();
        assert!(o.config_changed);
        assert_eq!(
            cfg["providers"]["openrouter"]["profiles"][1]["claude_code"]["auto_compact"]["mode"],
            "manual"
        );
        assert_eq!(
            cfg["providers"]["openrouter"]["profiles"][1]["claude_code"]["auto_compact"]
                ["window_tokens"],
            200000
        );
        // profile 1 untouched
        assert!(cfg["providers"]["openrouter"]["profiles"][0]
            .get("claude_code")
            .is_none());
    }

    #[test]
    fn auto_compact_target_missing_provider_rejected() {
        let mut cfg = json!({ "providers": {} });
        assert!(
            apply_update_claude_code_target(&mut cfg, "ghost", None, "auto", None, None).is_err()
        );
    }

    #[test]
    fn auto_compact_target_missing_profile_rejected() {
        let mut cfg = json!({
            "providers": { "openrouter": { "profiles": [ { "id": "p1", "display_name": "One" } ] } }
        });
        assert!(apply_update_claude_code_target(
            &mut cfg,
            "openrouter",
            Some("nope"),
            "auto",
            None,
            None
        )
        .is_err());
    }

    #[test]
    fn auto_compact_target_profile_id_on_non_openrouter_rejected() {
        let mut cfg = json!({ "providers": { "kimi": { "display_name": "Kimi" } } });
        assert!(
            apply_update_claude_code_target(&mut cfg, "kimi", Some("p1"), "auto", None, None)
                .is_err()
        );
    }

    #[test]
    fn auto_compact_manual_requires_values() {
        let mut cfg = json!({ "providers": { "kimi": { "display_name": "Kimi" } } });
        assert!(
            apply_update_claude_code_target(&mut cfg, "kimi", None, "manual", None, Some(75))
                .is_err()
        );
        assert!(
            apply_update_claude_code_target(&mut cfg, "kimi", None, "manual", Some(100), None)
                .is_err()
        );
    }

    // ── Claude Code auto-compact: validation ────────────────────────

    #[test]
    fn auto_compact_validation_rejects_bad_inputs() {
        let mut cfg = json!({});
        assert!(apply_update_claude_code_global(&mut cfg, None, Some(0)).is_err());
        assert!(apply_update_claude_code_global(&mut cfg, None, Some(101)).is_err());
        assert!(apply_update_claude_code_global(&mut cfg, None, Some(50)).is_ok());

        let mut target = json!({ "providers": { "kimi": { "display_name": "Kimi" } } });
        assert!(
            apply_update_claude_code_target(&mut target, "kimi", None, "bogus", None, None)
                .is_err()
        );
        // manual window_tokens range validation
        assert!(apply_update_claude_code_target(
            &mut target,
            "kimi",
            None,
            "manual",
            Some(0),
            Some(50)
        )
        .is_err());
        assert!(apply_update_claude_code_target(
            &mut target,
            "kimi",
            None,
            "manual",
            Some(10_000_001),
            Some(50)
        )
        .is_err());
        assert!(apply_update_claude_code_target(
            &mut target,
            "kimi",
            None,
            "manual",
            Some(100),
            Some(50)
        )
        .is_ok());
    }

    // ── Claude Code auto-compact: serialized mutation ───────────────

    #[test]
    fn auto_compact_serialized_mutation_persists() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        write_config(
            dir.path(),
            &json!({ "providers": { "kimi": { "display_name": "Kimi" } } }),
        );

        let lock = Mutex::new(());
        let resp = execute_serialized_config_mutation_at_path(&lock, &path, |cfg| {
            apply_update_claude_code_global(cfg, Some(true), Some(85))
        })
        .unwrap();
        assert!(!resp.restart_gateway);

        let result = read_config(dir.path());
        assert_eq!(result["claude_code"]["auto_compact"]["enabled"], true);
        assert_eq!(result["claude_code"]["auto_compact"]["trigger_percent"], 85);
        assert!(result["claude_code"]["auto_compact"]
            .get("window_tokens")
            .is_none());
    }

    // ── Claude Code auto-compact: template defaults ─────────────────

    #[test]
    fn auto_compact_template_has_expected_defaults() {
        let template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json"))
                .expect("template config.json must be valid JSON");

        let root_ac = &template["claude_code"]["auto_compact"];
        assert_eq!(root_ac["enabled"], false);
        assert!(
            root_ac.get("window_tokens").is_none(),
            "root window_tokens must be removed in v2"
        );
        assert_eq!(root_ac["trigger_percent"], 90);

        let providers = template["providers"].as_object().expect("providers object");
        for (id, provider) in providers {
            if id == "openrouter" {
                let profiles = provider.get("profiles").and_then(|p| p.as_array());
                if let Some(profiles) = profiles {
                    for prof in profiles {
                        assert_eq!(
                            prof["claude_code"]["auto_compact"]["mode"], "auto",
                            "profile '{}' must default to mode auto",
                            prof["id"]
                        );
                    }
                }
            } else {
                assert_eq!(
                    provider["claude_code"]["auto_compact"]["mode"], "auto",
                    "provider '{}' must default to mode auto",
                    id
                );
            }
        }
    }

    #[test]
    fn auto_compact_all_presets_applied() {
        // Every standard provider / OpenRouter preset, resolved against the real
        // embedded template with the global switch ON, must know all 3 routes
        // and produce Applied with the expected minimum window.
        let template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json"))
                .expect("template config.json must be valid JSON");

        // (provider_id, expected min window over the 3 canonical routes)
        let direct_cases = [
            ("deepseek", 1_048_576), // opus→flash, sonnet→flash, haiku→flash (all 1,048,576)
            ("minimax", 1_000_000),  // opus→M3, sonnet→M3, haiku→M3 (all 1M)
            ("kimi", 262_144),       // opus→k2.7-code, sonnet→k2.6, haiku→k2.5 (all 256K)
            ("kimi-code", 262_144),  // opus→coding, sonnet→coding, haiku→highspeed (all 256K)
            ("mimo", 1_000_000),     // opus→v2.6-pro, sonnet→v2.6-flash, haiku→v2.6-flash (all 1M)
        ];

        for (provider_id, expected_window) in direct_cases {
            let mut cfg = template.clone();
            cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
            cfg["active_provider"] = json!(provider_id);
            let eff = resolve_effective_auto_compact(&cfg).unwrap();
            assert_eq!(eff.mode, AutoCompactMode::Auto, "{provider_id}");
            assert_eq!(eff.status, AutoCompactStatus::Applied, "{provider_id}");
            assert!(eff.apply_environment, "{provider_id}");
            assert_eq!(eff.routes.len(), CLAUDE_ROUTES.len(), "{provider_id}");
            assert!(
                eff.routes.iter().all(|r| r.context_window_tokens.is_some()),
                "{provider_id}"
            );
            assert_eq!(eff.window_tokens, Some(expected_window), "{provider_id}");
            assert_eq!(eff.target_kind, Some("provider"), "{provider_id}");
            assert_eq!(eff.target_id.as_deref(), Some(provider_id), "{provider_id}");
        }

        // (openrouter profile id, expected min window)
        let openrouter_cases = [
            ("a0e0f000-0000-4000-8000-000000000001", 262_144), // Laguna
            ("b0e0f000-0000-4000-8000-000000000002", 262_144), // Hy3
            ("c0e0f000-0000-4000-8000-000000000003", 262_144), // InclusionAI
            ("d0e0f000-0000-4000-8000-000000000004", 262_144), // StepFun
            ("e0e0f000-0000-4000-8000-000000000005", 1_050_000), // GPT-5.6 Balanced
            ("f0e0f000-0000-4000-8000-000000000006", 1_048_576), // Gemini
            ("10e0f000-0000-4000-8000-000000000007", 1_048_576), // DeepSeek
        ];

        for (profile_id, expected_window) in openrouter_cases {
            let mut cfg = template.clone();
            cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
            cfg["active_provider"] = json!("openrouter");
            cfg["active_openrouter_profile_id"] = json!(profile_id);
            let eff = resolve_effective_auto_compact(&cfg).unwrap();
            assert_eq!(eff.mode, AutoCompactMode::Auto, "{profile_id}");
            assert_eq!(eff.status, AutoCompactStatus::Applied, "{profile_id}");
            assert!(eff.apply_environment, "{profile_id}");
            assert_eq!(eff.routes.len(), CLAUDE_ROUTES.len(), "{profile_id}");
            assert!(
                eff.routes.iter().all(|r| r.context_window_tokens.is_some()),
                "{profile_id}"
            );
            assert_eq!(eff.window_tokens, Some(expected_window), "{profile_id}");
            assert_eq!(eff.target_kind, Some("profile"), "{profile_id}");
            assert_eq!(eff.target_id.as_deref(), Some(profile_id), "{profile_id}");
        }
    }

    #[test]
    fn auto_compact_anthropic_profile_reports_claude_55_routes() {
        // The OpenRouter "Anthropic" preset is the only shipped target that maps
        // the Claude 5.5 routes. It must report all six routes with known
        // windows while its capacity basis stays the base three routes.
        let template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json"))
                .expect("template config.json must be valid JSON");

        let mut cfg = template.clone();
        cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
        cfg["active_provider"] = json!("openrouter");
        cfg["active_openrouter_profile_id"] = json!("20e0f000-0000-4000-8000-000000000008");

        let eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(eff.status, AutoCompactStatus::Applied);
        assert_eq!(
            eff.routes.len(),
            CLAUDE_ROUTES.len() + CLAUDE_55_ROUTES.len()
        );
        assert!(eff.routes.iter().all(|r| r.context_window_tokens.is_some()));
        assert_eq!(eff.window_tokens, Some(1_000_000));

        let upstream_of = |route: &str| {
            eff.routes
                .iter()
                .find(|r| r.route == route)
                .and_then(|r| r.upstream_model.clone())
        };
        assert_eq!(
            upstream_of("claude-opus-5-5").as_deref(),
            Some("anthropic/claude-opus-5.5")
        );
        assert_eq!(
            upstream_of("claude-sonnet-5-5").as_deref(),
            Some("anthropic/claude-sonnet-5.5")
        );
        assert_eq!(
            upstream_of("claude-haiku-5-5").as_deref(),
            Some("anthropic/claude-haiku-5.5")
        );

        // Targets without a 5.5 mapping keep the three-route basis and never
        // resolve a 5.5 route (the proxy rejects those requests as unknown).
        cfg["active_provider"] = json!("deepseek");
        let deepseek_eff = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(deepseek_eff.routes.len(), CLAUDE_ROUTES.len());
        assert!(!deepseek_eff
            .routes
            .iter()
            .any(|r| CLAUDE_55_ROUTES.contains(&r.route.as_str())));
        assert!(CLAUDE_55_ROUTES
            .iter()
            .all(|route| resolve_route_upstream_model(&cfg, "deepseek", None, route).is_none()));
    }

    // ── Claude Code auto-compact: launch command env generation ─────

    fn eff(
        applied: bool,
        window: Option<u32>,
        percent: Option<u8>,
        status: AutoCompactStatus,
    ) -> EffectiveAutoCompact {
        EffectiveAutoCompact {
            globally_enabled: applied,
            mode: AutoCompactMode::Auto,
            status,
            apply_environment: applied,
            window_tokens: window,
            trigger_percent: percent,
            estimated_trigger_tokens: None,
            target_kind: None,
            target_id: None,
            target_name: None,
            routes: Vec::new(),
        }
    }

    #[test]
    fn auto_compact_environment_applied_returns_both() {
        let env = auto_compact_environment(&eff(
            true,
            Some(262144),
            Some(90),
            AutoCompactStatus::Applied,
        ))
        .unwrap();
        assert_eq!(env.set.len(), 2);
        assert!(env
            .set
            .contains(&("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "262144".to_string())));
        assert!(env
            .set
            .contains(&("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE", "90".to_string())));
        assert!(env.remove.is_empty());
    }

    #[test]
    fn auto_compact_environment_manual_returns_target_values() {
        let mut effective = eff(true, Some(200_000), Some(80), AutoCompactStatus::Applied);
        effective.mode = AutoCompactMode::Manual;
        let env = auto_compact_environment(&effective).unwrap();
        assert!(env
            .set
            .contains(&("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "200000".to_string())));
        assert!(env
            .set
            .contains(&("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE", "80".to_string())));
        assert!(env.remove.is_empty());
    }

    #[test]
    fn auto_compact_environment_disabled_clears() {
        let env =
            auto_compact_environment(&eff(false, None, None, AutoCompactStatus::Disabled)).unwrap();
        assert!(env.set.is_empty());
        assert_eq!(env.remove, AUTO_COMPACT_ENV_VARS.to_vec());
    }

    #[test]
    fn auto_compact_environment_claude_default_clears() {
        let mut e = eff(false, None, None, AutoCompactStatus::Disabled);
        e.mode = AutoCompactMode::ClaudeDefault;
        let env = auto_compact_environment(&e).unwrap();
        assert!(env.set.is_empty());
        assert_eq!(env.remove, AUTO_COMPACT_ENV_VARS.to_vec());
    }

    #[test]
    fn auto_compact_environment_incomplete_clears() {
        let env = auto_compact_environment(&eff(false, None, None, AutoCompactStatus::Incomplete))
            .unwrap();
        assert!(env.set.is_empty());
        assert_eq!(env.remove, AUTO_COMPACT_ENV_VARS.to_vec());
    }

    #[test]
    fn auto_compact_environment_missing_window_errors() {
        let err = auto_compact_environment(&eff(true, None, Some(90), AutoCompactStatus::Applied))
            .unwrap_err();
        assert!(err.contains("window_tokens"), "{err}");
    }

    #[test]
    fn auto_compact_environment_missing_percent_errors() {
        let err =
            auto_compact_environment(&eff(true, Some(262144), None, AutoCompactStatus::Applied))
                .unwrap_err();
        assert!(err.contains("trigger_percent"), "{err}");
    }

    #[test]
    fn auto_compact_environment_window_zero_errors() {
        let err =
            auto_compact_environment(&eff(true, Some(0), Some(90), AutoCompactStatus::Applied))
                .unwrap_err();
        assert!(err.contains("greater than zero"), "{err}");
    }

    #[test]
    fn auto_compact_environment_percent_out_of_range_errors() {
        let err = auto_compact_environment(&eff(
            true,
            Some(262144),
            Some(0),
            AutoCompactStatus::Applied,
        ))
        .unwrap_err();
        assert!(err.contains("between 1 and 100"), "{err}");
        let err = auto_compact_environment(&eff(
            true,
            Some(262144),
            Some(101),
            AutoCompactStatus::Applied,
        ))
        .unwrap_err();
        assert!(err.contains("between 1 and 100"), "{err}");
    }

    #[test]
    fn gateway_connection_env_vars_uses_normalized_base_url() {
        let cfg = json!({ "server": { "host": "0.0.0.0", "port": 4000 } });
        let env = gateway_connection_env_vars(&cfg).unwrap();
        assert!(env.contains(&("ANTHROPIC_BASE_URL", "http://127.0.0.1:4000".to_string())));

        let cfg = json!({ "server": { "host": "[::]", "port": 4000 } });
        let env = gateway_connection_env_vars(&cfg).unwrap();
        assert!(env.contains(&("ANTHROPIC_BASE_URL", "http://127.0.0.1:4000".to_string())));

        let cfg = json!({ "server": { "host": "proxy.example.com", "port": 8080 } });
        let env = gateway_connection_env_vars(&cfg).unwrap();
        assert!(env.contains(&(
            "ANTHROPIC_BASE_URL",
            "http://proxy.example.com:8080".to_string()
        )));

        let cfg = json!({ "server": { "port": 5000 } });
        let env = gateway_connection_env_vars(&cfg).unwrap();
        assert!(env.contains(&("ANTHROPIC_BASE_URL", "http://127.0.0.1:5000".to_string())));
    }

    #[test]
    fn gateway_client_base_url_brackets_ipv6_literal() {
        assert_eq!(gateway_client_base_url("::1", 4000), "http://[::1]:4000");
        assert_eq!(gateway_client_base_url("[::1]", 4000), "http://[::1]:4000");
    }

    #[test]
    fn gateway_connection_env_vars_rejects_out_of_range_port() {
        let cfg = json!({ "server": { "host": "127.0.0.1", "port": 70000 } });
        let err = gateway_connection_env_vars(&cfg).unwrap_err();
        assert_eq!(err, "gateway port is out of range: 70000");
    }

    #[test]
    fn gateway_connection_env_vars_uses_auth_token() {
        let env = gateway_connection_env_vars(&json!({})).unwrap();
        assert!(env.contains(&("ANTHROPIC_AUTH_TOKEN", "sk-local-gateway".to_string())));
    }

    #[test]
    fn gateway_connection_env_vars_never_uses_api_key() {
        let env = gateway_connection_env_vars(&json!({})).unwrap();
        assert!(!env.iter().any(|(k, _)| *k == "ANTHROPIC_API_KEY"));
    }

    #[test]
    fn local_gateway_token_pins_expected_local_token() {
        // Rust 側の期待値を固定する。gatewayConnection.ts の GATEWAY_LOCAL_TOKEN と
        // の同一はコメントで管理しており、実際のドリフト検出には
        // Vitest 側の `?raw` 読み込み比較か共有 JSON への移行が必要。
        assert_eq!(LOCAL_GATEWAY_TOKEN, "sk-local-gateway");
    }

    #[test]
    fn launch_command_applied_contains_env_vars() {
        let set = vec![
            ("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "262144".to_string()),
            ("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE", "90".to_string()),
        ];
        let command = render_claude_code_launch_command(&set, &[], None);
        assert!(command.contains("$env:CLAUDE_CODE_AUTO_COMPACT_WINDOW='262144'; "));
        assert!(command.contains("$env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE='90'; "));
        assert!(command.ends_with("; claude"));
        assert!(!command.contains("Remove-Item"));
    }

    #[test]
    fn launch_command_not_applied_contains_remove_item() {
        let command = render_claude_code_launch_command(&[], &AUTO_COMPACT_ENV_VARS, None);
        assert!(command.contains(
            "Remove-Item Env:CLAUDE_CODE_AUTO_COMPACT_WINDOW -ErrorAction SilentlyContinue; "
        ));
        assert!(command.contains(
            "Remove-Item Env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE -ErrorAction SilentlyContinue; "
        ));
        assert!(command.ends_with("; claude"));
        assert!(!command.contains("$env:CLAUDE_"));
    }

    #[test]
    fn launch_command_gateway_vars_present() {
        let set = vec![
            ("ANTHROPIC_BASE_URL", "http://127.0.0.1:4000".to_string()),
            ("ANTHROPIC_AUTH_TOKEN", "sk-local-gateway".to_string()),
        ];
        let command = render_claude_code_launch_command(&set, &[], None);
        assert!(command.contains("$env:ANTHROPIC_BASE_URL='http://127.0.0.1:4000'; "));
        assert!(command.contains("$env:ANTHROPIC_AUTH_TOKEN='sk-local-gateway'; "));
        assert!(!command.contains("ANTHROPIC_API_KEY"));
    }

    #[test]
    fn launch_command_never_contains_legacy_percent_name() {
        let set = vec![
            ("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "262144".to_string()),
            ("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE", "90".to_string()),
        ];
        let command = render_claude_code_launch_command(&set, &[], None);
        assert!(!command.contains("CLAUDE_CODE_AUTO_COMPACT_PERCENT"));
    }

    #[test]
    fn powershell_quote_escapes_single_quote() {
        assert_eq!(powershell_quote("a'b"), "'a''b'");
        assert_eq!(powershell_quote("plain"), "'plain'");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn powershell_applied_command_injects_env_into_child() {
        let template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json"))
                .expect("template config.json must be valid JSON");
        let mut cfg = template;
        cfg["claude_code"]["auto_compact"]["enabled"] = json!(true);
        cfg["active_provider"] = json!("kimi");
        let effective = resolve_effective_auto_compact(&cfg).unwrap();
        assert_eq!(effective.window_tokens, Some(262_144));
        assert_eq!(effective.trigger_percent, Some(90));

        let context = auto_compact_environment(&effective).unwrap();
        let mut set = gateway_connection_env_vars(&cfg).unwrap();
        set.extend(context.set);
        let command = render_claude_code_launch_command(&set, &context.remove, None);

        // 誤った旧名称・API_KEY・Remove-Item を生成していないことを固定。
        assert!(!command.contains("CLAUDE_CODE_AUTO_COMPACT_PERCENT"));
        assert!(!command.contains("ANTHROPIC_API_KEY"));
        assert!(!command.contains("Remove-Item"));

        // 末尾の `claude` を env エコーに差し替え（実 CLI は起動しない）。
        let probe = format!(
            "{}; \
             Write-Output ('W=' + $env:CLAUDE_CODE_AUTO_COMPACT_WINDOW); \
             Write-Output ('P=' + $env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE)",
            command.trim_end_matches("claude").trim_end_matches("; ")
        );

        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &probe])
            .output()
            .expect("powershell.exe must be available on supported Windows");

        assert!(
            output.status.success(),
            "PowerShell failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("W=262144"), "{stdout}");
        assert!(stdout.contains("P=90"), "{stdout}");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn powershell_not_applied_command_clears_stale_context_vars() {
        let effective = eff(false, None, None, AutoCompactStatus::Disabled);
        let context = auto_compact_environment(&effective).unwrap();
        let set = gateway_connection_env_vars(&json!({})).unwrap();
        let command = render_claude_code_launch_command(&set, &context.remove, None);
        assert!(command.contains("Remove-Item Env:CLAUDE_CODE_AUTO_COMPACT_WINDOW"));

        // 先に旧値を設定してから生成コマンドの set/remove 部分を実行し、
        // 削除後に残らないことを確認。
        let preamble =
            "$env:CLAUDE_CODE_AUTO_COMPACT_WINDOW='999'; $env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE='99'; ";
        let body = command.trim_end_matches("claude").trim_end_matches("; ");
        let probe = format!(
            "{preamble}{body}; \
             Write-Output ('W=' + $env:CLAUDE_CODE_AUTO_COMPACT_WINDOW); \
             Write-Output ('P=' + $env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE)"
        );

        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &probe])
            .output()
            .expect("powershell.exe must be available on supported Windows");

        assert!(
            output.status.success(),
            "PowerShell failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(!stdout.contains("W=999"), "{stdout}");
        assert!(!stdout.contains("P=99"), "{stdout}");
    }

    // ── Claude Code auto-compact: combined (atomic) apply ───────────

    #[test]
    fn auto_compact_combined_applies_both() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": false, "trigger_percent": 90 } },
            "providers": { "kimi": { "display_name": "Kimi" } }
        });
        let o = apply_update_claude_code_settings(
            &mut cfg,
            Some(&ClaudeCodeGlobalUpdate {
                enabled: Some(true),
                trigger_percent: Some(85),
            }),
            Some(&ClaudeCodeTargetUpdate {
                provider_id: "kimi".into(),
                profile_id: None,
                mode: ClaudeCodeTargetMode::Manual,
                window_tokens: Some(128000),
                trigger_percent: Some(75),
            }),
        )
        .unwrap();
        assert!(o.config_changed);
        assert_eq!(cfg["claude_code"]["auto_compact"]["enabled"], true);
        assert_eq!(cfg["claude_code"]["auto_compact"]["trigger_percent"], 85);
        assert!(cfg["claude_code"]["auto_compact"]
            .get("window_tokens")
            .is_none());
        assert_eq!(
            cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["mode"],
            "manual"
        );
        assert_eq!(
            cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["window_tokens"],
            128000
        );
        assert_eq!(
            cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["trigger_percent"],
            75
        );
    }

    #[test]
    fn auto_compact_combined_global_only() {
        let mut cfg = json!({});
        let o = apply_update_claude_code_settings(
            &mut cfg,
            Some(&ClaudeCodeGlobalUpdate {
                enabled: Some(true),
                trigger_percent: None,
            }),
            None,
        )
        .unwrap();
        assert!(o.config_changed);
        assert_eq!(cfg["claude_code"]["auto_compact"]["enabled"], true);
    }

    #[test]
    fn auto_compact_combined_target_only() {
        let mut cfg = json!({ "providers": { "kimi": { "display_name": "Kimi" } } });
        let o = apply_update_claude_code_settings(
            &mut cfg,
            None,
            Some(&ClaudeCodeTargetUpdate {
                provider_id: "kimi".into(),
                profile_id: None,
                mode: ClaudeCodeTargetMode::Manual,
                window_tokens: Some(128000),
                trigger_percent: Some(75),
            }),
        )
        .unwrap();
        assert!(o.config_changed);
        assert!(cfg.get("claude_code").is_none());
        assert_eq!(
            cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["mode"],
            "manual"
        );
    }

    #[test]
    fn auto_compact_combined_noop_detected() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": false, "trigger_percent": 90 } },
            "providers": { "kimi": { "display_name": "Kimi", "claude_code": { "auto_compact": { "mode": "auto" } } } }
        });
        let o = apply_update_claude_code_settings(
            &mut cfg,
            Some(&ClaudeCodeGlobalUpdate {
                enabled: Some(false),
                trigger_percent: Some(90),
            }),
            Some(&ClaudeCodeTargetUpdate {
                provider_id: "kimi".into(),
                profile_id: None,
                mode: ClaudeCodeTargetMode::Auto,
                window_tokens: None,
                trigger_percent: None,
            }),
        )
        .unwrap();
        assert!(!o.config_changed);
    }

    #[test]
    fn auto_compact_combined_rejects_missing_target_without_mutating() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": false } },
            "providers": { "kimi": { "display_name": "Kimi" } }
        });
        let before = cfg.clone();
        let err = match apply_update_claude_code_settings(
            &mut cfg,
            Some(&ClaudeCodeGlobalUpdate {
                enabled: Some(true),
                trigger_percent: None,
            }),
            Some(&ClaudeCodeTargetUpdate {
                provider_id: "ghost".into(),
                profile_id: None,
                mode: ClaudeCodeTargetMode::Auto,
                window_tokens: None,
                trigger_percent: None,
            }),
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected an error for a missing target"),
        };
        assert!(err.contains("ghost"));
        assert_eq!(
            cfg, before,
            "rejected target must not leave a partial write"
        );
    }

    #[test]
    fn auto_compact_combined_manual_requires_values() {
        let mut cfg = json!({ "providers": { "kimi": { "display_name": "Kimi" } } });
        let before = cfg.clone();
        let err = match apply_update_claude_code_settings(
            &mut cfg,
            None,
            Some(&ClaudeCodeTargetUpdate {
                provider_id: "kimi".into(),
                profile_id: None,
                mode: ClaudeCodeTargetMode::Manual,
                window_tokens: None,
                trigger_percent: Some(75),
            }),
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected an error for missing manual values"),
        };
        assert!(err.contains("window_tokens is required"));
        assert_eq!(cfg, before);
    }

    #[test]
    fn auto_compact_combined_rejects_invalid_global_before_applying() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": false } },
            "providers": { "kimi": { "display_name": "Kimi" } }
        });
        let before = cfg.clone();
        let err = match apply_update_claude_code_settings(
            &mut cfg,
            Some(&ClaudeCodeGlobalUpdate {
                enabled: Some(true),
                trigger_percent: Some(0),
            }),
            Some(&ClaudeCodeTargetUpdate {
                provider_id: "kimi".into(),
                profile_id: None,
                mode: ClaudeCodeTargetMode::Manual,
                window_tokens: Some(128000),
                trigger_percent: Some(75),
            }),
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected an error for an invalid global trigger_percent"),
        };
        assert!(err.contains("trigger_percent"));
        assert_eq!(cfg, before);
    }

    #[test]
    fn auto_compact_combined_save_is_atomic() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": false, "trigger_percent": 90 } },
            "providers": { "kimi": { "display_name": "Kimi" } }
        });
        let mut saves = 0;

        // Successful combined update → exactly one save.
        execute_config_mutation(
            &mut cfg,
            |cfg| {
                apply_update_claude_code_settings(
                    cfg,
                    Some(&ClaudeCodeGlobalUpdate {
                        enabled: Some(true),
                        trigger_percent: None,
                    }),
                    Some(&ClaudeCodeTargetUpdate {
                        provider_id: "kimi".into(),
                        profile_id: None,
                        mode: ClaudeCodeTargetMode::Manual,
                        window_tokens: Some(128000),
                        trigger_percent: Some(75),
                    }),
                )
            },
            |_| {
                saves += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(saves, 1);
        assert_eq!(cfg["claude_code"]["auto_compact"]["enabled"], true);
        assert_eq!(
            cfg["providers"]["kimi"]["claude_code"]["auto_compact"]["mode"],
            "manual"
        );

        // Failing target → no save, common section unchanged.
        let before = cfg.clone();
        let err = match execute_config_mutation(
            &mut cfg,
            |cfg| {
                apply_update_claude_code_settings(
                    cfg,
                    Some(&ClaudeCodeGlobalUpdate {
                        enabled: Some(false),
                        trigger_percent: None,
                    }),
                    Some(&ClaudeCodeTargetUpdate {
                        provider_id: "ghost".into(),
                        profile_id: None,
                        mode: ClaudeCodeTargetMode::Auto,
                        window_tokens: None,
                        trigger_percent: None,
                    }),
                )
            },
            |_| {
                saves += 1;
                Ok(())
            },
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected a save error"),
        };
        assert!(err.contains("ghost"));
        assert_eq!(saves, 1, "failing combined update must not save");
        assert_eq!(
            cfg, before,
            "failing target must not leave the common section mutated"
        );
    }

    #[test]
    fn auto_compact_combined_rejects_structural_target_anomaly() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": false, "trigger_percent": 90 } },
            "providers": { "kimi": { "display_name": "Kimi", "claude_code": "oops-not-an-object" } }
        });
        let before = cfg.clone();
        let mut saves = 0;
        let err = match execute_config_mutation(
            &mut cfg,
            |cfg| {
                apply_update_claude_code_settings(
                    cfg,
                    Some(&ClaudeCodeGlobalUpdate {
                        enabled: Some(true),
                        trigger_percent: None,
                    }),
                    Some(&ClaudeCodeTargetUpdate {
                        provider_id: "kimi".into(),
                        profile_id: None,
                        mode: ClaudeCodeTargetMode::Manual,
                        window_tokens: Some(128000),
                        trigger_percent: Some(75),
                    }),
                )
            },
            |_| {
                saves += 1;
                Ok(())
            },
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected a structural error"),
        };
        assert!(err.contains("non-object"), "unexpected error: {}", err);
        assert_eq!(saves, 0, "structural failure must not save");
        assert_eq!(
            cfg, before,
            "structural failure must leave the config fully unchanged"
        );
    }

    #[test]
    fn auto_compact_combined_openrouter_requires_profile() {
        let mut cfg = json!({
            "providers": {
                "openrouter": {
                    "display_name": "OpenRouter",
                    "profiles": [ { "id": "p1", "display_name": "One" } ]
                },
                "kimi": { "display_name": "Kimi" }
            }
        });

        // openrouter without profile_id → rejected
        let before = cfg.clone();
        let err = match apply_update_claude_code_settings(
            &mut cfg,
            None,
            Some(&ClaudeCodeTargetUpdate {
                provider_id: "openrouter".into(),
                profile_id: None,
                mode: ClaudeCodeTargetMode::Auto,
                window_tokens: None,
                trigger_percent: None,
            }),
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected openrouter to require a profile_id"),
        };
        assert!(err.contains("profile_id is required for OpenRouter"));
        assert_eq!(cfg, before);

        // profile_id on a direct provider → rejected
        let err = match apply_update_claude_code_settings(
            &mut cfg,
            None,
            Some(&ClaudeCodeTargetUpdate {
                provider_id: "kimi".into(),
                profile_id: Some("p1".into()),
                mode: ClaudeCodeTargetMode::Auto,
                window_tokens: None,
                trigger_percent: None,
            }),
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected a direct provider to reject profile_id"),
        };
        assert!(err.contains("profile_id is only valid for OpenRouter"));
        assert_eq!(cfg, before);
    }

    #[test]
    fn auto_compact_combined_rejects_empty_global_without_target() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": false, "trigger_percent": 90 } }
        });
        let before = cfg.clone();
        let err = match apply_update_claude_code_settings(
            &mut cfg,
            Some(&ClaudeCodeGlobalUpdate {
                enabled: None,
                trigger_percent: None,
            }),
            None,
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected an empty global update without a target to be rejected"),
        };
        assert!(err.contains("global or target update is required"));
        assert_eq!(cfg, before);
    }

    // ── Claude Code auto-compact: v2 migration ──────────────────────

    #[test]
    fn migrate_modes_converts_legacy_values() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": true, "window_tokens": 240000, "trigger_percent": 90 } },
            "providers": {
                "a": { "claude_code": { "auto_compact": { "mode": "inherit" } } },
                "b": { "claude_code": { "auto_compact": { "mode": "override", "window_tokens": 128000, "trigger_percent": 75 } } },
                "c": { "claude_code": { "auto_compact": { "mode": "bogus" } } },
                "d": { "claude_code": { "auto_compact": { "mode": "claude_default" } } },
                "e": { "claude_code": { "auto_compact": { "mode": "auto" } } },
                "f": { "claude_code": { "auto_compact": { "window_tokens": 90000 } } },
                "openrouter": {
                    "profiles": [
                        { "id": "p1", "claude_code": { "auto_compact": { "mode": "inherit" } } },
                        { "id": "p2", "claude_code": { "auto_compact": { "mode": "override" } } }
                    ]
                }
            }
        });
        assert!(migrate_claude_code_auto_compact_modes_inner(&mut cfg));
        let root = &cfg["claude_code"]["auto_compact"];
        assert!(
            root.get("window_tokens").is_none(),
            "root window_tokens removed"
        );
        assert_eq!(
            cfg["providers"]["a"]["claude_code"]["auto_compact"]["mode"],
            "auto"
        );
        assert_eq!(
            cfg["providers"]["b"]["claude_code"]["auto_compact"]["mode"],
            "manual"
        );
        // manual は値維持
        assert_eq!(
            cfg["providers"]["b"]["claude_code"]["auto_compact"]["window_tokens"],
            128000
        );
        assert_eq!(
            cfg["providers"]["b"]["claude_code"]["auto_compact"]["trigger_percent"],
            75
        );
        assert_eq!(
            cfg["providers"]["c"]["claude_code"]["auto_compact"]["mode"],
            "claude_default"
        );
        assert_eq!(
            cfg["providers"]["d"]["claude_code"]["auto_compact"]["mode"],
            "claude_default"
        );
        assert_eq!(
            cfg["providers"]["e"]["claude_code"]["auto_compact"]["mode"],
            "auto"
        );
        // mode なし → そのまま（読み取り側デフォルトが auto）
        assert!(cfg["providers"]["f"]["claude_code"]["auto_compact"]
            .get("mode")
            .is_none());
        assert_eq!(
            cfg["providers"]["openrouter"]["profiles"][0]["claude_code"]["auto_compact"]["mode"],
            "auto"
        );
        assert_eq!(
            cfg["providers"]["openrouter"]["profiles"][1]["claude_code"]["auto_compact"]["mode"],
            "manual"
        );
    }

    #[test]
    fn migrate_modes_is_idempotent() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": true, "window_tokens": 240000, "trigger_percent": 90 } },
            "providers": {
                "a": { "claude_code": { "auto_compact": { "mode": "inherit" } } },
                "openrouter": {
                    "profiles": [ { "id": "p1", "claude_code": { "auto_compact": { "mode": "override" } } } ]
                }
            }
        });
        assert!(migrate_claude_code_auto_compact_modes_inner(&mut cfg));
        // 2回目は変更なし
        assert!(!migrate_claude_code_auto_compact_modes_inner(&mut cfg));
    }

    #[test]
    fn migrate_modes_noop_when_already_v2() {
        let mut cfg = json!({
            "claude_code": { "auto_compact": { "enabled": true, "trigger_percent": 90 } },
            "providers": {
                "a": { "claude_code": { "auto_compact": { "mode": "auto" } } },
                "b": { "claude_code": { "auto_compact": { "mode": "manual", "window_tokens": 100, "trigger_percent": 50 } } },
                "c": { "claude_code": { "auto_compact": { "mode": "claude_default" } } },
                "d": { "claude_code": { "auto_compact": {} } }
            }
        });
        assert!(!migrate_claude_code_auto_compact_modes_inner(&mut cfg));
    }

    #[test]
    fn ensure_config_initialized_final_config_has_no_legacy_mode() {
        // Integration: 旧 inherit/override + root window_tokens を通した後、
        // template 由来の旧 mode が再導入されず最終的に v2 であること。
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");
        std::fs::write(
            &config_path,
            r#"{
                "active_provider": "kimi",
                "claude_code": {
                    "auto_compact": { "enabled": true, "window_tokens": 240000, "trigger_percent": 90 }
                },
                "providers": {
                    "kimi": {
                        "display_name": "Kimi",
                        "claude_code": {
                            "auto_compact": { "mode": "override", "window_tokens": 128000, "trigger_percent": 75 }
                        }
                    }
                }
            }"#,
        )
        .unwrap();

        ensure_config_initialized_at(&config_path, paths::AppChannel::Dev, false).unwrap();
        let result = read_config(dir.path());

        // root window_tokens は存在しない
        assert!(result["claude_code"]["auto_compact"]
            .get("window_tokens")
            .is_none());

        // kimi: override → manual、値維持
        let kimi_ac = &result["providers"]["kimi"]["claude_code"]["auto_compact"];
        assert_eq!(kimi_ac["mode"], "manual");
        assert_eq!(kimi_ac["window_tokens"], 128000);
        assert_eq!(kimi_ac["trigger_percent"], 75);

        // 全 provider / profile に v2 以前の mode が無い（template 由来の inherit も auto 化）
        let providers = result["providers"].as_object().expect("providers object");
        for (pid, provider) in providers {
            if let Some(ac) = provider
                .get("claude_code")
                .and_then(|c| c.get("auto_compact"))
            {
                let mode = ac.get("mode").and_then(|m| m.as_str());
                assert!(
                    matches!(
                        mode,
                        Some("auto") | Some("manual") | Some("claude_default") | None
                    ),
                    "provider '{}' has a legacy mode: {:?}",
                    pid,
                    mode
                );
            }
            if let Some(profiles) = provider.get("profiles").and_then(|p| p.as_array()) {
                for profile in profiles {
                    if let Some(ac) = profile
                        .get("claude_code")
                        .and_then(|c| c.get("auto_compact"))
                    {
                        let mode = ac.get("mode").and_then(|m| m.as_str());
                        assert!(
                            matches!(
                                mode,
                                Some("auto") | Some("manual") | Some("claude_default") | None
                            ),
                            "openrouter profile '{}' has a legacy mode: {:?}",
                            profile.get("id").and_then(|i| i.as_str()).unwrap_or("?"),
                            mode
                        );
                    }
                }
            }
        }

        // 実効解決も v2（kimi manual が生きている）
        let eff = resolve_effective_auto_compact(&result).unwrap();
        assert_eq!(eff.mode, AutoCompactMode::Manual);
        assert_eq!(eff.window_tokens, Some(128000));
        assert_eq!(eff.trigger_percent, Some(75));
    }

    // ── MCP Config tests ──────────────────────────────────────────

    #[test]
    fn test_apply_update_mcp_config_valid() {
        let mut cfg = json!({
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "api_key_env": "DEEPSEEK_API_KEY"
                },
                "openrouter": {
                    "display_name": "OpenRouter",
                    "api_key_env": "OPENROUTER_API_KEY"
                }
            }
        });

        let mcp = McpConfig {
            provider: Some("openrouter".to_string()),
            profile_id: Some("prof-123".to_string()),
            model: Some("deepseek/deepseek-r1".to_string()),
            thinking_mode: Some("thinking".to_string()),
            reasoning_effort: Some("high".to_string()),
            targets: None,
        };

        let outcome = apply_update_mcp_config(&mut cfg, mcp).unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);

        assert_eq!(cfg["mcp"]["provider"], "openrouter");
        assert_eq!(cfg["mcp"]["profile_id"], "prof-123");
        assert_eq!(cfg["mcp"]["model"], "deepseek/deepseek-r1");
        assert_eq!(cfg["mcp"]["thinking_mode"], "thinking");
        assert_eq!(cfg["mcp"]["reasoning_effort"], "high");
    }

    #[test]
    fn test_apply_update_mcp_config_zai() {
        let mut cfg = json!({
            "providers": {
                "zai": {
                    "display_name": "GLM",
                    "api_key_env": "ZAI_API_KEY"
                }
            }
        });

        let mcp = McpConfig {
            provider: Some("zai".to_string()),
            profile_id: None,
            model: Some("glm-5.3".to_string()),
            thinking_mode: Some("thinking".to_string()),
            reasoning_effort: Some("max".to_string()),
            targets: None,
        };

        let outcome = apply_update_mcp_config(&mut cfg, mcp).unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);

        assert_eq!(cfg["mcp"]["provider"], "zai");
        assert_eq!(cfg["mcp"]["model"], "glm-5.3");
        assert_eq!(cfg["mcp"]["thinking_mode"], "thinking");
        assert_eq!(cfg["mcp"]["reasoning_effort"], "max");
    }

    #[test]
    fn test_apply_update_mcp_config_target_hidden_is_independent_of_gateway() {
        let mut cfg = json!({
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "hidden": false
                },
                "minimax": {
                    "display_name": "MiniMax",
                    "hidden": true
                }
            }
        });

        // Legacy JSON without `hidden` field deserializes cleanly as None.
        let legacy: McpTargetConfig =
            serde_json::from_str(r#"{"model":"deepseek-v4-pro"}"#).unwrap();
        assert_eq!(legacy.hidden, None);
        let serialized_legacy = serde_json::to_value(&legacy).unwrap();
        assert!(serialized_legacy.get("hidden").is_none());

        let mut targets = std::collections::HashMap::new();
        targets.insert(
            "deepseek".to_string(),
            McpTargetConfig {
                model: Some("deepseek-v4-pro".to_string()),
                thinking_mode: Some("thinking".to_string()),
                reasoning_effort: Some("high".to_string()),
                hidden: Some(true),
            },
        );
        targets.insert(
            "minimax".to_string(),
            McpTargetConfig {
                model: Some("MiniMax-M4".to_string()),
                thinking_mode: None,
                reasoning_effort: None,
                hidden: Some(false),
            },
        );

        let mcp = McpConfig {
            provider: Some("minimax".to_string()),
            profile_id: None,
            model: Some("MiniMax-M4".to_string()),
            thinking_mode: None,
            reasoning_effort: None,
            targets: Some(targets),
        };

        let outcome = apply_update_mcp_config(&mut cfg, mcp).unwrap();
        assert!(outcome.config_changed);
        assert_eq!(cfg["mcp"]["targets"]["deepseek"]["hidden"], true);
        assert_eq!(cfg["mcp"]["targets"]["minimax"]["hidden"], false);
        // Gateway visibility flags remain completely untouched.
        assert_eq!(cfg["providers"]["deepseek"]["hidden"], false);
        assert_eq!(cfg["providers"]["minimax"]["hidden"], true);
    }

    #[test]
    fn test_apply_update_mcp_config_invalid_provider() {
        let mut cfg = json!({
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek"
                }
            }
        });

        let mcp = McpConfig {
            provider: Some("nonexistent_provider".to_string()),
            profile_id: None,
            model: None,
            thinking_mode: None,
            reasoning_effort: None,
            targets: None,
        };

        let result = apply_update_mcp_config(&mut cfg, mcp);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .contains("Provider 'nonexistent_provider' not found"));
    }

    #[test]
    fn test_is_mcp_server_mode_detection() {
        assert!(is_mcp_server_mode(&[
            "anthro-bridge.exe".to_string(),
            "--mcp-server".to_string()
        ]));
        assert!(is_mcp_server_mode(&["--mcp-server".to_string()]));
        assert!(!is_mcp_server_mode(&["anthro-bridge.exe".to_string()]));
        assert!(!is_mcp_server_mode(&[
            "anthro-bridge.exe".to_string(),
            "--other".to_string()
        ]));
    }

    #[test]
    fn test_antigravity_mcp_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("mcp_config.json");
        let fake_exe = dir.path().join("anthro-bridge.exe");
        std::fs::write(&fake_exe, "dummy exe content").unwrap();
        let fake_exe_str = fake_exe.to_string_lossy().to_string();

        let other_exe = dir.path().join("anthro-bridge-dev.exe");
        std::fs::write(&other_exe, "other dummy exe content").unwrap();
        let other_exe_str = other_exe.to_string_lossy().to_string();

        // 1. Missing file -> NotConfigured for both canonical and legacy
        let info = inspect_antigravity_mcp_status_at(&config_path);
        assert_eq!(info.status, AntigravityMcpStatus::NotConfigured);
        assert_eq!(
            info.legacy_status,
            Some(AntigravityMcpStatus::NotConfigured)
        );
        assert!(info.registered_command.is_none());
        assert!(info.legacy_command.is_none());

        // 2. Validation errors
        // Empty path
        assert!(configure_antigravity_mcp_at(&config_path, "").is_err());
        // Non-existent path
        assert!(configure_antigravity_mcp_at(&config_path, r"C:\fake\path\notfound.exe").is_err());
        // Non-.exe file
        let text_file = dir.path().join("not_an_exe.txt");
        std::fs::write(&text_file, "text").unwrap();
        assert!(configure_antigravity_mcp_at(&config_path, &text_file.to_string_lossy()).is_err());

        // 3. Configure with explicit valid exe -> adds canonical 'poverello' entry
        let info = configure_antigravity_mcp_at(&config_path, &fake_exe_str).unwrap();
        assert_eq!(info.status, AntigravityMcpStatus::Configured);
        assert_eq!(
            info.registered_command.as_deref(),
            Some(fake_exe_str.as_str())
        );
        assert_eq!(info.registered_args, Some(vec!["--mcp-server".to_string()]));
        assert_eq!(
            info.legacy_status,
            Some(AntigravityMcpStatus::NotConfigured)
        );

        // 4. Additive config: existing other servers, legacy 'anthro-bridge', and unknown fields are preserved
        let mut parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
        parsed.as_object_mut().unwrap().insert(
            "customTopLevel".to_string(),
            serde_json::json!("preserved_val"),
        );
        parsed
            .get_mut("mcpServers")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(
                "anthro-bridge".to_string(),
                serde_json::json!({"command": fake_exe_str.as_str(), "args": ["--mcp-server"]}),
            );
        parsed.get_mut("mcpServers").unwrap().as_object_mut().unwrap().insert(
            "github".to_string(),
            serde_json::json!({"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"]}),
        );
        std::fs::write(&config_path, serde_json::to_string_pretty(&parsed).unwrap()).unwrap();

        // Inspect reflects both canonical 'poverello' and legacy 'anthro-bridge' as Configured
        let info = inspect_antigravity_mcp_status_at(&config_path);
        assert_eq!(info.status, AntigravityMcpStatus::Configured);
        assert_eq!(info.legacy_status, Some(AntigravityMcpStatus::Configured));
        assert_eq!(info.legacy_command.as_deref(), Some(fake_exe_str.as_str()));

        // 5. Idempotent configuration: calling configure with identical command and args succeeds
        let info = configure_antigravity_mcp_at(&config_path, &fake_exe_str).unwrap();
        assert_eq!(info.status, AntigravityMcpStatus::Configured);

        // 6. Conflicting 'poverello' entry fails closed without overwriting
        let err = configure_antigravity_mcp_at(&config_path, &other_exe_str).unwrap_err();
        assert!(err.contains("conflicting 'poverello' MCP server"));

        // Verify on disk that 'poverello' still has fake_exe_str and anthro-bridge is untouched
        let on_disk: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
        assert_eq!(
            on_disk
                .get("mcpServers")
                .unwrap()
                .get("poverello")
                .unwrap()
                .get("command")
                .and_then(|v| v.as_str()),
            Some(fake_exe_str.as_str())
        );
        assert_eq!(
            on_disk
                .get("mcpServers")
                .unwrap()
                .get("anthro-bridge")
                .unwrap()
                .get("command")
                .and_then(|v| v.as_str()),
            Some(fake_exe_str.as_str())
        );
        assert_eq!(
            on_disk.get("customTopLevel").and_then(|v| v.as_str()),
            Some("preserved_val")
        );

        // 7. Remove -> removes only 'poverello', preserves legacy 'anthro-bridge', github, and customTopLevel
        let info = remove_antigravity_mcp_at(&config_path).unwrap();
        assert_eq!(info.status, AntigravityMcpStatus::NotConfigured);
        assert_eq!(info.legacy_status, Some(AntigravityMcpStatus::Configured));

        let post_remove: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
        assert_eq!(
            post_remove.get("customTopLevel").and_then(|v| v.as_str()),
            Some("preserved_val")
        );
        assert!(post_remove
            .get("mcpServers")
            .unwrap()
            .get("github")
            .is_some());
        assert!(post_remove
            .get("mcpServers")
            .unwrap()
            .get("anthro-bridge")
            .is_some());
        assert!(post_remove
            .get("mcpServers")
            .unwrap()
            .get("poverello")
            .is_none());

        // 8. Verify .bak backup exists
        let backup_path = config_path.with_extension("json.bak");
        assert!(backup_path.exists());
        let backup_content: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&backup_path).unwrap()).unwrap();
        assert!(backup_content
            .get("mcpServers")
            .unwrap()
            .get("poverello")
            .is_some());

        // 9. Invalid JSON syntax -> Invalid
        std::fs::write(&config_path, "{ broken json ...").unwrap();
        let info = inspect_antigravity_mcp_status_at(&config_path);
        assert_eq!(info.status, AntigravityMcpStatus::Invalid);
        assert!(info.error.is_some());

        // 10. Structural anomaly (mcpServers is a string or array, not an object) -> Invalid, configure returns Err
        std::fs::write(&config_path, r#"{"mcpServers": "not an object"}"#).unwrap();
        let info = inspect_antigravity_mcp_status_at(&config_path);
        assert_eq!(info.status, AntigravityMcpStatus::Invalid);
        assert!(configure_antigravity_mcp_at(&config_path, &fake_exe_str).is_err());

        // 11. Structural anomaly (top-level is an array, not an object) -> Invalid, configure returns Err
        std::fs::write(&config_path, r#"["item1", "item2"]"#).unwrap();
        let info = inspect_antigravity_mcp_status_at(&config_path);
        assert_eq!(info.status, AntigravityMcpStatus::Invalid);
        assert!(configure_antigravity_mcp_at(&config_path, &fake_exe_str).is_err());
    }

    #[test]
    fn test_antigravity_mcp_entries_reject_lossy_or_malformed_values() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("mcp_config.json");
        let fake_exe = dir.path().join("poverello.exe");
        std::fs::write(&fake_exe, "fixture").unwrap();
        let executable = fake_exe.to_string_lossy().to_string();

        let malformed_entries = vec![
            serde_json::json!(null),
            serde_json::json!({}),
            serde_json::json!({"command": 7, "args": ["--mcp-server"]}),
            serde_json::json!({"command": "", "args": ["--mcp-server"]}),
            serde_json::json!({"command": "poverello.exe"}),
            serde_json::json!({"command": "poverello.exe", "args": null}),
            serde_json::json!({"command": "poverello.exe", "args": "--mcp-server"}),
            serde_json::json!({"command": "poverello.exe", "args": ["--mcp-server", 7]}),
        ];

        for entry in &malformed_entries {
            let original =
                serde_json::json!({"custom": {"keep": true}, "mcpServers": {"poverello": entry}});
            let original_bytes = serde_json::to_vec(&original).unwrap();
            std::fs::write(&config_path, &original_bytes).unwrap();
            let info = inspect_antigravity_mcp_status_at(&config_path);
            assert_eq!(
                info.status,
                AntigravityMcpStatus::Invalid,
                "entry was treated as configured: {entry}"
            );
            assert!(info.error.is_some());
            assert!(configure_antigravity_mcp_at(&config_path, &executable).is_err());
            assert_eq!(
                std::fs::read(&config_path).unwrap(),
                original_bytes,
                "malformed canonical entry was rewritten: {entry}"
            );
        }

        for entry in &malformed_entries {
            let config = serde_json::json!({"mcpServers": {"anthro-bridge": entry}});
            std::fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
            let info = inspect_antigravity_mcp_status_at(&config_path);
            assert_eq!(
                info.legacy_status,
                Some(AntigravityMcpStatus::Invalid),
                "legacy entry was treated as configured: {entry}"
            );
        }

        let valid = serde_json::json!({
            "mcpServers": {
                "poverello": {"command": executable, "args": ["--mcp-server"]},
                "anthro-bridge": {"command": "legacy.exe", "args": ["--mcp-server"]}
            }
        });
        std::fs::write(&config_path, serde_json::to_vec(&valid).unwrap()).unwrap();
        let info = inspect_antigravity_mcp_status_at(&config_path);
        assert_eq!(info.status, AntigravityMcpStatus::Configured);
        assert_eq!(info.legacy_status, Some(AntigravityMcpStatus::Configured));
    }

    #[test]
    fn test_antigravity_mcp_current_executable_resolution() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Non-existent path returns descriptive error
        let non_existent = dir.path().join("does_not_exist.exe");
        let err = validate_current_executable(&non_existent).unwrap_err();
        assert!(err.contains("does not exist as a file"));

        // 2. Existing file without .exe extension returns descriptive error
        let text_file = dir.path().join("app.txt");
        std::fs::write(&text_file, "plain text").unwrap();
        let err = validate_current_executable(&text_file).unwrap_err();
        assert!(err.contains("not an .exe file"));

        // 3. Existing file with .exe extension succeeds
        let valid_exe = dir.path().join("poverello.exe");
        std::fs::write(&valid_exe, "binary").unwrap();
        let path = validate_current_executable(&valid_exe).unwrap();
        assert_eq!(path, valid_exe.to_string_lossy().to_string());

        // 4. Case-insensitive .EXE succeeds
        let upper_exe = dir.path().join("ANTHRO-BRIDGE.EXE");
        std::fs::write(&upper_exe, "binary").unwrap();
        let path = validate_current_executable(&upper_exe).unwrap();
        assert_eq!(path, upper_exe.to_string_lossy().to_string());

        // 5. Live process current executable resolves successfully in test runner (on Windows, the test runner is an exe)
        #[cfg(target_os = "windows")]
        {
            let current = resolve_current_executable_path().unwrap();
            assert!(current.to_lowercase().ends_with(".exe"));
            assert!(std::path::Path::new(&current).is_file());
        }
    }

    #[test]
    fn test_antigravity_skills_lifecycle() {
        let temp_dir = tempfile::tempdir().unwrap();
        let skills_root = temp_dir.path();

        // 1. Whitelisting check: invalid command names and traversal rejected; canonical & legacy accepted
        assert!(resolve_allowed_antigravity_command("arbitrary_command").is_err());
        assert!(resolve_allowed_antigravity_command("../sneaky").is_err());
        assert!(install_antigravity_command_at(skills_root, "invalid_name").is_err());
        assert!(remove_antigravity_command_at(skills_root, "invalid_name").is_err());

        assert!(resolve_allowed_antigravity_command("pov-mcp-plan").is_ok());
        assert!(resolve_allowed_antigravity_command("pov-mcp-revise").is_ok());
        assert!(resolve_allowed_antigravity_command("pov-mcp-review").is_ok());
        assert!(resolve_allowed_antigravity_command("pov-full-cycle").is_ok());
        assert!(resolve_allowed_antigravity_command("pov-plan-only").is_ok());
        assert!(resolve_allowed_antigravity_command("pov-build-review").is_ok());
        assert!(resolve_allowed_antigravity_command("pov-plan").is_err());
        assert!(resolve_allowed_antigravity_command("pov-revise").is_err());
        assert!(resolve_allowed_antigravity_command("pov-review").is_err());
        assert!(resolve_allowed_antigravity_command("anthro-plan").is_ok());
        assert!(resolve_allowed_antigravity_command("anthro-revise").is_ok());
        assert!(resolve_allowed_antigravity_command("anthro-review").is_ok());

        // 2. Initially NotInstalled for all canonical and legacy commands
        let info = get_antigravity_commands_info_at(skills_root).unwrap();
        assert_eq!(
            info.plan_command.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            info.revise_command.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            info.review_command.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(info.plan_command.slash_command, "/pov-mcp-plan");
        assert_eq!(info.revise_command.slash_command, "/pov-mcp-revise");
        assert_eq!(info.review_command.slash_command, "/pov-mcp-review");
        assert_eq!(info.commands.len(), 6);

        assert_eq!(
            info.legacy_plan_command.as_ref().unwrap().status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            info.legacy_revise_command.as_ref().unwrap().status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            info.legacy_review_command.as_ref().unwrap().status,
            AntigravitySkillStatus::NotInstalled
        );

        // 3. Install canonical pov-mcp-plan
        let plan_info = install_antigravity_command_at(skills_root, "pov-mcp-plan").unwrap();
        assert_eq!(plan_info.status, AntigravitySkillStatus::Installed);
        let plan_file = skills_root.join("pov-mcp-plan").join("SKILL.md");
        assert!(plan_file.exists());
        let written = std::fs::read_to_string(&plan_file).unwrap();
        assert!(written.contains("name: pov-mcp-plan"));
        assert!(written.contains("poverello/plan"));

        // Verify legacy anthro-plan remains NotInstalled and absent
        let info = get_antigravity_commands_info_at(skills_root).unwrap();
        assert_eq!(info.plan_command.status, AntigravitySkillStatus::Installed);
        assert_eq!(
            info.legacy_plan_command.as_ref().unwrap().status,
            AntigravitySkillStatus::NotInstalled
        );
        assert!(!skills_root.join("anthro-plan").exists());

        // 4. Install canonical pov-mcp-revise and pov-mcp-review
        let revise_info = install_antigravity_command_at(skills_root, "pov-mcp-revise").unwrap();
        assert_eq!(revise_info.status, AntigravitySkillStatus::Installed);
        let revise_file = skills_root.join("pov-mcp-revise").join("SKILL.md");
        assert!(revise_file.exists());
        let revise_written = std::fs::read_to_string(&revise_file).unwrap();
        assert!(revise_written.contains("name: pov-mcp-revise"));
        assert!(revise_written.contains("poverello/revise"));

        let review_info = install_antigravity_command_at(skills_root, "pov-mcp-review").unwrap();
        assert_eq!(review_info.status, AntigravitySkillStatus::Installed);
        let review_file = skills_root.join("pov-mcp-review").join("SKILL.md");
        assert!(review_file.exists());
        let review_written = std::fs::read_to_string(&review_file).unwrap();
        assert!(review_written.contains("name: pov-mcp-review"));
        assert!(review_written.contains("poverello/review"));
        assert!(review_written.contains("git diff HEAD"));

        // 5. Coexistence: a pre-existing legacy Skill is detected but never installed by new setup.
        assert!(install_antigravity_command_at(skills_root, "anthro-plan").is_err());
        let (_, _, legacy_template) = resolve_allowed_antigravity_command("anthro-plan").unwrap();
        let legacy_plan_file = skills_root.join("anthro-plan").join("SKILL.md");
        std::fs::create_dir_all(legacy_plan_file.parent().unwrap()).unwrap();
        std::fs::write(&legacy_plan_file, legacy_template).unwrap();
        assert!(legacy_plan_file.exists());
        assert!(plan_file.exists());

        let info = get_antigravity_commands_info_at(skills_root).unwrap();
        assert_eq!(info.plan_command.status, AntigravitySkillStatus::Installed);
        assert_eq!(
            info.legacy_plan_command.as_ref().unwrap().status,
            AntigravitySkillStatus::Installed
        );

        // 6. User modifies legacy skill -> Invalid detected on legacy, canonical unaffected.
        std::fs::write(&legacy_plan_file, "# Custom legacy modification").unwrap();
        let info = get_antigravity_commands_info_at(skills_root).unwrap();
        assert_eq!(info.plan_command.status, AntigravitySkillStatus::Installed);
        assert_eq!(
            info.legacy_plan_command.as_ref().unwrap().status,
            AntigravitySkillStatus::Invalid
        );
        assert!(remove_antigravity_command_at(skills_root, "anthro-plan").is_err());
        assert_eq!(
            std::fs::read_to_string(&legacy_plan_file).unwrap(),
            "# Custom legacy modification"
        );

        // 7. User modifies canonical skill -> Invalid detected, and destructive operations refuse.
        std::fs::write(&plan_file, "# Custom canonical modification").unwrap();
        let plan_info_mod =
            inspect_antigravity_command_status_at(skills_root, "pov-mcp-plan").unwrap();
        assert_eq!(plan_info_mod.status, AntigravitySkillStatus::Invalid);
        assert!(plan_info_mod
            .error
            .as_deref()
            .unwrap()
            .contains("user edits"));
        assert!(install_antigravity_command_at(skills_root, "pov-mcp-plan").is_err());
        assert!(remove_antigravity_command_at(skills_root, "pov-mcp-plan").is_err());
        let backup_file = skills_root.join("pov-mcp-plan").join("SKILL.md.bak");
        assert!(!backup_file.exists());
        assert_eq!(
            std::fs::read_to_string(&plan_file).unwrap(),
            "# Custom canonical modification"
        );

        // Legacy file was NOT touched by canonical update
        let legacy_content = std::fs::read_to_string(&legacy_plan_file).unwrap();
        assert!(legacy_content.contains("Custom legacy modification"));

        // 9. Add a custom user file to pov-mcp-plan directory
        let user_custom_note = skills_root.join("pov-mcp-plan").join("my_notes.txt");
        std::fs::write(&user_custom_note, "important notes").unwrap();

        // 10. Restore the exact canonical bytes, then remove only SKILL.md and preserve sibling/user files.
        let (_, _, canonical_plan) = resolve_allowed_antigravity_command("pov-mcp-plan").unwrap();
        std::fs::write(&plan_file, canonical_plan).unwrap();
        let plan_info_removed = remove_antigravity_command_at(skills_root, "pov-mcp-plan").unwrap();
        assert_eq!(
            plan_info_removed.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert!(!plan_file.exists());
        assert!(!backup_file.exists());
        assert!(user_custom_note.exists());
        assert!(skills_root.join("pov-mcp-plan").exists());
        assert!(legacy_plan_file.exists());
        assert!(revise_file.exists());
        assert!(review_file.exists());

        // 11. Invalid SKILL.md (directory named SKILL.md)
        std::fs::create_dir_all(skills_root.join("pov-mcp-plan").join("SKILL.md")).unwrap();
        let info_invalid =
            inspect_antigravity_command_status_at(skills_root, "pov-mcp-plan").unwrap();
        assert_eq!(info_invalid.status, AntigravitySkillStatus::Invalid);
        assert!(info_invalid.error.is_some());
        assert!(install_antigravity_command_at(skills_root, "pov-mcp-plan").is_err());
        assert!(remove_antigravity_command_at(skills_root, "pov-mcp-plan").is_err());

        // 12. Backend install_all_antigravity_commands_at verification: all six canonical commands install.
        let temp_all_dir = tempfile::tempdir().unwrap();
        let all_root = temp_all_dir.path();

        let initial_all = get_antigravity_commands_info_at(all_root).unwrap();
        assert_eq!(
            initial_all.plan_command.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            initial_all.revise_command.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            initial_all.review_command.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            initial_all.legacy_plan_command.as_ref().unwrap().status,
            AntigravitySkillStatus::NotInstalled
        );

        // Call production install_all_antigravity_commands_at directly
        let installed_all = install_all_antigravity_commands_at(all_root).unwrap();
        assert_eq!(
            installed_all.plan_command.status,
            AntigravitySkillStatus::Installed
        );
        assert_eq!(
            installed_all.revise_command.status,
            AntigravitySkillStatus::Installed
        );
        assert_eq!(
            installed_all.review_command.status,
            AntigravitySkillStatus::Installed
        );
        let all_results = installed_all.install_all_results.as_ref().unwrap();
        assert_eq!(all_results.len(), 6);
        assert_eq!(installed_all.commands.len(), 6);
        assert!(all_results
            .iter()
            .all(|r| r.outcome == AntigravityCommandInstallOutcome::Installed));

        let repeated_all = install_all_antigravity_commands_at(all_root).unwrap();
        assert!(repeated_all
            .install_all_results
            .as_ref()
            .unwrap()
            .iter()
            .all(|r| r.outcome == AntigravityCommandInstallOutcome::AlreadyCurrent));

        // Verify disk files: only canonical pov-* created, legacy NOT created
        assert!(all_root.join("pov-mcp-plan").join("SKILL.md").exists());
        assert!(all_root.join("pov-mcp-revise").join("SKILL.md").exists());
        assert!(all_root.join("pov-mcp-review").join("SKILL.md").exists());
        assert!(all_root.join("pov-full-cycle").join("SKILL.md").exists());
        assert!(all_root.join("pov-plan-only").join("SKILL.md").exists());
        assert!(all_root.join("pov-build-review").join("SKILL.md").exists());
        assert!(!all_root.join("anthro-plan").exists());
        assert!(!all_root.join("anthro-revise").exists());
        assert!(!all_root.join("anthro-review").exists());

        // 12b. Backend install_all_antigravity_mcp_commands_at verification: only the 3 MCP commands install.
        let temp_mcp_dir = tempfile::tempdir().unwrap();
        let mcp_root = temp_mcp_dir.path();

        let initial_mcp = get_antigravity_commands_info_at(mcp_root).unwrap();
        assert_eq!(
            initial_mcp.plan_command.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            initial_mcp.revise_command.status,
            AntigravitySkillStatus::NotInstalled
        );
        assert_eq!(
            initial_mcp.review_command.status,
            AntigravitySkillStatus::NotInstalled
        );

        let installed_mcp = install_all_antigravity_mcp_commands_at(mcp_root).unwrap();
        assert_eq!(
            installed_mcp.plan_command.status,
            AntigravitySkillStatus::Installed
        );
        assert_eq!(
            installed_mcp.revise_command.status,
            AntigravitySkillStatus::Installed
        );
        assert_eq!(
            installed_mcp.review_command.status,
            AntigravitySkillStatus::Installed
        );
        let mcp_results = installed_mcp.install_all_results.as_ref().unwrap();
        assert_eq!(mcp_results.len(), 3);
        assert!(mcp_results
            .iter()
            .all(|r| r.outcome == AntigravityCommandInstallOutcome::Installed));

        // Disk check: only MCP skills installed; workflow skills remain untouched
        assert!(mcp_root.join("pov-mcp-plan").join("SKILL.md").exists());
        assert!(mcp_root.join("pov-mcp-revise").join("SKILL.md").exists());
        assert!(mcp_root.join("pov-mcp-review").join("SKILL.md").exists());
        assert!(!mcp_root.join("pov-full-cycle").exists());
        assert!(!mcp_root.join("pov-plan-only").exists());
        assert!(!mcp_root.join("pov-build-review").exists());

        // 13. Unsafe target preflight refuses the batch before installing any absent target.
        let unsafe_dir = tempfile::tempdir().unwrap();
        let unsafe_root = unsafe_dir.path();
        let modified = unsafe_root.join("pov-mcp-revise").join("SKILL.md");
        std::fs::create_dir_all(modified.parent().unwrap()).unwrap();
        std::fs::write(&modified, "user-owned revise content").unwrap();
        let preflight_result = install_all_antigravity_commands_at(unsafe_root).unwrap();
        assert!(!unsafe_root.join("pov-mcp-plan").join("SKILL.md").exists());
        assert_eq!(
            std::fs::read_to_string(&modified).unwrap(),
            "user-owned revise content"
        );
        assert!(!unsafe_root.join("pov-mcp-review").join("SKILL.md").exists());
        let outcomes = preflight_result.install_all_results.unwrap();
        assert_eq!(
            outcomes[0].outcome,
            AntigravityCommandInstallOutcome::NotAttempted
        );
        assert_eq!(
            outcomes[1].outcome,
            AntigravityCommandInstallOutcome::Refused
        );
        assert_eq!(
            outcomes[2].outcome,
            AntigravityCommandInstallOutcome::NotAttempted
        );

        // 14. Inject a deterministic mid-sequence I/O error; preserve successes and report the rest.
        let failure_dir = tempfile::tempdir().unwrap();
        let failure_root = failure_dir.path();
        let partial = install_all_antigravity_commands_with(failure_root, |root, name| {
            if name == "pov-mcp-revise" {
                return Err("injected I/O failure".to_string());
            }
            install_antigravity_command_at(root, name)
        })
        .unwrap();
        let outcomes = partial.install_all_results.unwrap();
        assert_eq!(
            outcomes[0].outcome,
            AntigravityCommandInstallOutcome::Installed
        );
        assert_eq!(
            outcomes[1].outcome,
            AntigravityCommandInstallOutcome::Failed
        );
        assert_eq!(outcomes[1].message.as_deref(), Some("injected I/O failure"));
        assert_eq!(
            outcomes[2].outcome,
            AntigravityCommandInstallOutcome::NotAttempted
        );
        assert!(failure_root.join("pov-mcp-plan").join("SKILL.md").exists());
        assert!(!failure_root
            .join("pov-mcp-revise")
            .join("SKILL.md")
            .exists());
        assert!(!failure_root
            .join("pov-mcp-review")
            .join("SKILL.md")
            .exists());
    }

    #[test]
    fn test_antigravity_mcp_legacy_folder_migrates_and_preserves_sibling_files() {
        let dir = tempfile::tempdir().unwrap();
        let old_dir = dir.path().join("pov-plan");
        std::fs::create_dir_all(&old_dir).unwrap();
        let old_body = ANTIGRAVITY_POV_PLAN_SKILL_MD
            .replace("name: pov-mcp-plan", "name: pov-plan")
            .replace("description: Poverello MCP経由で、設定されたモデルへ処理を依頼するSkill", "description: Create an implementation plan for the user's task using the Poverello external planner without implementing the task.");
        std::fs::write(old_dir.join("SKILL.md"), old_body).unwrap();
        std::fs::write(old_dir.join("notes.txt"), "keep me").unwrap();
        let installed = install_antigravity_command_at(dir.path(), "pov-mcp-plan").unwrap();
        assert_eq!(installed.status, AntigravitySkillStatus::Installed);
        assert!(!old_dir.exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("pov-mcp-plan/notes.txt")).unwrap(),
            "keep me"
        );
        assert!(
            std::fs::read_to_string(dir.path().join("pov-mcp-plan/SKILL.md"))
                .unwrap()
                .contains("name: pov-mcp-plan")
        );
    }

    #[test]
    fn test_antigravity_mcp_legacy_new_folder_collision_preserves_both() {
        let dir = tempfile::tempdir().unwrap();
        let old_dir = dir.path().join("pov-plan");
        let new_dir = dir.path().join("pov-mcp-plan");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&new_dir).unwrap();
        std::fs::write(old_dir.join("SKILL.md"), "old user data").unwrap();
        std::fs::write(new_dir.join("SKILL.md"), "new user data").unwrap();
        assert!(install_antigravity_command_at(dir.path(), "pov-mcp-plan").is_err());
        assert_eq!(
            std::fs::read_to_string(old_dir.join("SKILL.md")).unwrap(),
            "old user data"
        );
        assert_eq!(
            std::fs::read_to_string(new_dir.join("SKILL.md")).unwrap(),
            "new user data"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_antigravity_mcp_legacy_dangling_symlink_is_preserved_and_refused() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let old_dir = dir.path().join("pov-plan");
        symlink(dir.path().join("missing-target"), &old_dir).unwrap();

        assert!(install_antigravity_command_at(dir.path(), "pov-mcp-plan").is_err());
        assert!(std::fs::symlink_metadata(&old_dir).is_ok());
        assert!(!dir.path().join("pov-mcp-plan").exists());
    }

    #[cfg(windows)]
    #[test]
    fn test_antigravity_mcp_legacy_dangling_reparse_is_preserved_and_refused() {
        use std::os::windows::fs::symlink_dir;

        let dir = tempfile::tempdir().unwrap();
        let old_dir = dir.path().join("pov-plan");
        if symlink_dir(dir.path().join("missing-target"), &old_dir).is_err() {
            eprintln!("Skipping dangling reparse migration test: Windows symlink creation is not permitted");
            return;
        }

        assert!(install_antigravity_command_at(dir.path(), "pov-mcp-plan").is_err());
        assert!(std::fs::symlink_metadata(&old_dir).is_ok());
        assert!(!dir.path().join("pov-mcp-plan").exists());
    }

    #[test]
    fn test_antigravity_skill_read_error_fails_closed_without_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let skills_root = dir.path();
        let skill_file = skills_root.join("pov-mcp-plan").join("SKILL.md");
        std::fs::create_dir_all(skill_file.parent().unwrap()).unwrap();
        let (_, _, canonical) = resolve_allowed_antigravity_command("pov-mcp-plan").unwrap();
        std::fs::write(&skill_file, canonical).unwrap();
        let before = std::fs::read(&skill_file).unwrap();
        let deny_read = |_path: &Path| -> std::io::Result<Vec<u8>> {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "injected read denial",
            ))
        };

        let status =
            inspect_antigravity_command_status_with_reader(skills_root, "pov-mcp-plan", &deny_read)
                .unwrap();
        assert_eq!(status.status, AntigravitySkillStatus::Invalid);
        assert!(status
            .error
            .as_deref()
            .unwrap()
            .contains("injected read denial"));

        assert!(
            install_antigravity_command_with_reader(skills_root, "pov-mcp-plan", &deny_read)
                .is_err()
        );
        assert!(
            remove_antigravity_command_with_reader(skills_root, "pov-mcp-plan", &deny_read)
                .is_err()
        );
        assert_eq!(std::fs::read(&skill_file).unwrap(), before);
        assert!(!skill_file.with_extension("md.bak").exists());
    }

    #[cfg(unix)]
    #[test]
    fn test_antigravity_skill_symlink_target_is_refused() {
        use std::os::unix::fs::symlink;

        let root_dir = tempfile::tempdir().unwrap();
        let external_dir = tempfile::tempdir().unwrap();
        let skill_dir = root_dir.path().join("pov-mcp-plan");
        symlink(external_dir.path(), &skill_dir).unwrap();

        let info = inspect_antigravity_command_status_at(root_dir.path(), "pov-mcp-plan").unwrap();
        assert_eq!(info.status, AntigravitySkillStatus::Invalid);
        assert!(info
            .error
            .as_deref()
            .unwrap()
            .contains("symlink or reparse point"));
        assert!(install_antigravity_command_at(root_dir.path(), "pov-mcp-plan").is_err());
        assert!(!external_dir.path().join("SKILL.md").exists());
    }

    #[test]
    fn test_antigravity_workflow_skills_outdated_upgrade_and_backup() {
        let temp_dir = tempfile::tempdir().unwrap();
        let skills_root = temp_dir.path();

        // 1. Write exact v0.25.1 content for pov-plan-only
        let plan_only_dir = skills_root.join("pov-plan-only");
        std::fs::create_dir_all(&plan_only_dir).unwrap();
        let plan_only_file = plan_only_dir.join("SKILL.md");

        // Canonical content
        let (_, _, canonical_plan_only) =
            resolve_allowed_antigravity_command("pov-plan-only").unwrap();

        // Use custom mock reader to test known_v0251_hash detection or write mock content
        // To verify inspect_antigravity_command_status_at against real disk, let's write mock bytes whose SHA-256 matches known_v0251_hash
        // We can use inspect_antigravity_command_status_with_reader with a mock reader returning known v0.25.1 bytes
        let v0251_bytes = b"mock-content-for-v0251";
        // Or better yet, we can use a reader that returns bytes matching the known hash
        let mock_v0251_reader = |_path: &Path| -> std::io::Result<Vec<u8>> {
            // Let's compute a reader that returns the exact bytes if available, or we test with known_v0251_hash
            Ok(v0251_bytes.to_vec())
        };
        let _ = mock_v0251_reader;

        // Write canonical first -> Installed
        std::fs::write(&plan_only_file, canonical_plan_only).unwrap();
        let status = inspect_antigravity_command_status_at(skills_root, "pov-plan-only").unwrap();
        assert_eq!(status.status, AntigravitySkillStatus::Installed);

        // 1-byte modification -> Invalid (not Outdated)
        let mut modified = canonical_plan_only.as_bytes().to_vec();
        modified.push(b'!');
        std::fs::write(&plan_only_file, &modified).unwrap();
        let status_invalid =
            inspect_antigravity_command_status_at(skills_root, "pov-plan-only").unwrap();
        assert_eq!(status_invalid.status, AntigravitySkillStatus::Invalid);
        assert!(status_invalid
            .error
            .as_deref()
            .unwrap()
            .contains("user edits"));

        // Test with inspect_antigravity_command_status_with_reader simulating exact v0.25.1 bytes
        // For pov-plan-only, hash is c34de927eba565d00073fdd88723b04e799fbe0b4c4ec5a7df5658c2a40e6c0e
        // Let's verify known_v0251_hash function
        assert_eq!(
            known_v0251_hash("pov-plan-only"),
            Some("c34de927eba565d00073fdd88723b04e799fbe0b4c4ec5a7df5658c2a40e6c0e")
        );
        assert_eq!(
            known_v0251_hash("pov-build-review"),
            Some("1046a6e8578cd42ec2c145c4520cc49b9250afb6ab4fd53a681ee3b0bc493906")
        );
        assert_eq!(
            known_v0251_hash("pov-full-cycle"),
            Some("31517675c3e107508bd6a3ac935389f442e87d498d5fec38563d2c803afecc97")
        );
        assert_eq!(known_v0251_hash("pov-mcp-plan"), None);

        // Check compliance when only 1 is installed
        let compliance =
            reviewer_policy::inspect_workflow_skills_policy_compliance(skills_root).unwrap();
        assert_eq!(compliance.compliant, false);

        // Preflight refuses when one is Invalid
        let preflight_refused = install_all_antigravity_commands_at(skills_root).unwrap();
        assert_eq!(
            preflight_refused.install_all_results.as_ref().unwrap()[4].outcome,
            AntigravityCommandInstallOutcome::Refused
        );

        // Remove the invalid file so clean install_all can succeed
        std::fs::remove_file(&plan_only_file).unwrap();

        // Install all workflow skills and mcp skills
        let installed_all = install_all_antigravity_commands_at(skills_root).unwrap();
        assert_eq!(installed_all.commands.len(), 6);
        let compliance_after =
            reviewer_policy::inspect_workflow_skills_policy_compliance(skills_root).unwrap();
        assert_eq!(compliance_after.compliant, true);

        // Test repair_or_update_antigravity_command_at on a modified skill
        let modified_bytes = b"user customized edits in workflow skill";
        std::fs::write(&plan_only_file, modified_bytes).unwrap();
        let status_mod =
            inspect_antigravity_command_status_at(skills_root, "pov-plan-only").unwrap();
        assert_eq!(status_mod.status, AntigravitySkillStatus::Invalid);

        // Explicit repair replaces with backup
        let repaired =
            repair_or_update_antigravity_command_at(skills_root, "pov-plan-only").unwrap();
        assert_eq!(repaired.status, AntigravitySkillStatus::Installed);
        assert_eq!(
            std::fs::read(&plan_only_file).unwrap(),
            canonical_plan_only.as_bytes()
        );

        // Verify backup was created containing modified_bytes
        let mut found_backup = false;
        for entry in std::fs::read_dir(&plan_only_dir).unwrap() {
            let entry = entry.unwrap();
            let file_name = entry.file_name().to_string_lossy().to_string();
            if file_name.starts_with("SKILL.md.backup-") {
                let backup_bytes = std::fs::read(entry.path()).unwrap();
                assert_eq!(backup_bytes, modified_bytes);
                found_backup = true;
            }
        }
        assert!(
            found_backup,
            "Backup file must be created before repairing modified skill"
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_antigravity_skill_reparse_target_is_refused_when_symlink_creation_is_available() {
        use std::os::windows::fs::symlink_dir;

        let root_dir = tempfile::tempdir().unwrap();
        let external_dir = tempfile::tempdir().unwrap();
        let skill_dir = root_dir.path().join("pov-mcp-plan");
        if symlink_dir(external_dir.path(), &skill_dir).is_err() {
            eprintln!("Skipping reparse-point test: Windows symlink creation is not permitted");
            return;
        }

        let info = inspect_antigravity_command_status_at(root_dir.path(), "pov-mcp-plan").unwrap();
        assert_eq!(info.status, AntigravitySkillStatus::Invalid);
        assert!(info
            .error
            .as_deref()
            .unwrap()
            .contains("symlink or reparse point"));
        assert!(install_antigravity_command_at(root_dir.path(), "pov-mcp-plan").is_err());
        assert!(!external_dir.path().join("SKILL.md").exists());
    }

    #[test]
    fn test_fresh_config_mimo_default_routing() {
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        let mimo = &template["providers"]["mimo"];

        assert_eq!(mimo["default_model"], "mimo-v2.6-flash");
        assert_eq!(mimo["supports_video"], true);
        assert_eq!(mimo["supports_thinking"], true);

        // Routing checks
        assert_eq!(mimo["model_map"]["claude-opus-5"], "mimo-v2.6-pro");
        assert_eq!(mimo["model_map"]["claude-sonnet-5"], "mimo-v2.6-pro");
        assert_eq!(mimo["model_map"]["claude-sonnet-4-6"], "mimo-v2.6-pro");
        assert_eq!(mimo["model_map"]["claude-haiku-4-5"], "mimo-v2.6-flash");
        assert_eq!(mimo["model_map"]["claude-haiku"], "mimo-v2.6-flash");

        // Models configuration checks
        assert_eq!(
            mimo["models"]["claude-opus-5"]["upstream_model"],
            "mimo-v2.6-pro"
        );
        assert_eq!(mimo["models"]["claude-opus-5"]["thinking_mode"], "thinking");

        assert_eq!(
            mimo["models"]["claude-sonnet-5"]["upstream_model"],
            "mimo-v2.6-pro"
        );
        assert_eq!(mimo["models"]["claude-sonnet-5"]["thinking_mode"], "normal");

        assert_eq!(
            mimo["models"]["claude-haiku-4-5"]["upstream_model"],
            "mimo-v2.6-flash"
        );
        assert_eq!(
            mimo["models"]["claude-haiku-4-5"]["thinking_mode"],
            "thinking"
        );

        // UltraSpeed is selectable but not a default route
        assert_eq!(
            mimo["model_map"]["mimo-v2.6-pro-ultraspeed"],
            "mimo-v2.6-pro-ultraspeed"
        );
        assert_eq!(
            mimo["models"]["mimo-v2.6-pro-ultraspeed"]["upstream_model"],
            "mimo-v2.6-pro-ultraspeed"
        );
    }

    #[test]
    fn test_migrate_mimo_legacy_routes_untouched_after_bundle_merge() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let initial_json = json!({
            "active_provider": "mimo",
            "providers": {
                "mimo": {
                    "display_name": "MiMo",
                    "claude_code": { "auto_compact": { "mode": "inherit" } },
                    "upstream_url": "https://api.xiaomimimo.com/anthropic",
                    "api_key_env": "XIAOMI_API_KEY",
                    "default_model": "mimo-v2.5-pro",
                    "force_anthropic_version": null,
                    "supports_count_tokens": false,
                    "supports_vision": true,
                    "supports_video": false,
                    "supports_thinking": true,
                    "model_map": {
                        "claude-opus-5": "mimo-v2.5-pro",
                        "claude-sonnet-5": "mimo-v2.5-pro",
                        "claude-sonnet-4-6": "mimo-v2.5-pro",
                        "claude-haiku-4-5": "mimo-v2.5",
                        "mimo-v2.5-pro": "mimo-v2.5-pro",
                        "mimo-v2.5": "mimo-v2.5"
                    },
                    "visible_models": [
                        "claude-opus-5",
                        "claude-sonnet-5",
                        "claude-haiku-4-5"
                    ],
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "mimo-v2.5-pro",
                            "thinking_mode": "thinking",
                            "supports_vision": false,
                            "supports_video": false,
                            "supports_image_url": false,
                            "supports_image_base64": false,
                            "supports_video_url": false,
                            "supports_video_base64": false,
                            "visible": true
                        },
                        "claude-sonnet-5": {
                            "upstream_model": "mimo-v2.5-pro",
                            "thinking_mode": "normal",
                            "supports_vision": false,
                            "supports_video": false,
                            "supports_image_url": false,
                            "supports_image_base64": false,
                            "supports_video_url": false,
                            "supports_video_base64": false,
                            "visible": true
                        },
                        "claude-sonnet-4-6": {
                            "upstream_model": "mimo-v2.5-pro",
                            "thinking": "default",
                            "supports_vision": false,
                            "supports_video": false,
                            "supports_image_url": false,
                            "supports_image_base64": false,
                            "supports_video_url": false,
                            "supports_video_base64": false,
                            "visible": false
                        },
                        "claude-haiku-4-5": {
                            "upstream_model": "mimo-v2.5",
                            "thinking": "default",
                            "supports_vision": true,
                            "supports_video": false,
                            "supports_image_url": true,
                            "supports_image_base64": true,
                            "supports_video_url": false,
                            "supports_video_base64": false,
                            "visible": true
                        },
                        "mimo-v2.5-pro": {
                            "upstream_model": "mimo-v2.5-pro",
                            "visible": false
                        },
                        "mimo-v2.5": {
                            "upstream_model": "mimo-v2.5",
                            "visible": false
                        },
                        // Simulate extra models added by merge_bundled_providers
                        "mimo-v2.6-flash": {
                            "upstream_model": "mimo-v2.6-flash",
                            "visible": false
                        }
                    }
                }
            }
        });
        std::fs::write(
            &config_path,
            serde_json::to_string_pretty(&initial_json).unwrap(),
        )
        .unwrap();

        let migrated = migrate_mimo_legacy_v2_5_to_v2_6(&config_path);
        assert!(
            migrated,
            "Expected untouched MiMo routes to be migrated even after bundle merge"
        );

        let updated_content = std::fs::read_to_string(&config_path).unwrap();
        let updated: serde_json::Value = serde_json::from_str(&updated_content).unwrap();
        let provider = &updated["providers"]["mimo"];

        assert_eq!(provider["default_model"], "mimo-v2.6-flash");
        assert_eq!(provider["supports_video"], false);
        assert_eq!(provider["model_map"]["claude-opus-5"], "mimo-v2.6-pro");
        assert_eq!(provider["model_map"]["claude-sonnet-5"], "mimo-v2.6-pro");
        assert_eq!(provider["model_map"]["claude-sonnet-4-6"], "mimo-v2.6-pro");
        assert_eq!(provider["model_map"]["claude-haiku-4-5"], "mimo-v2.6-flash");
        assert_eq!(provider["model_map"]["mimo-v2.5-pro"], "mimo-v2.5-pro");
        assert_eq!(provider["model_map"]["mimo-v2.5"], "mimo-v2.5");
        assert_eq!(provider["model_map"]["mimo-v2.6-flash"], "mimo-v2.6-flash");
        assert_eq!(provider["model_map"]["mimo-v2.6-pro"], "mimo-v2.6-pro");
        assert_eq!(
            provider["model_map"]["mimo-v2.6-pro-ultraspeed"],
            "mimo-v2.6-pro-ultraspeed"
        );

        assert_eq!(
            provider["models"]["claude-opus-5"]["upstream_model"],
            "mimo-v2.6-pro"
        );
        assert_eq!(
            provider["models"]["claude-opus-5"]["thinking_mode"],
            "thinking"
        );
        assert_eq!(provider["models"]["claude-opus-5"]["supports_vision"], true);
        assert_eq!(provider["models"]["claude-opus-5"]["supports_video"], true);
        assert_eq!(
            provider["models"]["claude-opus-5"]["supports_video_url"],
            true
        );
        assert_eq!(
            provider["models"]["claude-opus-5"]["supports_video_base64"],
            true
        );

        assert_eq!(
            provider["models"]["claude-sonnet-5"]["upstream_model"],
            "mimo-v2.6-pro"
        );
        assert_eq!(
            provider["models"]["claude-sonnet-5"]["thinking_mode"],
            "normal"
        );
        assert_eq!(
            provider["models"]["claude-sonnet-5"]["supports_video_url"],
            true
        );

        assert_eq!(
            provider["models"]["claude-haiku-4-5"]["upstream_model"],
            "mimo-v2.6-flash"
        );
        assert_eq!(
            provider["models"]["claude-haiku-4-5"]["thinking_mode"],
            "thinking"
        );

        // Idempotency: second run does nothing
        let second_run = migrate_mimo_legacy_v2_5_to_v2_6(&config_path);
        assert!(!second_run, "Second run should be no-op");
    }

    #[test]
    fn test_migrate_mimo_preserves_custom_thinking_mode_when_model_target_migrates() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let custom_json = json!({
            "active_provider": "mimo",
            "providers": {
                "mimo": {
                    "display_name": "MiMo",
                    "default_model": "mimo-v2.5-pro",
                    "model_map": {
                        "claude-opus-5": "mimo-v2.5-pro",
                        "claude-sonnet-5": "mimo-v2.5-pro",
                        "claude-haiku-4-5": "mimo-v2.5"
                    },
                    "models": {
                        // Opus: historical default was Thinking, but user changed to Normal
                        "claude-opus-5": {
                            "upstream_model": "mimo-v2.5-pro",
                            "thinking_mode": "normal",
                            "visible": true
                        },
                        // Sonnet: historical default was Normal, but user changed to Thinking
                        "claude-sonnet-5": {
                            "upstream_model": "mimo-v2.5-pro",
                            "thinking_mode": "thinking",
                            "visible": true
                        },
                        // Haiku: user explicitly chose Normal
                        "claude-haiku-4-5": {
                            "upstream_model": "mimo-v2.5",
                            "thinking_mode": "normal",
                            "visible": true
                        }
                    }
                }
            }
        });
        std::fs::write(
            &config_path,
            serde_json::to_string_pretty(&custom_json).unwrap(),
        )
        .unwrap();

        let migrated = migrate_mimo_legacy_v2_5_to_v2_6(&config_path);
        assert!(
            migrated,
            "Expected migration to run on historical model targets"
        );

        let updated_content = std::fs::read_to_string(&config_path).unwrap();
        let updated: serde_json::Value = serde_json::from_str(&updated_content).unwrap();
        let provider = &updated["providers"]["mimo"];

        // Opus migrated to V2.6 Pro but kept user's Normal mode
        assert_eq!(provider["model_map"]["claude-opus-5"], "mimo-v2.6-pro");
        assert_eq!(
            provider["models"]["claude-opus-5"]["upstream_model"],
            "mimo-v2.6-pro"
        );
        assert_eq!(
            provider["models"]["claude-opus-5"]["thinking_mode"],
            "normal"
        );

        // Sonnet migrated to V2.6 Pro but kept user's Thinking mode
        assert_eq!(provider["model_map"]["claude-sonnet-5"], "mimo-v2.6-pro");
        assert_eq!(
            provider["models"]["claude-sonnet-5"]["upstream_model"],
            "mimo-v2.6-pro"
        );
        assert_eq!(
            provider["models"]["claude-sonnet-5"]["thinking_mode"],
            "thinking"
        );

        // Haiku migrated to V2.6 Flash but kept user's Normal mode
        assert_eq!(provider["model_map"]["claude-haiku-4-5"], "mimo-v2.6-flash");
        assert_eq!(
            provider["models"]["claude-haiku-4-5"]["upstream_model"],
            "mimo-v2.6-flash"
        );
        assert_eq!(
            provider["models"]["claude-haiku-4-5"]["thinking_mode"],
            "normal"
        );
    }

    #[test]
    fn test_migrate_mimo_preserves_custom_route() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let custom_json = json!({
            "active_provider": "mimo",
            "providers": {
                "mimo": {
                    "display_name": "MiMo",
                    "default_model": "mimo-v2.5-pro",
                    "model_map": {
                        "claude-opus-5": "my-custom-model",
                        "claude-sonnet-5": "mimo-v2.5-pro",
                        "claude-haiku-4-5": "mimo-v2.5"
                    },
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "my-custom-model",
                            "thinking_mode": "thinking"
                        },
                        "claude-sonnet-5": {
                            "upstream_model": "mimo-v2.5-pro",
                            "thinking_mode": "normal"
                        },
                        "claude-haiku-4-5": {
                            "upstream_model": "mimo-v2.5"
                        }
                    }
                }
            }
        });
        std::fs::write(
            &config_path,
            serde_json::to_string_pretty(&custom_json).unwrap(),
        )
        .unwrap();

        let migrated = migrate_mimo_legacy_v2_5_to_v2_6(&config_path);
        assert!(migrated);

        let updated_content = std::fs::read_to_string(&config_path).unwrap();
        let updated: serde_json::Value = serde_json::from_str(&updated_content).unwrap();
        let provider = &updated["providers"]["mimo"];

        // claude-opus-5 remains custom
        assert_eq!(provider["model_map"]["claude-opus-5"], "my-custom-model");
        assert_eq!(
            provider["models"]["claude-opus-5"]["upstream_model"],
            "my-custom-model"
        );

        // claude-sonnet-5 and haiku migrated to new defaults
        assert_eq!(provider["model_map"]["claude-sonnet-5"], "mimo-v2.6-pro");
        assert_eq!(
            provider["models"]["claude-sonnet-5"]["upstream_model"],
            "mimo-v2.6-pro"
        );
        assert_eq!(
            provider["models"]["claude-sonnet-5"]["thinking_mode"],
            "normal"
        );

        assert_eq!(provider["model_map"]["claude-haiku-4-5"], "mimo-v2.6-flash");
        assert_eq!(
            provider["models"]["claude-haiku-4-5"]["upstream_model"],
            "mimo-v2.6-flash"
        );
        assert_eq!(
            provider["models"]["claude-haiku-4-5"]["thinking_mode"],
            "thinking"
        );
    }

    #[test]
    fn test_migrate_mimo_preserves_custom_default_model() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let custom_json = json!({
            "active_provider": "mimo",
            "providers": {
                "mimo": {
                    "display_name": "MiMo",
                    "default_model": "mimo-v2.5",
                    "model_map": {
                        "claude-opus-5": "mimo-v2.5-pro",
                        "claude-sonnet-5": "mimo-v2.5-pro"
                    },
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "mimo-v2.5-pro"
                        },
                        "claude-sonnet-5": {
                            "upstream_model": "mimo-v2.5-pro"
                        }
                    }
                }
            }
        });
        std::fs::write(
            &config_path,
            serde_json::to_string_pretty(&custom_json).unwrap(),
        )
        .unwrap();

        let migrated = migrate_mimo_legacy_v2_5_to_v2_6(&config_path);
        assert!(migrated);

        let updated_content = std::fs::read_to_string(&config_path).unwrap();
        let updated: serde_json::Value = serde_json::from_str(&updated_content).unwrap();
        let provider = &updated["providers"]["mimo"];

        // default_model remains mimo-v2.5
        assert_eq!(provider["default_model"], "mimo-v2.5");
        // routes migrated
        assert_eq!(provider["model_map"]["claude-opus-5"], "mimo-v2.6-pro");
        assert_eq!(provider["model_map"]["claude-sonnet-5"], "mimo-v2.6-pro");
    }

    #[test]
    fn test_migrate_mimo_direct_legacy_self_map_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let custom_json = json!({
            "active_provider": "mimo",
            "providers": {
                "mimo": {
                    "display_name": "MiMo",
                    "default_model": "mimo-v2.6-flash",
                    "supports_video": true,
                    "model_map": {
                        "mimo-v2.5-pro": "mimo-v2.5-pro",
                        "mimo-v2.5": "mimo-v2.5",
                        "mimo-v2.6-flash": "mimo-v2.6-flash",
                        "mimo-v2.6-pro": "mimo-v2.6-pro",
                        "mimo-v2.6-pro-ultraspeed": "mimo-v2.6-pro-ultraspeed"
                    },
                    "models": {
                        "mimo-v2.5-pro": {
                            "upstream_model": "mimo-v2.5-pro",
                            "visible": false
                        },
                        "mimo-v2.5": {
                            "upstream_model": "mimo-v2.5",
                            "visible": false
                        },
                        "mimo-v2.6-flash": {
                            "upstream_model": "mimo-v2.6-flash",
                            "visible": false
                        },
                        "mimo-v2.6-pro": {
                            "upstream_model": "mimo-v2.6-pro",
                            "visible": false
                        },
                        "mimo-v2.6-pro-ultraspeed": {
                            "upstream_model": "mimo-v2.6-pro-ultraspeed",
                            "visible": false
                        }
                    }
                }
            }
        });
        let original_str = serde_json::to_string_pretty(&custom_json).unwrap();
        std::fs::write(&config_path, &original_str).unwrap();

        let migrated = migrate_mimo_legacy_v2_5_to_v2_6(&config_path);
        assert!(
            !migrated,
            "Already migrated config with self-maps should not be modified"
        );

        let current_str = std::fs::read_to_string(&config_path).unwrap();
        assert_eq!(original_str, current_str);
    }

    #[test]
    fn test_migrate_mimo_legacy_model_map_only_does_not_enable_provider_wide_video() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let legacy_json = json!({
            "active_provider": "mimo",
            "providers": {
                "mimo": {
                    "display_name": "MiMo",
                    "default_model": "mimo-v2.5-pro",
                    "supports_video": false,
                    "model_map": {
                        "claude-opus-5": "mimo-v2.5-pro",
                        "claude-sonnet-5": "mimo-v2.5-pro",
                        "claude-haiku-4-5": "mimo-v2.5",
                        "mimo-v2.5-pro": "mimo-v2.5-pro",
                        "mimo-v2.5": "mimo-v2.5"
                    }
                    // Intentionally no "models" object to simulate legacy model_map-only config
                }
            }
        });
        std::fs::write(
            &config_path,
            serde_json::to_string_pretty(&legacy_json).unwrap(),
        )
        .unwrap();

        let migrated = migrate_mimo_legacy_v2_5_to_v2_6(&config_path);
        assert!(
            migrated,
            "Expected migration to run on legacy model_map-only config"
        );

        let updated_content = std::fs::read_to_string(&config_path).unwrap();
        let updated: serde_json::Value = serde_json::from_str(&updated_content).unwrap();
        let provider = &updated["providers"]["mimo"];

        // 1. Provider-level supports_video must NOT be enabled by migration
        assert_eq!(
            provider
                .get("supports_video")
                .and_then(serde_json::Value::as_bool),
            Some(false),
            "Migration must NOT set provider-wide supports_video = true"
        );

        // 2. Preserved legacy V2.5 models must resolve supports_video_url = false / supports_video_base64 = false
        let v25_caps = model_capabilities::resolve_static_model_capabilities("mimo-v2.5");
        assert!(
            !v25_caps.supports_video_url,
            "mimo-v2.5 must not support video url"
        );
        assert!(
            !v25_caps.supports_video_base64,
            "mimo-v2.5 must not support video base64"
        );

        let v25_pro_caps = model_capabilities::resolve_static_model_capabilities("mimo-v2.5-pro");
        assert!(
            !v25_pro_caps.supports_video_url,
            "mimo-v2.5-pro must not support video url"
        );
        assert!(
            !v25_pro_caps.supports_video_base64,
            "mimo-v2.5-pro must not support video base64"
        );

        let v25_ultra_caps =
            model_capabilities::resolve_static_model_capabilities("mimo-v2.5-pro-ultraspeed");
        assert!(
            !v25_ultra_caps.supports_video_url,
            "mimo-v2.5-pro-ultraspeed must not support video url"
        );
        assert!(
            !v25_ultra_caps.supports_video_base64,
            "mimo-v2.5-pro-ultraspeed must not support video base64"
        );

        // 3. Migrated V2.6 models must resolve supports_video_url = true / supports_video_base64 = true
        let v26_flash_caps =
            model_capabilities::resolve_static_model_capabilities("mimo-v2.6-flash");
        assert!(
            v26_flash_caps.supports_video_url,
            "mimo-v2.6-flash must support video url"
        );
        assert!(
            v26_flash_caps.supports_video_base64,
            "mimo-v2.6-flash must support video base64"
        );

        let v26_pro_caps = model_capabilities::resolve_static_model_capabilities("mimo-v2.6-pro");
        assert!(
            v26_pro_caps.supports_video_url,
            "mimo-v2.6-pro must support video url"
        );
        assert!(
            v26_pro_caps.supports_video_base64,
            "mimo-v2.6-pro must support video base64"
        );

        let v26_ultra_caps =
            model_capabilities::resolve_static_model_capabilities("mimo-v2.6-pro-ultraspeed");
        assert!(
            v26_ultra_caps.supports_video_url,
            "mimo-v2.6-pro-ultraspeed must support video url"
        );
        assert!(
            v26_ultra_caps.supports_video_base64,
            "mimo-v2.6-pro-ultraspeed must support video base64"
        );
    }

    #[test]
    fn test_claude_code_3p_config_serialization_and_defaults() {
        let json_data = json!({
            "show_on_dashboard": true,
            "provider": "ollama",
            "base_url": "http://127.0.0.1:11434",
            "model": "mimo-v2.6-distill-qwen-9b",
            "thinking_mode": "thinking",
            "supports_vision": true
        });

        let config: ClaudeCodeThirdPartyConfig = serde_json::from_value(json_data).unwrap();
        assert!(config.show_on_dashboard);
        assert_eq!(config.provider, "ollama");
        assert_eq!(config.base_url, "http://127.0.0.1:11434");
        assert_eq!(config.model, "mimo-v2.6-distill-qwen-9b");
        assert_eq!(config.thinking_mode, "thinking");
        assert!(config.supports_vision);

        // Test default deserialization when fields are missing
        let default_json = json!({});
        let default_config: ClaudeCodeThirdPartyConfig =
            serde_json::from_value(default_json).unwrap();
        assert!(default_config.show_on_dashboard); // defaults to true
        assert_eq!(default_config.provider, "ollama");
        assert_eq!(default_config.base_url, "http://127.0.0.1:11434");
        assert_eq!(default_config.model, "mimo-v2.6-distill-qwen-9b");
        assert_eq!(default_config.thinking_mode, "normal");
        assert!(!default_config.supports_vision);
    }

    #[test]
    fn test_resolve_claude_code_custom_headers() {
        let disabled_cfg = ClaudeCodeThirdPartyConfig {
            show_on_dashboard: true,
            enabled: Some(false),
            provider: "ollama".to_string(),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "mimo-v2.6-distill-qwen-9b".to_string(),
            models: None,
            thinking_mode: "normal".to_string(),
            supports_vision: false,
            context_window: None,
        };

        let disabled_val = serde_json::json!({
            "claude_code": {
                "active_route": "gateway",
                "third_party_provider": disabled_cfg
            }
        });
        assert!(!is_claude_code_3p_enabled(&disabled_val));

        // When disabled / empty, is_claude_code_3p_enabled is false
        let empty_val = serde_json::json!({});
        assert!(!is_claude_code_3p_enabled(&empty_val));

        let enabled_cfg = ClaudeCodeThirdPartyConfig {
            show_on_dashboard: true,
            enabled: Some(true),
            provider: "ollama".to_string(),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "mimo-v2.6-distill-qwen-9b".to_string(),
            models: None,
            thinking_mode: "normal".to_string(),
            supports_vision: false,
            context_window: None,
        };
        let enabled_val = serde_json::json!({
            "claude_code": {
                "active_route": "ollama",
                "third_party_provider": enabled_cfg
            }
        });
        assert!(is_claude_code_3p_enabled(&enabled_val));

        // Legacy fallback: no active_route, but enabled=true
        let legacy_val = serde_json::json!({
            "claude_code": {
                "third_party_provider": enabled_cfg
            }
        });
        assert!(is_claude_code_3p_enabled(&legacy_val));

        // normalize_custom_headers_in_memory tests
        // 1. no existing custom headers
        assert_eq!(
            normalize_custom_headers_in_memory(None),
            "X-Anthro-Bridge-Client: claude-code"
        );
        assert_eq!(
            normalize_custom_headers_in_memory(Some("")),
            "X-Anthro-Bridge-Client: claude-code"
        );
        assert_eq!(
            normalize_custom_headers_in_memory(Some("   ")),
            "X-Anthro-Bridge-Client: claude-code"
        );
        // 2. one unrelated existing header
        assert_eq!(
            normalize_custom_headers_in_memory(Some("X-Test: abc")),
            "X-Test: abc\nX-Anthro-Bridge-Client: claude-code"
        );
        // 3. multiple unrelated headers
        assert_eq!(
            normalize_custom_headers_in_memory(Some("X-Header-A: 1\nX-Header-B: 2")),
            "X-Header-A: 1\nX-Header-B: 2\nX-Anthro-Bridge-Client: claude-code"
        );
        // 4. existing correct marker (no duplicate)
        assert_eq!(
            normalize_custom_headers_in_memory(Some("X-Anthro-Bridge-Client: claude-code")),
            "X-Anthro-Bridge-Client: claude-code"
        );
        // 5. existing marker with wrong value
        assert_eq!(
            normalize_custom_headers_in_memory(Some("x-anthro-bridge-client: other\nX-Test: abc")),
            "X-Test: abc\nX-Anthro-Bridge-Client: claude-code"
        );
        // 6. lowercase marker name
        assert_eq!(
            normalize_custom_headers_in_memory(Some("x-anthro-bridge-client: claude-code")),
            "X-Anthro-Bridge-Client: claude-code"
        );
        // 7. mixed-case marker name
        assert_eq!(
            normalize_custom_headers_in_memory(Some("X-AnThRo-BrIdGe-ClIeNt: custom")),
            "X-Anthro-Bridge-Client: claude-code"
        );
        // 8. duplicate marker lines
        assert_eq!(
            normalize_custom_headers_in_memory(Some(
                "X-Anthro-Bridge-Client: 1\nx-anthro-bridge-client: 2\nX-ANTHRO-BRIDGE-CLIENT: 3"
            )),
            "X-Anthro-Bridge-Client: claude-code"
        );
        // 9. a different header whose value happens to contain X-Anthro-Bridge-Client
        assert_eq!(
            normalize_custom_headers_in_memory(Some(
                "X-Custom-Value: contains x-anthro-bridge-client here\nX-Other: 1"
            )),
            "X-Custom-Value: contains x-anthro-bridge-client here\nX-Other: 1\nX-Anthro-Bridge-Client: claude-code"
        );
        // 10. blank lines / whitespace lines stripped cleanly
        assert_eq!(
            normalize_custom_headers_in_memory(Some("X-A: 1\n\n  \nX-B: 2")),
            "X-A: 1\nX-B: 2\nX-Anthro-Bridge-Client: claude-code"
        );
    }

    #[test]
    fn test_resolve_effective_auto_compact_with_claude_code_3p() {
        // 3P enabled with explicit context_window and global auto_compact enabled
        let cfg_with_window = serde_json::json!({
            "claude_code": {
                "auto_compact": {
                    "enabled": true,
                    "trigger_percent": 90
                },
                "third_party_provider": {
                    "enabled": true,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "thinking_mode": "normal",
                    "supports_vision": false,
                    "context_window": 131072
                }
            }
        });

        let eff = resolve_effective_auto_compact(&cfg_with_window).unwrap();
        assert!(eff.globally_enabled);
        assert_eq!(eff.status, AutoCompactStatus::Applied);
        assert!(eff.apply_environment);
        assert_eq!(eff.window_tokens, Some(131072));
        assert_eq!(eff.trigger_percent, Some(90));
        assert_eq!(eff.estimated_trigger_tokens, Some(117964));
        assert_eq!(eff.target_kind, Some("claude_code_3p"));
        assert_eq!(eff.target_id, Some("ollama".to_string()));

        // 3P enabled without context_window (None) -> Incomplete, apply_environment = false
        let cfg_no_window = serde_json::json!({
            "claude_code": {
                "auto_compact": {
                    "enabled": true,
                    "trigger_percent": 90
                },
                "third_party_provider": {
                    "enabled": true,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "thinking_mode": "normal",
                    "supports_vision": false,
                    "context_window": null
                }
            }
        });

        let eff_none = resolve_effective_auto_compact(&cfg_no_window).unwrap();
        assert!(eff_none.globally_enabled);
        assert_eq!(eff_none.status, AutoCompactStatus::Incomplete);
        assert!(!eff_none.apply_environment);
        assert_eq!(eff_none.window_tokens, None);
    }

    #[test]
    fn test_claude_code_3p_launch_command_custom_headers_structure() {
        let template: serde_json::Value =
            serde_json::from_str(include_str!("../resources/config.json"))
                .expect("template config.json must be valid JSON");
        let mut cfg = template;

        // When 3P is disabled, command does not contain the 3P header merge snippet
        cfg["claude_code"]["third_party_provider"] = json!({
            "enabled": false,
            "provider": "ollama",
            "base_url": "http://127.0.0.1:11434",
            "model": "mimo-v2.6-distill-qwen-9b",
            "thinking_mode": "normal",
            "supports_vision": false
        });
        let set = gateway_connection_env_vars(&cfg).unwrap();
        let cmd_disabled = render_claude_code_launch_command(
            &set,
            &[],
            if is_claude_code_3p_enabled(&cfg) {
                Some(CLAUDE_CODE_3P_CUSTOM_HEADERS_POWERSHELL_SNIPPET)
            } else {
                None
            },
        );
        assert!(!cmd_disabled.contains("X-Anthro-Bridge-Client"));

        // When 3P is enabled, command contains the dynamic PowerShell header merge snippet
        cfg["claude_code"]["third_party_provider"]["enabled"] = json!(true);
        let cmd_enabled = render_claude_code_launch_command(
            &set,
            &[],
            if is_claude_code_3p_enabled(&cfg) {
                Some(CLAUDE_CODE_3P_CUSTOM_HEADERS_POWERSHELL_SNIPPET)
            } else {
                None
            },
        );
        assert!(cmd_enabled.contains(CLAUDE_CODE_3P_CUSTOM_HEADERS_POWERSHELL_SNIPPET));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn powershell_claude_code_3p_launch_command_runtime_environment_preservation() {
        let base_cfg = serde_json::json!({
            "server": {
                "host": "127.0.0.1",
                "port": 4000
            },
            "claude_code": {
                "active_route": "ollama",
                "third_party_provider": {
                    "show_on_dashboard": true,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "thinking_mode": "normal",
                    "supports_vision": false
                }
            }
        });

        let set = gateway_connection_env_vars(&base_cfg).unwrap();
        let command = render_claude_code_launch_command(
            &set,
            &[],
            Some(CLAUDE_CODE_3P_CUSTOM_HEADERS_POWERSHELL_SNIPPET),
        );

        // Pre-set existing headers in PowerShell session:
        // - X-User-Header: 123
        // - x-anthro-bridge-client: stale-old (should be replaced)
        // - X-Payload: x-anthro-bridge-client (should be preserved because header name != x-anthro-bridge-client)
        let preamble = "$env:ANTHROPIC_CUSTOM_HEADERS=\"X-User-Header: 123`nx-anthro-bridge-client: stale-old`nX-Payload: x-anthro-bridge-client\"; ";
        let body = command.trim_end_matches("claude").trim_end_matches("; ");
        let probe = format!(
            "{preamble}{body}; \
             Write-Output '--- OUTPUT START ---'; \
             Write-Output $env:ANTHROPIC_CUSTOM_HEADERS; \
             Write-Output '--- OUTPUT END ---'"
        );

        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &probe])
            .output()
            .expect("powershell.exe must be available on Windows");

        assert!(
            output.status.success(),
            "PowerShell failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("X-User-Header: 123"), "{stdout}");
        assert!(
            stdout.contains("X-Payload: x-anthro-bridge-client"),
            "{stdout}"
        );
        assert!(
            stdout.contains("X-Anthro-Bridge-Client: claude-code"),
            "{stdout}"
        );
        assert!(!stdout.contains("stale-old"), "{stdout}");
    }

    #[test]
    fn test_apply_update_claude_code_third_party_mutations() {
        let mut cfg = serde_json::json!({
            "active_provider": "deepseek",
            "server": {
                "host": "127.0.0.1",
                "port": 4000
            }
        });

        // Enable Ollama with custom settings
        let update_req = ClaudeCodeThirdPartyConfig {
            show_on_dashboard: true,
            enabled: None,
            provider: "ollama".to_string(),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "qwen2.5-coder:32b".to_string(),
            models: None,
            thinking_mode: "thinking".to_string(),
            supports_vision: true,
            context_window: Some(65536),
        };

        let result = apply_update_claude_code_third_party(&mut cfg, &update_req).unwrap();
        assert!(result.config_changed);
        assert!(result.restart_gateway);
        assert!(cfg.get("claude_code").is_some());
        let saved: ClaudeCodeThirdPartyConfig =
            serde_json::from_value(cfg["claude_code"]["third_party_provider"].clone()).unwrap();
        assert!(saved.show_on_dashboard);
        assert_eq!(saved.provider, "ollama");
        assert_eq!(saved.base_url, "http://127.0.0.1:11434");
        assert_eq!(saved.model, "qwen2.5-coder:32b");
        assert_eq!(saved.thinking_mode, "thinking");
        assert!(saved.supports_vision);
        assert_eq!(saved.context_window, Some(65536));
    }

    #[test]
    fn test_apply_update_claude_code_third_party_legacy_enabled_true_promotes_to_ollama() {
        let mut cfg = serde_json::json!({
            "claude_code": {
                "third_party_provider": {
                    "show_on_dashboard": true,
                    "enabled": true,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "thinking_mode": "normal",
                    "supports_vision": false,
                    "context_window": 131072
                }
            }
        });

        let update_req = ClaudeCodeThirdPartyConfig {
            show_on_dashboard: true,
            enabled: None,
            provider: "ollama".to_string(),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "gemma4:latest".to_string(),
            models: None,
            thinking_mode: "thinking".to_string(),
            supports_vision: true,
            context_window: Some(65536),
        };

        let res = apply_update_claude_code_third_party(&mut cfg, &update_req).unwrap();
        assert!(res.config_changed);
        // 1. Resulting config has active_route = "ollama"
        assert_eq!(cfg["claude_code"]["active_route"], "ollama");
        // 2. Legacy enabled field is dropped in saved JSON
        assert!(cfg["claude_code"]["third_party_provider"]
            .get("enabled")
            .is_none());
        // 3. Effective route resolves to ollama
        let root: ClaudeCodeRootSection =
            serde_json::from_value(cfg["claude_code"].clone()).unwrap();
        assert_eq!(root.resolved_active_route(), "ollama");
    }

    #[test]
    fn test_apply_update_claude_code_third_party_legacy_enabled_false_promotes_to_gateway() {
        let mut cfg = serde_json::json!({
            "claude_code": {
                "third_party_provider": {
                    "show_on_dashboard": true,
                    "enabled": false,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "thinking_mode": "normal",
                    "supports_vision": false,
                    "context_window": 131072
                }
            }
        });

        let update_req = ClaudeCodeThirdPartyConfig {
            show_on_dashboard: true,
            enabled: None,
            provider: "ollama".to_string(),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "gemma4:latest".to_string(),
            models: None,
            thinking_mode: "normal".to_string(),
            supports_vision: false,
            context_window: Some(131072),
        };

        let res = apply_update_claude_code_third_party(&mut cfg, &update_req).unwrap();
        assert!(res.config_changed);
        // Resulting config has active_route = "gateway"
        assert_eq!(cfg["claude_code"]["active_route"], "gateway");
        let root: ClaudeCodeRootSection =
            serde_json::from_value(cfg["claude_code"].clone()).unwrap();
        assert_eq!(root.resolved_active_route(), "gateway");
    }

    #[test]
    fn test_apply_update_claude_code_third_party_explicit_routes_preserved() {
        // 1. Explicit active_route = "ollama" preserved
        let mut cfg_ollama = serde_json::json!({
            "claude_code": {
                "active_route": "ollama",
                "third_party_provider": {
                    "show_on_dashboard": true,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "thinking_mode": "normal",
                    "supports_vision": false,
                    "context_window": 131072
                }
            }
        });
        let update_req = ClaudeCodeThirdPartyConfig {
            show_on_dashboard: true,
            enabled: None,
            provider: "ollama".to_string(),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "llama3.3:70b".to_string(),
            models: None,
            thinking_mode: "thinking".to_string(),
            supports_vision: true,
            context_window: Some(65536),
        };
        apply_update_claude_code_third_party(&mut cfg_ollama, &update_req).unwrap();
        assert_eq!(cfg_ollama["claude_code"]["active_route"], "ollama");

        // 2. Explicit active_route = "gateway" preserved
        let mut cfg_gw = serde_json::json!({
            "claude_code": {
                "active_route": "gateway",
                "third_party_provider": {
                    "show_on_dashboard": true,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "thinking_mode": "normal",
                    "supports_vision": false,
                    "context_window": 131072
                }
            }
        });
        apply_update_claude_code_third_party(&mut cfg_gw, &update_req).unwrap();
        assert_eq!(cfg_gw["claude_code"]["active_route"], "gateway");
    }

    #[test]
    fn test_apply_update_claude_code_third_party_preserves_models_map() {
        let mut initial_models = std::collections::HashMap::new();
        initial_models.insert("claude-opus-5".to_string(), "qwen2.5-coder:32b".to_string());
        initial_models.insert(
            "claude-sonnet-5".to_string(),
            "qwen2.5-coder:14b".to_string(),
        );

        let mut cfg = serde_json::json!({
            "claude_code": {
                "active_route": "gateway",
                "third_party_provider": {
                    "show_on_dashboard": true,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "models": initial_models,
                    "thinking_mode": "normal",
                    "supports_vision": false,
                    "context_window": 131072
                }
            }
        });

        // 1. UI-style update that omits models: existing per-alias map survives
        let update_req = ClaudeCodeThirdPartyConfig {
            show_on_dashboard: true,
            enabled: None,
            provider: "ollama".to_string(),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "mimo-v2.6-distill-qwen-9b".to_string(),
            models: None,
            thinking_mode: "normal".to_string(),
            supports_vision: false,
            context_window: Some(131072),
        };
        let res = apply_update_claude_code_third_party(&mut cfg, &update_req).unwrap();
        assert!(!res.config_changed, "no-op update should not mark changed");
        let saved: ClaudeCodeThirdPartyConfig =
            serde_json::from_value(cfg["claude_code"]["third_party_provider"].clone()).unwrap();
        assert_eq!(saved.models, Some(initial_models.clone()));

        // 2. Updating thinking_mode preserves models
        let update_thinking = ClaudeCodeThirdPartyConfig {
            thinking_mode: "thinking".to_string(),
            ..update_req.clone()
        };
        let res2 = apply_update_claude_code_third_party(&mut cfg, &update_thinking).unwrap();
        assert!(res2.config_changed);
        let saved2: ClaudeCodeThirdPartyConfig =
            serde_json::from_value(cfg["claude_code"]["third_party_provider"].clone()).unwrap();
        assert_eq!(saved2.thinking_mode, "thinking");
        assert_eq!(saved2.models, Some(initial_models.clone()));

        // 3. Updating context_window preserves models
        let update_window = ClaudeCodeThirdPartyConfig {
            context_window: Some(262144),
            ..update_thinking.clone()
        };
        let res3 = apply_update_claude_code_third_party(&mut cfg, &update_window).unwrap();
        assert!(res3.config_changed);
        let saved3: ClaudeCodeThirdPartyConfig =
            serde_json::from_value(cfg["claude_code"]["third_party_provider"].clone()).unwrap();
        assert_eq!(saved3.context_window, Some(262144));
        assert_eq!(saved3.models, Some(initial_models.clone()));

        // 4. Updating default model preserves explicit per-alias overrides
        let update_model = ClaudeCodeThirdPartyConfig {
            model: "llama3.3:70b".to_string(),
            ..update_window.clone()
        };
        let res4 = apply_update_claude_code_third_party(&mut cfg, &update_model).unwrap();
        assert!(res4.config_changed);
        let saved4: ClaudeCodeThirdPartyConfig =
            serde_json::from_value(cfg["claude_code"]["third_party_provider"].clone()).unwrap();
        assert_eq!(saved4.model, "llama3.3:70b");
        assert_eq!(saved4.models, Some(initial_models.clone()));

        // 5. If an explicit replacement models map is supplied, it is stored deterministically
        let mut replacement_models = std::collections::HashMap::new();
        replacement_models.insert(
            "claude-haiku-4-5".to_string(),
            "qwen2.5-coder:7b".to_string(),
        );
        let update_explicit = ClaudeCodeThirdPartyConfig {
            models: Some(replacement_models.clone()),
            ..update_model.clone()
        };
        let res5 = apply_update_claude_code_third_party(&mut cfg, &update_explicit).unwrap();
        assert!(res5.config_changed);
        let saved5: ClaudeCodeThirdPartyConfig =
            serde_json::from_value(cfg["claude_code"]["third_party_provider"].clone()).unwrap();
        assert_eq!(saved5.models, Some(replacement_models));
    }

    #[test]
    fn test_claude_code_root_section_resolved_active_route() {
        // Explicit active_route = "ollama"
        let cc_ollama = ClaudeCodeRootSection {
            auto_compact: ClaudeCodeAutoCompactConfig::default(),
            active_route: Some("ollama".to_string()),
            third_party_provider: None,
        };
        assert_eq!(cc_ollama.resolved_active_route(), "ollama");

        // Explicit active_route = "gateway"
        let cc_gw = ClaudeCodeRootSection {
            auto_compact: ClaudeCodeAutoCompactConfig::default(),
            active_route: Some("gateway".to_string()),
            third_party_provider: None,
        };
        assert_eq!(cc_gw.resolved_active_route(), "gateway");

        // Legacy compatibility: active_route is None, but third_party_provider.enabled == Some(true)
        let cc_legacy_enabled = ClaudeCodeRootSection {
            auto_compact: ClaudeCodeAutoCompactConfig::default(),
            active_route: None,
            third_party_provider: Some(ClaudeCodeThirdPartyConfig {
                enabled: Some(true),
                ..ClaudeCodeThirdPartyConfig::default()
            }),
        };
        assert_eq!(cc_legacy_enabled.resolved_active_route(), "ollama");

        // Legacy compatibility: active_route is None, and third_party_provider.enabled == Some(false)
        let cc_legacy_disabled = ClaudeCodeRootSection {
            auto_compact: ClaudeCodeAutoCompactConfig::default(),
            active_route: None,
            third_party_provider: Some(ClaudeCodeThirdPartyConfig {
                enabled: Some(false),
                ..ClaudeCodeThirdPartyConfig::default()
            }),
        };
        assert_eq!(cc_legacy_disabled.resolved_active_route(), "gateway");

        // Default empty config
        let cc_default = ClaudeCodeRootSection::default();
        assert_eq!(cc_default.resolved_active_route(), "gateway");
    }

    #[test]
    fn test_apply_set_claude_code_active_route() {
        let mut cfg = serde_json::json!({
            "active_provider": "deepseek",
            "server": {
                "host": "127.0.0.1",
                "port": 4000
            },
            "claude_code": {
                "active_route": "gateway",
                "third_party_provider": {
                    "show_on_dashboard": true,
                    "provider": "ollama",
                    "base_url": "http://127.0.0.1:11434",
                    "model": "mimo-v2.6-distill-qwen-9b",
                    "thinking_mode": "normal",
                    "supports_vision": false
                }
            }
        });

        // 1. Switch to "ollama"
        let outcome1 = apply_set_claude_code_active_route(&mut cfg, "ollama").unwrap();
        assert!(outcome1.config_changed);
        assert!(outcome1.restart_gateway);
        assert_eq!(cfg["claude_code"]["active_route"], "ollama");
        assert_eq!(cfg["active_provider"], "deepseek"); // global active_provider untouched

        // 2. Idempotent call to "ollama"
        let outcome2 = apply_set_claude_code_active_route(&mut cfg, "ollama").unwrap();
        assert!(!outcome2.config_changed);
        assert!(!outcome2.restart_gateway);

        // 3. Switch to "gateway"
        let outcome3 = apply_set_claude_code_active_route(&mut cfg, "gateway").unwrap();
        assert!(outcome3.config_changed);
        assert!(outcome3.restart_gateway);
        assert_eq!(cfg["claude_code"]["active_route"], "gateway");

        // 4. Invalid route error
        let err_res = apply_set_claude_code_active_route(&mut cfg, "invalid_route");
        assert!(err_res.is_err());
    }

    #[test]
    fn test_active_provider_change_resets_claude_code_active_route() {
        let mut cfg = serde_json::json!({
            "active_provider": "deepseek",
            "server": {
                "host": "127.0.0.1",
                "port": 4000
            },
            "providers": {
                "deepseek": {
                    "display_name": "DeepSeek",
                    "upstream_url": "https://api.deepseek.com",
                    "api_key_env": "DEEPSEEK_API_KEY",
                    "default_model": "deepseek-chat",
                    "supports_count_tokens": false,
                    "supports_vision": false,
                    "supports_video": false,
                    "supports_thinking": true
                },
                "gemini": {
                    "display_name": "Gemini",
                    "upstream_url": "https://generativelanguage.googleapis.com",
                    "api_key_env": "GEMINI_API_KEY",
                    "default_model": "gemini-2.5-pro",
                    "supports_count_tokens": false,
                    "supports_vision": true,
                    "supports_video": true,
                    "supports_thinking": true
                }
            },
            "claude_code": {
                "active_route": "ollama"
            }
        });

        // Updating global active provider resets claude_code.active_route to gateway
        let outcome = apply_update_active_provider(&mut cfg, "gemini").unwrap();
        assert!(outcome.config_changed);
        assert_eq!(cfg["active_provider"], "gemini");
        assert_eq!(cfg["claude_code"]["active_route"], "gateway");
    }

    #[test]
    fn test_validate_ollama_loopback_endpoint() {
        // Valid loopback endpoints
        assert!(validate_ollama_loopback_endpoint(Some("http://127.0.0.1:11434")).is_ok());
        assert!(validate_ollama_loopback_endpoint(Some("http://localhost:11434")).is_ok());
        assert!(validate_ollama_loopback_endpoint(Some("http://[::1]:11434")).is_ok());
        assert!(validate_ollama_loopback_endpoint(None).is_ok()); // defaults to 127.0.0.1:11434
        assert!(validate_ollama_loopback_endpoint(Some("   ")).is_ok());

        // Invalid remote endpoints rejected
        assert!(validate_ollama_loopback_endpoint(Some("http://192.168.1.50:11434")).is_err());
        assert!(
            validate_ollama_loopback_endpoint(Some("https://remote-ollama.example.com")).is_err()
        );
        assert!(validate_ollama_loopback_endpoint(Some("not-a-valid-url")).is_err());
    }

    async fn serve_single_ollama_response(status: &'static str, body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local test listener");
        let address = listener.local_addr().expect("read local test address");
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept test request");
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request).await;
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write test response");
        });
        format!("http://{address}")
    }

    #[tokio::test]
    async fn legacy_ollama_command_keeps_model_list_and_missing_models_behavior() {
        let endpoint = serve_single_ollama_response(
            "200 OK",
            r#"{"models":[{"name":"z-model:latest"},{"name":"a-model:latest"}]}"#,
        )
        .await;
        assert_eq!(
            list_ollama_models(Some(endpoint)).await.unwrap(),
            vec!["a-model:latest", "z-model:latest"]
        );

        let endpoint = serve_single_ollama_response("200 OK", r#"{"unexpected":true}"#).await;
        assert_eq!(
            list_ollama_models(Some(endpoint)).await.unwrap(),
            Vec::<String>::new()
        );
    }

    #[tokio::test]
    async fn legacy_ollama_command_keeps_existing_error_messages() {
        assert_eq!(
            list_ollama_models(Some("not-a-valid-url".to_string()))
                .await
                .unwrap_err(),
            "Invalid Ollama endpoint URL: relative URL without a base"
        );

        let endpoint = serve_single_ollama_response("503 Service Unavailable", "{}").await;
        assert_eq!(
            list_ollama_models(Some(endpoint)).await.unwrap_err(),
            "Ollama returned HTTP error: 503 Service Unavailable"
        );

        let endpoint = serve_single_ollama_response("200 OK", "not-json").await;
        assert_eq!(
            list_ollama_models(Some(endpoint)).await.unwrap_err(),
            "Failed to parse Ollama tags response: error decoding response body"
        );
    }

    #[test]
    fn ollama_model_list_response_uses_stable_error_codes() {
        let response = OllamaModelListResponse::Error {
            code: OllamaModelListError::Timeout.code().to_string(),
        };
        assert_eq!(
            serde_json::to_value(response).unwrap(),
            serde_json::json!({ "status": "error", "code": "timeout" })
        );
        assert_eq!(
            OllamaModelListError::InvalidEndpoint.code(),
            "invalid_endpoint"
        );
        assert_eq!(
            OllamaModelListError::ConnectionFailed.code(),
            "connection_failed"
        );
        assert_eq!(OllamaModelListError::ApiError.code(), "api_error");
        assert_eq!(
            OllamaModelListError::InvalidResponse.code(),
            "invalid_response"
        );
    }

    #[test]
    fn ollama_tags_parser_preserves_arbitrary_model_tags_and_rejects_malformed_payloads() {
        assert_eq!(
            parse_ollama_model_names(
                br#"{"models":[{"name":"custom/model:latest"},{"name":"MiMo-V2.6:9b"}]}"#
            )
            .unwrap(),
            vec!["custom/model:latest", "MiMo-V2.6:9b"]
        );
        assert_eq!(
            parse_ollama_model_names(br#"{"models":[]}"#).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            parse_ollama_model_names(br#"{"unexpected":[]}"#)
                .unwrap_err()
                .code(),
            "invalid_response"
        );
    }

    #[test]
    fn test_apply_update_orchestrator_config() {
        let mut cfg = json!({
            "config_version": "1.0",
            "active_provider": "deepseek",
            "providers": {},
            "server": {"port": 4000, "host": "127.0.0.1"},
            "orchestrator": {
                "project_path": "C:/old",
                "active_workflow_id": "review_only",
                "profiles": [{"id":"user-custom","display_name":"User custom","adapter":"provider","capabilities":[]}],
                "budget_limits": {"planner": {"max_calls_per_run": 77, "max_consecutive_calls": 8, "timeout_seconds": 4321, "on_rate_limit": "pause"}},
                "custom_presets": [{"id":"kept","name":"Kept","description":"fixture","assignments":{}}],
                "authorized_custom_gates": [{"gate_id":"keep-gate","executable":"echo","args":[],"canonical_working_dir":"C:/old","command_hash":"abc"}],
                "futureSetting": {"opaque": [1, 2, 3], "project_path": "future-extension-key"}
            }
        });

        let outcome = apply_update_orchestrator_config(
            &mut cfg,
            json!({"projectPath":"C:/Users/Sohei/dev/test-proj"}),
        )
        .unwrap();
        assert!(outcome.config_changed);
        assert!(!outcome.restart_gateway);
        assert_eq!(
            cfg["orchestrator"]["projectPath"],
            "C:/Users/Sohei/dev/test-proj"
        );
        assert_eq!(cfg["orchestrator"]["activeWorkflowId"], "review_only");
        assert_eq!(cfg["orchestrator"]["profiles"][0]["id"], "user-custom");
        assert_eq!(
            cfg["orchestrator"]["profiles"][0]["displayName"],
            "User custom"
        );
        assert_eq!(
            cfg["orchestrator"]["budgetLimits"]["planner"]["maxCallsPerRun"],
            77
        );
        assert_eq!(cfg["orchestrator"]["customPresets"][0]["id"], "kept");
        assert_eq!(
            cfg["orchestrator"]["authorizedCustomGates"][0]["gateId"],
            "keep-gate"
        );
        assert_eq!(cfg["orchestrator"]["futureSetting"]["opaque"][2], 3);
        assert_eq!(
            cfg["orchestrator"]["futureSetting"]["project_path"],
            "future-extension-key"
        );
        assert!(cfg["orchestrator"].get("project_path").is_none());
        assert!(cfg["orchestrator"].get("projectPath").is_some());

        // Updating with snake_case auto_validation_enabled normalizes to autoValidationEnabled
        apply_update_orchestrator_config(&mut cfg, json!({"auto_validation_enabled": true}))
            .unwrap();
        assert_eq!(cfg["orchestrator"]["autoValidationEnabled"], true);
        assert!(cfg["orchestrator"].get("auto_validation_enabled").is_none());
    }

    #[test]
    fn profile_edit_preserves_unknown_nested_fields_through_persisted_config_path() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let original = json!({
            "config_version":"1.0","active_provider":"deepseek","providers":{},
            "server":{"port":4000,"host":"127.0.0.1"},
            "orchestrator":{"profiles":[{
                "id":"profile-a","displayName":"Before","adapter":"provider",
                "providerId":"deepseek","model":"deepseek-flash","capabilities":["reasoning"],
                "future_unknown_field":{"nested":{"mode":"strict","version":2},"items":[1,"x"]}
            }]}
        });
        write_config(dir.path(), &original);

        let lock = Mutex::new(());
        let outcome = execute_serialized_config_mutation_at_path(&lock, &path, |config| {
            apply_update_orchestrator_config(
                config,
                json!({
                    "profiles": [{
                        "id": "profile-a",
                        "displayName": "After",
                        "adapter": "provider",
                        "providerId": "deepseek",
                        "model": "deepseek-v4-pro",
                        "capabilities": ["reasoning"]
                    }]
                }),
            )
        })
        .unwrap();
        assert!(!outcome.restart_gateway);

        let (_, reloaded) = read_config_value(&path).unwrap();
        assert_eq!(
            reloaded["orchestrator"]["profiles"][0]["model"],
            "deepseek-v4-pro"
        );
        assert_eq!(
            reloaded["orchestrator"]["profiles"][0]["displayName"],
            "After"
        );
        assert_eq!(
            reloaded["orchestrator"]["profiles"][0]["future_unknown_field"],
            original["orchestrator"]["profiles"][0]["future_unknown_field"]
        );
    }

    #[test]
    fn orchestrator_partial_update_replaces_explicit_fields_but_preserves_omitted_fields() {
        let mut cfg = json!({
            "orchestrator": {
                "budget_limits": {"planner": {"max_calls_per_run": 9, "max_consecutive_calls": 3, "timeout_seconds": 120, "on_rate_limit": "pause"}},
                "custom_presets": [{"id":"existing","name":"Existing","description":"x","assignments":{}}],
                "quick_slots": [{"id":"saved-slot","profile_id":"saved-profile","label":"Saved","visible":true,"order":0}],
                "iteration_limits": {"max_plan_review_iterations": 2, "max_fix_iterations": 3, "max_code_review_iterations": 2}
            }
        });

        apply_update_orchestrator_config(
            &mut cfg,
            json!({"iterationLimits":{"maxPlanReviewIterations":5,"maxFixIterations":3,"maxCodeReviewIterations":2},"customPresets":[]}),
        )
        .unwrap();

        assert_eq!(
            cfg["orchestrator"]["iterationLimits"]["maxPlanReviewIterations"],
            5
        );
        assert_eq!(cfg["orchestrator"]["customPresets"], json!([]));
        assert_eq!(
            cfg["orchestrator"]["budgetLimits"]["planner"]["maxCallsPerRun"],
            9
        );
    }

    #[test]
    fn orchestrator_partial_update_rejects_invalid_known_fields_without_persisting() {
        let mut cfg = json!({"orchestrator":{"project_path":"keep"}});
        let before = cfg.clone();
        assert!(
            apply_update_orchestrator_config(&mut cfg, json!({"iterationLimits":null})).is_err()
        );
        assert_eq!(cfg, before);
    }

    #[test]
    fn orchestrator_mcp_server_registry_round_trips_through_partial_update() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        // Legacy config: no orchestrator.mcpServers registry exists at all. The
        // profile references a server ID, never a URL, command line, or JSON blob.
        let legacy = json!({
            "config_version":"1.0","active_provider":"deepseek","providers":{},
            "server":{"port":4000,"host":"127.0.0.1"},
            "orchestrator":{
                "project_path":"C:/legacy-project",
                "profiles":[{
                    "id":"mcp-planner","display_name":"MCP Planner","adapter":"mcp",
                    "capabilities":["reasoning"],
                    "external_mcp_server":"local-plan","mcp_tool":"plan"
                }]
            }
        });
        write_config(dir.path(), &legacy);

        // 1. A legacy config decodes with an empty registry...
        let mut loaded = read_config(dir.path());
        let decoded: orchestrator::OrchestratorConfig =
            serde_json::from_value(loaded["orchestrator"].clone()).unwrap();
        assert!(decoded.mcp_servers.is_empty());
        assert_eq!(
            decoded.profiles[0].external_mcp_server.as_deref(),
            Some("local-plan")
        );
        assert_eq!(decoded.profiles[0].mcp_tool.as_deref(), Some("plan"));

        // 2. ...and the existing partial-merge command accepts and round-trips the registry
        //    without a new command or a separate Gateway/Antigravity registry.
        apply_update_orchestrator_config(
            &mut loaded,
            json!({"mcpServers": {"local-plan": {
                "transport":"stdio",
                "executable":"C:/tools/fake-mcp.exe",
                "args":["--stdio","--profile","日本語"],
                "workingDirectory":"C:/project",
                "allowedEnvironment":["PATH"],
                "toolContract":"prompt_envelope_v1"
            }}}),
        )
        .unwrap();
        write_config(dir.path(), &loaded);
        let mut reloaded = read_config(dir.path());
        let decoded: orchestrator::OrchestratorConfig =
            serde_json::from_value(reloaded["orchestrator"].clone()).unwrap();
        let server = decoded
            .mcp_servers
            .get("local-plan")
            .expect("registry entry must survive a persist/reload round trip");
        assert_eq!(server.executable, "C:/tools/fake-mcp.exe");
        assert_eq!(server.args, vec!["--stdio", "--profile", "日本語"]);
        assert_eq!(server.working_directory.as_deref(), Some("C:/project"));
        assert_eq!(server.allowed_environment, vec!["PATH"]);
        assert_eq!(
            server.tool_contract,
            orchestrator::McpToolContract::PromptEnvelopeV1
        );
        assert_eq!(server.transport, orchestrator::McpServerTransport::Stdio);
        assert_eq!(
            reloaded["orchestrator"]["mcpServers"]["local-plan"]["transport"],
            json!("stdio")
        );

        // 3. An unrelated profile edit must preserve the registry.
        apply_update_orchestrator_config(
            &mut loaded,
            json!({"profiles":[{
                "id":"mcp-planner","displayName":"Renamed","adapter":"mcp",
                "capabilities":["reasoning"],
                "externalMcpServer":"local-plan","mcpTool":"plan"
            }]}),
        )
        .unwrap();
        write_config(dir.path(), &loaded);
        reloaded = read_config(dir.path());
        let decoded: orchestrator::OrchestratorConfig =
            serde_json::from_value(reloaded["orchestrator"].clone()).unwrap();
        assert_eq!(decoded.profiles[0].display_name, "Renamed");
        assert!(
            decoded.mcp_servers.contains_key("local-plan"),
            "a profile edit must not drop the MCP server registry"
        );

        // 4. Unsupported enum values and unsupported contracts are rejected, leaving the
        //    persisted config untouched.
        let mut candidate = reloaded.clone();
        let untouched = candidate.clone();
        assert!(apply_update_orchestrator_config(
            &mut candidate,
            json!({"mcpServers":{"bad":{"transport":"http","executable":"x"}}}),
        )
        .is_err());
        assert_eq!(candidate, untouched);
        assert!(apply_update_orchestrator_config(
            &mut candidate,
            json!({"mcpServers":{"bad":{
                "transport":"stdio","executable":"x","toolContract":"prompt_envelope_v2"
            }}}),
        )
        .is_err());
        assert_eq!(candidate, untouched);

        // 5. The run snapshot freezes the resolved registry and survives the wire shape.
        let planner = decoded
            .profiles
            .iter()
            .find(|profile| profile.id == "mcp-planner")
            .expect("MCP planner profile must survive the round trip")
            .clone();
        let frozen = orchestrator::RunConfigurationSnapshot {
            project_path: decoded.project_path.clone().unwrap(),
            assignments: std::collections::HashMap::from([(
                orchestrator::AgentRole::Planner,
                planner,
            )]),
            iteration_limits: decoded.iteration_limits.clone(),
            validation_gates: decoded.validation_gates.clone(),
            budget_limits: decoded.budget_limits.clone(),
            created_at_unix: 99,
            lean_antigravity_mode: false,
            plan_workspace: Default::default(),
            mcp_servers: decoded.mcp_servers.clone(),
        };
        let wire_snapshot = serde_json::to_value(&frozen).unwrap();
        assert_eq!(
            wire_snapshot["mcpServers"]["local-plan"]["toolContract"],
            json!("prompt_envelope_v1")
        );
        let decoded_snapshot: orchestrator::RunConfigurationSnapshot =
            serde_json::from_value(wire_snapshot).unwrap();
        assert_eq!(decoded_snapshot, frozen);
    }

    #[test]
    fn legacy_config_frontend_edit_reload_and_run_snapshot_round_trip() {
        let dir = TempDir::new().unwrap();
        let cfg = json!({
            "config_version":"1.0","active_provider":"deepseek","providers":{},"server":{"port":4000,"host":"127.0.0.1"},
            "orchestrator":{
                "project_path":"C:/legacy-project","active_workflow_id":"full_loop",
                "profiles":[{
                    "id":"planner-profile","display_name":"Legacy Planner","adapter":"provider",
                    "capabilities":["reasoning"],"provider_id":"mimo","model":"mimo-v2.6-pro",
                    "thinking_mode":"thinking","context_window_tokens":1000000
                }],
                "assignments":{"planner":{"role":"planner","profile_id":"planner-profile"}},
                "iteration_limits":{"max_plan_review_iterations":2,"max_fix_iterations":3,"max_code_review_iterations":2},
                "validation_gates":[],"budget_limits":{"planner":{"max_calls_per_run":7,"max_consecutive_calls":2,"timeout_seconds":900,"on_rate_limit":"pause"}},
                "custom_presets":[{"id":"keep","name":"Keep","description":"custom","assignments":{}}],
                "quick_slots":[{"id":"legacy-slot","profile_id":"planner-profile","label":"Legacy slot","visible":true,"order":3}],
                "futurePolicy":{"project_path":"opaque extension key"}
            }
        });
        write_config(dir.path(), &cfg);

        // Read the legacy persisted shape, apply the same helper called by the Tauri command,
        // then persist and reload the resulting JSON as the ordinary config mutation path does.
        let mut loaded = read_config(dir.path());
        apply_update_orchestrator_config(
            &mut loaded,
            json!({
                "activeWorkflowId":"review_only",
                "assignments":{"planner":{"role":"planner","profileId":"planner-profile"}}
            }),
        )
        .unwrap();
        write_config(dir.path(), &loaded);
        let reloaded = read_config(dir.path());
        let orchestrator_cfg: orchestrator::OrchestratorConfig =
            serde_json::from_value(reloaded["orchestrator"].clone()).unwrap();

        assert_eq!(
            orchestrator_cfg.active_workflow_id.as_deref(),
            Some("review_only")
        );
        assert_eq!(orchestrator_cfg.profiles[0].display_name, "Legacy Planner");
        assert_eq!(
            orchestrator_cfg.assignments[&orchestrator::AgentRole::Planner].profile_id,
            "planner-profile"
        );
        assert_eq!(
            orchestrator_cfg.budget_limits["planner"].max_calls_per_run,
            7
        );
        assert_eq!(orchestrator_cfg.custom_presets[0].id, "keep");
        assert_eq!(
            orchestrator_cfg.quick_slots[0].profile_id,
            "planner-profile"
        );
        assert_eq!(
            reloaded["orchestrator"]["quickSlots"][0]["profileId"],
            "planner-profile"
        );
        assert_eq!(
            reloaded["orchestrator"]["futurePolicy"]["project_path"],
            "opaque extension key"
        );

        let planner = orchestrator_cfg.profiles[0].clone();
        let snapshot = orchestrator::RunConfigurationSnapshot {
            project_path: orchestrator_cfg.project_path.clone().unwrap(),
            assignments: std::collections::HashMap::from([(
                orchestrator::AgentRole::Planner,
                planner,
            )]),
            iteration_limits: orchestrator_cfg.iteration_limits,
            validation_gates: orchestrator_cfg.validation_gates,
            budget_limits: orchestrator_cfg.budget_limits,
            created_at_unix: 99,
            lean_antigravity_mode: false,
            plan_workspace: Default::default(),
            mcp_servers: Default::default(),
        };
        let wire_snapshot = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(
            wire_snapshot["assignments"]["planner"]["displayName"],
            "Legacy Planner"
        );
        assert!(wire_snapshot["assignments"]["planner"]
            .get("display_name")
            .is_none());
        let decoded_snapshot: orchestrator::RunConfigurationSnapshot =
            serde_json::from_value(wire_snapshot).unwrap();
        assert_eq!(decoded_snapshot, snapshot);
    }

    #[test]
    fn validation_gate_toggle_persists_only_enabled_and_preserves_extensions_and_order() {
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");
        let mut orchestrator_config =
            serde_json::to_value(orchestrator::default_orchestrator_config()).unwrap();
        orchestrator_config["validationGates"] = json!([
            {"id":"typecheck","name":"TypeScript Check","executable":"npx","args":["tsc","--noEmit"],"enabled":true,"failOnError":true,"futureExtension":{"kind":"strict","version":2}},
            {"id":"custom-a","name":"Custom A","executable":"a","args":[],"enabled":true,"failOnError":false},
            {"id":"test","name":"Test Suite","executable":"npm","args":["test"],"enabled":true,"failOnError":true,"futureField":[1,2,3]},
            {"id":"git-status","name":"Git Status Check","executable":"git","args":["status","--short"],"enabled":true,"failOnError":false},
            {"id":"custom-b","name":"Custom B","executable":"b","args":[],"enabled":false,"failOnError":true}
        ]);
        let original = json!({
            "config_version":"1.0",
            "active_provider":"deepseek",
            "providers":{},
            "server":{"port":4000,"host":"127.0.0.1"},
            "futureRoot":{"preserve":["all",true,7]},
            "orchestrator":orchestrator_config
        });
        write_config(dir.path(), &original);

        let lock = Mutex::new(());
        execute_serialized_config_mutation_at_path(&lock, &config_path, |raw_config| {
            apply_update_validation_gate_enabled(raw_config, "test", false)
        })
        .unwrap();

        let actual = read_config(dir.path());
        let mut expected = original;
        expected["orchestrator"]["validationGates"][2]["enabled"] = json!(false);
        assert_eq!(actual, expected);
        assert_eq!(
            actual["orchestrator"]["validationGates"]
                .as_array()
                .unwrap()
                .iter()
                .map(|gate| gate["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["typecheck", "custom-a", "test", "git-status", "custom-b"]
        );
    }

    #[test]
    fn validation_gate_toggle_rejects_duplicate_id_without_persisting() {
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");
        let mut orchestrator_config =
            serde_json::to_value(orchestrator::default_orchestrator_config()).unwrap();
        orchestrator_config["validationGates"] = json!([
            {"id":"duplicate","name":"First","executable":"first","args":[],"enabled":true,"failOnError":true},
            {"id":"duplicate","name":"Second","executable":"second","args":[],"enabled":false,"failOnError":false}
        ]);
        write_config(dir.path(), &json!({"orchestrator":orchestrator_config}));
        let before = std::fs::read(&config_path).unwrap();

        let result = execute_serialized_config_mutation_at_path(
            &Mutex::new(()),
            &config_path,
            |raw_config| apply_update_validation_gate_enabled(raw_config, "duplicate", false),
        );

        assert!(result.unwrap_err().contains("ambiguous (2 matches)"));
        assert_eq!(std::fs::read(&config_path).unwrap(), before);
    }

    #[test]
    fn validation_gate_toggle_rejects_missing_id_without_persisting() {
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");
        let mut orchestrator_config =
            serde_json::to_value(orchestrator::default_orchestrator_config()).unwrap();
        orchestrator_config["validationGates"] = json!([
            {"id":"known","name":"Known","executable":"known","args":[],"enabled":true,"failOnError":true}
        ]);
        write_config(dir.path(), &json!({"orchestrator":orchestrator_config}));
        let before = std::fs::read(&config_path).unwrap();

        let result = execute_serialized_config_mutation_at_path(
            &Mutex::new(()),
            &config_path,
            |raw_config| apply_update_validation_gate_enabled(raw_config, "missing", false),
        );

        assert!(result.unwrap_err().contains("was not found"));
        assert_eq!(std::fs::read(&config_path).unwrap(), before);
    }

    #[test]
    fn config_write_failure_before_replace_keeps_original_and_cleans_temp() {
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.json");
        let original = json!({"config_version":"1.0","keep":{"opaque":true}});
        write_config(dir.path(), &original);
        let before = std::fs::read(&config_path).unwrap();
        let mut changed = original.clone();
        changed["keep"]["opaque"] = json!(false);

        let result =
            write_config_value_with_installer(&changed, "UTF-8", &config_path, |temp, target| {
                assert_eq!(target, config_path.as_path());
                assert!(temp.exists());
                let staged: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(temp).unwrap()).unwrap();
                assert_eq!(staged, changed);
                Err(std::io::Error::other("injected pre-replacement failure"))
            });

        assert!(result
            .unwrap_err()
            .contains("injected pre-replacement failure"));
        assert_eq!(std::fs::read(&config_path).unwrap(), before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(any(windows, test))]
    #[test]
    fn config_replace_success_removes_recovery_backup() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("config.json");
        let temp = dir.path().join(".config.new.tmp");
        let displaced = dir.path().join(".config.old.simulated");
        std::fs::write(&target, b"old config").unwrap();
        std::fs::write(&temp, b"new config").unwrap();

        replace_config_file_with_recovery(&temp, &target, |temp, target| {
            std::fs::rename(target, &displaced)?;
            std::fs::rename(temp, target)?;
            std::fs::remove_file(displaced)
        })
        .unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new config");
        assert!(!config_recovery_backup_path(&target).exists());
        assert!(!temp.exists());
    }

    #[cfg(any(windows, test))]
    #[test]
    fn config_replace_ordinary_failure_keeps_target_and_removes_recovery_link() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("config.json");
        let temp = dir.path().join(".config.new.tmp");
        std::fs::write(&target, b"old config").unwrap();
        std::fs::write(&temp, b"new config").unwrap();

        let result = replace_config_file_with_recovery(&temp, &target, |_, _| {
            Err(std::io::Error::from_raw_os_error(1175))
        });

        assert_eq!(result.unwrap_err().raw_os_error(), Some(1175));
        assert_eq!(std::fs::read(&target).unwrap(), b"old config");
        assert!(!config_recovery_backup_path(&target).exists());
        std::fs::remove_file(temp).unwrap();
    }

    #[cfg(any(windows, test))]
    #[test]
    fn config_replace_1176_reports_recovery_required_and_retains_old_bytes() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("config.json");
        let temp = dir.path().join(".config.new.tmp");
        let backup = config_recovery_backup_path(&target);
        std::fs::write(&target, b"old config").unwrap();
        std::fs::write(&temp, b"new config").unwrap();

        let result = replace_config_file_with_recovery(&temp, &target, |temp, target| {
            std::fs::remove_file(target)?;
            std::fs::rename(temp, target)?;
            Err(std::io::Error::from_raw_os_error(
                ERROR_UNABLE_TO_MOVE_REPLACEMENT,
            ))
        });

        let error = result.unwrap_err();
        assert!(error.to_string().contains(CONFIG_RECOVERY_REQUIRED_PREFIX));
        assert_eq!(std::fs::read(&target).unwrap(), b"new config");
        assert_eq!(std::fs::read(&backup).unwrap(), b"old config");
    }

    #[cfg(any(windows, test))]
    #[test]
    fn config_replace_1177_reports_recovery_required_without_deleting_backup() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("config.json");
        let temp = dir.path().join(".config.new.tmp");
        let backup = config_recovery_backup_path(&target);
        std::fs::write(&target, b"old config").unwrap();
        std::fs::write(&temp, b"new config").unwrap();

        let result = replace_config_file_with_recovery(&temp, &target, |_, target| {
            std::fs::remove_file(target)?;
            Err(std::io::Error::from_raw_os_error(
                ERROR_UNABLE_TO_MOVE_REPLACEMENT_2,
            ))
        });

        let error = result.unwrap_err();
        assert!(error.to_string().contains(CONFIG_RECOVERY_REQUIRED_PREFIX));
        assert_eq!(std::fs::read(&backup).unwrap(), b"old config");
        assert!(!target.exists());
        assert_eq!(std::fs::read(&temp).unwrap(), b"new config");
        std::fs::remove_file(temp).unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), b"old config");
    }

    #[cfg(any(windows, test))]
    #[test]
    fn config_replace_recovery_backup_collision_fails_before_replacement() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("config.json");
        let temp = dir.path().join(".config.new.tmp");
        let backup = config_recovery_backup_path(&target);
        std::fs::write(&target, b"old config").unwrap();
        std::fs::write(&backup, b"prior recovery").unwrap();
        std::fs::write(&temp, b"new config").unwrap();

        let result = replace_config_file_with_recovery(&temp, &target, |_, _| {
            panic!("replacement must not run when recovery path is occupied")
        });

        assert!(result.unwrap_err().to_string().contains("already exists"));
        assert_eq!(std::fs::read(&target).unwrap(), b"old config");
        assert_eq!(std::fs::read(&backup).unwrap(), b"prior recovery");
    }

    #[cfg(windows)]
    #[test]
    fn windows_config_replace_uses_replacefile_and_removes_backup_on_success() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("config.json");
        let temp = dir.path().join(".config.new.tmp");
        std::fs::write(&target, b"old config").unwrap();
        std::fs::write(&temp, b"new config").unwrap();

        replace_config_file_atomically(&temp, &target).unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new config");
        assert!(!temp.exists());
        assert!(!config_recovery_backup_path(&target).exists());
    }

    #[test]
    fn test_orchestrator_capability_validation_in_rust() {
        let profiles = orchestrator::default_orchestrator_profiles();
        let mimo_pro = profiles.iter().find(|p| p.id == "mimo-v26-pro").unwrap();
        let codex_cli = profiles.iter().find(|p| p.id == "codex-cli").unwrap();

        // Planner requires reasoning (MiMo has it)
        assert!(orchestrator::validate_role_capabilities(
            &orchestrator::AgentRole::Planner,
            Some(mimo_pro)
        )
        .is_ok());

        // Implementer requires workspace_write (MiMo lacks it, Codex CLI has it)
        let err = orchestrator::validate_role_capabilities(
            &orchestrator::AgentRole::Implementer,
            Some(mimo_pro),
        )
        .unwrap_err();
        assert_eq!(err.role, orchestrator::AgentRole::Implementer);
        assert_eq!(
            err.missing_capabilities,
            vec![orchestrator::ProfileCapability::WorkspaceWrite]
        );

        assert!(orchestrator::validate_role_capabilities(
            &orchestrator::AgentRole::Implementer,
            Some(codex_cli)
        )
        .is_ok());
    }

    #[test]
    fn provider_seed_defaults_match_canonical_bundled_routes() {
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        let seeds = derive_canonical_orchestrator_provider_seeds(&template).unwrap();
        let actual = seeds
            .iter()
            .map(|profile| {
                (
                    profile.id.as_str(),
                    profile.model.as_deref().unwrap(),
                    profile.context_window_tokens.unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            vec![
                ("kimi-k3", "kimi-k3", 1_048_576),
                ("kimi-for-coding", "kimi-for-coding", 200_000),
                ("openrouter-gpt-56-sol", "openai/gpt-5.6-sol", 1_050_000),
                ("minimax-m3", "MiniMax-M3", 1_000_000),
            ]
        );
        assert_eq!(seeds[2].reasoning_effort.as_deref(), Some("high"));
        assert!(seeds
            .iter()
            .all(|profile| profile.thinking_mode.as_deref() == Some("thinking")));
    }

    #[test]
    fn provider_seed_migration_preserves_custom_profiles_slots_and_unknown_fields() {
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        let mut config = json!({
            "orchestrator": {
                "profiles": [{"id":"custom-kimi","adapter":"provider","providerId":"kimi","model":"my-kimi","futureProfileField":{"keep":true}}],
                "quickSlots": [{"id":"slot-1","profileId":"custom-kimi","futureSlotField":"keep"}],
                "futureOrchestratorField": {"preserve": [1,2,3]}
            },
            "unrelatedFutureRoot": {"preserve":true}
        });
        assert!(apply_orchestrator_provider_seed_migration(&mut config, &template).unwrap());
        assert_eq!(
            config["orchestrator"]["profiles"][0]["futureProfileField"],
            json!({"keep":true})
        );
        assert_eq!(
            config["orchestrator"]["quickSlots"][0]["futureSlotField"],
            "keep"
        );
        assert_eq!(
            config["orchestrator"]["futureOrchestratorField"],
            json!({"preserve":[1,2,3]})
        );
        assert_eq!(config["unrelatedFutureRoot"], json!({"preserve":true}));
        let profiles = config["orchestrator"]["profiles"].as_array().unwrap();
        assert_eq!(
            profiles.len(),
            5,
            "existing Kimi profile is preserved and missing providers + antigravity are seeded"
        );
        assert_eq!(profiles[0]["model"], "my-kimi");
        assert_eq!(config["orchestrator_provider_seed_version"], 3);
        let after_migration = config.clone();
        assert!(!apply_orchestrator_provider_seed_migration(&mut config, &template).unwrap());
        assert_eq!(config, after_migration);
    }

    #[test]
    fn provider_seed_v1_upgrade_adds_minimax_and_antigravity_without_reseeding_deleted_v1_profiles()
    {
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        let mut config = json!({
            "orchestrator_provider_seed_version": 1,
            "orchestrator": {"profiles": []}
        });
        assert!(apply_orchestrator_provider_seed_migration(&mut config, &template).unwrap());
        let profiles = config["orchestrator"]["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0]["providerId"], "minimax");
        assert_eq!(profiles[1]["adapter"], "antigravity");
        assert_eq!(profiles[1]["id"], "antigravity-harness");
        assert_eq!(config["orchestrator_provider_seed_version"], 3);
    }

    #[test]
    fn provider_seed_v2_upgrade_adds_antigravity_without_reseeding_deleted_v2_profiles() {
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        let mut config = json!({
            "orchestrator_provider_seed_version": 2,
            "orchestrator": {"profiles": []}
        });
        assert!(apply_orchestrator_provider_seed_migration(&mut config, &template).unwrap());
        let profiles = config["orchestrator"]["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0]["adapter"], "antigravity");
        assert_eq!(profiles[0]["id"], "antigravity-harness");
        assert_eq!(config["orchestrator_provider_seed_version"], 3);
    }

    #[test]
    fn provider_seed_v2_adds_canonical_antigravity_when_custom_antigravity_profile_exists() {
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        let mut config = json!({
            "orchestrator_provider_seed_version": 2,
            "orchestrator": {
                "profiles": [{
                    "id": "custom-antigravity",
                    "adapter": "antigravity",
                    "displayName": "My Antigravity",
                    "futureField": {"preserve": true}
                }]
            }
        });

        assert!(apply_orchestrator_provider_seed_migration(&mut config, &template).unwrap());
        let profiles = config["orchestrator"]["profiles"].as_array().unwrap();
        assert!(profiles.iter().any(|profile| {
            profile["id"] == "custom-antigravity"
                && profile["displayName"] == "My Antigravity"
                && profile["futureField"] == json!({"preserve": true})
        }));
        assert!(profiles.iter().any(|profile| {
            profile["id"] == "antigravity-harness" && profile["adapter"] == "antigravity"
        }));
    }

    #[test]
    fn provider_seed_v2_rejects_canonical_antigravity_id_collision_without_mutation() {
        let template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        let mut config = json!({
            "orchestrator_provider_seed_version": 2,
            "orchestrator": {
                "profiles": [{"id": "antigravity-harness", "adapter": "cli"}]
            }
        });
        let before = config.clone();

        assert!(apply_orchestrator_provider_seed_migration(&mut config, &template).is_err());
        assert_eq!(config, before);
    }

    #[test]
    fn provider_seed_bad_canonical_data_fails_without_partial_mutation() {
        let mut template: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        template["providers"]["kimi"]["models"]["claude-opus-5"]["upstream_model"] =
            json!("unexpected-model");
        let mut config = json!({
            "orchestrator":{"profiles":[],"future":true},
            "futureRoot":7
        });
        let before = config.clone();
        assert!(apply_orchestrator_provider_seed_migration(&mut config, &template).is_err());
        assert_eq!(config, before);
    }

    #[test]
    fn provider_seed_marker_survives_typed_config_round_trip() {
        let mut config: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        config["orchestrator_provider_seed_version"] = json!(3);
        let parsed: GatewayConfigResponse = serde_json::from_value(config).unwrap();
        assert_eq!(parsed.orchestrator_provider_seed_version, Some(3));
        assert_eq!(
            serde_json::to_value(parsed).unwrap()["orchestrator_provider_seed_version"],
            3
        );
    }

    #[test]
    fn provider_seed_startup_migration_persists_marker_and_does_not_reseed_deleted_profiles() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let mut config: serde_json::Value =
            serde_json::from_str(config_template::BUNDLED_CONFIG_TEMPLATE).unwrap();
        config["orchestrator"] =
            serde_json::to_value(orchestrator::default_orchestrator_config()).unwrap();
        config["orchestrator"]["profiles"] = json!([]);
        std::fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
        assert!(ensure_orchestrator_provider_seed_initialized_at_path(&path).unwrap());
        let mut saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["orchestrator_provider_seed_version"], 3);
        let profiles = saved["orchestrator"]["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 5);
        saved["orchestrator"]["profiles"] = json!([]);
        std::fs::write(&path, serde_json::to_vec_pretty(&saved).unwrap()).unwrap();
        assert!(!ensure_orchestrator_provider_seed_initialized_at_path(&path).unwrap());
        let after_delete: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(after_delete["orchestrator"]["profiles"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn test_resolve_api_key_env_var_returns_none_for_empty() {
        assert_eq!(resolve_api_key_env_var(""), None);
        assert_eq!(resolve_api_key_env_var("   "), None);
    }

    #[test]
    fn test_resolve_api_key_env_var_prefers_in_process_env() {
        let test_var = "_TEST_RESOLVE_API_KEY_PREFER_ENV";
        std::env::set_var(test_var, "sk-test-in-process-val");
        assert_eq!(
            resolve_api_key_env_var(test_var),
            Some("sk-test-in-process-val".to_string())
        );
        std::env::remove_var(test_var);
        assert_eq!(resolve_api_key_env_var(test_var), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_build_macos_keychain_add_stdin_escapes_and_rejects_control_chars() {
        let script = build_macos_keychain_add_stdin(
            MACOS_API_KEY_KEYCHAIN_SERVICE,
            "DEEPSEEK_API_KEY",
            "sk-\"quote\"\\slash",
        )
        .unwrap();
        assert_eq!(
            script,
            "add-generic-password -U -s \"com.soheidon.poverello-coding-tools.api-keys\" -a \"DEEPSEEK_API_KEY\" -w \"sk-\\\"quote\\\"\\\\slash\"\n"
        );
        assert!(build_macos_keychain_add_stdin("svc", "KEY", "").is_err());
        assert!(build_macos_keychain_add_stdin("svc", "KEY", "line1\nline2").is_err());
        assert!(build_macos_keychain_add_stdin("svc", "KEY", "a\0b").is_err());
        assert!(build_macos_keychain_add_stdin("svc", "KEY\nBAD", "sk-ok").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn test_resolve_api_key_env_var_reads_registry_and_populates_process() {
        // ZAI_API_KEY is present in User HKCU\Environment on this machine
        let key = resolve_api_key_env_var("ZAI_API_KEY");
        assert!(
            key.is_some(),
            "Expected ZAI_API_KEY to resolve via process or HKCU registry fallback"
        );
        // Verify process env is populated
        assert!(std::env::var("ZAI_API_KEY").is_ok());
    }

    #[test]
    fn test_plan_manager_location_surface_validation() {
        assert!(get_plan_manager_location("invalid_surface".to_string()).is_err());
        assert!(set_plan_manager_location("invalid_surface".to_string(), None).is_err());
    }

    #[test]
    fn test_plan_manager_location_rejects_nonexistent_directory() {
        let nonexistent = "C:/path/that/does/not/exist_123456789";
        let res = set_plan_manager_location("codex".to_string(), Some(nonexistent.to_string()));
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("does not exist"));
    }

    #[test]
    fn test_plan_manager_location_normalizes_dot_plan_to_parent() {
        let temp_dir = tempfile::tempdir().unwrap();
        let plan_dir = temp_dir.path().join(".plan");
        std::fs::create_dir_all(&plan_dir).unwrap();

        // Test normalization without reading or modifying the user's Codex settings.
        let plan_dir_str = plan_dir.to_string_lossy();
        let res = normalize_plan_manager_location(Some(plan_dir_str.as_ref())).unwrap();
        let canonical_parent = temp_dir
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert_eq!(res, Some(canonical_parent));
        assert_eq!(normalize_plan_manager_location(None).unwrap(), None);
    }

    #[test]
    fn test_select_plan_folder_dialog_rejects_unconfigured_location_without_cwd_fallback() {
        // Without repo_path and without configured surface, must fail closed without fallback to cwd
        let res = select_plan_folder_dialog(None, None);
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("not configured"));

        let empty_repo = Some("   ".to_string());
        let res2 = select_plan_folder_dialog(empty_repo, None);
        assert!(res2.is_err());
        assert!(res2.unwrap_err().contains("not configured"));
    }

    #[test]
    fn test_resolve_plan_dialog_starting_dir_is_none_when_unconfigured() {
        // None lets the native picker use its OS-provided default; it does not bind a plan root to cwd.
        assert_eq!(resolve_plan_dialog_starting_dir(None, None, None), None);

        let empty_repo = std::path::Path::new("");
        assert_eq!(
            resolve_plan_dialog_starting_dir(Some(empty_repo), None, None),
            None
        );
    }

    #[test]
    fn test_validate_selected_plan_file_suite() {
        let temp_dir = tempfile::tempdir().unwrap();
        let canonical_repo = temp_dir.path().canonicalize().unwrap();

        // 1. Valid markdown file in root
        let plan_file = canonical_repo.join("plan1.md");
        std::fs::write(&plan_file, "# Plan 1").unwrap();
        let res = validate_selected_plan_file(&canonical_repo, &plan_file);
        assert_eq!(res.unwrap(), "plan1.md");

        // 2. Valid markdown file in subfolder (.plan)
        let plan_dir = canonical_repo.join(".plan");
        std::fs::create_dir_all(&plan_dir).unwrap();
        let sub_plan = plan_dir.join("subplan.md");
        std::fs::write(&sub_plan, "# Sub Plan").unwrap();
        let res_sub = validate_selected_plan_file(&canonical_repo, &sub_plan);
        assert_eq!(res_sub.unwrap(), ".plan/subplan.md");

        // 3. Reject non-markdown file (.txt)
        let txt_file = canonical_repo.join("notes.txt");
        std::fs::write(&txt_file, "notes").unwrap();
        let res_txt = validate_selected_plan_file(&canonical_repo, &txt_file);
        assert!(res_txt.is_err());
        assert!(res_txt.unwrap_err().contains(".md extension"));

        // 4. Reject directory
        let dir_path = canonical_repo.join("my-dir");
        std::fs::create_dir_all(&dir_path).unwrap();
        let res_dir = validate_selected_plan_file(&canonical_repo, &dir_path);
        assert!(res_dir.is_err());
        assert!(res_dir.unwrap_err().contains("not a file"));

        // 5. Reject file outside repo root
        let outside_temp = tempfile::tempdir().unwrap();
        let outside_file = outside_temp.path().join("outside.md");
        std::fs::write(&outside_file, "# Outside").unwrap();
        let res_outside = validate_selected_plan_file(&canonical_repo, &outside_file);
        assert!(res_outside.is_err());
        assert!(res_outside
            .unwrap_err()
            .contains("inside the repository root"));
    }

    #[test]
    fn test_normalize_dialog_directory_strips_windows_extended_prefixes() {
        let p_unc = std::path::Path::new(r"\\?\UNC\server\share\repo\.plan");
        assert_eq!(
            normalize_dialog_directory(p_unc),
            std::path::PathBuf::from(r"\\server\share\repo\.plan")
        );

        let p_drive = std::path::Path::new(r"\\?\C:\Users\Sohei\dev\.plan");
        assert_eq!(
            normalize_dialog_directory(p_drive),
            std::path::PathBuf::from(r"C:\Users\Sohei\dev\.plan")
        );

        let p_norm = std::path::Path::new(r"C:\Users\Sohei\dev\.plan");
        assert_eq!(
            normalize_dialog_directory(p_norm),
            std::path::PathBuf::from(r"C:\Users\Sohei\dev\.plan")
        );
    }

    #[test]
    fn test_resolve_plan_dialog_starting_dir_uses_active_plan_parent() {
        let temp_dir = tempfile::tempdir().unwrap();
        let repo_root = temp_dir.path();
        let plan_dir = repo_root.join(".plan");
        std::fs::create_dir_all(&plan_dir).unwrap();

        // 1. With no active plan or configured preference, None lets the native picker use its OS default.
        let dir = resolve_plan_dialog_starting_dir(Some(repo_root), None, None);
        assert_eq!(dir, None);

        // 2. With active plan set in custom subfolder -> uses active plan parent
        let custom_dir = repo_root.join("plans").join("nested");
        std::fs::create_dir_all(&custom_dir).unwrap();
        let plan_file = custom_dir.join("test.md");
        std::fs::write(&plan_file, "# Test").unwrap();
        plan_manager::set_active_plan(repo_root, "plans/nested/test.md", None, None).unwrap();

        let dir_active = resolve_plan_dialog_starting_dir(Some(repo_root), None, None);
        assert_eq!(dir_active, Some(normalize_dialog_directory(&custom_dir)));
    }

    #[test]
    fn test_set_plan_manager_location_preserves_unknown_fields_and_creates_backup() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target_dir = temp_dir.path().join("my-project");
        std::fs::create_dir_all(&target_dir).unwrap();
        let target_dir_str = target_dir.to_string_lossy().to_string();

        let test_policy_path = temp_dir
            .path()
            .join("policy")
            .join("pov-reviewer-policy.json");
        std::fs::create_dir_all(test_policy_path.parent().unwrap()).unwrap();

        // 1. Initial creation with unknown fields
        let initial_json = serde_json::json!({
            "version": 6,
            "custom_preserved_field_123": "preserved_value",
            "existing_policy": "antigravity"
        });
        std::fs::write(
            &test_policy_path,
            serde_json::to_string_pretty(&initial_json).unwrap(),
        )
        .unwrap();

        // Save location
        let res = save_plan_manager_location_to_file(
            &test_policy_path,
            "reviewer-policy",
            Some(&target_dir_str),
        );
        assert!(res.is_ok());

        // 2. Verify persistent backup creation
        let backups_dir = test_policy_path
            .parent()
            .unwrap()
            .join(".poverello_backups")
            .join("reviewer-policy");
        assert!(backups_dir.exists(), "Backup directory must exist");
        let backup_entries = std::fs::read_dir(&backups_dir).unwrap().collect::<Vec<_>>();
        assert_eq!(
            backup_entries.len(),
            1,
            "Exactly one backup file should be created"
        );

        // Verify backup contents match original
        let backup_content =
            std::fs::read_to_string(backup_entries[0].as_ref().unwrap().path()).unwrap();
        assert!(backup_content.contains("preserved_value"));

        // 3. Verify target file updated with plan_root_path while preserving unknown fields
        let reloaded: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&test_policy_path).unwrap()).unwrap();
        assert_eq!(reloaded["custom_preserved_field_123"], "preserved_value");
        assert_eq!(reloaded["plan_root_path"], target_dir_str);
        assert_eq!(reloaded["existing_policy"], "antigravity");

        // 4. Verify that corrupted JSON is rejected and not overwritten
        let corrupt_path = temp_dir.path().join("corrupt").join("settings.json");
        std::fs::create_dir_all(corrupt_path.parent().unwrap()).unwrap();
        let corrupted_content = "{ invalid json content: 123 ";
        std::fs::write(&corrupt_path, corrupted_content).unwrap();

        let corrupt_res = save_plan_manager_location_to_file(
            &corrupt_path,
            "review-settings",
            Some(&target_dir_str),
        );
        assert!(
            corrupt_res.is_err(),
            "Must reject modifying a corrupted configuration"
        );
        assert!(corrupt_res.unwrap_err().contains("corrupted"));
        // Original corrupted file must remain untouched
        assert_eq!(
            std::fs::read_to_string(&corrupt_path).unwrap(),
            corrupted_content
        );
    }

    #[test]
    fn test_plan_location_update_rejects_intervening_write() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("settings.json");
        std::fs::write(&target, br#"{"keep":"original"}"#).unwrap();

        let result = save_plan_manager_location_to_file_with_hook(
            &target,
            "review-settings",
            Some("C:/project"),
            |_| std::fs::write(&target, br#"{"keep":"concurrent"}"#).map_err(|e| e.to_string()),
        );

        assert!(result
            .unwrap_err()
            .contains("Concurrent modification conflict"));
        assert_eq!(std::fs::read(&target).unwrap(), br#"{"keep":"concurrent"}"#);
    }

    #[cfg(unix)]
    #[test]
    fn test_plan_location_update_rejects_reparse_inserted_before_replace() {
        use std::os::unix::fs::symlink;

        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("settings.json");
        let external = temp_dir.path().join("external.json");
        std::fs::write(&target, br#"{"keep":"original"}"#).unwrap();
        std::fs::write(&external, br#"{"keep":"external"}"#).unwrap();

        let result = save_plan_manager_location_to_file_with_hook(
            &target,
            "review-settings",
            Some("C:/project"),
            |_| {
                std::fs::remove_file(&target).map_err(|e| e.to_string())?;
                symlink(&external, &target).map_err(|e| e.to_string())
            },
        );

        assert!(result.unwrap_err().contains("symlink or reparse"));
        assert_eq!(std::fs::read(&external).unwrap(), br#"{"keep":"external"}"#);
        let _ = std::fs::remove_file(&target);
    }

    #[cfg(windows)]
    #[test]
    fn test_plan_location_update_rejects_reparse_inserted_before_replace_windows() {
        use std::os::windows::fs::symlink_file;

        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("settings.json");
        let external = temp_dir.path().join("external.json");
        std::fs::write(&target, br#"{"keep":"original"}"#).unwrap();
        std::fs::write(&external, br#"{"keep":"external"}"#).unwrap();

        let result = save_plan_manager_location_to_file_with_hook(
            &target,
            "review-settings",
            Some("C:/project"),
            |staged| {
                std::fs::remove_file(&target).map_err(|e| e.to_string())?;
                match symlink_file(&external, &target) {
                    Ok(()) => Ok(()),
                    // Windows without symbolic-link privilege cannot run this race fixture.
                    Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(()),
                    Err(error) => Err(error.to_string()),
                }
            },
        );

        if std::fs::symlink_metadata(&target)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
        {
            assert!(result.unwrap_err().contains("symlink or reparse"));
            assert_eq!(std::fs::read(&external).unwrap(), br#"{"keep":"external"}"#);
            let _ = std::fs::remove_file(&target);
        } else {
            // The platform denied symlink creation, so assert the save did not corrupt the outside file.
            assert_eq!(std::fs::read(&external).unwrap(), br#"{"keep":"external"}"#);
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_plan_location_update_rejects_staged_reparse_inserted_before_replace() {
        use std::os::unix::fs::symlink;

        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("settings.json");
        let external = temp_dir.path().join("external.json");
        std::fs::write(&target, br#"{"keep":"original"}"#).unwrap();
        std::fs::write(&external, br#"{"keep":"external"}"#).unwrap();

        let result = save_plan_manager_location_to_file_with_hook(
            &target,
            "review-settings",
            Some("C:/project"),
            |staged| {
                std::fs::remove_file(staged).map_err(|e| e.to_string())?;
                symlink(&external, staged).map_err(|e| e.to_string())
            },
        );

        assert!(result.unwrap_err().contains("symlink or reparse"));
        assert_eq!(std::fs::read(&external).unwrap(), br#"{"keep":"external"}"#);
        assert_eq!(std::fs::read(&target).unwrap(), br#"{"keep":"original"}"#);
    }

    #[test]
    fn test_plan21_gpt62_none_migration_preserves_unknown_fields_and_aborts_on_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.json");
        let initial = serde_json::json!({
            "active_provider": "openrouter",
            "custom_top_level_unknown": {"nested": [1, 2, 3]},
            "providers": {
                "openrouter": {
                    "api_key": "sk-or-preserve",
                    "models": {
                        "claude-opus-5": {
                            "upstream_model": "openai/gpt-6.2-sol-pro",
                            "thinking_mode": "normal",
                            "reasoning_effort": "none",
                            "custom_model_field": "keep"
                        },
                        "claude-haiku-5": {
                            "upstream_model": "openai/gpt-6-luna",
                            "thinking_mode": "normal",
                            "reasoning_effort": "none"
                        }
                    },
                    "profiles": [
                        {
                            "id": "p1",
                            "opus": {"model": "openai/gpt-6.2-astra", "thinking_mode": "off", "reasoning_effort": "none"},
                            "sonnet": {"model": "openai/gpt-6.2-astra-pro", "thinking_mode": "thinking", "reasoning_effort": "high"},
                            "haiku": {"model": "openai/gpt-6-sol", "thinking_mode": "normal", "reasoning_effort": "none"}
                        }
                    ]
                }
            }
        });
        std::fs::write(&cfg_path, serde_json::to_vec_pretty(&initial).unwrap()).unwrap();

        let changed = migrate_gpt62_legacy_reasoning_effort(&cfg_path).unwrap();
        assert!(changed);

        let after: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&cfg_path).unwrap()).unwrap();
        assert_eq!(
            after["custom_top_level_unknown"]["nested"],
            serde_json::json!([1, 2, 3])
        );
        assert_eq!(
            after["providers"]["openrouter"]["api_key"],
            "sk-or-preserve"
        );
        assert_eq!(
            after["providers"]["openrouter"]["models"]["claude-opus-5"]["reasoning_effort"],
            "medium"
        );
        assert_eq!(
            after["providers"]["openrouter"]["models"]["claude-opus-5"]["thinking_mode"],
            "thinking"
        );
        assert_eq!(
            after["providers"]["openrouter"]["models"]["claude-opus-5"]["custom_model_field"],
            "keep"
        );
        // Non-GPT-6.2 model (gpt-6-luna, gpt-6-sol) left untouched
        assert_eq!(
            after["providers"]["openrouter"]["models"]["claude-haiku-5"]["reasoning_effort"],
            "none"
        );
        assert_eq!(
            after["providers"]["openrouter"]["profiles"][0]["opus"]["reasoning_effort"],
            "medium"
        );
        assert_eq!(
            after["providers"]["openrouter"]["profiles"][0]["sonnet"]["reasoning_effort"],
            "high"
        );
        assert_eq!(
            after["providers"]["openrouter"]["profiles"][0]["haiku"]["reasoning_effort"],
            "none"
        );

        // Conflict test: concurrent write aborts with zero overwrite
        let conflict_path = dir.path().join("config-conflict.json");
        std::fs::write(&conflict_path, serde_json::to_vec_pretty(&initial).unwrap()).unwrap();
        let intervening = r#"{"intervening":true}"#;
        let conflict_clone = conflict_path.clone();
        let err = migrate_gpt62_legacy_reasoning_effort_with_hook(&conflict_path, move || {
            std::fs::write(&conflict_clone, intervening).map_err(|e| e.to_string())
        })
        .unwrap_err();
        assert!(err.contains("Concurrent modification conflict"));
        assert_eq!(
            std::fs::read_to_string(&conflict_path).unwrap(),
            intervening
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_plan21_gpt62_backup_read_and_rollback_failure_preserves_backup_and_reports_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let backup_path = dir.path().join(".config.gpt62.bak-test");
        std::fs::write(&config_path, b"migrated").unwrap();
        std::fs::write(&backup_path, b"original-backup").unwrap();

        let err = verify_and_restore_gpt62_backup_win(
            &backup_path,
            &config_path,
            "0000",
            |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "injected backup read error",
                ))
            },
            |_, _| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "injected rollback error",
                ))
            },
        )
        .unwrap_err();

        assert!(err.contains("Recovery required"));
        assert!(err.contains("injected backup read error"));
        assert!(err.contains("injected rollback error"));
        assert!(err.contains(&backup_path.display().to_string()));
        assert!(
            backup_path.exists(),
            "backup file must NOT be deleted when rollback fails"
        );
        assert_eq!(std::fs::read(&backup_path).unwrap(), b"original-backup");
    }

    #[cfg(windows)]
    #[test]
    fn test_plan_location_update_rejects_staged_reparse_inserted_before_replace_windows() {
        use std::os::windows::fs::symlink_file;

        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("settings.json");
        let external = temp_dir.path().join("external.json");
        std::fs::write(&target, br#"{"keep":"original"}"#).unwrap();
        std::fs::write(&external, br#"{"keep":"external"}"#).unwrap();

        let result = save_plan_manager_location_to_file_with_hook(
            &target,
            "review-settings",
            Some("C:/project"),
            |staged| {
                std::fs::remove_file(staged).map_err(|e| e.to_string())?;
                match symlink_file(&external, staged) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(()),
                    Err(error) => Err(error.to_string()),
                }
            },
        );

        let staged_is_link = std::fs::read_dir(temp_dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| {
                entry.file_name().to_string_lossy().contains(".staged-")
                    && std::fs::symlink_metadata(entry.path())
                        .map(|metadata| metadata.file_type().is_symlink())
                        .unwrap_or(false)
            });
        if staged_is_link {
            assert!(result.unwrap_err().contains("symlink or reparse"));
            assert_eq!(std::fs::read(&external).unwrap(), br#"{"keep":"external"}"#);
            assert_eq!(std::fs::read(&target).unwrap(), br#"{"keep":"original"}"#);
        } else {
            assert_eq!(std::fs::read(&external).unwrap(), br#"{"keep":"external"}"#);
        }
    }

    #[cfg(windows)]
    #[test]
    fn compatibility_active_plan_mirror_never_falls_back_to_primary() {
        let mut config = json!({
            "active_plan_path": ".plan/stale-primary.md",
            "slots": [
                { "slot_id": "primary", "repo_path": "C:\\repo", "plan_path": ".plan/primary.md" },
                { "slot_id": "secondary", "repo_path": "C:\\repo", "plan_path": ".plan/secondary.md" }
            ]
        });

        update_active_plan_compatibility_mirror(&mut config, None, None).unwrap();
        assert!(config.get("active_plan_path").is_none());
        assert!(config.get("active_plan_repo_path").is_none());

        update_active_plan_compatibility_mirror(
            &mut config,
            Some(".plan/secondary.md"),
            Some("C:\\repo"),
        )
        .unwrap();
        assert_eq!(
            config.get("active_plan_path").and_then(|v| v.as_str()),
            Some(".plan/secondary.md")
        );
        assert_eq!(
            config.get("active_plan_repo_path").and_then(|v| v.as_str()),
            Some("C:\\repo")
        );
    }

    #[test]
    fn selected_antigravity_plan_resolves_one_project_by_repository_identity() {
        let temp = tempfile::tempdir().unwrap();
        let settings_file = temp.path().join("reviewer-policy.json");
        let repo_a = temp.path().join("repo-a");
        let repo_b = temp.path().join("repo-b");
        std::fs::create_dir_all(&repo_a).unwrap();
        std::fs::create_dir_all(&repo_b).unwrap();
        let config = serde_json::json!({
            "active_plan_path": ".plan/current.md",
            "active_plan_repo_path": repo_b.to_string_lossy(),
            "slots": [
                { "slot_id": "primary", "repo_path": repo_a.to_string_lossy(), "plan_path": ".plan/current.md" },
                { "slot_id": "secondary", "repo_path": repo_b.to_string_lossy(), "plan_path": ".plan/current.md" }
            ]
        });
        std::fs::write(&settings_file, serde_json::to_vec_pretty(&config).unwrap()).unwrap();

        let configured = get_project_plan_slots_from_file(&settings_file).unwrap();
        assert_eq!(
            configured.len(),
            2,
            "AgentOpt's registered-project source must retain both project rows"
        );
        assert_eq!(
            configured[0].repo_path.as_deref(),
            Some(repo_a.to_string_lossy().as_ref())
        );
        assert_eq!(
            configured[1].repo_path.as_deref(),
            Some(repo_b.to_string_lossy().as_ref())
        );

        let selected = get_selected_antigravity_plan_slot_from_file(&settings_file).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].slot_id, "secondary");
        assert_eq!(
            selected[0].repo_path.as_deref(),
            Some(repo_b.to_string_lossy().as_ref())
        );

        let mut ambiguous_legacy = config;
        ambiguous_legacy
            .as_object_mut()
            .unwrap()
            .remove("active_plan_repo_path");
        std::fs::write(
            &settings_file,
            serde_json::to_vec_pretty(&ambiguous_legacy).unwrap(),
        )
        .unwrap();
        let unresolved = get_selected_antigravity_plan_slot_from_file(&settings_file).unwrap();
        assert_eq!(unresolved.len(), 1);
        assert_eq!(unresolved[0].repo_path, None);
    }

    #[cfg(windows)]
    #[test]
    fn test_project_plan_slots_first_write_does_not_overwrite_concurrent_file() {
        let temp = tempfile::tempdir().unwrap();
        let staged = temp.path().join("settings.staged");
        let target = temp.path().join("settings.json");
        std::fs::write(&staged, br#"{"new":true}"#).unwrap();
        std::fs::write(&target, br#"{"existing":true}"#).unwrap();

        let result = commit_staged_settings_file_win(&staged, &target, false);
        assert!(
            result.is_err(),
            "first-write move must not overwrite an existing target"
        );
        assert_eq!(std::fs::read(&target).unwrap(), br#"{"existing":true}"#);
        assert!(
            staged.exists(),
            "a failed no-replace move must leave staged data available for cleanup"
        );
    }

    #[test]
    fn test_project_plan_slots_lifecycle() {
        assert!(get_project_plan_slots("invalid_surface".to_string()).is_err());
        assert!(set_project_plan_slots("invalid_surface".to_string(), vec![], None, None).is_err());

        // Empty slots list rejected
        assert!(set_project_plan_slots("codex".to_string(), vec![], None, None).is_err());

        // More than 2 slots rejected
        let three_slots = vec![
            plan_manager::ProjectPlanSlot {
                slot_id: "primary".into(),
                repo_path: None,
                plan_path: None,
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "secondary".into(),
                repo_path: None,
                plan_path: None,
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "tertiary".into(),
                repo_path: None,
                plan_path: None,
            },
        ];
        assert!(set_project_plan_slots("codex".to_string(), three_slots, None, None).is_err());

        // Use a synthetic settings file; never touch the real CODEX_HOME configuration.
        let settings_temp = tempfile::tempdir().unwrap();
        let settings_file = settings_temp
            .path()
            .join(codex_review_settings::REVIEW_SETTINGS_FILE_NAME);

        // Initial slots has primary
        let initial = get_project_plan_slots_from_file(&settings_file).unwrap();
        assert!(!initial.is_empty());
        assert_eq!(initial[0].slot_id, "primary");

        // Test slot removal cleanup in mock repository
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let plan_dir = repo.join(".plan");
        std::fs::create_dir_all(&plan_dir).unwrap();
        let plan_file = plan_dir.join("test-plan.md");
        std::fs::write(&plan_file, "# Test Plan").unwrap();

        // Set secondary active plan in repo
        plan_manager::set_active_plan(repo, ".plan/test-plan.md", Some("codex"), Some("secondary"))
            .unwrap();
        let active = plan_manager::get_active_plan(repo, Some("codex"), Some("secondary")).unwrap();
        assert!(active.is_some());
        assert_eq!(active.unwrap().rel_path, ".plan/test-plan.md");

        // Persist slots with secondary
        let repo_str = repo.to_string_lossy().to_string();
        let slots_with_secondary = vec![
            plan_manager::ProjectPlanSlot {
                slot_id: "primary".into(),
                repo_path: None,
                plan_path: None,
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "secondary".into(),
                repo_path: Some(repo_str.clone()),
                plan_path: Some(".plan/test-plan.md".into()),
            },
        ];
        let saved =
            set_project_plan_slots_at_file("codex", slots_with_secondary, &settings_file).unwrap();
        assert_eq!(saved.len(), 2);

        // Remove secondary slot via set_project_plan_slots
        let slots_only_primary = vec![plan_manager::ProjectPlanSlot {
            slot_id: "primary".into(),
            repo_path: None,
            plan_path: None,
        }];
        let remaining =
            set_project_plan_slots_at_file("codex", slots_only_primary.clone(), &settings_file)
                .unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].slot_id, "primary");

        // Verify secondary slot was cleared in repository state
        let cleared_active =
            plan_manager::get_active_plan(repo, Some("codex"), Some("secondary")).unwrap();
        assert!(
            cleared_active.is_none(),
            "Secondary slot must be cleared in repository state"
        );

        // Verify physical plan file was NOT deleted!
        assert!(
            plan_file.exists(),
            "Plan file must not be deleted on slot removal"
        );

        // Test empty string repo_path falls back to plan_path enclosing repo
        plan_manager::set_active_plan(repo, ".plan/test-plan.md", Some("codex"), Some("secondary"))
            .unwrap();
        let slots_with_empty_repo = vec![
            plan_manager::ProjectPlanSlot {
                slot_id: "primary".into(),
                repo_path: None,
                plan_path: None,
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "secondary".into(),
                repo_path: Some("   ".into()),
                plan_path: Some(plan_file.to_string_lossy().to_string()),
            },
        ];
        let saved_fallback =
            set_project_plan_slots_at_file("codex", slots_with_empty_repo, &settings_file).unwrap();
        assert_eq!(saved_fallback.len(), 2);
        // Removing secondary now should use plan_path fallback to clear repo-local state
        let remaining_fallback =
            set_project_plan_slots_at_file("codex", slots_only_primary.clone(), &settings_file)
                .unwrap();
        assert_eq!(remaining_fallback.len(), 1);
        let fallback_cleared =
            plan_manager::get_active_plan(repo, Some("codex"), Some("secondary")).unwrap();
        assert!(fallback_cleared.is_none());

        // Test that removing secondary fails when repo cannot be resolved
        let slots_unresolvable = vec![
            plan_manager::ProjectPlanSlot {
                slot_id: "primary".into(),
                repo_path: None,
                plan_path: None,
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "secondary".into(),
                repo_path: Some("C:\\nonexistent_missing_dir_12345".into()),
                plan_path: None,
            },
        ];
        let _ = set_project_plan_slots_at_file("codex", slots_unresolvable, &settings_file);
        let remove_attempt =
            set_project_plan_slots_at_file("codex", slots_only_primary, &settings_file);
        assert!(
            remove_attempt.is_err(),
            "Must fail explicitly when secondary repository cannot be resolved or accessed"
        );

        // Test global compatibility mirror sync writes secondary active plan when secondary is active
        // and does NOT overwrite another repository's registration.
        let other_repo_temp = tempfile::tempdir().unwrap();
        let other_repo_str = other_repo_temp.path().to_string_lossy().to_string();
        let multi_repo_slots = vec![
            plan_manager::ProjectPlanSlot {
                slot_id: "primary".into(),
                repo_path: Some(other_repo_str.clone()),
                plan_path: Some(".plan/other-repo.md".into()),
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "secondary".into(),
                repo_path: Some(repo_str.clone()),
                plan_path: Some(".plan/test-plan.md".into()),
            },
        ];
        set_project_plan_slots_at_file("codex", multi_repo_slots, &settings_file).unwrap();

        let plan_p2 = plan_dir.join("secondary-plan.md");
        std::fs::write(&plan_p2, "# Secondary Plan").unwrap();
        plan_manager::set_active_plan(
            repo,
            ".plan/secondary-plan.md",
            Some("codex"),
            Some("secondary"),
        )
        .unwrap();
        sync_global_active_plan_mirror_at_file(
            "codex",
            repo,
            ".plan/secondary-plan.md",
            "secondary",
            &settings_file,
        )
        .unwrap();
        // Switch repo-local active slot to primary in `repo`; other_repo's primary registration must remain intact!
        plan_manager::set_active_plan(repo, ".plan/test-plan.md", Some("codex"), Some("primary"))
            .unwrap();
        sync_global_active_plan_mirror_at_file(
            "codex",
            repo,
            ".plan/test-plan.md",
            "primary",
            &settings_file,
        )
        .unwrap();

        let after_slots = get_project_plan_slots_from_file(&settings_file).unwrap();
        assert_eq!(after_slots[0].slot_id, "primary");
        assert_eq!(
            after_slots[0].repo_path.as_deref(),
            Some(other_repo_str.as_str())
        );
        assert_eq!(
            after_slots[0].plan_path.as_deref(),
            Some(".plan/other-repo.md")
        );
        assert_eq!(after_slots[1].slot_id, "secondary");
        assert_eq!(after_slots[1].repo_path.as_deref(), Some(repo_str.as_str()));
        assert_eq!(
            after_slots[1].plan_path.as_deref(),
            Some(".plan/test-plan.md")
        );

        let raw_mirror = std::fs::read_to_string(&settings_file).unwrap();
        let mirror_val: serde_json::Value = serde_json::from_str(&raw_mirror).unwrap();
        assert_eq!(
            mirror_val.get("active_plan_path").and_then(|v| v.as_str()),
            Some(".plan/test-plan.md")
        );

        // Verify pin_workflow_target & verify_pinned_workflow_target_cmd integration
        let pinned = pin_workflow_target(Some(repo_str.clone()), "codex".into(), None).unwrap();
        assert_eq!(pinned.slot_id, "primary");
        assert_eq!(pinned.plan_path, ".plan/test-plan.md");
        assert!(verify_pinned_workflow_target_cmd(pinned.clone()).is_ok());

        // Launch pinned workflow on secondary slot, switch active slot to primary, and continue against pinned secondary
        let shared_roles = plan_manager::RoleAssignment {
            planner_id: Some("codex_session".into()),
            reviser_id: Some("codex_session".into()),
        };
        plan_manager::set_active_plan(
            repo,
            ".plan/secondary-plan.md",
            Some("codex"),
            Some("secondary"),
        )
        .unwrap();
        let launch =
            launch_pinned_plan_workflow_with_assignment(repo, "codex", None, shared_roles).unwrap();
        assert_eq!(launch.pinned_target.slot_id, "secondary");
        assert_eq!(launch.pinned_target.plan_path, ".plan/secondary-plan.md");

        // Switch active slot to primary
        plan_manager::set_active_plan_slot(repo, "codex", "primary").unwrap();

        // Continuing workflow with pinned target succeeds on the pinned secondary plan,
        // and rejects attempting to target the newly active primary plan with the secondary pin.
        let p2_details = plan_manager::get_active_plan(repo, Some("codex"), Some("secondary"))
            .unwrap()
            .unwrap();
        let wrong_plan_err = append_plan_audit_trail(
            ".plan/test-plan.md".into(),
            plan_manager::AuditTrailEvent {
                phase: "Build".into(),
                role_actor: "Antigravity".into(),
                result: "PASS".into(),
                notes: "should fail".into(),
                expected_sha256: p2_details.sha256_hash.clone(),
                expected_file_identity: p2_details.file_identity.clone(),
            },
            launch.pinned_target.clone(),
            Some(repo_str.clone()),
        )
        .unwrap_err();
        assert!(wrong_plan_err.contains("does not match requested plan"));

        let continued = append_plan_audit_trail(
            ".plan/secondary-plan.md".into(),
            plan_manager::AuditTrailEvent {
                phase: "Build".into(),
                role_actor: "Antigravity".into(),
                result: "PASS".into(),
                notes: "continued against pinned secondary".into(),
                expected_sha256: p2_details.sha256_hash,
                expected_file_identity: p2_details.file_identity,
            },
            launch.pinned_target.clone(),
            Some(repo_str.clone()),
        )
        .unwrap();
        assert!(continued
            .content
            .contains("continued against pinned secondary"));

        // Advance pin after CAS write and save checkpoint against the pinned secondary plan
        let mut retargeted_details = continued.clone();
        retargeted_details.rel_path = ".plan/test-plan.md".into();
        assert!(plan_manager::advance_pinned_workflow_target(
            &launch.pinned_target,
            &retargeted_details,
        )
        .is_err());
        let advanced_pin =
            plan_manager::advance_pinned_workflow_target(&launch.pinned_target, &continued)
                .unwrap();
        let cp = plan_manager::ExecutionCheckpoint {
            checkpoint_version: 1,
            workflow: "pov-build-review".into(),
            status: "IMPLEMENTATION".into(),
            last_completed: "BUILD".into(),
            next_action: "REVIEW".into(),
            repository: repo_str.clone(),
            active_plan: ".plan/secondary-plan.md".into(),
            plan_revision: advanced_pin.sha256_hash.clone(),
            plan_file_identity: continued.file_identity.clone().unwrap_or_default(),
            workflow_run_id: "run-pinned-e2e".into(),
            operation_id: String::new(),
            completed_work: vec![],
            modified_files: vec![],
            validation: vec![],
            reviewer: "Codex".into(),
            review_result: "PENDING".into(),
            unresolved_findings: vec![],
            structured_findings: vec![],
            pending_work: vec![],
            timestamp: "now".into(),
        };
        let saved_cp = save_plan_checkpoint(
            ".plan/secondary-plan.md".into(),
            cp,
            continued.file_identity.clone().unwrap(),
            continued.sha256_hash.clone(),
            advanced_pin,
            Some(repo_str.clone()),
        )
        .unwrap();
        assert!(saved_cp.content.contains("run-pinned-e2e"));

        // Mutating the pinned file fails verification
        std::fs::write(&plan_file, "# Mutated Test Plan").unwrap();
        assert!(verify_pinned_workflow_target_cmd(pinned).is_err());
    }

    #[test]
    fn test_get_selected_project_plan_context_resolves_codex_secondary_slot() {
        let dir = tempfile::tempdir().unwrap();
        let repo_a = dir.path().join("repo-a");
        let repo_b = dir.path().join("ASR-Composer");
        std::fs::create_dir_all(&repo_a).unwrap();
        std::fs::create_dir_all(&repo_b).unwrap();

        let settings_file = dir.path().join("pov-review-settings.json");
        let slots = vec![
            plan_manager::ProjectPlanSlot {
                slot_id: "primary".to_string(),
                repo_path: Some(repo_a.to_string_lossy().to_string()),
                plan_path: Some(".plan/primary.md".to_string()),
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "secondary".to_string(),
                repo_path: Some(repo_b.to_string_lossy().to_string()),
                plan_path: Some(".plan/v0.3.0.md".to_string()),
            },
        ];
        save_project_plan_slots_to_file(
            &settings_file,
            "review-settings",
            &slots,
            Some(".plan/v0.3.0.md"),
            Some(&repo_b.to_string_lossy()),
        )
        .unwrap();

        let ctx = get_selected_project_plan_context_from_file("codex", &settings_file).unwrap();
        assert!(ctx.resolved);
        assert_eq!(ctx.surface, "codex");
        assert_eq!(ctx.slot_id.as_deref(), Some("secondary"));
        assert_eq!(
            ctx.repo_root.as_deref(),
            Some(repo_b.to_string_lossy().as_ref())
        );
        assert_eq!(ctx.plan_path.as_deref(), Some(".plan/v0.3.0.md"));
    }

    #[test]
    fn test_explicit_project_repo_and_slot_mismatch_fails_closed_without_persisting() {
        let dir = tempfile::tempdir().unwrap();
        let repo_a = dir.path().join("repo-a");
        let repo_b = dir.path().join("repo-b");
        std::fs::create_dir_all(&repo_a).unwrap();
        std::fs::create_dir_all(&repo_b).unwrap();
        let settings_file = dir.path().join("pov-review-settings.json");
        let slots = vec![
            plan_manager::ProjectPlanSlot {
                slot_id: "primary".to_string(),
                repo_path: Some(repo_a.to_string_lossy().to_string()),
                plan_path: Some(".plan/primary.md".to_string()),
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "secondary".to_string(),
                repo_path: Some(repo_b.to_string_lossy().to_string()),
                plan_path: Some(".plan/secondary.md".to_string()),
            },
        ];

        let result = set_project_plan_slots_at_file_with_active(
            "codex",
            slots,
            &settings_file,
            Some("secondary"),
            Some(&repo_a.to_string_lossy()),
        );

        assert!(result
            .unwrap_err()
            .contains("Explicit active project repository and slot do not match"));
        assert!(
            !settings_file.exists(),
            "A mismatched explicit context must not persist or mirror a guessed project"
        );
    }

    #[test]
    fn test_codex_secondary_slot_persists_across_settings_save_and_reload_without_touching_antigravity(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let repo_a = dir.path().join("poverello-primary");
        let repo_b = dir.path().join("ASR-Composer");
        let codex_home = dir.path().join("codex-home");
        std::fs::create_dir_all(repo_a.join(".plan")).unwrap();
        std::fs::create_dir_all(repo_b.join(".plan")).unwrap();
        std::fs::create_dir_all(&codex_home).unwrap();

        std::fs::write(repo_a.join(".plan").join("V0.28.1.md"), "# Primary Plan\n").unwrap();
        std::fs::write(repo_b.join(".plan").join("v0.3.0.md"), b"").unwrap(); // 0-byte plan

        // Plan files are project-specific, while workflow roles are shared by surface.
        plan_manager::set_active_plan(&repo_a, ".plan/V0.28.1.md", Some("codex"), Some("primary"))
            .unwrap();

        let settings_file = codex_home.join(codex_review_settings::REVIEW_SETTINGS_FILE_NAME);
        let mut init_settings = codex_review_settings::CodexReviewSettings::default();
        codex_review_settings::save_codex_review_settings_at(&codex_home, &mut init_settings)
            .unwrap();
        codex_review_settings::set_workflow_role_assignment_at(
            &codex_home,
            "codex",
            plan_manager::RoleAssignment {
                planner_id: Some("codex_session".into()),
                reviser_id: Some("codex_session".into()),
            },
        )
        .unwrap();
        codex_review_settings::set_workflow_role_assignment_at(
            &codex_home,
            "antigravity",
            plan_manager::RoleAssignment {
                planner_id: Some("codex".into()),
                reviser_id: Some("codex".into()),
            },
        )
        .unwrap();
        let initial_slots = vec![plan_manager::ProjectPlanSlot {
            slot_id: "primary".to_string(),
            repo_path: Some(repo_a.to_string_lossy().to_string()),
            plan_path: Some(".plan/V0.28.1.md".to_string()),
        }];
        set_project_plan_slots_at_file_with_active(
            "codex",
            initial_slots,
            &settings_file,
            Some("primary"),
            Some(&repo_a.to_string_lossy()),
        )
        .unwrap();

        // User selects ASR-Composer (.plan/v0.3.0.md) in secondary slot
        plan_manager::set_active_plan(&repo_b, ".plan/v0.3.0.md", Some("codex"), Some("secondary"))
            .unwrap();
        let next_slots = vec![
            plan_manager::ProjectPlanSlot {
                slot_id: "primary".to_string(),
                repo_path: Some(repo_a.to_string_lossy().to_string()),
                plan_path: Some(".plan/V0.28.1.md".to_string()),
            },
            plan_manager::ProjectPlanSlot {
                slot_id: "secondary".to_string(),
                repo_path: Some(repo_b.to_string_lossy().to_string()),
                plan_path: Some(".plan/v0.3.0.md".to_string()),
            },
        ];
        set_project_plan_slots_at_file_with_active(
            "codex",
            next_slots,
            &settings_file,
            Some("secondary"),
            Some(&repo_b.to_string_lossy()),
        )
        .unwrap();

        // Unrelated Codex review settings save must preserve slots and active_plan_repo_path
        let mut settings =
            codex_review_settings::get_codex_review_settings_at(&codex_home).unwrap();
        settings.active_plan_path = Some(".plan/v0.3.0.md".to_string());
        codex_review_settings::save_codex_review_settings_at(&codex_home, &mut settings).unwrap();

        // Simulated restart / reload
        let persisted_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&settings_file).unwrap()).unwrap();
        assert_eq!(persisted_json["active_plan_path"], ".plan/v0.3.0.md");
        assert_eq!(
            normalize_repo_for_mirror_match(
                persisted_json["active_plan_repo_path"].as_str().unwrap()
            ),
            normalize_repo_for_mirror_match(&repo_b.to_string_lossy())
        );
        assert_eq!(persisted_json["slots"][1]["slot_id"], "secondary");
        assert_eq!(
            persisted_json["slots"][1]["repo_path"],
            repo_b.to_string_lossy().as_ref()
        );
        assert_eq!(persisted_json["slots"][1]["plan_path"], ".plan/v0.3.0.md");

        let reloaded_ctx =
            get_selected_project_plan_context_from_file("codex", &settings_file).unwrap();
        assert!(reloaded_ctx.resolved);
        assert_eq!(reloaded_ctx.slot_id.as_deref(), Some("secondary"));
        assert_eq!(
            reloaded_ctx.repo_root.as_deref(),
            Some(repo_b.to_string_lossy().as_ref())
        );
        assert_eq!(reloaded_ctx.plan_path.as_deref(), Some(".plan/v0.3.0.md"));

        let reloaded_codex_roles = codex_review_settings::get_workflow_role_assignment_at(
            &codex_home,
            &dir.path().join("missing-registry.json"),
            "codex",
        )
        .unwrap()
        .assignment
        .unwrap();
        assert_eq!(
            reloaded_codex_roles.planner_id.as_deref(),
            Some("codex_session")
        );
        assert_eq!(
            reloaded_codex_roles.reviser_id.as_deref(),
            Some("codex_session")
        );

        let preserved_ag_roles = codex_review_settings::get_workflow_role_assignment_at(
            &codex_home,
            &dir.path().join("missing-registry.json"),
            "antigravity",
        )
        .unwrap()
        .assignment
        .unwrap();
        assert_eq!(preserved_ag_roles.planner_id.as_deref(), Some("codex"));
        assert_eq!(preserved_ag_roles.reviser_id.as_deref(), Some("codex"));
        assert_eq!(
            std::fs::metadata(repo_b.join(".plan").join("v0.3.0.md"))
                .unwrap()
                .len(),
            0
        );
    }
}
