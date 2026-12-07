use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use crate::orchestrator::process_runner::ProcessRunner;
use crate::paths;

static CLI_MUTEX: Mutex<()> = Mutex::const_new(());
static TEST_RUNNER_OVERRIDE_ENABLED: AtomicBool = AtomicBool::new(false);
static TEST_MOCK_VERSIONS: StdMutex<Option<HashMap<String, String>>> = StdMutex::new(None);

static CLI_TOOLS_CACHE: StdMutex<Option<(Instant, Vec<CliToolInfo>)>> = StdMutex::new(None);
static CLI_TOOLS_GATE: Mutex<()> = Mutex::const_new(());

static NODE_PREREQS_CACHE: StdMutex<Option<(Instant, NodePrerequisiteStatus)>> = StdMutex::new(None);
static NODE_PREREQS_GATE: Mutex<()> = Mutex::const_new(());

static AUTH_STATUS_CACHE: StdMutex<Option<(Instant, Vec<CliAuthInfo>)>> = StdMutex::new(None);
static AUTH_STATUS_GATE: Mutex<()> = Mutex::const_new(());

static CODEX_ACCOUNT_CACHE: StdMutex<Option<(Instant, CodexAccountInfo)>> = StdMutex::new(None);
static CODEX_ACCOUNT_GATE: Mutex<()> = Mutex::const_new(());

pub struct AntigravityAuthState {
    cache: StdMutex<Option<(Instant, String, String, u64)>>,
    version_cache: StdMutex<Option<(Instant, PathBuf, String, String, u64)>>,
    latest_cache: StdMutex<Option<(Instant, String, String, u64)>>,
    generation: AtomicU64,
    status_generation: AtomicU64,
    gate: Mutex<()>,
    latest_gate: Mutex<()>,
    exec_lock: tokio::sync::RwLock<()>,
    update_in_progress: AtomicBool,
    unconfirmed_process_count: AtomicUsize,
}

impl AntigravityAuthState {
    pub const fn new() -> Self {
        Self {
            cache: StdMutex::new(None),
            version_cache: StdMutex::new(None),
            latest_cache: StdMutex::new(None),
            generation: AtomicU64::new(1),
            status_generation: AtomicU64::new(1),
            gate: Mutex::const_new(()),
            latest_gate: Mutex::const_new(()),
            exec_lock: tokio::sync::RwLock::const_new(()),
            update_in_progress: AtomicBool::new(false),
            unconfirmed_process_count: AtomicUsize::new(0),
        }
    }

    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.status_generation.fetch_add(1, Ordering::SeqCst);
        {
            let mut guard = self.cache.lock().unwrap();
            *guard = None;
        }
        {
            let mut guard = self.version_cache.lock().unwrap();
            *guard = None;
        }
        {
            let mut guard = self.latest_cache.lock().unwrap();
            *guard = None;
        }
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn current_status_generation(&self) -> u64 {
        self.status_generation.load(Ordering::SeqCst)
    }

    pub fn unconfirmed_processes(&self) -> usize {
        self.unconfirmed_process_count.load(Ordering::SeqCst)
    }

    pub fn record_unconfirmed_process(&self) {
        self.unconfirmed_process_count.fetch_add(1, Ordering::SeqCst);
    }
}

static ANTIGRAVITY_CLI_AUTH_STATE: AntigravityAuthState = AntigravityAuthState::new();

pub const CLI_TOOLS_CACHE_TTL: Duration = Duration::from_secs(60);
pub const NODE_PREREQS_CACHE_TTL: Duration = Duration::from_secs(60);
pub const AUTH_STATUS_CACHE_TTL: Duration = Duration::from_secs(30);
pub const CODEX_ACCOUNT_CACHE_TTL: Duration = Duration::from_secs(30);

pub fn invalidate_all_cli_caches() {
    invalidate_cli_tools_cache();
    invalidate_prerequisites_cache();
    invalidate_auth_caches();
    let mut guard = LATEST_CACHE.lock().unwrap();
    *guard = None;
}

pub fn invalidate_cli_tools_cache() {
    let mut guard = CLI_TOOLS_CACHE.lock().unwrap();
    *guard = None;
}

pub fn invalidate_prerequisites_cache() {
    let mut guard = NODE_PREREQS_CACHE.lock().unwrap();
    *guard = None;
}

pub fn invalidate_auth_caches() {
    ANTIGRAVITY_CLI_AUTH_STATE.invalidate();
    {
        let mut guard = AUTH_STATUS_CACHE.lock().unwrap();
        *guard = None;
    }
    {
        let mut guard = CODEX_ACCOUNT_CACHE.lock().unwrap();
        *guard = None;
    }
}

pub fn set_test_runner_override(enabled: bool, mock_versions: Option<HashMap<String, String>>) {
    TEST_RUNNER_OVERRIDE_ENABLED.store(enabled, Ordering::SeqCst);
    let mut guard = TEST_MOCK_VERSIONS.lock().unwrap();
    *guard = mock_versions;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum CliToolStatus {
    #[serde(rename = "not_installed")]
    NotInstalled,
    #[serde(rename = "installed")]
    Installed,
    #[serde(rename = "execution_error")]
    ExecutionError,
    #[serde(rename = "unknown")]
    Unknown,
}

pub fn default_cli_tool_status() -> CliToolStatus {
    CliToolStatus::NotInstalled
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliToolInfo {
    pub name: String,
    pub display_name: String,
    pub installed: bool,
    pub path: Option<String>,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub latest_checked_at: Option<String>,
    pub check_id: Option<String>,
    pub package_name: String,
    pub is_preview: bool,
    pub update_available: bool,
    pub prerequisite_error: Option<String>,
    #[serde(default)]
    pub execution_error: Option<String>,
    #[serde(default)]
    pub latest_check_error: Option<String>,
    #[serde(default)]
    pub outcome_unknown: Option<String>,
    #[serde(default = "default_cli_tool_status")]
    pub status: CliToolStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliAuthInfo {
    pub name: String,
    pub status: String, // "authenticated" | "not_authenticated" | "unknown"
    pub auth_type: Option<String>,
    pub message: Option<String>,
    pub can_launch_login: bool,
    #[serde(default)]
    pub account_identity: Option<String>,
    #[serde(default)]
    pub codex_home: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_api_key_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_account_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_api_connection_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_web_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_diagnostic: Option<DshLaunchDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_monitor_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_open_web_pending: Option<DshOpenWebPending>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_open_web_result: Option<DshOpenWebResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshOpenWebPending {
    pub request_id: String,
    pub monitor_session_id: String,
    pub accepted_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshOpenWebResult {
    pub request_id: String,
    pub monitor_session_id: String,
    pub status: String, // "os_accepted" | "failed"
    pub observed_at: String,
    #[serde(default)]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshOpenWebResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_session_id: Option<String>,
    pub status: String, // "accepted" | "busy"
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshApiConnectionTestResult {
    pub status: String, // "available" | "not_configured" | "auth_error" | "permission_or_quota_error" | "connection_error"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    pub checked_at: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshLaunchDiagnostic {
    pub outcome: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub executable: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub exit_signal: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub log_path: Option<String>,
    #[serde(default)]
    pub log_write_failed: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct DshAuthStatusSnapshot {
    api_key_status: String,
    account_status: String,
    api_connection_status: String,
    web_status: String,
    observed_at: String,
    #[serde(default)]
    diagnostic: Option<DshLaunchDiagnostic>,
    #[serde(default)]
    monitor_session_id: Option<String>,
    #[serde(default)]
    open_web_pending: Option<DshOpenWebPending>,
    #[serde(default)]
    open_web_result: Option<DshOpenWebResult>,
}

#[derive(Debug, Clone)]
struct NormalizedDshStatus {
    api_key_status: String,
    account_status: String,
    api_connection_status: String,
    web_status: String,
    observed_at: Option<String>,
    diagnostic: Option<DshLaunchDiagnostic>,
    monitor_session_id: Option<String>,
    open_web_pending: Option<DshOpenWebPending>,
    open_web_result: Option<DshOpenWebResult>,
    fresh_for_open_web: bool,
}

fn is_valid_uuid_str(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok()
}

fn sanitize_open_web_pending(
    pending: Option<DshOpenWebPending>,
    session_id: Option<&str>,
) -> Option<DshOpenWebPending> {
    let session_id = session_id?;
    let pending = pending?;
    if !is_valid_uuid_str(&pending.request_id)
        || !is_valid_uuid_str(&pending.monitor_session_id)
        || pending.monitor_session_id != session_id
        || chrono::DateTime::parse_from_rfc3339(&pending.accepted_at).is_err()
    {
        return None;
    }
    Some(DshOpenWebPending {
        request_id: pending.request_id,
        monitor_session_id: pending.monitor_session_id,
        accepted_at: pending.accepted_at.chars().take(64).collect(),
    })
}

fn sanitize_open_web_result(
    result: Option<DshOpenWebResult>,
    session_id: Option<&str>,
) -> Option<DshOpenWebResult> {
    let session_id = session_id?;
    let result = result?;
    if !is_valid_uuid_str(&result.request_id)
        || !is_valid_uuid_str(&result.monitor_session_id)
        || result.monitor_session_id != session_id
        || !matches!(result.status.as_str(), "os_accepted" | "failed")
        || chrono::DateTime::parse_from_rfc3339(&result.observed_at).is_err()
    {
        return None;
    }
    let error_code = if result.status == "os_accepted" {
        None
    } else {
        match result.error_code.as_deref() {
            Some(
                code @ ("ffi_unavailable"
                | "com_initialization_failed"
                | "no_url_association"
                | "access_denied"
                | "shell_execution_failed"
                | "unknown"),
            ) => Some(code.to_string()),
            _ => Some("unknown".to_string()),
        }
    };
    Some(DshOpenWebResult {
        request_id: result.request_id,
        monitor_session_id: result.monitor_session_id,
        status: result.status,
        observed_at: result.observed_at.chars().take(64).collect(),
        error_code,
    })
}

fn normalize_dsh_status_full(snapshot: Option<DshAuthStatusSnapshot>) -> NormalizedDshStatus {
    let Some(snapshot) = snapshot else {
        return NormalizedDshStatus {
            api_key_status: "unknown".into(),
            account_status: "unknown".into(),
            api_connection_status: "not_tested".into(),
            web_status: "unknown".into(),
            observed_at: None,
            diagnostic: None,
            monitor_session_id: None,
            open_web_pending: None,
            open_web_result: None,
            fresh_for_open_web: false,
        };
    };
    let diagnostic = snapshot.diagnostic.and_then(sanitize_dsh_diagnostic);
    let _reported_connection_state = snapshot.api_connection_status;
    let parsed_at = chrono::DateTime::parse_from_rfc3339(&snapshot.observed_at).ok();
    let age_secs = parsed_at
        .map(|at| chrono::Utc::now().signed_duration_since(at.with_timezone(&chrono::Utc)).num_seconds());
    let fresh = age_secs.map(|age| (-30..=15).contains(&age)).unwrap_or(false);
    let fresh_for_open_web = age_secs.map(|age| (-2..=10).contains(&age)).unwrap_or(false);
    if !fresh {
        let persistent_terminal_status = match snapshot.web_status.as_str() {
            "port_conflict" => "port_conflict",
            "stopped" if diagnostic.is_some() => "stopped",
            _ => "unknown",
        };
        return NormalizedDshStatus {
            api_key_status: "unknown".into(),
            account_status: "unknown".into(),
            api_connection_status: "not_tested".into(),
            web_status: persistent_terminal_status.into(),
            observed_at: None,
            diagnostic,
            monitor_session_id: None,
            open_web_pending: None,
            open_web_result: None,
            fresh_for_open_web: false,
        };
    }
    let api_key = match snapshot.api_key_status.as_str() {
        "configured" | "not_configured" => snapshot.api_key_status,
        _ => "unknown".into(),
    };
    let account = match snapshot.account_status.as_str() {
        "credential_stored" | "signed_out" => snapshot.account_status,
        _ => "unknown".into(),
    };
    let web = match snapshot.web_status.as_str() {
        "starting" | "running" | "port_conflict" | "stopped" => snapshot.web_status,
        _ => "unknown".into(),
    };
    let monitor_session_id = snapshot
        .monitor_session_id
        .filter(|id| is_valid_uuid_str(id));
    let open_web_pending = sanitize_open_web_pending(
        snapshot.open_web_pending,
        monitor_session_id.as_deref(),
    );
    let open_web_result = sanitize_open_web_result(
        snapshot.open_web_result,
        monitor_session_id.as_deref(),
    );
    NormalizedDshStatus {
        api_key_status: api_key,
        account_status: account,
        api_connection_status: "not_tested".into(),
        web_status: web,
        observed_at: Some(snapshot.observed_at),
        diagnostic,
        monitor_session_id,
        open_web_pending,
        open_web_result,
        fresh_for_open_web,
    }
}

fn normalize_dsh_status(
    snapshot: Option<DshAuthStatusSnapshot>,
) -> (String, String, String, String, Option<String>, Option<DshLaunchDiagnostic>) {
    let full = normalize_dsh_status_full(snapshot);
    (
        full.api_key_status,
        full.account_status,
        full.api_connection_status,
        full.web_status,
        full.observed_at,
        full.diagnostic,
    )
}

fn sanitize_dsh_diagnostic(mut diagnostic: DshLaunchDiagnostic) -> Option<DshLaunchDiagnostic> {
    if !matches!(
        diagnostic.outcome.as_str(),
        "starting" | "running" | "spawn_failed" | "exited_successfully" | "exited_with_error" | "terminated_by_signal" | "exit_unknown"
    ) {
        return None;
    }
    fn bounded(value: Option<String>, max_chars: usize) -> Option<String> {
        value.map(|text| text.chars().take(max_chars).collect())
    }
    diagnostic.started_at = bounded(diagnostic.started_at, 64);
    diagnostic.ended_at = bounded(diagnostic.ended_at, 64);
    diagnostic.executable = bounded(diagnostic.executable, 1024);
    diagnostic.args = diagnostic.args.into_iter().take(8).map(|arg| arg.chars().take(256).collect()).collect();
    diagnostic.cwd = bounded(diagnostic.cwd, 1024);
    diagnostic.exit_signal = bounded(diagnostic.exit_signal, 64);
    diagnostic.error = bounded(diagnostic.error, 2048);
    diagnostic.log_path = bounded(diagnostic.log_path, 1024);
    Some(diagnostic)
}

fn read_dsh_auth_status_full(path: &Path) -> NormalizedDshStatus {
    const MAX_STATUS_BYTES: u64 = 64 * 1024;
    let snapshot = std::fs::metadata(path)
        .ok()
        .filter(|metadata| metadata.len() <= MAX_STATUS_BYTES)
        .and_then(|_| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<DshAuthStatusSnapshot>(&bytes).ok());
    normalize_dsh_status_full(snapshot)
}

fn read_dsh_auth_status(path: &Path) -> (String, String, String, String, Option<String>, Option<DshLaunchDiagnostic>) {
    let full = read_dsh_auth_status_full(path);
    (
        full.api_key_status,
        full.account_status,
        full.api_connection_status,
        full.web_status,
        full.observed_at,
        full.diagnostic,
    )
}

fn is_valid_koffi_bundle_dir(koffi_dir: &Path) -> bool {
    let koffi_pkg = koffi_dir.join("package.json");
    let win32_pkg = koffi_dir
        .parent()
        .map(|nm| nm.join("@koromix").join("koffi-win32-x64").join("package.json"))
        .unwrap_or_default();
    koffi_pkg.is_file() && win32_pkg.is_file()
}

pub(crate) fn resolve_koffi_module_path(resource_dir: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(res_dir) = resource_dir {
        candidates.push(res_dir.join("resources").join("dsh-monitor").join("node_modules").join("koffi"));
        candidates.push(res_dir.join("dsh-monitor").join("node_modules").join("koffi"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("resources").join("dsh-monitor").join("node_modules").join("koffi"));
        }
    }
    let dev_node_modules = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("node_modules")
        .join("koffi");
    candidates.push(dev_node_modules);

    for candidate in candidates {
        if is_valid_koffi_bundle_dir(&candidate) {
            if let Ok(canon) = candidate.canonicalize() {
                #[cfg(windows)]
                {
                    if let Ok(node_path) = canonical_prefix_to_node_path(&canon) {
                        if is_valid_koffi_bundle_dir(&node_path) {
                            return Some(node_path);
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    return Some(canon);
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn is_reparse_point_path(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0,
        Err(_) => false,
    }
}

#[cfg(not(windows))]
fn is_reparse_point_path(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

#[cfg(windows)]
struct Win32NamedMutexGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
    release_on_drop: bool,
}

#[cfg(windows)]
impl Drop for Win32NamedMutexGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                if self.release_on_drop {
                    windows_sys::Win32::System::Threading::ReleaseMutex(self.handle);
                }
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(windows)]
enum MutexAcquireOutcome {
    Acquired(Win32NamedMutexGuard),
    Busy,
    Abandoned(Win32NamedMutexGuard),
    Failed(String),
}

#[cfg(windows)]
fn open_web_mutex_name(session_id: &str) -> String {
    format!("Local\\Poverello.Dsh.OpenWeb.{session_id}")
}

#[cfg(windows)]
fn acquire_named_mutex_windows(name: &str) -> MutexAcquireOutcome {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

    let wide: Vec<u16> = OsStr::new(name).encode_wide().chain(std::iter::once(0)).collect();
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
    if handle.is_null() {
        return MutexAcquireOutcome::Failed("Failed to create Windows request mutex".to_string());
    }
    let wait = unsafe { WaitForSingleObject(handle, 0) };
    match wait {
        WAIT_OBJECT_0 => MutexAcquireOutcome::Acquired(Win32NamedMutexGuard {
            handle,
            release_on_drop: true,
        }),
        WAIT_ABANDONED => MutexAcquireOutcome::Abandoned(Win32NamedMutexGuard {
            handle,
            release_on_drop: true,
        }),
        WAIT_TIMEOUT => {
            unsafe { CloseHandle(handle) };
            MutexAcquireOutcome::Busy
        }
        _ => {
            unsafe { CloseHandle(handle) };
            MutexAcquireOutcome::Failed("Failed to acquire Windows request mutex".to_string())
        }
    }
}

fn has_active_open_web_files(status_path: &Path) -> Result<bool, String> {
    let parent = status_path
        .parent()
        .ok_or_else(|| "DeepSeek Harness status path has no parent directory".to_string())?;
    if is_reparse_point_path(parent) {
        return Err("DeepSeek Harness status directory is a reparse point or symlink".to_string());
    }
    let base = status_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid DeepSeek Harness status file name".to_string())?;
    let trigger_name = format!("{base}.open-web");
    let processing_prefix = format!("{trigger_name}.processing");
    let trigger_path = parent.join(&trigger_name);
    if is_reparse_point_path(&trigger_path) {
        return Err("DeepSeek Harness open-web trigger path is a reparse point or symlink".to_string());
    }
    if trigger_path.exists() {
        return Ok(true);
    }
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with(&processing_prefix) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

fn write_open_web_trigger_atomically(
    status_path: &Path,
    payload: &serde_json::Value,
) -> Result<bool, String> {
    let parent = status_path
        .parent()
        .ok_or_else(|| "DeepSeek Harness status path has no parent directory".to_string())?;
    let base = status_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid DeepSeek Harness status file name".to_string())?;
    let trigger_path = parent.join(format!("{base}.open-web"));
    let temp_path = parent.join(format!("{base}.open-web.tmp.{}", uuid::Uuid::new_v4()));

    let bytes = serde_json::to_vec(payload)
        .map_err(|_| "Failed to serialize open-web trigger payload".to_string())?;

    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let mut file = opts
            .open(&temp_path)
            .map_err(|_| "Failed to create temporary open-web trigger file".to_string())?;
        use std::io::Write;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| {
                let _ = std::fs::remove_file(&temp_path);
                "Failed to write temporary open-web trigger file".to_string()
            })?;
    }

    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

        let src_w: Vec<u16> = OsStr::new(&temp_path).encode_wide().chain(std::iter::once(0)).collect();
        let dst_w: Vec<u16> = OsStr::new(&trigger_path).encode_wide().chain(std::iter::once(0)).collect();
        let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            let _ = std::fs::remove_file(&temp_path);
            if err == ERROR_ALREADY_EXISTS || err == ERROR_FILE_EXISTS {
                return Ok(false);
            }
            return Err("Failed to place open-web trigger file atomically".to_string());
        }
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        match std::fs::hard_link(&temp_path, &trigger_path) {
            Ok(()) => {
                let _ = std::fs::remove_file(&temp_path);
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = std::fs::remove_file(&temp_path);
                Ok(false)
            }
            Err(_) => {
                let _ = std::fs::remove_file(&temp_path);
                Err("Failed to place open-web trigger file atomically".to_string())
            }
        }
    }
}

pub(crate) fn open_dsh_web_ui_at(status_path: &Path) -> Result<DshOpenWebResponse, String> {
    let pre_status = read_dsh_auth_status_full(status_path);
    let candidate_session_id = pre_status
        .monitor_session_id
        .ok_or_else(|| "DeepSeek Harness monitor session is not available".to_string())?;

    #[cfg(windows)]
    let _mutex_guard = match acquire_named_mutex_windows(&open_web_mutex_name(&candidate_session_id)) {
        MutexAcquireOutcome::Acquired(guard) => guard,
        MutexAcquireOutcome::Busy => {
            return Ok(DshOpenWebResponse {
                request_id: None,
                monitor_session_id: Some(candidate_session_id),
                status: "busy".to_string(),
            });
        }
        MutexAcquireOutcome::Abandoned(_guard) => {
            let _ = has_active_open_web_files(status_path);
            return Err(
                "DeepSeek Harness browser launch lock was abandoned; refresh status and retry."
                    .to_string(),
            );
        }
        MutexAcquireOutcome::Failed(err) => return Err(err),
    };

    // Re-read status AFTER acquiring mutex; never trust pre-lock status!
    let verified = read_dsh_auth_status_full(status_path);
    if verified.web_status != "running" || !verified.fresh_for_open_web {
        return Err("DeepSeek Harness Web UI is not currently running with a fresh status".to_string());
    }
    let Some(verified_session_id) = verified.monitor_session_id else {
        return Err("DeepSeek Harness monitor session is invalid or expired".to_string());
    };
    if verified_session_id != candidate_session_id {
        return Err("DeepSeek Harness monitor session changed during request; please retry".to_string());
    }
    if verified.open_web_pending.is_some() || has_active_open_web_files(status_path)? {
        return Ok(DshOpenWebResponse {
            request_id: None,
            monitor_session_id: Some(verified_session_id),
            status: "busy".to_string(),
        });
    }

    let request_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now();
    let expires = now + chrono::Duration::seconds(30);
    let payload = serde_json::json!({
        "request_id": request_id,
        "monitor_session_id": verified_session_id,
        "created_at": now.to_rfc3339(),
        "expires_at": expires.to_rfc3339(),
    });

    if !write_open_web_trigger_atomically(status_path, &payload)? {
        return Ok(DshOpenWebResponse {
            request_id: None,
            monitor_session_id: Some(verified_session_id),
            status: "busy".to_string(),
        });
    }

    Ok(DshOpenWebResponse {
        request_id: Some(request_id),
        monitor_session_id: Some(verified_session_id),
        status: "accepted".to_string(),
    })
}

pub fn open_dsh_web_ui() -> Result<DshOpenWebResponse, String> {
    invalidate_auth_caches();
    open_dsh_web_ui_at(&dsh_auth_status_path())
}

#[cfg(windows)]
fn canonical_prefix_to_node_path(canonical_entry: &Path) -> Result<PathBuf, String> {
    use std::path::{Component, Prefix};

    let mut components = canonical_entry.components();
    let Some(Component::Prefix(prefix_comp)) = components.next() else {
        return Err("Installed DeepSeek Harness entry point has no Windows path prefix".to_string());
    };

    let mut node_path = match prefix_comp.kind() {
        Prefix::VerbatimDisk(drive) if drive.is_ascii_alphabetic() => {
            PathBuf::from(format!("{}:\\", drive as char))
        }
        Prefix::VerbatimUNC(server, share) if !server.is_empty() && !share.is_empty() => {
            let mut unc = std::ffi::OsString::from(r"\\");
            unc.push(server);
            unc.push(r"\");
            unc.push(share);
            PathBuf::from(unc)
        }
        Prefix::Disk(_) | Prefix::UNC(_, _) => PathBuf::from(prefix_comp.as_os_str()),
        _ => {
            return Err(
                "Installed DeepSeek Harness entry point path format is not supported by Node.js"
                    .to_string(),
            );
        }
    };

    for comp in components {
        match comp {
            Component::RootDir => {}
            Component::Normal(part) => node_path.push(part),
            _ => {
                return Err(
                    "Installed DeepSeek Harness entry point contains an unsupported path component"
                        .to_string(),
                );
            }
        }
    }

    if node_path.as_os_str().to_string_lossy().starts_with(r"\\?\") || !node_path.is_absolute() {
        return Err(
            "Installed DeepSeek Harness entry point could not be converted for Node.js".to_string(),
        );
    }

    Ok(node_path)
}

fn canonical_path_for_node(canonical_entry: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let node_path = canonical_prefix_to_node_path(canonical_entry)?;
        if !node_path.is_file() {
            return Err(
                "Installed DeepSeek Harness entry point is not accessible via a Node-compatible path"
                    .to_string(),
            );
        }
        let verified_canon = node_path.canonicalize().map_err(|_| {
            "Installed DeepSeek Harness entry point is unavailable for Node.js".to_string()
        })?;
        if verified_canon != canonical_entry {
            return Err(
                "Installed DeepSeek Harness entry point could not be verified for Node.js"
                    .to_string(),
            );
        }
        Ok(node_path)
    }
    #[cfg(not(windows))]
    {
        if !canonical_entry.is_absolute() || !canonical_entry.is_file() {
            return Err("Installed DeepSeek Harness entry point is unavailable".to_string());
        }
        Ok(canonical_entry.to_path_buf())
    }
}

fn resolve_dsh_cli_entry_from_shim(shim_path: &Path) -> Result<PathBuf, String> {
    let prefix = shim_path
        .parent()
        .ok_or_else(|| "DeepSeek Harness command path has no parent directory".to_string())?;
    let package_root = prefix.join("node_modules").join("@deepseek-ai").join("dsh");
    let package_file = package_root.join("package.json");
    let package_text = std::fs::read_to_string(&package_file)
        .map_err(|_| "Could not locate the installed DeepSeek Harness package".to_string())?;
    let package: serde_json::Value = serde_json::from_str(&package_text)
        .map_err(|_| "Installed DeepSeek Harness package metadata is invalid".to_string())?;
    let bin = package
        .get("bin")
        .and_then(|value| value.get("dsh").or_else(|| value.as_str().map(|_| value)))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "Installed DeepSeek Harness package has no dsh entry point".to_string())?;
    let relative = Path::new(bin);
    if relative.is_absolute() || relative.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
        return Err("Installed DeepSeek Harness entry point is outside its package".into());
    }
    let canonical_root = package_root
        .canonicalize()
        .map_err(|_| "Installed DeepSeek Harness package directory is unavailable".to_string())?;
    let entry = package_root
        .join(relative)
        .canonicalize()
        .map_err(|_| "Installed DeepSeek Harness entry point is unavailable".to_string())?;
    if !entry.starts_with(&canonical_root) || !entry.is_file() {
        return Err("Installed DeepSeek Harness entry point is outside its package".into());
    }
    canonical_path_for_node(&entry)
}

fn dsh_auth_status_path() -> PathBuf {
    cli_tools_state_path().with_file_name("dsh_auth_status.json")
}

async fn request_dsh_auth_status_refresh() {
    let path = dsh_auth_status_path();
    let status = read_dsh_auth_status(&path);
    if status.3 != "running" && status.3 != "starting" {
        return;
    }
    let Some(parent) = path.parent() else { return; };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let refresh_path = path.with_extension("json.refresh");
    if std::fs::write(&refresh_path, b"refresh").is_err() {
        return;
    }
    if status.3 == "running" {
        let before = status.4.and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok());
        // A key-state query may perform three sequential loopback RPCs, each
        // with the monitor's bounded timeout. Wait long enough for that full
        // chain so a manual refresh does not immediately return an old snapshot.
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let after = read_dsh_auth_status(&path);
            let refreshed = after.4.and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok());
            if refreshed.is_some() && refreshed > before {
                break;
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodePrerequisiteStatus {
    pub node_installed: bool,
    pub node_version: Option<String>,
    pub node_major_version: Option<u32>,
    pub node_path: Option<String>,
    pub npm_installed: bool,
    pub npm_version: Option<String>,
    pub npm_path: Option<String>,
    pub node_npm_ready: bool,
    pub gemini_node_ready: bool,
    pub message: Option<String>,
    #[serde(default)]
    pub npm_global_prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexAccountInfo {
    pub installed: bool,
    pub executable_path: Option<String>,
    pub version: Option<String>,
    pub auth_method: Option<String>,
    pub account_identity: Option<String>,
    pub config_profile: Option<String>,
    pub requires_openai_auth: Option<bool>,
    #[serde(default)]
    pub codex_home: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliToolsState {
    pub outcome_unknown: Option<CliToolOutcomeUnknown>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliToolOutcomeUnknown {
    pub tool_name: String,
    pub message: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone)]
struct EphemeralLatestCache {
    check_id: String,
    checked_at: Instant,
    checked_at_rfc3339: String,
    versions: HashMap<String, String>,
    errors: HashMap<String, String>,
    node_path: Option<String>,
    node_version: Option<String>,
    npm_path: Option<String>,
    npm_version: Option<String>,
    cli_paths: HashMap<String, Option<String>>,
}

static LATEST_CACHE: StdMutex<Option<EphemeralLatestCache>> = StdMutex::new(None);

pub fn get_cli_tools_env_allowlist() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut vars = Vec::new();
    let keys = [
        "PATH",
        "SYSTEMROOT",
        "COMSPEC",
        "PATHEXT",
        "TMP",
        "TEMP",
        "USERPROFILE",
        "HOME",
    ];
    for k in keys {
        if let Ok(v) = std::env::var(k) {
            vars.push((k.into(), v.into()));
        }
    }
    vars
}

pub fn get_npm_env_allowlist() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut vars = get_cli_tools_env_allowlist();
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let trimmed = appdata.trim();
            if !trimmed.is_empty() {
                vars.push(("APPDATA".into(), trimmed.into()));
            }
        }
    }
    vars
}

static STATE_FILE_OVERRIDE: StdMutex<Option<PathBuf>> = StdMutex::new(None);
static PREFIX_OVERRIDE: StdMutex<Option<PathBuf>> = StdMutex::new(None);
static PREREQS_OVERRIDE: StdMutex<Option<NodePrerequisiteStatus>> = StdMutex::new(None);

pub fn cli_tools_state_path() -> PathBuf {
    if let Ok(guard) = STATE_FILE_OVERRIDE.lock() {
        if let Some(ref path) = *guard {
            return path.clone();
        }
    }
    paths::user_data_dir().join("cli_tools_state.json")
}

#[cfg(test)]
pub fn set_state_file_override(path: Option<PathBuf>) {
    let mut guard = STATE_FILE_OVERRIDE.lock().unwrap();
    *guard = path;
}

#[cfg(test)]
pub fn set_prefix_override(path: Option<PathBuf>) {
    let mut guard = PREFIX_OVERRIDE.lock().unwrap();
    *guard = path;
}

#[cfg(test)]
pub fn set_prereqs_override(status: Option<NodePrerequisiteStatus>) {
    let mut guard = PREREQS_OVERRIDE.lock().unwrap();
    *guard = status;
}

pub fn get_effective_npm_prefix(prereq_prefix: Option<&str>) -> Option<PathBuf> {
    if let Ok(guard) = PREFIX_OVERRIDE.lock() {
        if let Some(ref path) = *guard {
            return Some(path.clone());
        }
    }
    prereq_prefix.map(PathBuf::from)
}

pub fn read_cli_tools_state() -> CliToolsState {
    let p = cli_tools_state_path();
    if p.exists() {
        if let Ok(bytes) = std::fs::read(&p) {
            if let Ok(state) = serde_json::from_slice::<CliToolsState>(&bytes) {
                return state;
            }
        }
    }
    CliToolsState {
        outcome_unknown: None,
    }
}

pub fn write_cli_tools_state(state: &CliToolsState) -> Result<(), String> {
    let p = cli_tools_state_path();
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let data = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
    std::fs::write(&p, data).map_err(|e| e.to_string())
}

pub fn resolve_cli_path_with_prefix(name: &str, npm_prefix: Option<&Path>) -> Option<PathBuf> {
    // 1. Check custom npm_prefix first (if provided)
    if let Some(prefix) = npm_prefix {
        #[cfg(windows)]
        {
            let cmd_path = prefix.join(format!("{name}.cmd"));
            if cmd_path.is_file() {
                return Some(cmd_path);
            }
            let exe_path = prefix.join(format!("{name}.exe"));
            if exe_path.is_file() {
                return Some(exe_path);
            }
            let bat_path = prefix.join(format!("{name}.bat"));
            if bat_path.is_file() {
                return Some(bat_path);
            }
        }
        #[cfg(not(windows))]
        {
            let bin_path = prefix.join("bin").join(name);
            if bin_path.is_file() {
                return Some(bin_path);
            }
            let direct = prefix.join(name);
            if direct.is_file() {
                return Some(direct);
            }
        }
        // If an explicit test prefix override is active, do not leak host PATH / APPDATA
        let is_test_override = {
            let guard = PREFIX_OVERRIDE.lock().unwrap();
            guard.is_some()
        };
        if is_test_override {
            return None;
        }
    }

    // 2. Check npm global directory on Windows
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let npm_dir = PathBuf::from(appdata).join("npm");
            let cmd_path = npm_dir.join(format!("{name}.cmd"));
            if cmd_path.is_file() {
                return Some(cmd_path);
            }
            let exe_path = npm_dir.join(format!("{name}.exe"));
            if exe_path.is_file() {
                return Some(exe_path);
            }
            let bat_path = npm_dir.join(format!("{name}.bat"));
            if bat_path.is_file() {
                return Some(bat_path);
            }
        }
    }

    // 3. Scan PATH
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            #[cfg(windows)]
            {
                let cmd = dir.join(format!("{name}.cmd"));
                if cmd.is_file() {
                    return Some(cmd);
                }
                let exe = dir.join(format!("{name}.exe"));
                if exe.is_file() {
                    return Some(exe);
                }
                let bat = dir.join(format!("{name}.bat"));
                if bat.is_file() {
                    return Some(bat);
                }
            }
            #[cfg(not(windows))]
            {
                let bin = dir.join(name);
                if bin.is_file() {
                    return Some(bin);
                }
            }
        }
    }

    None
}

pub fn resolve_cli_path(name: &str) -> Option<PathBuf> {
    let prefix = {
        let guard = NODE_PREREQS_CACHE.lock().unwrap();
        guard
            .as_ref()
            .and_then(|(_, p)| p.npm_global_prefix.as_deref().map(PathBuf::from))
    };
    resolve_cli_path_with_prefix(name, prefix.as_deref())
}

pub fn resolve_node_path() -> Result<PathBuf, String> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            #[cfg(windows)]
            {
                let exe = dir.join("node.exe");
                if exe.is_file() {
                    return Ok(exe);
                }
                let cmd = dir.join("node.cmd");
                if cmd.is_file() {
                    return Ok(cmd);
                }
            }
            #[cfg(not(windows))]
            {
                let bin = dir.join("node");
                if bin.is_file() {
                    return Ok(bin);
                }
            }
        }
    }
    Err("Node.js executable ('node') not found on system PATH.".to_string())
}

pub fn resolve_npm_path() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let npm_cmd = PathBuf::from(appdata).join("npm").join("npm.cmd");
            if npm_cmd.is_file() {
                return Ok(npm_cmd);
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            #[cfg(windows)]
            {
                let cmd = dir.join("npm.cmd");
                if cmd.is_file() {
                    return Ok(cmd);
                }
                let exe = dir.join("npm.exe");
                if exe.is_file() {
                    return Ok(exe);
                }
            }
            #[cfg(not(windows))]
            {
                let bin = dir.join("npm");
                if bin.is_file() {
                    return Ok(bin);
                }
            }
        }
    }

    Err(
        "npm executable not found on system PATH. Please ensure Node.js and npm are installed."
            .to_string(),
    )
}

pub async fn query_node_version(path: &Path) -> Result<(String, u32), String> {
    let runner = ProcessRunner::new();
    let res = runner
        .run(
            &path.to_string_lossy(),
            &["-v".to_string()],
            None,
            Duration::from_secs(5),
            None,
        )
        .await?;

    if res.exit_code == Some(0) {
        let raw = res.stdout.text.trim().to_string();
        let cleaned = raw.trim_start_matches('v').trim();
        let major = cleaned
            .split('.')
            .next()
            .and_then(|m| m.parse::<u32>().ok())
            .unwrap_or(0);
        Ok((cleaned.to_string(), major))
    } else {
        let diag = crate::orchestrator::process_runner::format_exit_code_diagnostic(res.exit_code);
        Err(format!("'node -v' failed with {}: {}", diag, res.stderr.text))
    }
}

