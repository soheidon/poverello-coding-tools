// ---- Health ----
export interface HealthStatus {
  status: string;
  upstream: string;
}

// ---- Port process ----
export interface PortProcess {
  pid: string;
  raw_output: string;
}

// ---- Config ----
// ---- OpenRouter multi-profile ----
// ---- Claude Code auto-compact ----
export interface ClaudeCodeAutoCompactConfig {
  enabled: boolean;
  trigger_percent: number;
}

export type ClaudeCodeTargetMode = "auto" | "manual" | "claude_default";

export interface ClaudeCodeTargetConfig {
  mode: ClaudeCodeTargetMode;
  window_tokens?: number;
  trigger_percent?: number;
}

export type ClaudeCodeActiveRoute = "gateway" | "ollama";

export interface ClaudeCodeThirdPartyConfig {
  show_on_dashboard: boolean;
  enabled?: boolean;
  provider: "ollama";
  base_url?: string;
  model?: string;
  models?: Record<string, string>;
  thinking_mode?: "normal" | "thinking";
  supports_vision?: boolean;
  context_window?: number | null;
}

export interface ClaudeCodeRootSection {
  auto_compact: ClaudeCodeAutoCompactConfig;
  active_route?: ClaudeCodeActiveRoute;
  third_party_provider?: ClaudeCodeThirdPartyConfig | null;
}

export interface ClaudeCodeProviderSection {
  auto_compact: ClaudeCodeTargetConfig;
}

export type AutoCompactMode = "auto" | "manual" | "claude_default";
export type AutoCompactStatus = "applied" | "disabled" | "incomplete";
export type ContextWindowSource =
  | "official"
  | "provider_api"
  | "builtin"
  | "user"
  | "unknown";

export interface EffectiveContextRoute {
  route: string;
  upstreamModel: string | null;
  contextWindowTokens: number | null;
  contextWindowSource: ContextWindowSource;
}

export interface EffectiveAutoCompact {
  globallyEnabled: boolean;
  mode: AutoCompactMode;
  status: AutoCompactStatus;
  applyEnvironment: boolean;
  windowTokens: number | null;
  triggerPercent: number | null;
  estimatedTriggerTokens: number | null;
  targetKind: "provider" | "profile" | "claude_code_3p" | null;
  targetId: string | null;
  targetName: string | null;
  routes: EffectiveContextRoute[];
}

export interface ClaudeCodeLaunchCommand {
  command: string;
  applyEnvironment: boolean;
  status: AutoCompactStatus;
}

export * from "./features/gateway-api-settings/types";

export interface ServerConfig {
  host: string;
  port: number;
  enable_cors: boolean;
}

export interface McpTargetConfig {
  model?: string;
  thinking_mode?: string;
  reasoning_effort?: string;
  hidden?: boolean;
}

export function getMcpTargetKey(providerId: string, profileId?: string | null): string {
  if (providerId === "openrouter" && profileId) {
    return `openrouter:${profileId}`;
  }
  return providerId;
}

export interface McpConfig {
  provider?: string;
  profile_id?: string;
  model?: string;
  thinking_mode?: string;
  reasoning_effort?: string;
  targets?: Record<string, McpTargetConfig>;
}

export interface McpStatus {
  configured: boolean;
  provider?: string;
  profile_name?: string;
  model?: string;
  thinking_mode?: string;
  reasoning_effort?: string;
  api_key_set: boolean;
  api_key_env?: string;
}

export type AntigravityMcpStatus = "not_configured" | "configured" | "invalid";

export interface AntigravityMcpInfo {
  status: AntigravityMcpStatus;
  config_path: string;
  config_dir: string;
  registered_command?: string | null;
  registered_args?: string[] | null;
  error?: string | null;
  legacy_status?: AntigravityMcpStatus | null;
  legacy_command?: string | null;
  legacy_args?: string[] | null;
}

export type AntigravitySkillStatus = "not_installed" | "installed" | "outdated" | "invalid";

export interface AntigravityCommandItemInfo {
  name: string;
  slash_command: string;
  status: AntigravitySkillStatus;
  skill_path: string;
  error?: string | null;
}

