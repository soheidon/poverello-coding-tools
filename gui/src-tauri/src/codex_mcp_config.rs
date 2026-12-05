//! Safe, additive Codex MCP server registration in `CODEX_HOME/config.toml`
//! and staged MCP stdio diagnostics (`config` -> `spawn` -> `initialize` -> `tools/list`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{Array, Document, Item, Table, Value};

use crate::codex_global_rules::{
    check_ancestors_symlink_or_reparse, check_symlink_or_reparse, resolve_codex_home,
};

pub const CODEX_MCP_SERVER_NAME: &str = "poverello";
pub const REQUIRED_PLAN_LIFECYCLE_TOOLS: &[&str] = &[
    "resolve_selected_plan_context",
    "launch_pinned_plan_workflow",
    "resume_pinned_plan_workflow",
    "get_plan_checkpoint",
    "verify_plan_resumption",
    "commit_plan_phase",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexMcpStatus {
    pub status: String,
    pub codex_home: String,
    pub config_path: String,
    pub registered_command: Option<String>,
    pub registered_args: Option<Vec<String>>,
    pub current_exe_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexMcpDiagnostic {
    pub stage: String,
    pub ok: bool,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub tools: Vec<String>,
    pub missing_required_tools: Vec<String>,
    pub error: Option<String>,
}

pub fn codex_config_toml_path_at(codex_home: &Path) -> PathBuf {
    codex_home.join("config.toml")
}

fn current_executable_string() -> Option<String> {
    std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
}

pub fn inspect_codex_mcp_status_at(
    codex_home: &Path,
    current_exe: Option<&str>,
) -> CodexMcpStatus {
    let config_path = codex_config_toml_path_at(codex_home);
    let base = CodexMcpStatus {
        status: "missing".to_string(),
        codex_home: codex_home.to_string_lossy().to_string(),
        config_path: config_path.to_string_lossy().to_string(),
        registered_command: None,
        registered_args: None,
        current_exe_path: current_exe.map(str::to_string),
        error: None,
    };

    if check_ancestors_symlink_or_reparse(codex_home)
        || (config_path.exists() && check_symlink_or_reparse(&config_path))
    {
        return CodexMcpStatus {
            status: "error".to_string(),
            error: Some("CODEX_HOME or config.toml contains a symlink or reparse point".to_string()),
            ..base
        };
    }

    if !config_path.exists() {
        return base;
    }

    let raw = match std::fs::read_to_string(&config_path) {
        Ok(s) => s,
        Err(e) => {
            return CodexMcpStatus {
                status: "error".to_string(),
                error: Some(format!("Failed to read config.toml: {e}")),
                ..base
            };
        }
    };

    let doc = match raw.parse::<Document>() {
        Ok(d) => d,
        Err(e) => {
            return CodexMcpStatus {
                status: "error".to_string(),
                error: Some(format!("Invalid TOML in config.toml: {e}")),
                ..base
            };
        }
    };

    let Some(mcp_servers_item) = doc.get("mcp_servers") else {
        return base;
    };
    let Some(mcp_servers_table) = mcp_servers_item.as_table_like() else {
        return CodexMcpStatus {
            status: "error".to_string(),
            error: Some("'mcp_servers' in config.toml must be a TOML table".to_string()),
            ..base
        };
    };
    let Some(entry_item) = mcp_servers_table.get(CODEX_MCP_SERVER_NAME) else {
        return base;
    };
    let Some(entry_table) = entry_item.as_table_like() else {
        return CodexMcpStatus {
            status: "error".to_string(),
            error: Some("'mcp_servers.poverello' in config.toml must be a TOML table".to_string()),
            ..base
        };
    };

    let command = entry_table
        .get("command")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let args: Option<Vec<String>> = entry_table.get("args").and_then(|v| {
        v.as_array().map(|arr| {
            arr.iter()
                .filter_map(|elem| elem.as_str().map(str::to_string))
                .collect()
        })
    });

    let Some(cmd) = command.clone() else {
        return CodexMcpStatus {
            status: "error".to_string(),
            registered_command: command,
            registered_args: args,
            error: Some("'mcp_servers.poverello.command' is missing or invalid".to_string()),
            ..base
        };
    };

    let args_ok = args
        .as_ref()
        .map(|a| a.iter().any(|s| s == "--mcp-server"))
        .unwrap_or(false);
    let exe_matches = current_exe
        .map(|cur| cur.eq_ignore_ascii_case(&cmd))
        .unwrap_or(true);

    let status = if args_ok && exe_matches && Path::new(&cmd).is_file() {
        "configured"
    } else {
        "mismatch"
    };

    CodexMcpStatus {
        status: status.to_string(),
        registered_command: Some(cmd),
        registered_args: args,
        ..base
    }
}

pub fn configure_codex_mcp_at(codex_home: &Path, exe_path: &str) -> Result<CodexMcpStatus, String> {
    let trimmed_exe = exe_path.trim();
    if trimmed_exe.is_empty() {
        return Err("Executable path cannot be empty".to_string());
    }
    let exe = Path::new(trimmed_exe);
    if !exe.exists() || !exe.is_file() {
        return Err(format!("Executable does not exist: '{trimmed_exe}'"));
    }

    if check_ancestors_symlink_or_reparse(codex_home) {
        return Err("CODEX_HOME contains a symlink or reparse point".to_string());
    }
    std::fs::create_dir_all(codex_home)
        .map_err(|e| format!("Failed to create CODEX_HOME directory: {e}"))?;

    let config_path = codex_config_toml_path_at(codex_home);
    if config_path.exists() && check_symlink_or_reparse(&config_path) {
        return Err("config.toml is a symlink or reparse point; refusing to modify".to_string());
    }

    let mut doc = if config_path.exists() {
        let raw = std::fs::read_to_string(&config_path)
            .map_err(|e| format!("Failed to read existing config.toml: {e}"))?;
        raw.parse::<Document>()
            .map_err(|e| format!("Existing config.toml is invalid TOML: {e}"))?
    } else {
        Document::new()
    };

    if doc.get("mcp_servers").is_none() {
        let mut t = Table::new();
        t.set_implicit(true);
        doc["mcp_servers"] = Item::Table(t);
    }
    let mcp_servers = doc["mcp_servers"]
        .as_table_mut()
        .ok_or_else(|| "Existing 'mcp_servers' in config.toml is not a table".to_string())?;

    let mut server_table = mcp_servers
        .get(CODEX_MCP_SERVER_NAME)
        .and_then(|item| item.as_table().cloned())
        .unwrap_or_else(Table::new);

    server_table["command"] = Item::Value(Value::from(trimmed_exe));
    let mut args_array = Array::new();
    args_array.push("--mcp-server");
    server_table["args"] = Item::Value(Value::Array(args_array));

    mcp_servers[CODEX_MCP_SERVER_NAME] = Item::Table(server_table);

    write_toml_atomic(&config_path, &doc.to_string())?;
    Ok(inspect_codex_mcp_status_at(codex_home, Some(trimmed_exe)))
}

pub fn remove_codex_mcp_at(codex_home: &Path) -> Result<CodexMcpStatus, String> {
    let config_path = codex_config_toml_path_at(codex_home);
    if !config_path.exists() {
        return Ok(inspect_codex_mcp_status_at(
            codex_home,
            current_executable_string().as_deref(),
        ));
    }
    if check_ancestors_symlink_or_reparse(codex_home) || check_symlink_or_reparse(&config_path) {
        return Err("CODEX_HOME or config.toml is a symlink or reparse point".to_string());
    }

    let raw = std::fs::read_to_string(&config_path)
        .map_err(|e| format!("Failed to read existing config.toml: {e}"))?;
    let mut doc = raw
        .parse::<Document>()
        .map_err(|e| format!("Existing config.toml is invalid TOML: {e}"))?;

    if let Some(mcp_servers) = doc.get_mut("mcp_servers").and_then(|v| v.as_table_mut()) {
        mcp_servers.remove(CODEX_MCP_SERVER_NAME);
        write_toml_atomic(&config_path, &doc.to_string())?;
    }

    Ok(inspect_codex_mcp_status_at(
        codex_home,
        current_executable_string().as_deref(),
    ))
}

fn write_toml_atomic(target: &Path, content: &str) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| "Invalid config.toml path".to_string())?;
    let tmp = parent.join(format!(
        "config.toml.tmp.{}.{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&tmp, content.as_bytes())
        .map_err(|e| format!("Failed to write temporary config.toml: {e}"))?;
    std::fs::rename(&tmp, target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Failed to atomically replace config.toml: {e}")
    })?;
    Ok(())
}

pub fn get_codex_mcp_status() -> Result<CodexMcpStatus, String> {
    let codex_home = resolve_codex_home()?;
    Ok(inspect_codex_mcp_status_at(
        &codex_home,
        current_executable_string().as_deref(),
    ))
}

pub fn configure_codex_mcp(exe_path: Option<String>) -> Result<CodexMcpStatus, String> {
    let codex_home = resolve_codex_home()?;
    let target_exe = match exe_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => p.to_string(),
        None => current_executable_string()
            .ok_or_else(|| "Could not determine current Poverello executable path".to_string())?,
    };
    configure_codex_mcp_at(&codex_home, &target_exe)
}

