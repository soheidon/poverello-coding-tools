//! Thin adapter implementing `anthro_bridge_mcp_server::plan_lifecycle::PlanLifecycleBackend`
//! by delegating directly to the shared `project_registry`, `plan_manager`, and
//! `codex_review_settings` Rust modules (zero Tauri window/IPC dependency, zero duplicated CAS/pin logic).

use std::path::{Path, PathBuf};

use anthro_bridge_mcp_server::plan_lifecycle::{
    CommitPlanPhaseInput, CommitPlanPhaseOutput, ExecutionCheckpointDto, GetPlanCheckpointOutput,
    LaunchPlanWorkflowBackendOutput, PinnedWorkflowTargetDto, PlanFileDetailsDto,
    PlanLifecycleBackend, ResolvePlanContextOutput, ResolvedPlanContextDto,
    ResumePlanWorkflowBackendOutput, ResumptionPreflightDto, RoleAssignmentDto,
    StructuredFindingDto,
};

use crate::{paths, plan_manager, project_registry};

#[derive(Debug, Default)]
pub struct TauriPlanLifecycleBackend;

impl TauriPlanLifecycleBackend {
    pub fn new() -> Self {
        Self
    }
}

fn to_context_dto(ctx: &project_registry::ResolvedProjectContext) -> ResolvedPlanContextDto {
    ResolvedPlanContextDto {
        project_id: ctx.project_id.clone(),
        display_name: ctx.display_name.clone(),
        surface: ctx.surface.clone(),
        repo_root: ctx.repo_root.clone(),
        plan_path: ctx.plan_path.clone(),
        resolved: ctx.resolved,
    }
}

fn to_role_dto(r: &plan_manager::RoleAssignment) -> RoleAssignmentDto {
    RoleAssignmentDto {
        planner_id: r.planner_id.clone(),
        reviser_id: r.reviser_id.clone(),
    }
}

fn to_details_dto(d: &plan_manager::PlanFileDetails) -> PlanFileDetailsDto {
    PlanFileDetailsDto {
        rel_path: d.rel_path.clone(),
        abs_path: d.abs_path.clone(),
        file_name: d.file_name.clone(),
        title: d.title.clone(),
        status: d.status.clone(),
        content: d.content.clone(),
        sha256_hash: d.sha256_hash.clone(),
        file_identity: d.file_identity.clone(),
        last_modified_unix: d.last_modified_unix,
    }
}

fn to_pinned_dto(p: &plan_manager::PinnedWorkflowTarget) -> PinnedWorkflowTargetDto {
    PinnedWorkflowTargetDto {
        project_id: p.project_id.clone(),
        repository: p.repository.clone(),
        surface: p.surface.clone(),
        slot_id: p.slot_id.clone(),
        plan_path: p.plan_path.clone(),
        sha256_hash: p.sha256_hash.clone(),
        file_identity: p.file_identity.clone(),
    }
}

fn from_pinned_dto(p: &PinnedWorkflowTargetDto) -> plan_manager::PinnedWorkflowTarget {
    plan_manager::PinnedWorkflowTarget {
        project_id: p.project_id.clone(),
        repository: p.repository.clone(),
        surface: p.surface.clone(),
        slot_id: p.slot_id.clone(),
        plan_path: p.plan_path.clone(),
        sha256_hash: p.sha256_hash.clone(),
        file_identity: p.file_identity.clone(),
    }
}