export interface AntigravityCommandsInfo {
  skills_dir: string;
  commands?: AntigravityCommandItemInfo[];
  plan_command: AntigravityCommandItemInfo;
  revise_command: AntigravityCommandItemInfo;
  review_command: AntigravityCommandItemInfo;
  legacy_plan_command?: AntigravityCommandItemInfo | null;
  legacy_revise_command?: AntigravityCommandItemInfo | null;
  legacy_review_command?: AntigravityCommandItemInfo | null;
  install_all_results?: AntigravityCommandInstallResult[] | null;
}

export type AntigravityGlobalRuleId = "deepseek_harness" | "codex_cli";

export type GlobalRuleTemplateStatus = "not_installed" | "installed" | "modified_or_protected";

export interface GlobalRuleItemInfo {
  id: string;
  file_name: string;
  path: string;
  status: GlobalRuleTemplateStatus;
  can_remove: boolean;
  error?: string | null;
}

export type ReviewerPolicy = "none" | "antigravity" | "codex_only" | "deepseek_only" | "codex_plus_deepseek";
export type ReviewerPreset = "fast" | "standard" | "strict" | "custom";
export type AntigravityPriorityReviewer = "codex_cli" | "deepseek";

export interface CodexReviewerConfig {
  model: string;
  reasoning_effort: string;
}

export interface DeepSeekReviewerConfig {
  model: string;
  reasoning_effort: string;
}

export interface ReviewerPolicyConfig {
  schema_version: number;
  policy: ReviewerPolicy;
  plan_review_policy?: ReviewerPolicy | null;
  plan_priority_reviewer?: AntigravityPriorityReviewer | null;
  plan_reviewers?: string[] | null;
  build_review_policy?: ReviewerPolicy | null;
  build_priority_reviewer?: AntigravityPriorityReviewer | null;
  build_reviewers?: string[] | null;
  preset?: ReviewerPreset | null;
  codex?: CodexReviewerConfig | null;
  deepseek?: DeepSeekReviewerConfig | null;
  priority_reviewer?: AntigravityPriorityReviewer | null;
  unconfirmed_migration?: boolean;
  content_hash?: string | null;
  active_plan_path?: string | null;
  planner_role?: string | null;
  reviser_role?: string | null;
}

export interface WorkflowSkillsPolicyStatus {
  compliant: boolean;
  details: AntigravityCommandItemInfo[];
}

export * from "./features/cli-tools/types";

export function mapReviewerToCliId(reviewerId: string): string {
  if (reviewerId === "deepseek") {
    return "dsh";
  }
  return reviewerId;
}

export type CodexSkillState =
  | "NotInstalled"
  | "Installed"
  | "UpdateAvailable"
  | "ProtectedConflict"
  | "RecoveryRequired"
  | "Blocked";

export interface CodexSkillItemInfo {
  name: string;
  display_name: string;
  description: string;
  state: CodexSkillState;
  path: string;
  discovery_verified: boolean;
  detail_message: string | null;
  has_backup: boolean;
}

export interface CodexSkillRepairFile {
  relative_path: string;
  action: string;
  installed_sha256: string | null;
  template_sha256: string;
}

export interface CodexSkillRepairExtra {
  relative_path: string;
  is_directory: boolean;
  sha256: string;
}

export interface CodexSkillRepairPlan {
  skill_name: string;
  skill_path: string;
  plan_sha256: string;
  files: CodexSkillRepairFile[];
  unmanaged_entries: CodexSkillRepairExtra[];
  backup_path: string;
}

export interface CodexSkillRepairResult {
  skill: CodexSkillItemInfo;
  backup_path: string;
  removed_entries: string[];
}

export interface CodexSkillsStatus {
  skills_dir: string;
  skills: CodexSkillItemInfo[];
  legacy_quarantines: CodexSkillQuarantineInfo[];
  quarantine_scan_error: string | null;
  resolution_error: string | null;
}

export interface CodexSkillQuarantineInfo {
  folder_name: string;
  skill_name: string | null;
  path: string;
  can_migrate: boolean;
  detail_message: string | null;
}

export interface CodexSkillQuarantineMigrationResult {
  moved: string[];
  skipped: string[];
  failures: string[];
}

export type CodexGlobalRulesState =
  | "NotInstalled"
  | "Installed"
  | "UpdateAvailable"
  | "Shadowed"
  | "Conflict"
  | "Blocked";