pub fn remove_codex_mcp() -> Result<CodexMcpStatus, String> {
    let codex_home = resolve_codex_home()?;
    remove_codex_mcp_at(&codex_home)
}

pub async fn diagnose_codex_mcp_connection_at(codex_home: &Path) -> CodexMcpDiagnostic {
    let status = inspect_codex_mcp_status_at(codex_home, current_executable_string().as_deref());
    let Some(cmd) = status.registered_command.clone() else {
        return CodexMcpDiagnostic {
            stage: "config_missing".to_string(),
            ok: false,
            server_name: None,
            server_version: None,
            tools: Vec::new(),
            missing_required_tools: REQUIRED_PLAN_LIFECYCLE_TOOLS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            error: status.error.or_else(|| {
                Some("Poverello MCP server is not registered in CODEX_HOME/config.toml".to_string())
            }),
        };
    };
    if !Path::new(&cmd).is_file() {
        return CodexMcpDiagnostic {
            stage: "config_missing".to_string(),
            ok: false,
            server_name: None,
            server_version: None,
            tools: Vec::new(),
            missing_required_tools: REQUIRED_PLAN_LIFECYCLE_TOOLS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            error: Some(format!("Registered MCP executable not found: '{cmd}'")),
        };
    }

    let args = status
        .registered_args
        .unwrap_or_else(|| vec!["--mcp-server".to_string()]);
    diagnose_mcp_binary(&cmd, &args).await
}