pub async fn query_npm_version(path: &Path) -> Result<String, String> {
    let runner = ProcessRunner::new();
    let res = runner
        .run(
            &path.to_string_lossy(),
            &["-v".to_string()],
            None,
            Duration::from_secs(5),
            None,
        )
        .await?;

    if res.exit_code == Some(0) {
        Ok(res.stdout.text.trim().to_string())
    } else {
        let diag = crate::orchestrator::process_runner::format_exit_code_diagnostic(res.exit_code);
        Err(format!("'npm -v' failed with {}: {}", diag, res.stderr.text))
    }
}

pub fn validate_npm_global_prefix(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("npm global prefix is empty.".to_string());
    }
    if trimmed.contains("${") || trimmed.contains('}') || trimmed.contains('%') {
        return Err(format!(
            "npm global prefix contains an unexpanded environment variable: '{trimmed}'."
        ));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err(format!(
            "npm global prefix must be an absolute path, got '{trimmed}'."
        ));
    }
    Ok(path)
}

pub async fn query_npm_global_prefix_validated(npm_path: &Path) -> Result<PathBuf, String> {
    let runner = ProcessRunner::new();
    let env_allowlist = get_npm_env_allowlist();
    let res = runner
        .run_with_stdin_in_environment(
            &npm_path.to_string_lossy(),
            &["prefix".to_string(), "-g".to_string()],
            None,
            None,
            Duration::from_secs(5),
            None,
            &env_allowlist,
        )
        .await?;

    if res.exit_code == Some(0) {
        validate_npm_global_prefix(&res.stdout.text)
    } else {
        let diag = crate::orchestrator::process_runner::format_exit_code_diagnostic(res.exit_code);
        Err(format!(
            "'npm prefix -g' failed with {}: {}",
            diag,
            res.stderr.text.trim()
        ))
    }
}

pub async fn query_npm_global_prefix(npm_path: &Path) -> Option<PathBuf> {
    query_npm_global_prefix_validated(npm_path).await.ok()
}

pub async fn get_prerequisites_status() -> NodePrerequisiteStatus {
    get_prerequisites_status_cached(false).await
}

pub async fn get_prerequisites_status_cached(force_refresh: bool) -> NodePrerequisiteStatus {
    {
        if let Ok(guard) = PREREQS_OVERRIDE.lock() {
            if let Some(ref override_status) = *guard {
                return override_status.clone();
            }
        }
    }

    if !force_refresh {
        let guard = NODE_PREREQS_CACHE.lock().unwrap();
        if let Some((instant, ref status)) = *guard {
            if instant.elapsed() < NODE_PREREQS_CACHE_TTL {
                return status.clone();
            }
        }
    }

    let _gate = NODE_PREREQS_GATE.lock().await;

    if !force_refresh {
        let guard = NODE_PREREQS_CACHE.lock().unwrap();
        if let Some((instant, ref status)) = *guard {
            if instant.elapsed() < NODE_PREREQS_CACHE_TTL {
                return status.clone();
            }
        }
    }

    let status = get_prerequisites_status_uncached().await;

    {
        let mut guard = NODE_PREREQS_CACHE.lock().unwrap();
        *guard = Some((Instant::now(), status.clone()));
    }

    status
}

pub async fn get_prerequisites_status_uncached() -> NodePrerequisiteStatus {
    let node_path_res = resolve_node_path();
    let npm_path_res = resolve_npm_path();

    let mut node_installed = false;
    let mut node_version = None;
    let mut node_major_version = None;
    let mut node_path = None;

    if let Ok(np) = node_path_res {
        node_path = Some(np.to_string_lossy().to_string());
        if let Ok((ver, major)) = query_node_version(&np).await {
            node_installed = true;
            node_version = Some(ver);
            node_major_version = Some(major);
        }
    }

    let mut npm_installed = false;
    let mut npm_version = None;
    let mut npm_path = None;
    let mut npm_global_prefix = None;

    if let Ok(np) = npm_path_res {
        npm_path = Some(np.to_string_lossy().to_string());
        if let Ok(ver) = query_npm_version(&np).await {
            npm_installed = true;
            npm_version = Some(ver);
            if let Some(prefix) = query_npm_global_prefix(&np).await {
                npm_global_prefix = Some(prefix.to_string_lossy().to_string());
            }
        }
    }

    let node_npm_ready = node_installed && npm_installed;
    let gemini_node_ready = node_npm_ready && node_major_version.unwrap_or(0) >= 20;

    let message = if !node_installed {
        Some("Node.js is not installed or not found on PATH.".to_string())
    } else if !npm_installed {
        Some("npm is not installed or not found on PATH.".to_string())
    } else if !gemini_node_ready {
        Some(format!(
            "Node.js v{} found. Gemini CLI requires Node.js >= 20.",
            node_version.as_deref().unwrap_or("unknown")
        ))
    } else {
        None
    };

    NodePrerequisiteStatus {
        node_installed,
        node_version,
        node_major_version,
        node_path,
        npm_installed,
        npm_version,
        npm_path,
        node_npm_ready,
        gemini_node_ready,
        message,
        npm_global_prefix,
    }
}

pub async fn query_cli_version(path: &Path) -> Result<String, String> {
    let runner = ProcessRunner::new();
    let res = runner
        .run(
            &path.to_string_lossy(),
            &["--version".to_string()],
            None,
            Duration::from_secs(5),
            None,
        )
        .await?;

    if res.exit_code == Some(0) {
        let raw = res.stdout.text.trim();
        let ver = if let Some(last) = raw.split_whitespace().last() {
            last.to_string()
        } else {
            raw.to_string()
        };
        Ok(ver)
    } else {
        let diag = crate::orchestrator::process_runner::format_exit_code_diagnostic(res.exit_code);
        Err(format!(
            "Process failed with {}: {}",
            diag, res.stderr.text
        ))
    }
}

fn compare_semver_update(installed: &str, latest: &str) -> bool {
    let inst_clean = installed.trim_start_matches('v').trim();
    let latest_clean = latest.trim_start_matches('v').trim();

    if let (Ok(v_inst), Ok(v_lat)) = (
        semver::Version::parse(inst_clean),
        semver::Version::parse(latest_clean),
    ) {
        v_lat > v_inst
    } else {
        false
    }
}

pub async fn get_cli_tools_status() -> Result<Vec<CliToolInfo>, String> {
    get_cli_tools_status_cached(false).await
}

pub async fn get_cli_tools_status_cached(force_refresh: bool) -> Result<Vec<CliToolInfo>, String> {
    if !force_refresh {
        let guard = CLI_TOOLS_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < CLI_TOOLS_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let _gate = CLI_TOOLS_GATE.lock().await;

    if !force_refresh {
        let guard = CLI_TOOLS_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < CLI_TOOLS_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let data = get_cli_tools_status_uncached().await?;

    {
        let mut guard = CLI_TOOLS_CACHE.lock().unwrap();
        *guard = Some((Instant::now(), data.clone()));
    }

    Ok(data)
}

pub async fn get_cli_tools_status_uncached() -> Result<Vec<CliToolInfo>, String> {
    let tools = [
        ("codex", "Codex CLI", "@openai/codex", false),
        ("dsh", "DeepSeek Harness", "@deepseek-ai/dsh", true),
    ];

    let prereqs = get_prerequisites_status_cached(false).await;
    let npm_prefix_buf = get_effective_npm_prefix(prereqs.npm_global_prefix.as_deref());
    let npm_prefix_path = npm_prefix_buf.as_deref();

    let state = read_cli_tools_state();

    // Check cached latest versions (valid for 10 min)
    let cached_data: Option<(String, String, HashMap<String, String>, HashMap<String, String>)> = {
        let guard = LATEST_CACHE.lock().unwrap();
        guard.as_ref().and_then(|c| {
            if c.checked_at.elapsed() < Duration::from_secs(600)
                && c.node_version == prereqs.node_version
                && c.npm_version == prereqs.npm_version
            {
                Some((
                    c.checked_at_rfc3339.clone(),
                    c.check_id.clone(),
                    c.versions.clone(),
                    c.errors.clone(),
                ))
            } else {
                None
            }
        })
    };

    let mut result = Vec::new();

    for (name, display_name, pkg, is_preview) in tools {
        let path_opt = resolve_cli_path_with_prefix(name, npm_prefix_path);
        let path_str = path_opt.as_ref().map(|p| p.to_string_lossy().to_string());

        let mut installed = false;
        let mut installed_version = None;
        let mut execution_error = None;

        if let Some(ref p) = path_opt {
            match query_cli_version(p).await {
                Ok(ver) => {
                    installed = true;
                    installed_version = Some(ver);
                }
                Err(e) => {
                    installed = false;
                    execution_error = Some(e);
                }
            }
        }

        let mut prerequisite_error = None;
        if !prereqs.node_npm_ready {
            prerequisite_error = Some("Node.js and npm are required.".to_string());
        }

        let mut latest_version = None;
        let mut latest_check_error = None;
        let mut latest_checked_at = None;
        let mut check_id = None;
        let mut update_available = false;

        if let Some((ref checked_at_rfc, ref chk_id, ref versions_map, ref errors_map)) = cached_data {
            if let Some(lat) = versions_map.get(name) {
                latest_version = Some(lat.clone());
                latest_checked_at = Some(checked_at_rfc.clone());
                check_id = Some(chk_id.clone());
                if let Some(inst) = &installed_version {
                    update_available = compare_semver_update(inst, lat);
                }
            } else if let Some(err) = errors_map.get(name) {
                latest_check_error = Some(err.clone());
                latest_checked_at = Some(checked_at_rfc.clone());
                check_id = Some(chk_id.clone());
            }
        }

        let outcome_unknown = if let Some(ref unk) = state.outcome_unknown {
            if unk.tool_name == name {
                Some(unk.message.clone())
            } else {
                None
            }
        } else {
            None
        };

        let status = if outcome_unknown.is_some() {
            CliToolStatus::Unknown
        } else if execution_error.is_some() {
            CliToolStatus::ExecutionError
        } else if installed {
            CliToolStatus::Installed
        } else {
            CliToolStatus::NotInstalled
        };

        result.push(CliToolInfo {
            name: name.to_string(),
            display_name: display_name.to_string(),
            installed,
            path: path_str,
            installed_version,
            latest_version,
            latest_checked_at,
            check_id,
            package_name: pkg.to_string(),
            is_preview,
            update_available,
            prerequisite_error,
            execution_error,
            latest_check_error,
            outcome_unknown,
            status,
        });
    }

    Ok(result)
}

pub async fn check_cli_tools_latest_version() -> Result<Vec<CliToolInfo>, String> {
    let _lock = CLI_MUTEX.lock().await;

    // Invalidate previous cache immediately at start of new check
    {
        let mut guard = LATEST_CACHE.lock().unwrap();
        *guard = None;
    }

    let prereqs = get_prerequisites_status().await;
    if !prereqs.node_npm_ready {
        return Err("Cannot check latest versions: Node.js and npm must be installed.".to_string());
    }

    let tools = [
        ("codex", "@openai/codex"),
        ("dsh", "@deepseek-ai/dsh"),
    ];

    let npm_prefix_path = prereqs.npm_global_prefix.as_deref().map(Path::new);
    let mut current_cli_paths = HashMap::new();
    for (name, _) in tools {
        current_cli_paths.insert(
            name.to_string(),
            resolve_cli_path_with_prefix(name, npm_prefix_path).map(|p| p.to_string_lossy().to_string()),
        );
    }

    let mut latest_results = HashMap::new();
    let mut latest_errors = HashMap::new();

    // Check if test override is active
    if TEST_RUNNER_OVERRIDE_ENABLED.load(Ordering::SeqCst) {
        let guard = TEST_MOCK_VERSIONS.lock().unwrap();
        if let Some(mocks) = guard.as_ref() {
            for (name, _) in tools {
                if let Some(ver) = mocks.get(name) {
                    latest_results.insert(name.to_string(), ver.clone());
                } else {
                    latest_errors.insert(name.to_string(), "Mock update check failure".to_string());
                }
            }
        }
    } else {
        let npm_path = resolve_npm_path()?;
        let env_allowlist = get_npm_env_allowlist();

        for (name, pkg) in tools {
            // Create temporary userconfig & cache directories
            let temp_dir =
                std::env::temp_dir().join(format!("pct-npm-check-{}", uuid::Uuid::new_v4()));
            let _ = std::fs::create_dir_all(&temp_dir);
            // npm 11 rejects the same config file being loaded under both
            // the user and global scopes, so keep these isolated files distinct.
            let temp_user_cfg = temp_dir.join("user.npmrc");
            let temp_global_cfg = temp_dir.join("global.npmrc");
            let temp_cache = temp_dir.join("cache");
            let _ = std::fs::write(&temp_user_cfg, "");
            let _ = std::fs::write(&temp_global_cfg, "");
            let _ = std::fs::create_dir_all(&temp_cache);

            let args = vec![
                "view".to_string(),
                pkg.to_string(),
                "version".to_string(),
                "--json".to_string(),
                "--registry=https://registry.npmjs.org/".to_string(),
                format!("--userconfig={}", temp_user_cfg.display()),
                format!("--globalconfig={}", temp_global_cfg.display()),
                format!("--cache={}", temp_cache.display()),
                "--prefer-online".to_string(),
            ];

            let runner = ProcessRunner::new();
            let proc_res = runner
                .run_with_stdin_in_environment(
                    &npm_path.to_string_lossy(),
                    &args,
                    None,
                    None,
                    Duration::from_secs(15),
                    None,
                    &env_allowlist,
                )
                .await;

            // Cleanup temp dir
            let _ = std::fs::remove_dir_all(&temp_dir);

            match proc_res {
                Ok(res) => {
                    if res.exit_code == Some(0) {
                        let raw = res.stdout.text.trim();
                        let ver = if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
                            if let Some(s) = val.as_str() {
                                s.to_string()
                            } else {
                                raw.replace('"', "").trim().to_string()
                            }
                        } else {
                            raw.replace('"', "").trim().to_string()
                        };
                        if !ver.is_empty() {
                            latest_results.insert(name.to_string(), ver);
                        } else {
                            latest_errors.insert(
                                name.to_string(),
                                "Empty version response from npm registry.".to_string(),
                            );
                        }
                    } else {
                        let diag = crate::orchestrator::process_runner::format_exit_code_diagnostic(
                            res.exit_code,
                        );
                        let msg = if !res.stderr.text.trim().is_empty() {
                            res.stderr.text.trim().to_string()
                        } else {
                            format!("npm view failed with {diag}")
                        };
                        latest_errors.insert(name.to_string(), msg);
                    }
                }
                Err(e) => {
                    latest_errors.insert(
                        name.to_string(),
                        format!("Failed to spawn npm view: {e}"),
                    );
                }
            }
        }
    }

    let new_check_id = uuid::Uuid::new_v4().to_string();
    let now_rfc = chrono::Utc::now().to_rfc3339();
    {
        let mut guard = LATEST_CACHE.lock().unwrap();
        *guard = Some(EphemeralLatestCache {
            check_id: new_check_id,
            checked_at: Instant::now(),
            checked_at_rfc3339: now_rfc,
            versions: latest_results,
            errors: latest_errors,
            node_path: prereqs.node_path.clone(),
            node_version: prereqs.node_version.clone(),
            npm_path: prereqs.npm_path.clone(),
            npm_version: prereqs.npm_version.clone(),
            cli_paths: current_cli_paths,
        });
    }

    invalidate_cli_tools_cache();
    get_cli_tools_status_cached(true).await
}

fn record_timeout_outcome_unknown(state: CliToolsState, tool_name: &str, message: &str) {
    let mut new_state = state;
    new_state.outcome_unknown = Some(CliToolOutcomeUnknown {
        tool_name: tool_name.to_string(),
        message: message.to_string(),
        recorded_at: chrono::Utc::now().to_rfc3339(),
    });
    let _ = write_cli_tools_state(&new_state);
    invalidate_cli_tools_cache();
}

pub async fn run_cli_install(tool_name: &str) -> Result<CliToolInfo, String> {
    let _lock = CLI_MUTEX.lock().await;

    let prereqs = get_prerequisites_status().await;
    let npm_prefix_path = prereqs.npm_global_prefix.as_deref().map(Path::new);

    // Check if already installed and functional
    if let Some(p) = resolve_cli_path_with_prefix(tool_name, npm_prefix_path) {
        if query_cli_version(&p).await.is_ok() {
            return Err(format!(
                "CLI tool '{tool_name}' is already installed. Use update instead."
            ));
        }
    }

    // Check if an outcome_unknown state is currently recorded
    let state = read_cli_tools_state();
    if let Some(ref unknown) = state.outcome_unknown {
        if unknown.tool_name == tool_name {
            return Err(format!(
                "Previous installation/update of '{}' ended with an unknown outcome: {}. Please verify the installation manually before retrying.",
                tool_name, unknown.message
            ));
        }
    }

    if !prereqs.node_npm_ready {
        return Err("Cannot install: Node.js and npm are required.".to_string());
    }

    let (pkg, display_name, is_preview) = match tool_name {
        "codex" => ("@openai/codex", "Codex CLI", false),
        "dsh" => ("@deepseek-ai/dsh", "DeepSeek Harness", true),
        _ => return Err(format!("Unsupported CLI tool: '{tool_name}'")),
    };

    let npm_path = resolve_npm_path()?;
    if get_effective_npm_prefix(None).is_none() {
        query_npm_global_prefix_validated(&npm_path)
            .await
            .map_err(|e| format!("Cannot install '{tool_name}': invalid npm global prefix ({e})"))?;
    }
    let install_target = format!("{pkg}@latest");

    let env_allowlist = get_npm_env_allowlist();

    let runner = ProcessRunner::new();
    let res = runner
        .run_with_stdin_in_environment(
            &npm_path.to_string_lossy(),
            &["install".to_string(), "-g".to_string(), install_target],
            None,
            None,
            Duration::from_secs(120),
            None,
            &env_allowlist,
        )
        .await;

    match res {
        Ok(proc_res) => {
            if proc_res.timed_out {
                #[cfg(windows)]
                {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }

                record_timeout_outcome_unknown(
                    state,
                    tool_name,
                    "Installation process timed out after 120 seconds",
                );

                return Err(format!(
                    "Installation of '{tool_name}' timed out after 120 seconds. Outcome unknown."
                ));
            }

            if proc_res.exit_code != Some(0) {
                return Err(format!(
                    "npm install failed with exit code {:?}: {}",
                    proc_res.exit_code, proc_res.stderr.text
                ));
            }

            // Post-install verification (§8.2: npm package status + prefix consistency + --version check)
            if !check_npm_package_installed(npm_prefix_path, tool_name) {
                return Err(format!(
                    "Installation completed with exit code 0, but package '{pkg}' was not found in npm global prefix."
                ));
            }

            let path_opt = resolve_cli_path_with_prefix(tool_name, npm_prefix_path);
            let Some(path) = path_opt else {
                return Err(format!(
                    "Installation completed, but executable for '{tool_name}' was not found on PATH or npm global prefix."
                ));
            };

            let version = query_cli_version(&path).await.map_err(|e| {
                format!("Installation completed, but executable for '{tool_name}' failed '--version' check: {e}")
            })?;

            // Clear outcome_unknown if it was recorded
            let mut current_state = read_cli_tools_state();
            if let Some(ref unk) = current_state.outcome_unknown {
                if unk.tool_name == tool_name {
                    current_state.outcome_unknown = None;
                    let _ = write_cli_tools_state(&current_state);
                }
            }

            invalidate_all_cli_caches();

            Ok(CliToolInfo {
                name: tool_name.to_string(),
                display_name: display_name.to_string(),
                installed: true,
                path: Some(path.to_string_lossy().to_string()),
                installed_version: Some(version),
                latest_version: None,
                latest_checked_at: None,
                check_id: None,
                package_name: pkg.to_string(),
                is_preview,
                update_available: false,
                prerequisite_error: None,
                execution_error: None,
                latest_check_error: None,
                outcome_unknown: None,
                status: CliToolStatus::Installed,
            })
        }
        Err(e) => Err(format!("Process spawn error: {e}")),
    }
}

pub async fn run_cli_update(tool_name: &str, check_id: &str) -> Result<CliToolInfo, String> {
    let _lock = CLI_MUTEX.lock().await;

    // Validate check_id and retrieve exact version & cached identity FIRST
    let (exact_version, cached_node_path, cached_npm_path, cached_cli_path) = {
        let guard = LATEST_CACHE.lock().unwrap();
        let cache = guard.as_ref().ok_or_else(|| {
            "No update check has been performed. Please check for updates first.".to_string()
        })?;

        if cache.checked_at.elapsed() >= Duration::from_secs(600) {
            return Err("The update check result has expired (older than 10 minutes). Please check for updates again.".to_string());
        }

        if cache.check_id != check_id {
            return Err(
                "Invalid or superseded update check ID. Please check for updates again."
                    .to_string(),
            );
        }

        let ver = cache
            .versions
            .get(tool_name)
            .ok_or_else(|| format!("No checked version available for tool '{tool_name}'."))?
            .clone();

        let cached_cli = cache.cli_paths.get(tool_name).cloned().flatten();

        (
            ver,
            cache.node_path.clone(),
            cache.npm_path.clone(),
            cached_cli,
        )
    };

    // Check outcome_unknown
    let state = read_cli_tools_state();
    if let Some(ref unknown) = state.outcome_unknown {
        if unknown.tool_name == tool_name {
            return Err(format!(
                "Previous installation/update of '{}' ended with an unknown outcome: {}. Please verify the installation manually before retrying.",
                tool_name, unknown.message
            ));
        }
    }

    let prereqs = get_prerequisites_status().await;
    let npm_prefix_path = prereqs.npm_global_prefix.as_deref().map(Path::new);

    let existing_path = resolve_cli_path_with_prefix(tool_name, npm_prefix_path)
        .ok_or_else(|| format!("CLI tool '{tool_name}' is not installed. Use install instead."))?;

    let existing_version = query_cli_version(&existing_path)
        .await
        .map_err(|e| format!("Failed to determine installed version of '{tool_name}': {e}"))?;

    // Validate that latest version is strictly newer than installed version
    if !compare_semver_update(&existing_version, &exact_version) {
        return Err(format!(
            "Tool '{tool_name}' is already up-to-date (installed: {}, checked: {}).",
            existing_version, exact_version
        ));
    }

    // Validate identity binding: Node, npm, and CLI paths must match check time
    if !prereqs.node_npm_ready {
        return Err("Cannot update: Node.js and npm are required.".to_string());
    }

    if prereqs.node_path != cached_node_path || prereqs.npm_path != cached_npm_path {
        return Err("Node.js or npm runtime path changed since the update check was performed. Please check for updates again.".to_string());
    }

    if Some(existing_path.to_string_lossy().to_string()) != cached_cli_path {
        return Err("CLI executable path changed since the update check was performed. Please check for updates again.".to_string());
    }

    let (pkg, display_name, is_preview) = match tool_name {
        "codex" => ("@openai/codex", "Codex CLI", false),
        "dsh" => ("@deepseek-ai/dsh", "DeepSeek Harness", true),
        _ => return Err(format!("Unsupported CLI tool: '{tool_name}'")),
    };

    let npm_path = resolve_npm_path()?;
    if get_effective_npm_prefix(None).is_none() {
        query_npm_global_prefix_validated(&npm_path)
            .await
            .map_err(|e| format!("Cannot update '{tool_name}': invalid npm global prefix ({e})"))?;
    }
    let install_target = format!("{pkg}@{exact_version}");

    let env_allowlist = get_npm_env_allowlist();

    let runner = ProcessRunner::new();
    let res = runner
        .run_with_stdin_in_environment(
            &npm_path.to_string_lossy(),
            &["install".to_string(), "-g".to_string(), install_target],
            None,
            None,
            Duration::from_secs(120),
            None,
            &env_allowlist,
        )
        .await;

    match res {
        Ok(proc_res) => {
            if proc_res.timed_out {
                #[cfg(windows)]
                {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }

                record_timeout_outcome_unknown(
                    state,
                    tool_name,
                    "Update process timed out after 120 seconds",
                );

                return Err(format!(
                    "Update of '{tool_name}' timed out after 120 seconds. Outcome unknown."
                ));
            }

            if proc_res.exit_code != Some(0) {
                return Err(format!(
                    "npm install failed with exit code {:?}: {}",
                    proc_res.exit_code, proc_res.stderr.text
                ));
            }

            // Post-install verification (§8.2: npm package status + prefix consistency + --version check)
            if !check_npm_package_installed(npm_prefix_path, tool_name) {
                return Err(format!(
                    "Installation completed with exit code 0, but package '{pkg}' was not found in npm global prefix."
                ));
            }

            let path_opt = resolve_cli_path_with_prefix(tool_name, npm_prefix_path);
            let Some(path) = path_opt else {
                return Err(format!(
                    "Update completed, but executable for '{tool_name}' was not found on PATH or npm global prefix."
                ));
            };

            let version = query_cli_version(&path).await.map_err(|e| {
                format!("Update completed, but executable for '{tool_name}' failed '--version' check: {e}")
            })?;

            // Clear outcome_unknown if it was recorded
            let mut current_state = read_cli_tools_state();
            if let Some(ref unk) = current_state.outcome_unknown {
                if unk.tool_name == tool_name {
                    current_state.outcome_unknown = None;
                    let _ = write_cli_tools_state(&current_state);
                }
            }

            invalidate_all_cli_caches();

            Ok(CliToolInfo {
                name: tool_name.to_string(),
                display_name: display_name.to_string(),
                installed: true,
                path: Some(path.to_string_lossy().to_string()),
                installed_version: Some(version),
                latest_version: Some(exact_version),
                latest_checked_at: Some(chrono::Utc::now().to_rfc3339()),
                check_id: Some(check_id.to_string()),
                package_name: pkg.to_string(),
                is_preview,
                update_available: false,
                prerequisite_error: None,
                execution_error: None,
                latest_check_error: None,
                outcome_unknown: None,
                status: CliToolStatus::Installed,
            })
        }
        Err(e) => Err(format!("Process spawn error: {e}")),
    }
}

fn tool_name_to_package_name(tool_name: &str) -> Option<&'static str> {
    match tool_name {
        "codex" => Some("@openai/codex"),
        "dsh" => Some("@deepseek-ai/dsh"),
        _ => None,
    }
}

fn check_npm_package_dir_exists(prefix: &Path, pkg: &str) -> bool {
    let p1 = prefix.join("node_modules").join(pkg);
    let p2 = prefix.join("lib").join("node_modules").join(pkg);
    p1.is_dir() || p2.is_dir()
}

pub fn check_npm_package_installed(npm_prefix: Option<&Path>, tool_name: &str) -> bool {
    let Some(pkg) = tool_name_to_package_name(tool_name) else {
        return false;
    };
    if let Some(prefix) = npm_prefix {
        return check_npm_package_dir_exists(prefix, pkg);
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let win_prefix = PathBuf::from(appdata).join("npm");
            if check_npm_package_dir_exists(&win_prefix, pkg) {
                return true;
            }
        }
    }
    false
}

pub async fn recover_cli_tool_state(tool_name: &str) -> Result<CliToolInfo, String> {
    // 1. Acquire mutex to guarantee no active install/update process runner task in Poverello
    let _lock = CLI_MUTEX.lock().await;

    let state = read_cli_tools_state();
    if let Some(ref unknown) = state.outcome_unknown {
        if unknown.tool_name == tool_name {
            // 2. Debounce/drain check: Ensure valid RFC3339 timestamp and that at least 5 seconds
            // have elapsed since recorded_at so any background process has completely terminated
            match chrono::DateTime::parse_from_rfc3339(&unknown.recorded_at) {
                Ok(dt) => {
                    let elapsed = chrono::Utc::now().signed_duration_since(dt);
                    if elapsed.num_seconds() < 5 {
                        return Err("Process termination drain in progress. Please wait a few seconds before rechecking.".to_string());
                    }
                }
                Err(_) => {
                    return Err("Cannot verify recorded timestamp for unknown outcome state; OUTCOME_UNKNOWN retained.".to_string());
                }
            }

            // 3. Query fresh prerequisites and prefix to ensure state confirmation is possible
            let prereqs = get_prerequisites_status_cached(true).await;
            if !prereqs.node_npm_ready {
                return Err("Cannot recover CLI tool state: Node.js and npm are required to verify tool state. OUTCOME_UNKNOWN retained. Please verify that Node.js and npm are installed and on PATH, then retry recovery.".to_string());
            }

            // 4. Safe recovery (§8.2):
            // Prior process has terminated (drain period elapsed) and environment check succeeded.
            // Clear OUTCOME_UNKNOWN and persist state so the user is unblocked to retry
            // if the tool is absent/broken, or to use the tool if it is verified installed.
            let mut new_state = state;
            new_state.outcome_unknown = None;
            write_cli_tools_state(&new_state).map_err(|e| {
                format!("Failed to persist recovered state: {e}. OUTCOME_UNKNOWN retained.")
            })?;
        }
    }

    invalidate_all_cli_caches();
    let tools = get_cli_tools_status_cached(true).await?;
    tools
        .into_iter()
        .find(|t| t.name == tool_name)
        .ok_or_else(|| format!("CLI tool '{tool_name}' not found."))
}

/// Pure response parsing for 'codex login status'.
/// Distinguishes verified authenticated, explicit unauthenticated, and unknown failure conditions (§12.28.3).
pub fn parse_codex_login_status(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
) -> (String, Option<String>, Option<String>) {
    if timed_out {
        return (
            "unknown".to_string(),
            None,
            Some("Command timed out while checking login status".to_string()),
        );
    }

    if crate::orchestrator::process_runner::is_dll_initialization_failure(exit_code) {
        return (
            "unknown".to_string(),
            None,
            Some("Codex CLI failed to initialize: STATUS_DLL_INIT_FAILED (0xC0000142)".to_string()),
        );
    }

    let combined = format!("{} {}", stdout, stderr);
    let combined_lower = combined.to_lowercase();

    if exit_code == Some(0) {
        let auth_type = if combined_lower.contains("chatgpt") {
            Some("chatgpt".to_string())
        } else if combined_lower.contains("api key") || combined_lower.contains("apikey") {
            Some("api_key".to_string())
        } else if combined_lower.contains("logged in") || combined_lower.contains("authenticated") {
            Some("authenticated".to_string())
        } else {
            None
        };

        if let Some(at) = auth_type {
            return ("authenticated".to_string(), Some(at), None);
        } else {
            return (
                "unknown".to_string(),
                None,
                Some("Status check succeeded with code 0 but output did not confirm authentication".to_string()),
            );
        }
    }

    // Non-zero exit code or unknown exit code
    let is_explicit_unauthenticated = combined_lower.contains("not logged in")
        || combined_lower.contains("unauthenticated")
        || combined_lower.contains("not authenticated")
        || combined_lower.contains("no active login");

    let has_error_signals = combined_lower.contains("error:")
        || combined_lower.contains("fatal:")
        || combined_lower.contains("panic")
        || combined_lower.contains("failed to")
        || combined_lower.contains("command not found")
        || combined_lower.contains("permission denied");

    if is_explicit_unauthenticated && !has_error_signals {
        (
            "not_authenticated".to_string(),
            None,
            Some("Not logged in. Click Login to authenticate.".to_string()),
        )
    } else {
        let diag = crate::orchestrator::process_runner::format_exit_code_diagnostic(exit_code);
        (
            "unknown".to_string(),
            None,
            Some(format!(
                "Status check exit code: {:?} ({})",
                exit_code, diag
            )),
        )
    }
}

/// Pure protocol response parsing for Codex app-server JSON-RPC session (§12.28.3, §12.28.5).
/// Enforces initialize response (id: 1) -> initialized notification -> account/read (id: 2).
/// Separates errors, timeouts, and failures from successful responses, never converting failures
/// into empty Ok results. Excludes PII and raw process outputs from error strings.
pub fn parse_codex_app_server_response(
    stdout: &str,
    _stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
) -> Result<(Option<String>, Option<String>, Option<bool>), String> {
    if timed_out {
        return Err("Codex app-server request timed out".to_string());
    }

    if crate::orchestrator::process_runner::is_dll_initialization_failure(exit_code) {
        return Err("Codex app-server failed to initialize: STATUS_DLL_INIT_FAILED (0xC0000142)".to_string());
    }

    if let Some(code) = exit_code {
        if code != 0 {
            let diag = crate::orchestrator::process_runner::format_exit_code_diagnostic(Some(code));
            return Err(format!("Codex app-server exited with non-zero {}", diag));
        }
    } else {
        return Err("Codex app-server terminated abnormally (no exit code)".to_string());
    }

    let mut init_success = false;
    let mut account_res: Option<Result<(Option<String>, Option<String>, Option<bool>), String>> = None;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue, // ignore non-JSON or banner lines
        };

        let id = val.get("id").and_then(|i| i.as_i64());

        // Check initialize response (id: 1)
        if id == Some(1) {
            if let Some(err) = val.get("error") {
                let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
                return Err(format!("JSON-RPC initialize error code {code}"));
            }
            if val.get("result").is_some() {
                init_success = true;
            }
        }

        // Check account/read response (id: 2)
        if id == Some(2) {
            if !init_success {
                return Err("Received account/read response before successful initialize".to_string());
            }
            if let Some(err) = val.get("error") {
                let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
                account_res = Some(Err(format!("JSON-RPC account/read error code {code}")));
                break;
            }
            if let Some(result_obj) = val.get("result").and_then(|r| r.as_object()) {
                let requires_openai_auth = result_obj
                    .get("requiresOpenaiAuth")
                    .and_then(|b| b.as_bool());

                let mut auth_method = None;
                let mut account_identity = None;

                if let Some(acc) = result_obj.get("account").and_then(|a| a.as_object()) {
                    auth_method = acc.get("type").and_then(|t| t.as_str()).map(|s| s.to_string());
                    if let Some(email) = acc.get("email").and_then(|e| e.as_str()) {
                        let trimmed_email = email.trim();
                        if !trimmed_email.is_empty() {
                            account_identity = Some(trimmed_email.to_string());
                        }
                    }
                }
                account_res = Some(Ok((auth_method, account_identity, requires_openai_auth)));
                break;
            } else {
                account_res = Some(Err("Invalid account/read response: missing result object".to_string()));
                break;
            }
        }
    }

    if !init_success {
        return Err("Missing or failed initialize handshake from Codex app-server".to_string());
    }

    match account_res {
        Some(res) => res,
        None => Err("Missing account/read response from Codex app-server".to_string()),
    }
}

pub async fn get_codex_account_info() -> Result<CodexAccountInfo, String> {
    get_codex_account_info_cached(false).await
}

pub async fn get_codex_account_info_cached(force_refresh: bool) -> Result<CodexAccountInfo, String> {
    if !force_refresh {
        let guard = CODEX_ACCOUNT_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < CODEX_ACCOUNT_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let _gate = CODEX_ACCOUNT_GATE.lock().await;

    if !force_refresh {
        let guard = CODEX_ACCOUNT_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < CODEX_ACCOUNT_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let data = get_codex_account_info_uncached().await?;

    {
        let mut guard = CODEX_ACCOUNT_CACHE.lock().unwrap();
        *guard = Some((Instant::now(), data.clone()));
    }

    Ok(data)
}

pub async fn get_codex_account_info_uncached() -> Result<CodexAccountInfo, String> {
    let now = chrono::Utc::now().to_rfc3339();
    let effective_codex_home = crate::codex_global_rules::resolve_codex_home().ok()
        .map(|p| p.to_string_lossy().to_string());

    let path_opt = resolve_cli_path("codex");
    let Some(path) = path_opt else {
        return Ok(CodexAccountInfo {
            installed: false,
            executable_path: None,
            version: None,
            auth_method: None,
            account_identity: None,
            config_profile: None,
            requires_openai_auth: None,
            codex_home: effective_codex_home,
            last_checked_at: Some(now),
        });
    };

    let version = query_cli_version(&path).await.ok();
    let runner = ProcessRunner::new();

    let init_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "poverello",
                "version": "0.26.1"
            }
        }
    });

    let notif_req = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "initialized",
        "params": {}
    });

    let acc_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "account/read",
        "params": {
            "refreshToken": false
        }
    });

    let mut payload = serde_json::to_vec(&init_req).map_err(|e| e.to_string())?;
    payload.push(b'\n');
    let mut notif_bytes = serde_json::to_vec(&notif_req).map_err(|e| e.to_string())?;
    payload.append(&mut notif_bytes);
    payload.push(b'\n');
    let mut acc_bytes = serde_json::to_vec(&acc_req).map_err(|e| e.to_string())?;
    payload.append(&mut acc_bytes);
    payload.push(b'\n');

    let env_vars = get_cli_auth_env_allowlist();

    let proc_res = runner
        .run_with_stdin_in_environment(
            &path.to_string_lossy(),
            &[
                "app-server".to_string(),
                "--listen".to_string(),
                "stdio://".to_string(),
            ],
            None,
            Some(&payload),
            Duration::from_secs(5),
            None,
            &env_vars,
        )
        .await;

    let (auth_method, account_identity, requires_openai_auth) = match proc_res {
        Ok(res) => {
            parse_codex_app_server_response(
                &res.stdout.text,
                &res.stderr.text,
                res.exit_code,
                res.timed_out,
            )?
        }
        Err(e) => return Err(format!("Process spawn error: {e}")),
    };

    Ok(CodexAccountInfo {
        installed: true,
        executable_path: Some(path.to_string_lossy().to_string()),
        version,
        auth_method,
        account_identity,
        config_profile: None,
        requires_openai_auth,
        codex_home: effective_codex_home,
        last_checked_at: Some(now),
    })
}