export interface CodexGlobalRulesStatus {
  codex_home: string;
  agents_md_path: string;
  state: CodexGlobalRulesState;
  is_shadowed: boolean;
  shadowed_by: string | null;
  detail_message: string | null;
  resolution_error: string | null;
}

export type ReviewMode =
  | "codex_self_only"
  | "external_only"
  | "codex_plus_external"
  | "none";

export interface ReviewersSelection {
  codex: boolean;
  gemini: boolean;
  deepseek: boolean;
}

export interface ExternalReviewerConfig {
  model?: string;
  reasoning_effort?: string;
}

export interface CodexReviewSettings {
  schema_version: number;
  review_mode: ReviewMode;
  reviewers: ReviewersSelection;
  priority_reviewer: string | null;
  gemini_cli_enabled: boolean;
  unconfirmed_migration?: boolean;
  codex?: ExternalReviewerConfig;
  deepseek?: ExternalReviewerConfig;
  gemini?: ExternalReviewerConfig;
  active_plan_path?: string | null;
  planner_role?: string | null;
  reviser_role?: string | null;
  plan_reviewers?: string[] | null;
  build_reviewers?: string[] | null;
}

export interface SelectedPlanResult {
  repo_path: string;
  relative_path: string;
  surface?: string | null;
  slot_id?: string | null;
}

export interface ProjectPlanSlot {
  slot_id: string;
  repo_path?: string | null;
  plan_path?: string | null;
}

export interface SurfacePlanSlotsView {
  repo_root: string;
  surface: string;
  active_slot_id?: string | null;
  active_plan_path?: string | null;
  slots: Record<string, string>;
  is_unresolved: boolean;
}

export interface SetActivePlanSlotResult {
  overview: PlanFileDetails;
  active_slot_id: string;
  mirror_warning?: string | null;
}

export interface ProjectRecord {
  project_id: string;
  display_name: string;
  repo_root: string;
  plan_path?: string | null;
  /** Surface-specific path. A present key with null explicitly means unset. */
  plan_paths?: Partial<Record<"codex" | "antigravity", string | null>>;
  created_unix: number;
  updated_unix: number;
}

export interface MigrationConflictOption {
  source: string;
  label: string;
  plan_path?: string | null;
}

export interface MigrationConflict {
  conflict_id: string;
  kind: string;
  repo_root: string;
  surface?: string | null;
  description: string;
  options: MigrationConflictOption[];
}

export interface ProjectRegistryView {
  schema_version: number;
  projects: ProjectRecord[];
  pending_conflicts: MigrationConflict[];
  migrated_from_legacy: boolean;
  mirror_sync_error?: string | null;
}

export interface ResolvedProjectContext {
  project_id: string;
  display_name: string;
  surface: string;
  repo_root: string;
  plan_path: string;
  resolved: boolean;
}

export interface PinnedWorkflowTarget {
  project_id?: string | null;
  repository: string;
  surface: string;
  slot_id: string;
  plan_path: string;
  sha256_hash: string;
  file_identity?: string | null;
}

export type AntigravityReflectionStatus = "verified" | "restart_required" | "unconfirmed";

export interface AntigravityWorkspacePermissionStatus {
  antigravity_project_id: string;
  active_plan_count: number;
  reflection_status: AntigravityReflectionStatus;
  warning?: string | null;
}

export type AntigravityHookConflictStatus = "none" | "conflict_detected" | "unverified";

export interface DetectedAntigravityHookConflict {
  source_kind: string;
  plugin_name?: string | null;
  version?: string | null;
  event: string;
  matcher: string;
  status: AntigravityHookConflictStatus;
  detail: string;
}

export interface AntigravityHookConflictSummary {
  status: AntigravityHookConflictStatus;
  conflicts: DetectedAntigravityHookConflict[];
}

export interface AntigravityPermissionModesSnapshot {
  plans: Record<string, boolean>;
  workspaces: Record<string, AntigravityWorkspacePermissionStatus>;
  hook_conflict?: AntigravityHookConflictSummary | null;
}

export interface AntigravityPermissionToggleResult {
  enabled: boolean;
  applied_on_disk: boolean;
  reflection_status: AntigravityReflectionStatus;
  warning?: string | null;
  snapshot: AntigravityPermissionModesSnapshot;
}