pub async fn diagnose_mcp_binary(cmd: &str, args: &[String]) -> CodexMcpDiagnostic {
    use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
    use rmcp::ServiceExt;

    let transport = match TokioChildProcess::new(tokio::process::Command::new(cmd).configure(|c| {
        c.args(args);
    })) {
        Ok(t) => t,
        Err(e) => {
            return CodexMcpDiagnostic {
                stage: "server_launch_failed".to_string(),
                ok: false,
                server_name: None,
                server_version: None,
                tools: Vec::new(),
                missing_required_tools: REQUIRED_PLAN_LIFECYCLE_TOOLS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                error: Some(format!("Failed to spawn MCP server: {e}")),
            };
        }
    };

    let client = match ().serve(transport).await {
        Ok(c) => c,
        Err(e) => {
            return CodexMcpDiagnostic {
                stage: "initialize_failed".to_string(),
                ok: false,
                server_name: None,
                server_version: None,
                tools: Vec::new(),
                missing_required_tools: REQUIRED_PLAN_LIFECYCLE_TOOLS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                error: Some(format!("MCP initialize failed: {e}")),
            };
        }
    };

    let (server_name, server_version) = client
        .peer_info()
        .and_then(|info| {
            info.server_info
                .as_ref()
                .map(|s| (Some(s.name.clone()), Some(s.version.clone())))
        })
        .unwrap_or((None, None));

    let list_res = client.list_all_tools().await;
    let _ = client.cancel().await;

    let tools: Vec<String> = match list_res {
        Ok(list) => list.into_iter().map(|t| t.name.to_string()).collect(),
        Err(e) => {
            return CodexMcpDiagnostic {
                stage: "tools_list_failed".to_string(),
                ok: false,
                server_name,
                server_version,
                tools: Vec::new(),
                missing_required_tools: REQUIRED_PLAN_LIFECYCLE_TOOLS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                error: Some(format!("MCP tools/list failed: {e}")),
            };
        }
    };

    let missing: Vec<String> = REQUIRED_PLAN_LIFECYCLE_TOOLS
        .iter()
        .filter(|req| !tools.iter().any(|t| t == *req))
        .map(|s| (*s).to_string())
        .collect();

    if !missing.is_empty() {
        return CodexMcpDiagnostic {
            stage: "tools_missing".to_string(),
            ok: false,
            server_name,
            server_version,
            tools,
            missing_required_tools: missing.clone(),
            error: Some(format!(
                "MCP server is missing required plan lifecycle tools: {}",
                missing.join(", ")
            )),
        };
    }

    CodexMcpDiagnostic {
        stage: "ok".to_string(),
        ok: true,
        server_name,
        server_version,
        tools,
        missing_required_tools: Vec::new(),
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_codex_mcp_config_additive_registration_preserves_existing_toml() {
        let dir = tempfile::tempdir().unwrap();
        let codex_home = dir.path().join("codex-home");
        std::fs::create_dir_all(&codex_home).unwrap();
        let fake_exe = dir.path().join("poverello.exe");
        std::fs::write(&fake_exe, b"binary").unwrap();

        let initial_toml = r#"# User comment preserved
model = "gpt-6-luna"

[mcp_servers.other_tool]
command = "other.exe"
args = ["--stdio"]

[plugins."chrome@openai-bundled"]
enabled = true
"#;
        std::fs::write(codex_home.join("config.toml"), initial_toml).unwrap();

        let before = inspect_codex_mcp_status_at(&codex_home, Some(&fake_exe.to_string_lossy()));
        assert_eq!(before.status, "missing");

        let configured =
            configure_codex_mcp_at(&codex_home, &fake_exe.to_string_lossy()).unwrap();
        assert_eq!(configured.status, "configured");
        assert_eq!(
            configured.registered_args,
            Some(vec!["--mcp-server".to_string()])
        );

        let saved = std::fs::read_to_string(codex_home.join("config.toml")).unwrap();
        assert!(saved.contains("# User comment preserved"));
        assert!(saved.contains("[mcp_servers.other_tool]"));
        assert!(saved.contains("[mcp_servers.poverello]"));
        assert!(saved.contains("[plugins.\"chrome@openai-bundled\"]"));

        let removed = remove_codex_mcp_at(&codex_home).unwrap();
        assert_eq!(removed.status, "missing");
        let after_remove = std::fs::read_to_string(codex_home.join("config.toml")).unwrap();
        assert!(after_remove.contains("[mcp_servers.other_tool]"));
        assert!(!after_remove.contains("[mcp_servers.poverello]"));
    }

    #[test]
    fn test_codex_mcp_config_invalid_toml_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let codex_home = dir.path().join("codex-home");
        std::fs::create_dir_all(&codex_home).unwrap();
        let fake_exe = dir.path().join("poverello.exe");
        std::fs::write(&fake_exe, b"binary").unwrap();

        std::fs::write(codex_home.join("config.toml"), "not = [valid toml").unwrap();
        let status = inspect_codex_mcp_status_at(&codex_home, Some(&fake_exe.to_string_lossy()));
        assert_eq!(status.status, "error");
        assert!(configure_codex_mcp_at(&codex_home, &fake_exe.to_string_lossy()).is_err());
    }
}
