//! Dedicated Antigravity CLI (`agy`) stage runner adapter.
//!
//! Launches a per-stage `agy` process with explicit `--model` (and `--effort`
//! only when supported), `--mode plan` for plan creation (without
//! `--disable-slash-commands`, per observed `agy 1.5.29` behavior), and
//! `--output-format json`. Never fabricates observed model/effort values when
//! `agy` JSON output omits them.

use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio_util::sync::CancellationToken;

use super::super::process_runner::{ProcessRunner, CLI_AGENT_SAFETY_TIMEOUT};
use crate::autocode_stages::{
    classify_observation, ExecutionPath, ExecutorId, ObservationStatus, StageExecutionRecord,
    StageId, StageOutcome,
};

pub const ENV_STAGE_DEPTH: &str = "POVERELLO_STAGE_EXECUTION_DEPTH";
pub const ENV_ACTIVE_RUN_ID: &str = "POVERELLO_ACTIVE_RUN_ID";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AntigravityCliStageRequest {
    pub run_id: String,
    pub stage_id: StageId,
    pub model_id: String,
    pub reasoning_effort: Option<String>,
    pub prompt: String,
    pub working_dir: String,
    pub read_only_sandbox: bool,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AntigravityCliJsonResponse {
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub response: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

/// Build the exact `agy` argument vector for a stage invocation.
/// Note: Observed on `agy 1.5.29` that `-p=<prompt>` avoids `-p` consuming a
/// subsequent flag, and `--mode plan` MUST NOT be combined with
/// `--disable-slash-commands`.
pub fn build_agy_stage_args(req: &AntigravityCliStageRequest) -> Vec<String> {
    let mut args = vec![
        "--output-format".to_string(),
        "json".to_string(),
        "--model".to_string(),
        req.model_id.clone(),
    ];

    if let Some(ref effort) = req.reasoning_effort {
        let trimmed = effort.trim();
        if !trimmed.is_empty() {
            args.push("--effort".to_string());
            args.push(trimmed.to_string());
        }
    }

    if req.stage_id == StageId::PlanCreate {
        args.push("--mode".to_string());
        args.push("plan".to_string());
    } else {
        args.push("--disable-slash-commands".to_string());
    }

    if req.read_only_sandbox {
        args.push("--sandbox".to_string());
    }

    if let Some(secs) = req.timeout_secs {
        args.push("--print-timeout".to_string());
        args.push(format!("{secs}s"));
    }

    args.push(format!("-p={}", req.prompt));
    args
}

/// Parse Codex CLI `codex exec` banner output to extract observed model and reasoning effort.
pub fn parse_codex_exec_observed_banner(output: &str) -> (Option<String>, Option<String>) {
    let mut observed_model = None;
    let mut observed_effort = None;
    for line in output.lines().take(60) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("model:") {
            let v = rest.trim();
            if !v.is_empty() {
                observed_model = Some(v.to_string());
            }
        } else if let Some(rest) = trimmed.strip_prefix("reasoning effort:") {
            let v = rest.trim();
            if !v.is_empty() {
                observed_effort = Some(v.to_string());
            }
        }
    }
    (observed_model, observed_effort)
}

pub async fn run_antigravity_cli_stage(
    executable: &str,
    req: &AntigravityCliStageRequest,
    cancel_token: Option<&CancellationToken>,
) -> (Result<AntigravityCliJsonResponse, String>, StageExecutionRecord) {
    let args = build_agy_stage_args(req);
    let runner = ProcessRunner::new();
    let work_dir = Path::new(&req.working_dir);
    let timeout = req
        .timeout_secs
        .map(std::time::Duration::from_secs)
        .unwrap_or(CLI_AGENT_SAFETY_TIMEOUT);

    let run_res = runner
        .run_with_stdin(executable, &args, Some(work_dir), None, timeout, cancel_token)
        .await;

    let now = chrono::Utc::now().to_rfc3339();
    match run_res {
        Ok(result) if !result.cancelled && !result.timed_out && result.exit_code == Some(0) => {
            let parsed: Result<AntigravityCliJsonResponse, _> =
                serde_json::from_str(result.stdout.text.trim());
            match parsed {
                Ok(resp) => {
                    let obs_status = classify_observation(
                        Some(&req.model_id),
                        req.reasoning_effort.as_deref(),
                        resp.model.as_deref(),
                        resp.reasoning_effort.as_deref(),
                    );
                    let outcome = if obs_status == ObservationStatus::Mismatch {
                        StageOutcome::Failed
                    } else if resp.status.as_deref() == Some("SUCCESS") {
                        StageOutcome::Passed
                    } else {
                        StageOutcome::Failed
                    };
                    let err_reason = if obs_status == ObservationStatus::Mismatch {
                        Some("Observed model/effort mismatched requested configuration".to_string())
                    } else {
                        None
                    };
                    let record = StageExecutionRecord {
                        run_id: req.run_id.clone(),
                        stage_id: req.stage_id,
                        execution_path: ExecutionPath::AgyCliStageSession,
                        requested_executor: ExecutorId::AntigravityCli,
                        requested_model: Some(req.model_id.clone()),
                        requested_effort: req.reasoning_effort.clone(),
                        passed_args_model: Some(req.model_id.clone()),
                        passed_args_effort: req.reasoning_effort.clone(),
                        observed_model: resp.model.clone(),
                        observed_effort: resp.reasoning_effort.clone(),
                        observation_status: obs_status,
                        outcome,
                        adaptive_decision_reason: None,
                        target_plan_sha256: None,
                        target_diff_sha256: None,
                        error_reason: err_reason.clone(),
                        duration_ms: result.duration_ms,
                        timestamp: now,
                    };
                    if let Some(reason) = err_reason {
                        (Err(reason), record)
                    } else {
                        (Ok(resp), record)
                    }
                }
                Err(e) => {
                    let msg = format!("Failed to parse agy JSON output: {e}");
                    let record = StageExecutionRecord {
                        run_id: req.run_id.clone(),
                        stage_id: req.stage_id,
                        execution_path: ExecutionPath::AgyCliStageSession,
                        requested_executor: ExecutorId::AntigravityCli,
                        requested_model: Some(req.model_id.clone()),
                        requested_effort: req.reasoning_effort.clone(),
                        passed_args_model: Some(req.model_id.clone()),
                        passed_args_effort: req.reasoning_effort.clone(),
                        observed_model: None,
                        observed_effort: None,
                        observation_status: ObservationStatus::Unverified,
                        outcome: StageOutcome::Failed,
                        adaptive_decision_reason: None,
                        target_plan_sha256: None,
                        target_diff_sha256: None,
                        error_reason: Some(msg.clone()),
                        duration_ms: result.duration_ms,
                        timestamp: now,
                    };
                    (Err(msg), record)
                }
            }
        }
        Ok(result) => {
            let reason = if result.cancelled {
                "Antigravity CLI stage cancelled".to_string()
            } else if result.timed_out {
                "Antigravity CLI stage timed out".to_string()
            } else {
                format!("Antigravity CLI exited with code {:?}", result.exit_code)
            };
            let record = StageExecutionRecord {
                run_id: req.run_id.clone(),
                stage_id: req.stage_id,
                execution_path: ExecutionPath::AgyCliStageSession,
                requested_executor: ExecutorId::AntigravityCli,
                requested_model: Some(req.model_id.clone()),
                requested_effort: req.reasoning_effort.clone(),
                passed_args_model: Some(req.model_id.clone()),
                passed_args_effort: req.reasoning_effort.clone(),
                observed_model: None,
                observed_effort: None,
                observation_status: ObservationStatus::Unverified,
                outcome: StageOutcome::Failed,
                adaptive_decision_reason: None,
                target_plan_sha256: None,
                target_diff_sha256: None,
                error_reason: Some(reason.clone()),
                duration_ms: result.duration_ms,
                timestamp: now,
            };
            (Err(reason), record)
        }
        Err(e) => {
            let record = StageExecutionRecord {
                run_id: req.run_id.clone(),
                stage_id: req.stage_id,
                execution_path: ExecutionPath::AgyCliStageSession,
                requested_executor: ExecutorId::AntigravityCli,
                requested_model: Some(req.model_id.clone()),
                requested_effort: req.reasoning_effort.clone(),
                passed_args_model: Some(req.model_id.clone()),
                passed_args_effort: req.reasoning_effort.clone(),
                observed_model: None,
                observed_effort: None,
                observation_status: ObservationStatus::Unverified,
                outcome: StageOutcome::Failed,
                adaptive_decision_reason: None,
                target_plan_sha256: None,
                target_diff_sha256: None,
                error_reason: Some(e.clone()),
                duration_ms: 0,
                timestamp: now,
            };
            (Err(e), record)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_mode_omits_disable_slash_commands_and_attaches_prompt() {
        let req = AntigravityCliStageRequest {
            run_id: "r1".into(),
            stage_id: StageId::PlanCreate,
            model_id: "gemini-4-neon-high".into(),
            reasoning_effort: None,
            prompt: "create plan".into(),
            working_dir: ".".into(),
            read_only_sandbox: false,
            timeout_secs: Some(60),
        };
        let args = build_agy_stage_args(&req);
        assert!(args.contains(&"--mode".to_string()));
        assert!(args.contains(&"plan".to_string()));
        assert!(!args.contains(&"--disable-slash-commands".to_string()));
        assert_eq!(args.last().unwrap(), "-p=create plan");
    }

    #[test]
    fn implement_stage_passes_effort_and_disables_slash_commands() {
        let req = AntigravityCliStageRequest {
            run_id: "r2".into(),
            stage_id: StageId::Implement,
            model_id: "gemini-helium-medium".into(),
            reasoning_effort: Some("medium".into()),
            prompt: "apply patch".into(),
            working_dir: ".".into(),
            read_only_sandbox: false,
            timeout_secs: None,
        };
        let args = build_agy_stage_args(&req);
        assert!(args.contains(&"--effort".to_string()));
        assert!(args.contains(&"medium".to_string()));
        assert!(args.contains(&"--disable-slash-commands".to_string()));
    }

    #[test]
    fn parses_codex_exec_banner() {
        let banner = "\
OpenAI Codex v0.174.0
--------
workdir: C:\\repo
model: gpt-6-luna
provider: openai
reasoning effort: high
--------
";
        let (m, e) = parse_codex_exec_observed_banner(banner);
        assert_eq!(m.as_deref(), Some("gpt-6-luna"));
        assert_eq!(e.as_deref(), Some("high"));
    }
}