fn to_checkpoint_dto(c: &plan_manager::ExecutionCheckpoint) -> ExecutionCheckpointDto {
    ExecutionCheckpointDto {
        checkpoint_version: c.checkpoint_version,
        workflow: c.workflow.clone(),
        status: c.status.clone(),
        last_completed: c.last_completed.clone(),
        next_action: c.next_action.clone(),
        repository: c.repository.clone(),
        active_plan: c.active_plan.clone(),
        plan_revision: c.plan_revision.clone(),
        plan_file_identity: c.plan_file_identity.clone(),
        workflow_run_id: c.workflow_run_id.clone(),
        operation_id: c.operation_id.clone(),
        completed_work: c.completed_work.clone(),
        modified_files: c.modified_files.clone(),
        validation: c.validation.clone(),
        reviewer: c.reviewer.clone(),
        review_result: c.review_result.clone(),
        unresolved_findings: c.unresolved_findings.clone(),
        structured_findings: c
            .structured_findings
            .iter()
            .map(|f| StructuredFindingDto {
                finding_id: f.finding_id.clone(),
                severity: f.severity.clone(),
                status: f.status.clone(),
                summary: f.summary.clone(),
                resolution: f.resolution.clone(),
            })
            .collect(),
        pending_work: c.pending_work.clone(),
        timestamp: c.timestamp.clone(),
    }
}

fn from_checkpoint_dto(c: &ExecutionCheckpointDto) -> plan_manager::ExecutionCheckpoint {
    plan_manager::ExecutionCheckpoint {
        checkpoint_version: c.checkpoint_version,
        workflow: c.workflow.clone(),
        status: c.status.clone(),
        last_completed: c.last_completed.clone(),
        next_action: c.next_action.clone(),
        repository: c.repository.clone(),
        active_plan: c.active_plan.clone(),
        plan_revision: c.plan_revision.clone(),
        plan_file_identity: c.plan_file_identity.clone(),
        workflow_run_id: c.workflow_run_id.clone(),
        operation_id: c.operation_id.clone(),
        completed_work: c.completed_work.clone(),
        modified_files: c.modified_files.clone(),
        validation: c.validation.clone(),
        reviewer: c.reviewer.clone(),
        review_result: c.review_result.clone(),
        unresolved_findings: c.unresolved_findings.clone(),
        structured_findings: c
            .structured_findings
            .iter()
            .map(|f| plan_manager::StructuredFinding {
                finding_id: f.finding_id.clone(),
                severity: f.severity.clone(),
                status: f.status.clone(),
                summary: f.summary.clone(),
                resolution: f.resolution.clone(),
            })
            .collect(),
        pending_work: c.pending_work.clone(),
        timestamp: c.timestamp.clone(),
    }
}

fn read_details_and_revision(
    repo_root: &Path,
    rel_path: &str,
) -> Result<(plan_manager::PlanFileDetails, String), String> {
    let abs_path = plan_manager::validate_plan_path(repo_root, rel_path)?;
    let bytes = std::fs::read(&abs_path)
        .map_err(|e| format!("Failed to read plan file '{}': {e}", abs_path.display()))?;
    let rev = plan_manager::canonical_plan_revision_from_bytes(&bytes)?;
    let content = String::from_utf8(bytes.clone())
        .map_err(|e| format!("Plan file is not valid UTF-8: {e}"))?;
    let file_name = abs_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let (title, status) = plan_manager::extract_title_and_status(&content, &file_name);
    use sha2::{Digest, Sha256};
    let sha256_hash = format!("{:x}", Sha256::digest(&bytes));
    let file = std::fs::File::open(&abs_path)
        .map_err(|e| format!("Failed to open plan for identity check: {e}"))?;
    let id = crate::pov_nerf::FileIdentity::from_file(&file)
        .ok_or_else(|| "Could not determine plan file identity".to_string())?;
    #[cfg(windows)]
    let file_identity = Some(format!("{}:{}", id.volume_serial_number, id.file_index));
    #[cfg(unix)]
    let file_identity = Some(format!("{}:{}", id.dev, id.ino));
    #[cfg(not(any(windows, unix)))]
    let file_identity: Option<String> = None;
    let last_modified_unix = abs_path
        .metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let details = plan_manager::PlanFileDetails {
        rel_path: rel_path.trim().replace('\\', "/"),
        abs_path: abs_path.to_string_lossy().to_string(),
        file_name,
        title,
        status,
        content,
        sha256_hash,
        file_identity,
        last_modified_unix,
    };
    Ok((details, rev))
}

