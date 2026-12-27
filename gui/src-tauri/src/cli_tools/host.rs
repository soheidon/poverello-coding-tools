//! Host adapter for `cli_tools`.
//!
//! All dependencies on the parent application crate (`crate::*`) are isolated here
//! so the rest of `cli_tools` can be ported to another Tauri application by replacing
//! only this file.

use std::path::PathBuf;

pub(super) use crate::orchestrator::process_runner::ProcessRunner;

pub(super) fn format_exit_code_diagnostic(exit_code: Option<i32>) -> String {
    crate::orchestrator::process_runner::format_exit_code_diagnostic(exit_code)
}

pub(super) fn is_dll_initialization_failure(exit_code: Option<i32>) -> bool {
    crate::orchestrator::process_runner::is_dll_initialization_failure(exit_code)
}

pub(super) fn user_data_dir() -> PathBuf {
    crate::paths::user_data_dir()
}

pub(super) fn resolve_codex_home() -> Result<PathBuf, String> {
    crate::codex_global_rules::resolve_codex_home()
}

pub(super) fn resolve_api_key_env_var(name: &str) -> Option<String> {
    crate::resolve_api_key_env_var(name)
}

#[cfg(target_os = "macos")]
pub(super) fn persist_macos_keychain_env_var(name: &str, value: &str) -> Result<(), String> {
    crate::persist_macos_keychain_env_var(name, value)
}

pub(super) fn redact_secrets(text: &str) -> String {
    crate::orchestrator::secrets::SecretRedactor::new().redact_secrets(text)
}