pub fn get_cli_auth_env_allowlist() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut vars = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for (k, v) in get_cli_tools_env_allowlist() {
        let k_str = k.to_string_lossy().to_ascii_lowercase();
        #[cfg(windows)]
        {
            if k_str == "systemroot" || k_str == "windir" {
                continue;
            }
        }
        if seen.insert(k_str) {
            vars.push((k, v));
        }
    }

    if let Ok(ch) = std::env::var("CODEX_HOME") {
        let trimmed = ch.trim();
        if !trimmed.is_empty() {
            let k_lower = "codex_home".to_string();
            if seen.insert(k_lower) {
                vars.push(("CODEX_HOME".into(), trimmed.into()));
            }
        }
    }

    vars
}

pub async fn get_cli_auth_status() -> Result<Vec<CliAuthInfo>, String> {
    get_cli_auth_status_cached(false).await
}

pub async fn get_cli_auth_status_cached(force_refresh: bool) -> Result<Vec<CliAuthInfo>, String> {
    if !force_refresh {
        let guard = AUTH_STATUS_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < AUTH_STATUS_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let _gate = AUTH_STATUS_GATE.lock().await;

    if force_refresh {
        request_dsh_auth_status_refresh().await;
    }

    if !force_refresh {
        let guard = AUTH_STATUS_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < AUTH_STATUS_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let data = get_cli_auth_status_uncached().await?;

    {
        let mut guard = AUTH_STATUS_CACHE.lock().unwrap();
        *guard = Some((Instant::now(), data.clone()));
    }

    Ok(data)
}

pub async fn get_cli_auth_status_uncached() -> Result<Vec<CliAuthInfo>, String> {
    let mut results = Vec::new();
    let now = chrono::Utc::now().to_rfc3339();
    let effective_codex_home = crate::codex_global_rules::resolve_codex_home().ok()
        .map(|p| p.to_string_lossy().to_string());

    // 1. Codex CLI
    let codex_path = resolve_cli_path("codex");
    let codex_auth = if let Some(path) = codex_path {
        let runner = ProcessRunner::new();
        let env_vars = get_cli_auth_env_allowlist();
        let res = runner
            .run_with_stdin_in_environment(
                &path.to_string_lossy(),
                &["login".to_string(), "status".to_string()],
                None,
                None,
                Duration::from_secs(5),
                None,
                &env_vars,
            )
            .await;

        match res {
            Ok(proc_res) => {
                let (status, auth_type, message) = parse_codex_login_status(
                    &proc_res.stdout.text,
                    &proc_res.stderr.text,
                    proc_res.exit_code,
                    proc_res.timed_out,
                );

                // If authenticated, attempt to retrieve verified account identity via app-server read
                let account_identity = if status == "authenticated" {
                    get_codex_account_info_cached(false).await.ok().and_then(|info| info.account_identity)
                } else {
                    None
                };

                CliAuthInfo {
                    name: "codex".to_string(),
                    status,
                    auth_type,
                    message,
                    can_launch_login: true,
                    account_identity,
                    codex_home: effective_codex_home.clone(),
                    last_checked_at: Some(now.clone()),
                    dsh_api_key_status: None,
                    dsh_account_status: None,
                    dsh_api_connection_status: None,
                    dsh_web_status: None,
                    dsh_diagnostic: None,
                    dsh_monitor_session_id: None,
                    dsh_open_web_pending: None,
                    dsh_open_web_result: None,
                }
            }
            Err(e) => CliAuthInfo {
                name: "codex".to_string(),
                status: "unknown".to_string(),
                auth_type: None,
                message: Some(format!("Failed to execute 'codex login status': {e}")),
                can_launch_login: true,
                account_identity: None,
                codex_home: effective_codex_home.clone(),
                last_checked_at: Some(now.clone()),
                dsh_api_key_status: None,
                dsh_account_status: None,
                dsh_api_connection_status: None,
                dsh_web_status: None,
                dsh_diagnostic: None,
                dsh_monitor_session_id: None,
                dsh_open_web_pending: None,
                dsh_open_web_result: None,
            },
        }
    } else {
        CliAuthInfo {
            name: "codex".to_string(),
            status: "unknown".to_string(),
            auth_type: None,
            message: Some("Codex CLI is not installed.".to_string()),
            can_launch_login: false,
            account_identity: None,
            codex_home: effective_codex_home.clone(),
            last_checked_at: Some(now.clone()),
            dsh_api_key_status: None,
            dsh_account_status: None,
            dsh_api_connection_status: None,
            dsh_web_status: None,
            dsh_diagnostic: None,
            dsh_monitor_session_id: None,
            dsh_open_web_pending: None,
            dsh_open_web_result: None,
        }
    };
    results.push(codex_auth);

    // 2. DeepSeek Harness (catalog ID: dsh)
    let dsh_path = resolve_cli_path("dsh");
    let dsh_installed = dsh_path.is_some();
    let dsh_full = read_dsh_auth_status_full(&dsh_auth_status_path());
    let gateway_api_key_configured = crate::resolve_api_key_env_var("DEEPSEEK_API_KEY").is_some();
    results.push(CliAuthInfo {
        name: "dsh".to_string(),
        status: "unknown".to_string(),
        auth_type: None,
        message: if dsh_installed { None } else { Some("DeepSeek Harness is not installed.".to_string()) },
        can_launch_login: dsh_installed,
        account_identity: None,
        codex_home: None,
        last_checked_at: dsh_full.observed_at.or_else(|| Some(now.clone())),
        dsh_api_key_status: Some(
            if gateway_api_key_configured {
                "configured"
            } else {
                "not_configured"
            }
            .to_string(),
        ),
        dsh_account_status: Some(dsh_full.account_status),
        dsh_api_connection_status: Some(dsh_full.api_connection_status),
        dsh_web_status: Some(dsh_full.web_status),
        dsh_diagnostic: dsh_full.diagnostic,
        dsh_monitor_session_id: dsh_full.monitor_session_id,
        dsh_open_web_pending: dsh_full.open_web_pending,
        dsh_open_web_result: dsh_full.open_web_result,
    });

    Ok(results)
}

fn redact_dsh_api_secret(text: &str, api_key: Option<&str>) -> String {
    let mut sanitized = crate::orchestrator::secrets::SecretRedactor::new().redact_secrets(text);
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            sanitized = sanitized.replace(trimmed, "[REDACTED_SECRET]");
        }
    }
    sanitized
}

pub async fn test_dsh_api_connection() -> DshApiConnectionTestResult {
    let api_key = crate::resolve_api_key_env_var("DEEPSEEK_API_KEY");
    test_dsh_api_connection_with_base_url("https://api.deepseek.com", api_key.as_deref()).await
}

pub async fn test_dsh_api_connection_with_base_url(
    base_url: &str,
    api_key: Option<&str>,
) -> DshApiConnectionTestResult {
    let checked_at = chrono::Utc::now().to_rfc3339();
    let Some(raw_key) = api_key.map(str::trim).filter(|k| !k.is_empty()) else {
        return DshApiConnectionTestResult {
            status: "not_configured".to_string(),
            http_status: None,
            checked_at,
            message: "DEEPSEEK_API_KEY is not configured in Gateway.".to_string(),
        };
    };

    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return DshApiConnectionTestResult {
                status: "connection_error".to_string(),
                http_status: None,
                checked_at,
                message: redact_dsh_api_secret(
                    &format!("Failed to build HTTP client: {e}"),
                    Some(raw_key),
                ),
            };
        }
    };

    let endpoint = format!("{}/models", base_url.trim_end_matches('/'));
    let response = match client
        .get(&endpoint)
        .bearer_auth(raw_key)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(e) => {
            return DshApiConnectionTestResult {
                status: "connection_error".to_string(),
                http_status: None,
                checked_at,
                message: redact_dsh_api_secret(&format!("Connection failed: {e}"), Some(raw_key)),
            };
        }
    };

    let status_code = response.status().as_u16();
    if status_code == 200 {
        match response.json::<serde_json::Value>().await {
            Ok(val) if val.is_object() || val.is_array() => DshApiConnectionTestResult {
                status: "available".to_string(),
                http_status: Some(200),
                checked_at,
                message: "DeepSeek API is available.".to_string(),
            },
            Ok(_) | Err(_) => DshApiConnectionTestResult {
                status: "connection_error".to_string(),
                http_status: Some(200),
                checked_at,
                message: "DeepSeek API returned an unexpected non-JSON response.".to_string(),
            },
        }
    } else if status_code == 401 {
        DshApiConnectionTestResult {
            status: "auth_error".to_string(),
            http_status: Some(401),
            checked_at,
            message: "DeepSeek API key was rejected (HTTP 401).".to_string(),
        }
    } else if matches!(status_code, 402 | 403 | 429) {
        DshApiConnectionTestResult {
            status: "permission_or_quota_error".to_string(),
            http_status: Some(status_code),
            checked_at,
            message: format!(
                "DeepSeek API returned HTTP {status_code} (quota, billing, or permission limit)."
            ),
        }
    } else {
        DshApiConnectionTestResult {
            status: "connection_error".to_string(),
            http_status: Some(status_code),
            checked_at,
            message: format!("DeepSeek API returned HTTP {status_code}."),
        }
    }
}

pub fn launch_cli_auth(tool_name: &str) -> Result<(), String> {
    launch_cli_auth_with_resource_dir(tool_name, None)
}

pub fn launch_cli_auth_with_resource_dir(
    tool_name: &str,
    resource_dir: Option<&Path>,
) -> Result<(), String> {
    invalidate_auth_caches();
    let clean_tool = tool_name.trim().to_lowercase();
    let (cmd, args) = match clean_tool.as_str() {
        "codex" => ("codex", vec!["login"]),
        "dsh" | "deepseek" => ("dsh", vec!["web"]),
        "antigravity_cli" => {
            let is_dev = true;
            let exe_path = default_antigravity_cli_exe_path();
            return launch_antigravity_cli_auth_with_channel(exe_path.as_deref(), is_dev, None);
        }
        _ => return Err(format!("Unsupported tool for auth launch: {tool_name}")),
    };

    let temp_launch_dir =
        std::env::temp_dir().join(format!("poverello-launch-{}", uuid::Uuid::new_v4()));
    let _ = std::fs::create_dir_all(&temp_launch_dir);

    #[cfg(windows)]
    {
        if clean_tool == "dsh" || clean_tool == "deepseek" {
            std::fs::create_dir_all(&temp_launch_dir)
                .map_err(|e| format!("Failed to create DeepSeek Harness launch directory: {e}"))?;
            let node_path = resolve_node_path()?;
            let dsh_shim = resolve_cli_path("dsh")
                .ok_or_else(|| "DeepSeek Harness is not installed or its command could not be resolved".to_string())?;
            let dsh_entry = resolve_dsh_cli_entry_from_shim(&dsh_shim)?;
            let monitor_path = temp_launch_dir.join("dsh-launch-monitor.js");
            std::fs::write(&monitor_path, include_str!("../resources/dsh_auth_monitor.cjs"))
                .map_err(|e| format!("Failed to prepare DeepSeek Harness launch monitor: {e}"))?;

            use std::os::windows::process::CommandExt;
            let mut command = std::process::Command::new(&node_path);
            command
                .arg(&monitor_path)
                .arg(&dsh_entry)
                .arg(dsh_auth_status_path());
            if let Some(koffi_path) = resolve_koffi_module_path(resource_dir) {
                command.arg(koffi_path);
            }
            if let Some(api_key) = crate::resolve_api_key_env_var("DEEPSEEK_API_KEY") {
                command.env("DEEPSEEK_API_KEY", api_key);
            }
            command
                .current_dir(&temp_launch_dir)
                .creation_flags(0x00000010) // CREATE_NEW_CONSOLE; avoids cmd.exe quoting and shim resolution.
                .spawn()
                .map_err(|e| format!("Failed to launch visible console for DeepSeek Harness: {e}"))?;
            return Ok(());
        }

        let full_args = if args.is_empty() {
            cmd.to_string()
        } else {
            format!("{cmd} {}", args.join(" "))
        };
        std::process::Command::new("cmd.exe")
            .arg("/c")
            .arg("start")
            .arg(format!("Poverello - {cmd} Auth"))
            .arg("cmd.exe")
            .arg("/k")
            .arg(&full_args)
            .current_dir(&temp_launch_dir)
            .spawn()
            .map_err(|e| format!("Failed to launch visible console for {cmd}: {e}"))?;
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new(cmd)
            .args(&args)
            .current_dir(&temp_launch_dir)
            .spawn()
            .map_err(|e| format!("Failed to spawn {cmd}: {e}"))?;
    }

    Ok(())
}

pub fn open_node_download_page() -> Result<(), String> {
    const NODE_URL: &str = "https://nodejs.org/en/download/";
    #[cfg(windows)]
    {
        std::process::Command::new("cmd.exe")
            .arg("/c")
            .arg("start")
            .arg(NODE_URL)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {e}"))?;
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(NODE_URL)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {e}"))?;
    }
    Ok(())
}

// =============================================================================
// Node.js (WinGet) Check / Install / Upgrade Management
// =============================================================================

pub const NODE_WINGET_PACKAGE_ID: &str = "OpenJS.NodeJS.LTS";
const NODE_WINGET_CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const NODE_WINGET_ACTION_TIMEOUT: Duration = Duration::from_secs(600);
const NODE_WINGET_MAX_OUTPUT_BYTES: usize = 256 * 1024;

// Documented WinGet CLI HRESULT exit codes (kept distinct from MSI / Win32 codes)
const WINGET_EXIT_UPDATE_NOT_APPLICABLE: i32 = 0x8A15_002Bu32 as i32; // -1978335189
const WINGET_EXIT_INSTALL_ALREADY_INSTALLED: i32 = 0x8A15_000Eu32 as i32; // -1978335218
const WINGET_EXIT_REBOOT_REQUIRED_FOR_INSTALL: i32 = 0x8A15_0011u32 as i32;
const WINGET_EXIT_REBOOT_REQUIRED_TO_FINISH: i32 = 0x8A15_0012u32 as i32;
const WINGET_EXIT_REBOOT_REQUIRED_FOR_FINISH: i32 = 0x8A15_0013u32 as i32;
const WINGET_EXIT_INSTALL_ELEVATION_REQUIRED: i32 = 0x8A15_0056u32 as i32;
const HRESULT_ERROR_CANCELLED: i32 = 0x8007_04C7u32 as i32;
const HRESULT_E_ACCESSDENIED: i32 = 0x8007_0005u32 as i32;

// Documented Windows Installer (MSI) & Win32 exit codes
const MSI_EXIT_SUCCESS: i32 = 0;
const MSI_EXIT_USER_CANCELLED: i32 = 1602;
const MSI_EXIT_ANOTHER_INSTALL_IN_PROGRESS: i32 = 1618;
const MSI_EXIT_SUCCESS_REBOOT_REQUIRED: i32 = 3010;
const WIN32_EXIT_ELEVATION_REQUIRED: i32 = 740;
const WIN32_EXIT_CANCELLED: i32 = 1223;

static NODE_NPM_MUTATION_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeWingetCheckStatus {
    NotInstalled,
    UpToDate,
    UpdateAvailable,
    WingetUnavailable,
    UnmanagedInstall,
    CheckFailed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeWingetUpdateInfo {
    pub status: NodeWingetCheckStatus,
    pub winget_available: bool,
    pub package_id: String,
    pub installed_version: Option<String>,
    pub available_version: Option<String>,
    pub checked_at: Option<String>,
    pub can_install: bool,
    pub can_upgrade: bool,
    pub fallback_download_recommended: bool,
    pub error_detail: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeWingetAction {
    Install,
    Upgrade,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeWingetActionOutcome {
    Installed,
    Upgraded,
    AlreadyUpToDate,
    Cancelled,
    ElevationRequired,
    UnmanagedInstall,
    Busy,
    Failed,
    OutcomeUnknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeWingetActionResult {
    pub outcome: NodeWingetActionOutcome,
    pub exit_code: Option<i32>,
    pub before_node_version: Option<String>,
    pub after_node_version: Option<String>,
    pub after_npm_version: Option<String>,
    pub restart_recommended: bool,
    pub prerequisites: NodePrerequisiteStatus,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WingetCommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WingetListEntry {
    installed_version: String,
    available_version: Option<String>,
}

struct AtomicFlagResetGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for AtomicFlagResetGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn extract_clean_semver_token(token: &str) -> Option<String> {
    let trimmed = token.trim().trim_start_matches('v').trim_start_matches('V');
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    if parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn parse_winget_list_entry(output: &str, package_id: &str) -> Option<WingetListEntry> {
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(id_idx) = tokens
            .iter()
            .position(|tok| tok.eq_ignore_ascii_case(package_id))
        else {
            continue;
        };
        let mut versions = Vec::new();
        for tok in &tokens[id_idx + 1..] {
            if *tok == "<" || *tok == ">" {
                continue;
            }
            if let Some(ver) = extract_clean_semver_token(tok) {
                versions.push(ver);
                if versions.len() == 2 {
                    break;
                }
            }
        }
        if let Some(installed_version) = versions.first().cloned() {
            let available_version = versions.get(1).cloned();
            return Some(WingetListEntry {
                installed_version,
                available_version,
            });
        }
    }
    None
}

fn parse_winget_show_version(output: &str, package_id: &str) -> Option<String> {
    let has_package_id = output
        .to_ascii_lowercase()
        .contains(&package_id.to_ascii_lowercase());
    if !has_package_id {
        return None;
    }
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if let Some((label, value)) = line.split_once(':') {
            let label_lower = label.trim().to_ascii_lowercase();
            let is_version_label = label_lower == "version"
                || label_lower == "バージョン"
                || label_lower.contains("version")
                || label_lower.contains("バージョン")
                || label_lower.contains("versión")
                || label_lower.contains("버전")
                || label_lower.contains("版本");
            if is_version_label {
                for tok in value.split_whitespace() {
                    if let Some(ver) = extract_clean_semver_token(tok) {
                        return Some(ver);
                    }
                }
            }
        }
    }
    None
}

fn classify_winget_action_exit_code(
    exit_code: Option<i32>,
    timed_out: bool,
    action: NodeWingetAction,
) -> (NodeWingetActionOutcome, bool) {
    if timed_out {
        return (NodeWingetActionOutcome::OutcomeUnknown, false);
    }
    let Some(code) = exit_code else {
        return (NodeWingetActionOutcome::OutcomeUnknown, false);
    };

    match code {
        MSI_EXIT_SUCCESS => match action {
            NodeWingetAction::Install => (NodeWingetActionOutcome::Installed, false),
            NodeWingetAction::Upgrade => (NodeWingetActionOutcome::Upgraded, false),
        },
        MSI_EXIT_SUCCESS_REBOOT_REQUIRED
        | WINGET_EXIT_REBOOT_REQUIRED_TO_FINISH
        | WINGET_EXIT_REBOOT_REQUIRED_FOR_FINISH => match action {
            NodeWingetAction::Install => (NodeWingetActionOutcome::Installed, true),
            NodeWingetAction::Upgrade => (NodeWingetActionOutcome::Upgraded, true),
        },
        WINGET_EXIT_UPDATE_NOT_APPLICABLE | WINGET_EXIT_INSTALL_ALREADY_INSTALLED => {
            (NodeWingetActionOutcome::AlreadyUpToDate, false)
        }
        MSI_EXIT_USER_CANCELLED | WIN32_EXIT_CANCELLED | HRESULT_ERROR_CANCELLED => {
            (NodeWingetActionOutcome::Cancelled, false)
        }
        WIN32_EXIT_ELEVATION_REQUIRED
        | WINGET_EXIT_INSTALL_ELEVATION_REQUIRED
        | HRESULT_E_ACCESSDENIED => (NodeWingetActionOutcome::ElevationRequired, false),
        MSI_EXIT_ANOTHER_INSTALL_IN_PROGRESS | WINGET_EXIT_REBOOT_REQUIRED_FOR_INSTALL => {
            (NodeWingetActionOutcome::Failed, false)
        }
        _ => (NodeWingetActionOutcome::Failed, false),
    }
}

fn sanitize_winget_detail(output: &WingetCommandOutput) -> Option<String> {
    let combined = if !output.stderr.trim().is_empty() {
        output.stderr.trim()
    } else {
        output.stdout.trim()
    };
    if combined.is_empty() {
        return output.exit_code.map(|c| format!("exit code {c}"));
    }
    let summary: String = combined
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" | ");
    let truncated: String = summary.chars().take(240).collect();
    if truncated.is_empty() {
        output.exit_code.map(|c| format!("exit code {c}"))
    } else {
        Some(truncated)
    }
}

fn invalidate_node_prereqs_cache() {
    if let Ok(mut guard) = NODE_PREREQS_CACHE.lock() {
        *guard = None;
    }
}

fn resolve_winget_path() -> Option<PathBuf> {
    #[cfg(not(windows))]
    {
        None
    }
    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let candidate = PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("WindowsApps")
                .join("winget.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join("winget.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

async fn run_winget_process(
    winget_path: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<WingetCommandOutput, String> {
    use tokio::io::AsyncReadExt;

    let mut cmd = tokio::process::Command::new(winget_path);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn winget: {e}"))?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let mut limited = pipe.take(NODE_WINGET_MAX_OUTPUT_BYTES as u64);
            let _ = limited.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).to_string()
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stderr_pipe {
            let mut limited = pipe.take(NODE_WINGET_MAX_OUTPUT_BYTES as u64);
            let _ = limited.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).to_string()
    });

    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            let stdout = stdout_task.await.unwrap_or_default();
            let stderr = stderr_task.await.unwrap_or_default();
            Ok(WingetCommandOutput {
                exit_code: status.code(),
                stdout,
                stderr,
                timed_out: false,
            })
        }
        Ok(Err(e)) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(format!("Failed waiting for winget: {e}"))
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let stdout = stdout_task.await.unwrap_or_default();
            let stderr = stderr_task.await.unwrap_or_default();
            Ok(WingetCommandOutput {
                exit_code: None,
                stdout,
                stderr,
                timed_out: true,
            })
        }
    }
}

pub async fn check_node_winget_status_with<FRun, FutRun, FPrereq, FutPrereq>(
    winget_path: Option<&Path>,
    mut prereq_fn: FPrereq,
    mut run_fn: FRun,
) -> NodeWingetUpdateInfo
where
    FRun: FnMut(Vec<String>, Duration) -> FutRun,
    FutRun: std::future::Future<Output = Result<WingetCommandOutput, String>>,
    FPrereq: FnMut() -> FutPrereq,
    FutPrereq: std::future::Future<Output = NodePrerequisiteStatus>,
{
    let checked_at = Some(chrono::Utc::now().to_rfc3339());
    let prereqs = prereq_fn().await;

    if winget_path.is_none() {
        return NodeWingetUpdateInfo {
            status: NodeWingetCheckStatus::WingetUnavailable,
            winget_available: false,
            package_id: NODE_WINGET_PACKAGE_ID.to_string(),
            installed_version: prereqs.node_version,
            available_version: None,
            checked_at,
            can_install: false,
            can_upgrade: false,
            fallback_download_recommended: true,
            error_detail: None,
        };
    }

    let list_args = vec![
        "list".to_string(),
        "--id".to_string(),
        NODE_WINGET_PACKAGE_ID.to_string(),
        "--exact".to_string(),
        "--source".to_string(),
        "winget".to_string(),
        "--accept-source-agreements".to_string(),
        "--disable-interactivity".to_string(),
    ];

    let list_out = match run_fn(list_args, NODE_WINGET_CHECK_TIMEOUT).await {
        Ok(out) => out,
        Err(err) => {
            return NodeWingetUpdateInfo {
                status: NodeWingetCheckStatus::CheckFailed,
                winget_available: true,
                package_id: NODE_WINGET_PACKAGE_ID.to_string(),
                installed_version: prereqs.node_version,
                available_version: None,
                checked_at,
                can_install: false,
                can_upgrade: false,
                fallback_download_recommended: true,
                error_detail: Some(err),
            };
        }
    };

    if list_out.timed_out {
        return NodeWingetUpdateInfo {
            status: NodeWingetCheckStatus::CheckFailed,
            winget_available: true,
            package_id: NODE_WINGET_PACKAGE_ID.to_string(),
            installed_version: prereqs.node_version,
            available_version: None,
            checked_at,
            can_install: false,
            can_upgrade: false,
            fallback_download_recommended: true,
            error_detail: Some("WinGet status check timed out.".to_string()),
        };
    }

    if let Some(entry) = parse_winget_list_entry(&list_out.stdout, NODE_WINGET_PACKAGE_ID) {
        let installed_ver = prereqs
            .node_version
            .clone()
            .unwrap_or_else(|| entry.installed_version.clone());

        // Prefer available version from `winget list` if present, otherwise query `winget upgrade --id ...`
        let mut available_ver = entry.available_version;
        if available_ver.is_none() {
            let upgrade_args = vec![
                "upgrade".to_string(),
                "--id".to_string(),
                NODE_WINGET_PACKAGE_ID.to_string(),
                "--exact".to_string(),
                "--source".to_string(),
                "winget".to_string(),
                "--accept-source-agreements".to_string(),
                "--disable-interactivity".to_string(),
            ];
            if let Ok(upg_out) = run_fn(upgrade_args, NODE_WINGET_CHECK_TIMEOUT).await {
                if !upg_out.timed_out {
                    if let Some(upg_entry) =
                        parse_winget_list_entry(&upg_out.stdout, NODE_WINGET_PACKAGE_ID)
                    {
                        available_ver = upg_entry.available_version;
                    }
                }
            }
        }

        let has_update = available_ver
            .as_deref()
            .map(|avail| compare_semver_update(&installed_ver, avail))
            .unwrap_or(false);

        if has_update {
            return NodeWingetUpdateInfo {
                status: NodeWingetCheckStatus::UpdateAvailable,
                winget_available: true,
                package_id: NODE_WINGET_PACKAGE_ID.to_string(),
                installed_version: Some(installed_ver),
                available_version: available_ver,
                checked_at,
                can_install: false,
                can_upgrade: true,
                fallback_download_recommended: false,
                error_detail: None,
            };
        }

        return NodeWingetUpdateInfo {
            status: NodeWingetCheckStatus::UpToDate,
            winget_available: true,
            package_id: NODE_WINGET_PACKAGE_ID.to_string(),
            installed_version: Some(installed_ver),
            available_version: available_ver.or_else(|| Some(entry.installed_version)),
            checked_at,
            can_install: false,
            can_upgrade: false,
            fallback_download_recommended: false,
            error_detail: None,
        };
    }

    // OpenJS.NodeJS.LTS was NOT found in `winget list`.
    // If Node.js is already installed on the machine, treat as unmanaged to avoid unsafe overwrite.
    if prereqs.node_installed {
        return NodeWingetUpdateInfo {
            status: NodeWingetCheckStatus::UnmanagedInstall,
            winget_available: true,
            package_id: NODE_WINGET_PACKAGE_ID.to_string(),
            installed_version: prereqs.node_version,
            available_version: None,
            checked_at,
            can_install: false,
            can_upgrade: false,
            fallback_download_recommended: true,
            error_detail: None,
        };
    }

    // Node.js is not installed -> query `winget show` for target LTS version.
    let show_args = vec![
        "show".to_string(),
        "--id".to_string(),
        NODE_WINGET_PACKAGE_ID.to_string(),
        "--exact".to_string(),
        "--source".to_string(),
        "winget".to_string(),
        "--accept-source-agreements".to_string(),
        "--disable-interactivity".to_string(),
    ];
    let show_out = match run_fn(show_args, NODE_WINGET_CHECK_TIMEOUT).await {
        Ok(out) => out,
        Err(err) => {
            return NodeWingetUpdateInfo {
                status: NodeWingetCheckStatus::CheckFailed,
                winget_available: true,
                package_id: NODE_WINGET_PACKAGE_ID.to_string(),
                installed_version: None,
                available_version: None,
                checked_at,
                can_install: false,
                can_upgrade: false,
                fallback_download_recommended: true,
                error_detail: Some(err),
            };
        }
    };
    if show_out.timed_out {
        return NodeWingetUpdateInfo {
            status: NodeWingetCheckStatus::CheckFailed,
            winget_available: true,
            package_id: NODE_WINGET_PACKAGE_ID.to_string(),
            installed_version: None,
            available_version: None,
            checked_at,
            can_install: false,
            can_upgrade: false,
            fallback_download_recommended: true,
            error_detail: Some("WinGet package lookup timed out.".to_string()),
        };
    }
    let target_ver = parse_winget_show_version(&show_out.stdout, NODE_WINGET_PACKAGE_ID);
    if target_ver.is_none() && show_out.exit_code != Some(0) {
        return NodeWingetUpdateInfo {
            status: NodeWingetCheckStatus::CheckFailed,
            winget_available: true,
            package_id: NODE_WINGET_PACKAGE_ID.to_string(),
            installed_version: None,
            available_version: None,
            checked_at,
            can_install: false,
            can_upgrade: false,
            fallback_download_recommended: true,
            error_detail: sanitize_winget_detail(&show_out),
        };
    }

    NodeWingetUpdateInfo {
        status: NodeWingetCheckStatus::NotInstalled,
        winget_available: true,
        package_id: NODE_WINGET_PACKAGE_ID.to_string(),
        installed_version: None,
        available_version: target_ver,
        checked_at,
        can_install: true,
        can_upgrade: false,
        fallback_download_recommended: false,
        error_detail: None,
    }
}

pub async fn run_node_winget_action_with<FRun, FutRun, FPrereq, FutPrereq, FFallback, FutFallback>(
    winget_path: Option<&Path>,
    action: NodeWingetAction,
    package_id: &str,
    in_flight: &std::sync::atomic::AtomicBool,
    mut prereq_fn: FPrereq,
    mut run_fn: FRun,
    mut fallback_node_version_fn: FFallback,
) -> Result<NodeWingetActionResult, String>
where
    FRun: FnMut(Vec<String>, Duration) -> FutRun,
    FutRun: std::future::Future<Output = Result<WingetCommandOutput, String>>,
    FPrereq: FnMut() -> FutPrereq,
    FutPrereq: std::future::Future<Output = NodePrerequisiteStatus>,
    FFallback: FnMut() -> FutFallback,
    FutFallback: std::future::Future<Output = Option<String>>,
{
    if package_id != NODE_WINGET_PACKAGE_ID {
        return Err(format!(
            "Unsupported WinGet package ID '{package_id}'. Only '{NODE_WINGET_PACKAGE_ID}' is permitted."
        ));
    }

    if in_flight
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        let prerequisites = prereq_fn().await;
        return Ok(NodeWingetActionResult {
            outcome: NodeWingetActionOutcome::Busy,
            exit_code: None,
            before_node_version: prerequisites.node_version.clone(),
            after_node_version: prerequisites.node_version.clone(),
            after_npm_version: prerequisites.npm_version.clone(),
            restart_recommended: false,
            prerequisites,
            detail: Some("Another Node.js WinGet operation is already in progress.".to_string()),
        });
    }
    let _guard = AtomicFlagResetGuard(in_flight);

    let before_prereqs = prereq_fn().await;
    let before_node_version = before_prereqs.node_version.clone();

    if winget_path.is_none() {
        return Ok(NodeWingetActionResult {
            outcome: NodeWingetActionOutcome::Failed,
            exit_code: None,
            before_node_version: before_node_version.clone(),
            after_node_version: before_node_version,
            after_npm_version: before_prereqs.npm_version.clone(),
            restart_recommended: false,
            prerequisites: before_prereqs,
            detail: Some("WinGet is not available on this system.".to_string()),
        });
    }

    // Re-verify existing installation state right before executing install/upgrade
    let preflight_list_args = vec![
        "list".to_string(),
        "--id".to_string(),
        NODE_WINGET_PACKAGE_ID.to_string(),
        "--exact".to_string(),
        "--source".to_string(),
        "winget".to_string(),
        "--accept-source-agreements".to_string(),
        "--disable-interactivity".to_string(),
    ];
    let preflight_list = run_fn(preflight_list_args, NODE_WINGET_CHECK_TIMEOUT)
        .await
        .ok();
    let winget_managed = preflight_list
        .as_ref()
        .filter(|o| !o.timed_out)
        .and_then(|o| parse_winget_list_entry(&o.stdout, NODE_WINGET_PACKAGE_ID))
        .is_some();

    if action == NodeWingetAction::Upgrade && !winget_managed {
        return Ok(NodeWingetActionResult {
            outcome: NodeWingetActionOutcome::UnmanagedInstall,
            exit_code: None,
            before_node_version: before_node_version.clone(),
            after_node_version: before_node_version,
            after_npm_version: before_prereqs.npm_version.clone(),
            restart_recommended: false,
            prerequisites: before_prereqs,
            detail: Some(
                "Existing Node.js installation is not managed as OpenJS.NodeJS.LTS in WinGet."
                    .to_string(),
            ),
        });
    }

    if action == NodeWingetAction::Install && before_prereqs.node_installed && !winget_managed {
        return Ok(NodeWingetActionResult {
            outcome: NodeWingetActionOutcome::UnmanagedInstall,
            exit_code: None,
            before_node_version: before_node_version.clone(),
            after_node_version: before_node_version,
            after_npm_version: before_prereqs.npm_version.clone(),
            restart_recommended: false,
            prerequisites: before_prereqs,
            detail: Some(
                "Node.js is already installed outside WinGet OpenJS.NodeJS.LTS.".to_string(),
            ),
        });
    }

    let subcommand = match action {
        NodeWingetAction::Install => "install",
        NodeWingetAction::Upgrade => "upgrade",
    };
    let action_args = vec![
        subcommand.to_string(),
        "--id".to_string(),
        NODE_WINGET_PACKAGE_ID.to_string(),
        "--exact".to_string(),
        "--source".to_string(),
        "winget".to_string(),
        "--accept-package-agreements".to_string(),
        "--accept-source-agreements".to_string(),
    ];

    let action_out = match run_fn(action_args, NODE_WINGET_ACTION_TIMEOUT).await {
        Ok(out) => out,
        Err(err) => {
            invalidate_node_prereqs_cache();
            let after_prereqs = prereq_fn().await;
            return Ok(NodeWingetActionResult {
                outcome: NodeWingetActionOutcome::Failed,
                exit_code: None,
                before_node_version,
                after_node_version: after_prereqs.node_version.clone(),
                after_npm_version: after_prereqs.npm_version.clone(),
                restart_recommended: false,
                prerequisites: after_prereqs,
                detail: Some(err),
            });
        }
    };

    let (outcome, restart_from_exit_code) =
        classify_winget_action_exit_code(action_out.exit_code, action_out.timed_out, action);

    invalidate_node_prereqs_cache();
    let after_prereqs = prereq_fn().await;
    let fallback_ver = if !after_prereqs.node_installed
        && matches!(
            outcome,
            NodeWingetActionOutcome::Installed | NodeWingetActionOutcome::Upgraded
        ) {
        fallback_node_version_fn().await
    } else {
        None
    };

    let after_node_version = after_prereqs.node_version.clone().or_else(|| fallback_ver.clone());
    let after_npm_version = after_prereqs.npm_version.clone();

    let path_not_reflected = !after_prereqs.node_installed && fallback_ver.is_some();
    let newly_installed =
        !before_prereqs.node_installed && matches!(outcome, NodeWingetActionOutcome::Installed);
    let restart_recommended = restart_from_exit_code || path_not_reflected || newly_installed;

    let detail = match outcome {
        NodeWingetActionOutcome::Installed
        | NodeWingetActionOutcome::Upgraded
        | NodeWingetActionOutcome::AlreadyUpToDate => None,
        _ => sanitize_winget_detail(&action_out),
    };

    Ok(NodeWingetActionResult {
        outcome,
        exit_code: action_out.exit_code,
        before_node_version,
        after_node_version,
        after_npm_version,
        restart_recommended,
        prerequisites: after_prereqs,
        detail,
    })
}