impl PlanLifecycleBackend for TauriPlanLifecycleBackend {
    fn resolve_selected_plan_context(
        &self,
        surface: &str,
        selected_plan_path: &str,
    ) -> Result<ResolvePlanContextOutput, String> {
        let _ = crate::ensure_project_registry_loaded()?;
        let registry_path = paths::project_registry_path();
        let context = project_registry::resolve_project_context_for_plan_at(
            &registry_path,
            surface,
            Path::new(selected_plan_path),
        )?;
        let (role_assignment, role_error) =
            match crate::require_shared_workflow_role_assignment(surface) {
                Ok(r) => (Some(to_role_dto(&r)), None),
                Err(e) => (None, Some(e)),
            };
        let repo_root = PathBuf::from(&context.repo_root);
        let (details, canonical_plan_revision) =
            read_details_and_revision(&repo_root, &context.plan_path)?;
        Ok(ResolvePlanContextOutput {
            context: to_context_dto(&context),
            role_assignment,
            role_error,
            details: to_details_dto(&details),
            canonical_plan_revision,
        })
    }

    fn launch_pinned_plan_workflow(
        &self,
        surface: &str,
        selected_plan_path: &str,
        workflow_run_id: &str,
        launch_token: &str,
    ) -> Result<LaunchPlanWorkflowBackendOutput, String> {
        let _ = crate::ensure_project_registry_loaded()?;
        let registry_path = paths::project_registry_path();
        let assignment = crate::require_shared_workflow_role_assignment(surface)?;
        let context = project_registry::resolve_project_context_for_plan_at(
            &registry_path,
            surface,
            Path::new(selected_plan_path),
        )?;
        let repo_root = PathBuf::from(&context.repo_root)
            .canonicalize()
            .map_err(|e| format!("Cannot canonicalize repo root: {e}"))?;
        let abs_plan = plan_manager::validate_plan_path(&repo_root, &context.plan_path)?;
        let journal_dir = paths::plan_run_journals_dir();
        let locks_dir = paths::plan_locks_dir();

        // Single-claim host launch authorization: only an unclaimed (workflow_run_id, launch_token)
        // issued by Poverello host for this exact logical target can mint a write capability.
        plan_manager::claim_launch_authorization_at(
            &journal_dir,
            &locks_dir,
            &abs_plan,
            workflow_run_id,
            launch_token,
            &plan_manager::RunLogicalIdentity {
                project_id: Some(context.project_id.clone()),
                surface: context.surface.clone(),
                repo_root: repo_root.to_string_lossy().to_string(),
                plan_path: context.plan_path.clone(),
            },
        )?;

        let (details, canonical_plan_revision) =
            read_details_and_revision(&repo_root, &context.plan_path)?;
        let pinned_target = PinnedWorkflowTargetDto {
            project_id: Some(context.project_id.clone()),
            repository: repo_root.to_string_lossy().to_string(),
            surface: context.surface.clone(),
            slot_id: "selected-plan".to_string(),
            plan_path: details.rel_path.clone(),
            sha256_hash: canonical_plan_revision.clone(),
            file_identity: details.file_identity.clone(),
        };

        Ok(LaunchPlanWorkflowBackendOutput {
            context: to_context_dto(&context),
            role_assignment: to_role_dto(&assignment),
            pinned_target,
            details: to_details_dto(&details),
            workflow_run_id: workflow_run_id.trim().to_string(),
            canonical_plan_revision,
        })
    }

