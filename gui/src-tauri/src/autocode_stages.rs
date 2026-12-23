//! Per-stage Autocode routing, display candidates, execution records,
//! adaptive dispatch evaluation, `agy models` parsing, and coordinated
//! two-file v0.28.9 → v0.29.0 migration.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const STAGE_ROUTING_SCHEMA_VERSION: u32 = 1;
pub const DISPLAY_CANDIDATES_SCHEMA_VERSION: u32 = 1;
pub const DISPLAY_CANDIDATES_FILE_NAME: &str = "autocode-display-candidates.json";
pub const MIGRATION_JOURNAL_FILE_NAME: &str = "migration-journal-v029.json";
pub const REVIEWER_POLICY_V7_SCHEMA_VERSION: u32 = 7;
pub const CODEX_REVIEW_SETTINGS_V6_SCHEMA_VERSION: u32 = 6;

// ---------------------------------------------------------------------------
// Fixed Stage & Executor identifiers (independent of UI order / translations)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageId {
    PlanCreate,
    PlanReview,
    PlanRevise,
    PlanRereview,
    Implement,
    ImplReview,
    ImplRevise,
    ImplRereview,
}

impl StageId {
    pub const ALL: [StageId; 8] = [
        StageId::PlanCreate,
        StageId::PlanReview,
        StageId::PlanRevise,
        StageId::PlanRereview,
        StageId::Implement,
        StageId::ImplReview,
        StageId::ImplRevise,
        StageId::ImplRereview,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlanCreate => "plan_create",
            Self::PlanReview => "plan_review",
            Self::PlanRevise => "plan_revise",
            Self::PlanRereview => "plan_rereview",
            Self::Implement => "implement",
            Self::ImplReview => "impl_review",
            Self::ImplRevise => "impl_revise",
            Self::ImplRereview => "impl_rereview",
        }
    }

    pub fn is_review_stage(self) -> bool {
        matches!(
            self,
            Self::PlanReview | Self::PlanRereview | Self::ImplReview | Self::ImplRereview
        )
    }

    pub fn is_rereview_stage(self) -> bool {
        matches!(self, Self::PlanRereview | Self::ImplRereview)
    }

    pub fn workflow_stages(workflow: &str) -> &'static [StageId] {
        match workflow {
            "pov-plan-only" => &[
                StageId::PlanCreate,
                StageId::PlanReview,
                StageId::PlanRevise,
                StageId::PlanRereview,
            ],
            "pov-build-review" => &[
                StageId::Implement,
                StageId::ImplReview,
                StageId::ImplRevise,
                StageId::ImplRereview,
            ],
            _ => &Self::ALL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutorId {
    AntigravitySession,
    AntigravityCli,
    CodexSession,
    CodexCli,
    DeepseekHarness,
    GeminiCli,
}

impl ExecutorId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AntigravitySession => "antigravity_session",
            Self::AntigravityCli => "antigravity_cli",
            Self::CodexSession => "codex_session",
            Self::CodexCli => "codex_cli",
            Self::DeepseekHarness => "deepseek_harness",
            Self::GeminiCli => "gemini_cli",
        }
    }

    pub fn is_review_only(self) -> bool {
        matches!(self, Self::DeepseekHarness | Self::GeminiCli)
    }

    pub fn can_perform_stage(self, stage: StageId) -> bool {
        if self.is_review_only() {
            stage.is_review_stage()
        } else {
            true
        }
    }

    pub fn execution_path(self) -> ExecutionPath {
        match self {
            Self::AntigravitySession => ExecutionPath::IdeCurrentSession,
            Self::AntigravityCli => ExecutionPath::AgyCliStageSession,
            Self::CodexSession => ExecutionPath::CodexCurrentSession,
            Self::CodexCli => ExecutionPath::CodexCliExec,
            Self::DeepseekHarness => ExecutionPath::DshHeadless,
            Self::GeminiCli => ExecutionPath::GeminiCli,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionPath {
    IdeCurrentSession,
    AgyCliStageSession,
    CodexCurrentSession,
    CodexCliExec,
    DshHeadless,
    GeminiCli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageState {
    Enabled,
    Off,
    Unset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageAssigneeConfig {
    pub executor_id: ExecutorId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageRoutingConfig {
    pub state: StageState,
    #[serde(default)]
    pub assignees: Vec<StageAssigneeConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority_reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherits_from: Option<StageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_valid_assignees: Option<Vec<StageAssigneeConfig>>,
}

impl StageRoutingConfig {
    pub fn off(last_valid: Option<Vec<StageAssigneeConfig>>) -> Self {
        Self {
            state: StageState::Off,
            assignees: Vec::new(),
            adaptive: None,
            priority_reviewer: None,
            inherits_from: None,
            last_valid_assignees: last_valid,
        }
    }

    pub fn unset(is_review: bool) -> Self {
        Self {
            state: StageState::Unset,
            assignees: Vec::new(),
            adaptive: if is_review { Some(false) } else { None },
            priority_reviewer: None,
            inherits_from: None,
            last_valid_assignees: None,
        }
    }

    pub fn enabled(assignees: Vec<StageAssigneeConfig>, is_review: bool) -> Self {
        Self {
            state: StageState::Enabled,
            assignees,
            adaptive: if is_review { Some(false) } else { None },
            priority_reviewer: None,
            inherits_from: None,
            last_valid_assignees: None,
        }
    }

    /// Resolve effective assignees following explicit `inherits_from` if present.
    pub fn resolve_effective_assignees<'a>(
        &'a self,
        all: &'a BTreeMap<StageId, StageRoutingConfig>,
    ) -> &'a [StageAssigneeConfig] {
        if let Some(parent_id) = self.inherits_from {
            if let Some(parent) = all.get(&parent_id) {
                if !parent.assignees.is_empty() {
                    return &parent.assignees;
                }
            }
        }
        &self.assignees
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutocodeSurfaceStageRouting {
    pub schema_version: u32,
    pub stages: BTreeMap<StageId, StageRoutingConfig>,
}

impl AutocodeSurfaceStageRouting {
    pub fn default_for_surface(surface: &str) -> Self {
        let session_exec = if surface == "codex" {
            ExecutorId::CodexSession
        } else {
            ExecutorId::AntigravitySession
        };
        let mut stages = BTreeMap::new();
        for stage in StageId::ALL {
            if stage.is_review_stage() {
                stages.insert(stage, StageRoutingConfig::unset(true));
            } else {
                stages.insert(
                    stage,
                    StageRoutingConfig::enabled(
                        vec![StageAssigneeConfig {
                            executor_id: session_exec,
                            model_id: None,
                            reasoning_effort: None,
                        }],
                        false,
                    ),
                );
            }
        }
        Self {
            schema_version: STAGE_ROUTING_SCHEMA_VERSION,
            stages,
        }
    }

    /// Validate invariants across all 8 stages.
    pub fn validate(&self) -> Result<(), String> {
        for (&stage_id, cfg) in &self.stages {
            if cfg.state == StageState::Enabled {
                if cfg.assignees.is_empty() && cfg.inherits_from.is_none() {
                    return Err(format!(
                        "Stage '{}' is enabled but has no assignees",
                        stage_id.as_str()
                    ));
                }
                for assignee in &cfg.assignees {
                    if !assignee.executor_id.can_perform_stage(stage_id) {
                        return Err(format!(
                            "Executor '{}' is review-only and cannot be assigned to stage '{}'",
                            assignee.executor_id.as_str(),
                            stage_id.as_str()
                        ));
                    }
                    if matches!(
                        assignee.executor_id,
                        ExecutorId::AntigravityCli | ExecutorId::CodexCli
                    ) && assignee
                        .model_id
                        .as_deref()
                        .map(str::trim)
                        .is_none_or(str::is_empty)
                    {
                        return Err(format!(
                            "Stage '{}' using '{}' requires an explicit model_id",
                            stage_id.as_str(),
                            assignee.executor_id.as_str()
                        ));
                    }
                }
                if stage_id.is_review_stage() && cfg.assignees.len() >= 2 {
                    let has_priority = cfg
                        .priority_reviewer
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty());
                    if !has_priority {
                        return Err(format!(
                            "Stage '{}' has multiple reviewers and requires priority_reviewer",
                            stage_id.as_str()
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// Check whether a required stage can be launched (fails closed on `Unset`).
    pub fn check_stage_launchable(&self, stage_id: StageId, required: bool) -> Result<StageLaunchCheck, String> {
        let Some(cfg) = self.stages.get(&stage_id) else {
            return if required {
                Err(format!(
                    "Stage '{}' is unset. Configure it in Autocode before starting.",
                    stage_id.as_str()
                ))
            } else {
                Ok(StageLaunchCheck::SkipOff {
                    reason: "stage_missing".to_string(),
                })
            };
        };
        match cfg.state {
            StageState::Off => Ok(StageLaunchCheck::SkipOff {
                reason: "explicit_off".to_string(),
            }),
            StageState::Unset => {
                if required {
                    Err(format!(
                        "Stage '{}' is unset. Configure an executor/model or explicitly set OFF before starting.",
                        stage_id.as_str()
                    ))
                } else {
                    Ok(StageLaunchCheck::SkipOff {
                        reason: "stage_unset".to_string(),
                    })
                }
            }
            StageState::Enabled => Ok(StageLaunchCheck::Proceed {
                assignees: cfg.resolve_effective_assignees(&self.stages).to_vec(),
                adaptive: cfg.adaptive.unwrap_or(false),
                priority_reviewer: cfg.priority_reviewer.clone(),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageLaunchCheck {
    Proceed {
        assignees: Vec<StageAssigneeConfig>,
        adaptive: bool,
        priority_reviewer: Option<String>,
    },
    SkipOff {
        reason: String,
    },
}

// ---------------------------------------------------------------------------
// Adaptive dispatch evaluation (never triggers an extra LLM call)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdaptiveDispatchOutcome {
    Run { reason: String },
    SkipOff { reason: String },
    SkipNoTarget { reason: String },
    SkipAdaptive { reason: String },
    BlockedConflict { reason: String },
}

pub fn evaluate_review_stage_dispatch(
    cfg: &StageRoutingConfig,
    has_target: bool,
    mandatory_required: bool,
    has_unresolved_blocking: bool,
    agent_skip_reason: Option<&str>,
) -> AdaptiveDispatchOutcome {
    // 1. Explicit OFF always wins; report conflict if mandatory/blocking is set.
    if cfg.state == StageState::Off {
        if mandatory_required || has_unresolved_blocking {
            return AdaptiveDispatchOutcome::BlockedConflict {
                reason: "Stage is explicitly OFF, but a mandatory review or unresolved blocking finding requires verification.".to_string(),
            };
        }
        return AdaptiveDispatchOutcome::SkipOff {
            reason: "explicit_off".to_string(),
        };
    }

    // 2. Unset fails closed at launch layer; here treat conservatively as Run if target exists.
    if !has_target {
        return AdaptiveDispatchOutcome::SkipNoTarget {
            reason: "no_target".to_string(),
        };
    }

    // 3. Adaptive disabled => always run.
    if !cfg.adaptive.unwrap_or(false) {
        return AdaptiveDispatchOutcome::Run {
            reason: "adaptive_disabled".to_string(),
        };
    }

    // 4. Mandatory verification or unresolved blocking findings cannot be skipped.
    if mandatory_required || has_unresolved_blocking {
        return AdaptiveDispatchOutcome::Run {
            reason: "mandatory_or_blocking".to_string(),
        };
    }

    // 5. Only skip when the current working agent supplies a concrete reason;
    //    when inconclusive/None, fail safe to Run.
    if let Some(reason) = agent_skip_reason.map(str::trim).filter(|s| !s.is_empty()) {
        AdaptiveDispatchOutcome::SkipAdaptive {
            reason: reason.to_string(),
        }
    } else {
        AdaptiveDispatchOutcome::Run {
            reason: "adaptive_inconclusive_default_run".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Execution records & history-independent handoff payload
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationStatus {
    Verified,
    Unverified,
    Mismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageOutcome {
    Passed,
    RequestChanges,
    Off,
    NoTarget,
    AdaptiveSkipped,
    Failed,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageExecutionRecord {
    pub run_id: String,
    pub stage_id: StageId,
    pub execution_path: ExecutionPath,
    pub requested_executor: ExecutorId,
    pub requested_model: Option<String>,
    pub requested_effort: Option<String>,
    pub passed_args_model: Option<String>,
    pub passed_args_effort: Option<String>,
    pub observed_model: Option<String>,
    pub observed_effort: Option<String>,
    pub observation_status: ObservationStatus,
    pub outcome: StageOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive_decision_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_plan_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_diff_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_reason: Option<String>,
    pub duration_ms: u64,
    pub timestamp: String,
}

/// Compare requested model/effort with observed values without fabricating verification.
pub fn classify_observation(
    requested_model: Option<&str>,
    requested_effort: Option<&str>,
    observed_model: Option<&str>,
    observed_effort: Option<&str>,
) -> ObservationStatus {
    if observed_model.is_none() && observed_effort.is_none() {
        return ObservationStatus::Unverified;
    }
    if let (Some(req), Some(obs)) = (requested_model, observed_model) {
        if !req.eq_ignore_ascii_case(obs) {
            return ObservationStatus::Mismatch;
        }
    }
    if let (Some(req), Some(obs)) = (requested_effort, observed_effort) {
        if !req.eq_ignore_ascii_case(obs) {
            return ObservationStatus::Mismatch;
        }
    }
    if observed_model.is_some() {
        ObservationStatus::Verified
    } else {
        ObservationStatus::Unverified
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageHandoffPayload {
    pub repo_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    pub plan_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_sha256: Option<String>,
    #[serde(default)]
    pub target_files: Vec<String>,
    #[serde(default)]
    pub completion_criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_summary: Option<String>,
    #[serde(default)]
    pub unresolved_findings: Vec<String>,
}

// ---------------------------------------------------------------------------
// `agy models` parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgyModelEntry {
    pub id: String,
    pub display_name: String,
    pub short_name: String,
    pub effort_suffix: Option<String>,
    pub supports_effort: bool,
}

fn known_effort_suffix(id: &str) -> Option<&'static str> {
    for suffix in ["-xhigh", "-medium", "-high", "-low", "-max", "-none"] {
        if id.ends_with(suffix) {
            return Some(&suffix[1..]);
        }
    }
    None
}

fn derive_agy_short_name(display_name: &str) -> String {
    let mut s = display_name.trim().to_string();
    for prefix in ["Gemini ", "Claude "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
        }
    }
    for effort_tag in [" (Low)", " (Medium)", " (High)", " (XHigh)", " (Max)", " (None)"] {
        if let Some(stripped) = s.strip_suffix(effort_tag) {
            s = stripped.to_string();
            break;
        }
    }
    s.trim().to_string()
}

pub fn parse_agy_models_output(output: &str) -> Vec<AgyModelEntry> {
    let mut entries = Vec::new();
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("Fetching ") {
            continue;
        }
        let Some((id, display)) = line.split_once('\t') else {
            continue;
        };
        let id = id.trim();
        let display = display.trim();
        if id.is_empty() || display.is_empty() {
            continue;
        }
        let effort_suffix = known_effort_suffix(id).map(ToString::to_string);
        let supports_effort = effort_suffix.is_some();
        entries.push(AgyModelEntry {
            id: id.to_string(),
            display_name: display.to_string(),
            short_name: derive_agy_short_name(display),
            effort_suffix,
            supports_effort,
        });
    }
    entries
}

// ---------------------------------------------------------------------------
// Settings: Autocode Display Candidates (dedicated shared file)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutocodeDisplayCandidates {
    pub schema_version: u32,
    #[serde(default)]
    pub enabled_executors: Vec<ExecutorId>,
    #[serde(default)]
    pub models_by_executor: BTreeMap<String, Vec<String>>,
}

impl Default for AutocodeDisplayCandidates {
    fn default() -> Self {
        Self {
            schema_version: DISPLAY_CANDIDATES_SCHEMA_VERSION,
            enabled_executors: vec![
                ExecutorId::AntigravitySession,
                ExecutorId::AntigravityCli,
                ExecutorId::CodexSession,
                ExecutorId::CodexCli,
                ExecutorId::DeepseekHarness,
            ],
            models_by_executor: BTreeMap::new(),
        }
    }
}

pub fn load_autocode_display_candidates_at(path: &Path) -> Result<AutocodeDisplayCandidates, String> {
    if !path.exists() {
        return Ok(AutocodeDisplayCandidates::default());
    }
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Failed to read display candidates {}: {e}", path.display()))?;
    let parsed: AutocodeDisplayCandidates = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid display candidates JSON {}: {e}", path.display()))?;
    Ok(parsed)
}

pub fn save_autocode_display_candidates_at(
    path: &Path,
    candidates: &AutocodeDisplayCandidates,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory {}: {e}", parent.display()))?;
    }
    let serialized = serde_json::to_vec_pretty(candidates)
        .map_err(|e| format!("Failed to serialize display candidates: {e}"))?;
    let tmp = path.with_extension(format!("json.tmp-{}", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, &serialized)
        .map_err(|e| format!("Failed to stage display candidates {}: {e}", tmp.display()))?;
    atomic_replace(&tmp, path)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Coordinated two-file v0.28.9 → v0.29.0 migration with recovery journal
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationJournalFileEntry {
    pub target_path: PathBuf,
    pub backup_path: PathBuf,
    pub staged_path: PathBuf,
    pub original_sha256: String,
    pub new_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationJournalV029 {
    pub migration_id: String,
    pub state: String, // "committing" | "rolled_back"
    pub policy_file: MigrationJournalFileEntry,
    pub codex_settings_file: MigrationJournalFileEntry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationResult {
    Migrated { migration_id: String },
    AlreadyMigrated,
    Recovered { migration_id: String, action: String },
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn atomic_replace(staged: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        if target.exists() {
            let old = target.with_extension(format!("old-{}", uuid::Uuid::new_v4()));
            std::fs::rename(target, &old)
                .map_err(|e| format!("Failed to move existing {} aside: {e}", target.display()))?;
            if let Err(e) = std::fs::rename(staged, target) {
                let _ = std::fs::rename(&old, target);
                return Err(format!("Failed to commit {}: {e}", target.display()));
            }
            let _ = std::fs::remove_file(old);
            return Ok(());
        }
    }
    std::fs::rename(staged, target)
        .map_err(|e| format!("Failed to replace {} with {}: {e}", target.display(), staged.display()))
}

fn build_antigravity_routing_from_v6(
    policy_val: &serde_json::Value,
    codex_val: &serde_json::Value,
) -> AutocodeSurfaceStageRouting {
    let mut routing = AutocodeSurfaceStageRouting::default_for_surface("antigravity");

    // Planner / Reviser from shared workflow_role_assignments.antigravity
    if let Some(ag) = codex_val
        .get("workflow_role_assignments")
        .and_then(|w| w.get("antigravity"))
    {
        if let Some(planner) = ag.get("planner_id").and_then(|v| v.as_str()) {
            let exec = match planner {
                "codex" | "codex_cli" => ExecutorId::CodexCli,
                _ => ExecutorId::AntigravitySession,
            };
            let model_id = if exec == ExecutorId::CodexCli {
                policy_val
                    .get("codex")
                    .and_then(|c| c.get("model"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
            } else {
                None
            };
            routing.stages.insert(
                StageId::PlanCreate,
                StageRoutingConfig::enabled(
                    vec![StageAssigneeConfig {
                        executor_id: exec,
                        model_id,
                        reasoning_effort: None,
                    }],
                    false,
                ),
            );
        }
        if let Some(reviser) = ag.get("reviser_id").and_then(|v| v.as_str()) {
            let exec = match reviser {
                "codex" | "codex_cli" => ExecutorId::CodexCli,
                _ => ExecutorId::AntigravitySession,
            };
            let assignee = StageAssigneeConfig {
                executor_id: exec,
                model_id: if exec == ExecutorId::CodexCli {
                    policy_val
                        .get("codex")
                        .and_then(|c| c.get("model"))
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string)
                } else {
                    None
                },
                reasoning_effort: None,
            };
            routing
                .stages
                .insert(StageId::PlanRevise, StageRoutingConfig::enabled(vec![assignee.clone()], false));
            routing
                .stages
                .insert(StageId::ImplRevise, StageRoutingConfig::enabled(vec![assignee], false));
        }
    }

    let codex_model = policy_val
        .get("codex")
        .and_then(|c| c.get("model"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let codex_effort = policy_val
        .get("codex")
        .and_then(|c| c.get("reasoning_effort"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let deepseek_model = policy_val
        .get("deepseek")
        .and_then(|d| d.get("model"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let deepseek_effort = policy_val
        .get("deepseek")
        .and_then(|d| d.get("reasoning_effort"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    let map_reviewers = |arr: &[serde_json::Value]| -> Vec<StageAssigneeConfig> {
        let mut out = Vec::new();
        for item in arr {
            match item.as_str() {
                Some("codex") => out.push(StageAssigneeConfig {
                    executor_id: ExecutorId::CodexCli,
                    model_id: codex_model.clone(),
                    reasoning_effort: codex_effort.clone(),
                }),
                Some("deepseek") => out.push(StageAssigneeConfig {
                    executor_id: ExecutorId::DeepseekHarness,
                    model_id: deepseek_model.clone(),
                    reasoning_effort: deepseek_effort.clone(),
                }),
                Some("antigravity") => out.push(StageAssigneeConfig {
                    executor_id: ExecutorId::AntigravitySession,
                    model_id: None,
                    reasoning_effort: None,
                }),
                _ => {}
            }
        }
        out
    };

    let build_priority = policy_val
        .get("build_priority_reviewer")
        .or_else(|| policy_val.get("priority_reviewer"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    let impl_assignees = policy_val
        .get("build_reviewers")
        .and_then(|v| v.as_array())
        .map(|a| map_reviewers(a))
        .unwrap_or_default();

    if !impl_assignees.is_empty() {
        let mut impl_cfg = StageRoutingConfig::enabled(impl_assignees.clone(), true);
        impl_cfg.priority_reviewer = build_priority.clone();
        routing.stages.insert(StageId::ImplReview, impl_cfg.clone());
        // Legacy re-reviewed using the same effective reviewers.
        routing.stages.insert(StageId::ImplRereview, impl_cfg);
    }

    let plan_reviewers_opt = policy_val.get("plan_reviewers").and_then(|v| v.as_array());
    let plan_priority = policy_val
        .get("plan_priority_reviewer")
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
        .or(build_priority);

    if let Some(arr) = plan_reviewers_opt {
        let plan_assignees = map_reviewers(arr);
        if !plan_assignees.is_empty() {
            let mut plan_cfg = StageRoutingConfig::enabled(plan_assignees, true);
            plan_cfg.priority_reviewer = plan_priority;
            routing.stages.insert(StageId::PlanReview, plan_cfg.clone());
            routing.stages.insert(StageId::PlanRereview, plan_cfg);
        }
    } else if !impl_assignees.is_empty() {
        let mut inherited = StageRoutingConfig::enabled(Vec::new(), true);
        inherited.inherits_from = Some(StageId::ImplReview);
        inherited.priority_reviewer = plan_priority;
        routing.stages.insert(StageId::PlanReview, inherited.clone());
        routing.stages.insert(StageId::PlanRereview, inherited);
    }

    routing
}

fn build_codex_routing_from_v5(codex_val: &serde_json::Value) -> AutocodeSurfaceStageRouting {
    let mut routing = AutocodeSurfaceStageRouting::default_for_surface("codex");
    let codex_model = codex_val
        .get("codex")
        .and_then(|c| c.get("model"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let codex_effort = codex_val
        .get("codex")
        .and_then(|c| c.get("reasoning_effort"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let deepseek_model = codex_val
        .get("deepseek")
        .and_then(|d| d.get("model"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let deepseek_effort = codex_val
        .get("deepseek")
        .and_then(|d| d.get("reasoning_effort"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    let reviewers = codex_val
        .get("build_reviewers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut assignees = Vec::new();
    for item in &reviewers {
        match item.as_str() {
            Some("codex") => {
                if let Some(ref model) = codex_model {
                    assignees.push(StageAssigneeConfig {
                        executor_id: ExecutorId::CodexCli,
                        model_id: Some(model.clone()),
                        reasoning_effort: codex_effort.clone(),
                    });
                } else {
                    // In v0.28.9 Codex Autocode, "codex" without a separate CLI model
                    // represents the current Codex session rather than an external CLI model.
                    assignees.push(StageAssigneeConfig {
                        executor_id: ExecutorId::CodexSession,
                        model_id: None,
                        reasoning_effort: None,
                    });
                }
            }
            Some("deepseek") => assignees.push(StageAssigneeConfig {
                executor_id: ExecutorId::DeepseekHarness,
                model_id: deepseek_model.clone(),
                reasoning_effort: deepseek_effort.clone(),
            }),
            _ => {}
        }
    }

    let priority = codex_val
        .get("priority_reviewer")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    if !assignees.is_empty() {
        let mut cfg = StageRoutingConfig::enabled(assignees, true);
        cfg.priority_reviewer = priority;
        routing.stages.insert(StageId::ImplReview, cfg.clone());
        routing.stages.insert(StageId::ImplRereview, cfg.clone());
        let mut inherited = StageRoutingConfig::enabled(Vec::new(), true);
        inherited.inherits_from = Some(StageId::ImplReview);
        inherited.priority_reviewer = cfg.priority_reviewer;
        routing.stages.insert(StageId::PlanReview, inherited.clone());
        routing.stages.insert(StageId::PlanRereview, inherited);
    }

    routing
}

/// Coordinate migration of `pov-reviewer-policy.json` (v6 -> v7) and
/// `pov-review-settings.json` (v5 -> v6) using backups, staged files,
/// a recovery journal, and automatic rollback if committing the second file fails.
pub fn migrate_v028_to_v029_coordinated(
    policy_path: &Path,
    codex_settings_path: &Path,
    journal_path: &Path,
    backup_root: &Path,
) -> Result<MigrationResult, String> {
    migrate_v028_to_v029_coordinated_with_hook(
        policy_path,
        codex_settings_path,
        journal_path,
        backup_root,
        false,
    )
}

pub fn migrate_v028_to_v029_coordinated_with_hook(
    policy_path: &Path,
    codex_settings_path: &Path,
    journal_path: &Path,
    backup_root: &Path,
    fail_second_commit_for_test: bool,
) -> Result<MigrationResult, String> {
    if journal_path.exists() {
        return recover_incomplete_v029_migration(journal_path);
    }
    if !policy_path.exists() || !codex_settings_path.exists() {
        return Ok(MigrationResult::AlreadyMigrated);
    }

    let policy_bytes = std::fs::read(policy_path)
        .map_err(|e| format!("Cannot read policy {}: {e}", policy_path.display()))?;
    let codex_bytes = std::fs::read(codex_settings_path)
        .map_err(|e| format!("Cannot read codex settings {}: {e}", codex_settings_path.display()))?;

    let mut policy_val: serde_json::Value = serde_json::from_slice(&policy_bytes)
        .map_err(|e| format!("Invalid policy JSON {}: {e}", policy_path.display()))?;
    let mut codex_val: serde_json::Value = serde_json::from_slice(&codex_bytes)
        .map_err(|e| format!("Invalid codex settings JSON {}: {e}", codex_settings_path.display()))?;

    let policy_ver = policy_val
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let codex_ver = codex_val
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    if policy_ver >= REVIEWER_POLICY_V7_SCHEMA_VERSION as u64
        && codex_ver >= CODEX_REVIEW_SETTINGS_V6_SCHEMA_VERSION as u64
        && policy_val.get("stage_routing").is_some()
        && codex_val.get("stage_routing").is_some()
    {
        return Ok(MigrationResult::AlreadyMigrated);
    }

    let ag_routing = build_antigravity_routing_from_v6(&policy_val, &codex_val);
    let cx_routing = build_codex_routing_from_v5(&codex_val);
    ag_routing.validate()?;
    cx_routing.validate()?;

    policy_val
        .as_object_mut()
        .ok_or_else(|| "Policy root must be JSON object".to_string())?
        .insert(
            "schema_version".into(),
            serde_json::json!(REVIEWER_POLICY_V7_SCHEMA_VERSION),
        );
    policy_val
        .as_object_mut()
        .unwrap()
        .insert("stage_routing".into(), serde_json::to_value(&ag_routing).map_err(|e| e.to_string())?);

    codex_val
        .as_object_mut()
        .ok_or_else(|| "Codex settings root must be JSON object".to_string())?
        .insert(
            "schema_version".into(),
            serde_json::json!(CODEX_REVIEW_SETTINGS_V6_SCHEMA_VERSION),
        );
    codex_val
        .as_object_mut()
        .unwrap()
        .insert("stage_routing".into(), serde_json::to_value(&cx_routing).map_err(|e| e.to_string())?);

    let new_policy_bytes =
        serde_json::to_vec_pretty(&policy_val).map_err(|e| format!("Serialize policy failed: {e}"))?;
    let new_codex_bytes =
        serde_json::to_vec_pretty(&codex_val).map_err(|e| format!("Serialize codex settings failed: {e}"))?;

    let migration_id = uuid::Uuid::new_v4().to_string();
    let backup_dir = backup_root.join("v0.29.0-migration").join(&migration_id);
    std::fs::create_dir_all(&backup_dir)
        .map_err(|e| format!("Cannot create backup dir {}: {e}", backup_dir.display()))?;

    let policy_backup = backup_dir.join("pov-reviewer-policy.json");
    let codex_backup = backup_dir.join("pov-review-settings.json");
    std::fs::write(&policy_backup, &policy_bytes).map_err(|e| e.to_string())?;
    std::fs::write(&codex_backup, &codex_bytes).map_err(|e| e.to_string())?;

    let orig_policy_hash = sha256_hex(&policy_bytes);
    let orig_codex_hash = sha256_hex(&codex_bytes);
    if sha256_hex(&std::fs::read(&policy_backup).map_err(|e| e.to_string())?) != orig_policy_hash
        || sha256_hex(&std::fs::read(&codex_backup).map_err(|e| e.to_string())?) != orig_codex_hash
    {
        return Err("Backup SHA-256 verification failed; aborting migration before any write.".to_string());
    }

    let policy_staged = policy_path.with_extension(format!("v029-staged-{migration_id}"));
    let codex_staged = codex_settings_path.with_extension(format!("v029-staged-{migration_id}"));
    std::fs::write(&policy_staged, &new_policy_bytes).map_err(|e| e.to_string())?;
    std::fs::write(&codex_staged, &new_codex_bytes).map_err(|e| e.to_string())?;

    let new_policy_hash = sha256_hex(&new_policy_bytes);
    let new_codex_hash = sha256_hex(&new_codex_bytes);
    if sha256_hex(&std::fs::read(&policy_staged).map_err(|e| e.to_string())?) != new_policy_hash
        || sha256_hex(&std::fs::read(&codex_staged).map_err(|e| e.to_string())?) != new_codex_hash
    {
        let _ = std::fs::remove_file(&policy_staged);
        let _ = std::fs::remove_file(&codex_staged);
        return Err("Staged file SHA-256 verification failed; originals preserved.".to_string());
    }

    if let Some(jparent) = journal_path.parent() {
        std::fs::create_dir_all(jparent).map_err(|e| e.to_string())?;
    }
    let journal = MigrationJournalV029 {
        migration_id: migration_id.clone(),
        state: "committing".to_string(),
        policy_file: MigrationJournalFileEntry {
            target_path: policy_path.to_path_buf(),
            backup_path: policy_backup.clone(),
            staged_path: policy_staged.clone(),
            original_sha256: orig_policy_hash.clone(),
            new_sha256: new_policy_hash.clone(),
        },
        codex_settings_file: MigrationJournalFileEntry {
            target_path: codex_settings_path.to_path_buf(),
            backup_path: codex_backup.clone(),
            staged_path: codex_staged.clone(),
            original_sha256: orig_codex_hash.clone(),
            new_sha256: new_codex_hash.clone(),
        },
    };
    let journal_tmp = journal_path.with_extension(format!("json.tmp-{migration_id}"));
    std::fs::write(&journal_tmp, serde_json::to_vec_pretty(&journal).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    atomic_replace(&journal_tmp, journal_path)?;

    // Phase C: coordinated commit with rollback on second-file failure.
    if let Err(err) = atomic_replace(&policy_staged, policy_path) {
        let _ = std::fs::remove_file(&policy_staged);
        let _ = std::fs::remove_file(&codex_staged);
        let _ = std::fs::remove_file(journal_path);
        return Err(format!("Failed committing policy file: {err}"));
    }

    let second_commit_res = if fail_second_commit_for_test {
        Err("Injected second-file commit failure".to_string())
    } else {
        atomic_replace(&codex_staged, codex_settings_path)
    };

    if let Err(err) = second_commit_res {
        // Roll back first file from verified backup.
        let backup_data = std::fs::read(&policy_backup).map_err(|e| e.to_string())?;
        let rollback_tmp = policy_path.with_extension(format!("v029-rollback-{migration_id}"));
        std::fs::write(&rollback_tmp, &backup_data).map_err(|e| e.to_string())?;
        atomic_replace(&rollback_tmp, policy_path)?;
        let _ = std::fs::remove_file(&codex_staged);
        let _ = std::fs::remove_file(journal_path);
        return Err(format!(
            "Second-file commit failed ({err}); rolled back policy file to original backup."
        ));
    }

    // Verify both committed files before removing journal.
    let committed_policy_hash = sha256_hex(&std::fs::read(policy_path).map_err(|e| e.to_string())?);
    let committed_codex_hash =
        sha256_hex(&std::fs::read(codex_settings_path).map_err(|e| e.to_string())?);
    if committed_policy_hash != new_policy_hash || committed_codex_hash != new_codex_hash {
        return Err("Committed files failed post-commit SHA-256 verification; journal retained for recovery.".to_string());
    }

    let _ = std::fs::remove_file(journal_path);
    Ok(MigrationResult::Migrated { migration_id })
}

/// Recover an interrupted v0.29.0 migration using `migration-journal-v029.json`.
pub fn recover_incomplete_v029_migration(journal_path: &Path) -> Result<MigrationResult, String> {
    let bytes = std::fs::read(journal_path)
        .map_err(|e| format!("Cannot read migration journal {}: {e}", journal_path.display()))?;
    let journal: MigrationJournalV029 = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid migration journal {}: {e}", journal_path.display()))?;

    let p_hash = std::fs::read(&journal.policy_file.target_path)
        .ok()
        .map(|b| sha256_hex(&b));
    let c_hash = std::fs::read(&journal.codex_settings_file.target_path)
        .ok()
        .map(|b| sha256_hex(&b));

    let p_is_new = p_hash.as_deref() == Some(journal.policy_file.new_sha256.as_str());
    let c_is_new = c_hash.as_deref() == Some(journal.codex_settings_file.new_sha256.as_str());

    let action = if p_is_new && c_is_new {
        "already_committed".to_string()
    } else if journal.policy_file.staged_path.exists() && !p_is_new {
        atomic_replace(&journal.policy_file.staged_path, &journal.policy_file.target_path)?;
        if journal.codex_settings_file.staged_path.exists() && !c_is_new {
            atomic_replace(
                &journal.codex_settings_file.staged_path,
                &journal.codex_settings_file.target_path,
            )?;
        }
        "completed_forward".to_string()
    } else if p_is_new && !c_is_new && journal.codex_settings_file.staged_path.exists() {
        atomic_replace(
            &journal.codex_settings_file.staged_path,
            &journal.codex_settings_file.target_path,
        )?;
        "completed_second_file".to_string()
    } else {
        // Safe fallback: roll both files back to verified originals.
        for entry in [&journal.policy_file, &journal.codex_settings_file] {
            if entry.backup_path.exists() {
                let data = std::fs::read(&entry.backup_path).map_err(|e| e.to_string())?;
                let tmp = entry
                    .target_path
                    .with_extension(format!("v029-recover-{}", journal.migration_id));
                std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
                atomic_replace(&tmp, &entry.target_path)?;
            }
            let _ = std::fs::remove_file(&entry.staged_path);
        }
        "rolled_back_both".to_string()
    };

    let _ = std::fs::remove_file(journal_path);
    Ok(MigrationResult::Recovered {
        migration_id: journal.migration_id,
        action,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_models_output_with_short_names_and_effort_flags() {
        let sample = "\
Fetching available models...
gemini-4-neon-high\tGemini Neon (High)
gemini-helium-medium\tGemini Helium (Medium)
gemini-pro-orchestrator-neon\tOrchestrator (Neon)
claude-opus-5-5-high\tClaude Opus 5.5 (High)
";
        let models = parse_agy_models_output(sample);
        assert_eq!(models.len(), 4);
        assert_eq!(models[0].short_name, "Neon");
        assert_eq!(models[0].effort_suffix.as_deref(), Some("high"));
        assert!(models[0].supports_effort);
        assert_eq!(models[1].short_name, "Helium");
        assert_eq!(models[2].short_name, "Orchestrator (Neon)");
        assert!(!models[2].supports_effort);
        assert_eq!(models[3].short_name, "Opus 5.5");
    }

    #[test]
    fn rejects_review_only_executor_on_implement_stage() {
        let mut routing = AutocodeSurfaceStageRouting::default_for_surface("antigravity");
        routing.stages.insert(
            StageId::Implement,
            StageRoutingConfig::enabled(
                vec![StageAssigneeConfig {
                    executor_id: ExecutorId::DeepseekHarness,
                    model_id: Some("deepseek-flash".into()),
                    reasoning_effort: Some("high".into()),
                }],
                false,
            ),
        );
        assert!(routing.validate().is_err());
    }

    #[test]
    fn unset_required_stage_fails_closed() {
        let routing = AutocodeSurfaceStageRouting::default_for_surface("antigravity");
        assert!(routing.check_stage_launchable(StageId::PlanReview, true).is_err());
        assert!(matches!(
            routing.check_stage_launchable(StageId::PlanReview, false).unwrap(),
            StageLaunchCheck::SkipOff { .. }
        ));
    }

    #[test]
    fn adaptive_dispatch_never_skips_when_inconclusive_or_mandatory() {
        let mut cfg = StageRoutingConfig::enabled(vec![], true);
        cfg.adaptive = Some(true);
        assert!(matches!(
            evaluate_review_stage_dispatch(&cfg, true, false, false, None),
            AdaptiveDispatchOutcome::Run { .. }
        ));
        assert!(matches!(
            evaluate_review_stage_dispatch(&cfg, true, true, false, Some("tiny change")),
            AdaptiveDispatchOutcome::Run { .. }
        ));
        assert!(matches!(
            evaluate_review_stage_dispatch(&cfg, true, false, false, Some("docs typo only")),
            AdaptiveDispatchOutcome::SkipAdaptive { .. }
        ));
        let off = StageRoutingConfig::off(None);
        assert!(matches!(
            evaluate_review_stage_dispatch(&off, true, true, false, None),
            AdaptiveDispatchOutcome::BlockedConflict { .. }
        ));
    }

    #[test]
    fn classify_observation_distinguishes_unverified_and_mismatch() {
        assert_eq!(
            classify_observation(Some("gemini-4-neon-high"), Some("high"), None, None),
            ObservationStatus::Unverified
        );
        assert_eq!(
            classify_observation(Some("gpt-6-luna"), Some("high"), Some("gpt-6-luna"), Some("high")),
            ObservationStatus::Verified
        );
        assert_eq!(
            classify_observation(Some("gpt-6-luna"), Some("high"), Some("gpt-6.1-terra"), Some("high")),
            ObservationStatus::Mismatch
        );
    }

    #[test]
    fn coordinated_migration_is_idempotent_and_rolls_back_on_second_file_failure() {
        let dir = tempfile::tempdir().unwrap();
        let policy_path = dir.path().join("pov-reviewer-policy.json");
        let codex_path = dir.path().join("pov-review-settings.json");
        let journal_path = dir.path().join(MIGRATION_JOURNAL_FILE_NAME);
        let backup_root = dir.path().join("backups");

        let v6_policy = serde_json::json!({
            "schema_version": 6,
            "policy": "codex_only",
            "build_reviewers": ["codex"],
            "codex": { "model": "gpt-6-luna", "reasoning_effort": "medium" },
            "custom_preserved_field": "keep_me"
        });
        let v5_codex = serde_json::json!({
            "schema_version": 5,
            "review_mode": "codex_self_only",
            "build_reviewers": ["codex"],
            "priority_reviewer": "codex",
            "codex": { "model": "gpt-6-luna", "reasoning_effort": "high" },
            "workflow_role_assignments": {
                "schema_version": 1,
                "antigravity": { "planner_id": "antigravity", "reviser_id": "antigravity" }
            }
        });
        std::fs::write(&policy_path, serde_json::to_vec_pretty(&v6_policy).unwrap()).unwrap();
        std::fs::write(&codex_path, serde_json::to_vec_pretty(&v5_codex).unwrap()).unwrap();
        let orig_policy_bytes = std::fs::read(&policy_path).unwrap();
        let orig_codex_bytes = std::fs::read(&codex_path).unwrap();

        // 1. Inject second-file failure => policy must be rolled back to original bytes!
        let err = migrate_v028_to_v029_coordinated_with_hook(
            &policy_path,
            &codex_path,
            &journal_path,
            &backup_root,
            true,
        )
        .unwrap_err();
        assert!(err.contains("rolled back"));
        assert_eq!(std::fs::read(&policy_path).unwrap(), orig_policy_bytes);
        assert_eq!(std::fs::read(&codex_path).unwrap(), orig_codex_bytes);
        assert!(!journal_path.exists());

        // 2. Normal migration succeeds.
        let r1 = migrate_v028_to_v029_coordinated(&policy_path, &codex_path, &journal_path, &backup_root).unwrap();
        assert!(matches!(r1, MigrationResult::Migrated { .. }));
        let migrated_policy: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&policy_path).unwrap()).unwrap();
        assert_eq!(migrated_policy["schema_version"], 7);
        assert_eq!(migrated_policy["custom_preserved_field"], "keep_me");
        assert!(migrated_policy["stage_routing"]["stages"]["impl_review"].is_object());

        // 3. Running migration a second time is idempotent.
        let r2 = migrate_v028_to_v029_coordinated(&policy_path, &codex_path, &journal_path, &backup_root).unwrap();
        assert_eq!(r2, MigrationResult::AlreadyMigrated);
    }

    #[test]
    fn startup_recovery_completes_second_file_when_journal_remains() {
        let dir = tempfile::tempdir().unwrap();
        let policy_path = dir.path().join("policy.json");
        let codex_path = dir.path().join("codex.json");
        let policy_backup = dir.path().join("policy.bak");
        let codex_backup = dir.path().join("codex.bak");
        let policy_staged = dir.path().join("policy.staged");
        let codex_staged = dir.path().join("codex.staged");
        let journal_path = dir.path().join(MIGRATION_JOURNAL_FILE_NAME);

        let orig_p = b"{\"schema_version\":6}";
        let new_p = b"{\"schema_version\":7}";
        let orig_c = b"{\"schema_version\":5}";
        let new_c = b"{\"schema_version\":6}";

        std::fs::write(&policy_backup, orig_p).unwrap();
        std::fs::write(&codex_backup, orig_c).unwrap();
        std::fs::write(&policy_path, new_p).unwrap(); // first file already committed
        std::fs::write(&codex_path, orig_c).unwrap(); // second file NOT yet committed
        std::fs::write(&codex_staged, new_c).unwrap();

        let journal = MigrationJournalV029 {
            migration_id: "test-mid".into(),
            state: "committing".into(),
            policy_file: MigrationJournalFileEntry {
                target_path: policy_path.clone(),
                backup_path: policy_backup,
                staged_path: policy_staged,
                original_sha256: sha256_hex(orig_p),
                new_sha256: sha256_hex(new_p),
            },
            codex_settings_file: MigrationJournalFileEntry {
                target_path: codex_path.clone(),
                backup_path: codex_backup,
                staged_path: codex_staged,
                original_sha256: sha256_hex(orig_c),
                new_sha256: sha256_hex(new_c),
            },
        };
        std::fs::write(&journal_path, serde_json::to_vec(&journal).unwrap()).unwrap();

        let res = recover_incomplete_v029_migration(&journal_path).unwrap();
        assert!(matches!(res, MigrationResult::Recovered { action, .. } if action == "completed_second_file"));
        assert_eq!(std::fs::read(&codex_path).unwrap(), new_c);
        assert!(!journal_path.exists());
    }

    #[test]
    fn migrates_v5_codex_review_without_explicit_codex_model_to_codex_session() {
        let dir = tempfile::tempdir().unwrap();
        let policy_path = dir.path().join("pov-reviewer-policy.json");
        let codex_path = dir.path().join("pov-review-settings.json");
        let journal_path = dir.path().join(MIGRATION_JOURNAL_FILE_NAME);
        let backup_root = dir.path().join("backups");

        let v6_policy = serde_json::json!({
            "schema_version": 6,
            "policy": "codex_only",
            "build_reviewers": ["codex"],
            "codex": { "model": "gpt-6-luna", "reasoning_effort": "medium" }
        });
        let v5_codex = serde_json::json!({
            "schema_version": 5,
            "review_mode": "codex_self_only",
            "build_reviewers": ["codex"],
            "priority_reviewer": "codex",
            "workflow_role_assignments": {
                "schema_version": 1,
                "codex": { "planner_id": "codex_session", "reviser_id": "codex_session" },
                "antigravity": { "planner_id": "antigravity", "reviser_id": "antigravity" }
            }
        });
        std::fs::write(&policy_path, serde_json::to_vec_pretty(&v6_policy).unwrap()).unwrap();
        std::fs::write(&codex_path, serde_json::to_vec_pretty(&v5_codex).unwrap()).unwrap();

        let res = migrate_v028_to_v029_coordinated(
            &policy_path,
            &codex_path,
            &journal_path,
            &backup_root,
        )
        .unwrap();
        assert!(matches!(res, MigrationResult::Migrated { .. }));

        let migrated_codex: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&codex_path).unwrap()).unwrap();
        assert_eq!(migrated_codex["schema_version"], 6);
        assert_eq!(
            migrated_codex["stage_routing"]["stages"]["impl_review"]["assignees"][0]["executor_id"],
            "codex_session"
        );
    }

    #[test]
    fn resolve_stage_dispatch_plan_handles_off_unset_and_enabled() {
        let mut routing = AutocodeSurfaceStageRouting::default_for_surface("antigravity");
        routing.stages.insert(StageId::PlanRereview, StageRoutingConfig::off(None));
        routing.stages.insert(
            StageId::PlanCreate,
            StageRoutingConfig::enabled(
                vec![StageAssigneeConfig {
                    executor_id: ExecutorId::AntigravityCli,
                    model_id: Some("gemini-4-neon-high".into()),
                    reasoning_effort: Some("high".into()),
                }],
                false,
            ),
        );

        assert!(matches!(
            resolve_stage_dispatch_plan(&routing, StageId::PlanRereview).unwrap(),
            StageDispatchPlan::SkipOff { .. }
        ));
        assert!(resolve_stage_dispatch_plan(&routing, StageId::PlanReview).is_err());

        match resolve_stage_dispatch_plan(&routing, StageId::PlanCreate).unwrap() {
            StageDispatchPlan::Run { assignees, .. } => {
                assert_eq!(assignees.len(), 1);
                assert_eq!(assignees[0].executor_id, ExecutorId::AntigravityCli);
                assert_eq!(assignees[0].model_id.as_deref(), Some("gemini-4-neon-high"));
                assert!(!assignees[0].read_only_sandbox);
            }
            _ => panic!("expected Run"),
        }
    }

    #[test]
    fn build_codex_stage_args_enforces_read_only_on_review_stages() {
        let args = build_codex_stage_args(StageId::PlanReview, "gpt-6-luna", Some("high"));
        assert!(args.contains(&"--sandbox".to_string()));
        assert!(args.contains(&"read-only".to_string()));
        assert!(args.contains(&"gpt-6-luna".to_string()));
        assert!(args.contains(&"model_reasoning_effort=\"high\"".to_string()));
        assert_eq!(args.last().unwrap(), "-");

        let impl_args = build_codex_stage_args(StageId::Implement, "gpt-6.2-sol", Some("medium"));
        assert!(!impl_args.contains(&"read-only".to_string()));
    }

    #[test]
    fn a01_full_cycle_preset_resolves_neon_luna_helium_luna_without_revisions() {
        let mut routing = AutocodeSurfaceStageRouting::default_for_surface("antigravity");
        routing.stages.insert(
            StageId::PlanCreate,
            StageRoutingConfig::enabled(
                vec![StageAssigneeConfig {
                    executor_id: ExecutorId::AntigravityCli,
                    model_id: Some("gemini-4-neon-high".into()),
                    reasoning_effort: Some("high".into()),
                }],
                false,
            ),
        );
        let mut plan_rev = StageRoutingConfig::enabled(
            vec![StageAssigneeConfig {
                executor_id: ExecutorId::CodexCli,
                model_id: Some("gpt-6-luna".into()),
                reasoning_effort: Some("high".into()),
            }],
            true,
        );
        plan_rev.adaptive = Some(false);
        routing.stages.insert(StageId::PlanReview, plan_rev);
        routing.stages.insert(StageId::PlanRereview, StageRoutingConfig::off(None));
        routing.stages.insert(
            StageId::Implement,
            StageRoutingConfig::enabled(
                vec![StageAssigneeConfig {
                    executor_id: ExecutorId::AntigravityCli,
                    model_id: Some("gemini-helium-medium".into()),
                    reasoning_effort: Some("medium".into()),
                }],
                false,
            ),
        );
        let mut impl_rev = StageRoutingConfig::enabled(
            vec![StageAssigneeConfig {
                executor_id: ExecutorId::CodexCli,
                model_id: Some("gpt-6-luna".into()),
                reasoning_effort: Some("high".into()),
            }],
            true,
        );
        impl_rev.adaptive = Some(false);
        routing.stages.insert(StageId::ImplReview, impl_rev);
        routing.stages.insert(StageId::ImplRereview, StageRoutingConfig::off(None));
        routing.validate().unwrap();

        let p_create = resolve_stage_dispatch_plan(&routing, StageId::PlanCreate).unwrap();
        let p_review = resolve_stage_dispatch_plan(&routing, StageId::PlanReview).unwrap();
        let p_rereview = resolve_stage_dispatch_plan(&routing, StageId::PlanRereview).unwrap();
        let p_impl = resolve_stage_dispatch_plan(&routing, StageId::Implement).unwrap();
        let p_impl_rev = resolve_stage_dispatch_plan(&routing, StageId::ImplReview).unwrap();

        match p_create {
            StageDispatchPlan::Run { assignees, .. } => {
                assert_eq!(assignees[0].model_id.as_deref(), Some("gemini-4-neon-high"));
                assert_eq!(assignees[0].execution_path, ExecutionPath::AgyCliStageSession);
                assert!(!assignees[0].read_only_sandbox);
            }
            _ => panic!("plan_create must run"),
        }
        match p_review {
            StageDispatchPlan::Run { assignees, adaptive, .. } => {
                assert!(!adaptive);
                assert_eq!(assignees[0].model_id.as_deref(), Some("gpt-6-luna"));
                assert_eq!(assignees[0].reasoning_effort.as_deref(), Some("high"));
                assert!(assignees[0].read_only_sandbox);
                let args = build_codex_stage_args(StageId::PlanReview, "gpt-6-luna", Some("high"));
                assert!(args.contains(&"read-only".to_string()));
            }
            _ => panic!("plan_review must run"),
        }
        assert!(matches!(p_rereview, StageDispatchPlan::SkipOff { .. }));
        match p_impl {
            StageDispatchPlan::Run { assignees, .. } => {
                assert_eq!(assignees[0].model_id.as_deref(), Some("gemini-helium-medium"));
                assert_eq!(assignees[0].reasoning_effort.as_deref(), Some("medium"));
            }
            _ => panic!("implement must run"),
        }
        match p_impl_rev {
            StageDispatchPlan::Run { assignees, adaptive, .. } => {
                assert!(!adaptive);
                assert_eq!(assignees[0].model_id.as_deref(), Some("gpt-6-luna"));
                assert!(assignees[0].read_only_sandbox);
            }
            _ => panic!("impl_review must run"),
        }
    }
}

// ---------------------------------------------------------------------------
// Stage dispatch planning, Codex CLI args, recursion guard, diagnostic bridge
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssigneeDispatchCommand {
    pub executor_id: ExecutorId,
    pub execution_path: ExecutionPath,
    pub model_id: Option<String>,
    pub reasoning_effort: Option<String>,
    pub read_only_sandbox: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageDispatchPlan {
    SkipOff { reason: String },
    Run {
        assignees: Vec<AssigneeDispatchCommand>,
        adaptive: bool,
        priority_reviewer: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageDispatchResult {
    pub record: StageExecutionRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_text: Option<String>,
}

/// Reject nested workflow launches to prevent infinite self-recursion.
pub fn check_stage_recursion_guard() -> Result<(), String> {
    if let Ok(raw) = std::env::var("POVERELLO_STAGE_EXECUTION_DEPTH") {
        if let Ok(depth) = raw.trim().parse::<u32>() {
            if depth >= 1 {
                return Err(format!(
                    "Recursive workflow dispatch blocked (POVERELLO_STAGE_EXECUTION_DEPTH={depth})"
                ));
            }
        }
    }
    Ok(())
}

/// Resolve a pinned stage routing snapshot into concrete dispatch commands.
pub fn resolve_stage_dispatch_plan(
    routing: &AutocodeSurfaceStageRouting,
    stage_id: StageId,
) -> Result<StageDispatchPlan, String> {
    match routing.check_stage_launchable(stage_id, true)? {
        StageLaunchCheck::SkipOff { reason } => Ok(StageDispatchPlan::SkipOff { reason }),
        StageLaunchCheck::Proceed {
            assignees,
            adaptive,
            priority_reviewer,
        } => {
            let is_review = stage_id.is_review_stage();
            let cmds = assignees
                .into_iter()
                .map(|a| AssigneeDispatchCommand {
                    execution_path: a.executor_id.execution_path(),
                    executor_id: a.executor_id,
                    model_id: a.model_id,
                    reasoning_effort: a.reasoning_effort,
                    read_only_sandbox: is_review,
                })
                .collect();
            Ok(StageDispatchPlan::Run {
                assignees: cmds,
                adaptive,
                priority_reviewer,
            })
        }
    }
}

/// Build the exact `codex exec` argument vector for a stage row.
pub fn build_codex_stage_args(
    stage_id: StageId,
    model_id: &str,
    reasoning_effort: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["exec".to_string()];
    if stage_id.is_review_stage() {
        args.push("--sandbox".to_string());
        args.push("read-only".to_string());
    }
    args.push("--model".to_string());
    args.push(model_id.to_string());
    if let Some(effort) = reasoning_effort.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("-c".to_string());
        args.push(format!("model_reasoning_effort=\"{effort}\""));
    }
    args.push("-".to_string());
    args
}

/// Record a redacted stage execution record into `reviewer-diagnostics.jsonl`.
pub fn record_stage_diagnostic_event(
    dir: &Path,
    record: &StageExecutionRecord,
) -> Result<(), String> {
    let mut ev = crate::reviewer_diagnostics::ReviewerDiagnosticEvent::new(
        record.requested_executor.as_str(),
        record.requested_model.as_deref(),
        record.requested_effort.as_deref(),
    );
    ev.run_id = record.run_id.clone();
    ev.timestamp = record.timestamp.clone();
    ev.stage_id = Some(record.stage_id.as_str().to_string());
    ev.execution_path = Some(format!("{:?}", record.execution_path));
    ev.observed_model = record.observed_model.clone();
    ev.observed_effort = record.observed_effort.clone();
    ev.observation_status = Some(format!("{:?}", record.observation_status));
    ev.adaptive_decision_reason = record.adaptive_decision_reason.clone();
    ev.target_plan_sha256 = record.target_plan_sha256.clone();
    ev.target_diff_sha256 = record.target_diff_sha256.clone();
    ev.verdict = Some(format!("{:?}", record.outcome));
    ev.error_category = record.error_reason.clone();
    ev.duration_ms = record.duration_ms;
    ev.external_dispatch_occurred = !matches!(record.outcome, StageOutcome::Off | StageOutcome::AdaptiveSkipped | StageOutcome::NoTarget);
    crate::reviewer_diagnostics::append_diagnostic_event_at(dir, &ev)
}
