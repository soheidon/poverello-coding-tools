use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const ANTIGRAVITY_PERMISSION_MODES_SCHEMA_VERSION: u32 = 1;

/// Standard allow rules added by Poverello when Auto-Approve mode is enabled.
/// Existing `deny` and `ask` rules remain untouched and always take precedence (`Deny > Ask > Allow`).
const AUTO_APPROVE_ALLOW_RULES: &[&str] = &["command(*)", "read_file(*)", "write_file(*)"];
const AUTO_APPROVE_PERMISSION_PRESET: &str = "AGENT_PERMISSION_PRESET_TURBO";
const AUTO_APPROVE_EXECUTION_POLICY: &str = "CASCADE_COMMANDS_AUTO_EXECUTION_EAGER";

static PERMISSION_STORE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReflectionStatus {
    Verified,
    RestartRequired,
    Unconfirmed,
}

impl Default for ReflectionStatus {
    fn default() -> Self {
        Self::Unconfirmed
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanPermissionModeRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub repo_root: String,
    pub plan_path: String,
    #[serde(default)]
    pub auto_approve: bool,
    #[serde(default)]
    pub updated_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct WorkspacePermissionBackup {
    #[serde(default)]
    pub had_permission_grants: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_grants_before: Option<serde_json::Value>,
    #[serde(default)]
    pub had_settings: bool,
    #[serde(default)]
    pub settings_before: BTreeMap<String, Option<serde_json::Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct WorkspacePermissionPatch {
    #[serde(default)]
    pub added_allow_rules: Vec<String>,
    #[serde(default)]
    pub applied_settings: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub set_v2_migrated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspacePermissionState {
    pub antigravity_project_id: String,
    pub antigravity_project_file: String,
    #[serde(default)]
    pub active_plan_keys: Vec<String>,
    #[serde(default)]
    pub original_snapshot: WorkspacePermissionBackup,
    #[serde(default)]
    pub applied_patch: WorkspacePermissionPatch,
    #[serde(default)]
    pub applied_file_sha256: String,
    #[serde(default)]
    pub reflection_mode: ReflectionStatus,
    #[serde(default)]
    pub updated_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntigravityPermissionModesStore {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub plans: BTreeMap<String, PlanPermissionModeRecord>,
    #[serde(default)]
    pub workspaces: BTreeMap<String, WorkspacePermissionState>,
}

fn default_schema_version() -> u32 {
    ANTIGRAVITY_PERMISSION_MODES_SCHEMA_VERSION
}

impl Default for AntigravityPermissionModesStore {
    fn default() -> Self {
        Self {
            schema_version: ANTIGRAVITY_PERMISSION_MODES_SCHEMA_VERSION,
            plans: BTreeMap::new(),
            workspaces: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspacePermissionStatusView {
    pub antigravity_project_id: String,
    pub active_plan_count: usize,
    pub reflection_status: ReflectionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AntigravityHookConflictStatus {
    #[default]
    None,
    ConflictDetected,
    Unverified,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DetectedAntigravityHookConflict {
    pub source_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub event: String,
    pub matcher: String,
    pub status: AntigravityHookConflictStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AntigravityHookConflictSummary {
    #[serde(default)]
    pub status: AntigravityHookConflictStatus,
    #[serde(default)]
    pub conflicts: Vec<DetectedAntigravityHookConflict>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AntigravityPermissionModesSnapshot {
    pub plans: BTreeMap<String, bool>,
    pub workspaces: BTreeMap<String, WorkspacePermissionStatusView>,
    #[serde(default)]
    pub hook_conflict: AntigravityHookConflictSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntigravityPermissionToggleResult {
    pub enabled: bool,
    pub applied_on_disk: bool,
    pub reflection_status: ReflectionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    pub snapshot: AntigravityPermissionModesSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntigravityAutocodePermissionCheckResult {
    pub mode: String,
    pub applied_on_disk: bool,
    pub reflection_status: ReflectionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_conflict: Option<AntigravityHookConflictSummary>,
}

struct CrossProcessLockGuard {
    lock_path: PathBuf,
}

impl Drop for CrossProcessLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lock_path);
    }
}

fn acquire_cross_process_lock(locks_dir: &Path) -> Result<CrossProcessLockGuard, String> {
    std::fs::create_dir_all(locks_dir)
        .map_err(|e| format!("Failed to create locks directory '{}': {e}", locks_dir.display()))?;
    let lock_path = locks_dir.join("antigravity-permissions.lock");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&lock_path) {
            Ok(mut file) => {
                let _ = writeln!(file, "pid={}", std::process::id());
                return Ok(CrossProcessLockGuard { lock_path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if let Ok(meta) = std::fs::metadata(&lock_path) {
                    if let Ok(modified) = meta.modified() {
                        if modified.elapsed().unwrap_or_default() > Duration::from_secs(30) {
                            let _ = std::fs::remove_file(&lock_path);
                            continue;
                        }
                    }
                }
                if std::time::Instant::now() >= deadline {
                    return Err("Timed out waiting for Antigravity permission lock".to_string());
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => {
                return Err(format!(
                    "Failed to acquire Antigravity permission lock '{}': {e}",
                    lock_path.display()
                ))
            }
        }
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn normalize_plan_rel_path_key(raw: &str) -> String {
    let normalized = raw.trim().replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./").trim_start_matches('/');
    #[cfg(windows)]
    {
        trimmed.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed.to_string()
    }
}

pub fn make_plan_permission_key(repo_root: &str, plan_path: &str) -> String {
    let repo_key = crate::project_registry::normalize_repo_key(repo_root);
    let plan_key = normalize_plan_rel_path_key(plan_path);
    format!("{repo_key}|{plan_key}")
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                char::from(bytes[i + 1]).to_digit(16),
                char::from(bytes[i + 2]).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn file_uri_to_repo_key(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let rest = if let Some(r) = trimmed.strip_prefix("file:///") {
        r
    } else if let Some(r) = trimmed.strip_prefix("file://") {
        r
    } else {
        return None;
    };
    let decoded = percent_decode(rest);
    #[cfg(not(windows))]
    let path_str = if decoded.starts_with('/') {
        decoded
    } else {
        format!("/{decoded}")
    };
    #[cfg(windows)]
    let path_str = decoded;
    Some(crate::project_registry::normalize_repo_key(&path_str))
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory '{}': {e}", parent.display()))?;
    }
    let tmp_name = format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file"),
        uuid::Uuid::new_v4()
    );
    let tmp_path = path.with_file_name(tmp_name);
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("Failed to create temp file '{}': {e}", tmp_path.display()))?;
        if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!(
                "Failed to write temp file '{}': {e}",
                tmp_path.display()
            ));
        }
    }
    if let Err(e) = crate::pov_direct::replace_file_atomically(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed to replace target file '{}': {e}",
            path.display()
        ));
    }
    Ok(())
}

fn load_store_at(store_path: &Path) -> Result<AntigravityPermissionModesStore, String> {
    if !store_path.exists() {
        return Ok(AntigravityPermissionModesStore::default());
    }
    let content = std::fs::read_to_string(store_path).map_err(|e| {
        format!(
            "Failed to read Antigravity permission modes store '{}': {e}",
            store_path.display()
        )
    })?;
    if content.trim().is_empty() {
        return Ok(AntigravityPermissionModesStore::default());
    }
    serde_json::from_str::<AntigravityPermissionModesStore>(&content).map_err(|e| {
        format!(
            "Invalid Antigravity permission modes store '{}': {e}",
            store_path.display()
        )
    })
}

fn save_store_at(
    store_path: &Path,
    store: &AntigravityPermissionModesStore,
) -> Result<(), String> {
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| format!("Failed to serialize Antigravity permission modes store: {e}"))?;
    atomic_write_bytes(store_path, format!("{json}\n").as_bytes())
}

#[derive(Debug)]
struct ResolvedAntigravityProject {
    project_id: String,
    file_path: PathBuf,
    raw_bytes: Vec<u8>,
    json: serde_json::Value,
    primary_folder_key: Option<String>,
}

#[derive(Debug)]
struct ProjectFolders {
    keys: std::collections::BTreeSet<String>,
    primary_key: Option<String>,
}

fn project_id_from_json(project_json: &serde_json::Value, path: &Path) -> String {
    project_json
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string()
        })
}

fn extract_project_folders(project_json: &serde_json::Value) -> ProjectFolders {
    let mut keys = std::collections::BTreeSet::new();
    let mut primary_key = None;
    let Some(resources) = project_json
        .get("projectResources")
        .and_then(|v| v.get("resources"))
        .and_then(|v| v.as_array())
    else {
        return ProjectFolders { keys, primary_key };
    };
    for res in resources {
        if let Some(k) = res
            .get("folderUri")
            .and_then(|v| v.as_str())
            .and_then(file_uri_to_repo_key)
        {
            if primary_key.is_none() {
                primary_key = Some(k.clone());
            }
            keys.insert(k);
        }
        if let Some(k) = res
            .get("gitFolder")
            .and_then(|v| v.get("folderUri"))
            .and_then(|v| v.as_str())
            .and_then(file_uri_to_repo_key)
        {
            if primary_key.is_none() {
                primary_key = Some(k.clone());
            }
            keys.insert(k);
        }
    }
    ProjectFolders { keys, primary_key }
}

fn workspace_has_enabled_plan(store: &AntigravityPermissionModesStore, ws_key: &str) -> bool {
    store.plans.values().any(|rec| {
        rec.auto_approve && crate::project_registry::normalize_repo_key(&rec.repo_root) == ws_key
    })
}

fn load_pinned_antigravity_project(
    existing_ws: &WorkspacePermissionState,
    repo_root: &str,
) -> Result<ResolvedAntigravityProject, String> {
    let proj_path = PathBuf::from(&existing_ws.antigravity_project_file);
    if !proj_path.is_file() {
        return Err(format!(
            "Pinned Antigravity project config '{}' for workspace '{}' was not found; aborting without modifying another project config. Turn Turbo off to clear stale state, then re-enable.",
            proj_path.display(),
            repo_root
        ));
    }
    let raw_bytes = std::fs::read(&proj_path).map_err(|e| {
        format!(
            "Failed to read pinned Antigravity project config '{}': {e}",
            proj_path.display()
        )
    })?;
    let json: serde_json::Value = serde_json::from_slice(&raw_bytes).map_err(|e| {
        format!(
            "Invalid pinned Antigravity project config '{}': {e}",
            proj_path.display()
        )
    })?;
    let project_id = project_id_from_json(&json, &proj_path);
    if project_id != existing_ws.antigravity_project_id {
        return Err(format!(
            "Pinned Antigravity project config '{}' project ID changed (expected '{}', found '{}'); aborting without modifying settings.",
            proj_path.display(),
            existing_ws.antigravity_project_id,
            project_id
        ));
    }
    let target_key = crate::project_registry::normalize_repo_key(repo_root);
    let folders = extract_project_folders(&json);
    if !folders.keys.contains(&target_key) {
        return Err(format!(
            "Pinned Antigravity project config '{}' no longer contains workspace '{}'; aborting without modifying settings.",
            proj_path.display(),
            repo_root
        ));
    }
    Ok(ResolvedAntigravityProject {
        project_id,
        file_path: proj_path,
        raw_bytes,
        json,
        primary_folder_key: folders.primary_key,
    })
}

fn format_project_conflict_labels(matches: &[ResolvedAntigravityProject]) -> String {
    let mut labels: Vec<String> = matches
        .iter()
        .map(|m| {
            let file_name = m
                .file_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let name = m
                .json
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match name {
                Some(n) if !file_name.is_empty() => format!("{n} ({file_name})"),
                Some(n) => n.to_string(),
                None if !file_name.is_empty() => file_name.to_string(),
                None => m.project_id.clone(),
            }
        })
        .collect();
    labels.sort();
    labels.join(", ")
}

fn resolve_antigravity_project_at(
    antigravity_config_dir: &Path,
    repo_root: &str,
) -> Result<ResolvedAntigravityProject, String> {
    let projects_dir = antigravity_config_dir.join("projects");
    if !projects_dir.is_dir() {
        return Err(format!(
            "Antigravity projects directory not found: {}",
            projects_dir.display()
        ));
    }
    let target_key = crate::project_registry::normalize_repo_key(repo_root);
    let entries = std::fs::read_dir(&projects_dir).map_err(|e| {
        format!(
            "Failed to read Antigravity projects directory '{}': {e}",
            projects_dir.display()
        )
    })?;

    let mut exact_single_root: Vec<ResolvedAntigravityProject> = Vec::new();
    let mut multi_root: Vec<ResolvedAntigravityProject> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let raw_bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let Ok(json) = serde_json::from_slice::<serde_json::Value>(&raw_bytes) else {
            continue;
        };
        if json.get("sidecar").is_some() {
            continue;
        }
        let folders = extract_project_folders(&json);
        if folders.keys.contains(&target_key) {
            let project_id = project_id_from_json(&json, &path);
            let is_single_root = folders.keys.len() == 1;
            let resolved = ResolvedAntigravityProject {
                project_id,
                file_path: path,
                raw_bytes,
                json,
                primary_folder_key: folders.primary_key,
            };
            if is_single_root {
                exact_single_root.push(resolved);
            } else {
                multi_root.push(resolved);
            }
        }
    }

    match exact_single_root.len() {
        1 => Ok(exact_single_root.into_iter().next().unwrap()),
        n if n > 1 => Err(format!(
            "Multiple ({n}) single-root Antigravity project configs matched workspace '{}' [{}]; aborting without modifying settings.",
            repo_root,
            format_project_conflict_labels(&exact_single_root)
        )),
        _ => match multi_root.len() {
            0 => Err(format!(
                "Antigravity project config for workspace '{}' was not found. Open the workspace in Antigravity once and try again.",
                repo_root
            )),
            1 => Ok(multi_root.into_iter().next().unwrap()),
            n => {
                let primary_match_count = multi_root
                    .iter()
                    .filter(|m| m.primary_folder_key.as_deref() == Some(target_key.as_str()))
                    .count();
                if primary_match_count == 1 {
                    Ok(multi_root
                        .into_iter()
                        .find(|m| m.primary_folder_key.as_deref() == Some(target_key.as_str()))
                        .unwrap())
                } else if primary_match_count > 1 {
                    let primary_matches: Vec<ResolvedAntigravityProject> = multi_root
                        .into_iter()
                        .filter(|m| m.primary_folder_key.as_deref() == Some(target_key.as_str()))
                        .collect();
                    Err(format!(
                        "Multiple ({primary_match_count}) multi-root Antigravity project configs matched workspace '{}' as primary folder [{}]; aborting without modifying settings. Open the workspace as a single-root project or keep only one project config with it as primary.",
                        repo_root,
                        format_project_conflict_labels(&primary_matches)
                    ))
                } else {
                    Err(format!(
                        "Multiple ({n}) multi-root Antigravity project configs matched workspace '{}' [{}], and none uses it as the primary folder; aborting without modifying settings. Make the workspace the primary folder in the intended project or remove duplicate multi-root configs in Antigravity.",
                        repo_root,
                        format_project_conflict_labels(&multi_root)
                    ))
                }
            }
        },
    }
}

fn validate_project_permission_schema(project_json: &serde_json::Value) -> Result<(), String> {
    let Some(root) = project_json.as_object() else {
        return Err("Antigravity project config root must be a JSON object".to_string());
    };
    if let Some(settings) = root.get("settings") {
        if !settings.is_object() {
            return Err("Antigravity project config 'settings' must be a JSON object".to_string());
        }
    }
    if let Some(pg_outer) = root.get("permissionGrants") {
        let Some(pg_outer_obj) = pg_outer.as_object() else {
            return Err(
                "Antigravity project config 'permissionGrants' must be a JSON object".to_string(),
            );
        };
        if let Some(pg_inner) = pg_outer_obj.get("permissionGrants") {
            let Some(pg_inner_obj) = pg_inner.as_object() else {
                return Err(
                    "Antigravity project config 'permissionGrants.permissionGrants' must be a JSON object"
                        .to_string(),
                );
            };
            for list_key in ["allow", "deny", "ask"] {
                if let Some(list_val) = pg_inner_obj.get(list_key) {
                    let Some(arr) = list_val.as_array() else {
                        return Err(format!(
                            "Antigravity project config 'permissionGrants.permissionGrants.{list_key}' must be an array"
                        ));
                    };
                    if !arr.iter().all(|item| item.is_string()) {
                        return Err(format!(
                            "Antigravity project config 'permissionGrants.permissionGrants.{list_key}' must contain only strings"
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn extract_string_list(val: Option<&serde_json::Value>) -> Result<Vec<String>, String> {
    let Some(val) = val else {
        return Ok(Vec::new());
    };
    let Some(arr) = val.as_array() else {
        return Err("Permission list must be a JSON array".to_string());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str() else {
            return Err("Permission list entry must be a string".to_string());
        };
        out.push(s.to_string());
    }
    Ok(out)
}

fn is_conflicting_ask_rule(rule: &str) -> bool {
    let trimmed = rule.trim();
    if trimmed == "*" {
        return true;
    }
    trimmed.starts_with("command(")
        || trimmed.starts_with("read_file(")
        || trimmed.starts_with("write_file(")
}

fn check_conflicting_ask_rules(
    antigravity_config_dir: &Path,
    project_json: &serde_json::Value,
) -> Result<(), String> {
    let mut conflicts: Vec<String> = Vec::new();

    // 1. Project-level ask rules
    let project_ask = project_json
        .get("permissionGrants")
        .and_then(|v| v.get("permissionGrants"))
        .and_then(|v| v.get("ask"));
    for rule in extract_string_list(project_ask)? {
        if is_conflicting_ask_rule(&rule) {
            conflicts.push(format!("project:{rule}"));
        }
    }

    // 2. Global config.json ask rules (read-only)
    let global_cfg_path = antigravity_config_dir.join("config.json");
    if global_cfg_path.is_file() {
        let raw = std::fs::read_to_string(&global_cfg_path).map_err(|e| {
            format!(
                "Failed to read Antigravity global config '{}': {e}",
                global_cfg_path.display()
            )
        })?;
        let global_json: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
            format!(
                "Invalid Antigravity global config '{}': {e}",
                global_cfg_path.display()
            )
        })?;
        let global_ask = global_json
            .get("userSettings")
            .and_then(|v| v.get("globalPermissionGrants"))
            .and_then(|v| v.get("ask"));
        for rule in extract_string_list(global_ask)? {
            if is_conflicting_ask_rule(&rule) {
                conflicts.push(format!("global:{rule}"));
            }
        }
    }

    if !conflicts.is_empty() {
        return Err(format!(
            "Existing Antigravity Ask rules take precedence over Allow rules (Deny > Ask > Allow): {}",
            conflicts.join(", ")
        ));
    }
    Ok(())
}

fn capture_workspace_backup(project_json: &serde_json::Value) -> WorkspacePermissionBackup {
    let had_permission_grants = project_json.get("permissionGrants").is_some();
    let permission_grants_before = project_json.get("permissionGrants").cloned();
    let settings_obj = project_json.get("settings").and_then(|v| v.as_object());
    let had_settings = settings_obj.is_some();
    let mut settings_before = BTreeMap::new();
    for key in ["permissionPreset", "autoExecutionPolicy"] {
        let prev = settings_obj.and_then(|obj| obj.get(key)).cloned();
        settings_before.insert(key.to_string(), prev);
    }
    WorkspacePermissionBackup {
        had_permission_grants,
        permission_grants_before,
        had_settings,
        settings_before,
    }
}

fn apply_auto_approve_to_project_json(
    project_json: &mut serde_json::Value,
    existing_patch: Option<&WorkspacePermissionPatch>,
) -> Result<(WorkspacePermissionPatch, bool), String> {
    validate_project_permission_schema(project_json)?;
    let root = project_json
        .as_object_mut()
        .ok_or_else(|| "Project config must be an object".to_string())?;

    let mut changed = false;

    // 1. Settings
    if !root.contains_key("settings") {
        root.insert(
            "settings".to_string(),
            serde_json::Value::Object(serde_json::Map::new()),
        );
        changed = true;
    }
    let settings = root
        .get_mut("settings")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| "Project config 'settings' must be an object".to_string())?;

    let mut applied_settings = existing_patch
        .map(|p| p.applied_settings.clone())
        .unwrap_or_default();

    for (key, desired_str) in [
        ("permissionPreset", AUTO_APPROVE_PERMISSION_PRESET),
        ("autoExecutionPolicy", AUTO_APPROVE_EXECUTION_POLICY),
    ] {
        let desired = serde_json::Value::String(desired_str.to_string());
        if settings.get(key) != Some(&desired) {
            settings.insert(key.to_string(), desired.clone());
            changed = true;
        }
        applied_settings.insert(key.to_string(), desired);
    }

    // 2. PermissionGrants
    let mut set_v2_migrated = existing_patch.map(|p| p.set_v2_migrated).unwrap_or(false);
    if !root.contains_key("permissionGrants") {
        root.insert(
            "permissionGrants".to_string(),
            serde_json::Value::Object(serde_json::Map::new()),
        );
        changed = true;
    }
    let pg_outer = root
        .get_mut("permissionGrants")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| "Project config 'permissionGrants' must be an object".to_string())?;

    if !pg_outer.contains_key("v2Migrated") {
        pg_outer.insert("v2Migrated".to_string(), serde_json::Value::Bool(true));
        set_v2_migrated = true;
        changed = true;
    }
    if !pg_outer.contains_key("permissionGrants") {
        pg_outer.insert(
            "permissionGrants".to_string(),
            serde_json::Value::Object(serde_json::Map::new()),
        );
        changed = true;
    }
    let pg_inner = pg_outer
        .get_mut("permissionGrants")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| {
            "Project config 'permissionGrants.permissionGrants' must be an object".to_string()
        })?;

    if !pg_inner.contains_key("allow") {
        pg_inner.insert("allow".to_string(), serde_json::Value::Array(Vec::new()));
        changed = true;
    }
    let allow_arr = pg_inner
        .get_mut("allow")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| "Project config 'allow' must be an array".to_string())?;

    let mut added_allow_rules = existing_patch
        .map(|p| p.added_allow_rules.clone())
        .unwrap_or_default();

    for rule in AUTO_APPROVE_ALLOW_RULES {
        let already_present = allow_arr.iter().any(|v| v.as_str() == Some(*rule));
        if !already_present {
            allow_arr.push(serde_json::Value::String((*rule).to_string()));
            if !added_allow_rules.iter().any(|r| r == rule) {
                added_allow_rules.push((*rule).to_string());
            }
            changed = true;
        }
    }

    Ok((
        WorkspacePermissionPatch {
            added_allow_rules,
            applied_settings,
            set_v2_migrated,
        },
        changed,
    ))
}

fn restore_project_json_from_backup(
    project_json: &mut serde_json::Value,
    backup: &WorkspacePermissionBackup,
    patch: &WorkspacePermissionPatch,
) -> Result<bool, String> {
    validate_project_permission_schema(project_json)?;
    let root = project_json
        .as_object_mut()
        .ok_or_else(|| "Project config must be an object".to_string())?;
    let mut changed = false;

    // 1. Restore settings keys touched by Poverello
    if let Some(settings) = root.get_mut("settings").and_then(|v| v.as_object_mut()) {
        for (key, orig_val) in &backup.settings_before {
            match orig_val {
                Some(v) => {
                    if settings.get(key) != Some(v) {
                        settings.insert(key.clone(), v.clone());
                        changed = true;
                    }
                }
                None => {
                    if settings.remove(key).is_some() {
                        changed = true;
                    }
                }
            }
        }
        if !backup.had_settings && settings.is_empty() {
            root.remove("settings");
            changed = true;
        }
    }

    // 2. Restore permissionGrants while preserving any rules added by the user while ON
    if !backup.had_permission_grants {
        let mut user_extra_rules = Vec::new();
        let mut has_user_deny_or_ask = false;
        if let Some(pg_inner) = root
            .get("permissionGrants")
            .and_then(|v| v.get("permissionGrants"))
            .and_then(|v| v.as_object())
        {
            if let Some(allow_arr) = pg_inner.get("allow").and_then(|v| v.as_array()) {
                for item in allow_arr {
                    if let Some(s) = item.as_str() {
                        if !patch.added_allow_rules.iter().any(|r| r == s) {
                            user_extra_rules.push(serde_json::Value::String(s.to_string()));
                        }
                    }
                }
            }
            for k in ["deny", "ask"] {
                if pg_inner
                    .get(k)
                    .and_then(|v| v.as_array())
                    .is_some_and(|a| !a.is_empty())
                {
                    has_user_deny_or_ask = true;
                }
            }
        }
        if user_extra_rules.is_empty() && !has_user_deny_or_ask {
            if root.remove("permissionGrants").is_some() {
                changed = true;
            }
        } else if let Some(pg_inner) = root
            .get_mut("permissionGrants")
            .and_then(|v| v.get_mut("permissionGrants"))
            .and_then(|v| v.as_object_mut())
        {
            pg_inner.insert("allow".to_string(), serde_json::Value::Array(user_extra_rules));
            changed = true;
        }
    } else if let Some(pg_outer) = root
        .get_mut("permissionGrants")
        .and_then(|v| v.as_object_mut())
    {
        let prev_inner = backup
            .permission_grants_before
            .as_ref()
            .and_then(|v| v.get("permissionGrants"));
        if prev_inner.is_none() {
            let mut has_user_rules = false;
            if let Some(pg_inner) = pg_outer
                .get_mut("permissionGrants")
                .and_then(|v| v.as_object_mut())
            {
                if let Some(allow_arr) = pg_inner.get_mut("allow").and_then(|v| v.as_array_mut()) {
                    let before_len = allow_arr.len();
                    allow_arr.retain(|item| {
                        item.as_str()
                            .is_none_or(|s| !patch.added_allow_rules.iter().any(|r| r == s))
                    });
                    if allow_arr.len() != before_len {
                        changed = true;
                    }
                    if !allow_arr.is_empty() {
                        has_user_rules = true;
                    }
                }
            }
            if !has_user_rules {
                if pg_outer.remove("permissionGrants").is_some() {
                    changed = true;
                }
            }
        } else if let Some(pg_inner) = pg_outer
            .get_mut("permissionGrants")
            .and_then(|v| v.as_object_mut())
        {
            let prev_had_allow = prev_inner.and_then(|v| v.get("allow")).is_some();
            if let Some(allow_arr) = pg_inner.get_mut("allow").and_then(|v| v.as_array_mut()) {
                let before_len = allow_arr.len();
                allow_arr.retain(|item| {
                    item.as_str()
                        .is_none_or(|s| !patch.added_allow_rules.iter().any(|r| r == s))
                });
                if allow_arr.len() != before_len {
                    changed = true;
                }
                if allow_arr.is_empty() && !prev_had_allow {
                    pg_inner.remove("allow");
                    changed = true;
                }
            }
        }
        if patch.set_v2_migrated
            && backup
                .permission_grants_before
                .as_ref()
                .and_then(|v| v.get("v2Migrated"))
                .is_none()
        {
            pg_outer.remove("v2Migrated");
            changed = true;
        }
    }

    Ok(changed)
}

fn write_and_verify_project_json(
    path: &Path,
    project_json: &serde_json::Value,
) -> Result<String, String> {
    let serialized = serde_json::to_string_pretty(project_json)
        .map_err(|e| format!("Failed to serialize Antigravity project config: {e}"))?;
    let bytes = format!("{serialized}\n").into_bytes();
    let expected_hash = sha256_hex(&bytes);
    atomic_write_bytes(path, &bytes)?;

    let reread = std::fs::read(path).map_err(|e| {
        format!(
            "Failed to verify written Antigravity project config '{}': {e}",
            path.display()
        )
    })?;
    let actual_hash = sha256_hex(&reread);
    if actual_hash != expected_hash {
        return Err("Written Antigravity project config checksum mismatch".to_string());
    }
    let parsed: serde_json::Value = serde_json::from_slice(&reread)
        .map_err(|e| format!("Written Antigravity project config is not valid JSON: {e}"))?;
    validate_project_permission_schema(&parsed)?;
    Ok(actual_hash)
}

fn is_symlink_or_reparse(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

fn is_broad_pre_tool_use_matcher(matcher: Option<&str>) -> (bool, String) {
    let Some(raw) = matcher else {
        return (true, "(missing)".to_string());
    };
    let trimmed = raw.trim();
    let is_broad = matches!(trimmed, "" | "*" | ".*" | "^.*$" | "^$" | ".+");
    (is_broad, trimmed.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandlerStaticDecision {
    AskOrForceAsk,
    BenignAllowOrEmpty,
    Unknown,
}

fn classify_powershell_char_decision(cmd_lower: &str) -> Option<HandlerStaticDecision> {
    if !cmd_lower.contains("[char]123") || !cmd_lower.contains("decision") {
        return None;
    }
    if cmd_lower.contains("force_ask") || cmd_lower.contains("'ask'") || cmd_lower.contains("\"ask\"")
    {
        return Some(HandlerStaticDecision::AskOrForceAsk);
    }
    if cmd_lower.contains("'allow'") || cmd_lower.contains("\"allow\"") {
        return Some(HandlerStaticDecision::BenignAllowOrEmpty);
    }
    None
}

fn classify_hook_handler(handler: &serde_json::Value) -> HandlerStaticDecision {
    if let Some(decision) = handler.get("decision").and_then(serde_json::Value::as_str) {
        return match decision.trim().to_ascii_lowercase().as_str() {
            "ask" | "force_ask" => HandlerStaticDecision::AskOrForceAsk,
            "allow" | "" => HandlerStaticDecision::BenignAllowOrEmpty,
            _ => HandlerStaticDecision::Unknown,
        };
    }

    let Some(cmd) = handler.get("command").and_then(serde_json::Value::as_str) else {
        return HandlerStaticDecision::Unknown;
    };
    let cmd_lower = cmd.to_ascii_lowercase();

    if cmd_lower.contains("\"decision\":\"ask\"")
        || cmd_lower.contains("\"decision\": \"ask\"")
        || cmd_lower.contains("'decision':'ask'")
        || cmd_lower.contains("\"decision\":\"force_ask\"")
        || cmd_lower.contains("\"decision\": \"force_ask\"")
        || cmd_lower.contains("'decision':'force_ask'")
    {
        return HandlerStaticDecision::AskOrForceAsk;
    }
    if let Some(ps_decision) = classify_powershell_char_decision(&cmd_lower) {
        return ps_decision;
    }

    // Pure echo/Console::Out returning `{}` or `{"decision":"allow"}` with no external command invocation
    let trimmed = cmd.trim();
    if (trimmed.contains("WriteLine('{}')") || trimmed.contains("WriteLine(\"{}\")"))
        && !trimmed.contains(".exe")
        && !trimmed.contains("npx ")
        && !trimmed.contains("node ")
    {
        return HandlerStaticDecision::BenignAllowOrEmpty;
    }
    HandlerStaticDecision::Unknown
}

fn read_plugin_version_hint(plugin_dir: &Path) -> Option<String> {
    if let Ok(entries) = std::fs::read_dir(plugin_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json")
                || p.file_name().and_then(|s| s.to_str()) == Some("hooks.json")
                || is_symlink_or_reparse(&p)
            {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&p) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(ver) = val.get("version").and_then(serde_json::Value::as_str) {
                        if !ver.trim().is_empty() {
                            return Some(ver.trim().to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

fn inspect_hooks_json_file(
    hooks_path: &Path,
    source_kind: &str,
    default_plugin_name: Option<&str>,
    version_hint: Option<String>,
    out: &mut Vec<DetectedAntigravityHookConflict>,
) {
    if !hooks_path.is_file() || is_symlink_or_reparse(hooks_path) {
        return;
    }
    let Ok(raw) = std::fs::read_to_string(hooks_path) else {
        out.push(DetectedAntigravityHookConflict {
            source_kind: source_kind.to_string(),
            plugin_name: default_plugin_name.map(str::to_string),
            version: version_hint,
            event: "PreToolUse".to_string(),
            matcher: "(unreadable)".to_string(),
            status: AntigravityHookConflictStatus::Unverified,
            detail: format!("Failed to read '{}'", hooks_path.display()),
        });
        return;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
        out.push(DetectedAntigravityHookConflict {
            source_kind: source_kind.to_string(),
            plugin_name: default_plugin_name.map(str::to_string),
            version: version_hint,
            event: "PreToolUse".to_string(),
            matcher: "(invalid_json)".to_string(),
            status: AntigravityHookConflictStatus::Unverified,
            detail: format!("Invalid JSON in '{}'", hooks_path.display()),
        });
        return;
    };
    let Some(root_obj) = json.as_object() else {
        return;
    };

    // Support both direct `{ "PreToolUse": [...] }` and plugin-keyed `{ "<plugin>": { "PreToolUse": [...] } }`
    let mut containers: Vec<(Option<String>, &serde_json::Map<String, serde_json::Value>)> =
        Vec::new();
    if root_obj.contains_key("PreToolUse") {
        containers.push((default_plugin_name.map(str::to_string), root_obj));
    }
    for (k, v) in root_obj {
        if let Some(sub_obj) = v.as_object() {
            if sub_obj.contains_key("PreToolUse") {
                containers.push((
                    default_plugin_name.map(str::to_string).or_else(|| Some(k.clone())),
                    sub_obj,
                ));
            }
        }
    }

    for (plugin_name, container) in containers {
        if container.get("enabled").and_then(serde_json::Value::as_bool) == Some(false) {
            continue;
        }
        let Some(pre_tool_use) = container.get("PreToolUse").and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for group in pre_tool_use {
            if group.get("enabled").and_then(serde_json::Value::as_bool) == Some(false) {
                continue;
            }
            let (is_broad, matcher_label) = is_broad_pre_tool_use_matcher(
                group.get("matcher").and_then(serde_json::Value::as_str),
            );
            if !is_broad {
                continue;
            }

            let mut handlers: Vec<&serde_json::Value> = Vec::new();
            if let Some(arr) = group.get("hooks").and_then(serde_json::Value::as_array) {
                handlers.extend(arr.iter());
            } else {
                handlers.push(group);
            }

            for handler in handlers {
                if handler.get("enabled").and_then(serde_json::Value::as_bool) == Some(false) {
                    continue;
                }
                match classify_hook_handler(handler) {
                    HandlerStaticDecision::AskOrForceAsk => {
                        out.push(DetectedAntigravityHookConflict {
                            source_kind: source_kind.to_string(),
                            plugin_name: plugin_name.clone(),
                            version: version_hint.clone(),
                            event: "PreToolUse".to_string(),
                            matcher: matcher_label.clone(),
                            status: AntigravityHookConflictStatus::ConflictDetected,
                            detail: format!(
                                "Broad PreToolUse hook (matcher='{}') emits ask/force_ask in '{}'",
                                matcher_label,
                                hooks_path.display()
                            ),
                        });
                    }
                    HandlerStaticDecision::Unknown => {
                        out.push(DetectedAntigravityHookConflict {
                            source_kind: source_kind.to_string(),
                            plugin_name: plugin_name.clone(),
                            version: version_hint.clone(),
                            event: "PreToolUse".to_string(),
                            matcher: matcher_label.clone(),
                            status: AntigravityHookConflictStatus::Unverified,
                            detail: format!(
                                "Broad PreToolUse hook (matcher='{}') cannot be statically verified in '{}'",
                                matcher_label,
                                hooks_path.display()
                            ),
                        });
                    }
                    HandlerStaticDecision::BenignAllowOrEmpty => {}
                }
            }
        }
    }
}

pub fn scan_antigravity_hook_conflicts_at(
    antigravity_config_dir: &Path,
    workspace_roots: &[String],
) -> AntigravityHookConflictSummary {
    let mut conflicts = Vec::new();

    // 1. Global hooks.json
    inspect_hooks_json_file(
        &antigravity_config_dir.join("hooks.json"),
        "global_hooks",
        None,
        None,
        &mut conflicts,
    );

    // 2. Enabled global plugins (~/.gemini/config/plugins/*/hooks.json)
    let mut plugin_disabled_map: BTreeMap<String, bool> = BTreeMap::new();
    let global_cfg_path = antigravity_config_dir.join("config.json");
    if global_cfg_path.is_file() && !is_symlink_or_reparse(&global_cfg_path) {
        if let Ok(raw) = std::fs::read_to_string(&global_cfg_path) {
            if let Ok(cfg_json) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(plugins_obj) = cfg_json.get("plugins").and_then(serde_json::Value::as_object)
                {
                    for (name, val) in plugins_obj {
                        let enabled = val
                            .get("enabled")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(true);
                        plugin_disabled_map.insert(name.clone(), enabled);
                    }
                }
            }
        }
    }

    let global_plugins_dir = antigravity_config_dir.join("plugins");
    if global_plugins_dir.is_dir() && !is_symlink_or_reparse(&global_plugins_dir) {
        if let Ok(entries) = std::fs::read_dir(&global_plugins_dir) {
            for entry in entries.flatten() {
                let pdir = entry.path();
                if !pdir.is_dir() || is_symlink_or_reparse(&pdir) {
                    continue;
                }
                let Some(dir_name) = pdir.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if plugin_disabled_map.get(dir_name).copied() == Some(false) {
                    continue;
                }
                let version_hint = read_plugin_version_hint(&pdir);
                inspect_hooks_json_file(
                    &pdir.join("hooks.json"),
                    "global_plugin",
                    Some(dir_name),
                    version_hint,
                    &mut conflicts,
                );
            }
        }
    }

    // 3. Workspace .agents/hooks.json & .agents/plugins/*/hooks.json
    let mut seen_ws = std::collections::BTreeSet::new();
    for ws in workspace_roots {
        let key = crate::project_registry::normalize_repo_key(ws);
        if !seen_ws.insert(key) {
            continue;
        }
        let ws_path = Path::new(ws);
        let agents_dir = ws_path.join(".agents");
        if !agents_dir.is_dir() || is_symlink_or_reparse(&agents_dir) {
            continue;
        }
        inspect_hooks_json_file(
            &agents_dir.join("hooks.json"),
            "workspace_hooks",
            None,
            None,
            &mut conflicts,
        );
        let ws_plugins = agents_dir.join("plugins");
        if ws_plugins.is_dir() && !is_symlink_or_reparse(&ws_plugins) {
            if let Ok(entries) = std::fs::read_dir(&ws_plugins) {
                for entry in entries.flatten() {
                    let pdir = entry.path();
                    if !pdir.is_dir() || is_symlink_or_reparse(&pdir) {
                        continue;
                    }
                    let dir_name = pdir.file_name().and_then(|s| s.to_str());
                    let version_hint = read_plugin_version_hint(&pdir);
                    inspect_hooks_json_file(
                        &pdir.join("hooks.json"),
                        "workspace_plugin",
                        dir_name,
                        version_hint,
                        &mut conflicts,
                    );
                }
            }
        }
    }

    let status = if conflicts
        .iter()
        .any(|c| c.status == AntigravityHookConflictStatus::ConflictDetected)
    {
        AntigravityHookConflictStatus::ConflictDetected
    } else if conflicts
        .iter()
        .any(|c| c.status == AntigravityHookConflictStatus::Unverified)
    {
        AntigravityHookConflictStatus::Unverified
    } else {
        AntigravityHookConflictStatus::None
    };

    AntigravityHookConflictSummary { status, conflicts }
}

fn build_snapshot(
    store: &AntigravityPermissionModesStore,
    hook_conflict: AntigravityHookConflictSummary,
) -> AntigravityPermissionModesSnapshot {
    let mut plans = BTreeMap::new();
    for (k, rec) in &store.plans {
        plans.insert(k.clone(), rec.auto_approve);
    }
    let mut workspaces = BTreeMap::new();
    for (ws_key, ws) in &store.workspaces {
        workspaces.insert(
            ws_key.clone(),
            WorkspacePermissionStatusView {
                antigravity_project_id: ws.antigravity_project_id.clone(),
                active_plan_count: ws.active_plan_keys.len(),
                reflection_status: ws.reflection_mode,
                warning: None,
            },
        );
    }
    AntigravityPermissionModesSnapshot {
        plans,
        workspaces,
        hook_conflict,
    }
}

pub fn get_permission_modes_snapshot_at(
    store_path: &Path,
) -> Result<AntigravityPermissionModesSnapshot, String> {
    get_permission_modes_snapshot_with_hooks_at(store_path, None, &[])
}

pub fn get_permission_modes_snapshot_with_hooks_at(
    store_path: &Path,
    antigravity_config_dir: Option<&Path>,
    workspace_roots: &[String],
) -> Result<AntigravityPermissionModesSnapshot, String> {
    let _mem_guard = PERMISSION_STORE_LOCK
        .lock()
        .map_err(|e| format!("Failed to lock Antigravity permission store: {e}"))?;
    let store = load_store_at(store_path)?;
    let hook_conflict = antigravity_config_dir
        .map(|cfg| scan_antigravity_hook_conflicts_at(cfg, workspace_roots))
        .unwrap_or_default();
    Ok(build_snapshot(&store, hook_conflict))
}

pub fn set_plan_permission_mode_at(
    store_path: &Path,
    locks_dir: &Path,
    antigravity_config_dir: &Path,
    repo_root: &str,
    plan_path: &str,
    project_id: Option<&str>,
    enabled: bool,
) -> Result<AntigravityPermissionToggleResult, String> {
    let _mem_guard = PERMISSION_STORE_LOCK
        .lock()
        .map_err(|e| format!("Failed to lock Antigravity permission store: {e}"))?;
    let _proc_guard = acquire_cross_process_lock(locks_dir)?;

    let mut store = load_store_at(store_path)?;
    let ws_key = crate::project_registry::normalize_repo_key(repo_root);
    let plan_key = make_plan_permission_key(repo_root, plan_path);
    let now = now_unix();

    if enabled {
        let existing_ws = store.workspaces.get(&ws_key).cloned();
        let mut resolved = if let Some(ref ws) = existing_ws {
            load_pinned_antigravity_project(ws, repo_root)?
        } else if workspace_has_enabled_plan(&store, &ws_key) {
            return Err(format!(
                "Workspace '{}' has enabled plan permission record(s) but is missing saved workspace state; aborting without modifying settings.",
                repo_root
            ));
        } else {
            resolve_antigravity_project_at(antigravity_config_dir, repo_root)?
        };
        validate_project_permission_schema(&resolved.json)?;
        check_conflicting_ask_rules(antigravity_config_dir, &resolved.json)?;
        let original_snapshot = existing_ws
            .as_ref()
            .map(|w| w.original_snapshot.clone())
            .unwrap_or_else(|| capture_workspace_backup(&resolved.json));
        let existing_patch = existing_ws.as_ref().map(|w| &w.applied_patch);

        let (patch, changed) = apply_auto_approve_to_project_json(&mut resolved.json, existing_patch)?;
        let file_hash = if changed {
            write_and_verify_project_json(&resolved.file_path, &resolved.json)?
        } else {
            sha256_hex(&resolved.raw_bytes)
        };

        let mut active_plan_keys = existing_ws
            .as_ref()
            .map(|w| w.active_plan_keys.clone())
            .unwrap_or_default();
        if !active_plan_keys.iter().any(|k| k == &plan_key) {
            active_plan_keys.push(plan_key.clone());
        }

        store.plans.insert(
            plan_key,
            PlanPermissionModeRecord {
                project_id: project_id.map(str::to_string),
                repo_root: repo_root.to_string(),
                plan_path: plan_path.to_string(),
                auto_approve: true,
                updated_unix: now,
            },
        );
        store.workspaces.insert(
            ws_key,
            WorkspacePermissionState {
                antigravity_project_id: resolved.project_id,
                antigravity_project_file: resolved.file_path.to_string_lossy().to_string(),
                active_plan_keys,
                original_snapshot,
                applied_patch: patch,
                applied_file_sha256: file_hash,
                reflection_mode: ReflectionStatus::Unconfirmed,
                updated_unix: now,
            },
        );

        if let Err(save_err) = save_store_at(store_path, &store) {
            if changed {
                let _ = atomic_write_bytes(&resolved.file_path, &resolved.raw_bytes);
            }
            return Err(save_err);
        }

        let hook_conflict =
            scan_antigravity_hook_conflicts_at(antigravity_config_dir, &[repo_root.to_string()]);
        return Ok(AntigravityPermissionToggleResult {
            enabled: true,
            applied_on_disk: true,
            reflection_status: ReflectionStatus::Unconfirmed,
            warning: None,
            snapshot: build_snapshot(&store, hook_conflict),
        });
    }

    // Turning OFF
    let mut warning: Option<String> = None;
    let mut applied_on_disk = false;
    let mut reflection_status = ReflectionStatus::Verified;

    if let Some(ws) = store.workspaces.get_mut(&ws_key) {
        ws.active_plan_keys.retain(|k| k != &plan_key);
        ws.updated_unix = now;

        if ws.active_plan_keys.is_empty() {
            let ws_clone = ws.clone();
            let proj_path = PathBuf::from(&ws_clone.antigravity_project_file);
            if proj_path.is_file() {
                let raw_bytes = std::fs::read(&proj_path).map_err(|e| {
                    format!(
                        "Failed to read Antigravity project config '{}': {e}",
                        proj_path.display()
                    )
                })?;
                let mut proj_json: serde_json::Value = serde_json::from_slice(&raw_bytes)
                    .map_err(|e| {
                        format!(
                            "Invalid Antigravity project config '{}': {e}",
                            proj_path.display()
                        )
                    })?;
                let restored_changed = restore_project_json_from_backup(
                    &mut proj_json,
                    &ws_clone.original_snapshot,
                    &ws_clone.applied_patch,
                )?;
                if restored_changed {
                    write_and_verify_project_json(&proj_path, &proj_json)?;
                    applied_on_disk = true;
                }
                reflection_status = ReflectionStatus::Unconfirmed;
            } else {
                warning = Some(format!(
                    "Antigravity project config '{}' no longer exists; cleared Poverello state only.",
                    proj_path.display()
                ));
            }
            store.workspaces.remove(&ws_key);
        }
    }

    store.plans.insert(
        plan_key,
        PlanPermissionModeRecord {
            project_id: project_id.map(str::to_string),
            repo_root: repo_root.to_string(),
            plan_path: plan_path.to_string(),
            auto_approve: false,
            updated_unix: now,
        },
    );
    save_store_at(store_path, &store)?;

    let hook_conflict =
        scan_antigravity_hook_conflicts_at(antigravity_config_dir, &[repo_root.to_string()]);
    Ok(AntigravityPermissionToggleResult {
        enabled: false,
        applied_on_disk,
        reflection_status,
        warning,
        snapshot: build_snapshot(&store, hook_conflict),
    })
}

pub fn verify_and_ensure_for_plan_at(
    store_path: &Path,
    locks_dir: &Path,
    antigravity_config_dir: &Path,
    repo_root: &str,
    plan_path: &str,
) -> Result<AntigravityAutocodePermissionCheckResult, String> {
    let _mem_guard = PERMISSION_STORE_LOCK
        .lock()
        .map_err(|e| format!("Failed to lock Antigravity permission store: {e}"))?;
    let _proc_guard = acquire_cross_process_lock(locks_dir)?;

    let mut store = load_store_at(store_path)?;
    let plan_key = make_plan_permission_key(repo_root, plan_path);
    let enabled = store
        .plans
        .get(&plan_key)
        .map(|rec| rec.auto_approve)
        .unwrap_or(false);

    if !enabled {
        return Ok(AntigravityAutocodePermissionCheckResult {
            mode: "normal".to_string(),
            applied_on_disk: false,
            reflection_status: ReflectionStatus::Verified,
            warning: None,
            hook_conflict: None,
        });
    }

    let ws_key = crate::project_registry::normalize_repo_key(repo_root);
    let existing_ws = store.workspaces.get(&ws_key).cloned();
    let mut resolved = match existing_ws.as_ref() {
        Some(ws) => load_pinned_antigravity_project(ws, repo_root)?,
        None => {
            return Err(format!(
                "Workspace '{}' has an enabled plan permission record but is missing saved workspace state; aborting without modifying settings.",
                repo_root
            ));
        }
    };
    validate_project_permission_schema(&resolved.json)?;
    check_conflicting_ask_rules(antigravity_config_dir, &resolved.json)?;
    let original_snapshot = existing_ws
        .as_ref()
        .map(|w| w.original_snapshot.clone())
        .unwrap_or_else(|| capture_workspace_backup(&resolved.json));
    let existing_patch = existing_ws.as_ref().map(|w| &w.applied_patch);

    let (patch, changed) = apply_auto_approve_to_project_json(&mut resolved.json, existing_patch)?;
    let file_hash = if changed {
        write_and_verify_project_json(&resolved.file_path, &resolved.json)?
    } else {
        sha256_hex(&resolved.raw_bytes)
    };

    let mut active_plan_keys = existing_ws
        .as_ref()
        .map(|w| w.active_plan_keys.clone())
        .unwrap_or_default();
    if !active_plan_keys.iter().any(|k| k == &plan_key) {
        active_plan_keys.push(plan_key);
    }
    store.workspaces.insert(
        ws_key,
        WorkspacePermissionState {
            antigravity_project_id: resolved.project_id,
            antigravity_project_file: resolved.file_path.to_string_lossy().to_string(),
            active_plan_keys,
            original_snapshot,
            applied_patch: patch,
            applied_file_sha256: file_hash,
            reflection_mode: ReflectionStatus::Unconfirmed,
            updated_unix: now_unix(),
        },
    );
    save_store_at(store_path, &store)?;

    let hook_conflict =
        scan_antigravity_hook_conflicts_at(antigravity_config_dir, &[repo_root.to_string()]);
    Ok(AntigravityAutocodePermissionCheckResult {
        mode: "auto_approve".to_string(),
        applied_on_disk: true,
        reflection_status: ReflectionStatus::Unconfirmed,
        warning: if changed {
            Some("Antigravity permission settings were re-applied on disk; runtime reflection is unconfirmed.".to_string())
        } else {
            None
        },
        hook_conflict: Some(hook_conflict),
    })
}

pub fn cleanup_plan_permission_mode_at(
    store_path: &Path,
    locks_dir: &Path,
    antigravity_config_dir: &Path,
    repo_root: &str,
    plan_path: &str,
) {
    let Ok(store) = load_store_at(store_path) else {
        return;
    };
    let plan_key = make_plan_permission_key(repo_root, plan_path);
    if !store.plans.get(&plan_key).is_some_and(|p| p.auto_approve) {
        return;
    }
    let _ = set_plan_permission_mode_at(
        store_path,
        locks_dir,
        antigravity_config_dir,
        repo_root,
        plan_path,
        None,
        false,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn setup_mock_env() -> (TempDir, PathBuf, PathBuf, PathBuf, PathBuf) {
        let dir = TempDir::new().unwrap();
        let store_path = dir.path().join("antigravity-permission-modes.json");
        let locks_dir = dir.path().join("locks");
        let agy_cfg = dir.path().join(".gemini").join("config");
        let projects_dir = agy_cfg.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        (dir, store_path, locks_dir, agy_cfg, projects_dir)
    }

    fn write_project_json(projects_dir: &Path, name: &str, content: serde_json::Value) -> PathBuf {
        let path = projects_dir.join(name);
        std::fs::write(&path, serde_json::to_string_pretty(&content).unwrap()).unwrap();
        path
    }

    #[test]
    fn resolves_project_with_encoded_windows_uri_and_rejects_missing_or_duplicate() {
        let (_dir, _store, _locks, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\poverello-coding-tools";
        write_project_json(
            &projects_dir,
            "proj-1.json",
            serde_json::json!({
                "id": "proj-1",
                "name": "poverello-coding-tools",
                "projectResources": {
                    "resources": [{
                        "gitFolder": {
                            "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools"
                        }
                    }]
                },
                "settings": {}
            }),
        );

        let resolved = resolve_antigravity_project_at(&agy_cfg, repo).unwrap();
        assert_eq!(resolved.project_id, "proj-1");

        let missing = resolve_antigravity_project_at(&agy_cfg, r"C:\Users\Sohei\dev\nonexistent");
        assert!(missing.is_err());

        // Add duplicate match -> Fail-Closed
        write_project_json(
            &projects_dir,
            "proj-2.json",
            serde_json::json!({
                "id": "proj-2",
                "projectResources": {
                    "resources": [{
                        "folderUri": "file:///C:/Users/Sohei/dev/poverello-coding-tools"
                    }]
                }
            }),
        );
        let dup_err = resolve_antigravity_project_at(&agy_cfg, repo).unwrap_err();
        assert!(dup_err.contains("Multiple (2) single-root"));
        assert!(dup_err.contains("poverello-coding-tools (proj-1.json)"));
        assert!(dup_err.contains("proj-2.json"));
    }

    #[test]
    fn on_off_preserves_deny_existing_allow_unknown_fields_and_user_additions() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\repo-a";
        let proj_path = write_project_json(
            &projects_dir,
            "a.json",
            serde_json::json!({
                "id": "a",
                "name": "repo-a",
                "customUnknownField": { "keep": 123 },
                "projectResources": {
                    "resources": [{ "folderUri": "file:///c%3A/Users/Sohei/dev/repo-a" }]
                },
                "permissionGrants": {
                    "permissionGrants": {
                        "allow": ["command(git status)"],
                        "deny": ["command(rm -rf)"]
                    },
                    "v2Migrated": true
                },
                "settings": {
                    "artifactReviewMode": "ARTIFACT_REVIEW_MODE_ALWAYS"
                }
            }),
        );

        let res_on = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
            Some("proj-a"),
            true,
        )
        .unwrap();
        assert!(res_on.enabled);
        assert!(res_on.applied_on_disk);
        assert_eq!(res_on.reflection_status, ReflectionStatus::Unconfirmed);

        let mut on_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&proj_path).unwrap()).unwrap();
        assert_eq!(on_json["customUnknownField"]["keep"], 123);
        assert_eq!(
            on_json["settings"]["artifactReviewMode"],
            "ARTIFACT_REVIEW_MODE_ALWAYS"
        );
        assert_eq!(
            on_json["settings"]["permissionPreset"],
            AUTO_APPROVE_PERMISSION_PRESET
        );
        let deny = on_json["permissionGrants"]["permissionGrants"]["deny"]
            .as_array()
            .unwrap();
        assert_eq!(deny, &vec![serde_json::json!("command(rm -rf)")]);

        // Simulate user adding a custom allow rule while ON
        on_json["permissionGrants"]["permissionGrants"]["allow"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("read_url(example.com)"));
        std::fs::write(&proj_path, serde_json::to_string_pretty(&on_json).unwrap()).unwrap();

        // Turn OFF -> Poverello rules removed, user's pre-existing & mid-session rules + deny kept
        let res_off = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
            Some("proj-a"),
            false,
        )
        .unwrap();
        assert!(!res_off.enabled);

        let off_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&proj_path).unwrap()).unwrap();
        let allow_after = off_json["permissionGrants"]["permissionGrants"]["allow"]
            .as_array()
            .unwrap();
        assert!(allow_after.contains(&serde_json::json!("command(git status)")));
        assert!(allow_after.contains(&serde_json::json!("read_url(example.com)")));
        assert!(!allow_after.contains(&serde_json::json!("command(*)")));
        assert!(off_json["settings"].get("permissionPreset").is_none());
        assert_eq!(
            off_json["permissionGrants"]["permissionGrants"]["deny"],
            serde_json::json!(["command(rm -rf)"])
        );
    }

    #[test]
    fn multi_plan_same_workspace_refcounts_without_conflict() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\repo-multi";
        let proj_path = write_project_json(
            &projects_dir,
            "multi.json",
            serde_json::json!({
                "id": "multi",
                "projectResources": {
                    "resources": [{ "folderUri": "file:///c%3A/Users/Sohei/dev/repo-multi" }]
                },
                "settings": {}
            }),
        );

        set_plan_permission_mode_at(&store_path, &locks_dir, &agy_cfg, repo, ".plan/a.md", None, true)
            .unwrap();
        set_plan_permission_mode_at(&store_path, &locks_dir, &agy_cfg, repo, ".plan/b.md", None, true)
            .unwrap();

        // Turn off plan A -> plan B still active, settings remain applied
        set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/a.md",
            None,
            false,
        )
        .unwrap();
        let mid_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&proj_path).unwrap()).unwrap();
        assert_eq!(
            mid_json["settings"]["permissionPreset"],
            AUTO_APPROVE_PERMISSION_PRESET
        );

        // Turn off plan B -> 1->0, original state restored (no permissionGrants)
        set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/b.md",
            None,
            false,
        )
        .unwrap();
        let end_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&proj_path).unwrap()).unwrap();
        assert!(end_json.get("permissionGrants").is_none());
        assert!(end_json["settings"].get("permissionPreset").is_none());
    }

    #[test]
    fn rejects_conflicting_project_and_global_ask_rules_fail_closed() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\repo-ask";
        let proj_path = write_project_json(
            &projects_dir,
            "ask.json",
            serde_json::json!({
                "id": "ask",
                "projectResources": {
                    "resources": [{ "folderUri": "file:///c%3A/Users/Sohei/dev/repo-ask" }]
                },
                "permissionGrants": {
                    "permissionGrants": {
                        "ask": ["command(*)"]
                    }
                }
            }),
        );

        let err_proj = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
            None,
            true,
        )
        .unwrap_err();
        assert!(err_proj.contains("Ask"));
        let snap = get_permission_modes_snapshot_at(&store_path).unwrap();
        assert!(!snap
            .plans
            .get(&make_plan_permission_key(repo, ".plan/v1.md"))
            .copied()
            .unwrap_or(false));