async fn query_known_windows_node_fallback_version() -> Option<String> {
    #[cfg(windows)]
    {
        let known = PathBuf::from(r"C:\Program Files\nodejs\node.exe");
        if known.is_file() {
            if let Ok((ver, _)) = query_node_version(&known).await {
                return Some(ver);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub async fn check_node_winget_status() -> NodeWingetUpdateInfo {
    let winget_path = resolve_winget_path();
    let winget_clone = winget_path.clone();
    check_node_winget_status_with(
        winget_path.as_deref(),
        || async { get_prerequisites_status_uncached().await },
        move |args, timeout| {
            let p = winget_clone.clone();
            async move {
                let path = p.ok_or_else(|| "WinGet not available".to_string())?;
                run_winget_process(&path, &args, timeout).await
            }
        },
    )
    .await
}

pub async fn run_node_winget_action(
    action: NodeWingetAction,
    package_id: String,
) -> Result<NodeWingetActionResult, String> {
    let winget_path = resolve_winget_path();
    let winget_clone = winget_path.clone();
    run_node_winget_action_with(
        winget_path.as_deref(),
        action,
        &package_id,
        &NODE_NPM_MUTATION_IN_FLIGHT,
        || async { get_prerequisites_status_uncached().await },
        move |args, timeout| {
            let p = winget_clone.clone();
            async move {
                let path = p.ok_or_else(|| "WinGet not available".to_string())?;
                run_winget_process(&path, &args, timeout).await
            }
        },
        || async { query_known_windows_node_fallback_version().await },
    )
    .await
}

// =============================================================================
// npm (`latest` Stable Tag) Check & Compatibility-Gated Upgrade Management
// =============================================================================

const NPM_CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const NPM_UPGRADE_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NpmUpdateCheckStatus {
    UpToDate,
    UpdateAvailable,
    NodeIncompatible,
    NodeOrNpmMissing,
    CheckFailed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NpmUpdateInfo {
    pub status: NpmUpdateCheckStatus,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub required_node_engines: Option<String>,
    pub node_version: Option<String>,
    pub checked_at: Option<String>,
    pub can_upgrade: bool,
    pub error_detail: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NpmUpgradeOutcome {
    Upgraded,
    AlreadyUpToDate,
    NodeIncompatible,
    ElevationRequired,
    Busy,
    Failed,
    OutcomeUnknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NpmUpgradeResult {
    pub outcome: NpmUpgradeOutcome,
    pub exit_code: Option<i32>,
    pub before_npm_version: Option<String>,
    pub after_npm_version: Option<String>,
    pub prerequisites: NodePrerequisiteStatus,
    pub detail: Option<String>,
}

fn normalize_npm_semver_branch(branch: &str) -> Result<semver::VersionReq, String> {
    let raw_tokens: Vec<&str> = branch.split_whitespace().collect();
    if raw_tokens.is_empty() {
        return Err("Empty semver range branch".to_string());
    }
    let mut merged: Vec<String> = Vec::new();
    let mut idx = 0;
    while idx < raw_tokens.len() {
        let tok = raw_tokens[idx];
        let is_bare_op = matches!(tok, ">=" | "<=" | ">" | "<" | "=" | "^" | "~");
        if is_bare_op && idx + 1 < raw_tokens.len() {
            merged.push(format!("{}{}", tok, raw_tokens[idx + 1]));
            idx += 2;
        } else {
            merged.push(tok.to_string());
            idx += 1;
        }
    }
    let joined = merged.join(", ");
    semver::VersionReq::parse(&joined)
        .map_err(|e| format!("Invalid semver requirement '{joined}': {e}"))
}

pub fn evaluate_npm_node_compatibility(
    node_version: &str,
    engines_node: Option<&str>,
) -> bool {
    let clean_node = node_version.trim().trim_start_matches('v').trim_start_matches('V');
    let Ok(parsed_node) = semver::Version::parse(clean_node) else {
        return false;
    };
    let Some(range_str) = engines_node.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };

    let branches: Vec<&str> = range_str.split("||").collect();
    let mut parsed_branches = Vec::with_capacity(branches.len());
    for branch in branches {
        match normalize_npm_semver_branch(branch) {
            Ok(req) => parsed_branches.push(req),
            Err(_) => return false,
        }
    }
    parsed_branches.iter().any(|req| req.matches(&parsed_node))
}

fn parse_npm_latest_metadata(stdout: &str) -> Result<(String, Option<String>), String> {
    let json: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("Failed to parse npm metadata JSON: {e}"))?;
    let meta = match &json {
        serde_json::Value::Object(_) => &json,
        serde_json::Value::Array(items) => {
            if items.len() != 1 {
                return Err("npm metadata JSON is missing 'version'.".to_string());
            }
            match &items[0] {
                obj @ serde_json::Value::Object(_) => obj,
                _ => return Err("npm metadata JSON is missing 'version'.".to_string()),
            }
        }
        _ => return Err("npm metadata JSON is missing 'version'.".to_string()),
    };

    let version_raw = meta
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "npm metadata JSON is missing 'version'.".to_string())?;

    let clean_version = version_raw.trim_start_matches('v').trim_start_matches('V');
    semver::Version::parse(clean_version)
        .map_err(|e| format!("Invalid npm version '{version_raw}': {e}"))?;

    let engines_node = meta
        .get("engines")
        .and_then(|e| e.get("node"))
        .and_then(|n| n.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Ok((clean_version.to_string(), engines_node))
}

fn classify_npm_upgrade_failure(
    exit_code: Option<i32>,
    timed_out: bool,
    stdout: &str,
    stderr: &str,
) -> NpmUpgradeOutcome {
    if timed_out || exit_code.is_none() {
        return NpmUpgradeOutcome::OutcomeUnknown;
    }
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    if combined.contains("eacces")
        || combined.contains("eperm")
        || combined.contains("access is denied")
        || combined.contains("permission denied")
        || exit_code == Some(WIN32_EXIT_ELEVATION_REQUIRED)
        || exit_code == Some(HRESULT_E_ACCESSDENIED)
    {
        return NpmUpgradeOutcome::ElevationRequired;
    }
    NpmUpgradeOutcome::Failed
}

fn sanitize_npm_detail(exit_code: Option<i32>, stdout: &str, stderr: &str) -> Option<String> {
    let text = if !stderr.trim().is_empty() {
        stderr.trim()
    } else {
        stdout.trim()
    };
    if text.is_empty() {
        return exit_code.map(|c| format!("exit code {c}"));
    }
    let summary: String = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" | ");
    let truncated: String = summary.chars().take(240).collect();
    if truncated.is_empty() {
        exit_code.map(|c| format!("exit code {c}"))
    } else {
        Some(truncated)
    }
}

async fn run_npm_allowlisted_command(
    npm_path: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<WingetCommandOutput, String> {
    let runner = ProcessRunner::new();
    let env_allowlist = get_npm_env_allowlist();
    match runner
        .run_with_stdin_in_environment(
            &npm_path.to_string_lossy(),
            args,
            None,
            None,
            timeout,
            None,
            &env_allowlist,
        )
        .await
    {
        Ok(res) => Ok(WingetCommandOutput {
            exit_code: res.exit_code,
            stdout: res.stdout.text,
            stderr: res.stderr.text,
            timed_out: false,
        }),
        Err(err) => {
            if err.to_ascii_lowercase().contains("timed out") {
                Ok(WingetCommandOutput {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: err,
                    timed_out: true,
                })
            } else {
                Err(err)
            }
        }
    }
}

pub async fn check_npm_latest_status_with<FRun, FutRun, FPrereq, FutPrereq>(
    mut prereq_fn: FPrereq,
    mut run_fn: FRun,
) -> NpmUpdateInfo
where
    FRun: FnMut(PathBuf, Vec<String>, Duration) -> FutRun,
    FutRun: std::future::Future<Output = Result<WingetCommandOutput, String>>,
    FPrereq: FnMut() -> FutPrereq,
    FutPrereq: std::future::Future<Output = NodePrerequisiteStatus>,
{
    let checked_at = Some(chrono::Utc::now().to_rfc3339());
    let prereqs = prereq_fn().await;

    let (Some(node_ver), Some(npm_ver), Some(npm_path_str)) = (
        prereqs.node_version.clone().filter(|_| prereqs.node_installed),
        prereqs.npm_version.clone().filter(|_| prereqs.npm_installed),
        prereqs.npm_path.clone(),
    ) else {
        return NpmUpdateInfo {
            status: NpmUpdateCheckStatus::NodeOrNpmMissing,
            installed_version: prereqs.npm_version,
            latest_version: None,
            required_node_engines: None,
            node_version: prereqs.node_version,
            checked_at,
            can_upgrade: false,
            error_detail: None,
        };
    };

    let args = vec![
        "view".to_string(),
        "npm@latest".to_string(),
        "--json".to_string(),
    ];
    let out = match run_fn(PathBuf::from(npm_path_str), args, NPM_CHECK_TIMEOUT).await {
        Ok(o) => o,
        Err(err) => {
            return NpmUpdateInfo {
                status: NpmUpdateCheckStatus::CheckFailed,
                installed_version: Some(npm_ver),
                latest_version: None,
                required_node_engines: None,
                node_version: Some(node_ver),
                checked_at,
                can_upgrade: false,
                error_detail: Some(err),
            };
        }
    };

    if out.timed_out || out.exit_code != Some(0) {
        return NpmUpdateInfo {
            status: NpmUpdateCheckStatus::CheckFailed,
            installed_version: Some(npm_ver),
            latest_version: None,
            required_node_engines: None,
            node_version: Some(node_ver),
            checked_at,
            can_upgrade: false,
            error_detail: if out.timed_out {
                Some("npm update check timed out.".to_string())
            } else {
                sanitize_npm_detail(out.exit_code, &out.stdout, &out.stderr)
            },
        };
    }

    let (latest_ver, engines_node) = match parse_npm_latest_metadata(&out.stdout) {
        Ok(parsed) => parsed,
        Err(err) => {
            return NpmUpdateInfo {
                status: NpmUpdateCheckStatus::CheckFailed,
                installed_version: Some(npm_ver),
                latest_version: None,
                required_node_engines: None,
                node_version: Some(node_ver),
                checked_at,
                can_upgrade: false,
                error_detail: Some(err),
            };
        }
    };

    if !compare_semver_update(&npm_ver, &latest_ver) {
        return NpmUpdateInfo {
            status: NpmUpdateCheckStatus::UpToDate,
            installed_version: Some(npm_ver),
            latest_version: Some(latest_ver),
            required_node_engines: engines_node,
            node_version: Some(node_ver),
            checked_at,
            can_upgrade: false,
            error_detail: None,
        };
    }

    let compatible = evaluate_npm_node_compatibility(&node_ver, engines_node.as_deref());
    if compatible {
        NpmUpdateInfo {
            status: NpmUpdateCheckStatus::UpdateAvailable,
            installed_version: Some(npm_ver),
            latest_version: Some(latest_ver),
            required_node_engines: engines_node,
            node_version: Some(node_ver),
            checked_at,
            can_upgrade: true,
            error_detail: None,
        }
    } else {
        NpmUpdateInfo {
            status: NpmUpdateCheckStatus::NodeIncompatible,
            installed_version: Some(npm_ver),
            latest_version: Some(latest_ver),
            required_node_engines: engines_node,
            node_version: Some(node_ver),
            checked_at,
            can_upgrade: false,
            error_detail: None,
        }
    }
}

pub async fn run_npm_latest_upgrade_with<FRun, FutRun, FPrereq, FutPrereq>(
    in_flight: &std::sync::atomic::AtomicBool,
    mut prereq_fn: FPrereq,
    mut run_fn: FRun,
) -> NpmUpgradeResult
where
    FRun: FnMut(PathBuf, Vec<String>, Duration) -> FutRun,
    FutRun: std::future::Future<Output = Result<WingetCommandOutput, String>>,
    FPrereq: FnMut() -> FutPrereq,
    FutPrereq: std::future::Future<Output = NodePrerequisiteStatus>,
{
    if in_flight
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        let prerequisites = prereq_fn().await;
        return NpmUpgradeResult {
            outcome: NpmUpgradeOutcome::Busy,
            exit_code: None,
            before_npm_version: prerequisites.npm_version.clone(),
            after_npm_version: prerequisites.npm_version.clone(),
            prerequisites,
            detail: Some("Another Node.js or npm operation is already in progress.".to_string()),
        };
    }
    let _guard = AtomicFlagResetGuard(in_flight);

    // Pre-execution re-verification: never run npm install -g npm@latest unless UpdateAvailable
    let check_info = check_npm_latest_status_with(&mut prereq_fn, &mut run_fn).await;
    let before_prereqs = prereq_fn().await;
    let before_npm_version = before_prereqs.npm_version.clone();

    match check_info.status {
        NpmUpdateCheckStatus::UpToDate => {
            return NpmUpgradeResult {
                outcome: NpmUpgradeOutcome::AlreadyUpToDate,
                exit_code: None,
                before_npm_version: before_npm_version.clone(),
                after_npm_version: before_npm_version,
                prerequisites: before_prereqs,
                detail: None,
            };
        }
        NpmUpdateCheckStatus::NodeIncompatible => {
            return NpmUpgradeResult {
                outcome: NpmUpgradeOutcome::NodeIncompatible,
                exit_code: None,
                before_npm_version: before_npm_version.clone(),
                after_npm_version: before_npm_version,
                prerequisites: before_prereqs,
                detail: check_info.required_node_engines.map(|req| {
                    format!("Installed Node.js does not satisfy npm@latest engines.node ({req}).")
                }),
            };
        }
        NpmUpdateCheckStatus::NodeOrNpmMissing | NpmUpdateCheckStatus::CheckFailed => {
            return NpmUpgradeResult {
                outcome: NpmUpgradeOutcome::Failed,
                exit_code: None,
                before_npm_version: before_npm_version.clone(),
                after_npm_version: before_npm_version,
                prerequisites: before_prereqs,
                detail: check_info
                    .error_detail
                    .or_else(|| Some("Node.js or npm is missing.".to_string())),
            };
        }
        NpmUpdateCheckStatus::UpdateAvailable => {}
    }

    let Some(npm_path_str) = before_prereqs.npm_path.clone() else {
        return NpmUpgradeResult {
            outcome: NpmUpgradeOutcome::Failed,
            exit_code: None,
            before_npm_version: before_npm_version.clone(),
            after_npm_version: before_npm_version,
            prerequisites: before_prereqs,
            detail: Some("npm executable path not found.".to_string()),
        };
    };

    let install_args = vec![
        "install".to_string(),
        "-g".to_string(),
        "npm@latest".to_string(),
    ];
    let out = match run_fn(PathBuf::from(npm_path_str), install_args, NPM_UPGRADE_TIMEOUT).await {
        Ok(o) => o,
        Err(err) => {
            invalidate_node_prereqs_cache();
            let after_prereqs = prereq_fn().await;
            return NpmUpgradeResult {
                outcome: NpmUpgradeOutcome::Failed,
                exit_code: None,
                before_npm_version,
                after_npm_version: after_prereqs.npm_version.clone(),
                prerequisites: after_prereqs,
                detail: Some(err),
            };
        }
    };

    invalidate_node_prereqs_cache();
    let after_prereqs = prereq_fn().await;
    let after_npm_version = after_prereqs.npm_version.clone();

    if out.timed_out || out.exit_code.is_none() {
        return NpmUpgradeResult {
            outcome: NpmUpgradeOutcome::OutcomeUnknown,
            exit_code: out.exit_code,
            before_npm_version,
            after_npm_version,
            prerequisites: after_prereqs,
            detail: sanitize_npm_detail(out.exit_code, &out.stdout, &out.stderr)
                .or_else(|| Some("npm upgrade timed out.".to_string())),
        };
    }

    if out.exit_code == Some(0) {
        if after_prereqs.npm_installed && after_npm_version.is_some() {
            return NpmUpgradeResult {
                outcome: NpmUpgradeOutcome::Upgraded,
                exit_code: out.exit_code,
                before_npm_version,
                after_npm_version,
                prerequisites: after_prereqs,
                detail: None,
            };
        }
        return NpmUpgradeResult {
            outcome: NpmUpgradeOutcome::OutcomeUnknown,
            exit_code: out.exit_code,
            before_npm_version,
            after_npm_version,
            prerequisites: after_prereqs,
            detail: Some(
                "npm upgrade exited 0, but post-upgrade npm version could not be confirmed."
                    .to_string(),
            ),
        };
    }

    let outcome = classify_npm_upgrade_failure(out.exit_code, out.timed_out, &out.stdout, &out.stderr);
    NpmUpgradeResult {
        outcome,
        exit_code: out.exit_code,
        before_npm_version,
        after_npm_version,
        prerequisites: after_prereqs,
        detail: sanitize_npm_detail(out.exit_code, &out.stdout, &out.stderr),
    }
}

pub async fn check_npm_latest_status() -> NpmUpdateInfo {
    check_npm_latest_status_with(
        || async { get_prerequisites_status_uncached().await },
        |npm_path, args, timeout| async move {
            run_npm_allowlisted_command(&npm_path, &args, timeout).await
        },
    )
    .await
}

pub async fn run_npm_latest_upgrade() -> NpmUpgradeResult {
    run_npm_latest_upgrade_with(
        &NODE_NPM_MUTATION_IN_FLIGHT,
        || async { get_prerequisites_status_uncached().await },
        |npm_path, args, timeout| async move {
            run_npm_allowlisted_command(&npm_path, &args, timeout).await
        },
    )
    .await
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntigravityCliPreflightStatus {
    pub is_dev_channel: bool,
    pub installed: bool,
    pub path: Option<String>,
    pub sha256: Option<String>,
    #[serde(default)]
    pub installed_version: Option<String>,
    pub readiness: String,
    pub auth_status: String,
    #[serde(default)]
    pub auth_check_supported: bool,
    #[serde(default)]
    pub auth_checked_at: Option<String>,
    #[serde(default)]
    pub auth_generation: u64,
    #[serde(default)]
    pub status_generation: u64,
    #[serde(default)]
    pub latest_check_supported: bool,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub latest_checked_at: Option<String>,
    #[serde(default)]
    pub latest_check_error: Option<String>,
    #[serde(default)]
    pub outcome_unknown: Option<String>,
    #[serde(default)]
    pub effective_home: Option<String>,
    #[serde(default)]
    pub status_checked_at: Option<String>,
    pub can_launch_login: bool,
    pub reasons: Vec<String>,
    pub profile_retention_notice: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AntigravityStoredCredentialStatus {
    Present,
    NotFound,
    Unknown,
}

#[cfg(windows)]
const ANTIGRAVITY_CREDENTIAL_TARGET: &str = "gemini:antigravity";

fn classify_credential_read_result<F>(
    success: bool,
    credential: *mut std::ffi::c_void,
    last_error: u32,
    not_found_error: u32,
    free: F,
) -> AntigravityStoredCredentialStatus
where
    F: FnOnce(*const std::ffi::c_void),
{
    let has_credential = !credential.is_null();
    if has_credential {
        // The pointer may contain a secret-bearing CREDENTIALW. Never inspect it.
        free(credential.cast_const());
    }

    if success && has_credential {
        AntigravityStoredCredentialStatus::Present
    } else if !success && last_error == not_found_error {
        AntigravityStoredCredentialStatus::NotFound
    } else {
        AntigravityStoredCredentialStatus::Unknown
    }
}

#[cfg(windows)]
fn query_antigravity_stored_credential_presence_with<R, F>(
    read: R,
    free: F,
) -> AntigravityStoredCredentialStatus
where
    R: FnOnce(*const u16, u32, *mut *mut std::ffi::c_void) -> (bool, u32),
    F: FnOnce(*const std::ffi::c_void),
{
    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::CRED_TYPE_GENERIC;

    let target: Vec<u16> = ANTIGRAVITY_CREDENTIAL_TARGET
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut credential: *mut std::ffi::c_void = std::ptr::null_mut();
    let (success, last_error) = read(target.as_ptr(), CRED_TYPE_GENERIC, &mut credential);
    classify_credential_read_result(success, credential, last_error, ERROR_NOT_FOUND, free)
}

pub fn query_antigravity_stored_credential_presence() -> AntigravityStoredCredentialStatus {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::GetLastError;
        use windows_sys::Win32::Security::Credentials::{
            CredFree, CredReadW, CREDENTIALW,
        };

        return query_antigravity_stored_credential_presence_with(
            |target, credential_type, credential| {
                let success = unsafe {
                    CredReadW(
                        target,
                        credential_type,
                        0,
                        credential.cast::<*mut CREDENTIALW>(),
                    )
                } != 0;
                // Capture immediately after the failing API call, before cleanup or other Win32 calls.
                let last_error = if success { 0 } else { unsafe { GetLastError() } };
                (success, last_error)
            },
            |buffer| unsafe { CredFree(buffer) },
        );
    }

    #[cfg(not(windows))]
    {
        AntigravityStoredCredentialStatus::Unknown
    }
}

pub fn antigravity_stored_credential_to_auth_status(
    presence: AntigravityStoredCredentialStatus,
) -> &'static str {
    match presence {
        AntigravityStoredCredentialStatus::Present => "authenticated",
        AntigravityStoredCredentialStatus::NotFound => "not_authenticated",
        AntigravityStoredCredentialStatus::Unknown => "unknown",
    }
}

pub fn apply_windows_stored_credential_auth_status_with<F>(
    status: &mut AntigravityCliPreflightStatus,
    state: &AntigravityAuthState,
    refresh_auth: bool,
    query_fn: F,
) where
    F: FnOnce() -> AntigravityStoredCredentialStatus,
{
    if !status.is_dev_channel || !status.installed {
        return;
    }
    status.auth_check_supported = true;
    let current_gen = state.current_generation();
    status.auth_generation = current_gen;

    if !refresh_auth {
        let guard = state.cache.lock().unwrap();
        if let Some((cached_at, cached_auth, cached_ts, cached_gen)) = guard.as_ref() {
            if cached_at.elapsed() < AUTH_STATUS_CACHE_TTL && *cached_gen == current_gen {
                status.auth_status = cached_auth.clone();
                status.auth_checked_at = Some(cached_ts.clone());
                return;
            }
        }
    }

    let presence = query_fn();
    let mapped = antigravity_stored_credential_to_auth_status(presence);
    let post_gen = state.current_generation();
    if post_gen != current_gen {
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        status.auth_generation = post_gen;
        return;
    }

    let checked_at = chrono::Utc::now().to_rfc3339();
    {
        let mut guard = state.cache.lock().unwrap();
        *guard = Some((
            Instant::now(),
            mapped.to_string(),
            checked_at.clone(),
            current_gen,
        ));
    }
    status.auth_status = mapped.to_string();
    status.auth_checked_at = Some(checked_at);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityCliModelsGoGate {
    pub enabled: bool,
    pub verified_exe_path: Option<PathBuf>,
    pub verified_sha256: Option<String>,
    pub not_authenticated_exit_code: Option<i32>,
}

pub fn default_antigravity_cli_models_go_gate() -> AntigravityCliModelsGoGate {
    // Go gate remains false until authorized live authenticated-vs-unauthenticated verification
    // and OS-level non-browser-launch observation are recorded for the pinned agy.exe SHA-256.
    AntigravityCliModelsGoGate {
        enabled: false,
        verified_exe_path: None,
        verified_sha256: None,
        not_authenticated_exit_code: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityCliAuthLaunchPlan {
    pub exe_path: PathBuf,
    pub working_dir: PathBuf,
    pub creation_flags: u32,
}

const ANTIGRAVITY_AUTH_TEMP_PREFIX: &str = "poverello-agy-auth-";
const WINDOWS_CREATE_NEW_CONSOLE: u32 = 0x00000010;

pub fn default_antigravity_cli_exe_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("agy").join("bin").join("agy.exe"))
}

fn validate_antigravity_cli_exe_path(agy_path: Option<&Path>) -> Result<PathBuf, String> {
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

    let exe = agy_path.ok_or_else(|| {
        "LOCALAPPDATA is not set; cannot resolve fixed agy.exe path.".to_string()
    })?;

    let meta = std::fs::symlink_metadata(exe)
        .map_err(|_| "agy.exe not found at fixed installation path.".to_string())?;

    #[cfg(windows)]
    let is_reparse =
        meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    #[cfg(not(windows))]
    let is_reparse = meta.file_type().is_symlink();

    if is_reparse {
        return Err("agy.exe path is a symbolic link or reparse point.".to_string());
    }
    if !meta.is_file() {
        return Err("agy.exe path is not a regular file.".to_string());
    }
    Ok(exe.to_path_buf())
}

fn cleanup_stale_antigravity_auth_temp_dirs(base_temp: &Path) {
    if let Ok(entries) = std::fs::read_dir(base_temp) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(name_str) = name.to_str() {
                if name_str.starts_with(ANTIGRAVITY_AUTH_TEMP_PREFIX) {
                    let path = entry.path();
                    if path.is_dir() {
                        // Best-effort cleanup of empty stale temp dirs; ignore in-use or non-empty dirs.
                        let _ = std::fs::remove_dir(&path);
                    }
                }
            }
        }
    }
}

pub fn prepare_antigravity_cli_auth_launch(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    temp_root: Option<&Path>,
) -> Result<AntigravityCliAuthLaunchPlan, String> {
    if !is_dev_channel {
        return Err("Antigravity CLI interactive auth launch is restricted to dev builds.".to_string());
    }

    let validated_exe = validate_antigravity_cli_exe_path(agy_path)?;
    let base_temp = temp_root
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);

    cleanup_stale_antigravity_auth_temp_dirs(&base_temp);

    let working_dir = base_temp.join(format!("{ANTIGRAVITY_AUTH_TEMP_PREFIX}{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&working_dir)
        .map_err(|e| format!("Failed to create Antigravity CLI launch directory: {e}"))?;

    Ok(AntigravityCliAuthLaunchPlan {
        exe_path: validated_exe,
        working_dir,
        creation_flags: WINDOWS_CREATE_NEW_CONSOLE,
    })
}

fn spawn_antigravity_cli_auth_with_plan(plan: AntigravityCliAuthLaunchPlan) -> Result<(), String> {
    let mut cmd = std::process::Command::new(&plan.exe_path);
    cmd.current_dir(&plan.working_dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(plan.creation_flags);
    }

    match cmd.spawn() {
        Ok(mut child) => {
            let working_dir = plan.working_dir;
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = std::fs::remove_dir_all(&working_dir);
            });
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&plan.working_dir);
            Err(format!("Failed to launch Antigravity CLI console: {e}"))
        }
    }
}

pub fn launch_antigravity_cli_auth_with_channel(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    temp_root: Option<&Path>,
) -> Result<(), String> {
    let plan = prepare_antigravity_cli_auth_launch(agy_path, is_dev_channel, temp_root)?;
    spawn_antigravity_cli_auth_with_plan(plan)
}

pub fn inspect_antigravity_cli_at(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
) -> AntigravityCliPreflightStatus {
    inspect_antigravity_cli_with_go_gate(
        agy_path,
        user_profile_dir,
        is_dev_channel,
        &default_antigravity_cli_models_go_gate(),
    )
}

pub fn inspect_antigravity_cli_with_go_gate(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
    go_gate: &AntigravityCliModelsGoGate,
) -> AntigravityCliPreflightStatus {
    use sha2::{Digest, Sha256};

    let retention_notice = "Antigravity CLI stores conversation history, cache, and logs in the standard user profile (~/.gemini/antigravity-cli) unless isolated profile separation is verified."
        .to_string();

    if !is_dev_channel {
        return AntigravityCliPreflightStatus {
            is_dev_channel: false,
            installed: false,
            path: None,
            sha256: None,
            installed_version: None,
            readiness: "unavailable".to_string(),
            auth_status: "unknown".to_string(),
            auth_check_supported: false,
            auth_checked_at: None,
            auth_generation: ANTIGRAVITY_CLI_AUTH_STATE.current_generation(),
            status_generation: ANTIGRAVITY_CLI_AUTH_STATE.current_status_generation(),
            latest_check_supported: false,
            latest_version: None,
            update_available: false,
            latest_checked_at: None,
            latest_check_error: None,
            outcome_unknown: None,
            effective_home: None,
            status_checked_at: None,
            can_launch_login: false,
            reasons: vec!["Antigravity CLI external reviewer is restricted to dev builds.".to_string()],
            profile_retention_notice: retention_notice,
        };
    }

    let effective_home = user_profile_dir
        .map(|home| home.join(".gemini").join("antigravity-cli").to_string_lossy().to_string());
    let status_checked_at = Some(chrono::Utc::now().to_rfc3339());

    let mut reasons = Vec::new();
    let mut installed = false;
    let path_str = agy_path.map(|p| p.to_string_lossy().to_string());
    let mut sha256_hex = None;

    match validate_antigravity_cli_exe_path(agy_path) {
        Ok(exe) => {
            installed = true;
            if let Ok(bytes) = std::fs::read(&exe) {
                let mut hasher = Sha256::new();
                hasher.update(&bytes);
                let digest = hasher.finalize();
                sha256_hex = Some(digest.iter().map(|b| format!("{b:02x}")).collect::<String>());
            } else {
                reasons.push("Failed to read agy.exe for SHA-256 verification.".to_string());
            }
        }
        Err(err) => {
            reasons.push(err);
        }
    }

    let readiness = if installed && sha256_hex.is_some() && reasons.is_empty() {
        "available".to_string()
    } else {
        "unavailable".to_string()
    };
    let can_launch_login = installed && reasons.is_empty();
    let auth_check_supported =
        installed && is_antigravity_go_gate_verified(go_gate, agy_path, sha256_hex.as_deref());

    AntigravityCliPreflightStatus {
        is_dev_channel: true,
        installed,
        path: path_str,
        sha256: sha256_hex,
        installed_version: None,
        readiness,
        auth_status: "unknown".to_string(),
        auth_check_supported,
        auth_checked_at: None,
        auth_generation: ANTIGRAVITY_CLI_AUTH_STATE.current_generation(),
        status_generation: ANTIGRAVITY_CLI_AUTH_STATE.current_status_generation(),
        latest_check_supported: true,
        latest_version: None,
        update_available: false,
        latest_checked_at: None,
        latest_check_error: None,
        outcome_unknown: None,
        effective_home,
        status_checked_at,
        can_launch_login,
        reasons,
        profile_retention_notice: retention_notice,
    }
}

pub fn is_antigravity_go_gate_verified(
    go_gate: &AntigravityCliModelsGoGate,
    agy_path: Option<&Path>,
    actual_sha256: Option<&str>,
) -> bool {
    if !go_gate.enabled {
        return false;
    }
    let (Some(verified_path), Some(verified_sha), Some(path), Some(sha)) = (
        go_gate.verified_exe_path.as_deref(),
        go_gate.verified_sha256.as_deref(),
        agy_path,
        actual_sha256,
    ) else {
        return false;
    };
    verified_path == path && verified_sha.eq_ignore_ascii_case(sha)
}

pub fn parse_antigravity_models_auth_output(
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
    timed_out: bool,
    go_gate_verified: bool,
    not_authenticated_exit_code: Option<i32>,
) -> &'static str {
    // Rule 0: Go gate must be verified (including executable SHA-256 match); otherwise always "unknown".
    if !go_gate_verified || timed_out {
        return "unknown";
    }

    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();

    // Rule 1: 8 network/fallback/offline fault markers take strict priority over auth prompts.
    const FAULT_MARKERS: [&str; 8] = [
        "fallback",
        "offline",
        "using default",
        "cached models",
        "failed to fetch",
        "connection refused",
        "timed out",
        "network error",
    ];
    if FAULT_MARKERS.iter().any(|m| combined.contains(m)) {
        return "unknown";
    }

    // Rule 2: Explicit not_authenticated requires BOTH measured exit-code contract AND known auth rejection text.
    const AUTH_REJECTION_MARKERS: [&str; 6] = [
        "not authenticated",
        "unauthenticated",
        "login required",
        "authentication required",
        "please log in",
        "please sign in",
    ];
    let has_auth_rejection = AUTH_REJECTION_MARKERS.iter().any(|m| combined.contains(m));
    if has_auth_rejection {
        if let (Some(ec), Some(expected_ec)) = (exit_code, not_authenticated_exit_code) {
            if ec == expected_ec {
                return "not_authenticated";
            }
        }
        return "unknown";
    }

    // Rule 3: Exit 0 + strict tab-separated `<model-id>\t<display-name>` rows (ignoring blank / "Fetching available models..." header).
    if exit_code != Some(0) {
        return "unknown";
    }

    let mut valid_model_rows = 0usize;
    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim() == "Fetching available models..." {
            continue;
        }
        let Some((model_id, display_name)) = line.split_once('\t') else {
            return "unknown";
        };
        if display_name.contains('\t')
            || model_id.is_empty()
            || !model_id.is_ascii()
            || model_id.chars().any(|c| c.is_whitespace())
            || display_name.trim().is_empty()
        {
            return "unknown";
        }
        valid_model_rows += 1;
    }

    if valid_model_rows > 0 {
        "authenticated"
    } else {
        "unknown"
    }
}

pub fn probe_antigravity_cli_auth_at(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    go_gate: &AntigravityCliModelsGoGate,
    actual_sha256: Option<&str>,
    timeout: Duration,
) -> &'static str {
    if !is_dev_channel {
        return "unknown";
    }
    let Ok(exe) = validate_antigravity_cli_exe_path(agy_path) else {
        return "unknown";
    };
    if !is_antigravity_go_gate_verified(go_gate, Some(&exe), actual_sha256) {
        return "unknown";
    }

    let temp_dir = std::env::temp_dir().join(format!("poverello-agy-models-{}", uuid::Uuid::new_v4()));
    if std::fs::create_dir_all(&temp_dir).is_err() {
        return "unknown";
    }

    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("models")
        .current_dir(&temp_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            let _ = std::fs::remove_dir_all(&temp_dir);
            return "unknown";
        }
    };

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = String::new();
        if let Some(mut s) = stdout_pipe {
            let _ = s.read_to_string(&mut buf);
        }
        let _ = out_tx.send(buf);
    });
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = String::new();
        if let Some(mut s) = stderr_pipe {
            let _ = s.read_to_string(&mut buf);
        }
        let _ = err_tx.send(buf);
    });

    let start = Instant::now();
    let mut exit_code: Option<i32> = None;
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_dir_all(&temp_dir);
                return "unknown";
            }
        }
    }

    if timed_out {
        let _ = std::fs::remove_dir_all(&temp_dir);
        return "unknown";
    }

    // Bounded pipe drain so a lingering descendant handle cannot hang the status command.
    let stdout_str = out_rx.recv_timeout(Duration::from_millis(500)).unwrap_or_default();
    let stderr_str = err_rx.recv_timeout(Duration::from_millis(500)).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&temp_dir);

    parse_antigravity_models_auth_output(
        exit_code,
        &stdout_str,
        &stderr_str,
        false,
        true,
        go_gate.not_authenticated_exit_code,
    )
}

pub const ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_ANTIGRAVITY_READER_THREADS: usize = 16;
static ANTIGRAVITY_ACTIVE_READER_THREADS: AtomicUsize = AtomicUsize::new(0);

struct ReaderThreadSlot;
impl Drop for ReaderThreadSlot {
    fn drop(&mut self) {
        ANTIGRAVITY_ACTIVE_READER_THREADS.fetch_sub(1, Ordering::SeqCst);
    }
}

struct ReaderThreadSlotReservation {
    remaining: usize,
}

impl ReaderThreadSlotReservation {
    fn take_one(&mut self) -> Option<ReaderThreadSlot> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        Some(ReaderThreadSlot)
    }
}

impl Drop for ReaderThreadSlotReservation {
    fn drop(&mut self) {
        if self.remaining > 0 {
            ANTIGRAVITY_ACTIVE_READER_THREADS.fetch_sub(self.remaining, Ordering::SeqCst);
        }
    }
}

fn try_reserve_antigravity_reader_slots(count: usize) -> Option<ReaderThreadSlotReservation> {
    if count == 0 {
        return Some(ReaderThreadSlotReservation { remaining: 0 });
    }
    ANTIGRAVITY_ACTIVE_READER_THREADS
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
            current
                .checked_add(count)
                .filter(|&next| next <= MAX_ANTIGRAVITY_READER_THREADS)
        })
        .ok()
        .map(|_| ReaderThreadSlotReservation { remaining: count })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityProcessOutcome {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub overflowed: bool,
    pub termination_confirmed: bool,
    pub drain_completed: bool,
}

pub fn parse_antigravity_cli_version_output(stdout: &str) -> Option<String> {
    let non_empty: Vec<&str> = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if non_empty.len() != 1 {
        return None;
    }
    let normalized = non_empty[0].strip_prefix('v').unwrap_or(non_empty[0]);
    let parsed = semver::Version::parse(normalized).ok()?;
    if parsed.pre.is_empty() {
        Some(format!("{}.{}.{}", parsed.major, parsed.minor, parsed.patch))
    } else {
        Some(format!(
            "{}.{}.{}-{}",
            parsed.major, parsed.minor, parsed.patch, parsed.pre
        ))
    }
}

pub fn parse_antigravity_changelog_latest_version(stdout: &str) -> Option<String> {
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        let Some(candidate) = trimmed.strip_suffix(':') else {
            continue;
        };
        let normalized = candidate.strip_prefix('v').unwrap_or(candidate);
        if let Ok(parsed) = semver::Version::parse(normalized) {
            return if parsed.pre.is_empty() {
                Some(format!("{}.{}.{}", parsed.major, parsed.minor, parsed.patch))
            } else {
                Some(format!(
                    "{}.{}.{}-{}",
                    parsed.major, parsed.minor, parsed.patch, parsed.pre
                ))
            };
        }
    }
    None
}