export interface AntigravityAutocodePermissionCheckResult {
  mode: string;
  applied_on_disk: boolean;
  reflection_status: AntigravityReflectionStatus;
  warning?: string | null;
  hook_conflict?: AntigravityHookConflictSummary | null;
}

export interface PinnedWorkflowLaunch {
  role_assignment: {
    planner_id?: string | null;
    reviser_id?: string | null;
  };
  pinned_target: PinnedWorkflowTarget;
  workflow_run_id?: string | null;
  launch_token?: string | null;
  antigravity_permission_check?: AntigravityAutocodePermissionCheckResult | null;
}

export interface WorkflowRoleAssignmentView {
  assignment: {
    planner_id?: string | null;
    reviser_id?: string | null;
  } | null;
  legacy_conflict: boolean;
  conflict_sources: string[];
}

export interface PlanFileEntry {
  path: string;
  relative_path: string;
  title?: string | null;
  status?: string | null;
  last_modified_ms: number;
  is_active: boolean;
}

export interface PlanFileDetails {
  repo_root: string;
  plans_dir: string;
  selected_folder?: string | null;
  active_plan_path?: string | null;
  active_plan_relative_path?: string | null;
  plans: PlanFileEntry[];
}

export interface ActivePlanFileDetails {
  rel_path: string;
  abs_path: string;
  file_name: string;
  title: string;
  status?: string | null;
  content: string;
  sha256_hash: string;
  file_identity?: string | null;
  last_modified_unix: number;
}

export interface PlanCreateRequest {
  name: string;
  folder?: string | null;
  title?: string | null;
  set_as_active?: boolean;
}

export interface AuditTrailEvent {
  phase: string;
  role_actor: string;
  result: string;
  notes: string;
  expected_sha256: string;
}

export interface AntigravityGlobalRuleStatus {
  id: AntigravityGlobalRuleId;
  file_name: string;
  path: string;
  exists: boolean;
  content: string;
  content_hash: string;
}

export type AntigravityCommandInstallOutcome = "installed" | "already_current" | "refused" | "failed" | "not_attempted";

export interface AntigravityCommandInstallResult {
  name: string;
  outcome: AntigravityCommandInstallOutcome;
  message?: string | null;
}

export type WebResearchPolicy = "requested_only" | "requested_or_necessary" | "unrestricted";
export type ResponseVerbosityPolicy = "minimal" | "concise" | "standard" | "detailed";
export type ExplorationPolicy = "minimal" | "standard" | "detailed";
export type VerificationPolicy = "focused" | "standard" | "broad";

export interface PovDirectSettings {
  auto_activation: boolean;
  web_research: WebResearchPolicy;
  response_verbosity: ResponseVerbosityPolicy;
  repository_exploration: ExplorationPolicy;
  verification: VerificationPolicy;
}

export type PovDirectFileState =
  | "absent"
  | "managed_synced"
  | "managed_drifted"
  | "legacy_poverello"
  | "unmanaged_custom";

export type PovDirectApplyOperation =
  | "apply"
  | "migrate_with_backup"
  | "adopt_with_backup";

export interface PovDirectApplyRequest {
  settings: PovDirectSettings;
  operation: PovDirectApplyOperation;
  expected_state: PovDirectFileState;
  expected_content_hash: string;
}

export interface PovDirectStatus {
  rule_path: string;
  skill_path: string;
  skill_present: boolean;
  state: PovDirectFileState;
  settings_state: "embedded_valid" | "defaults_pending" | "legacy_requires_import" | "metadata_invalid";
  settings: PovDirectSettings;
  preview_text: string;
  expanded_byte_size: number;
  byte_limit: number;
  can_apply: boolean;
  available_operations: PovDirectApplyOperation[];
  block_reason?: string | null;
  content_hash: string;
  legacy_sidecar_present: boolean;
}

// ---- Poverello Nerf (/pov-nerf-balanced & /pov-nerf-lightweight) ----
export type PovNerfSkillId = "balanced" | "lightweight";
export type PovNerfSkillState = "not_installed" | "installed" | "outdated" | "modified" | "invalid";
export type PovNerfAction = "install" | "update" | "remove";