    fn resume_pinned_plan_workflow(
        &self,
        surface: &str,
        selected_plan_path: &str,
        expected_run_id: &str,
        launch_token: &str,
    ) -> Result<ResumePlanWorkflowBackendOutput, String> {
        let _ = crate::ensure_project_registry_loaded()?;
        let registry_path = paths::project_registry_path();
        let context = project_registry::resolve_project_context_for_plan_at(
            &registry_path,
            surface,
            Path::new(selected_plan_path),
        )?;
        let assignment = crate::require_shared_workflow_role_assignment(surface)?;
        let repo_root = PathBuf::from(&context.repo_root)
            .canonicalize()
            .map_err(|e| format!("Cannot canonicalize repo root: {e}"))?;
        let abs_plan = plan_manager::validate_plan_path(&repo_root, &context.plan_path)?;
        let journal_dir = paths::plan_run_journals_dir();
        let locks_dir = paths::plan_locks_dir();

        plan_manager::claim_resume_authorization_at(
            &journal_dir,
            &locks_dir,
            &abs_plan,
            expected_run_id,
            launch_token,
            &plan_manager::RunLogicalIdentity {
                project_id: Some(context.project_id.clone()),
                surface: context.surface.clone(),
                repo_root: repo_root.to_string_lossy().to_string(),
                plan_path: context.plan_path.clone(),
            },
        )?;

        let outcome = plan_manager::verify_selected_plan_with_journal_at(
            &journal_dir,
            &locks_dir,
            &repo_root,
            &context.plan_path,
            surface,
            Some(&context.project_id),
            Some(expected_run_id),
        )?;
        if !outcome.preflight.is_resumable {
            return Err(format!(
                "Cannot resume workflow: {}",
                outcome.preflight.reasons.join("; ")
            ));
        }
        let pinned_target = PinnedWorkflowTargetDto {
            project_id: Some(context.project_id.clone()),
            repository: context.repo_root.clone(),
            surface: context.surface.clone(),
            slot_id: "selected-plan".to_string(),
            plan_path: context.plan_path.clone(),
            sha256_hash: outcome.canonical_plan_revision.clone(),
            file_identity: outcome.details.file_identity.clone(),
        };
        let workflow_run_id = outcome.checkpoint.workflow_run_id.clone();

        Ok(ResumePlanWorkflowBackendOutput {
            context: to_context_dto(&context),
            role_assignment: to_role_dto(&assignment),
            pinned_target,
            details: to_details_dto(&outcome.details),
            checkpoint: to_checkpoint_dto(&outcome.checkpoint),
            resumption: ResumptionPreflightDto {
                is_resumable: outcome.preflight.is_resumable,
                next_action: outcome.preflight.next_action,
                active_plan: outcome.preflight.active_plan,
                workflow: outcome.preflight.workflow,
                status: outcome.preflight.status,
                reasons: outcome.preflight.reasons,
                identity_continuity_verified: outcome.identity_continuity_verified,
                journal_recovered: outcome.journal_recovered,
            },
            workflow_run_id,
            canonical_plan_revision: outcome.canonical_plan_revision,
        })
    }

    fn get_plan_checkpoint(
        &self,
        surface: &str,
        selected_plan_path: &str,
    ) -> Result<GetPlanCheckpointOutput, String> {
        let _ = crate::ensure_project_registry_loaded()?;
        let registry_path = paths::project_registry_path();
        let context = project_registry::resolve_project_context_for_plan_at(
            &registry_path,
            surface,
            Path::new(selected_plan_path),
        )?;
        let repo_root = PathBuf::from(&context.repo_root);
        let (details, canonical_plan_revision) =
            read_details_and_revision(&repo_root, &context.plan_path)?;
        let checkpoint = plan_manager::extract_execution_checkpoint(&details.content)
            .map(|c| to_checkpoint_dto(&c));
        Ok(GetPlanCheckpointOutput {
            context: to_context_dto(&context),
            details: to_details_dto(&details),
            checkpoint,
            canonical_plan_revision,
        })
    }