fn read_bounded_stream<R: std::io::Read>(
    mut reader: R,
    max_output_bytes: usize,
    discard_after_limit: bool,
    overflow_flag: &AtomicBool,
) -> String {
    use std::io::Read;
    let mut buf = Vec::new();
    let _ = (&mut reader)
        .take((max_output_bytes + 1) as u64)
        .read_to_end(&mut buf);
    if buf.len() > max_output_bytes {
        buf.truncate(max_output_bytes);
        if discard_after_limit {
            let mut scratch = [0u8; 4096];
            while let Ok(n) = reader.read(&mut scratch) {
                if n == 0 {
                    break;
                }
            }
        } else {
            overflow_flag.store(true, Ordering::SeqCst);
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(windows)]
fn finalize_windows_job_termination(
    job_handle: windows_sys::Win32::Foundation::HANDLE,
    process_handle: windows_sys::Win32::Foundation::HANDLE,
    thread_handle: windows_sys::Win32::Foundation::HANDLE,
    force_terminate: bool,
) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::JobObjects::{
        JobObjectBasicAccountingInformation, QueryInformationJobObject, TerminateJobObject,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    let mut job_confirmed = false;
    let mut process_confirmed = false;

    unsafe {
        if force_terminate {
            let _ = TerminateJobObject(job_handle, 1);
        }

        // Step 2: Keep job_handle OPEN while querying ActiveProcesses == 0 within bounded time (up to 2s).
        let wait_start = Instant::now();
        while wait_start.elapsed() < Duration::from_secs(2) {
            let mut acct: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            let ok = QueryInformationJobObject(
                job_handle,
                JobObjectBasicAccountingInformation,
                &mut acct as *mut _ as *mut std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                break;
            }
            if acct.ActiveProcesses == 0 {
                job_confirmed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        // Step 3: Separately wait on the original process handle while keeping handles open.
        if WaitForSingleObject(process_handle, 500) == WAIT_OBJECT_0 {
            process_confirmed = true;
        }

        // Step 4: Only after recording both confirmation outcomes, close all handles.
        CloseHandle(process_handle);
        CloseHandle(thread_handle);
        CloseHandle(job_handle);
    }

    job_confirmed && process_confirmed
}

#[cfg(windows)]
pub fn run_antigravity_cli_command_bounded(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> AntigravityProcessOutcome {
    run_antigravity_cli_command_bounded_with_faults(
        exe,
        args,
        working_dir,
        timeout,
        max_output_bytes,
        false,
        false,
        false,
    )
}

#[cfg(windows)]
pub fn run_antigravity_cli_command_bounded_drain_tail(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> AntigravityProcessOutcome {
    run_antigravity_cli_command_bounded_with_faults(
        exe,
        args,
        working_dir,
        timeout,
        max_output_bytes,
        true,
        false,
        false,
    )
}

#[cfg(windows)]
fn run_antigravity_cli_command_bounded_with_faults(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
    discard_after_limit: bool,
    inject_set_handle_info_failure: bool,
    inject_attr_list_failure: bool,
) -> AntigravityProcessOutcome {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use windows_sys::Win32::Foundation::{
        CloseHandle, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
        WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
        InitializeProcThreadAttributeList, ResumeThread, TerminateProcess,
        UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED,
        EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    };

    const GENERIC_READ_ACCESS: u32 = 0x80000000;

    struct ProcThreadAttrListGuard {
        ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
        _backing: Vec<u64>,
    }
    impl Drop for ProcThreadAttrListGuard {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(self.ptr);
            }
        }
    }

    let fail_outcome = |confirmed: bool| AntigravityProcessOutcome {
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        timed_out: false,
        overflowed: false,
        termination_confirmed: confirmed,
        drain_completed: true,
    };

    // P2: Atomically reserve 2 reader thread slots up front via CAS loop.
    let Some(mut slot_reservation) = try_reserve_antigravity_reader_slots(2) else {
        return fail_outcome(true);
    };

    fn to_wide_null(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn quote_arg(arg: &str) -> String {
        if arg.is_empty() || arg.contains([' ', '\t', '"']) {
            format!("\"{}\"", arg.replace('"', "\\\""))
        } else {
            arg.to_string()
        }
    }

    unsafe {
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };

        let mut stdout_read: HANDLE = std::ptr::null_mut();
        let mut stdout_write: HANDLE = std::ptr::null_mut();
        if CreatePipe(&mut stdout_read, &mut stdout_write, &sa, 0) == 0 {
            return fail_outcome(true);
        }
        if inject_set_handle_info_failure
            || SetHandleInformation(stdout_read, HANDLE_FLAG_INHERIT, 0) == 0
        {
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            return fail_outcome(true);
        }

        let mut stderr_read: HANDLE = std::ptr::null_mut();
        let mut stderr_write: HANDLE = std::ptr::null_mut();
        if CreatePipe(&mut stderr_read, &mut stderr_write, &sa, 0) == 0 {
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            return fail_outcome(true);
        }
        if SetHandleInformation(stderr_read, HANDLE_FLAG_INHERIT, 0) == 0 {
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }

        let nul_wide = to_wide_null(OsStr::new("NUL"));
        let nul_handle = CreateFileW(
            nul_wide.as_ptr(),
            GENERIC_READ_ACCESS,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &sa,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if nul_handle == INVALID_HANDLE_VALUE || nul_handle.is_null() {
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }

        // P1: Strictly limit inherited handles to [nul_handle, stdout_write, stderr_write] via STARTUPINFOEXW.
        let mut inherit_handles: [HANDLE; 3] = [nul_handle, stdout_write, stderr_write];
        let mut attr_size: usize = 0;
        let _ = InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut attr_size);
        if inject_attr_list_failure || attr_size == 0 {
            CloseHandle(nul_handle);
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }
        let mut attr_backing = vec![0u64; attr_size.div_ceil(8)];
        let attr_ptr = attr_backing.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(attr_ptr, 1, 0, &mut attr_size) == 0 {
            CloseHandle(nul_handle);
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }
        let _attr_guard = ProcThreadAttrListGuard {
            ptr: attr_ptr,
            _backing: attr_backing,
        };
        if UpdateProcThreadAttribute(
            attr_ptr,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            inherit_handles.as_mut_ptr() as *const std::ffi::c_void,
            std::mem::size_of_val(&inherit_handles),
            std::ptr::null_mut(),
            std::ptr::null(),
        ) == 0
        {
            CloseHandle(nul_handle);
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }

        let mut cmd_line = quote_arg(&exe.to_string_lossy());
        for arg in args {
            cmd_line.push(' ');
            cmd_line.push_str(&quote_arg(arg));
        }
        let app_wide = to_wide_null(exe.as_os_str());
        let mut cmd_wide = to_wide_null(OsStr::new(&cmd_line));
        let cwd_wide = working_dir.map(|d| to_wide_null(d.as_os_str()));

        let mut si_ex: STARTUPINFOEXW = std::mem::zeroed();
        si_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si_ex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si_ex.StartupInfo.hStdInput = nul_handle;
        si_ex.StartupInfo.hStdOutput = stdout_write;
        si_ex.StartupInfo.hStdError = stderr_write;
        si_ex.lpAttributeList = attr_ptr;

        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let created = CreateProcessW(
            app_wide.as_ptr(),
            cmd_wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_SUSPENDED,
            std::ptr::null(),
            cwd_wide
                .as_ref()
                .map_or(std::ptr::null(), |v| v.as_ptr()),
            &si_ex.StartupInfo,
            &mut pi,
        );

        // Close parent copies of inheritable child stdio handles immediately.
        CloseHandle(nul_handle);
        CloseHandle(stdout_write);
        CloseHandle(stderr_write);

        if created == 0 {
            CloseHandle(stdout_read);
            CloseHandle(stderr_read);
            return fail_outcome(true);
        }

        let job_handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job_handle.is_null() {
            let term_ok = TerminateProcess(pi.hProcess, 1) != 0;
            let wait_ok = WaitForSingleObject(pi.hProcess, 1000) == WAIT_OBJECT_0;
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            CloseHandle(stdout_read);
            CloseHandle(stderr_read);
            return fail_outcome(term_ok && wait_ok);
        }

        let mut ext_limit: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        ext_limit.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let limit_ok = SetInformationJobObject(
            job_handle,
            JobObjectExtendedLimitInformation,
            &ext_limit as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if limit_ok == 0 || AssignProcessToJobObject(job_handle, pi.hProcess) == 0 {
            let term_ok = TerminateProcess(pi.hProcess, 1) != 0;
            let wait_ok = WaitForSingleObject(pi.hProcess, 1000) == WAIT_OBJECT_0;
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            CloseHandle(job_handle);
            CloseHandle(stdout_read);
            CloseHandle(stderr_read);
            return fail_outcome(term_ok && wait_ok);
        }

        if ResumeThread(pi.hThread) == u32::MAX {
            CloseHandle(stdout_read);
            CloseHandle(stderr_read);
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            return fail_outcome(confirmed);
        }

        let overflow_flag = std::sync::Arc::new(AtomicBool::new(false));
        let (out_tx, out_rx) = std::sync::mpsc::channel::<String>();
        let (err_tx, err_rx) = std::sync::mpsc::channel::<String>();

        let out_file = std::fs::File::from_raw_handle(stdout_read as RawHandle);
        let err_file = std::fs::File::from_raw_handle(stderr_read as RawHandle);

        let ov_out = overflow_flag.clone();
        let Some(out_slot) = slot_reservation.take_one() else {
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            return fail_outcome(confirmed);
        };
        if std::thread::Builder::new()
            .name("agy-stdout-reader".to_string())
            .spawn(move || {
                let _slot = out_slot;
                let text = read_bounded_stream(
                    out_file,
                    max_output_bytes,
                    discard_after_limit,
                    &ov_out,
                );
                let _ = out_tx.send(text);
            })
            .is_err()
        {
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            return fail_outcome(confirmed);
        }

        let ov_err = overflow_flag.clone();
        let Some(err_slot) = slot_reservation.take_one() else {
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            return fail_outcome(confirmed);
        };
        if std::thread::Builder::new()
            .name("agy-stderr-reader".to_string())
            .spawn(move || {
                let _slot = err_slot;
                let text = read_bounded_stream(
                    err_file,
                    max_output_bytes,
                    discard_after_limit,
                    &ov_err,
                );
                let _ = err_tx.send(text);
            })
            .is_err()
        {
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            let _ = out_rx.recv_timeout(Duration::from_millis(500));
            return fail_outcome(confirmed);
        }

        let start = Instant::now();
        let mut exit_code: Option<i32> = None;
        let mut timed_out = false;
        let mut overflowed = false;

        loop {
            if overflow_flag.load(Ordering::SeqCst) {
                overflowed = true;
                break;
            }
            if WaitForSingleObject(pi.hProcess, 20) == WAIT_OBJECT_0 {
                let mut code: u32 = 0;
                if GetExitCodeProcess(pi.hProcess, &mut code) != 0 {
                    exit_code = Some(code as i32);
                }
                if overflow_flag.load(Ordering::SeqCst) {
                    overflowed = true;
                }
                break;
            }
            if start.elapsed() >= timeout {
                timed_out = true;
                break;
            }
        }

        let termination_confirmed = finalize_windows_job_termination(
            job_handle,
            pi.hProcess,
            pi.hThread,
            timed_out || overflowed,
        );

        let out_res = out_rx.recv_timeout(Duration::from_millis(500));
        let err_res = err_rx.recv_timeout(Duration::from_millis(500));
        let drain_completed = out_res.is_ok() && err_res.is_ok();

        AntigravityProcessOutcome {
            exit_code,
            stdout: out_res.unwrap_or_default(),
            stderr: err_res.unwrap_or_default(),
            timed_out,
            overflowed,
            termination_confirmed,
            drain_completed,
        }
    }
}

#[cfg(not(windows))]
pub fn run_antigravity_cli_command_bounded(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> AntigravityProcessOutcome {
    use std::io::Read;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(dir) = working_dir {
        cmd.current_dir(dir);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            return AntigravityProcessOutcome {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                overflowed: false,
                termination_confirmed: true,
                drain_completed: true,
            };
        }
    };
    let overflow_flag = std::sync::Arc::new(AtomicBool::new(false));
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let ov_out = overflow_flag.clone();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stdout_pipe {
            let _ = s.take((max_output_bytes + 1) as u64).read_to_end(&mut buf);
            if buf.len() > max_output_bytes {
                ov_out.store(true, Ordering::SeqCst);
                buf.truncate(max_output_bytes);
            }
        }
        let _ = out_tx.send(String::from_utf8_lossy(&buf).into_owned());
    });
    let ov_err = overflow_flag.clone();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stderr_pipe {
            let _ = s.take((max_output_bytes + 1) as u64).read_to_end(&mut buf);
            if buf.len() > max_output_bytes {
                ov_err.store(true, Ordering::SeqCst);
                buf.truncate(max_output_bytes);
            }
        }
        let _ = err_tx.send(String::from_utf8_lossy(&buf).into_owned());
    });

    let start = Instant::now();
    let mut exit_code = None;
    let mut timed_out = false;
    let mut overflowed = false;
    let mut termination_confirmed = false;
    loop {
        if overflow_flag.load(Ordering::SeqCst) {
            overflowed = true;
            let _ = child.kill();
            termination_confirmed = child.wait().is_ok();
            break;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                termination_confirmed = true;
                overflowed = overflow_flag.load(Ordering::SeqCst);
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    termination_confirmed = child.wait().is_ok();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                termination_confirmed = child.wait().is_ok();
                break;
            }
        }
    }
    let out_res = out_rx.recv_timeout(Duration::from_millis(500));
    let err_res = err_rx.recv_timeout(Duration::from_millis(500));
    AntigravityProcessOutcome {
        exit_code,
        stdout: out_res.unwrap_or_default(),
        stderr: err_res.unwrap_or_default(),
        timed_out,
        overflowed,
        termination_confirmed,
        drain_completed: out_res.is_ok() && err_res.is_ok(),
    }
}

#[cfg(not(windows))]
pub fn run_antigravity_cli_command_bounded_drain_tail(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> AntigravityProcessOutcome {
    run_antigravity_cli_command_bounded(exe, args, working_dir, timeout, max_output_bytes)
}

pub fn probe_antigravity_cli_latest_version_at(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    state: &AntigravityAuthState,
    timeout: Duration,
) -> Result<String, String> {
    if !is_dev_channel {
        return Err("Antigravity CLI latest version check is restricted to dev builds.".to_string());
    }
    if state.unconfirmed_processes() > 0 {
        return Err("Previous Antigravity CLI process termination is unconfirmed.".to_string());
    }
    let exe = validate_antigravity_cli_exe_path(agy_path)?;
    let outcome = run_antigravity_cli_command_bounded_drain_tail(
        &exe,
        &["changelog"],
        None,
        timeout,
        ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
    );
    if !outcome.termination_confirmed {
        state.record_unconfirmed_process();
    }
    if outcome.timed_out {
        return Err("Timed out checking Antigravity CLI changelog.".to_string());
    }
    if !outcome.termination_confirmed || !outcome.drain_completed {
        return Err("Failed to confirm Antigravity CLI changelog process cleanup.".to_string());
    }
    if outcome.exit_code != Some(0) {
        return Err(format!(
            "Antigravity CLI changelog exited with code {:?}.",
            outcome.exit_code
        ));
    }
    parse_antigravity_changelog_latest_version(&outcome.stdout)
        .ok_or_else(|| "Failed to parse latest version from Antigravity CLI changelog.".to_string())
}

pub fn compute_antigravity_update_available(
    installed_version: Option<&str>,
    latest_version: Option<&str>,
) -> bool {
    let (Some(inst), Some(lat)) = (installed_version, latest_version) else {
        return false;
    };
    let (Ok(inst_sv), Ok(lat_sv)) = (semver::Version::parse(inst), semver::Version::parse(lat)) else {
        return false;
    };
    lat_sv > inst_sv
}

pub fn probe_antigravity_cli_version_at(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    state: &AntigravityAuthState,
    timeout: Duration,
) -> Option<String> {
    if !is_dev_channel || state.unconfirmed_processes() > 0 {
        return None;
    }
    let exe = validate_antigravity_cli_exe_path(agy_path).ok()?;
    let outcome = run_antigravity_cli_command_bounded(
        &exe,
        &["--version"],
        None,
        timeout,
        ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
    );
    if !outcome.termination_confirmed {
        state.record_unconfirmed_process();
    }
    if outcome.timed_out
        || outcome.overflowed
        || !outcome.termination_confirmed
        || !outcome.drain_completed
        || outcome.exit_code != Some(0)
    {
        return None;
    }
    parse_antigravity_cli_version_output(&outcome.stdout)
}

pub async fn get_antigravity_cli_status_with_runners<FV, FutV, FA, FutA>(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
    refresh_version: bool,
    refresh_auth: bool,
    go_gate: &AntigravityCliModelsGoGate,
    state: &AntigravityAuthState,
    version_runner: FV,
    probe_runner: FA,
) -> AntigravityCliPreflightStatus
where
    FV: FnOnce(PathBuf) -> FutV,
    FutV: std::future::Future<Output = Option<String>>,
    FA: FnOnce(PathBuf, Option<String>, AntigravityCliModelsGoGate) -> FutA,
    FutA: std::future::Future<Output = &'static str>,
{
    let captured_status_gen = state.current_status_generation();
    let mut status =
        inspect_antigravity_cli_with_go_gate(agy_path, user_profile_dir, is_dev_channel, go_gate);
    status.status_generation = captured_status_gen;

    if !is_dev_channel || !status.installed {
        return status;
    }

    let Ok(_exec_read_guard) = state.exec_lock.try_read() else {
        status.installed_version = None;
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        return status;
    };
    if state.update_in_progress.load(Ordering::SeqCst) {
        status.installed_version = None;
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        return status;
    }

    // Re-verify executable identity inside exec read lock.
    let re_verified =
        inspect_antigravity_cli_with_go_gate(agy_path, user_profile_dir, is_dev_channel, go_gate);
    if !re_verified.installed || re_verified.sha256 != status.sha256 {
        status = re_verified;
        status.status_generation = state.current_status_generation();
        if !status.installed {
            return status;
        }
    }

    // Part B1: Installed version lookup (60s TTL + exe_path + sha256 + status_generation cache).
    if let (Some(exe_ref), Some(sha_ref)) = (agy_path, status.sha256.as_deref()) {
        let mut cached_ver: Option<String> = None;
        if !refresh_version {
            let guard = state.version_cache.lock().unwrap();
            if let Some((cached_at, cached_path, cached_sha, ver, cached_gen)) = guard.as_ref() {
                if cached_at.elapsed() < CLI_TOOLS_CACHE_TTL
                    && cached_path == exe_ref
                    && cached_sha == sha_ref
                    && *cached_gen == captured_status_gen
                {
                    cached_ver = Some(ver.clone());
                }
            }
        }
        if let Some(ver) = cached_ver {
            status.installed_version = Some(ver);
        } else if let Some(ver) = version_runner(exe_ref.to_path_buf()).await {
            let post_gen = state.current_status_generation();
            if post_gen == captured_status_gen {
                let mut guard = state.version_cache.lock().unwrap();
                *guard = Some((
                    Instant::now(),
                    exe_ref.to_path_buf(),
                    sha_ref.to_string(),
                    ver.clone(),
                    captured_status_gen,
                ));
                status.installed_version = Some(ver);
            } else {
                status.installed_version = None;
                status.status_generation = post_gen;
                status.auth_generation = state.current_generation();
                status.auth_status = "unknown".to_string();
                status.auth_checked_at = None;
                return status;
            }
        }
    }

    // Populate cached latest-version result if valid (never spawns agy changelog during status load).
    {
        let guard = state.latest_cache.lock().unwrap();
        if let Some((cached_at, cached_latest, cached_ts, cached_gen)) = guard.as_ref() {
            if cached_at.elapsed() < CLI_TOOLS_CACHE_TTL && *cached_gen == captured_status_gen {
                status.latest_version = Some(cached_latest.clone());
                status.latest_checked_at = Some(cached_ts.clone());
                status.latest_check_error = None;
                status.update_available = compute_antigravity_update_available(
                    status.installed_version.as_deref(),
                    status.latest_version.as_deref(),
                );
            }
        }
    }

    let current_gen = state.current_generation();
    status.auth_generation = current_gen;

    let go_verified = is_antigravity_go_gate_verified(go_gate, agy_path, status.sha256.as_deref());
    if !go_verified {
        // P1-1: When Go gate is not verified, never spawn agy models even when refresh_auth = true.
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        return status;
    }

    if !refresh_auth {
        let guard = state.cache.lock().unwrap();
        if let Some((cached_at, cached_auth, cached_ts, cached_gen)) = guard.as_ref() {
            if cached_at.elapsed() < AUTH_STATUS_CACHE_TTL && *cached_gen == current_gen {
                status.auth_status = cached_auth.clone();
                status.auth_checked_at = Some(cached_ts.clone());
                return status;
            }
        }
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        return status;
    }

    let entered_at = Instant::now();
    let _gate = state.gate.lock().await;
    let captured_gen = state.current_generation();
    let captured_status_for_auth = state.current_status_generation();
    if captured_status_for_auth != captured_status_gen {
        status.installed_version = None;
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        status.auth_generation = captured_gen;
        status.status_generation = captured_status_for_auth;
        return status;
    }
    {
        // P2: Coalesce concurrent refresh=true callers if an earlier caller just populated cache while we waited.
        let guard = state.cache.lock().unwrap();
        if let Some((cached_at, cached_auth, cached_ts, cached_gen)) = guard.as_ref() {
            if *cached_at >= entered_at
                && cached_at.elapsed() < AUTH_STATUS_CACHE_TTL
                && *cached_gen == captured_gen
            {
                status.auth_status = cached_auth.clone();
                status.auth_checked_at = Some(cached_ts.clone());
                status.auth_generation = captured_gen;
                return status;
            }
        }
    }
    let exe_buf = match agy_path {
        Some(p) => p.to_path_buf(),
        None => return status,
    };

    let probed_auth = probe_runner(exe_buf, status.sha256.clone(), go_gate.clone()).await;
    let post_gen = state.current_generation();
    let post_status_gen = state.current_status_generation();
    if captured_gen != post_gen || captured_status_for_auth != post_status_gen {
        // P1-2 / P2-3: Cache was invalidated during probe; discard stale result without stamping newer gen.
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        status.auth_generation = post_gen;
        status.status_generation = post_status_gen;
        return status;
    }

    let checked_at = chrono::Utc::now().to_rfc3339();
    {
        let mut guard = state.cache.lock().unwrap();
        *guard = Some((
            Instant::now(),
            probed_auth.to_string(),
            checked_at.clone(),
            captured_gen,
        ));
    }
    status.auth_status = probed_auth.to_string();
    status.auth_checked_at = Some(checked_at);
    status.auth_generation = captured_gen;
    status
}

pub async fn get_antigravity_cli_status_internal<F, Fut>(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
    refresh: bool,
    go_gate: &AntigravityCliModelsGoGate,
    state: &AntigravityAuthState,
    probe_runner: F,
) -> AntigravityCliPreflightStatus
where
    F: FnOnce(PathBuf, Option<String>, AntigravityCliModelsGoGate) -> Fut,
    Fut: std::future::Future<Output = &'static str>,
{
    get_antigravity_cli_status_with_runners(
        agy_path,
        user_profile_dir,
        is_dev_channel,
        false,
        refresh,
        go_gate,
        state,
        |_| async { None },
        probe_runner,
    )
    .await
}

pub async fn check_antigravity_cli_latest_version_internal<FV, FutV, FL, FutL>(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
    go_gate: &AntigravityCliModelsGoGate,
    state: &AntigravityAuthState,
    version_runner: FV,
    latest_runner: FL,
) -> AntigravityCliPreflightStatus
where
    FV: FnOnce(PathBuf) -> FutV,
    FutV: std::future::Future<Output = Option<String>>,
    FL: FnOnce(PathBuf) -> FutL,
    FutL: std::future::Future<Output = Result<String, String>>,
{
    let captured_status_gen = state.current_status_generation();
    let mut status =
        inspect_antigravity_cli_with_go_gate(agy_path, user_profile_dir, is_dev_channel, go_gate);
    status.status_generation = captured_status_gen;

    if !is_dev_channel || !status.installed {
        return status;
    }

    let Ok(_exec_read_guard) = state.exec_lock.try_read() else {
        status.latest_check_error = Some("Antigravity CLI update is in progress.".to_string());
        return status;
    };
    if state.update_in_progress.load(Ordering::SeqCst) {
        status.latest_check_error = Some("Antigravity CLI update is in progress.".to_string());
        return status;
    }
    if state.unconfirmed_processes() > 0 {
        status.latest_check_error =
            Some("Previous Antigravity CLI process termination is unconfirmed.".to_string());
        return status;
    }

    // Re-verify executable identity inside exec read lock.
    let re_verified =
        inspect_antigravity_cli_with_go_gate(agy_path, user_profile_dir, is_dev_channel, go_gate);
    if !re_verified.installed || re_verified.sha256 != status.sha256 {
        status = re_verified;
        status.status_generation = state.current_status_generation();
        if !status.installed {
            return status;
        }
    }

    let Some(exe_ref) = agy_path else {
        return status;
    };

    // Populate installed_version (cache hit or version_runner).
    if let Some(sha_ref) = status.sha256.as_deref() {
        let mut cached_ver: Option<String> = None;
        {
            let guard = state.version_cache.lock().unwrap();
            if let Some((cached_at, cached_path, cached_sha, ver, cached_gen)) = guard.as_ref() {
                if cached_at.elapsed() < CLI_TOOLS_CACHE_TTL
                    && cached_path == exe_ref
                    && cached_sha == sha_ref
                    && *cached_gen == captured_status_gen
                {
                    cached_ver = Some(ver.clone());
                }
            }
        }
        if let Some(ver) = cached_ver {
            status.installed_version = Some(ver);
        } else if let Some(ver) = version_runner(exe_ref.to_path_buf()).await {
            if state.current_status_generation() == captured_status_gen {
                let mut guard = state.version_cache.lock().unwrap();
                *guard = Some((
                    Instant::now(),
                    exe_ref.to_path_buf(),
                    sha_ref.to_string(),
                    ver.clone(),
                    captured_status_gen,
                ));
                status.installed_version = Some(ver);
            } else {
                status.installed_version = None;
                status.status_generation = state.current_status_generation();
                status.auth_generation = state.current_generation();
                return status;
            }
        }
    }

    // Preserve any valid cached auth state without spawning agy models.
    let current_auth_gen = state.current_generation();
    status.auth_generation = current_auth_gen;
    {
        let guard = state.cache.lock().unwrap();
        if let Some((cached_at, cached_auth, cached_ts, cached_gen)) = guard.as_ref() {
            if cached_at.elapsed() < AUTH_STATUS_CACHE_TTL && *cached_gen == current_auth_gen {
                status.auth_status = cached_auth.clone();
                status.auth_checked_at = Some(cached_ts.clone());
            }
        }
    }

    // Single-flight gate for agy changelog to prevent concurrent network/cache writes.
    let entered_at = Instant::now();
    let _latest_gate = state.latest_gate.lock().await;
    let captured_latest_gen = state.current_status_generation();
    if captured_latest_gen != captured_status_gen {
        status.latest_version = None;
        status.update_available = false;
        status.latest_checked_at = None;
        status.latest_check_error = None;
        status.status_generation = captured_latest_gen;
        return status;
    }
    {
        let guard = state.latest_cache.lock().unwrap();
        if let Some((cached_at, cached_latest, cached_ts, cached_gen)) = guard.as_ref() {
            if *cached_at >= entered_at
                && cached_at.elapsed() < CLI_TOOLS_CACHE_TTL
                && *cached_gen == captured_latest_gen
            {
                status.latest_version = Some(cached_latest.clone());
                status.latest_checked_at = Some(cached_ts.clone());
                status.latest_check_error = None;
                status.update_available = compute_antigravity_update_available(
                    status.installed_version.as_deref(),
                    status.latest_version.as_deref(),
                );
                return status;
            }
        }
    }

    match latest_runner(exe_ref.to_path_buf()).await {
        Ok(latest_ver) => {
            let post_gen = state.current_status_generation();
            if post_gen != captured_status_gen {
                status.latest_version = None;
                status.update_available = false;
                status.latest_checked_at = None;
                status.latest_check_error = None;
                status.status_generation = post_gen;
                return status;
            }
            let checked_at = chrono::Utc::now().to_rfc3339();
            {
                let mut guard = state.latest_cache.lock().unwrap();
                *guard = Some((
                    Instant::now(),
                    latest_ver.clone(),
                    checked_at.clone(),
                    captured_status_gen,
                ));
            }
            status.latest_version = Some(latest_ver);
            status.latest_checked_at = Some(checked_at);
            status.latest_check_error = None;
            status.update_available = compute_antigravity_update_available(
                status.installed_version.as_deref(),
                status.latest_version.as_deref(),
            );
        }
        Err(err) => {
            let post_gen = state.current_status_generation();
            if post_gen != captured_status_gen {
                status.latest_version = None;
                status.update_available = false;
                status.latest_checked_at = None;
                status.latest_check_error = None;
                status.status_generation = post_gen;
                return status;
            }
            status.latest_version = None;
            status.update_available = false;
            status.latest_check_error = Some(err);
        }
    }

    status
}

pub async fn check_antigravity_cli_latest_version() -> AntigravityCliPreflightStatus {
    let is_dev = true;
    let exe_path = default_antigravity_cli_exe_path();
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let mut status = check_antigravity_cli_latest_version_internal(
        exe_path.as_deref(),
        home.as_deref(),
        is_dev,
        &default_antigravity_cli_models_go_gate(),
        &ANTIGRAVITY_CLI_AUTH_STATE,
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_version_at(
                    Some(&exe),
                    true,
                    &ANTIGRAVITY_CLI_AUTH_STATE,
                    Duration::from_secs(5),
                )
            })
            .await
            .ok()
            .flatten()
        },
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_latest_version_at(
                    Some(&exe),
                    true,
                    &ANTIGRAVITY_CLI_AUTH_STATE,
                    Duration::from_secs(15),
                )
            })
            .await
            .unwrap_or_else(|_| Err("Antigravity CLI latest version check task failed.".to_string()))
        },
    )
    .await;
    #[cfg(windows)]
    if !status.auth_check_supported && status.is_dev_channel && status.installed {
        apply_windows_stored_credential_auth_status_with(
            &mut status,
            &ANTIGRAVITY_CLI_AUTH_STATE,
            false,
            query_antigravity_stored_credential_presence,
        );
    }
    status
}

pub async fn get_antigravity_cli_status(refresh: Option<bool>) -> AntigravityCliPreflightStatus {
    let is_dev = true;
    let exe_path = default_antigravity_cli_exe_path();
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let go_gate = default_antigravity_cli_models_go_gate();
    let refresh_flag = refresh.unwrap_or(false);
    let mut status = get_antigravity_cli_status_with_runners(
        exe_path.as_deref(),
        home.as_deref(),
        is_dev,
        refresh_flag,
        refresh_flag,
        &go_gate,
        &ANTIGRAVITY_CLI_AUTH_STATE,
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_version_at(
                    Some(&exe),
                    true,
                    &ANTIGRAVITY_CLI_AUTH_STATE,
                    Duration::from_secs(5),
                )
            })
            .await
            .ok()
            .flatten()
        },
        |exe, sha, gate| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_auth_at(
                    Some(&exe),
                    true,
                    &gate,
                    sha.as_deref(),
                    Duration::from_secs(10),
                )
            })
            .await
            .unwrap_or("unknown")
        },
    )
    .await;
    #[cfg(windows)]
    if !go_gate.enabled && status.is_dev_channel && status.installed {
        apply_windows_stored_credential_auth_status_with(
            &mut status,
            &ANTIGRAVITY_CLI_AUTH_STATE,
            refresh_flag,
            query_antigravity_stored_credential_presence,
        );
    }
    status
}

struct AntigravityUpdateFlagGuard<'a>(&'a AtomicBool);

impl Drop for AntigravityUpdateFlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub async fn update_antigravity_cli_internal<FV, FutV, FU, FutU, FR, FutR>(
    agy_path: Option<&Path>,
    state: &AntigravityAuthState,
    version_fn: FV,
    update_fn: FU,
    recheck_fn: FR,
) -> Result<AntigravityCliPreflightStatus, String>
where
    FV: FnOnce(PathBuf) -> FutV,
    FutV: std::future::Future<Output = Option<String>>,
    FU: FnOnce(PathBuf) -> FutU,
    FutU: std::future::Future<Output = AntigravityProcessOutcome>,
    FR: FnOnce() -> FutR,
    FutR: std::future::Future<Output = AntigravityCliPreflightStatus>,
{
    if state.unconfirmed_processes() > 0 {
        return Err("Previous Antigravity CLI process termination is unconfirmed.".to_string());
    }

    let exe = validate_antigravity_cli_exe_path(agy_path)?;

    if state
        .update_in_progress
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Antigravity CLI update is already in progress.".to_string());
    }
    let flag_guard = AntigravityUpdateFlagGuard(&state.update_in_progress);
    let Ok(exec_write_guard) = state.exec_lock.try_write() else {
        return Err("Antigravity CLI is currently busy; try again shortly.".to_string());
    };

    let current_status_gen = state.current_status_generation();
    let cached_latest = {
        let guard = state.latest_cache.lock().unwrap();
        match guard.as_ref() {
            Some((cached_at, latest, _ts, cached_gen))
                if cached_at.elapsed() < CLI_TOOLS_CACHE_TTL && *cached_gen == current_status_gen =>
            {
                latest.clone()
            }
            _ => {
                return Err(
                    "Antigravity CLI latest version check is missing or expired. Please check for updates first."
                        .to_string(),
                );
            }
        }
    };

    let installed_ver = version_fn(exe.clone()).await;
    if !compute_antigravity_update_available(installed_ver.as_deref(), Some(cached_latest.as_str()))
    {
        return Err(
            "Antigravity CLI is already up to date or installed version could not be verified."
                .to_string(),
        );
    }

    let outcome = update_fn(exe).await;
    if !outcome.termination_confirmed {
        state.record_unconfirmed_process();
        return Err("Failed to confirm Antigravity CLI update process termination.".to_string());
    }
    if outcome.timed_out {
        return Err("Timed out updating Antigravity CLI.".to_string());
    }
    if !outcome.drain_completed {
        return Err("Failed to drain Antigravity CLI update output.".to_string());
    }
    if outcome.exit_code != Some(0) {
        let detail = if !outcome.stderr.trim().is_empty() {
            outcome.stderr.trim().to_string()
        } else if !outcome.stdout.trim().is_empty() {
            outcome.stdout.trim().to_string()
        } else {
            format!("exit code {:?}", outcome.exit_code)
        };
        return Err(format!("Antigravity CLI update failed: {detail}"));
    }

    state.invalidate();
    drop(exec_write_guard);
    drop(flag_guard);

    Ok(recheck_fn().await)
}