export interface PovNerfSkillEntry {
  skill_id: PovNerfSkillId;
  skill_name: string;
  slash_command: string;
  target_path: string;
  state: PovNerfSkillState;
  permitted_actions: PovNerfAction[];
  diagnostic_reason: string | null;
}

export interface LegacySingleSkillNotice {
  present: boolean;
  path: string;
  message: string;
}

export interface PovNerfCommandsInfo {
  skills_dir: string;
  skills: PovNerfSkillEntry[];
  legacy_single_skill: LegacySingleSkillNotice | null;
}

export type PovNerfMutationOutcome = "success" | "refused" | "verification_unavailable";

export interface PovNerfOperationResult {
  outcome: PovNerfMutationOutcome;
  skill: PovNerfSkillEntry;
  message: string | null;
}

export interface CommandOutcome {
  restart_gateway: boolean;
  restart_reason: string;
}

// ---- Log ----
export interface LogContent {
  filename: string;
  content: string;
  line_count: number;
}

// ---- Log list entry ----
export interface LogListEntry {
  filename: string;
  size: number;
}

// ---- Raw config (for editing with encoding) ----
export interface RawConfigResponse {
  content: string;
  encoding_used: string;
  config_path: string;
}

// ---- Write config response ----
export interface WriteConfigResponse {
  saved_encoding: string;
}

// ---- Claude config discovery ----
export interface ClaudeConfigCandidate {
  path: string;
  exists: boolean;
  likely_config: boolean;
}

// ---- Proxy start result ----
export interface StartProxyResult {
  success: boolean;
  pid: number;
  python: string;
  dir: string;
  log: string;
}

// ---- Gateway status (used by dashboard) ----
export interface GatewayStatus {
  reachable: boolean;
  port_listening: boolean;
  checked_at: string;
  error: string | null;
  managed_child_running: boolean;
  managed_child_pid: number | null;
  diagnostic: string;
}

// ---- Hook shape ----
export interface AsyncState<T> {
  data: T | null;
  error: string | null;
  loading: boolean;
  refresh: () => void;
}

// ---- Reviewer Diagnostics (§18) ----
export interface ReviewerDiagnosticEvent {
  run_id: string;
  timestamp: string;
  reviewer: string;
  model: string | null;
  reasoning_effort: string | null;
  snapshot_files_count: number;
  snapshot_total_bytes: number;
  snapshot_sha256: string | null;
  sandbox_mechanism: string;
  sandbox_verified: boolean;
  execution_phase: string;
  process_spawned: boolean;
  exit_code: number | null;
  timed_out: boolean;
  cancelled: boolean;
  children_reaped: boolean;
  verdict: string | null;
  error_category: string | null;
  external_dispatch_occurred: boolean;
  duration_ms: number;
}

export interface ExecutionCheckpoint {
  checkpoint_version: number;
  workflow: string;
  status: string;
  last_completed: string;
  next_action: string;
  repository: string;
  active_plan: string;
  plan_revision: string;
  workflow_run_id: string;
  completed_work: string[];
  modified_files: string[];
  validation: string[];
  reviewer: string;
  review_result: string;
  unresolved_findings: string[];
  pending_work: string[];
  timestamp: string;
}

export interface ResumptionPreflightResult {
  is_resumable: boolean;
  next_action: string;
  active_plan: string;
  workflow: string;
  status: string;
  reasons: string[];
}

export type NerfEngine = "poverello_rules" | "agentopt";

export type AgentOptWorkspaceMode = "follow_registered_projects" | "manual_override";

export interface ActivePlanContext {
  surface: "antigravity" | "codex";
  repoRoot: string | null;
  slotId: "primary" | "secondary" | null;
  planPath: string | null;
  resolved: boolean;
}

export type AgentOptWorkspaceState =
  | "not_installed"
  | "not_initialized"
  | "disabled"
  | "enabled"
  | "invalid_config"
  | "unsupported_version"
  | "error";

export interface AgentOptCliInfo {
  installed: boolean;
  version: string | null;
  supported_version: boolean;
  cli_path: string | null;
  node_version: string | null;
  node_supported: boolean;
  npm_available: boolean;
  pinned_version: string;
  error: string | null;
}

export interface AgentOptConfigView {
  raw_valid: boolean;
  schema_supported: boolean;
  enabled: boolean | null;
  mode: string | null;
  raw: Record<string, unknown> | null;
  error: string | null;
}

