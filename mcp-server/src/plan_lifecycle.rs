//! Shared plan lifecycle DTOs, backend trait, and session-scoped capability binding
//! for the Poverello MCP server.
//!
//! The `PlanLifecycleBackend` trait decouples `anthro-bridge-mcp-server` from Tauri
//! window/IPC while allowing the Poverello host (`gui/src-tauri`) to inject the exact
//! shared `project_registry`, `plan_manager`, and `codex_review_settings` implementation
//! without duplicating validation, CAS, or pin logic.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use rmcp::schemars;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generates an unguessable 256-bit hex capability token or run identifier using OS-backed RandomState.
pub fn generate_opaque_token(prefix: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix.as_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(TOKEN_COUNTER.fetch_add(1, Ordering::SeqCst).to_le_bytes());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    hasher.update(now.as_nanos().to_le_bytes());
    for _ in 0..4 {
        let mut s = RandomState::new().build_hasher();
        s.write_u64(TOKEN_COUNTER.load(Ordering::Relaxed));
        hasher.update(s.finish().to_le_bytes());
    }
    let digest = format!("{:x}", hasher.finalize());
    if prefix.is_empty() {
        digest
    } else {
        format!("{prefix}_{}", &digest[..32])
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct ResolvedPlanContextDto {
    pub project_id: String,
    pub display_name: String,
    pub surface: String,
    pub repo_root: String,
    pub plan_path: String,
    pub resolved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default, schemars::JsonSchema)]
pub struct RoleAssignmentDto {
    pub planner_id: Option<String>,
    pub reviser_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct PlanFileDetailsDto {
    pub rel_path: String,
    pub abs_path: String,
    pub file_name: String,
    pub title: String,
    pub status: Option<String>,
    pub content: String,
    pub sha256_hash: String,
    pub file_identity: Option<String>,
    pub last_modified_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct PinnedWorkflowTargetDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub repository: String,
    pub surface: String,
    pub slot_id: String,
    pub plan_path: String,
    pub sha256_hash: String,
    pub file_identity: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct StructuredFindingDto {
    pub finding_id: String,
    pub severity: String,
    pub status: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct ExecutionCheckpointDto {
    #[serde(default = "default_checkpoint_version")]
    pub checkpoint_version: u32,
    pub workflow: String,
    pub status: String,
    pub last_completed: String,
    pub next_action: String,
    pub repository: String,
    pub active_plan: String,
    #[serde(default)]
    pub plan_revision: String,
    #[serde(default)]
    pub plan_file_identity: String,
    #[serde(default)]
    pub workflow_run_id: String,
    #[serde(default)]
    pub operation_id: String,
    #[serde(default)]
    pub completed_work: Vec<String>,
    #[serde(default)]
    pub modified_files: Vec<String>,
    #[serde(default)]
    pub validation: Vec<String>,
    #[serde(default)]
    pub reviewer: String,
    #[serde(default)]
    pub review_result: String,
    #[serde(default)]
    pub unresolved_findings: Vec<String>,
    #[serde(default)]
    pub structured_findings: Vec<StructuredFindingDto>,
    #[serde(default)]
    pub pending_work: Vec<String>,
    #[serde(default)]
    pub timestamp: String,
}

fn default_checkpoint_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct AuditTrailEventDto {
    pub phase: String,
    pub role_actor: String,
    pub result: String,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct ResumptionPreflightDto {
    pub is_resumable: bool,
    pub next_action: String,
    pub active_plan: String,
    pub workflow: String,
    pub status: String,
    pub reasons: Vec<String>,
    #[serde(default)]
    pub identity_continuity_verified: bool,
    #[serde(default)]
    pub journal_recovered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct ResolvePlanContextOutput {
    pub context: ResolvedPlanContextDto,
    pub role_assignment: Option<RoleAssignmentDto>,
    pub role_error: Option<String>,
    pub details: PlanFileDetailsDto,
    pub canonical_plan_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct LaunchPlanWorkflowBackendOutput {
    pub context: ResolvedPlanContextDto,
    pub role_assignment: RoleAssignmentDto,
    pub pinned_target: PinnedWorkflowTargetDto,
    pub details: PlanFileDetailsDto,
    pub workflow_run_id: String,
    pub canonical_plan_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct LaunchPlanWorkflowOutput {
    pub context: ResolvedPlanContextDto,
    pub role_assignment: RoleAssignmentDto,
    pub pinned_target: PinnedWorkflowTargetDto,
    pub details: PlanFileDetailsDto,
    pub workflow_run_id: String,
    pub canonical_plan_revision: String,
    pub capability_token: String,
    pub mcp_session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct ResumePlanWorkflowBackendOutput {
    pub context: ResolvedPlanContextDto,
    pub role_assignment: RoleAssignmentDto,
    pub pinned_target: PinnedWorkflowTargetDto,
    pub details: PlanFileDetailsDto,
    pub checkpoint: ExecutionCheckpointDto,
    pub resumption: ResumptionPreflightDto,
    pub workflow_run_id: String,
    pub canonical_plan_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct ResumePlanWorkflowOutput {
    pub context: ResolvedPlanContextDto,
    pub role_assignment: RoleAssignmentDto,
    pub pinned_target: PinnedWorkflowTargetDto,
    pub details: PlanFileDetailsDto,
    pub checkpoint: ExecutionCheckpointDto,
    pub resumption: ResumptionPreflightDto,
    pub workflow_run_id: String,
    pub canonical_plan_revision: String,
    pub capability_token: String,
    pub mcp_session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct GetPlanCheckpointOutput {
    pub context: ResolvedPlanContextDto,
    pub details: PlanFileDetailsDto,
    pub checkpoint: Option<ExecutionCheckpointDto>,
    pub canonical_plan_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitPlanPhaseInput {
    pub pinned_target: PinnedWorkflowTargetDto,
    pub workflow_run_id: String,
    pub operation_id: String,
    pub expected_file_identity: String,
    pub expected_sha256: String,
    pub candidate: Option<String>,
    pub audit_event: Option<AuditTrailEventDto>,
    pub checkpoint: ExecutionCheckpointDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub struct CommitPlanPhaseOutput {
    pub details: PlanFileDetailsDto,
    pub pinned_target: PinnedWorkflowTargetDto,
    pub workflow_run_id: String,
    pub operation_id: String,
    pub plan_revision: String,
    pub idempotent_replay: bool,
    pub journal_updated: bool,
}

/// Backend interface implemented by `gui/src-tauri` to reuse the authoritative
/// `project_registry`, `plan_manager`, and `codex_review_settings` logic.
pub trait PlanLifecycleBackend: Send + Sync {
    fn resolve_selected_plan_context(
        &self,
        surface: &str,
        selected_plan_path: &str,
    ) -> Result<ResolvePlanContextOutput, String>;

    fn launch_pinned_plan_workflow(
        &self,
        surface: &str,
        selected_plan_path: &str,
        workflow_run_id: &str,
        launch_token: &str,
    ) -> Result<LaunchPlanWorkflowBackendOutput, String>;

    fn resume_pinned_plan_workflow(
        &self,
        surface: &str,
        selected_plan_path: &str,
        expected_run_id: &str,
        launch_token: &str,
    ) -> Result<ResumePlanWorkflowBackendOutput, String>;

    fn get_plan_checkpoint(
        &self,
        surface: &str,
        selected_plan_path: &str,
    ) -> Result<GetPlanCheckpointOutput, String>;

    fn verify_plan_resumption(
        &self,
        surface: &str,
        selected_plan_path: &str,
        pinned_target: Option<&PinnedWorkflowTargetDto>,
        checkpoint: Option<&ExecutionCheckpointDto>,
    ) -> Result<ResumptionPreflightDto, String>;

    fn commit_plan_phase(
        &self,
        input: CommitPlanPhaseInput,
    ) -> Result<CommitPlanPhaseOutput, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionRunBinding {
    workflow_run_id: String,
    project_id: Option<String>,
    surface: String,
    repository: String,
    plan_path: String,
}

/// Per-MCP-session capability store. Kept strictly in memory inside `PlannerTool`
/// so tokens cannot be forged or reused across separate MCP sessions/processes.
#[derive(Debug)]
pub struct SessionCapabilityStore {
    session_id: String,
    bindings: Mutex<HashMap<String, SessionRunBinding>>,
}

impl SessionCapabilityStore {
    pub fn new() -> Self {
        Self {
            session_id: generate_opaque_token("mcpsess"),
            bindings: Mutex::new(HashMap::new()),
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn mint_binding(
        &self,
        workflow_run_id: &str,
        target: &PinnedWorkflowTargetDto,
    ) -> Result<String, String> {
        if workflow_run_id.trim().is_empty() {
            return Err("Cannot bind empty workflow_run_id to MCP session".to_string());
        }
        let token = generate_opaque_token("povcap");
        let binding = SessionRunBinding {
            workflow_run_id: workflow_run_id.trim().to_string(),
            project_id: target.project_id.clone(),
            surface: target.surface.clone(),
            repository: target.repository.clone(),
            plan_path: target.plan_path.clone(),
        };
        let mut guard = self
            .bindings
            .lock()
            .map_err(|_| "Session capability store lock poisoned".to_string())?;
        guard.insert(token.clone(), binding);
        Ok(token)
    }

    pub fn verify_binding(
        &self,
        capability_token: &str,
        workflow_run_id: &str,
        target: &PinnedWorkflowTargetDto,
    ) -> Result<(), String> {
        let token = capability_token.trim();
        if token.is_empty() {
            return Err(
                "Unauthorized: write tool requires a session-bound capability_token from launch_pinned_plan_workflow or resume_pinned_plan_workflow."
                    .to_string(),
            );
        }
        let run_id = workflow_run_id.trim();
        if run_id.is_empty() {
            return Err("Unauthorized: workflow_run_id is required.".to_string());
        }
        let guard = self
            .bindings
            .lock()
            .map_err(|_| "Session capability store lock poisoned".to_string())?;
        let binding = guard.get(token).ok_or_else(|| {
            "Unauthorized: capability_token is unknown or belongs to a different MCP session."
                .to_string()
        })?;
        if binding.workflow_run_id != run_id {
            return Err(format!(
                "Unauthorized: capability_token is bound to run '{}', not '{}'.",
                binding.workflow_run_id, run_id
            ));
        }
        if binding.surface != target.surface
            || binding.project_id != target.project_id
            || binding.repository != target.repository
            || binding.plan_path != target.plan_path
        {
            return Err(
                "Unauthorized: capability_token target binding does not match pinned_target."
                    .to_string(),
            );
        }
        Ok(())
    }
}

impl Default for SessionCapabilityStore {
    fn default() -> Self {
        Self::new()
    }
}