pub async fn update_antigravity_cli() -> Result<AntigravityCliPreflightStatus, String> {
    let exe_path = default_antigravity_cli_exe_path();
    update_antigravity_cli_internal(
        exe_path.as_deref(),
        &ANTIGRAVITY_CLI_AUTH_STATE,
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_version_at(
                    Some(&exe),
                    true,
                    &ANTIGRAVITY_CLI_AUTH_STATE,
                    Duration::from_secs(5),
                )
            })
            .await
            .ok()
            .flatten()
        },
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                run_antigravity_cli_command_bounded_drain_tail(
                    &exe,
                    &["update"],
                    None,
                    Duration::from_secs(120),
                    256 * 1024,
                )
            })
            .await
            .unwrap_or_else(|_| AntigravityProcessOutcome {
                exit_code: None,
                stdout: String::new(),
                stderr: "Antigravity CLI update task failed.".to_string(),
                timed_out: false,
                overflowed: false,
                termination_confirmed: true,
                drain_completed: false,
            })
        },
        || get_antigravity_cli_status(Some(true)),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_credential_presence_mapping_frees_without_inspecting_buffer() {
        assert_eq!(
            serde_json::to_string(&AntigravityStoredCredentialStatus::Present).unwrap(),
            "\"present\""
        );
        assert_eq!(
            serde_json::to_string(&AntigravityStoredCredentialStatus::NotFound).unwrap(),
            "\"not_found\""
        );
        assert_eq!(
            serde_json::to_string(&AntigravityStoredCredentialStatus::Unknown).unwrap(),
            "\"unknown\""
        );

        let mut freed = 0;
        let present = classify_credential_read_result(
            true,
            1usize as *mut std::ffi::c_void,
            0,
            1168,
            |_| freed += 1,
        );
        assert_eq!(present, AntigravityStoredCredentialStatus::Present);
        assert_eq!(freed, 1);

        let missing = classify_credential_read_result(
            false,
            std::ptr::null_mut(),
            1168,
            1168,
            |_| panic!("must not free a null credential pointer"),
        );
        assert_eq!(missing, AntigravityStoredCredentialStatus::NotFound);

        let unknown = classify_credential_read_result(
            false,
            std::ptr::null_mut(),
            5,
            1168,
            |_| panic!("must not free a null credential pointer"),
        );
        assert_eq!(unknown, AntigravityStoredCredentialStatus::Unknown);

        let mut freed_after_error = 0;
        let error_with_pointer = classify_credential_read_result(
            false,
            2usize as *mut std::ffi::c_void,
            5,
            1168,
            |pointer| {
                assert_eq!(pointer as usize, 2);
                freed_after_error += 1;
            },
        );
        assert_eq!(error_with_pointer, AntigravityStoredCredentialStatus::Unknown);
        assert_eq!(freed_after_error, 1);

        let success_with_null = classify_credential_read_result(
            true,
            std::ptr::null_mut(),
            0,
            1168,
            |_| panic!("must not free a null credential pointer"),
        );
        assert_eq!(success_with_null, AntigravityStoredCredentialStatus::Unknown);
    }

    #[cfg(windows)]
    #[test]
    fn test_antigravity_credential_query_uses_exact_target_and_generic_type() {
        let mut freed = 0;
        let status = query_antigravity_stored_credential_presence_with(
            |target, credential_type, credential| {
                assert_eq!(
                    credential_type,
                    windows_sys::Win32::Security::Credentials::CRED_TYPE_GENERIC
                );
                let mut length = 0;
                unsafe {
                    while *target.add(length) != 0 {
                        length += 1;
                    }
                    let target = std::slice::from_raw_parts(target, length);
                    assert_eq!(String::from_utf16(target).unwrap(), "gemini:antigravity");
                    *credential = 1usize as *mut std::ffi::c_void;
                }
                (true, 0)
            },
            |pointer| {
                assert_eq!(pointer as usize, 1);
                freed += 1;
            },
        );

        assert_eq!(status, AntigravityStoredCredentialStatus::Present);
        assert_eq!(freed, 1);
    }

    #[test]
    fn test_cli_path_resolution_non_existent() {
        let res = resolve_cli_path("non_existent_random_tool_xyz_12345");
        assert!(res.is_none());
    }

    #[test]
    fn test_dsh_auth_snapshot_keeps_credentials_and_api_connectivity_distinct() {
        let snapshot = DshAuthStatusSnapshot {
            api_key_status: "configured".into(),
            account_status: "signed_out".into(),
            api_connection_status: "configured".into(),
            web_status: "running".into(),
            observed_at: chrono::Utc::now().to_rfc3339(),
            diagnostic: Some(DshLaunchDiagnostic {
                outcome: "running".into(),
                started_at: Some(chrono::Utc::now().to_rfc3339()),
                ended_at: None,
                executable: Some("C:\\Program Files\\nodejs\\node.exe".into()),
                args: vec!["dsh web".into()],
                cwd: Some("C:\\Temp".into()),
                pid: Some(123),
                exit_code: None,
                exit_signal: None,
                error: None,
                log_path: Some("C:\\AppData\\dsh-web-startup.log".into()),
                log_write_failed: false,
            }),
            monitor_session_id: None,
            open_web_pending: None,
            open_web_result: None,
        };
        let normalized = normalize_dsh_status(Some(snapshot));
        assert_eq!(normalized.0, "configured");
        assert_eq!(normalized.1, "signed_out");
        assert_eq!(normalized.2, "not_tested");
        assert_eq!(normalized.3, "running");
        assert!(normalized.4.is_some());
        assert_eq!(normalized.5.as_ref().unwrap().pid, Some(123));
    }

    #[test]
    fn test_dsh_auth_snapshot_stale_or_invalid_values_fail_closed() {
        let diagnostic = DshLaunchDiagnostic {
            outcome: "exited_with_error".into(),
            started_at: Some("2026-01-01T00:00:00Z".into()),
            ended_at: Some("2026-01-01T00:00:01Z".into()),
            executable: None,
            args: Vec::new(),
            cwd: None,
            pid: Some(99),
            exit_code: Some(1),
            exit_signal: None,
            error: Some("startup failed".into()),
            log_path: Some("dsh-web-startup.log".into()),
            log_write_failed: false,
        };
        let stale = DshAuthStatusSnapshot {
            api_key_status: "configured".into(),
            account_status: "credential_stored".into(),
            api_connection_status: "connected".into(),
            web_status: "stopped".into(),
            observed_at: "2020-01-01T00:00:00Z".into(),
            diagnostic: Some(diagnostic),
            monitor_session_id: None,
            open_web_pending: None,
            open_web_result: None,
        };
        let normalized = normalize_dsh_status(Some(stale));
        assert_eq!(normalized.0, "unknown");
        assert_eq!(normalized.1, "unknown");
        assert_eq!(normalized.2, "not_tested");
        assert_eq!(normalized.3, "stopped");
        assert_eq!(normalized.5.as_ref().unwrap().exit_code, Some(1));
        assert!(normalize_dsh_status(None).5.is_none());
    }

    #[test]
    fn test_open_dsh_web_ui_accepts_fresh_running_and_returns_busy_without_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let status_path = temp.path().join("dsh_auth_status.json");
        let session_id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        let status_json = serde_json::json!({
            "api_key_status": "configured",
            "account_status": "credential_stored",
            "api_connection_status": "not_tested",
            "web_status": "running",
            "observed_at": now,
            "monitor_session_id": session_id,
            "open_web_pending": null,
            "open_web_result": null,
        });
        std::fs::write(&status_path, serde_json::to_vec(&status_json).unwrap()).unwrap();

        let first = open_dsh_web_ui_at(&status_path).unwrap();
        assert_eq!(first.status, "accepted");
        assert_eq!(first.monitor_session_id.as_deref(), Some(session_id.as_str()));
        let req_id = first.request_id.clone().unwrap();
        assert!(is_valid_uuid_str(&req_id));

        let trigger_path = temp.path().join("dsh_auth_status.json.open-web");
        let trigger_text = std::fs::read_to_string(&trigger_path).unwrap();
        assert!(!trigger_text.contains("http://"));
        assert!(!trigger_text.contains("token="));

        // Second request while trigger is unprocessed must return busy and NOT overwrite existing trigger
        let second = open_dsh_web_ui_at(&status_path).unwrap();
        assert_eq!(second.status, "busy");
        assert!(second.request_id.is_none());
        let after_text = std::fs::read_to_string(&trigger_path).unwrap();
        assert_eq!(trigger_text, after_text);
    }

    #[test]
    fn test_open_dsh_web_ui_rejects_stale_or_non_running_or_pending_status() {
        let temp = tempfile::tempdir().unwrap();
        let status_path = temp.path().join("dsh_auth_status.json");
        let session_id = uuid::Uuid::new_v4().to_string();

        // Stale (>10s old)
        let stale_at = (chrono::Utc::now() - chrono::Duration::seconds(14)).to_rfc3339();
        std::fs::write(
            &status_path,
            serde_json::to_vec(&serde_json::json!({
                "api_key_status": "configured",
                "account_status": "credential_stored",
                "api_connection_status": "not_tested",
                "web_status": "running",
                "observed_at": stale_at,
                "monitor_session_id": session_id,
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(open_dsh_web_ui_at(&status_path).is_err());

        // Pending already set in status JSON -> busy
        let fresh_at = chrono::Utc::now().to_rfc3339();
        std::fs::write(
            &status_path,
            serde_json::to_vec(&serde_json::json!({
                "api_key_status": "configured",
                "account_status": "credential_stored",
                "api_connection_status": "not_tested",
                "web_status": "running",
                "observed_at": fresh_at,
                "monitor_session_id": session_id,
                "open_web_pending": {
                    "request_id": uuid::Uuid::new_v4().to_string(),
                    "monitor_session_id": session_id,
                    "accepted_at": fresh_at,
                },
            }))
            .unwrap(),
        )
        .unwrap();
        let res = open_dsh_web_ui_at(&status_path).unwrap();
        assert_eq!(res.status, "busy");
    }

    #[test]
    fn test_resolve_koffi_module_path_resolves_dev_and_staged_resource() {
        // Dev gui/node_modules
        let dev_path = resolve_koffi_module_path(None);
        assert!(dev_path.is_some(), "Expected Koffi to resolve from gui/node_modules");

        // Staged resource dir
        let stage = tempfile::tempdir().unwrap();
        let nm = stage.path().join("resources").join("dsh-monitor").join("node_modules");
        std::fs::create_dir_all(nm.join("koffi")).unwrap();
        std::fs::create_dir_all(nm.join("@koromix").join("koffi-win32-x64")).unwrap();
        std::fs::write(nm.join("koffi").join("package.json"), r#"{"name":"koffi"}"#).unwrap();
        std::fs::write(
            nm.join("@koromix").join("koffi-win32-x64").join("package.json"),
            r#"{"name":"@koromix/koffi-win32-x64"}"#,
        )
        .unwrap();
        let staged = resolve_koffi_module_path(Some(stage.path())).unwrap();
        assert_eq!(staged.canonicalize().unwrap(), nm.join("koffi").canonicalize().unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn test_open_web_mutex_busy_across_threads_and_releases_on_drop() {
        let session_id = uuid::Uuid::new_v4().to_string();
        let name = open_web_mutex_name(&session_id);
        let guard = match acquire_named_mutex_windows(&name) {
            MutexAcquireOutcome::Acquired(g) => g,
            _ => panic!("expected initial mutex acquisition"),
        };

        let name_clone = name.clone();
        let busy_result = std::thread::spawn(move || {
            matches!(acquire_named_mutex_windows(&name_clone), MutexAcquireOutcome::Busy)
        })
        .join()
        .unwrap();
        assert!(busy_result, "expected second thread to observe WAIT_TIMEOUT (Busy)");

        drop(guard);

        let reacquired = std::thread::spawn(move || {
            matches!(acquire_named_mutex_windows(&name), MutexAcquireOutcome::Acquired(_))
        })
        .join()
        .unwrap();
        assert!(reacquired, "expected mutex to be acquirable after RAII drop");
    }

    #[test]
    fn test_resolve_dsh_cli_entry_from_installed_npm_shim() {
        let temp = tempfile::tempdir().unwrap();
        let shim = temp.path().join("dsh.cmd");
        let package = temp.path().join("node_modules").join("@deepseek-ai").join("dsh");
        std::fs::create_dir_all(package.join("lib")).unwrap();
        std::fs::write(package.join("package.json"), r#"{"bin":{"dsh":"lib/bin.js"}}"#).unwrap();
        let entry = package.join("lib").join("bin.js");
        std::fs::write(&entry, "// local test entry").unwrap();
        let resolved = resolve_dsh_cli_entry_from_shim(&shim).unwrap();
        assert!(resolved.is_absolute());
        #[cfg(windows)]
        assert!(!resolved.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(resolved.canonicalize().unwrap(), entry.canonicalize().unwrap());
    }

    #[test]
    fn test_resolve_dsh_cli_entry_rejects_package_escape() {
        let temp = tempfile::tempdir().unwrap();
        let shim = temp.path().join("dsh.cmd");
        let package = temp.path().join("node_modules").join("@deepseek-ai").join("dsh");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("package.json"), r#"{"bin":{"dsh":"../outside.js"}}"#).unwrap();
        assert!(resolve_dsh_cli_entry_from_shim(&shim).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn test_canonical_prefix_to_node_path_validates_prefixes() {
        assert_eq!(
            canonical_prefix_to_node_path(Path::new(r"\\?\C:\Users\Sohei\bin.js")).unwrap(),
            PathBuf::from(r"C:\Users\Sohei\bin.js")
        );
        assert_eq!(
            canonical_prefix_to_node_path(Path::new(r"\\?\UNC\server\share\dsh\bin.js")).unwrap(),
            PathBuf::from(r"\\server\share\dsh\bin.js")
        );
        assert!(
            canonical_prefix_to_node_path(Path::new(
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\dsh\bin.js"
            ))
            .is_err()
        );
        assert!(canonical_prefix_to_node_path(Path::new(r"relative\bin.js")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn test_resolve_dsh_cli_entry_handles_extended_length_and_unicode_paths_for_node() {
        let temp = tempfile::Builder::new()
            .prefix("dsh スペース 日本語 ")
            .tempdir()
            .unwrap();
        let shim = temp.path().join("dsh.cmd");
        let package = temp.path().join("node_modules").join("@deepseek-ai").join("dsh");
        std::fs::create_dir_all(package.join("lib")).unwrap();
        std::fs::write(package.join("package.json"), r#"{"bin":{"dsh":"lib/bin.js"}}"#).unwrap();
        let entry = package.join("lib").join("bin.js");
        std::fs::write(&entry, "console.log('ok');\n").unwrap();

        let verbatim_shim = shim.parent().unwrap().canonicalize().unwrap().join("dsh.cmd");
        assert!(verbatim_shim.to_string_lossy().starts_with(r"\\?\"));

        let resolved = resolve_dsh_cli_entry_from_shim(&verbatim_shim).unwrap();
        assert!(!resolved.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(resolved.canonicalize().unwrap(), entry.canonicalize().unwrap());

        if let Ok(node_path) = resolve_node_path() {
            let output = std::process::Command::new(&node_path)
                .arg("--check")
                .arg(&resolved)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "node --check failed for {}: {}",
                resolved.display(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[test]
    fn test_cli_tools_state_serialization() {
        let state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "Process timed out after 120s".to_string(),
                recorded_at: "2026-11-01T00:00:00Z".to_string(),
            }),
        };

        let json = serde_json::to_string_pretty(&state).unwrap();
        let parsed: CliToolsState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, state);
    }

    #[test]
    fn test_parse_cli_version_tokens() {
        let sample1 = "codex-cli 0.163.0\n";
        let ver1 = sample1.split_whitespace().last().unwrap();
        assert_eq!(ver1, "0.163.0");

        let sample2 = "0.2.1-rc.2\n";
        let ver2 = sample2.split_whitespace().last().unwrap();
        assert_eq!(ver2, "0.2.1-rc.2");

        let sample3 = "gemini 0.1.0\n";
        let ver3 = sample3.split_whitespace().last().unwrap();
        assert_eq!(ver3, "0.1.0");
    }

    #[test]
    fn test_semver_comparison() {
        assert!(compare_semver_update("0.163.0", "0.164.0"));
        assert!(compare_semver_update("v0.1.0", "0.2.0"));
        assert!(!compare_semver_update("1.0.0", "1.0.0"));
        assert!(!compare_semver_update("2.0.0", "1.9.9"));
    }

    #[test]
    fn test_two_cli_tools_catalog() {
        let tools = [
            ("codex", "Codex CLI", "@openai/codex", false),
            ("dsh", "DeepSeek Harness", "@deepseek-ai/dsh", true),
        ];
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].0, "codex");
        assert_eq!(tools[1].0, "dsh");
        assert_eq!(tools[1].2, "@deepseek-ai/dsh");
    }

    pub static TEST_OVERRIDE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[tokio::test]
    async fn test_unsupported_cli_tool_fails_fast() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let res = run_cli_install("unsupported_tool").await;
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("Unsupported CLI tool"));
    }

    #[tokio::test]
    async fn test_check_cli_tools_latest_version_with_mock() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let mut mocks = HashMap::new();
        mocks.insert("codex".to_string(), "0.164.0".to_string());
        mocks.insert("dsh".to_string(), "0.3.0".to_string());

        set_test_runner_override(true, Some(mocks));

        let res = check_cli_tools_latest_version().await;
        set_test_runner_override(false, None);

        // If node/npm are present on test host, check succeeds
        if let Ok(tools) = res {
            assert_eq!(tools.len(), 2);
            assert!(tools.iter().all(|t| t.name != "gemini"));
            let codex = tools.iter().find(|t| t.name == "codex").unwrap();
            assert_eq!(codex.latest_version.as_deref(), Some("0.164.0"));
            assert!(codex.check_id.is_some());
        }
    }

    #[tokio::test]
    async fn test_cli_update_requires_check_and_valid_id() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        // Clear cache
        {
            let mut guard = LATEST_CACHE.lock().unwrap();
            *guard = None;
        }

        // Calling update without check must fail
        let res = run_cli_update("codex", "fake-check-id-123").await;
        assert!(res.is_err());
        let err = res.unwrap_err();
        assert!(
            err.contains("No update check has been performed")
                || err.contains("Invalid or superseded update check ID"),
            "unexpected error message: {err}"
        );

        // Inject cache with a specific check_id
        {
            let mut guard = LATEST_CACHE.lock().unwrap();
            let mut versions = HashMap::new();
            versions.insert("codex".to_string(), "99.0.0".to_string());
            *guard = Some(EphemeralLatestCache {
                check_id: "valid-check-id-456".to_string(),
                checked_at: Instant::now(),
                checked_at_rfc3339: chrono::Utc::now().to_rfc3339(),
                versions,
                errors: HashMap::new(),
                node_path: resolve_node_path()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string()),
                node_version: Some("v20.0.0".to_string()),
                npm_path: resolve_npm_path()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string()),
                npm_version: Some("10.0.0".to_string()),
                cli_paths: HashMap::new(),
            });
        }

        // Mismatched check ID must fail
        let mismatch_res = run_cli_update("codex", "wrong-check-id-789").await;
        assert!(mismatch_res.is_err());
        assert!(mismatch_res
            .unwrap_err()
            .contains("Invalid or superseded update check ID"));

        // Clean up
        {
            let mut guard = LATEST_CACHE.lock().unwrap();
            *guard = None;
        }
    }

    #[test]
    fn test_env_allowlist_contents() {
        let allowlist = get_cli_tools_env_allowlist();
        let allowed_keys = [
            "PATH",
            "SYSTEMROOT",
            "COMSPEC",
            "PATHEXT",
            "TMP",
            "TEMP",
            "USERPROFILE",
            "HOME",
        ];
        for (k, _) in &allowlist {
            let key_str = k.to_string_lossy();
            assert!(
                allowed_keys.contains(&key_str.as_ref()),
                "Key '{}' is not in approved allowlist",
                key_str
            );
        }
    }

    #[test]
    fn test_cli_auth_env_allowlist_preserves_codex_home_and_excludes_credentials() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        std::env::set_var("CODEX_HOME", "C:\\mock\\codex\\home");
        std::env::set_var("OPENAI_API_KEY", "sk-secret-12345");
        std::env::set_var("CODEX_API_KEY", "secret-token-67890");

        let allowlist = get_cli_auth_env_allowlist();
        let keys: Vec<String> = allowlist
            .iter()
            .map(|(k, _)| k.to_string_lossy().to_string())
            .collect();

        assert!(
            keys.contains(&"CODEX_HOME".to_string()),
            "CODEX_HOME should be preserved"
        );
        assert!(
            !keys.contains(&"OPENAI_API_KEY".to_string()),
            "OPENAI_API_KEY must never be in auth status allowlist"
        );
        assert!(
            !keys.contains(&"CODEX_API_KEY".to_string()),
            "CODEX_API_KEY must never be in auth status allowlist"
        );

        // Clean up
        std::env::remove_var("CODEX_HOME");
        std::env::remove_var("OPENAI_API_KEY");
        std::env::remove_var("CODEX_API_KEY");
    }

    #[test]
    fn test_launch_cli_auth_rejects_arbitrary_commands() {
        assert!(launch_cli_auth("arbitrary_command").is_err());
        assert!(launch_cli_auth("calc.exe").is_err());
        assert!(launch_cli_auth("codex & calc.exe").is_err());
        assert!(launch_cli_auth("").is_err());
    }

    #[tokio::test]
    async fn test_cli_auth_status_returns_codex_and_dsh_only() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let auth_list = get_cli_auth_status().await.unwrap();
        assert_eq!(auth_list.len(), 2);
        assert!(auth_list.iter().all(|a| a.name != "gemini"));

        let codex_auth = auth_list.iter().find(|a| a.name == "codex").unwrap();
        assert!(codex_auth.can_launch_login);

        let dsh_auth = auth_list.iter().find(|a| a.name == "dsh").unwrap();
        assert_eq!(dsh_auth.status, "unknown");
        let expected_key_status = if crate::resolve_api_key_env_var("DEEPSEEK_API_KEY").is_some() {
            "configured"
        } else {
            "not_configured"
        };
        assert_eq!(
            dsh_auth.dsh_api_key_status.as_deref(),
            Some(expected_key_status)
        );
        assert_eq!(dsh_auth.dsh_api_connection_status.as_deref(), Some("not_tested"));
    }

    #[tokio::test]
    async fn test_gemini_is_rejected_and_node_prereq_retains_gemini_field() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        assert!(run_cli_install("gemini").await.is_err());
        assert!(run_cli_update("gemini", "dummy").await.is_err());
        assert!(launch_cli_auth("gemini").is_err());

        let tools = get_cli_tools_status_uncached().await.unwrap();
        assert!(tools.iter().all(|t| t.name != "gemini"));

        let prereq = NodePrerequisiteStatus {
            node_installed: true,
            node_version: Some("22.0.0".to_string()),
            node_major_version: Some(22),
            node_path: None,
            npm_installed: true,
            npm_version: Some("10.0.0".to_string()),
            npm_path: None,
            npm_global_prefix: None,
            node_npm_ready: true,
            gemini_node_ready: true,
            message: None,
        };
        let json = serde_json::to_value(&prereq).unwrap();
        assert_eq!(json.get("gemini_node_ready").and_then(|v| v.as_bool()), Some(true));
    }

    #[tokio::test]
    async fn test_dsh_api_connection_classifications_and_secret_redaction() {
        use std::io::{Read, Write};
        let secret = "sk-test-deepseek-secret-9988776655";

        // 1. Not configured -> no network call
        let unconf = test_dsh_api_connection_with_base_url("http://127.0.0.1:1", None).await;
        assert_eq!(unconf.status, "not_configured");
        assert!(!unconf.message.contains(secret));

        // Helper to spawn a single-response local HTTP server
        fn spawn_mock_http(status_line: &'static str, body: &'static str) -> String {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });
            format!("http://{addr}")
        }

        // 2. 200 JSON -> available
        let url_ok = spawn_mock_http("200 OK", r#"{"object":"list","data":[]}"#);
        let res_ok = test_dsh_api_connection_with_base_url(&url_ok, Some(secret)).await;
        assert_eq!(res_ok.status, "available");
        assert_eq!(res_ok.http_status, Some(200));
        assert!(!res_ok.message.contains(secret));

        // 3. 401 -> auth_error
        let url_401 = spawn_mock_http("401 Unauthorized", r#"{"error":"invalid"}"#);
        let res_401 = test_dsh_api_connection_with_base_url(&url_401, Some(secret)).await;
        assert_eq!(res_401.status, "auth_error");
        assert_eq!(res_401.http_status, Some(401));
        assert!(!res_401.message.contains(secret));

        // 4. 402/403/429 -> permission_or_quota_error
        for code_line in ["402 Payment Required", "403 Forbidden", "429 Too Many Requests"] {
            let url_q = spawn_mock_http(code_line, r#"{"error":"limit"}"#);
            let res_q = test_dsh_api_connection_with_base_url(&url_q, Some(secret)).await;
            assert_eq!(res_q.status, "permission_or_quota_error");
            assert!(!res_q.message.contains(secret));
        }

        // 5. 500 -> connection_error
        let url_500 = spawn_mock_http("500 Internal Server Error", r#"{"error":"server"}"#);
        let res_500 = test_dsh_api_connection_with_base_url(&url_500, Some(secret)).await;
        assert_eq!(res_500.status, "connection_error");
        assert_eq!(res_500.http_status, Some(500));
        assert!(!res_500.message.contains(secret));

        // 6. Unreachable port -> connection_error without leaking secret
        let res_err = test_dsh_api_connection_with_base_url("http://127.0.0.1:1", Some(secret)).await;
        assert_eq!(res_err.status, "connection_error");
        assert!(!res_err.message.contains(secret));
    }

    #[test]
    fn test_parse_codex_login_status_variants() {
        // 1. Logged in via ChatGPT
        let (st, at, msg) = parse_codex_login_status("Logged in using ChatGPT\nuser@example.com", "", Some(0), false);
        assert_eq!(st, "authenticated");
        assert_eq!(at.as_deref(), Some("chatgpt"));
        assert!(msg.is_none());

        // 2. Logged in via API key
        let (st, at, msg) = parse_codex_login_status("Logged in using API Key", "", Some(0), false);
        assert_eq!(st, "authenticated");
        assert_eq!(at.as_deref(), Some("api_key"));
        assert!(msg.is_none());

        // 3. Exit 0 but ambiguous/unverified output
        let (st, at, msg) = parse_codex_login_status("Some random banner", "", Some(0), false);
        assert_eq!(st, "unknown");
        assert!(at.is_none());
        assert!(msg.unwrap().contains("did not confirm authentication"));

        // 4. Explicit unauthenticated
        let (st, at, msg) = parse_codex_login_status("Not logged in. Use codex login.", "", Some(1), false);
        assert_eq!(st, "not_authenticated");
        assert!(at.is_none());
        assert!(msg.unwrap().contains("Not logged in"));

        // 5. Exit 1 with error signal (must be unknown, NOT not_authenticated)
        let (st, at, msg) = parse_codex_login_status("", "error: could not connect to auth endpoint", Some(1), false);
        assert_eq!(st, "unknown");
        assert!(at.is_none());
        assert!(msg.unwrap().contains("Status check exit code: Some(1)"));

        // 6. Exit 1 with arbitrary output (must be unknown, NOT not_authenticated)
        let (st, at, _msg) = parse_codex_login_status("random failure", "", Some(1), false);
        assert_eq!(st, "unknown");
        assert!(at.is_none());

        // 7. Timeout (must be unknown)
        let (st, at, msg) = parse_codex_login_status("", "", None, true);
        assert_eq!(st, "unknown");
        assert!(at.is_none());
        assert!(msg.unwrap().contains("timed out"));
    }

    #[test]
    fn test_parse_codex_app_server_response_handshake_and_errors() {
        // 1. Successful initialize followed by successful account/read with email
        let stdout = r#"
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"codex","version":"0.163.0"}}}
{"jsonrpc":"2.0","id":2,"result":{"requiresOpenaiAuth":true,"account":{"type":"chatgpt","email":"test@example.com"}}}
"#;
        let res = parse_codex_app_server_response(stdout, "", Some(0), false).unwrap();
        assert_eq!(res.0.as_deref(), Some("chatgpt"));
        assert_eq!(res.1.as_deref(), Some("test@example.com"));
        assert_eq!(res.2, Some(true));

        // 2. Successful account/read without email (e.g. anonymous or missing email field)
        let stdout_no_email = r#"
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"codex","version":"0.163.0"}}}
{"jsonrpc":"2.0","id":2,"result":{"requiresOpenaiAuth":false,"account":{"type":"api_key"}}}
"#;
        let res_no_email = parse_codex_app_server_response(stdout_no_email, "", Some(0), false).unwrap();
        assert_eq!(res_no_email.0.as_deref(), Some("api_key"));
        assert_eq!(res_no_email.1, None);
        assert_eq!(res_no_email.2, Some(false));

        // 3. Initialize error returned
        let stdout_init_err = r#"
{"jsonrpc":"2.0","id":1,"error":{"code":-32600,"message":"Invalid Request"}}
"#;
        let err_init = parse_codex_app_server_response(stdout_init_err, "", Some(0), false).unwrap_err();
        assert!(err_init.contains("initialize error code -32600"));

        // 4. Missing initialize (account/read received directly)
        let stdout_missing_init = r#"
{"jsonrpc":"2.0","id":2,"result":{"requiresOpenaiAuth":true,"account":{"type":"chatgpt","email":"test@example.com"}}}
"#;
        let err_no_init = parse_codex_app_server_response(stdout_missing_init, "", Some(0), false).unwrap_err();
        assert!(err_no_init.contains("before successful initialize") || err_no_init.contains("Missing or failed initialize"));

        // 5. Account/read RPC error
        let stdout_acc_err = r#"
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"codex","version":"0.163.0"}}}
{"jsonrpc":"2.0","id":2,"error":{"code":-32001,"message":"Account read failed"}}
"#;
        let err_acc = parse_codex_app_server_response(stdout_acc_err, "", Some(0), false).unwrap_err();
        assert!(err_acc.contains("account/read error code -32001"));

        // 6. Process timed out
        let err_timeout = parse_codex_app_server_response("", "", None, true).unwrap_err();
        assert!(err_timeout.contains("timed out"));

        // 7. Non-zero exit code
        let err_nonzero = parse_codex_app_server_response("", "crash", Some(1), false).unwrap_err();
        assert!(err_nonzero.contains("exited with non-zero"));
        assert!(err_nonzero.contains("0x00000001"));

        // 8. Missing account/read response
        let stdout_only_init = r#"
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"codex","version":"0.163.0"}}}
"#;
        let err_missing_acc = parse_codex_app_server_response(stdout_only_init, "", Some(0), false).unwrap_err();
        assert!(err_missing_acc.contains("Missing account/read response"));
    }

    #[test]
    fn test_parse_codex_dll_init_failure() {
        let code = Some(-1073741502i32); // 0xC0000142
        let (status, auth_type, msg) = parse_codex_login_status("", "", code, false);
        assert_eq!(status, "unknown");
        assert_eq!(auth_type, None);
        let msg_str = msg.unwrap();
        assert!(msg_str.contains("0xC0000142"));
        assert!(msg_str.contains("STATUS_DLL_INIT_FAILED"));

        let err = parse_codex_app_server_response("", "", code, false).unwrap_err();
        assert!(err.contains("0xC0000142"));
        assert!(err.contains("STATUS_DLL_INIT_FAILED"));
    }

    #[tokio::test]
    async fn test_cli_tools_cache_bounded_freshness_and_invalidation() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        invalidate_all_cli_caches();

        // 1. Manually seed CLI tools cache
        let fake_tools = vec![CliToolInfo {
            name: "codex".to_string(),
            display_name: "Codex CLI".to_string(),
            installed: true,
            path: Some("C:\\fake\\codex.exe".to_string()),
            installed_version: Some("0.26.0".to_string()),
            latest_version: None,
            latest_checked_at: None,
            check_id: None,
            package_name: "@openai/codex".to_string(),
            is_preview: false,
            update_available: false,
            prerequisite_error: None,
            execution_error: None,
            latest_check_error: None,
            outcome_unknown: None,
            status: CliToolStatus::Installed,
        }];

        {
            let mut guard = CLI_TOOLS_CACHE.lock().unwrap();
            *guard = Some((Instant::now(), fake_tools.clone()));
        }

        // Fresh cache returns seeded data without probing
        let cached = get_cli_tools_status_cached(false).await.unwrap();
        assert_eq!(cached, fake_tools);

        // Invalidate cache
        invalidate_cli_tools_cache();
        {
            let guard = CLI_TOOLS_CACHE.lock().unwrap();
            assert!(guard.is_none());
        }

        // 2. Auth status cache seeding and invalidation
        let fake_auth = vec![CliAuthInfo {
            name: "codex".to_string(),
            status: "authenticated".to_string(),
            auth_type: Some("chatgpt".to_string()),
            message: None,
            can_launch_login: true,
            account_identity: Some("user@example.com".to_string()),
            codex_home: None,
            last_checked_at: Some("2026-11-02T00:00:00Z".to_string()),
            dsh_api_key_status: None,
            dsh_account_status: None,
            dsh_api_connection_status: None,
            dsh_web_status: None,
            dsh_diagnostic: None,
            dsh_monitor_session_id: None,
            dsh_open_web_pending: None,
            dsh_open_web_result: None,
        }];

        {
            let mut guard = AUTH_STATUS_CACHE.lock().unwrap();
            *guard = Some((Instant::now(), fake_auth.clone()));
        }

        let cached_auth = get_cli_auth_status_cached(false).await.unwrap();
        assert_eq!(cached_auth, fake_auth);

        invalidate_auth_caches();
        {
            let guard = AUTH_STATUS_CACHE.lock().unwrap();
            assert!(guard.is_none());
        }

        // 3. Node prerequisites cache seeding and invalidation
        let fake_prereqs = NodePrerequisiteStatus {
            node_installed: true,
            node_version: Some("20.18.0".to_string()),
            node_major_version: Some(20),
            node_path: Some("C:\\fake\\node.exe".to_string()),
            npm_installed: true,
            npm_version: Some("10.8.2".to_string()),
            npm_path: Some("C:\\fake\\npm.cmd".to_string()),
            node_npm_ready: true,
            gemini_node_ready: true,
            message: None,
            npm_global_prefix: Some("C:\\fake\\npm_global".to_string()),
        };

        {
            let mut guard = NODE_PREREQS_CACHE.lock().unwrap();
            *guard = Some((Instant::now(), fake_prereqs.clone()));
        }

        let cached_prereqs = get_prerequisites_status_cached(false).await;
        assert_eq!(cached_prereqs, fake_prereqs);

        invalidate_prerequisites_cache();
        {
            let guard = NODE_PREREQS_CACHE.lock().unwrap();
            assert!(guard.is_none());
        }

        invalidate_all_cli_caches();
    }

    #[test]
    fn test_resolve_cli_path_with_prefix_custom_dir() {
        let temp = std::env::temp_dir().join(format!("pct-test-prefix-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&temp);

        #[cfg(windows)]
        let target_file = temp.join("mocktool.cmd");
        #[cfg(not(windows))]
        let target_file = temp.join("mocktool");

        let _ = std::fs::write(&target_file, "echo hello");

        let resolved = resolve_cli_path_with_prefix("mocktool", Some(&temp));
        assert!(resolved.is_some());
        assert_eq!(resolved.unwrap(), target_file);

        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_cli_tool_info_serde_defaults() {
        let json = r#"{
            "name": "testtool",
            "display_name": "Test Tool",
            "installed": true,
            "path": "/bin/testtool",
            "installed_version": "1.0.0",
            "latest_version": null,
            "latest_checked_at": null,
            "check_id": null,
            "package_name": "@test/testtool",
            "is_preview": false,
            "update_available": false,
            "prerequisite_error": null
        }"#;

        let parsed: CliToolInfo = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.name, "testtool");
        assert_eq!(parsed.execution_error, None);
        assert_eq!(parsed.latest_check_error, None);
        assert_eq!(parsed.outcome_unknown, None);
        assert_eq!(parsed.status, CliToolStatus::NotInstalled);
    }

    #[test]
    fn test_cli_tool_status_serde_representation() {
        assert_eq!(serde_json::to_string(&CliToolStatus::NotInstalled).unwrap(), "\"not_installed\"");
        assert_eq!(serde_json::to_string(&CliToolStatus::Installed).unwrap(), "\"installed\"");
        assert_eq!(serde_json::to_string(&CliToolStatus::ExecutionError).unwrap(), "\"execution_error\"");
        assert_eq!(serde_json::to_string(&CliToolStatus::Unknown).unwrap(), "\"unknown\"");

        assert_eq!(serde_json::from_str::<CliToolStatus>("\"not_installed\"").unwrap(), CliToolStatus::NotInstalled);
        assert_eq!(serde_json::from_str::<CliToolStatus>("\"installed\"").unwrap(), CliToolStatus::Installed);
        assert_eq!(serde_json::from_str::<CliToolStatus>("\"execution_error\"").unwrap(), CliToolStatus::ExecutionError);
        assert_eq!(serde_json::from_str::<CliToolStatus>("\"unknown\"").unwrap(), CliToolStatus::Unknown);
    }

    #[tokio::test]
    async fn test_recover_cli_tool_state_timestamp_validation() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let isolated_state_path = temp_dir.path().join("cli_tools_state.json");
        set_state_file_override(Some(isolated_state_path));

        let ready_prereqs = NodePrerequisiteStatus {
            node_installed: true,
            node_version: Some("v20.10.0".to_string()),
            node_major_version: Some(20),
            node_path: Some("C:\\fake\\node.exe".to_string()),
            npm_installed: true,
            npm_version: Some("10.2.0".to_string()),
            npm_path: Some("C:\\fake\\npm.cmd".to_string()),
            npm_global_prefix: Some("C:\\fake\\prefix".to_string()),
            node_npm_ready: true,
            gemini_node_ready: true,
            message: None,
        };
        set_prereqs_override(Some(ready_prereqs.clone()));

        struct CleanupGuard;
        impl Drop for CleanupGuard {
            fn drop(&mut self) {
                set_state_file_override(None);
                set_prereqs_override(None);
            }
        }
        let _guard = CleanupGuard;

        // 1. Invalid timestamp must be rejected and OUTCOME_UNKNOWN retained
        let invalid_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "timeout".to_string(),
                recorded_at: "not-an-rfc3339-timestamp".to_string(),
            }),
        };
        let _ = write_cli_tools_state(&invalid_state);

        let err = recover_cli_tool_state("codex").await.unwrap_err();
        assert!(err.contains("Cannot verify recorded timestamp"));
        let state_after = read_cli_tools_state();
        assert!(state_after.outcome_unknown.is_some());

        // 2. Fresh timestamp (< 5s) must be rejected for debounce
        let fresh_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "timeout".to_string(),
                recorded_at: chrono::Utc::now().to_rfc3339(),
            }),
        };
        let _ = write_cli_tools_state(&fresh_state);

        let debounce_err = recover_cli_tool_state("codex").await.unwrap_err();
        assert!(debounce_err.contains("Process termination drain in progress"));
        let state_after_debounce = read_cli_tools_state();
        assert!(state_after_debounce.outcome_unknown.is_some());

        let past_time = (chrono::Utc::now() - chrono::Duration::seconds(10)).to_rfc3339();

        // 2b. Missing or broken Node.js/npm prerequisites (§8.2: 状態確認に失敗する場合はブロックを維持し、理由を表示)
        // When Node.js and npm are unavailable, tool state cannot be established; OUTCOME_UNKNOWN must be retained.
        set_prereqs_override(Some(NodePrerequisiteStatus {
            node_installed: false,
            node_version: None,
            node_major_version: None,
            node_path: None,
            npm_installed: false,
            npm_version: None,
            npm_path: None,
            npm_global_prefix: None,
            node_npm_ready: false,
            gemini_node_ready: false,
            message: Some("Node.js is not installed".to_string()),
        }));

        let unready_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "timeout".to_string(),
                recorded_at: past_time.clone(),
            }),
        };
        let _ = write_cli_tools_state(&unready_state);

        let prereq_err = recover_cli_tool_state("codex").await.unwrap_err();
        assert!(prereq_err.contains("Node.js and npm are required to verify tool state"));
        assert!(prereq_err.contains("OUTCOME_UNKNOWN retained"));
        let state_after_unready = read_cli_tools_state();
        assert!(
            state_after_unready.outcome_unknown.is_some(),
            "OUTCOME_UNKNOWN must be retained when environment check cannot establish status due to missing Node/npm"
        );

        // Restore ready prerequisites for verified absent, broken, and installed recovery cases
        set_prereqs_override(Some(ready_prereqs.clone()));

        // 3. Elapsed timestamp (> 5s) on absent tool in isolated empty prefix
        // §8.2: Prior process ended, tool is absent -> clear OUTCOME_UNKNOWN and allow retry (status = NotInstalled)
        let empty_prefix_dir = tempfile::tempdir().unwrap();
        set_prefix_override(Some(empty_prefix_dir.path().to_path_buf()));
        struct EmptyPrefixCleanup;
        impl Drop for EmptyPrefixCleanup {
            fn drop(&mut self) {
                set_prefix_override(None);
            }
        }
        let _empty_prefix_guard = EmptyPrefixCleanup;

        let past_time = (chrono::Utc::now() - chrono::Duration::seconds(10)).to_rfc3339();
        let past_missing_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "dsh".to_string(),
                message: "timeout".to_string(),
                recorded_at: past_time.clone(),
            }),
        };
        let _ = write_cli_tools_state(&past_missing_state);

        let recovered_missing = recover_cli_tool_state("dsh").await.expect("Recovery must clear unknown state on absent tool");
        assert_eq!(recovered_missing.status, CliToolStatus::NotInstalled);
        assert_eq!(recovered_missing.outcome_unknown, None);
        let state_after_missing = read_cli_tools_state();
        assert_eq!(
            state_after_missing.outcome_unknown, None,
            "OUTCOME_UNKNOWN must be cleared to allow retry when prior process ended and tool is absent"
        );
        drop(_empty_prefix_guard);

        // 4. Elapsed timestamp (> 5s) on broken/corrupted tool in prefix
        // §8.2: Prior process ended, tool is broken -> clear OUTCOME_UNKNOWN and allow retry (status = ExecutionError)
        let broken_prefix_dir = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        {
            let broken_batch = broken_prefix_dir.path().join("dsh.cmd");
            std::fs::write(&broken_batch, "@exit /b 1\r\n").unwrap();
        }
        #[cfg(not(windows))]
        {
            let broken_script = broken_prefix_dir.path().join("dsh");
            std::fs::write(&broken_script, "#!/bin/sh\nexit 1\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&broken_script).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&broken_script, perms).unwrap();
            }
        }
        set_prefix_override(Some(broken_prefix_dir.path().to_path_buf()));
        struct BrokenPrefixCleanup;
        impl Drop for BrokenPrefixCleanup {
            fn drop(&mut self) {
                set_prefix_override(None);
            }
        }
        let _broken_prefix_guard = BrokenPrefixCleanup;

        let past_broken_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "dsh".to_string(),
                message: "timeout".to_string(),
                recorded_at: past_time.clone(),
            }),
        };
        let _ = write_cli_tools_state(&past_broken_state);

        let recovered_broken = recover_cli_tool_state("dsh").await.expect("Recovery must clear unknown state on broken tool");
        assert_eq!(recovered_broken.status, CliToolStatus::ExecutionError);
        assert_eq!(recovered_broken.outcome_unknown, None);
        let state_after_recover = read_cli_tools_state();
        assert_eq!(
            state_after_recover.outcome_unknown, None,
            "OUTCOME_UNKNOWN must be cleared to allow retry when prior process ended and tool is broken"
        );
        drop(_broken_prefix_guard);

        // 5. Deterministic hermetic verified success using PREFIX_OVERRIDE
        let prefix_dir = tempfile::tempdir().unwrap();
        let prefix = prefix_dir.path();
        let codex_pkg = prefix.join("node_modules").join("@openai").join("codex");
        std::fs::create_dir_all(&codex_pkg).unwrap();

        #[cfg(windows)]
        {
            let batch = prefix.join("codex.cmd");
            std::fs::write(&batch, "@echo 0.166.0\r\n").unwrap();
        }
        #[cfg(not(windows))]
        {
            let script = prefix.join("codex");
            std::fs::write(&script, "#!/bin/sh\necho 0.166.0\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&script).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&script, perms).unwrap();
            }
        }

        set_prefix_override(Some(prefix.to_path_buf()));
        struct PrefixCleanup;
        impl Drop for PrefixCleanup {
            fn drop(&mut self) {
                set_prefix_override(None);
            }
        }
        let _prefix_guard = PrefixCleanup;

        let past_codex_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "timeout".to_string(),
                recorded_at: past_time,
            }),
        };
        write_cli_tools_state(&past_codex_state).unwrap();

        let tool = recover_cli_tool_state("codex").await.expect("Deterministic recovery must succeed");
        assert_eq!(tool.status, CliToolStatus::Installed);
        assert_eq!(tool.outcome_unknown, None);
        assert!(tool.installed_version.is_some());
        let state_after_codex = read_cli_tools_state();
        assert_eq!(state_after_codex.outcome_unknown, None);
    }

    #[test]
    fn test_check_npm_package_installed_matrix() {
        let temp_dir1 = tempfile::tempdir().unwrap();
        let prefix1 = temp_dir1.path();

        let temp_dir2 = tempfile::tempdir().unwrap();
        let prefix2 = temp_dir2.path();

        // 1. Missing package in empty prefixes
        assert!(!check_npm_package_installed(Some(prefix1), "codex"));
        assert!(!check_npm_package_installed(Some(prefix2), "codex"));

        // 2. Package present in prefix1 node_modules/@openai/codex
        let pkg_dir = prefix1.join("node_modules").join("@openai").join("codex");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        assert!(check_npm_package_installed(Some(prefix1), "codex"));
        assert!(!check_npm_package_installed(Some(prefix1), "dsh"));

        // 3. Prefix isolation: prefix2 must NOT see package installed in prefix1
        assert!(!check_npm_package_installed(Some(prefix2), "codex"));

        // 4. Package present in prefix2 lib/node_modules/@deepseek-ai/dsh
        let dsh_pkg_dir = prefix2.join("lib").join("node_modules").join("@deepseek-ai").join("dsh");
        std::fs::create_dir_all(&dsh_pkg_dir).unwrap();
        assert!(check_npm_package_installed(Some(prefix2), "dsh"));
        // Prefix isolation: prefix1 must NOT see package installed in prefix2
        assert!(!check_npm_package_installed(Some(prefix1), "dsh"));
    }

    #[test]
    fn test_npm_env_allowlist_includes_appdata_without_leaking_to_auth() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let prev_appdata = std::env::var_os("APPDATA");
        std::env::set_var("APPDATA", r"C:\Users\TestUser\AppData\Roaming");
        struct AppDataCleanup(Option<std::ffi::OsString>);
        impl Drop for AppDataCleanup {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => std::env::set_var("APPDATA", v),
                    None => std::env::remove_var("APPDATA"),
                }
            }
        }
        let _cleanup = AppDataCleanup(prev_appdata);

        let npm_env = get_npm_env_allowlist();
        let auth_env = get_cli_auth_env_allowlist();
        let base_env = get_cli_tools_env_allowlist();

        assert!(!base_env.iter().any(|(k, _)| k.eq_ignore_ascii_case("APPDATA")));
        assert!(!auth_env.iter().any(|(k, _)| k.eq_ignore_ascii_case("APPDATA")));
        #[cfg(windows)]
        {
            let appdata_entry = npm_env.iter().find(|(k, _)| k.eq_ignore_ascii_case("APPDATA"));
            assert_eq!(
                appdata_entry.map(|(_, v)| v.to_string_lossy().to_string()),
                Some(r"C:\Users\TestUser\AppData\Roaming".to_string())
            );
        }
    }

    #[test]
    fn test_validate_npm_global_prefix_rejects_unexpanded_and_relative() {
        assert!(validate_npm_global_prefix("").is_err());
        assert!(validate_npm_global_prefix(r"${APPDATA}\npm").is_err());
        assert!(validate_npm_global_prefix(r"%APPDATA%\npm").is_err());
        assert!(validate_npm_global_prefix("relative/npm").is_err());

        let temp_dir = tempfile::tempdir().unwrap();
        let uncreated_custom = temp_dir.path().join("custom-uncreated-prefix");
        assert!(!uncreated_custom.exists());
        let validated = validate_npm_global_prefix(&uncreated_custom.to_string_lossy()).unwrap();
        assert_eq!(validated, uncreated_custom);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn test_query_npm_global_prefix_receives_appdata_and_respects_uncreated_custom_prefix() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let expected_appdata = temp_dir.path().join("MockAppData");
        let custom_uncreated = temp_dir.path().join("CustomNpmPrefix");

        let prev_appdata = std::env::var_os("APPDATA");
        std::env::set_var("APPDATA", &expected_appdata);
        struct AppDataCleanup(Option<std::ffi::OsString>);
        impl Drop for AppDataCleanup {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => std::env::set_var("APPDATA", v),
                    None => std::env::remove_var("APPDATA"),
                }
            }
        }
        let _cleanup = AppDataCleanup(prev_appdata);

        // 1. Standard npm.cmd echoes %APPDATA%\npm when prefix -g is queried
        let mock_npm_std = temp_dir.path().join("npm-std.cmd");
        std::fs::write(
            &mock_npm_std,
            "@echo off\r\nif \"%1\"==\"prefix\" echo %APPDATA%\\npm\r\n",
        )
        .unwrap();
        let resolved_std = query_npm_global_prefix_validated(&mock_npm_std)
            .await
            .expect("Windows npm child must receive APPDATA");
        assert_eq!(resolved_std, expected_appdata.join("npm"));

        // 2. Custom uncreated absolute prefix must NOT be discarded just because !is_dir()
        let mock_npm_custom = temp_dir.path().join("npm-custom.cmd");
        std::fs::write(
            &mock_npm_custom,
            format!(
                "@echo off\r\nif \"%1\"==\"prefix\" echo {}\r\n",
                custom_uncreated.display()
            ),
        )
        .unwrap();
        let resolved_custom = query_npm_global_prefix(&mock_npm_custom).await;
        assert_eq!(resolved_custom, Some(custom_uncreated));

        // 3. Unexpanded ${APPDATA} or failing prefix -g must be rejected
        let mock_npm_bad = temp_dir.path().join("npm-bad.cmd");
        std::fs::write(
            &mock_npm_bad,
            "@echo off\r\nif \"%1\"==\"prefix\" echo ${APPDATA}\\npm\r\n",
        )
        .unwrap();
        assert!(query_npm_global_prefix_validated(&mock_npm_bad).await.is_err());

        let mock_npm_fail = temp_dir.path().join("npm-fail.cmd");
        std::fs::write(&mock_npm_fail, "@echo off\r\nexit /b 1\r\n").unwrap();
        assert!(query_npm_global_prefix_validated(&mock_npm_fail).await.is_err());
    }

    #[tokio::test]
    async fn test_timeout_invalidates_cli_tools_cache_for_subsequent_status_fetch() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let state_file = temp_dir.path().join("cli_tools_state.json");
        let prefix_dir = temp_dir.path().join("prefix");
        std::fs::create_dir_all(&prefix_dir).unwrap();

        set_state_file_override(Some(state_file.clone()));
        set_prefix_override(Some(prefix_dir.clone()));
        set_prereqs_override(Some(NodePrerequisiteStatus {
            node_installed: true,
            node_version: Some("22.0.0".to_string()),
            node_major_version: Some(22),
            node_path: Some("node".to_string()),
            npm_installed: true,
            npm_version: Some("10.0.0".to_string()),
            npm_path: Some("npm".to_string()),
            npm_global_prefix: Some(prefix_dir.to_string_lossy().to_string()),
            node_npm_ready: true,
            gemini_node_ready: true,
            message: None,
        }));
        invalidate_all_cli_caches();

        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                set_state_file_override(None);
                set_prefix_override(None);
                set_prereqs_override(None);
                invalidate_all_cli_caches();
            }
        }
        let _cleanup = Cleanup;

        // Warm the 60s CLI_TOOLS_CACHE with a non-unknown status
        let initial = get_cli_tools_status().await.unwrap();
        let initial_dsh = initial.iter().find(|t| t.name == "dsh").unwrap();
        assert_eq!(initial_dsh.status, CliToolStatus::NotInstalled);
        assert_eq!(initial_dsh.outcome_unknown, None);

        // Simulate timeout recording OUTCOME_UNKNOWN while cache is still warm (<60s)
        let state = read_cli_tools_state();
        record_timeout_outcome_unknown(
            state,
            "dsh",
            "Update process timed out after 120 seconds",
        );

        // Normal cached fetch (used by UI fetchTools(true)) must NOT return stale cached status
        let refetched = get_cli_tools_status().await.unwrap();
        let refetched_dsh = refetched.iter().find(|t| t.name == "dsh").unwrap();
        assert_eq!(refetched_dsh.status, CliToolStatus::Unknown);
        assert!(refetched_dsh
            .outcome_unknown
            .as_deref()
            .is_some_and(|m| m.contains("timed out")));
    }

    #[test]
    fn test_antigravity_cli_preflight_dev_gate_and_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-binary").unwrap();

        let home = temp.path().join("home");
        let cli_dir = home.join(".gemini").join("antigravity-cli");
        std::fs::create_dir_all(&cli_dir).unwrap();
        let settings_file = cli_dir.join("settings.json");
        let initial_settings = r#"{"mcpServers":{"poverello":{"command":"anthro-bridge.exe"}}}"#;
        std::fs::write(&settings_file, initial_settings).unwrap();

        // Non-dev channel must block
        let stable_status = inspect_antigravity_cli_at(Some(&exe), Some(&home), false);
        assert!(!stable_status.is_dev_channel);
        assert_eq!(stable_status.readiness, "unavailable");
        assert_eq!(stable_status.auth_status, "unknown");
        assert!(!stable_status.can_launch_login);
        assert!(!stable_status.installed);

        // Dev channel inspects read-only, computes sha256, reports available when agy.exe is valid, and never modifies settings.json
        let dev_status = inspect_antigravity_cli_at(Some(&exe), Some(&home), true);
        assert!(dev_status.is_dev_channel);
        assert!(dev_status.installed);
        assert!(dev_status.sha256.is_some());
        assert_eq!(dev_status.readiness, "available");
        assert_eq!(dev_status.auth_status, "unknown");
        assert!(dev_status.can_launch_login);
        assert!(dev_status.reasons.is_empty());
        assert_eq!(std::fs::read_to_string(&settings_file).unwrap(), initial_settings);

        // Missing agy.exe fails closed to unavailable
        let missing_exe = temp.path().join("missing-agy.exe");
        let missing_status = inspect_antigravity_cli_at(Some(&missing_exe), Some(&home), true);
        assert!(!missing_status.installed);
        assert_eq!(missing_status.readiness, "unavailable");
        assert!(!missing_status.can_launch_login);
    }

    #[test]
    fn test_antigravity_cli_auth_launch_safety_and_temp_dir_lifecycle() {
        let temp = tempfile::tempdir().unwrap();
        let temp_root = temp.path().join("launch-temp");
        std::fs::create_dir_all(&temp_root).unwrap();

        // 1. Non-dev / stable channel rejects launch without creating temp dir or spawning
        let mock_file = temp.path().join("mock-agy.exe");
        std::fs::write(&mock_file, b"not-a-real-pe").unwrap();
        let stable_err = launch_antigravity_cli_auth_with_channel(
            Some(&mock_file),
            false,
            Some(&temp_root),
        )
        .unwrap_err();
        assert!(stable_err.contains("restricted to dev builds"));
        assert_eq!(std::fs::read_dir(&temp_root).unwrap().count(), 0);

        // 2. Missing executable rejected
        let missing = temp.path().join("does-not-exist.exe");
        let missing_err =
            prepare_antigravity_cli_auth_launch(Some(&missing), true, Some(&temp_root)).unwrap_err();
        assert!(missing_err.contains("not found"));

        // 3. Windows directory junction / reparse point rejected
        #[cfg(windows)]
        {
            let real_dir = temp.path().join("real-bin");
            std::fs::create_dir_all(&real_dir).unwrap();
            let junction_dir = temp.path().join("junction-bin");
            let status = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&junction_dir)
                .arg(&real_dir)
                .status()
                .unwrap();
            assert!(status.success());
            let junc_err =
                prepare_antigravity_cli_auth_launch(Some(&junction_dir), true, Some(&temp_root))
                    .unwrap_err();
            assert!(junc_err.contains("reparse point") || junc_err.contains("symbolic link"));
        }

        // 4. Valid plan uses validated fixed path, empty temp dir, and CREATE_NEW_CONSOLE (0x00000010)
        let plan = prepare_antigravity_cli_auth_launch(Some(&mock_file), true, Some(&temp_root)).unwrap();
        assert_eq!(plan.exe_path, mock_file);
        assert!(plan.working_dir.starts_with(&temp_root));
        assert!(plan.working_dir.is_dir());
        assert_eq!(std::fs::read_dir(&plan.working_dir).unwrap().count(), 0);
        assert_eq!(plan.creation_flags, 0x00000010);

        // 5. Spawn failure immediately cleans up working_dir
        let failed_dir = plan.working_dir.clone();
        let spawn_err = spawn_antigravity_cli_auth_with_plan(plan).unwrap_err();
        assert!(spawn_err.contains("Failed to launch"));
        assert!(!failed_dir.exists());

        // 6. Successful mock process spawn -> normal exit -> background monitor removes working_dir
        #[cfg(windows)]
        {
            let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
            let whoami_exe = PathBuf::from(&system_root).join("System32").join("whoami.exe");
            if whoami_exe.is_file() {
                let ok_plan =
                    prepare_antigravity_cli_auth_launch(Some(&whoami_exe), true, Some(&temp_root))
                        .unwrap();
                let ok_dir = ok_plan.working_dir.clone();
                assert!(ok_dir.exists());
                spawn_antigravity_cli_auth_with_plan(ok_plan).unwrap();

                let mut cleaned = false;
                for _ in 0..40 {
                    if !ok_dir.exists() {
                        cleaned = true;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                assert!(cleaned, "Expected background monitor thread to remove temp dir after mock process exit");
            }
        }
    }

    #[test]
    fn test_antigravity_models_parser_and_go_gate_contract() {
        let valid_stdout = "Fetching available models...\ngemini-4-neon-low\tGemini 4 Neon (Low)\nclaude-sonnet-5-5-medium\tClaude Sonnet 5.5 (Medium)\n";
        let unauth_stderr = "Error: Authentication required. Please log in.";

        // Go gate not verified -> both valid list and unauthenticated text must return "unknown"
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), valid_stdout, "", false, false, Some(3)),
            "unknown"
        );
        assert_eq!(
            parse_antigravity_models_auth_output(Some(3), "", unauth_stderr, false, false, Some(3)),
            "unknown"
        );

        // Go gate verified: valid tab-separated list -> "authenticated"
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), valid_stdout, "", false, true, Some(3)),
            "authenticated"
        );

        // Go gate verified: measured exit code + auth rejection -> "not_authenticated"; wrong exit code -> "unknown"
        assert_eq!(
            parse_antigravity_models_auth_output(Some(3), "", unauth_stderr, false, true, Some(3)),
            "not_authenticated"
        );
        assert_eq!(
            parse_antigravity_models_auth_output(Some(1), "", unauth_stderr, false, true, Some(3)),
            "unknown"
        );

        // All 8 fault/fallback/offline markers must yield "unknown" even when paired with valid model rows OR auth prompt
        let fault_markers = [
            "fallback",
            "offline",
            "using default",
            "cached models",
            "failed to fetch",
            "connection refused",
            "timed out",
            "network error",
        ];
        for marker in fault_markers {
            let err_with_marker = format!("Warning: {marker}");
            assert_eq!(
                parse_antigravity_models_auth_output(Some(0), valid_stdout, &err_with_marker, false, true, Some(3)),
                "unknown",
                "Expected unknown for valid list + fault marker '{marker}'"
            );
            let combined_auth_and_fault = format!("{unauth_stderr} ({marker})");
            assert_eq!(
                parse_antigravity_models_auth_output(Some(3), "", &combined_auth_and_fault, false, true, Some(3)),
                "unknown",
                "Expected unknown for auth prompt + fault marker '{marker}'"
            );
        }

        // Timeout, empty output, non-tab format -> "unknown"
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), valid_stdout, "", true, true, Some(3)),
            "unknown"
        );
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), "", "", false, true, Some(3)),
            "unknown"
        );
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), "gemini-4-neon-low Gemini 4 Neon", "", false, true, Some(3)),
            "unknown"
        );
    }

    #[tokio::test]
    async fn test_antigravity_cli_status_go_gate_and_generation_race() {
        let state = AntigravityAuthState::new();

        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-binary").unwrap();
        let inspected = inspect_antigravity_cli_at(Some(&exe), None, true);
        let actual_sha = inspected.sha256.clone().unwrap();

        // P1-1: Go gate disabled -> refresh=true must NOT invoke probe (0 launches) and returns "unknown"
        let disabled_gate = default_antigravity_cli_models_go_gate();
        let mut launch_count = 0usize;
        let res_no_go = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &disabled_gate,
            &state,
            |_, _, _| {
                launch_count += 1;
                async { "authenticated" }
            },
        )
        .await;
        assert_eq!(launch_count, 0);
        assert_eq!(res_no_go.auth_status, "unknown");
        assert!(res_no_go.auth_checked_at.is_none());

        // Go gate enabled with matching SHA-256
        let enabled_gate = AntigravityCliModelsGoGate {
            enabled: true,
            verified_exe_path: Some(exe.clone()),
            verified_sha256: Some(actual_sha),
            not_authenticated_exit_code: Some(3),
        };

        // refresh=false uncached -> 0 probes, returns "unknown"
        let res_uncached = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            false,
            &enabled_gate,
            &state,
            |_, _, _| {
                launch_count += 1;
                async { "authenticated" }
            },
        )
        .await;
        assert_eq!(launch_count, 0);
        assert_eq!(res_uncached.auth_status, "unknown");

        // refresh=true with Go gate -> 1 probe, caches "authenticated"
        let res_probed = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &enabled_gate,
            &state,
            |_, _, _| {
                launch_count += 1;
                async { "authenticated" }
            },
        )
        .await;
        assert_eq!(launch_count, 1);
        assert_eq!(res_probed.auth_status, "authenticated");
        assert!(res_probed.auth_checked_at.is_some());

        // refresh=false within TTL -> 0 probes, returns cached "authenticated"
        let res_cached = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            false,
            &enabled_gate,
            &state,
            |_, _, _| {
                launch_count += 1;
                async { "not_authenticated" }
            },
        )
        .await;
        assert_eq!(launch_count, 1);
        assert_eq!(res_cached.auth_status, "authenticated");

        // P1-2: In-flight probe race with state.invalidate() -> stale result discarded, cache stays empty
        let res_raced = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &enabled_gate,
            &state,
            |_, _, _| async {
                state.invalidate();
                "authenticated"
            },
        )
        .await;
        assert_eq!(res_raced.auth_status, "unknown");
        assert!(res_raced.auth_checked_at.is_none());

        let res_after_race = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            false,
            &enabled_gate,
            &state,
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert_eq!(res_after_race.auth_status, "unknown");
        assert!(res_after_race.auth_checked_at.is_none());

        // P2: Concurrent refresh=true callers coalesce onto a single probe execution
        let coalesced_launches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c1 = coalesced_launches.clone();
        let c2 = coalesced_launches.clone();
        let fut1 = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &enabled_gate,
            &state,
            move |_, _, _| {
                c1.fetch_add(1, Ordering::SeqCst);
                async {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    "authenticated"
                }
            },
        );
        let fut2 = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &enabled_gate,
            &state,
            move |_, _, _| {
                c2.fetch_add(1, Ordering::SeqCst);
                async { "not_authenticated" }
            },
        );
        let (r1, r2) = tokio::join!(fut1, fut2);
        assert_eq!(coalesced_launches.load(Ordering::SeqCst), 1);
        assert_eq!(r1.auth_status, "authenticated");
        assert_eq!(r2.auth_status, "authenticated");
    }

    #[test]
    fn test_antigravity_cli_probe_process_non_dev_reparse_and_timeout() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock").unwrap();
        let gate = AntigravityCliModelsGoGate {
            enabled: true,
            verified_exe_path: Some(exe.clone()),
            verified_sha256: Some("0".repeat(64)),
            not_authenticated_exit_code: Some(3),
        };
        // Non-dev -> "unknown"
        assert_eq!(
            probe_antigravity_cli_auth_at(Some(&exe), false, &gate, Some(&"0".repeat(64)), Duration::from_secs(1)),
            "unknown"
        );
        // SHA mismatch -> "unknown"
        assert_eq!(
            probe_antigravity_cli_auth_at(Some(&exe), true, &gate, Some(&"1".repeat(64)), Duration::from_secs(1)),
            "unknown"
        );

        #[cfg(windows)]
        {
            let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
            let ping_exe = PathBuf::from(&system_root).join("System32").join("PING.EXE");
            if ping_exe.is_file() {
                let sha = inspect_antigravity_cli_at(Some(&ping_exe), None, true).sha256.unwrap();
                let ping_gate = AntigravityCliModelsGoGate {
                    enabled: true,
                    verified_exe_path: Some(ping_exe.clone()),
                    verified_sha256: Some(sha.clone()),
                    not_authenticated_exit_code: Some(3),
                };
                // PING.EXE with non-existent arg / short timeout -> "unknown" and no panic/hang
                assert_eq!(
                    probe_antigravity_cli_auth_at(Some(&ping_exe), true, &ping_gate, Some(&sha), Duration::from_millis(50)),
                    "unknown"
                );
            }
        }
    }

    #[test]
    fn test_parse_antigravity_cli_version_output_strict_semver() {
        assert_eq!(parse_antigravity_cli_version_output("1.5.22\n"), Some("1.5.22".to_string()));
        assert_eq!(parse_antigravity_cli_version_output("  v1.5.5  \r\n"), Some("1.5.5".to_string()));
        assert_eq!(parse_antigravity_cli_version_output("1.5.5-rc.1\n"), Some("1.5.5-rc.1".to_string()));
        // Build metadata is validated and stripped from display/comparison string.
        assert_eq!(parse_antigravity_cli_version_output("1.5.5+build.42\n"), Some("1.5.5".to_string()));
        assert_eq!(parse_antigravity_cli_version_output("1.5.5-rc.1+b1\n"), Some("1.5.5-rc.1".to_string()));

        // Reject leading zeros, invalid prerelease, empty output, and multi-line warning chatter.
        assert_eq!(parse_antigravity_cli_version_output("01.2.3\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("1.02.3\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("1.2.3-\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("1.2.3-01\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("   \n  "), None);
        assert_eq!(parse_antigravity_cli_version_output("Warning: check config\n1.5.22\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("1.5.22\nextra line\n"), None);
    }

    #[tokio::test]
    async fn test_antigravity_cli_version_cache_invalidation_and_generation_guard() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"binary-v1").unwrap();
        let state = AntigravityAuthState::new();
        let go_gate = AntigravityCliModelsGoGate {
            enabled: false,
            verified_exe_path: None,
            verified_sha256: None,
            not_authenticated_exit_code: None,
        };

        let launches = std::sync::Arc::new(AtomicUsize::new(0));
        let l1 = launches.clone();
        let r1 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &go_gate,
            &state,
            move |_| {
                l1.fetch_add(1, Ordering::SeqCst);
                async { Some("1.5.22".to_string()) }
            },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r1.installed_version.as_deref(), Some("1.5.22"));
        assert_eq!(launches.load(Ordering::SeqCst), 1);
        assert!(r1.latest_check_supported);

        // Cache hit: 0 additional launches
        let l2 = launches.clone();
        let r2 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &go_gate,
            &state,
            move |_| {
                l2.fetch_add(1, Ordering::SeqCst);
                async { Some("9.9.9".to_string()) }
            },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r2.installed_version.as_deref(), Some("1.5.22"));
        assert_eq!(launches.load(Ordering::SeqCst), 1);

        // SHA-256 change invalidates cache automatically
        std::fs::write(&exe, b"binary-v2").unwrap();
        let l3 = launches.clone();
        let r3 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &go_gate,
            &state,
            move |_| {
                l3.fetch_add(1, Ordering::SeqCst);
                async { Some("1.5.23".to_string()) }
            },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r3.installed_version.as_deref(), Some("1.5.23"));
        assert_eq!(launches.load(Ordering::SeqCst), 2);

        // update_in_progress == true -> 0 launches, returns None / unknown
        state.update_in_progress.store(true, Ordering::SeqCst);
        let l4 = launches.clone();
        let r4 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            true,
            true,
            &go_gate,
            &state,
            move |_| {
                l4.fetch_add(1, Ordering::SeqCst);
                async { Some("1.5.24".to_string()) }
            },
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert_eq!(r4.installed_version, None);
        assert_eq!(r4.auth_status, "unknown");
        assert_eq!(launches.load(Ordering::SeqCst), 2);
        state.update_in_progress.store(false, Ordering::SeqCst);

        // Mid-flight status_generation invalidation discards stale version without caching or stamping older result
        let before_gen = state.current_status_generation();
        let r5 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            true,
            false,
            &go_gate,
            &state,
            |_| async {
                state.invalidate();
                Some("0.0.1-stale".to_string())
            },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r5.installed_version, None);
        assert!(r5.status_generation > before_gen);
        // Ensure stale value was NOT cached
        let r6 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &go_gate,
            &state,
            |_| async { Some("1.5.23".to_string()) },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r6.installed_version.as_deref(), Some("1.5.23"));
    }

    static READER_SLOT_TEST_MUTEX: StdMutex<()> = StdMutex::new(());

    #[cfg(windows)]
    #[test]
    fn test_antigravity_windows_job_object_timeout_overflow_and_thread_cleanup() {
        let _slot_test_guard = READER_SLOT_TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let cmd_exe = PathBuf::from(&system_root).join("System32").join("cmd.exe");
        if !cmd_exe.is_file() {
            return;
        }
        let before_threads = ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst);

        // 1. Normal completion with exact single-line version output
        let ok = run_antigravity_cli_command_bounded(
            &cmd_exe,
            &["/C", "echo 1.5.22"],
            None,
            Duration::from_secs(5),
            ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
        );
        assert_eq!(ok.exit_code, Some(0));
        assert!(!ok.timed_out);
        assert!(!ok.overflowed);
        assert!(ok.termination_confirmed);
        assert!(ok.drain_completed);
        assert_eq!(parse_antigravity_cli_version_output(&ok.stdout), Some("1.5.22".to_string()));

        // 2. Output overflow (> 64 KiB) triggers immediate termination + confirmed Job cleanup
        let ov = run_antigravity_cli_command_bounded(
            &cmd_exe,
            &["/C", "for /L %i in (1,1,4000) do @echo 123456789012345678901234567890"],
            None,
            Duration::from_secs(10),
            1024,
        );
        assert!(ov.overflowed);
        assert!(ov.termination_confirmed);
        assert!(ov.drain_completed);

        // 3. Timeout with descendant process (ping) -> 5-step Job termination confirms ActiveProcesses == 0
        for _ in 0..2 {
            let to = run_antigravity_cli_command_bounded(
                &cmd_exe,
                &["/C", "ping -n 10 127.0.0.1 >nul"],
                None,
                Duration::from_millis(120),
                ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
            );
            assert!(to.timed_out);
            assert!(to.termination_confirmed);
            assert!(to.drain_completed);
        }

        // Verify no lingering reader threads accumulated
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(
            ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst),
            before_threads
        );
    }

    #[test]
    fn test_antigravity_cli_effective_home_status_checked_at_and_legacy_serde() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy").unwrap();
        let home = temp.path().join("home");

        let dev = inspect_antigravity_cli_at(Some(&exe), Some(&home), true);
        assert_eq!(
            dev.effective_home.as_deref(),
            Some(home.join(".gemini").join("antigravity-cli").to_string_lossy().as_ref())
        );
        assert!(dev.status_checked_at.is_some());
        assert!(chrono::DateTime::parse_from_rfc3339(dev.status_checked_at.as_deref().unwrap()).is_ok());

        let non_dev = inspect_antigravity_cli_at(Some(&exe), Some(&home), false);
        assert_eq!(non_dev.effective_home, None);
        assert_eq!(non_dev.status_checked_at, None);

        // Legacy JSON without effective_home / status_checked_at must deserialize cleanly
        let legacy_json = r#"{
            "is_dev_channel": true,
            "installed": true,
            "path": "C:\\agy.exe",
            "sha256": "abc",
            "readiness": "available",
            "auth_status": "unknown",
            "can_launch_login": true,
            "reasons": [],
            "profile_retention_notice": "legacy notice"
        }"#;
        let parsed: AntigravityCliPreflightStatus = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.effective_home, None);
        assert_eq!(parsed.status_checked_at, None);
        assert!(!parsed.auth_check_supported);
        assert_eq!(parsed.profile_retention_notice, "legacy notice");
    }

    #[test]
    fn test_antigravity_reader_slot_reservation_concurrency_and_partial_failure() {
        let _slot_test_guard = READER_SLOT_TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        // Test partial failure: reserve 2, consume 1, drop both -> counter returns to baseline.
        let baseline = ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst);
        {
            let mut res = try_reserve_antigravity_reader_slots(2).expect("should reserve 2 slots");
            assert_eq!(ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst), baseline + 2);
            let slot1 = res.take_one().expect("should take 1st slot");
            // Simulate 2nd thread spawn failing before take_one() or after take_one(): drop both
            drop(slot1);
            assert_eq!(ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst), baseline + 1);
            drop(res);
        }
        assert_eq!(ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst), baseline);

        // Concurrency test: 32 threads trying to reserve 2 slots each concurrently must never exceed MAX.
        let peak = std::sync::Arc::new(AtomicUsize::new(0));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(32));
        let mut handles = Vec::new();
        for _ in 0..32 {
            let p = peak.clone();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                if let Some(_guard) = try_reserve_antigravity_reader_slots(2) {
                    let cur = ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst);
                    p.fetch_max(cur, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert!(peak.load(Ordering::SeqCst) <= MAX_ANTIGRAVITY_READER_THREADS);
        assert_eq!(ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst), baseline);
    }

    #[cfg(windows)]
    #[test]
    fn test_antigravity_windows_handle_allowlist_fail_closed_and_normal_launch() {
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let cmd_exe = PathBuf::from(&system_root).join("System32").join("cmd.exe");
        if !cmd_exe.is_file() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let sentinel1 = temp.path().join("should_not_exist_set_handle.txt");
        let sentinel2 = temp.path().join("should_not_exist_attr_list.txt");

        // 1. SetHandleInformation failure injection -> child must NOT be launched
        let cmd1 = format!("echo ran > \"{}\"", sentinel1.to_string_lossy());
        let res1 = run_antigravity_cli_command_bounded_with_faults(
            &cmd_exe,
            &["/C", &cmd1],
            None,
            Duration::from_secs(5),
            ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
            false,
            true,
            false,
        );
        assert_eq!(res1.exit_code, None);
        assert!(!sentinel1.exists(), "child process must not start when SetHandleInformation fails");

        // 2. PROC_THREAD_ATTRIBUTE_HANDLE_LIST failure injection -> child must NOT be launched
        let cmd2 = format!("echo ran > \"{}\"", sentinel2.to_string_lossy());
        let res2 = run_antigravity_cli_command_bounded_with_faults(
            &cmd_exe,
            &["/C", &cmd2],
            None,
            Duration::from_secs(5),
            ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
            false,
            false,
            true,
        );
        assert_eq!(res2.exit_code, None);
        assert!(!sentinel2.exists(), "child process must not start when PROC_THREAD_ATTRIBUTE_HANDLE_LIST fails");
    }

    #[test]
    fn test_parse_antigravity_changelog_latest_version() {
        let sample = "1.5.22:\n· Added agy usage\n1.5.21:\n· Older entry\n";
        assert_eq!(
            parse_antigravity_changelog_latest_version(sample),
            Some("1.5.22".to_string())
        );
        // Strips leading v and build metadata while keeping prerelease
        assert_eq!(
            parse_antigravity_changelog_latest_version("\n  v1.5.23-rc.1+b1:  \n· Notes\n"),
            Some("1.5.23-rc.1".to_string())
        );
        // Rejects invalid semver, leading zeros, missing colon, or empty output
        assert_eq!(parse_antigravity_changelog_latest_version("01.2.3:\n"), None);
        assert_eq!(parse_antigravity_changelog_latest_version("1.5.22\nno colon\n"), None);
        assert_eq!(parse_antigravity_changelog_latest_version("   \n"), None);
    }

    #[tokio::test]
    async fn test_check_antigravity_cli_latest_version_matrix_and_safety_guards() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-v1").unwrap();
        let state = AntigravityAuthState::new();

        // 1. Stable channel -> 0 launches
        let gate = default_antigravity_cli_models_go_gate();
        let launches = std::sync::Arc::new(AtomicUsize::new(0));
        let l0 = launches.clone();
        let stable = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            false,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l0.fetch_add(1, Ordering::SeqCst);
                async { Ok("1.5.22".to_string()) }
            },
        )
        .await;
        assert!(!stable.is_dev_channel);
        assert_eq!(launches.load(Ordering::SeqCst), 0);

        // 2. latest == installed -> up to date (update_available == false)
        let r_eq = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(r_eq.latest_check_supported);
        assert_eq!(r_eq.installed_version.as_deref(), Some("1.5.22"));
        assert_eq!(r_eq.latest_version.as_deref(), Some("1.5.22"));
        assert!(!r_eq.update_available);
        assert!(r_eq.latest_checked_at.is_some());
        assert_eq!(r_eq.latest_check_error, None);

        // 3. latest > installed -> update_available == true
        let r_upd = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.23".to_string()) },
        )
        .await;
        assert!(r_upd.update_available);
        assert_eq!(r_upd.latest_version.as_deref(), Some("1.5.23"));

        // 4. installed_version == None -> update_available == false
        state.invalidate();
        let r_no_inst = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { None },
            |_| async { Ok("1.5.23".to_string()) },
        )
        .await;
        assert_eq!(r_no_inst.installed_version, None);
        assert!(!r_no_inst.update_available);

        // 5. Error / timeout / non-zero exit records latest_check_error
        let r_err = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Err("Timed out checking Antigravity CLI changelog.".to_string()) },
        )
        .await;
        assert_eq!(r_err.latest_version, None);
        assert!(!r_err.update_available);
        assert!(r_err.latest_check_error.as_deref().unwrap_or("").contains("Timed out"));

        // 6. exec_lock write lock held (try_read contention) -> 0 launches
        {
            let _write_guard = state.exec_lock.write().await;
            let l_w = launches.clone();
            let r_w = check_antigravity_cli_latest_version_internal(
                Some(&exe),
                None,
                true,
                &gate,
                &state,
                |_| async { Some("1.5.22".to_string()) },
                move |_| {
                    l_w.fetch_add(1, Ordering::SeqCst);
                    async { Ok("1.5.25".to_string()) }
                },
            )
            .await;
            assert_eq!(launches.load(Ordering::SeqCst), 0);
            assert!(r_w.latest_check_error.is_some());
        }

        // 7. update_in_progress == true -> 0 launches
        state.update_in_progress.store(true, Ordering::SeqCst);
        let l_u = launches.clone();
        let r_u = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l_u.fetch_add(1, Ordering::SeqCst);
                async { Ok("1.5.25".to_string()) }
            },
        )
        .await;
        state.update_in_progress.store(false, Ordering::SeqCst);
        assert_eq!(launches.load(Ordering::SeqCst), 0);
        assert!(r_u.latest_check_error.is_some());

        // 8. unconfirmed_processes() > 0 -> 0 launches
        let state_unconf = AntigravityAuthState::new();
        state_unconf.record_unconfirmed_process();
        let l_uc = launches.clone();
        let r_uc = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state_unconf,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l_uc.fetch_add(1, Ordering::SeqCst);
                async { Ok("1.5.25".to_string()) }
            },
        )
        .await;
        assert_eq!(launches.load(Ordering::SeqCst), 0);
        assert!(r_uc.latest_check_error.is_some());

        // 9. Mid-flight status_generation invalidation discards stale result without caching
        let before_gen = state.current_status_generation();
        let r_stale = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async {
                state.invalidate();
                Ok("9.9.9".to_string())
            },
        )
        .await;
        assert_eq!(r_stale.latest_version, None);
        assert!(!r_stale.update_available);
        assert!(r_stale.status_generation > before_gen);
        assert!(state.latest_cache.lock().unwrap().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn test_antigravity_windows_drain_tail_large_output_and_slot_saturation() {
        let _slot_test_guard = READER_SLOT_TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let cmd_exe = PathBuf::from(&system_root).join("System32").join("cmd.exe");
        if !cmd_exe.is_file() {
            return;
        }

        // > 2 KiB output with max_output_bytes=1024 and discard_after_limit=true completes cleanly without overflow
        let res = run_antigravity_cli_command_bounded_drain_tail(
            &cmd_exe,
            &[
                "/C",
                "echo 1.5.22:& for /L %i in (1,1,150) do @echo 123456789012345678901234567890",
            ],
            None,
            Duration::from_secs(10),
            1024,
        );
        assert_eq!(res.exit_code, Some(0));
        assert!(!res.overflowed);
        assert!(!res.timed_out);
        assert!(res.termination_confirmed);
        assert!(res.drain_completed);
        assert!(res.stdout.len() <= 1024);
        assert_eq!(
            parse_antigravity_changelog_latest_version(&res.stdout),
            Some("1.5.22".to_string())
        );

        // Non-zero exit code -> Err from probe_antigravity_cli_latest_version_at
        let state = AntigravityAuthState::new();
        let non_zero = run_antigravity_cli_command_bounded_drain_tail(
            &cmd_exe,
            &["/C", "exit /B 2"],
            None,
            Duration::from_secs(5),
            1024,
        );
        assert_eq!(non_zero.exit_code, Some(2));

        // Reader slot saturation -> 0 launches (exit_code == None)
        let _sat = try_reserve_antigravity_reader_slots(MAX_ANTIGRAVITY_READER_THREADS).unwrap();
        let blocked = run_antigravity_cli_command_bounded_drain_tail(
            &cmd_exe,
            &["/C", "echo 1.5.22:"],
            None,
            Duration::from_secs(5),
            1024,
        );
        assert_eq!(blocked.exit_code, None);
        drop(_sat);
        assert_eq!(state.unconfirmed_processes(), 0);
    }

    #[tokio::test]
    async fn test_check_antigravity_cli_latest_version_coalesces_concurrent_requests() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-v1").unwrap();
        let state = AntigravityAuthState::new();
        let launches = std::sync::Arc::new(AtomicUsize::new(0));
        let l1 = launches.clone();
        let l2 = launches.clone();

        let gate = default_antigravity_cli_models_go_gate();
        let fut1 = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l1.fetch_add(1, Ordering::SeqCst);
                async {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    Ok("1.5.23".to_string())
                }
            },
        );
        let fut2 = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l2.fetch_add(1, Ordering::SeqCst);
                async { Ok("9.9.9".to_string()) }
            },
        );
        let (r1, r2) = tokio::join!(fut1, fut2);
        assert_eq!(launches.load(Ordering::SeqCst), 1);
        assert_eq!(r1.latest_version.as_deref(), Some("1.5.23"));
        assert_eq!(r2.latest_version.as_deref(), Some("1.5.23"));
        assert!(r1.update_available);
        assert!(r2.update_available);
    }

    #[tokio::test]
    async fn test_antigravity_auth_check_supported_across_all_three_paths() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-v1").unwrap();
        let missing_exe = temp.path().join("missing-agy.exe");
        let sha = inspect_antigravity_cli_at(Some(&exe), None, true).sha256.unwrap();

        let verified_gate = AntigravityCliModelsGoGate {
            enabled: true,
            verified_exe_path: Some(exe.clone()),
            verified_sha256: Some(sha),
            not_authenticated_exit_code: Some(1),
        };
        let unverified_gate = default_antigravity_cli_models_go_gate();
        assert!(!unverified_gate.enabled);

        // Path 1: inspect_antigravity_cli_at / inspect_antigravity_cli_with_go_gate
        assert!(!inspect_antigravity_cli_at(Some(&exe), None, true).auth_check_supported);
        assert!(inspect_antigravity_cli_with_go_gate(Some(&exe), None, true, &verified_gate)
            .auth_check_supported);
        assert!(!inspect_antigravity_cli_with_go_gate(Some(&exe), None, false, &verified_gate)
            .auth_check_supported);
        assert!(!inspect_antigravity_cli_with_go_gate(
            Some(&missing_exe),
            None,
            true,
            &verified_gate
        )
        .auth_check_supported);

        // Path 2: get_antigravity_cli_status_with_runners (verified vs unverified, missing, non-dev)
        let state = AntigravityAuthState::new();
        let s_ver = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &verified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert!(s_ver.auth_check_supported);

        let s_unver = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &unverified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert!(!s_unver.auth_check_supported);

        let s_non_dev = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            false,
            false,
            false,
            &verified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert!(!s_non_dev.auth_check_supported);

        let s_missing = get_antigravity_cli_status_with_runners(
            Some(&missing_exe),
            None,
            true,
            false,
            false,
            &verified_gate,
            &state,
            |_| async { None },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert!(!s_missing.auth_check_supported);

        // Path 3: check_antigravity_cli_latest_version_internal (verified vs unverified, missing, non-dev)
        let l_ver = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &verified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(l_ver.auth_check_supported);

        let l_unver = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &unverified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(!l_unver.auth_check_supported);

        let l_non_dev = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            false,
            &verified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(!l_non_dev.auth_check_supported);

        let l_missing = check_antigravity_cli_latest_version_internal(
            Some(&missing_exe),
            None,
            true,
            &verified_gate,
            &state,
            |_| async { None },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(!l_missing.auth_check_supported);
    }

    #[tokio::test]
    async fn test_update_antigravity_cli_safety_and_lifecycle() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let temp_dir = std::env::temp_dir().join(format!(
            "agy-update-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let fake_exe = temp_dir.join("agy.exe");
        std::fs::write(&fake_exe, b"fake").unwrap();

        let make_status = |installed_ver: &str, latest_ver: Option<&str>, update_avail: bool| {
            AntigravityCliPreflightStatus {
                is_dev_channel: true,
                installed: true,
                path: Some(fake_exe.display().to_string()),
                sha256: Some("abc".to_string()),
                installed_version: Some(installed_ver.to_string()),
                readiness: "available".to_string(),
                auth_status: "authenticated".to_string(),
                auth_check_supported: true,
                auth_checked_at: None,
                auth_generation: 2,
                status_generation: 2,
                latest_check_supported: true,
                latest_version: latest_ver.map(|s| s.to_string()),
                update_available: update_avail,
                latest_checked_at: None,
                latest_check_error: None,
                outcome_unknown: None,
                effective_home: None,
                status_checked_at: None,
                can_launch_login: true,
                reasons: vec![],
                profile_retention_notice: String::new(),
            }
        };

        // 1. Happy path: valid TTL & generation -> runs update once, invalidates, unlocks, rechecks
        let state = AntigravityAuthState::new();
        {
            let mut g = state.latest_cache.lock().unwrap();
            *g = Some((
                Instant::now(),
                "1.5.25".to_string(),
                "2026-12-07T00:00:00Z".to_string(),
                state.current_status_generation(),
            ));
        }
        let update_calls = AtomicUsize::new(0);
        let recheck_calls = AtomicUsize::new(0);
        let ok_res = update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                update_calls.fetch_add(1, Ordering::SeqCst);
                AntigravityProcessOutcome {
                    exit_code: Some(0),
                    stdout: "updated".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async {
                recheck_calls.fetch_add(1, Ordering::SeqCst);
                assert!(!state.update_in_progress.load(Ordering::SeqCst));
                assert!(state.exec_lock.try_write().is_ok());
                make_status("1.5.25", Some("1.5.25"), false)
            },
        )
        .await
        .expect("happy path update should succeed");
        assert_eq!(update_calls.load(Ordering::SeqCst), 1);
        assert_eq!(recheck_calls.load(Ordering::SeqCst), 1);
        assert_eq!(ok_res.installed_version.as_deref(), Some("1.5.25"));
        assert!(!ok_res.update_available);
        assert!(state.latest_cache.lock().unwrap().is_none());

        // 2. Exclusive locks: update_in_progress == true or exec_lock held -> 0 launches
        state.update_in_progress.store(true, Ordering::SeqCst);
        let busy_flag = update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await;
        assert!(busy_flag.is_err());
        state.update_in_progress.store(false, Ordering::SeqCst);

        let _read_guard = state.exec_lock.read().await;
        let busy_lock = update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await;
        assert!(busy_lock.is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        drop(_read_guard);

        // 3. Unconfirmed processes > 0 -> 0 launches
        let unconfirmed_state = AntigravityAuthState::new();
        unconfirmed_state.record_unconfirmed_process();
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &unconfirmed_state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        // 4. Fixed-path validation rejection (non-regular file / directory, plus symlink on unix or dir on all)
        assert!(update_antigravity_cli_internal(
            Some(&temp_dir),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        // 5. Pre-flight cache rejections: missing, expired TTL, mismatched generation, already up-to-date
        *state.latest_cache.lock().unwrap() = None;
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        assert!(state.exec_lock.try_write().is_ok());

        *state.latest_cache.lock().unwrap() = Some((
            Instant::now() - CLI_TOOLS_CACHE_TTL - Duration::from_secs(1),
            "1.5.25".to_string(),
            "2026-12-07T00:00:00Z".to_string(),
            state.current_status_generation(),
        ));
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        *state.latest_cache.lock().unwrap() = Some((
            Instant::now(),
            "1.5.25".to_string(),
            "2026-12-07T00:00:00Z".to_string(),
            state.current_status_generation() + 99,
        ));
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        *state.latest_cache.lock().unwrap() = Some((
            Instant::now(),
            "1.5.25".to_string(),
            "2026-12-07T00:00:00Z".to_string(),
            state.current_status_generation(),
        ));
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.25".to_string()) },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        // 6. !termination_confirmed -> increments unconfirmed_processes, no recheck, releases locks
        let term_state = AntigravityAuthState::new();
        *term_state.latest_cache.lock().unwrap() = Some((
            Instant::now(),
            "1.5.25".to_string(),
            "2026-12-07T00:00:00Z".to_string(),
            term_state.current_status_generation(),
        ));
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &term_state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                AntigravityProcessOutcome {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: true,
                    overflowed: false,
                    termination_confirmed: false,
                    drain_completed: false,
                }
            },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert_eq!(term_state.unconfirmed_processes(), 1);
        assert!(!term_state.update_in_progress.load(Ordering::SeqCst));
        assert!(term_state.exec_lock.try_write().is_ok());

        // 7. !drain_completed -> error, no recheck, releases locks
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                AntigravityProcessOutcome {
                    exit_code: Some(0),
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: false,
                }
            },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        assert!(state.exec_lock.try_write().is_ok());

        // 8. Non-zero exit code & timeout -> error, no recheck, releases locks
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                AntigravityProcessOutcome {
                    exit_code: Some(1),
                    stdout: String::new(),
                    stderr: "update failed".to_string(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        assert!(state.exec_lock.try_write().is_ok());

        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                AntigravityProcessOutcome {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: true,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        assert!(state.exec_lock.try_write().is_ok());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_apply_windows_stored_credential_auth_status_mapping_cache_and_invalidation() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        assert_eq!(
            antigravity_stored_credential_to_auth_status(AntigravityStoredCredentialStatus::Present),
            "authenticated"
        );
        assert_eq!(
            antigravity_stored_credential_to_auth_status(AntigravityStoredCredentialStatus::NotFound),
            "not_authenticated"
        );
        assert_eq!(
            antigravity_stored_credential_to_auth_status(AntigravityStoredCredentialStatus::Unknown),
            "unknown"
        );

        let state = AntigravityAuthState::new();
        let calls = AtomicUsize::new(0);
        let mut status = AntigravityCliPreflightStatus {
            is_dev_channel: true,
            installed: true,
            path: Some("C:\\agy\\agy.exe".to_string()),
            sha256: None,
            installed_version: Some("1.5.24".to_string()),
            readiness: "available".to_string(),
            auth_status: "unknown".to_string(),
            auth_check_supported: false,
            auth_checked_at: None,
            auth_generation: 0,
            status_generation: 0,
            latest_check_supported: true,
            latest_version: None,
            update_available: false,
            latest_checked_at: None,
            latest_check_error: None,
            outcome_unknown: None,
            effective_home: Some("C:\\Users\\Test\\.gemini\\antigravity-cli".to_string()),
            status_checked_at: None,
            can_launch_login: true,
            reasons: Vec::new(),
            profile_retention_notice: String::new(),
        };

        // 1. Initial call (refresh=false) queries credential presence and caches result
        apply_windows_stored_credential_auth_status_with(&mut status, &state, false, || {
            calls.fetch_add(1, Ordering::SeqCst);
            AntigravityStoredCredentialStatus::Present
        });
        assert!(status.auth_check_supported);
        assert_eq!(status.auth_status, "authenticated");
        assert!(status.auth_checked_at.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 2. Second call (refresh=false) hits TTL cache without re-querying
        let mut status2 = status.clone();
        status2.auth_status = "unknown".to_string();
        status2.auth_checked_at = None;
        status2.auth_check_supported = false;
        apply_windows_stored_credential_auth_status_with(&mut status2, &state, false, || {
            calls.fetch_add(1, Ordering::SeqCst);
            AntigravityStoredCredentialStatus::NotFound
        });
        assert!(status2.auth_check_supported);
        assert_eq!(status2.auth_status, "authenticated");
        assert_eq!(status2.auth_checked_at, status.auth_checked_at);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 3. Explicit refresh (refresh=true) bypasses cache and updates status
        apply_windows_stored_credential_auth_status_with(&mut status2, &state, true, || {
            calls.fetch_add(1, Ordering::SeqCst);
            AntigravityStoredCredentialStatus::NotFound
        });
        assert!(status2.auth_check_supported);
        assert_eq!(status2.auth_status, "not_authenticated");
        assert!(status2.auth_checked_at.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // 4. After invalidate() (e.g. launch_cli_auth), next refresh=false re-queries
        state.invalidate();
        apply_windows_stored_credential_auth_status_with(&mut status2, &state, false, || {
            calls.fetch_add(1, Ordering::SeqCst);
            AntigravityStoredCredentialStatus::Unknown
        });
        assert!(status2.auth_check_supported);
        assert_eq!(status2.auth_status, "unknown");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    fn mock_node_prereq(installed: bool, node_ver: Option<&str>, npm_ver: Option<&str>) -> NodePrerequisiteStatus {
        NodePrerequisiteStatus {
            node_installed: installed,
            node_version: node_ver.map(str::to_string),
            node_major_version: node_ver.and_then(|v| v.split('.').next()?.parse::<u32>().ok()),
            node_path: if installed {
                Some(r"C:\Program Files\nodejs\node.exe".to_string())
            } else {
                None
            },
            npm_installed: npm_ver.is_some(),
            npm_version: npm_ver.map(str::to_string),
            npm_path: npm_ver.map(|_| r"C:\Users\Test\AppData\Roaming\npm\npm.cmd".to_string()),
            node_npm_ready: installed && npm_ver.is_some(),
            gemini_node_ready: installed && npm_ver.is_some(),
            message: None,
            npm_global_prefix: npm_ver.map(|_| r"C:\Users\Test\AppData\Roaming\npm".to_string()),
        }
    }

    #[test]
    fn test_winget_parsers_and_exit_code_classification_separate_winget_and_msi() {
        // Japanese localized winget list output with available update
        let ja_list = "\
名前             ID                 バージョン 利用可能 ソース
---------------------------------------------------------------
Node.js (LTS)    OpenJS.NodeJS.LTS  24.13.0    24.17.0  winget
";
        let entry = parse_winget_list_entry(ja_list, NODE_WINGET_PACKAGE_ID).unwrap();
        assert_eq!(entry.installed_version, "24.13.0");
        assert_eq!(entry.available_version.as_deref(), Some("24.17.0"));

        // English localized winget list output with no update
        let en_list = "\
Name             Id                 Version Source
--------------------------------------------------
Node.js (LTS)    OpenJS.NodeJS.LTS  24.17.0 winget
";
        let entry_en = parse_winget_list_entry(en_list, NODE_WINGET_PACKAGE_ID).unwrap();
        assert_eq!(entry_en.installed_version, "24.17.0");
        assert_eq!(entry_en.available_version, None);

        // Unrelated package (Current, not LTS) must not match exact LTS id
        let current_only = "Node.js OpenJS.NodeJS 25.0.0 winget\n";
        assert!(parse_winget_list_entry(current_only, NODE_WINGET_PACKAGE_ID).is_none());

        // Japanese & English winget show output
        let ja_show = "見つかりました Node.js (LTS) [OpenJS.NodeJS.LTS]\nバージョン: 24.17.0\n";
        assert_eq!(
            parse_winget_show_version(ja_show, NODE_WINGET_PACKAGE_ID).as_deref(),
            Some("24.17.0")
        );
        let en_show = "Found Node.js (LTS) [OpenJS.NodeJS.LTS]\nVersion: 24.17.0\n";
        assert_eq!(
            parse_winget_show_version(en_show, NODE_WINGET_PACKAGE_ID).as_deref(),
            Some("24.17.0")
        );

        // Exit code classification: distinct WinGet HRESULTs vs MSI/Win32 exit codes
        assert_eq!(
            classify_winget_action_exit_code(Some(MSI_EXIT_SUCCESS), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Upgraded, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(MSI_EXIT_SUCCESS_REBOOT_REQUIRED), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Upgraded, true)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(WINGET_EXIT_UPDATE_NOT_APPLICABLE), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::AlreadyUpToDate, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(MSI_EXIT_USER_CANCELLED), false, NodeWingetAction::Install),
            (NodeWingetActionOutcome::Cancelled, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(WIN32_EXIT_CANCELLED), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Cancelled, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(HRESULT_ERROR_CANCELLED), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Cancelled, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(WINGET_EXIT_INSTALL_ELEVATION_REQUIRED), false, NodeWingetAction::Install),
            (NodeWingetActionOutcome::ElevationRequired, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(WIN32_EXIT_ELEVATION_REQUIRED), false, NodeWingetAction::Install),
            (NodeWingetActionOutcome::ElevationRequired, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(MSI_EXIT_ANOTHER_INSTALL_IN_PROGRESS), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Failed, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(None, true, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::OutcomeUnknown, false)
        );
    }

    #[tokio::test]
    async fn test_check_node_winget_status_matrix() {
        let fake_winget = PathBuf::from(r"C:\Fake\winget.exe");

        // 1. WinGet unavailable
        let unavail = check_node_winget_status_with(
            None,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |_args, _| async { unreachable!() },
        )
        .await;
        assert_eq!(unavail.status, NodeWingetCheckStatus::WingetUnavailable);
        assert!(!unavail.winget_available);
        assert!(unavail.fallback_download_recommended);

        // 2. Update available via winget list
        let update = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |args, _| async move {
                assert_eq!(args[0], "list");
                assert!(!args.contains(&"--all".to_string()));
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: "Node.js (LTS) OpenJS.NodeJS.LTS 24.13.0 24.17.0 winget\n".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(update.status, NodeWingetCheckStatus::UpdateAvailable);
        assert_eq!(update.installed_version.as_deref(), Some("24.13.0"));
        assert_eq!(update.available_version.as_deref(), Some("24.17.0"));
        assert!(update.can_upgrade);
        assert!(!update.can_install);

        // 3. Up to date
        let uptodate = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(true, Some("24.17.0"), Some("11.13.0")) },
            |args, _| async move {
                if args[0] == "list" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "Node.js (LTS) OpenJS.NodeJS.LTS 24.17.0 winget\n".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    Ok(WingetCommandOutput {
                        exit_code: Some(WINGET_EXIT_UPDATE_NOT_APPLICABLE),
                        stdout: String::new(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(uptodate.status, NodeWingetCheckStatus::UpToDate);
        assert!(!uptodate.can_upgrade);

        // 4. Unmanaged install (node installed, not listed under OpenJS.NodeJS.LTS)
        let unmanaged = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |_args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: "No installed package found matching input criteria.\n".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(unmanaged.status, NodeWingetCheckStatus::UnmanagedInstall);
        assert!(!unmanaged.can_upgrade);
        assert!(unmanaged.fallback_download_recommended);

        // 5. Not installed -> show returns target LTS version
        let missing = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(false, None, None) },
            |args, _| async move {
                if args[0] == "list" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "No installed package found.\n".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    assert_eq!(args[0], "show");
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "Found Node.js (LTS) [OpenJS.NodeJS.LTS]\nVersion: 24.17.0\n"
                            .to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(missing.status, NodeWingetCheckStatus::NotInstalled);
        assert!(missing.can_install);
        assert_eq!(missing.available_version.as_deref(), Some("24.17.0"));

        // 6. Timeout -> CheckFailed
        let timed_out = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(false, None, None) },
            |_args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: true,
                })
            },
        )
        .await;
        assert_eq!(timed_out.status, NodeWingetCheckStatus::CheckFailed);
        assert!(timed_out.fallback_download_recommended);
    }

    #[tokio::test]
    async fn test_run_node_winget_action_guards_busy_unmanaged_and_path_restart() {
        let fake_winget = PathBuf::from(r"C:\Fake\winget.exe");
        let lock = std::sync::atomic::AtomicBool::new(false);

        // 1. Reject arbitrary package IDs
        let err = run_node_winget_action_with(
            Some(&fake_winget),
            NodeWingetAction::Install,
            "Evil.Package",
            &lock,
            || async { mock_node_prereq(false, None, None) },
            |_args, _| async { unreachable!() },
            || async { None },
        )
        .await
        .unwrap_err();
        assert!(err.contains("OpenJS.NodeJS.LTS"));

        // 2. Reject concurrent execution when already in-flight
        lock.store(true, Ordering::SeqCst);
        let busy = run_node_winget_action_with(
            Some(&fake_winget),
            NodeWingetAction::Upgrade,
            NODE_WINGET_PACKAGE_ID,
            &lock,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |_args, _| async { unreachable!() },
            || async { None },
        )
        .await
        .unwrap();
        assert_eq!(busy.outcome, NodeWingetActionOutcome::Busy);
        lock.store(false, Ordering::SeqCst);

        // 3. Refuse upgrade when existing Node.js is unmanaged
        let unmanaged = run_node_winget_action_with(
            Some(&fake_winget),
            NodeWingetAction::Upgrade,
            NODE_WINGET_PACKAGE_ID,
            &lock,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |args, _| async move {
                assert_eq!(args[0], "list");
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: "No installed package found.\n".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
            || async { None },
        )
        .await
        .unwrap();
        assert_eq!(unmanaged.outcome, NodeWingetActionOutcome::UnmanagedInstall);

        // 4. Fresh install where running process PATH is stale -> fallback node.exe version + restart_recommended = true
        let installed = run_node_winget_action_with(
            Some(&fake_winget),
            NodeWingetAction::Install,
            NODE_WINGET_PACKAGE_ID,
            &lock,
            || async { mock_node_prereq(false, None, None) },
            |args, _| async move {
                assert!(!args.contains(&"--all".to_string()));
                if args[0] == "list" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "No installed package found.\n".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    assert_eq!(args[0], "install");
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "Successfully installed\n".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
            || async { Some("24.17.0".to_string()) },
        )
        .await
        .unwrap();
        assert_eq!(installed.outcome, NodeWingetActionOutcome::Installed);
        assert_eq!(installed.after_node_version.as_deref(), Some("24.17.0"));
        assert!(installed.restart_recommended);
    }

    #[test]
    fn test_evaluate_npm_node_compatibility_fail_closed_and_or_ranges() {
        let range = "^20.17.0 || >=22.9.0";
        assert!(evaluate_npm_node_compatibility("20.17.0", Some(range)));
        assert!(evaluate_npm_node_compatibility("20.19.1", Some(range)));
        assert!(evaluate_npm_node_compatibility("22.9.0", Some(range)));
        assert!(evaluate_npm_node_compatibility("24.13.0", Some(range)));
        assert!(!evaluate_npm_node_compatibility("20.16.0", Some(range)));
        assert!(!evaluate_npm_node_compatibility("21.7.3", Some(range)));
        assert!(!evaluate_npm_node_compatibility("18.20.4", Some(range)));

        // Space-separated AND bounds
        assert!(evaluate_npm_node_compatibility("22.1.0", Some(">=22.0.0 <23.0.0")));
        assert!(evaluate_npm_node_compatibility("22.1.0", Some(">= 22.0.0 < 23.0.0")));
        assert!(!evaluate_npm_node_compatibility("23.0.0", Some(">=22.0.0 <23.0.0")));

        // Fail closed on missing or unparseable engines.node / node_version
        assert!(!evaluate_npm_node_compatibility("24.13.0", None));
        assert!(!evaluate_npm_node_compatibility("24.13.0", Some("")));
        assert!(!evaluate_npm_node_compatibility("24.13.0", Some("not-a-semver-range")));
        assert!(!evaluate_npm_node_compatibility("not-a-version", Some(range)));
    }

    #[test]
    fn test_parse_npm_latest_metadata_formats() {
        // Object format
        let obj = parse_npm_latest_metadata(
            r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#,
        )
        .expect("object format should parse");
        assert_eq!(obj.0, "11.13.0");
        assert_eq!(obj.1.as_deref(), Some("^20.17.0 || >=22.9.0"));

        // Single-element array format (npm v12+)
        let arr = parse_npm_latest_metadata(
            r#"[{"_id":"npm@12.2.3","version":"12.2.3","engines":{"node":"^22.22.2 || ^24.15.0 || >=26.0.0"}}]"#,
        )
        .expect("single-element array format should parse");
        assert_eq!(arr.0, "12.2.3");
        assert_eq!(arr.1.as_deref(), Some("^22.22.2 || ^24.15.0 || >=26.0.0"));

        // Single-element array without engines.node
        let arr_no_engines = parse_npm_latest_metadata(r#"[{"version":"12.2.3"}]"#)
            .expect("single-element array without engines.node should parse");
        assert_eq!(arr_no_engines.0, "12.2.3");
        assert_eq!(arr_no_engines.1, None);

        // Reject empty array, multi-item array, and non-object element array
        assert!(parse_npm_latest_metadata("[]").is_err());
        assert!(
            parse_npm_latest_metadata(r#"[{"version":"12.2.2"},{"version":"12.2.3"}]"#).is_err()
        );
        assert!(parse_npm_latest_metadata(r#"["12.2.3"]"#).is_err());
    }

    #[tokio::test]
    async fn test_check_npm_latest_status_matrix() {
        // 1. Node or npm missing
        let missing = check_npm_latest_status_with(
            || async { mock_node_prereq(false, None, None) },
            |_, _, _| async { unreachable!() },
        )
        .await;
        assert_eq!(missing.status, NpmUpdateCheckStatus::NodeOrNpmMissing);
        assert!(!missing.can_upgrade);

        // 2. Up to date
        let uptodate = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |_p, args, _| async move {
                assert_eq!(args, vec!["view", "npm@latest", "--json"]);
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(uptodate.status, NpmUpdateCheckStatus::UpToDate);
        assert!(!uptodate.can_upgrade);

        // 3. Update available and compatible
        let avail = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(avail.status, NpmUpdateCheckStatus::UpdateAvailable);
        assert!(avail.can_upgrade);
        assert_eq!(avail.latest_version.as_deref(), Some("11.13.0"));

        // 4. Update available but Node.js incompatible -> fail closed (can_upgrade = false)
        let incompat = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("18.19.0"), Some("10.2.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(incompat.status, NpmUpdateCheckStatus::NodeIncompatible);
        assert!(!incompat.can_upgrade);
        assert_eq!(incompat.required_node_engines.as_deref(), Some("^20.17.0 || >=22.9.0"));

        // 5. Timeout -> CheckFailed
        let timed_out = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: "timed out".to_string(),
                    timed_out: true,
                })
            },
        )
        .await;
        assert_eq!(timed_out.status, NpmUpdateCheckStatus::CheckFailed);
        assert!(!timed_out.can_upgrade);

        // 6. Array format (npm v12+) update available and compatible
        let array_avail = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("26.14.0"), Some("12.2.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"[{"version":"12.2.3","engines":{"node":"^22.22.2 || ^24.15.0 || >=26.0.0"}}]"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(array_avail.status, NpmUpdateCheckStatus::UpdateAvailable);
        assert!(array_avail.can_upgrade);
        assert_eq!(array_avail.latest_version.as_deref(), Some("12.2.3"));

        // 7. Array format with missing engines.node -> fail closed (NodeIncompatible, can_upgrade = false)
        let array_missing_engines = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("26.14.0"), Some("12.2.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"[{"version":"12.2.3"}]"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(
            array_missing_engines.status,
            NpmUpdateCheckStatus::NodeIncompatible
        );
        assert!(!array_missing_engines.can_upgrade);
        assert_eq!(array_missing_engines.required_node_engines, None);
    }

    #[tokio::test]
    async fn test_run_npm_latest_upgrade_guards_compatibility_busy_elevation_and_reverification() {
        let shared_lock = std::sync::atomic::AtomicBool::new(false);

        // 1. Busy when shared lock is held
        shared_lock.store(true, Ordering::SeqCst);
        let busy = run_npm_latest_upgrade_with(
            &shared_lock,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
            |_p, _args, _| async { unreachable!() },
        )
        .await;
        assert_eq!(busy.outcome, NpmUpgradeOutcome::Busy);
        shared_lock.store(false, Ordering::SeqCst);

        // 2. Reject pre-execution when Node.js is incompatible (must NOT run npm install)
        let incompat = run_npm_latest_upgrade_with(
            &shared_lock,
            || async { mock_node_prereq(true, Some("18.19.0"), Some("10.2.0")) },
            |_p, args, _| async move {
                assert_eq!(args[0], "view");
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(incompat.outcome, NpmUpgradeOutcome::NodeIncompatible);

        // 3. EACCES -> ElevationRequired
        let elev = run_npm_latest_upgrade_with(
            &shared_lock,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
            |_p, args, _| async move {
                if args[0] == "view" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    assert_eq!(args, vec!["install", "-g", "npm@latest"]);
                    Ok(WingetCommandOutput {
                        exit_code: Some(1),
                        stdout: String::new(),
                        stderr: "npm error code EACCES".to_string(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(elev.outcome, NpmUpgradeOutcome::ElevationRequired);

        // 4. Exit 0 but post-upgrade npm version cannot be detected -> OutcomeUnknown (not Upgraded)
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let unverified = run_npm_latest_upgrade_with(
            &shared_lock,
            || {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    if n < 2 {
                        mock_node_prereq(true, Some("24.13.0"), Some("11.12.0"))
                    } else {
                        mock_node_prereq(true, Some("24.13.0"), None)
                    }
                }
            },
            |_p, args, _| async move {
                if args[0] == "view" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "changed 1 package".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(unverified.outcome, NpmUpgradeOutcome::OutcomeUnknown);

        // 5. Exit 0 and post-upgrade npm version detected -> Upgraded with refreshed version
        let ok_calls = std::sync::atomic::AtomicUsize::new(0);
        let upgraded = run_npm_latest_upgrade_with(
            &shared_lock,
            || {
                let n = ok_calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    if n < 2 {
                        mock_node_prereq(true, Some("24.13.0"), Some("11.12.0"))
                    } else {
                        mock_node_prereq(true, Some("24.13.0"), Some("11.13.0"))
                    }
                }
            },
            |_p, args, _| async move {
                if args[0] == "view" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    assert_eq!(args, vec!["install", "-g", "npm@latest"]);
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "changed 1 package".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(upgraded.outcome, NpmUpgradeOutcome::Upgraded);
        assert_eq!(upgraded.before_npm_version.as_deref(), Some("11.12.0"));
        assert_eq!(upgraded.after_npm_version.as_deref(), Some("11.13.0"));
    }

    #[tokio::test]
    async fn test_node_winget_and_npm_upgrade_shared_lock_concurrency() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        use tokio::sync::Notify;

        let shared_lock = Arc::new(AtomicBool::new(false));
        let fake_winget = PathBuf::from(r"C:\Fake\winget.exe");
        let winget_runner_hits = Arc::new(AtomicUsize::new(0));
        let npm_runner_hits = Arc::new(AtomicUsize::new(0));
        let entered_first = Arc::new(Notify::new());
        let release_first = Arc::new(Notify::new());

        let lock_w = shared_lock.clone();
        let hits_w = winget_runner_hits.clone();
        let entered_w = entered_first.clone();
        let release_w = release_first.clone();

        let winget_fut = async move {
            run_node_winget_action_with(
                Some(&fake_winget),
                NodeWingetAction::Upgrade,
                NODE_WINGET_PACKAGE_ID,
                &lock_w,
                || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
                move |args, _| {
                    let hits_w = hits_w.clone();
                    let entered_w = entered_w.clone();
                    let release_w = release_w.clone();
                    async move {
                        hits_w.fetch_add(1, Ordering::SeqCst);
                        if args[0] == "list" {
                            entered_w.notify_one();
                            release_w.notified().await;
                            Ok(WingetCommandOutput {
                                exit_code: Some(0),
                                stdout: "Node.js (LTS) OpenJS.NodeJS.LTS 24.13.0 24.17.0 winget\n".to_string(),
                                stderr: String::new(),
                                timed_out: false,
                            })
                        } else {
                            Ok(WingetCommandOutput {
                                exit_code: Some(0),
                                stdout: "Successfully installed\n".to_string(),
                                stderr: String::new(),
                                timed_out: false,
                            })
                        }
                    }
                },
                || async { None },
            )
            .await
            .unwrap()
        };

        let lock_n = shared_lock.clone();
        let hits_n = npm_runner_hits.clone();
        let entered_n = entered_first.clone();
        let release_n = release_first.clone();

        let npm_fut = async move {
            entered_n.notified().await;
            let res = run_npm_latest_upgrade_with(
                &lock_n,
                || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
                move |_p, _args, _| {
                    let hits_n = hits_n.clone();
                    async move {
                        hits_n.fetch_add(1, Ordering::SeqCst);
                        Ok(WingetCommandOutput {
                            exit_code: Some(0),
                            stdout: String::new(),
                            stderr: String::new(),
                            timed_out: false,
                        })
                    }
                },
            )
            .await;
            release_n.notify_one();
            res
        };

        let (winget_res, npm_res) = tokio::join!(winget_fut, npm_fut);
        assert_eq!(winget_res.outcome, NodeWingetActionOutcome::Upgraded);
        assert_eq!(npm_res.outcome, NpmUpgradeOutcome::Busy);
        assert_eq!(npm_runner_hits.load(Ordering::SeqCst), 0);
        assert!(winget_runner_hits.load(Ordering::SeqCst) >= 1);
        assert!(!shared_lock.load(Ordering::SeqCst));
    }
}