export interface AgentOptWorkspaceInspection {
  workspace_path: string;
  registered: boolean;
  state: AgentOptWorkspaceState;
  antigravity_plugin_present: boolean;
  config_present: boolean;
  hooks_enabled?: boolean | null;
  config: AgentOptConfigView | null;
  unregistered_files_detected: boolean;
  detail: string | null;
}

export interface AgentOptWorkspaceTarget {
  project_slot_id: string;
  repository_path: string;
  workspace_path: string;
  plan_path: string | null;
  use_agent_opt: boolean;
  manual_workspace: string | null;
  inspection: AgentOptWorkspaceInspection;
}

export interface EngineMismatchInfo {
  has_mismatch: boolean;
  reason: string | null;
  observed_rule_state: string;
  enabled_workspaces: string[];
  selected_workspace_state: AgentOptWorkspaceState | null;
}

export type AntigravityGlobalHookDiagnosticState =
  | "unsupported_platform"
  | "cli_unavailable"
  | "plugin_absent"
  | "disabled"
  | "risk_pattern_detected"
  | "unverified"
  | "invalid_plugin_list"
  | "unsafe_path"
  | "invalid_manifest";

export interface AntigravityGlobalHookDiagnostic {
  state: AntigravityGlobalHookDiagnosticState;
  plugin_version: string | null;
  event: string | null;
  installed?: boolean | null;
  enabled?: boolean | null;
  has_known_json_defect?: boolean | null;
  version_status?: string | null;
}
export interface NerfEngineOverview {
  persisted_engine: NerfEngine;
  workspace_mode?: AgentOptWorkspaceMode;
  manual_workspace?: string | null;
  active_plan_workspace?: string | null;
  selected_workspace: string | null;
  registered_workspaces: string[];
  cli: AgentOptCliInfo;
  workspace_inspection: AgentOptWorkspaceInspection | null;
  workspace_targets: AgentOptWorkspaceTarget[];
  target_resolution_errors: string[];
  pov_direct_status: PovDirectStatus;
  mismatch: EngineMismatchInfo;
  exclusivity_scope_note: string;
  global_hook_diagnostic?: AntigravityGlobalHookDiagnostic | null;
}

export interface EngineTransitionResult {
  overview: NerfEngineOverview;
  changed: boolean;
  message: string;
}

export type PovDirectRuleManagementState =
  | "absent"
  | "managed_current"
  | "managed_outdated"
  | "managed_drifted"
  | "protected";

export interface PovDirectRuleManagementStatus {
  rulePath: string;
  skillPath: string;
  skillPresent: boolean;
  ruleState: PovDirectRuleManagementState;
  protectedReason: string | null;
  schemaId: string | null;
  canInstall: boolean;
  canRepair: boolean;
  contentHash: string;
}

// ---- v0.29.0 Per-stage Autocode routing ----
export type AutocodeStageId =
  | "plan_create"
  | "plan_review"
  | "plan_revise"
  | "plan_rereview"
  | "implement"
  | "impl_review"
  | "impl_revise"
  | "impl_rereview";

export type AutocodeExecutorId =
  | "antigravity_session"
  | "antigravity_cli"
  | "codex_session"
  | "codex_cli"
  | "deepseek_harness"
  | "gemini_cli";

export type AutocodeStageState = "enabled" | "off" | "unset";

export interface StageAssigneeConfig {
  executor_id: AutocodeExecutorId;
  model_id?: string | null;
  reasoning_effort?: string | null;
}

export interface StageRoutingConfig {
  state: AutocodeStageState;
  assignees: StageAssigneeConfig[];
  adaptive?: boolean | null;
  priority_reviewer?: string | null;
  inherits_from?: AutocodeStageId | null;
  last_valid_assignees?: StageAssigneeConfig[] | null;
}

export interface AutocodeSurfaceStageRouting {
  schema_version: number;
  stages: Record<AutocodeStageId, StageRoutingConfig>;
}

export interface AutocodeDisplayCandidates {
  schema_version: number;
  enabled_executors: AutocodeExecutorId[];
  models_by_executor: Record<string, string[]>;
}

export interface AgyModelEntry {
  id: string;
  display_name: string;
  short_name: string;
  effort_suffix: string | null;
  supports_effort: boolean;
}