    fn verify_plan_resumption(
        &self,
        surface: &str,
        selected_plan_path: &str,
        pinned_target: Option<&PinnedWorkflowTargetDto>,
        checkpoint: Option<&ExecutionCheckpointDto>,
    ) -> Result<ResumptionPreflightDto, String> {
        let _ = crate::ensure_project_registry_loaded()?;
        let registry_path = paths::project_registry_path();
        let context = project_registry::resolve_project_context_for_plan_at(
            &registry_path,
            surface,
            Path::new(selected_plan_path),
        )?;
        let repo_root = PathBuf::from(&context.repo_root);
        if let Some(pin_dto) = pinned_target {
            if pin_dto.project_id.as_deref() != Some(context.project_id.as_str())
                || pin_dto.surface != surface
            {
                return Err(
                    "Pinned workflow project or surface does not match the selected plan"
                        .to_string(),
                );
            }
            let pin = from_pinned_dto(pin_dto);
            plan_manager::verify_pinned_target_for_repo_plan(&pin, &repo_root, &context.plan_path)?;
        }
        let journal_dir = paths::plan_run_journals_dir();
        let locks_dir = paths::plan_locks_dir();
        let expected_run_id = checkpoint
            .map(|c| c.workflow_run_id.as_str())
            .filter(|s| !s.trim().is_empty());
        let outcome = plan_manager::verify_selected_plan_readonly_with_journal_at(
            &journal_dir,
            &locks_dir,
            &repo_root,
            &context.plan_path,
            surface,
            Some(&context.project_id),
            expected_run_id,
        )?;
        Ok(ResumptionPreflightDto {
            is_resumable: outcome.preflight.is_resumable,
            next_action: outcome.preflight.next_action,
            active_plan: outcome.preflight.active_plan,
            workflow: outcome.preflight.workflow,
            status: outcome.preflight.status,
            reasons: outcome.preflight.reasons,
            identity_continuity_verified: outcome.identity_continuity_verified,
            journal_recovered: outcome.journal_recovered,
        })
    }

    fn commit_plan_phase(
        &self,
        input: CommitPlanPhaseInput,
    ) -> Result<CommitPlanPhaseOutput, String> {
        let _ = crate::ensure_project_registry_loaded()?;
        let registry_path = paths::project_registry_path();
        let repo_root = PathBuf::from(&input.pinned_target.repository);
        let abs_plan = plan_manager::validate_plan_path(&repo_root, &input.pinned_target.plan_path)?;
        // Verify registry still associates this surface+plan with the same project
        let context = project_registry::resolve_project_context_for_plan_at(
            &registry_path,
            &input.pinned_target.surface,
            &abs_plan,
        )?;
        if input.pinned_target.project_id.as_deref() != Some(context.project_id.as_str()) {
            return Err("Pinned target project_id does not match registry association".to_string());
        }

        let pinned = from_pinned_dto(&input.pinned_target);
        let cp = from_checkpoint_dto(&input.checkpoint);
        let audit_tuple = input.audit_event.as_ref().map(|e| {
            (
                e.phase.as_str(),
                e.role_actor.as_str(),
                e.result.as_str(),
                e.notes.as_str(),
            )
        });

        let journal_dir = paths::plan_run_journals_dir();
        let locks_dir = paths::plan_locks_dir();
        let outcome = plan_manager::commit_plan_phase_at(
            &journal_dir,
            &locks_dir,
            &repo_root,
            &context.plan_path,
            &pinned,
            &input.workflow_run_id,
            &input.operation_id,
            &input.expected_file_identity,
            &input.expected_sha256,
            input.candidate.as_deref(),
            audit_tuple,
            &cp,
        )?;

        Ok(CommitPlanPhaseOutput {
            details: to_details_dto(&outcome.details),
            pinned_target: to_pinned_dto(&outcome.pinned_target),
            workflow_run_id: outcome.workflow_run_id,
            operation_id: outcome.operation_id,
            plan_revision: outcome.plan_revision,
            idempotent_replay: outcome.idempotent_replay,
            journal_updated: outcome.journal_updated,
        })
    }
}