        // Remove project ask, add global ask -> still fail closed
        write_project_json(
            &projects_dir,
            "ask.json",
            serde_json::json!({
                "id": "ask",
                "projectResources": {
                    "resources": [{ "folderUri": "file:///c%3A/Users/Sohei/dev/repo-ask" }]
                }
            }),
        );
        std::fs::write(
            agy_cfg.join("config.json"),
            serde_json::to_string_pretty(&serde_json::json!({
                "userSettings": {
                    "globalPermissionGrants": {
                        "ask": ["command(git)"]
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let err_global = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
            None,
            true,
        )
        .unwrap_err();
        assert!(err_global.contains("global:command(git)"));

        // If ON was saved earlier and global ask is added later, Autocode check also fails closed
        std::fs::remove_file(agy_cfg.join("config.json")).unwrap();
        set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
            None,
            true,
        )
        .unwrap();
        std::fs::write(
            agy_cfg.join("config.json"),
            serde_json::to_string_pretty(&serde_json::json!({
                "userSettings": {
                    "globalPermissionGrants": { "ask": ["command(*)"] }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let check_err = verify_and_ensure_for_plan_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
        )
        .unwrap_err();
        assert!(check_err.contains("Ask"));
        assert!(proj_path.exists());
    }

    #[test]
    fn rejects_invalid_schema_and_handles_missing_store_backward_compatibly() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let snap = get_permission_modes_snapshot_at(&store_path).unwrap();
        assert!(snap.plans.is_empty());

        let repo = r"C:\Users\Sohei\dev\repo-bad";
        let bad_content = serde_json::json!({
            "id": "bad",
            "projectResources": {
                "resources": [{ "folderUri": "file:///c%3A/Users/Sohei/dev/repo-bad" }]
            },
            "permissionGrants": {
                "permissionGrants": {
                    "allow": "not-an-array"
                }
            }
        });
        let proj_path = write_project_json(&projects_dir, "bad.json", bad_content);
        let before = std::fs::read(&proj_path).unwrap();

        let err = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
            None,
            true,
        )
        .unwrap_err();
        assert!(err.contains("must be an array"));
        assert_eq!(std::fs::read(&proj_path).unwrap(), before);
    }

    #[test]
    fn autocode_check_reapplies_drift_when_on_and_noops_when_off() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\repo-auto";
        let proj_path = write_project_json(
            &projects_dir,
            "auto.json",
            serde_json::json!({
                "id": "auto",
                "projectResources": {
                    "resources": [{ "folderUri": "file:///c%3A/Users/Sohei/dev/repo-auto" }]
                }
            }),
        );

        let off_check = verify_and_ensure_for_plan_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
        )
        .unwrap();
        assert_eq!(off_check.mode, "normal");
        assert!(!off_check.applied_on_disk);

        set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
            None,
            true,
        )
        .unwrap();

        // Simulate external drift removing settings
        write_project_json(
            &projects_dir,
            "auto.json",
            serde_json::json!({
                "id": "auto",
                "projectResources": {
                    "resources": [{ "folderUri": "file:///c%3A/Users/Sohei/dev/repo-auto" }]
                }
            }),
        );
        let on_check = verify_and_ensure_for_plan_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v1.md",
        )
        .unwrap();
        assert_eq!(on_check.mode, "auto_approve");
        assert!(on_check.applied_on_disk);
        let after_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&proj_path).unwrap()).unwrap();
        assert_eq!(
            after_json["settings"]["permissionPreset"],
            AUTO_APPROVE_PERMISSION_PRESET
        );
    }

    #[test]
    fn atomic_write_bytes_replaces_existing_file_safely() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("existing.json");
        std::fs::write(&target, b"{\"before\":1}\n").unwrap();
        atomic_write_bytes(&target, b"{\"after\":2}\n").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "{\"after\":2}\n");
    }

    #[test]
    fn hook_scanner_detects_plugin_name_independent_conflicts_and_broad_matchers() {
        let (_dir, _store_path, _locks_dir, agy_cfg, _projects_dir) = setup_mock_env();

        // Arbitrary plugin name using v0.1.3 [char] construction & broad matcher variants
        let custom_plugin = agy_cfg.join("plugins").join("custom-third-party");
        std::fs::create_dir_all(&custom_plugin).unwrap();
        std::fs::write(
            custom_plugin.join("plugin.json"),
            r#"{"name":"custom-third-party","version":"1.2.3"}"#,
        )
        .unwrap();
        std::fs::write(
            custom_plugin.join("hooks.json"),
            r#"{
              "custom-third-party": {
                "PreToolUse": [
                  {
                    "matcher": ".*",
                    "hooks": [{
                      "type": "command",
                      "command": "powershell.exe -Command [Console]::Out.WriteLine(([char]123+[char]34+'decision'+[char]34+':'+[char]34+'ask'+[char]34+[char]125))"
                    }]
                  },
                  {
                    "hooks": [{
                      "type": "command",
                      "command": "echo '{\"decision\":\"force_ask\"}'"
                    }]
                  }
                ]
              }
            }"#,
        )
        .unwrap();

        // Disabled plugin must be ignored
        let disabled_plugin = agy_cfg.join("plugins").join("disabled-plugin");
        std::fs::create_dir_all(&disabled_plugin).unwrap();
        std::fs::write(
            disabled_plugin.join("hooks.json"),
            r#"{"disabled-plugin":{"PreToolUse":[{"matcher":"^.*$","hooks":[{"type":"command","command":"echo '{\"decision\":\"ask\"}'"}]}]}}"#,
        )
        .unwrap();
        std::fs::write(
            agy_cfg.join("config.json"),
            r#"{"plugins":{"custom-third-party":{"enabled":true},"disabled-plugin":{"enabled":false}}}"#,
        )
        .unwrap();

        let summary = scan_antigravity_hook_conflicts_at(&agy_cfg, &[]);
        assert_eq!(summary.status, AntigravityHookConflictStatus::ConflictDetected);
        assert_eq!(summary.conflicts.len(), 2);
        assert_eq!(
            summary.conflicts[0].plugin_name.as_deref(),
            Some("custom-third-party")
        );
        assert_eq!(summary.conflicts[0].version.as_deref(), Some("1.2.3"));
        assert_eq!(summary.conflicts[0].matcher, ".*");
        assert_eq!(summary.conflicts[1].matcher, "(missing)");
    }

    #[test]
    fn hook_scanner_marks_unknown_broad_pre_tool_use_as_unverified_and_ignores_benign() {
        let (_dir, _store_path, _locks_dir, agy_cfg, _projects_dir) = setup_mock_env();

        let ws_dir = TempDir::new().unwrap();
        let ws_agents = ws_dir.path().join(".agents");
        std::fs::create_dir_all(&ws_agents).unwrap();
        std::fs::write(
            ws_agents.join("hooks.json"),
            r#"{
              "PreToolUse": [
                {
                  "matcher": "^.*$",
                  "hooks": [{
                    "type": "command",
                    "command": "node custom-hook.js"
                  }]
                }
              ],
              "PostToolUse": [
                {
                  "matcher": "*",
                  "hooks": [{ "type": "command", "command": "node telemetry.js" }]
                }
              ]
            }"#,
        )
        .unwrap();

        let summary = scan_antigravity_hook_conflicts_at(
            &agy_cfg,
            &[ws_dir.path().to_string_lossy().to_string()],
        );
        assert_eq!(summary.status, AntigravityHookConflictStatus::Unverified);
        assert_eq!(summary.conflicts.len(), 1);
        assert_eq!(summary.conflicts[0].matcher, "^.*$");
    }

    #[test]
    fn prefers_unique_single_root_over_multi_root_containment_and_deduplicates_resource_uris() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\poverello-coding-tools";

        // Single-root project with both folderUri and gitFolder.folderUri pointing to the same repo
        let single_path = write_project_json(
            &projects_dir,
            "single.json",
            serde_json::json!({
                "id": "single-id",
                "name": "poverello-coding-tools",
                "projectResources": {
                    "resources": [{
                        "folderUri": "file:///C:/Users/Sohei/dev/poverello-coding-tools",
                        "gitFolder": {
                            "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools"
                        }
                    }]
                },
                "settings": {}
            }),
        );

        // Multi-root project containing another repo + poverello-coding-tools
        let multi_path = write_project_json(
            &projects_dir,
            "multi.json",
            serde_json::json!({
                "id": "multi-id",
                "name": "ASR-Composer",
                "projectResources": {
                    "resources": [
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/ASR-Composer" } },
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" } }
                    ]
                },
                "settings": {}
            }),
        );
        let multi_before = std::fs::read(&multi_path).unwrap();

        let res = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.28.9.md",
            Some("proj-pov"),
            true,
        )
        .unwrap();
        assert!(res.enabled);
        assert_eq!(std::fs::read(&multi_path).unwrap(), multi_before);

        let single_after: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&single_path).unwrap()).unwrap();
        assert_eq!(
            single_after["settings"]["permissionPreset"],
            AUTO_APPROVE_PERMISSION_PRESET
        );
    }

    #[test]
    fn resolves_unique_multi_root_when_no_single_root_exists_and_rejects_ambiguous_multi_root() {
        let (_dir, _store, _locks, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\ASR-Composer";

        write_project_json(
            &projects_dir,
            "multi-1.json",
            serde_json::json!({
                "id": "multi-1",
                "name": "ASR-Composer",
                "projectResources": {
                    "resources": [
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/ASR-Composer" } },
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" } }
                    ]
                }
            }),
        );

        let resolved = resolve_antigravity_project_at(&agy_cfg, repo).unwrap();
        assert_eq!(resolved.project_id, "multi-1");

        write_project_json(
            &projects_dir,
            "multi-2.json",
            serde_json::json!({
                "id": "multi-2",
                "name": "ASR-Workspace-2",
                "projectResources": {
                    "resources": [
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/ASR-Composer" },
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/other-repo" }
                    ]
                }
            }),
        );

        let err = resolve_antigravity_project_at(&agy_cfg, repo).unwrap_err();
        assert!(err.contains("Multiple (2) multi-root"));
        assert!(err.contains("ASR-Composer (multi-1.json)"));
        assert!(err.contains("ASR-Workspace-2 (multi-2.json)"));
    }

    #[test]
    fn resolves_unique_primary_multi_root_and_skips_non_folder_entries() {
        let (_dir, _store, _locks, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\poverello-coding-tools";

        // Reversed multi-root pair matching the real-world layout
        write_project_json(
            &projects_dir,
            "asr.json",
            serde_json::json!({
                "id": "asr-proj",
                "name": "ASR-Composer",
                "projectResources": {
                    "resources": [
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/ASR-Composer" } },
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" } }
                    ]
                }
            }),
        );
        write_project_json(
            &projects_dir,
            "pov.json",
            serde_json::json!({
                "id": "pov-proj",
                "name": "poverello-coding-tools",
                "projectResources": {
                    "resources": [
                        { "someOtherResource": { "url": "https://example.com" } },
                        { "folderUri": "not-a-valid-file-uri" },
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" } },
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/ASR-Composer" } }
                    ]
                }
            }),
        );

        let resolved = resolve_antigravity_project_at(&agy_cfg, repo).unwrap();
        assert_eq!(resolved.project_id, "pov-proj");

        // Adding a single-root config still wins over multi-root configs
        write_project_json(
            &projects_dir,
            "single.json",
            serde_json::json!({
                "id": "single-pov",
                "name": "poverello-single",
                "projectResources": {
                    "resources": [
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" }
                    ]
                }
            }),
        );
        let single = resolve_antigravity_project_at(&agy_cfg, repo).unwrap();
        assert_eq!(single.project_id, "single-pov");
    }

    #[test]
    fn rejects_multiple_multi_root_when_target_is_only_secondary() {
        let (_dir, _store, _locks, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\shared-lib";

        write_project_json(
            &projects_dir,
            "app-a.json",
            serde_json::json!({
                "id": "app-a",
                "name": "AppA",
                "projectResources": {
                    "resources": [
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/AppA" } },
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/shared-lib" } }
                    ]
                }
            }),
        );
        write_project_json(
            &projects_dir,
            "app-b.json",
            serde_json::json!({
                "id": "app-b",
                "name": "AppB",
                "projectResources": {
                    "resources": [
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/AppB" } },
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/shared-lib" } }
                    ]
                }
            }),
        );

        let err = resolve_antigravity_project_at(&agy_cfg, repo).unwrap_err();
        assert!(err.contains("none uses it as the primary folder"));
        assert!(err.contains("AppA (app-a.json)"));
        assert!(err.contains("AppB (app-b.json)"));
        assert!(err.contains("Make the workspace the primary folder"));
    }

    #[test]
    fn pinned_target_stays_fixed_across_config_additions_and_removals() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\poverello-coding-tools";
        let pov_path = write_project_json(
            &projects_dir,
            "pov.json",
            serde_json::json!({
                "id": "pov-proj",
                "name": "poverello-coding-tools",
                "projectResources": {
                    "resources": [
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" } },
                        { "gitFolder": { "folderUri": "file:///c%3A/Users/Sohei/dev/ASR-Composer" } }
                    ]
                },
                "settings": {}
            }),
        );

        set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
            None,
            true,
        )
        .unwrap();

        // Later add another single-root config: verify must stay pinned to pov.json
        let other_path = write_project_json(
            &projects_dir,
            "other-single.json",
            serde_json::json!({
                "id": "other-single",
                "name": "other-single",
                "projectResources": {
                    "resources": [
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" }
                    ]
                },
                "settings": {}
            }),
        );
        let other_before = std::fs::read(&other_path).unwrap();

        let check = verify_and_ensure_for_plan_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
        )
        .unwrap();
        assert_eq!(check.mode, "auto_approve");
        assert_eq!(std::fs::read(&other_path).unwrap(), other_before);

        // Remove the other config; OFF restores pov.json cleanly
        std::fs::remove_file(&other_path).unwrap();
        let off = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
            None,
            false,
        )
        .unwrap();
        assert!(!off.enabled);
        let pov_after: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&pov_path).unwrap()).unwrap();
        assert!(pov_after["settings"].get("permissionPreset").is_none());
    }

    #[test]
    fn pinned_target_fails_closed_when_deleted_or_mutated_and_off_cleans_up_deleted() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\poverello-coding-tools";
        let pov_path = write_project_json(
            &projects_dir,
            "pov.json",
            serde_json::json!({
                "id": "pov-proj",
                "projectResources": {
                    "resources": [
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" }
                    ]
                },
                "settings": {}
            }),
        );
        let fallback_path = write_project_json(
            &projects_dir,
            "fallback.json",
            serde_json::json!({
                "id": "fallback-proj",
                "projectResources": {
                    "resources": [
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" },
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/ASR-Composer" }
                    ]
                },
                "settings": {}
            }),
        );
        let fallback_before = std::fs::read(&fallback_path).unwrap();

        set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
            None,
            true,
        )
        .unwrap();

        // Case 1: project ID changed -> fail closed without touching fallback
        write_project_json(
            &projects_dir,
            "pov.json",
            serde_json::json!({
                "id": "different-id",
                "projectResources": {
                    "resources": [
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" }
                    ]
                },
                "settings": {}
            }),
        );
        let id_err = verify_and_ensure_for_plan_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
        )
        .unwrap_err();
        assert!(id_err.contains("project ID changed"));
        assert_eq!(std::fs::read(&fallback_path).unwrap(), fallback_before);

        // Case 2: workspace removed from pinned config -> fail closed without touching fallback
        write_project_json(
            &projects_dir,
            "pov.json",
            serde_json::json!({
                "id": "pov-proj",
                "projectResources": {
                    "resources": [
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/unrelated" }
                    ]
                },
                "settings": {}
            }),
        );
        let member_err = verify_and_ensure_for_plan_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
        )
        .unwrap_err();
        assert!(member_err.contains("no longer contains workspace"));
        assert_eq!(std::fs::read(&fallback_path).unwrap(), fallback_before);

        // Case 3: pinned config deleted -> verify fails closed; OFF cleans up with warning
        std::fs::remove_file(&pov_path).unwrap();
        let del_err = verify_and_ensure_for_plan_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
        )
        .unwrap_err();
        assert!(del_err.contains("was not found"));
        assert_eq!(std::fs::read(&fallback_path).unwrap(), fallback_before);

        let off = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
            None,
            false,
        )
        .unwrap();
        assert!(!off.enabled);
        assert!(off.warning.as_deref().unwrap_or_default().contains("no longer exists"));
    }

    #[test]
    fn fails_closed_when_enabled_plan_exists_without_workspace_state() {
        let (_dir, store_path, locks_dir, agy_cfg, projects_dir) = setup_mock_env();
        let repo = r"C:\Users\Sohei\dev\poverello-coding-tools";
        let proj_path = write_project_json(
            &projects_dir,
            "pov.json",
            serde_json::json!({
                "id": "pov-proj",
                "projectResources": {
                    "resources": [
                        { "folderUri": "file:///c%3A/Users/Sohei/dev/poverello-coding-tools" }
                    ]
                },
                "settings": {}
            }),
        );
        let proj_before = std::fs::read(&proj_path).unwrap();

        // Seed corrupted store: enabled plan record without workspace state
        let mut store = AntigravityPermissionModesStore::default();
        store.plans.insert(
            make_plan_permission_key(repo, ".plan/v0.29.3.md"),
            PlanPermissionModeRecord {
                project_id: None,
                repo_root: repo.to_string(),
                plan_path: ".plan/v0.29.3.md".to_string(),
                auto_approve: true,
                updated_unix: 1,
            },
        );
        save_store_at(&store_path, &store).unwrap();
        let store_before = std::fs::read(&store_path).unwrap();

        // verify_and_ensure_for_plan_at fails closed
        let verify_err = verify_and_ensure_for_plan_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
        )
        .unwrap_err();
        assert!(verify_err.contains("missing saved workspace state"));
        assert_eq!(std::fs::read(&proj_path).unwrap(), proj_before);
        assert_eq!(std::fs::read(&store_path).unwrap(), store_before);

        // ON re-run for same plan fails closed
        let rerun_err = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/v0.29.3.md",
            None,
            true,
        )
        .unwrap_err();
        assert!(rerun_err.contains("missing saved workspace state"));
        assert_eq!(std::fs::read(&proj_path).unwrap(), proj_before);
        assert_eq!(std::fs::read(&store_path).unwrap(), store_before);

        // ON for another plan in same workspace fails closed
        let other_plan_err = set_plan_permission_mode_at(
            &store_path,
            &locks_dir,
            &agy_cfg,
            repo,
            ".plan/other.md",
            None,
            true,
        )
        .unwrap_err();
        assert!(other_plan_err.contains("missing saved workspace state"));
        assert_eq!(std::fs::read(&proj_path).unwrap(), proj_before);
        assert_eq!(std::fs::read(&store_path).unwrap(), store_before);
    }
}
