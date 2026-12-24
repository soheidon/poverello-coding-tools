use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const SKILL_NAMES: [&str; 3] = ["pov-plan-only", "pov-build-review", "pov-full-cycle"];

const POV_PLAN_ONLY_SKILL_MD: &str = include_str!("../resources/codex-skills/pov-plan-only/SKILL.md");
const POV_PLAN_ONLY_OPENAI_YAML: &str = include_str!("../resources/codex-skills/pov-plan-only/agents/openai.yaml");

const POV_BUILD_REVIEW_SKILL_MD: &str = include_str!("../resources/codex-skills/pov-build-review/SKILL.md");
const POV_BUILD_REVIEW_OPENAI_YAML: &str = include_str!("../resources/codex-skills/pov-build-review/agents/openai.yaml");

const POV_FULL_CYCLE_SKILL_MD: &str = include_str!("../resources/codex-skills/pov-full-cycle/SKILL.md");
const POV_FULL_CYCLE_OPENAI_YAML: &str = include_str!("../resources/codex-skills/pov-full-cycle/agents/openai.yaml");
const CODEX_REVIEW_DISPATCHER_PS1: &str = include_str!("../resources/codex-skills/pov-plan-only/scripts/codex-review-dispatcher.ps1");
const CODEX_REVIEW_DISPATCHER_PY: &str = include_str!("../resources/codex-skills/pov-plan-only/scripts/codex_review_dispatcher.py");
const POV_PLAN_ONLY_CAS_HELPER_PY: &str = include_str!("../resources/codex-skills/pov-plan-only/scripts/plan_cas_helper.py");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum CodexSkillState {
    NotInstalled,
    Installed,
    UpdateAvailable,
    ProtectedConflict,
    RecoveryRequired,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSkillItemInfo {
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub state: CodexSkillState,
    pub path: String,
    pub discovery_verified: bool,
    pub detail_message: Option<String>,
    pub has_backup: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSkillsStatus {
    pub skills_dir: String,
    pub skills: Vec<CodexSkillItemInfo>,
    #[serde(default)]
    pub legacy_quarantines: Vec<CodexSkillQuarantineInfo>,
    #[serde(default)]
    pub quarantine_scan_error: Option<String>,
    pub resolution_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSkillQuarantineInfo {
    pub folder_name: String,
    pub skill_name: Option<String>,
    pub path: String,
    pub can_migrate: bool,
    pub detail_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSkillQuarantineMigrationResult {
    pub moved: Vec<String>,
    pub skipped: Vec<String>,
    pub failures: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSkillRepairFile {
    pub relative_path: String,
    pub action: String,
    pub installed_sha256: Option<String>,
    pub template_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSkillRepairExtra {
    pub relative_path: String,
    pub is_directory: bool,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSkillRepairPlan {
    pub skill_name: String,
    pub skill_path: String,
    pub plan_sha256: String,
    pub files: Vec<CodexSkillRepairFile>,
    pub unmanaged_entries: Vec<CodexSkillRepairExtra>,
    pub backup_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSkillRepairResult {
    pub skill: CodexSkillItemInfo,
    pub backup_path: String,
    pub removed_entries: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillFileManifest {
    pub relative_path: String,
    pub content: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillTransactionJournal {
    pub skill_name: String,
    pub backup_dir: String,
    pub started_at: String,
    pub files_replaced: Vec<String>,
    #[serde(default)]
    pub rollback_expected_sha256: HashMap<String, Option<String>>,
    pub completed: bool,
}

pub fn compute_sha256(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    format!("{:x}", hasher.finalize())
}

static TEST_HISTORICAL_MANIFESTS: std::sync::Mutex<Option<HashMap<String, Vec<Vec<SkillFileManifest>>>>> = std::sync::Mutex::new(None);
static CODEX_SKILL_REPAIR_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct CodexSkillRepairFileLock(std::fs::File);

impl CodexSkillRepairFileLock {
    fn acquire(path: PathBuf) -> Result<Self, String> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .read(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| format!("Cannot open skill mutation lock {}: {error}", path.display()))?;
        file.try_lock().map_err(|error| {
            format!("Another process is modifying this skill; retry after it finishes: {error}")
        })?;
        Ok(Self(file))
    }
}

fn acquire_skill_mutation_lock(skills_dir: &Path, skill_name: &str) -> Result<CodexSkillRepairFileLock, String> {
    if !SKILL_NAMES.contains(&skill_name) {
        return Err(format!("Unknown managed Codex skill: {skill_name}"));
    }
    validate_no_reparse_components(skills_dir)?;
    let updates_dir = get_backups_dir(skills_dir);
    create_dir_all_checked(&updates_dir)?;
    CodexSkillRepairFileLock::acquire(updates_dir.join(format!(".{skill_name}.mutation.lock")))
}

pub fn set_test_historical_manifests(manifests: Option<HashMap<String, Vec<Vec<SkillFileManifest>>>>) {
    let mut guard = TEST_HISTORICAL_MANIFESTS.lock().unwrap();
    *guard = manifests;
}

pub fn get_known_historical_manifests(skill_name: &str) -> Vec<Vec<SkillFileManifest>> {
    let guard = TEST_HISTORICAL_MANIFESTS.lock().unwrap();
    if let Some(mocks) = guard.as_ref() {
        if let Some(list) = mocks.get(skill_name) {
            return list.clone();
        }
    }
    // Fixed known official historical release manifests (v1 & v2 schema releases)
    match skill_name {
        "pov-plan-only" => vec![
            // v0.29.1 historical manifest (before macOS codex_review_dispatcher.py)
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "31dd8a76c49e903abefecf3b50ef753fa441f3e3a694ec66502681b5d4425c26".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "c9b07d3bc219077a1b1eac7d7e99d839a7082326d52691cbbc9fae55b0690a98".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/plan_cas_helper.py".to_string(),
                    content: String::new(),
                    sha256: "982da58d7e7dbe0446cf9e2e014d621ff86b42aabc11ab70eee452b2402227c1".to_string(),
                },
            ],
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "78b41864b5c3af244ac9605ae48151704764c325499ee7a325df5656f1da36da".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "ef8a38731bc26bcf0c8a14d5d54d2fbcba9f0cf94ede6b5e13f6c3d765f487b8".to_string(),
                },
            ],
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "649d2e96decf69ba8f41a6eabc0a5c3fc318462e0f60fb8e5f8106640887299b".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "ef8a38731bc26bcf0c8a14d5d54d2fbcba9f0cf94ede6b5e13f6c3d765f487b8".to_string(),
                },
            ],
            // v0.28.3 Phase L file-based 4-file manifest
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "e588a257158f8a7339e5e20fe9b81fe81e77d7c06620212d85c709db6bec9a02".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "ef8a38731bc26bcf0c8a14d5d54d2fbcba9f0cf94ede6b5e13f6c3d765f487b8".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/plan_cas_helper.py".to_string(),
                    content: String::new(),
                    sha256: "1b9c175364301ec65f23c19d9e10956cfd88408d88a94cc316e62af2853e5a71".to_string(),
                },
            ],
            // v0.26.2 §13 official historical release manifest
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "96fb144e5af78dcbb9ab43a88444c522c062b3579d3a2705e45caccaacda36c1".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "f087c8937b24daf2bac3c2ba1287b67565405eff3d73a491fbde3b596293dbef".to_string(),
                },
            ],
            // v0.26.2 §21 intermediate development manifest
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "50b59d98c43ddc50b54401b3b30d1d0496c2d7ce78934436f904183bf99cde8e".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "07bac054e5488d8e7ea06c6475f8412b5d2f221b75e966af30061aaf1bc41af9".to_string(),
                },
            ],
        ],
        "pov-build-review" => vec![
            // v0.29.1 historical manifest (before macOS codex_review_dispatcher.py)
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "43e238bde22bbc76b815d0702e7ffa4af11e614dab38f27383b1273b8bdde746".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "c9b07d3bc219077a1b1eac7d7e99d839a7082326d52691cbbc9fae55b0690a98".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/plan_cas_helper.py".to_string(),
                    content: String::new(),
                    sha256: "982da58d7e7dbe0446cf9e2e014d621ff86b42aabc11ab70eee452b2402227c1".to_string(),
                },
            ],
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "0ef4c0e94b7d0f0ac33e26e22b31eeea7416d5ab7ab0b2150c97dc73de3268de".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "ef8a38731bc26bcf0c8a14d5d54d2fbcba9f0cf94ede6b5e13f6c3d765f487b8".to_string(),
                },
            ],
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "7a463717394c39cd8c549f738e0345d07598c0d00946e03d6d36984c497bda59".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "ef8a38731bc26bcf0c8a14d5d54d2fbcba9f0cf94ede6b5e13f6c3d765f487b8".to_string(),
                },
            ],
            // v0.26.2 §13 official historical release manifest
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "1b8b62a5bd652edb60609578dcdb035fa287991e993d631321b8099cfc3f60e7".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "f087c8937b24daf2bac3c2ba1287b67565405eff3d73a491fbde3b596293dbef".to_string(),
                },
            ],
            // v0.26.2 §21 intermediate development manifest
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "0d8fdc2e99d746df20d1921389b078d514ad356ffa1705194a99dd2d1a706571".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "07bac054e5488d8e7ea06c6475f8412b5d2f221b75e966af30061aaf1bc41af9".to_string(),
                },
            ],
        ],
        "pov-full-cycle" => vec![
            // v0.29.1 historical manifest (before macOS codex_review_dispatcher.py)
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "8c64faa834d41fbca22a5231bb3b0e9a3320a2059c6a4fcee67fcf6f1a4d77cf".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "c9b07d3bc219077a1b1eac7d7e99d839a7082326d52691cbbc9fae55b0690a98".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/plan_cas_helper.py".to_string(),
                    content: String::new(),
                    sha256: "982da58d7e7dbe0446cf9e2e014d621ff86b42aabc11ab70eee452b2402227c1".to_string(),
                },
            ],
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "18aed681e4f9276594b35565d2fc8171bdc54ee3ca4006d40b3d3afae30ec050".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "ef8a38731bc26bcf0c8a14d5d54d2fbcba9f0cf94ede6b5e13f6c3d765f487b8".to_string(),
                },
            ],
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "08fedeb4cae2234df9c20304dc735d0f8232debd25fa3a6149f87acfbdf323b1".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "ef8a38731bc26bcf0c8a14d5d54d2fbcba9f0cf94ede6b5e13f6c3d765f487b8".to_string(),
                },
            ],
            // v0.26.2 §13 official historical release manifest
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "227c50344394dcaf61e56c09881e71c5400778962296acbaf168fe32ebdcaa44".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "f087c8937b24daf2bac3c2ba1287b67565405eff3d73a491fbde3b596293dbef".to_string(),
                },
            ],
            // v0.26.2 §21 intermediate development manifest
            vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: String::new(),
                    sha256: "6f1ee941f3a2cc71a798df6114d6c08c29a94335ad41ee5ae946383e85b9afee".to_string(),
                },
                SkillFileManifest {
                    relative_path: "agents/openai.yaml".to_string(),
                    content: String::new(),
                    sha256: "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed".to_string(),
                },
                SkillFileManifest {
                    relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                    content: String::new(),
                    sha256: "07bac054e5488d8e7ea06c6475f8412b5d2f221b75e966af30061aaf1bc41af9".to_string(),
                },
            ],
        ],
        _ => vec![],
    }
}

pub fn get_skill_template_content(skill_name: &str) -> Option<String> {
    match skill_name {
        "pov-plan-only" => Some(POV_PLAN_ONLY_SKILL_MD.to_string()),
        "pov-build-review" => Some(POV_BUILD_REVIEW_SKILL_MD.to_string()),
        "pov-full-cycle" => Some(POV_FULL_CYCLE_SKILL_MD.to_string()),
        _ => None,
    }
}

pub fn get_template_manifest(skill_name: &str) -> Result<Vec<SkillFileManifest>, String> {
    match skill_name {
        "pov-plan-only" => Ok(vec![
            SkillFileManifest {
                relative_path: "SKILL.md".to_string(),
                content: POV_PLAN_ONLY_SKILL_MD.to_string(),
                sha256: compute_sha256(POV_PLAN_ONLY_SKILL_MD.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "agents/openai.yaml".to_string(),
                content: POV_PLAN_ONLY_OPENAI_YAML.to_string(),
                sha256: compute_sha256(POV_PLAN_ONLY_OPENAI_YAML.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                content: CODEX_REVIEW_DISPATCHER_PS1.to_string(),
                sha256: compute_sha256(CODEX_REVIEW_DISPATCHER_PS1.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/codex_review_dispatcher.py".to_string(),
                content: CODEX_REVIEW_DISPATCHER_PY.to_string(),
                sha256: compute_sha256(CODEX_REVIEW_DISPATCHER_PY.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/plan_cas_helper.py".to_string(),
                content: POV_PLAN_ONLY_CAS_HELPER_PY.to_string(),
                sha256: compute_sha256(POV_PLAN_ONLY_CAS_HELPER_PY.as_bytes()),
            },
        ]),
        "pov-build-review" => Ok(vec![
            SkillFileManifest {
                relative_path: "SKILL.md".to_string(),
                content: POV_BUILD_REVIEW_SKILL_MD.to_string(),
                sha256: compute_sha256(POV_BUILD_REVIEW_SKILL_MD.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "agents/openai.yaml".to_string(),
                content: POV_BUILD_REVIEW_OPENAI_YAML.to_string(),
                sha256: compute_sha256(POV_BUILD_REVIEW_OPENAI_YAML.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                content: CODEX_REVIEW_DISPATCHER_PS1.to_string(),
                sha256: compute_sha256(CODEX_REVIEW_DISPATCHER_PS1.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/codex_review_dispatcher.py".to_string(),
                content: CODEX_REVIEW_DISPATCHER_PY.to_string(),
                sha256: compute_sha256(CODEX_REVIEW_DISPATCHER_PY.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/plan_cas_helper.py".to_string(),
                content: POV_PLAN_ONLY_CAS_HELPER_PY.to_string(),
                sha256: compute_sha256(POV_PLAN_ONLY_CAS_HELPER_PY.as_bytes()),
            },
        ]),
        "pov-full-cycle" => Ok(vec![
            SkillFileManifest {
                relative_path: "SKILL.md".to_string(),
                content: POV_FULL_CYCLE_SKILL_MD.to_string(),
                sha256: compute_sha256(POV_FULL_CYCLE_SKILL_MD.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "agents/openai.yaml".to_string(),
                content: POV_FULL_CYCLE_OPENAI_YAML.to_string(),
                sha256: compute_sha256(POV_FULL_CYCLE_OPENAI_YAML.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/codex-review-dispatcher.ps1".to_string(),
                content: CODEX_REVIEW_DISPATCHER_PS1.to_string(),
                sha256: compute_sha256(CODEX_REVIEW_DISPATCHER_PS1.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/codex_review_dispatcher.py".to_string(),
                content: CODEX_REVIEW_DISPATCHER_PY.to_string(),
                sha256: compute_sha256(CODEX_REVIEW_DISPATCHER_PY.as_bytes()),
            },
            SkillFileManifest {
                relative_path: "scripts/plan_cas_helper.py".to_string(),
                content: POV_PLAN_ONLY_CAS_HELPER_PY.to_string(),
                sha256: compute_sha256(POV_PLAN_ONLY_CAS_HELPER_PY.as_bytes()),
            },
        ]),
        _ => Err(format!("Unknown skill: {skill_name}")),
    }
}

pub fn preview_codex_skill_repair_at(skills_dir: &Path, skill_name: &str) -> Result<CodexSkillRepairPlan, String> {
    collect_repair_plan(skills_dir, skill_name).map(|(plan, _)| plan)
}

fn copy_skill_tree(source: &Path, destination: &Path) -> Result<Vec<SkillTreeRecord>, String> {
    let records = collect_skill_tree(source)?;
    std::fs::create_dir_all(destination).map_err(|e| format!("Cannot create skill backup tree: {e}"))?;
    for record in &records {
        let src = source.join(&record.relative_path);
        let dst = destination.join(&record.relative_path);
        if record.kind == "directory" {
            std::fs::create_dir_all(&dst).map_err(|e| format!("Cannot back up skill directory {}: {e}", record.relative_path))?;
        } else {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("Cannot create backup parent: {e}"))?;
            }
            std::fs::copy(&src, &dst).map_err(|e| format!("Cannot back up skill file {}: {e}", record.relative_path))?;
            let copied = std::fs::read(&dst).map_err(|e| format!("Cannot verify backup file {}: {e}", record.relative_path))?;
            if compute_sha256(&copied) != record.sha256 {
                return Err(format!("Backup hash verification failed: {}", record.relative_path));
            }
        }
    }
    Ok(records)
}

fn safe_skill_relative_path(relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path.components().any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err(format!("Unsafe skill-relative path: {relative}"));
    }
    Ok(path.to_path_buf())
}

fn replace_skill_file(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        create_dir_all_checked(parent)?;
    }
    if std::fs::symlink_metadata(target).is_ok_and(|metadata| is_symlink_or_reparse(&metadata)) {
        return Err(format!("Refusing to replace a symlink or reparse point: {}", target.display()));
    }
    let temp = target.with_file_name(format!("{}.staged-{}", target.file_name().unwrap_or_default().to_string_lossy(), Uuid::new_v4()));
    std::fs::write(&temp, bytes).map_err(|e| format!("Cannot stage skill file {}: {e}", target.display()))?;
    #[cfg(windows)]
    if target.exists() {
        std::fs::remove_file(target).map_err(|e| format!("Cannot replace skill file {}: {e}", target.display()))?;
    }
    if let Err(error) = std::fs::rename(&temp, target) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("Cannot atomically install skill file {}: {error}", target.display()));
    }
    let read_back = std::fs::read(target).map_err(|e| format!("Cannot verify installed skill file {}: {e}", target.display()))?;
    if compute_sha256(&read_back) != compute_sha256(bytes) {
        return Err(format!("Installed skill file verification failed: {}", target.display()));
    }
    Ok(())
}

fn verify_approved_file_state(skill_dir: &Path, file: &CodexSkillRepairFile) -> Result<(), String> {
    let relative = safe_skill_relative_path(&file.relative_path)?;
    let target = skill_dir.join(relative);
    validate_no_reparse_components(&target)?;
    match (&file.installed_sha256, std::fs::symlink_metadata(&target)) {
        (Some(expected), Ok(metadata)) if metadata.is_file() && !is_symlink_or_reparse(&metadata) => {
            let bytes = std::fs::read(&target)
                .map_err(|e| format!("Cannot recheck approved file {}: {e}", file.relative_path))?;
            if compute_sha256(&bytes) != *expected {
                return Err(format!("Managed file changed after approval: {}", file.relative_path));
            }
        }
        (None, Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
        (Some(_), Ok(_)) => return Err(format!("Managed file type changed after approval: {}", file.relative_path)),
        (None, Ok(_)) => return Err(format!("Managed file appeared after approval: {}", file.relative_path)),
        (_, Err(error)) => return Err(format!("Cannot recheck approved file {}: {error}", file.relative_path)),
    }
    Ok(())
}

fn rollback_skill_repair(skill_dir: &Path, backup_tree: &Path, journal: &SkillTransactionJournal) -> Result<(), String> {
    let mut failures = Vec::new();
    for relative in journal.files_replaced.iter().rev() {
        let relative_path = match safe_skill_relative_path(relative) {
            Ok(path) => path,
            Err(error) => { failures.push(error); continue; }
        };
        let backup = backup_tree.join(&relative_path);
        let target = skill_dir.join(&relative_path);
        if let Err(error) = validate_no_reparse_components(&target) {
            failures.push(error);
            continue;
        }
        let Some(expected_post_hash) = journal.rollback_expected_sha256.get(relative) else {
            failures.push(format!("Rollback journal lacks an expected post-repair state for {relative}"));
            continue;
        };
        let current_hash = match std::fs::symlink_metadata(&target) {
            Ok(metadata) if is_symlink_or_reparse(&metadata) => {
                failures.push(format!("Refusing to overwrite a path changed to a symlink: {relative}"));
                continue;
            }
            Ok(metadata) if metadata.is_file() => match std::fs::read(&target) {
                Ok(bytes) => Some(compute_sha256(&bytes)),
                Err(error) => { failures.push(format!("Cannot inspect current {relative}: {error}")); continue; }
            },
            Ok(metadata) if metadata.is_dir() => {
                match collect_skill_tree(skill_dir) {
                    Ok(records) => Some(tree_subdigest(&records, relative)),
                    Err(error) => { failures.push(error); continue; }
                }
            }
            Ok(_) => { failures.push(format!("Unsupported current path type for {relative}")); continue; }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => { failures.push(format!("Cannot inspect current {relative}: {error}")); continue; }
        };
        let backup_hash = match std::fs::symlink_metadata(&backup) {
            Ok(metadata) if metadata.is_file() => std::fs::read(&backup).ok().map(|bytes| compute_sha256(&bytes)),
            Ok(metadata) if metadata.is_dir() => collect_skill_tree(backup_tree).ok().map(|records| tree_subdigest(&records, relative)),
            _ => None,
        };
        if current_hash == backup_hash {
            // The repair had not changed this entry, or an earlier rollback already restored it.
            continue;
        }
        if current_hash != *expected_post_hash {
            failures.push(format!("Preserved externally changed entry during rollback: {relative}"));
            continue;
        }
        if backup.is_dir() {
            if let Err(error) = create_dir_all_checked(&target) { failures.push(error); }
        } else if backup.is_file() {
            if let Some(parent) = target.parent() {
                if let Err(error) = create_dir_all_checked(parent) { failures.push(error); continue; }
            }
            match std::fs::read(&backup).and_then(|bytes| {
                #[cfg(windows)]
                if target.exists() { std::fs::remove_file(&target)?; }
                std::fs::write(&target, bytes)
            }) {
                Ok(()) => {}
                Err(error) => failures.push(format!("Cannot restore {}: {error}", relative)),
            }
        } else if target.is_file() {
            if let Err(error) = std::fs::remove_file(&target) { failures.push(format!("Cannot remove newly added {}: {error}", relative)); }
        } else if target.is_dir() && !backup.exists() {
            if let Err(error) = std::fs::remove_dir_all(&target) { failures.push(format!("Cannot restore directory {}: {error}", relative)); }
        }
    }
    if failures.is_empty() { Ok(()) } else { Err(failures.join("; ")) }
}

pub fn repair_codex_skill_at(
    skills_dir: &Path,
    skill_name: &str,
    expected_plan_sha256: &str,
    expected_backup_path: &str,
    approved_remove_entries: &[String],
) -> Result<CodexSkillRepairResult, String> {
    let _guard = CODEX_SKILL_REPAIR_MUTEX.lock().map_err(|_| "Skill repair lock is poisoned".to_string())?;
    let _file_lock = acquire_skill_mutation_lock(skills_dir, skill_name)?;
    let (plan, original_records) = collect_repair_plan(skills_dir, skill_name)?;
    if plan.plan_sha256 != expected_plan_sha256 {
        return Err("Skill files or template changed after preview; run preview again.".to_string());
    }
    let status = inspect_codex_skill_status(skills_dir, skill_name);
    if status.state != CodexSkillState::ProtectedConflict {
        return Err(format!("Repair is available only for ProtectedConflict (current state: {:?}).", status.state));
    }
    let approved: std::collections::HashSet<_> = approved_remove_entries.iter().cloned().collect();
    if approved.len() != approved_remove_entries.len()
        || approved.iter().any(|path| !plan.unmanaged_entries.iter().any(|entry| &entry.relative_path == path))
    {
        return Err("Deletion approval contains an entry outside the preview.".to_string());
    }
    let skill_dir = skills_dir.join(skill_name);
    let backup_dir = PathBuf::from(expected_backup_path);
    let backup_root = get_backups_dir(skills_dir);
    let expected_name_prefix = format!("{skill_name}-{}-", &plan.plan_sha256[..12]);
    let backup_name = backup_dir.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let valid_backup_id = backup_name
        .strip_prefix(&expected_name_prefix)
        .and_then(|suffix| suffix.strip_suffix("-repair-backup"))
        .and_then(|value| Uuid::parse_str(value).ok())
        .is_some();
    if !backup_dir.starts_with(&backup_root) || backup_dir.parent() != Some(backup_root.as_path()) || !valid_backup_id {
        return Err("Repair backup path escaped the managed backup directory.".to_string());
    }
    validate_no_reparse_components(skills_dir)?;
    create_dir_all_checked(&backup_root)?;
    if std::fs::symlink_metadata(&backup_dir).is_ok() {
        return Err(format!("Repair backup already exists: {}", backup_dir.display()));
    }
    std::fs::create_dir(&backup_dir).map_err(|e| format!("Cannot create repair backup: {e}"))?;
    validate_no_reparse_components(&backup_dir)?;
    let backup_tree = backup_dir.join("skill-tree");
    let backed_up_records = match copy_skill_tree(&skill_dir, &backup_tree) {
        Ok(records) => records,
        Err(error) => return Err(format!("Skill repair stopped before changes; backup failed: {error}")),
    };
    if serde_json::to_vec(&backed_up_records).ok() != serde_json::to_vec(&original_records).ok() {
        return Err("Skill changed while the backup was being created; no repair was applied.".to_string());
    }
    let template = get_template_manifest(skill_name)?;
    let backup_metadata = serde_json::json!({
        "skill_name": skill_name,
        "plan_sha256": plan.plan_sha256,
        "template": template.iter().map(|file| (&file.relative_path, &file.sha256)).collect::<Vec<_>>(),
        "tree": backed_up_records,
    });
    let metadata_bytes = serde_json::to_vec_pretty(&backup_metadata).map_err(|e| format!("Cannot serialize repair backup manifest: {e}"))?;
    std::fs::write(backup_dir.join("backup-manifest.json"), metadata_bytes)
        .map_err(|e| format!("Cannot write repair backup manifest: {e}"))?;

    let mut changed_paths: Vec<String> = plan.files.iter().filter(|file| file.action != "keep").map(|file| file.relative_path.clone()).collect();
    for extra in &plan.unmanaged_entries {
        if approved.contains(&extra.relative_path) {
            changed_paths.push(extra.relative_path.clone());
            if extra.is_directory {
                changed_paths.extend(original_records.iter().filter(|record| record.relative_path.starts_with(&format!("{}/", extra.relative_path))).map(|record| record.relative_path.clone()));
            }
        }
    }
    changed_paths.sort();
    changed_paths.dedup();
    let journal = SkillTransactionJournal {
        skill_name: skill_name.to_string(),
        backup_dir: backup_dir.to_string_lossy().to_string(),
        started_at: chrono::Utc::now().to_rfc3339(),
        files_replaced: changed_paths,
        rollback_expected_sha256: plan.files.iter().filter(|file| file.action != "keep")
            .map(|file| (file.relative_path.clone(), Some(file.template_sha256.clone())))
            .chain(plan.unmanaged_entries.iter().filter(|extra| approved.contains(&extra.relative_path))
                .flat_map(|extra| std::iter::once(extra.relative_path.clone()).chain(
                    if extra.is_directory {
                        original_records.iter().filter(|record| record.relative_path.starts_with(&format!("{}/", extra.relative_path))).map(|record| record.relative_path.clone()).collect::<Vec<_>>().into_iter()
                    } else { Vec::new().into_iter() }
                ))
                .map(|relative| (relative, None)))
            .collect(),
        completed: false,
    };
    let journal_path = get_journal_path(&skill_dir);
    let journal_bytes = serde_json::to_vec_pretty(&journal).map_err(|e| format!("Cannot serialize repair journal: {e}"))?;
    std::fs::write(&journal_path, journal_bytes).map_err(|e| format!("Cannot create repair journal: {e}"))?;

    let apply_result = (|| -> Result<Vec<String>, String> {
        for file in &plan.files {
            if file.action == "keep" { continue; }
            verify_approved_file_state(&skill_dir, file)?;
            let managed = template.iter().find(|candidate| candidate.relative_path == file.relative_path)
                .ok_or_else(|| format!("Template file disappeared from repair manifest: {}", file.relative_path))?;
            let relative = safe_skill_relative_path(&file.relative_path)?;
            let target = skill_dir.join(relative);
            validate_no_reparse_components(&target)?;
            replace_skill_file(&target, managed.content.as_bytes())?;
        }
        let mut removed = Vec::new();
        for extra in &plan.unmanaged_entries {
            if !approved.contains(&extra.relative_path) { continue; }
            let relative = safe_skill_relative_path(&extra.relative_path)?;
            let target = skill_dir.join(relative);
            let current_records = collect_skill_tree(&skill_dir)?;
            let current_digest = if extra.is_directory { tree_subdigest(&current_records, &extra.relative_path) }
                else { current_records.iter().find(|record| record.relative_path == extra.relative_path).map(|record| record.sha256.clone()).unwrap_or_default() };
            if current_digest != extra.sha256 {
                return Err(format!("Unmanaged entry changed after approval: {}", extra.relative_path));
            }
            if extra.is_directory {
                std::fs::remove_dir_all(&target).map_err(|e| format!("Cannot remove approved entry {}: {e}", extra.relative_path))?;
            } else {
                std::fs::remove_file(&target).map_err(|e| format!("Cannot remove approved entry {}: {e}", extra.relative_path))?;
            }
            removed.push(extra.relative_path.clone());
        }
        let status = inspect_codex_skill_status_inner(skills_dir, skill_name, false);
        if status.state != CodexSkillState::Installed {
            return Err(format!("Repair did not restore a managed state (result: {:?}).", status.state));
        }
        Ok(removed)
    })();

    match apply_result {
        Ok(removed_entries) => {
            std::fs::remove_file(&journal_path).map_err(|e| format!("Repair completed but transaction journal could not be cleared: {e}"))?;
            Ok(CodexSkillRepairResult {
                skill: inspect_codex_skill_status(skills_dir, skill_name),
                backup_path: backup_dir.to_string_lossy().to_string(),
                removed_entries,
            })
        }
        Err(error) => {
            match rollback_skill_repair(&skill_dir, &backup_tree, &journal) {
                Ok(()) => {
                    match std::fs::remove_file(&journal_path) {
                        Ok(()) => Err(format!("Skill repair failed and original files were restored: {error}")),
                        Err(journal_error) => Err(format!("Skill repair files were restored, but the recovery journal could not be cleared: {error}; {journal_error}")),
                    }
                }
                Err(rollback_error) => Err(format!("Skill repair failed: {error}; rollback incomplete: {rollback_error}; restore from {}", backup_dir.display())),
            }
        }
    }
}

pub fn resolve_codex_user_skills_dir() -> Result<PathBuf, String> {
    // Resolve user home without confusing with CODEX_HOME
    #[cfg(windows)]
    {
        let userprofile = std::env::var_os("USERPROFILE");
        let homedrive = std::env::var_os("HOMEDRIVE");
        let homepath = std::env::var_os("HOMEPATH");

        let resolved_profile = userprofile.map(PathBuf::from);
        let resolved_combo = match (homedrive, homepath) {
            (Some(d), Some(p)) => Some(PathBuf::from(d).join(p)),
            _ => None,
        };

        let home = match (resolved_profile, resolved_combo) {
            (Some(p1), Some(p2)) => {
                if p1 == p2 || p1.to_string_lossy().to_lowercase() == p2.to_string_lossy().to_lowercase() {
                    p1
                } else {
                    return Err(format!(
                        "Ambiguous user home resolution on Windows: USERPROFILE='{}', HOMEDRIVE+HOMEPATH='{}'",
                        p1.display(),
                        p2.display()
                    ));
                }
            }
            (Some(p), None) => p,
            (None, Some(p)) => p,
            (None, None) => return Err("Unable to determine Windows user home directory (%USERPROFILE% not set)".to_string()),
        };

        Ok(home.join(".agents").join("skills"))
    }

    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            Ok(PathBuf::from(home).join(".agents").join("skills"))
        } else {
            Err("Unable to determine user home directory ($HOME not set)".to_string())
        }
    }
}

pub fn get_backups_dir(skills_dir: &Path) -> PathBuf {
    get_poverello_backup_root(skills_dir).join("updates")
}

pub fn get_quarantined_backups_dir(skills_dir: &Path) -> PathBuf {
    get_poverello_backup_root(skills_dir).join("quarantined")
}

pub fn get_poverello_backup_root(skills_dir: &Path) -> PathBuf {
    skills_dir
        .parent()
        .unwrap_or(skills_dir)
        .join("backups")
        .join("poverello")
}

pub fn get_journal_path(skill_dir: &Path) -> PathBuf {
    skill_dir.join(".poverello_journal.json")
}

fn check_symlink_or_reparse(path: &Path) -> bool {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x00000400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return true;
            }
        }
        meta.file_type().is_symlink()
    } else {
        false
    }
}

#[cfg(target_os = "macos")]
fn is_macos_system_root_symlink(path: &Path) -> bool {
    let expected_target = match path.to_str() {
        Some("/var") => "private/var",
        Some("/tmp") => "private/tmp",
        Some("/etc") => "private/etc",
        _ => return false,
    };
    let is_symlink = std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    if !is_symlink {
        return false;
    }
    std::fs::read_link(path)
        .map(|target| {
            let s = target.to_string_lossy();
            s == expected_target || s == format!("/{expected_target}")
        })
        .unwrap_or(false)
}

fn validate_no_reparse_components(path: &Path) -> Result<(), String> {
    let components: Vec<_> = path.ancestors().collect();
    for component in components.into_iter().rev() {
        match std::fs::symlink_metadata(component) {
            Ok(metadata) if is_symlink_or_reparse(&metadata) => {
                #[cfg(target_os = "macos")]
                if is_macos_system_root_symlink(component) {
                    continue;
                }
                return Err(format!("Path contains a symlink or reparse point: {}", component.display()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("Cannot inspect path {}: {error}", component.display())),
        }
    }
    Ok(())
}

fn create_dir_all_checked(path: &Path) -> Result<(), String> {
    validate_no_reparse_components(path)?;
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !is_symlink_or_reparse(&metadata) => Ok(()),
        Ok(_) => Err(format!("Backup path is not a safe directory: {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .ok_or_else(|| format!("Backup path has no parent: {}", path.display()))?;
            create_dir_all_checked(parent)?;
            std::fs::create_dir(path).map_err(|e| format!("Failed to create directory {}: {e}", path.display()))?;
            validate_no_reparse_components(path)
        }
        Err(error) => Err(format!("Cannot inspect backup path {}: {error}", path.display())),
    }
}

#[derive(Debug, Clone, Serialize)]
struct SkillTreeRecord {
    relative_path: String,
    kind: &'static str,
    sha256: String,
    size: u64,
}

#[derive(Serialize)]
struct SkillRepairHashInput<'a> {
    skill_name: &'a str,
    skill_path: &'a str,
    tree: &'a [SkillTreeRecord],
    template: Vec<(&'a str, &'a str)>,
    unmanaged: &'a [CodexSkillRepairExtra],
}

fn collect_skill_tree(skill_dir: &Path) -> Result<Vec<SkillTreeRecord>, String> {
    const MAX_TREE_ENTRIES: usize = 512;
    const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
    validate_no_reparse_components(skill_dir)?;
    let mut records = Vec::new();
    let mut dirs = vec![skill_dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let mut entries = std::fs::read_dir(&dir)
            .map_err(|e| format!("Cannot read skill directory {}: {e}", dir.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Cannot read skill entry: {e}"))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path)
                .map_err(|e| format!("Cannot inspect skill entry {}: {e}", path.display()))?;
            if is_symlink_or_reparse(&metadata) {
                return Err(format!("Skill contains a symlink or reparse point: {}", path.display()));
            }
            let relative = path
                .strip_prefix(skill_dir)
                .map_err(|_| "Skill entry escaped its managed directory.".to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            if metadata.is_dir() {
                records.push(SkillTreeRecord {
                    relative_path: relative,
                    kind: "directory",
                    sha256: String::new(),
                    size: 0,
                });
                dirs.push(path);
            } else if metadata.is_file() {
                if metadata.len() > MAX_FILE_BYTES {
                    return Err(format!("Skill file exceeds the safe size limit: {}", path.display()));
                }
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("Cannot read skill file {}: {e}", path.display()))?;
                records.push(SkillTreeRecord {
                    relative_path: relative,
                    kind: "file",
                    sha256: compute_sha256(&bytes),
                    size: metadata.len(),
                });
            } else {
                return Err(format!("Unsupported skill filesystem entry: {}", path.display()));
            }
            if records.len() > MAX_TREE_ENTRIES {
                return Err("Skill contains too many entries to safely repair.".to_string());
            }
        }
    }
    records.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(records)
}

fn is_ignorable_python_cache(records: &[SkillTreeRecord]) -> bool {
    let root = "scripts/__pycache__";
    let Some(cache_dir) = records.iter().find(|item| item.relative_path == root && item.kind == "directory") else {
        return false;
    };
    let _ = cache_dir;
    let descendants: Vec<_> = records
        .iter()
        .filter(|item| item.relative_path.starts_with("scripts/__pycache__/"))
        .collect();
    !descendants.is_empty()
        && descendants.iter().all(|item| {
            item.kind == "file"
                && item.relative_path.matches('/').count() == 2
                && item.relative_path.ends_with(".pyc")
        })
}

fn tree_subdigest(records: &[SkillTreeRecord], prefix: &str) -> String {
    let selected: Vec<_> = records
        .iter()
        .filter(|item| item.relative_path == prefix || item.relative_path.starts_with(&format!("{prefix}/")))
        .collect();
    let bytes = serde_json::to_vec(&selected).unwrap_or_default();
    compute_sha256(&bytes)
}

fn collect_repair_plan(skills_dir: &Path, skill_name: &str) -> Result<(CodexSkillRepairPlan, Vec<SkillTreeRecord>), String> {
    if !SKILL_NAMES.contains(&skill_name) {
        return Err(format!("Unknown managed Codex skill: {skill_name}"));
    }
    let skill_dir = skills_dir.join(skill_name);
    if !skill_dir.is_dir() {
        return Err("Skill directory is not installed.".to_string());
    }
    if check_symlink_or_reparse(&skill_dir) {
        return Err("Skill directory is a symlink or reparse point.".to_string());
    }
    if get_journal_path(&skill_dir).exists() {
        return Err("Skill has an unfinished transaction; restore it before repair.".to_string());
    }
    validate_no_reparse_components(skills_dir)?;
    let template = get_template_manifest(skill_name)?;
    let records = collect_skill_tree(&skill_dir)?;
    let cache_is_ignorable = is_ignorable_python_cache(&records);
    let mut expected_dirs = std::collections::HashSet::new();
    for file in &template {
        let mut parent = Path::new(&file.relative_path).parent();
        while let Some(path) = parent {
            if path.as_os_str().is_empty() {
                break;
            }
            expected_dirs.insert(path.to_string_lossy().replace('\\', "/"));
            parent = path.parent();
        }
    }
    let actual: HashMap<_, _> = records
        .iter()
        .filter(|item| item.kind == "file")
        .map(|item| (item.relative_path.as_str(), item.sha256.as_str()))
        .collect();
    let mut files = Vec::new();
    for managed in &template {
        let current = actual.get(managed.relative_path.as_str()).copied();
        let action = match current {
            None => "add",
            Some(hash) if hash != managed.sha256 => "replace",
            Some(_) => "keep",
        };
        files.push(CodexSkillRepairFile {
            relative_path: managed.relative_path.clone(),
            action: action.to_string(),
            installed_sha256: current.map(str::to_string),
            template_sha256: managed.sha256.clone(),
        });
    }
    let managed_names: std::collections::HashSet<_> = template.iter().map(|item| item.relative_path.as_str()).collect();
    let mut unmanaged_entries = Vec::new();
    for item in &records {
        if managed_names.contains(item.relative_path.as_str()) || expected_dirs.contains(&item.relative_path) {
            continue;
        }
        if cache_is_ignorable
            && (item.relative_path == "scripts/__pycache__" || item.relative_path.starts_with("scripts/__pycache__/"))
        {
            continue;
        }
        if unmanaged_entries.iter().any(|parent: &CodexSkillRepairExtra| {
            item.relative_path.starts_with(&format!("{}/", parent.relative_path))
        }) {
            continue;
        }
        unmanaged_entries.push(CodexSkillRepairExtra {
            relative_path: item.relative_path.clone(),
            is_directory: item.kind == "directory",
            sha256: if item.kind == "directory" { tree_subdigest(&records, &item.relative_path) } else { item.sha256.clone() },
        });
    }
    unmanaged_entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    let skill_path = skill_dir.to_string_lossy().to_string();
    let template_hashes: Vec<_> = template.iter().map(|item| (item.relative_path.as_str(), item.sha256.as_str())).collect();
    let payload = SkillRepairHashInput {
        skill_name,
        skill_path: &skill_path,
        tree: &records,
        template: template_hashes,
        unmanaged: &unmanaged_entries,
    };
    let plan_sha256 = compute_sha256(&serde_json::to_vec(&payload).map_err(|e| format!("Cannot hash repair plan: {e}"))?);
    let backup_path = get_backups_dir(skills_dir)
        .join(format!("{skill_name}-{:.12}-{}-repair-backup", plan_sha256, Uuid::new_v4()))
        .to_string_lossy()
        .to_string();
    Ok((CodexSkillRepairPlan { skill_name: skill_name.to_string(), skill_path, plan_sha256, files, unmanaged_entries, backup_path }, records))
}

#[cfg(windows)]
fn is_symlink_or_reparse(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x00000400;
    (metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 || metadata.file_type().is_symlink()
}

#[cfg(not(windows))]
fn is_symlink_or_reparse(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

pub fn inspect_codex_skill_status(skills_dir: &Path, skill_name: &str) -> CodexSkillItemInfo {
    inspect_codex_skill_status_inner(skills_dir, skill_name, true)
}

fn inspect_codex_skill_status_inner(skills_dir: &Path, skill_name: &str, check_journal: bool) -> CodexSkillItemInfo {
    let skill_dir = skills_dir.join(skill_name);
    let path_str = skill_dir.to_string_lossy().to_string();

    let display_name = match skill_name {
        "pov-plan-only" => "Plan Only (/pov-plan-only)",
        "pov-build-review" => "Build & Review (/pov-build-review)",
        "pov-full-cycle" => "Full Cycle (/pov-full-cycle)",
        _ => skill_name,
    }
    .to_string();

    let description = match skill_name {
        "pov-plan-only" => "計画作成と独立計画レビュー専用Skill（承認後停止）",
        "pov-build-review" => "承認済み計画に基づく実装・テスト・独立実装レビューSkill",
        "pov-full-cycle" => "計画から実装・レビュー・是正までのフルサイクル管理Skill（最大3サイクル）",
        _ => "",
    }
    .to_string();

    // Check if recovery journal exists
    let journal_path = get_journal_path(&skill_dir);
    if check_journal && journal_path.is_file() {
        return CodexSkillItemInfo {
            name: skill_name.to_string(),
            display_name,
            description,
            state: CodexSkillState::RecoveryRequired,
            path: path_str,
            discovery_verified: false,
            detail_message: Some("An interrupted operation was detected. Recovery required.".to_string()),
            has_backup: true,
        };
    }

    if !skill_dir.exists() {
        return CodexSkillItemInfo {
            name: skill_name.to_string(),
            display_name,
            description,
            state: CodexSkillState::NotInstalled,
            path: path_str,
            discovery_verified: false,
            detail_message: None,
            has_backup: false,
        };
    }

    if check_symlink_or_reparse(&skill_dir) {
        return CodexSkillItemInfo {
            name: skill_name.to_string(),
            display_name,
            description,
            state: CodexSkillState::Blocked,
            path: path_str,
            discovery_verified: false,
            detail_message: Some("Directory is a symlink or reparse point. Modifications blocked.".to_string()),
            has_backup: false,
        };
    }

    let manifest = match get_template_manifest(skill_name) {
        Ok(m) => m,
        Err(e) => {
            return CodexSkillItemInfo {
                name: skill_name.to_string(),
                display_name,
                description,
                state: CodexSkillState::Blocked,
                path: path_str,
                discovery_verified: false,
                detail_message: Some(e),
                has_backup: false,
            };
        }
    };

    // A validated Python bytecode cache is runtime-generated and is not a managed skill payload.
    let cache_is_ignorable = collect_skill_tree(&skill_dir)
        .map(|records| is_ignorable_python_cache(&records))
        .unwrap_or(false);

    // Scan actual directory files
    let mut actual_files = HashMap::new();
    let mut unknown_entries = Vec::new();

    let mut dirs_to_visit = vec![skill_dir.clone()];
    while let Some(current_dir) = dirs_to_visit.pop() {
        let entries = match std::fs::read_dir(&current_dir) {
            Ok(e) => e,
            Err(_) => {
                return CodexSkillItemInfo {
                    name: skill_name.to_string(),
                    display_name,
                    description,
                    state: CodexSkillState::Blocked,
                    path: path_str,
                    discovery_verified: false,
                    detail_message: Some("Cannot read directory".to_string()),
                    has_backup: false,
                };
            }
        };

        for entry in entries.flatten() {
            let p = entry.path();
            if check_symlink_or_reparse(&p) {
                return CodexSkillItemInfo {
                    name: skill_name.to_string(),
                    display_name,
                    description,
                    state: CodexSkillState::Blocked,
                    path: path_str,
                    discovery_verified: false,
                    detail_message: Some(format!("Entry is a symlink or reparse point: {}", p.display())),
                    has_backup: false,
                };
            }

            if p.is_dir() {
                if cache_is_ignorable
                    && p.strip_prefix(&skill_dir).ok().map(|path| path.to_string_lossy().replace('\\', "/"))
                        .as_deref() == Some("scripts/__pycache__")
                {
                    continue;
                }
                dirs_to_visit.push(p);
            } else if p.is_file() {
                if let Ok(rel) = p.strip_prefix(&skill_dir) {
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    if rel_str == ".poverello_journal.json" {
                        continue;
                    }
                    if manifest.iter().any(|m| m.relative_path == rel_str) {
                        if let Ok(bytes) = std::fs::read(&p) {
                            actual_files.insert(rel_str, compute_sha256(&bytes));
                        }
                    } else {
                        unknown_entries.push(rel_str);
                    }
                }
            }
        }
    }

    if !unknown_entries.is_empty() {
        return CodexSkillItemInfo {
            name: skill_name.to_string(),
            display_name,
            description,
            state: CodexSkillState::ProtectedConflict,
            path: path_str,
            discovery_verified: false,
            detail_message: Some(format!(
                "Directory contains unknown or unmanaged entries: {}",
                unknown_entries.join(", ")
            )),
            has_backup: false,
        };
    }

    if actual_files.is_empty() {
        return CodexSkillItemInfo {
            name: skill_name.to_string(),
            display_name,
            description,
            state: CodexSkillState::NotInstalled,
            path: path_str,
            discovery_verified: false,
            detail_message: None,
            has_backup: false,
        };
    }

    let mut all_match = true;
    for m in &manifest {
        match actual_files.get(&m.relative_path) {
            Some(hash) if hash == &m.sha256 => {}
            _ => {
                all_match = false;
                break;
            }
        }
    }

    if all_match && actual_files.len() == manifest.len() {
        CodexSkillItemInfo {
            name: skill_name.to_string(),
            display_name,
            description,
            state: CodexSkillState::Installed,
            path: path_str,
            discovery_verified: false, // File is present; Codex live discovery is separate & unverified offline
            detail_message: None,
            has_backup: false,
        }
    } else {
        // Check if actual files match any known official historical manifest
        let historical_manifests = get_known_historical_manifests(skill_name);
        let matches_historical = historical_manifests.iter().any(|hist| {
            if hist.len() != actual_files.len() {
                return false;
            }
            hist.iter().all(|f| {
                actual_files.get(&f.relative_path).map(|h| h == &f.sha256).unwrap_or(false)
            })
        });

        if matches_historical {
            CodexSkillItemInfo {
                name: skill_name.to_string(),
                display_name,
                description,
                state: CodexSkillState::UpdateAvailable,
                path: path_str,
                discovery_verified: false,
                detail_message: Some("A standard template update is available.".to_string()),
                has_backup: false,
            }
        } else {
            // User-modified or unknown file content is protected from overwrite!
            CodexSkillItemInfo {
                name: skill_name.to_string(),
                display_name,
                description,
                state: CodexSkillState::ProtectedConflict,
                path: path_str,
                discovery_verified: false,
                detail_message: Some("Skill files have been modified or do not match a known standard template. Overwrite protected.".to_string()),
                has_backup: false,
            }
        }
    }
}

pub fn get_codex_skills_status_at(skills_dir: &Path) -> CodexSkillsStatus {
    let mut skills = Vec::new();
    for name in SKILL_NAMES {
        skills.push(inspect_codex_skill_status(skills_dir, name));
    }
    let (legacy_quarantines, quarantine_scan_error) = match inspect_legacy_skill_quarantines_at(skills_dir) {
        Ok(items) => (items, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    CodexSkillsStatus {
        skills_dir: skills_dir.to_string_lossy().to_string(),
        skills,
        legacy_quarantines,
        quarantine_scan_error,
        resolution_error: None,
    }
}

pub fn get_codex_skills_status() -> CodexSkillsStatus {
    match resolve_codex_user_skills_dir() {
        Ok(dir) => get_codex_skills_status_at(&dir),
        Err(e) => CodexSkillsStatus {
            skills_dir: String::new(),
            skills: Vec::new(),
            legacy_quarantines: Vec::new(),
            quarantine_scan_error: None,
            resolution_error: Some(e),
        },
    }
}

fn parse_managed_quarantine_name(folder_name: &str) -> Option<&'static str> {
    SKILL_NAMES.iter().copied().find(|skill_name| {
        folder_name
            .strip_prefix(&format!("{skill_name}.quarantined-"))
            .is_some_and(|id| Uuid::parse_str(id).is_ok())
    })
}

fn skill_folder_matches_known_manifest(skill_dir: &Path, skill_name: &str) -> Result<bool, String> {
    validate_no_reparse_components(skill_dir)?;
    let cache_is_ignorable = collect_skill_tree(skill_dir)
        .map(|records| is_ignorable_python_cache(&records))
        .unwrap_or(false);
    let current = get_template_manifest(skill_name)?;
    let mut known = get_known_historical_manifests(skill_name);
    known.push(current);
    let expected_files: std::collections::HashSet<String> = known
        .iter()
        .flat_map(|manifest| manifest.iter().map(|file| file.relative_path.clone()))
        .collect();
    let mut expected_dirs = std::collections::HashSet::new();
    for relative in &expected_files {
        let mut parent = Path::new(relative).parent();
        while let Some(path) = parent {
            if path.as_os_str().is_empty() {
                break;
            }
            expected_dirs.insert(path.to_string_lossy().replace('\\', "/"));
            parent = path.parent();
        }
    }

    const MAX_MANAGED_FILE_BYTES: u64 = 8 * 1024 * 1024;
    const MAX_TREE_ENTRIES: usize = 128;
    let mut actual_files = HashMap::new();
    let mut dirs_to_visit = vec![skill_dir.to_path_buf()];
    let mut entries_seen = 0usize;

    while let Some(current_dir) = dirs_to_visit.pop() {
        for entry in std::fs::read_dir(&current_dir)
            .map_err(|e| format!("Cannot inspect quarantined Skill {}: {e}", current_dir.display()))?
        {
            let entry = entry.map_err(|e| format!("Cannot read quarantined Skill entry: {e}"))?;
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path)
                .map_err(|e| format!("Cannot inspect quarantined Skill entry {}: {e}", path.display()))?;
            entries_seen += 1;
            if entries_seen > MAX_TREE_ENTRIES {
                return Ok(false);
            }
            if is_symlink_or_reparse(&metadata) {
                return Err(format!("Quarantined Skill contains a symlink or reparse point: {}", path.display()));
            }
            if metadata.is_dir() {
                let relative = path
                    .strip_prefix(skill_dir)
                    .map_err(|_| "Quarantined Skill path escaped its directory.".to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                if cache_is_ignorable && relative == "scripts/__pycache__" {
                    continue;
                }
                if !expected_dirs.contains(&relative) {
                    return Ok(false);
                }
                dirs_to_visit.push(path);
            } else if metadata.is_file() {
                let relative = path
                    .strip_prefix(skill_dir)
                    .map_err(|_| "Quarantined Skill path escaped its directory.".to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                if !expected_files.contains(&relative) || metadata.len() > MAX_MANAGED_FILE_BYTES {
                    return Ok(false);
                }
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("Cannot read quarantined Skill file {}: {e}", path.display()))?;
                actual_files.insert(relative, compute_sha256(&bytes));
            } else {
                return Ok(false);
            }
        }
    }

    Ok(known.iter().any(|manifest| {
        manifest.len() == actual_files.len()
            && manifest
                .iter()
                .all(|file| actual_files.get(&file.relative_path) == Some(&file.sha256))
    }))
}

pub fn inspect_legacy_skill_quarantines_at(
    skills_dir: &Path,
) -> Result<Vec<CodexSkillQuarantineInfo>, String> {
    if !skills_dir.exists() {
        return Ok(Vec::new());
    }
    validate_no_reparse_components(skills_dir)?;
    let mut results = Vec::new();
    for entry in std::fs::read_dir(skills_dir)
        .map_err(|e| format!("Cannot scan Codex Skills folder {}: {e}", skills_dir.display()))?
    {
        let entry = entry.map_err(|e| format!("Cannot read Codex Skills folder entry: {e}"))?;
        let folder_name = entry.file_name().to_string_lossy().to_string();
        if !folder_name.contains(".quarantined-") {
            continue;
        }
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("Cannot inspect quarantine candidate {}: {e}", path.display()))?;
        let skill_name = parse_managed_quarantine_name(&folder_name);
        let (can_migrate, detail_message) = if !metadata.is_dir() || is_symlink_or_reparse(&metadata) {
            (false, Some("The quarantine entry is not a safe directory.".to_string()))
        } else if let Some(skill_name) = skill_name {
            match skill_folder_matches_known_manifest(&path, skill_name) {
                Ok(true) => (true, None),
                Ok(false) => (false, Some("Files do not match a known Poverello-managed Skill version.".to_string())),
                Err(error) => (false, Some(error)),
            }
        } else {
            (false, Some("The folder name is not a recognized Poverello quarantine name.".to_string()))
        };
        results.push(CodexSkillQuarantineInfo {
            folder_name,
            skill_name: skill_name.map(str::to_string),
            path: path.to_string_lossy().to_string(),
            can_migrate,
            detail_message,
        });
    }
    results.sort_by(|left, right| left.folder_name.cmp(&right.folder_name));
    Ok(results)
}

pub fn migrate_legacy_skill_quarantines_at(
    skills_dir: &Path,
) -> Result<CodexSkillQuarantineMigrationResult, String> {
    let candidates = inspect_legacy_skill_quarantines_at(skills_dir)?;
    let mut result = CodexSkillQuarantineMigrationResult {
        moved: Vec::new(),
        skipped: Vec::new(),
        failures: Vec::new(),
    };
    for candidate in candidates {
        if !candidate.can_migrate {
            result.skipped.push(candidate.folder_name);
            continue;
        }
        let source = PathBuf::from(&candidate.path);
        let destination_dir = get_quarantined_backups_dir(skills_dir);
        if let Err(error) = create_dir_all_checked(&destination_dir) {
            result.failures.push(format!("{}: {error}", candidate.folder_name));
            continue;
        }
        let destination = destination_dir.join(&candidate.folder_name);
        if std::fs::symlink_metadata(&destination).is_ok() {
            result.failures.push(format!(
                "{}: destination already exists at {}",
                candidate.folder_name,
                destination.display()
            ));
            continue;
        }
        if validate_no_reparse_components(&source).is_err()
            || !candidate
                .skill_name
                .as_deref()
                .is_some_and(|name| skill_folder_matches_known_manifest(&source, name).unwrap_or(false))
        {
            result.skipped.push(candidate.folder_name);
            continue;
        }
        if let Err(error) = std::fs::rename(&source, &destination) {
            result.failures.push(format!("{}: move failed: {error}", candidate.folder_name));
            continue;
        }
        let skill_name = candidate.skill_name.as_deref().unwrap_or_default();
        let verified = validate_no_reparse_components(&destination).is_ok()
            && skill_folder_matches_known_manifest(&destination, skill_name).unwrap_or(false);
        if !verified {
            let rollback = if !source.exists() {
                std::fs::rename(&destination, &source)
            } else {
                Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "source path was recreated"))
            };
            let reason = match rollback {
                Ok(()) => "destination verification failed; source was restored".to_string(),
                Err(error) => format!("destination verification failed and rollback failed: {error}; data remains at {}", destination.display()),
            };
            result.failures.push(format!("{}: {reason}", candidate.folder_name));
            continue;
        }
        result.moved.push(candidate.folder_name);
    }
    Ok(result)
}

pub fn install_codex_skill_at(skills_dir: &Path, skill_name: &str) -> Result<CodexSkillItemInfo, String> {
    let _file_lock = acquire_skill_mutation_lock(skills_dir, skill_name)?;
    let skill_dir = skills_dir.join(skill_name);
    let manifest = get_template_manifest(skill_name)?;

    if skill_dir.exists() {
        let status = inspect_codex_skill_status(skills_dir, skill_name);
        if status.state != CodexSkillState::NotInstalled {
            return Err(format!(
                "Cannot install skill '{}': directory already exists with state {:?}",
                skill_name, status.state
            ));
        }
    }

    std::fs::create_dir_all(&skill_dir).map_err(|e| format!("Failed to create skill dir: {e}"))?;

    for m in &manifest {
        let target_file = skill_dir.join(&m.relative_path);
        if let Some(parent) = target_file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent dir: {e}"))?;
        }
        std::fs::write(&target_file, &m.content).map_err(|e| format!("Failed to write {}: {e}", m.relative_path))?;

        // Read-back verification
        let read_back = std::fs::read(&target_file).map_err(|e| format!("Failed to read-back {}: {e}", m.relative_path))?;
        let hash = compute_sha256(&read_back);
        if hash != m.sha256 {
            return Err(format!("Hash mismatch on install read-back for {}", m.relative_path));
        }
    }

    Ok(inspect_codex_skill_status(skills_dir, skill_name))
}

pub fn update_codex_skill_at(skills_dir: &Path, skill_name: &str) -> Result<CodexSkillItemInfo, String> {
    let _file_lock = acquire_skill_mutation_lock(skills_dir, skill_name)?;
    let skill_dir = skills_dir.join(skill_name);
    let manifest = get_template_manifest(skill_name)?;

    let status = inspect_codex_skill_status(skills_dir, skill_name);
    if status.state == CodexSkillState::Blocked {
        return Err("Cannot update: Skill directory is blocked (symlink or reparse point).".to_string());
    }
    if status.state == CodexSkillState::ProtectedConflict {
        return Err("Cannot update: Skill files have been modified or contain unmanaged files. Overwrite protected.".to_string());
    }
    if status.state != CodexSkillState::UpdateAvailable {
        return Err(format!("Cannot update: Skill is not eligible for update (current state: {:?}).", status.state));
    }

    // Step 1: Create backup
    let backups_dir = get_backups_dir(skills_dir);
    validate_no_reparse_components(skills_dir)?;
    if backups_dir.starts_with(skills_dir) {
        return Err("Refusing to create a Codex Skill backup inside the discovery root.".to_string());
    }
    create_dir_all_checked(&backups_dir)?;
    let backup_uuid = Uuid::new_v4().to_string();
    let this_backup_dir = backups_dir.join(format!("{}-{}-backup", skill_name, backup_uuid));
    std::fs::create_dir(&this_backup_dir).map_err(|e| format!("Failed to create backup dir: {e}"))?;
    validate_no_reparse_components(&this_backup_dir)?;

    // Copy existing files to backup
    for m in &manifest {
        let src = skill_dir.join(&m.relative_path);
        if src.is_file() {
            let dst = this_backup_dir.join(&m.relative_path);
            if let Some(parent) = dst.parent() {
                create_dir_all_checked(parent)?;
            }
            std::fs::copy(&src, &dst).map_err(|e| format!("Failed to backup file {}: {e}", m.relative_path))?;
            // Verify backup hash
            let b_bytes = std::fs::read(&dst).map_err(|e| format!("Failed to read backup: {e}"))?;
            let s_bytes = std::fs::read(&src).map_err(|e| format!("Failed to read source: {e}"))?;
            if compute_sha256(&b_bytes) != compute_sha256(&s_bytes) {
                return Err(format!("Backup hash verification failed for {}", m.relative_path));
            }
        }
    }

    // Step 2: Write transaction journal
    let journal = SkillTransactionJournal {
        skill_name: skill_name.to_string(),
        backup_dir: this_backup_dir.to_string_lossy().to_string(),
        started_at: chrono::Utc::now().to_rfc3339(),
        files_replaced: Vec::new(),
        rollback_expected_sha256: HashMap::new(),
        completed: false,
    };
    let journal_path = get_journal_path(&skill_dir);
    let j_bytes = serde_json::to_vec_pretty(&journal).map_err(|e| format!("Journal error: {e}"))?;
    std::fs::write(&journal_path, j_bytes).map_err(|e| format!("Failed to write journal: {e}"))?;

    // Step 3: Replace files one by one with atomic replace and read-back
    let mut updated_journal = journal;
    for m in &manifest {
        let target_file = skill_dir.join(&m.relative_path);
        if let Some(parent) = target_file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent dir: {e}"))?;
        }

        // Staged temporary file on same volume
        let temp_file = skill_dir.join(format!("{}.staged-{}", m.relative_path.replace('/', "_"), Uuid::new_v4()));
        std::fs::write(&temp_file, &m.content).map_err(|e| format!("Failed to write staged file: {e}"))?;

        // Replace
        #[cfg(windows)]
        {
            let _ = std::fs::remove_file(&target_file);
        }
        std::fs::rename(&temp_file, &target_file).map_err(|e| format!("Atomic replace failed for {}: {e}", m.relative_path))?;

        // Read-back verification
        let read_back = std::fs::read(&target_file).map_err(|e| format!("Read-back failed for {}: {e}", m.relative_path))?;
        if compute_sha256(&read_back) != m.sha256 {
            return Err(format!("Hash verification failed after replace for {}", m.relative_path));
        }

        updated_journal.files_replaced.push(m.relative_path.clone());
        let j_bytes = serde_json::to_vec_pretty(&updated_journal).map_err(|e| format!("Journal error: {e}"))?;
        let _ = std::fs::write(&journal_path, j_bytes);
    }

    // Step 4: Remove journal on complete success
    let _ = std::fs::remove_file(&journal_path);

    Ok(inspect_codex_skill_status(skills_dir, skill_name))
}

pub fn restore_codex_skill_backup_at(skills_dir: &Path, skill_name: &str) -> Result<CodexSkillItemInfo, String> {
    let _file_lock = acquire_skill_mutation_lock(skills_dir, skill_name)?;
    let skill_dir = skills_dir.join(skill_name);
    let journal_path = get_journal_path(&skill_dir);

    if !journal_path.is_file() {
        return Err("No active transaction journal found to restore from.".to_string());
    }

    let bytes = std::fs::read(&journal_path).map_err(|e| format!("Failed to read journal: {e}"))?;
    let journal: SkillTransactionJournal = serde_json::from_slice(&bytes).map_err(|e| format!("Invalid journal: {e}"))?;

    let backup_dir = PathBuf::from(&journal.backup_dir);
    if !backup_dir.is_dir() {
        return Err(format!("Backup directory '{}' does not exist.", backup_dir.display()));
    }

    // Repair transactions keep a complete skill-tree snapshot and a list of touched paths.
    let full_tree = backup_dir.join("skill-tree");
    if full_tree.is_dir() {
        validate_no_reparse_components(&backup_dir)?;
        validate_no_reparse_components(&skill_dir)?;
        rollback_skill_repair(&skill_dir, &full_tree, &journal)?;
    } else {
        // Legacy single-file update transaction.
        let manifest = get_template_manifest(skill_name)?;
        for m in &manifest {
            let b_file = backup_dir.join(&m.relative_path);
            let dst_file = skill_dir.join(&m.relative_path);
            if b_file.is_file() {
                if let Some(parent) = dst_file.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::copy(&b_file, &dst_file).map_err(|e| format!("Failed to restore file {}: {e}", m.relative_path))?;
            }
        }
    }

    // Remove journal
    std::fs::remove_file(&journal_path).map_err(|e| format!("Files were restored, but the recovery journal could not be cleared: {e}"))?;

    Ok(inspect_codex_skill_status(skills_dir, skill_name))
}

pub fn remove_codex_skill_at(skills_dir: &Path, skill_name: &str) -> Result<CodexSkillItemInfo, String> {
    let _file_lock = acquire_skill_mutation_lock(skills_dir, skill_name)?;
    let skill_dir = skills_dir.join(skill_name);

    let status = inspect_codex_skill_status(skills_dir, skill_name);
    if status.state == CodexSkillState::NotInstalled {
        return Ok(status);
    }
    if status.state == CodexSkillState::ProtectedConflict {
        return Err("Cannot remove: Skill contains unknown or conflicting files. Please remove manually.".to_string());
    }
    if status.state == CodexSkillState::Blocked {
        return Err("Cannot remove: Skill directory is a symlink or reparse point.".to_string());
    }

    if !skill_folder_matches_known_manifest(&skill_dir, skill_name)? {
        return Err("Cannot remove: Skill contents do not match a known managed version.".to_string());
    }
    validate_no_reparse_components(skills_dir)?;
    let quarantine_dir = get_quarantined_backups_dir(skills_dir);
    if quarantine_dir.starts_with(skills_dir) {
        return Err("Refusing to quarantine a Codex Skill inside the discovery root.".to_string());
    }
    create_dir_all_checked(&quarantine_dir)?;

    // Move the removed Skill outside Codex's discovery root while preserving its full tree.
    let quarantine_name = format!("{}.quarantined-{}", skill_name, Uuid::new_v4());
    let quarantine_path = quarantine_dir.join(&quarantine_name);
    if std::fs::symlink_metadata(&quarantine_path).is_ok() {
        return Err("Cannot remove: generated backup destination already exists.".to_string());
    }

    std::fs::rename(&skill_dir, &quarantine_path)
        .map_err(|e| format!("Failed to move Skill to its recovery backup: {e}"))?;
    let verified = validate_no_reparse_components(&quarantine_path).is_ok()
        && skill_folder_matches_known_manifest(&quarantine_path, skill_name).unwrap_or(false);
    if !verified {
        let rollback = std::fs::rename(&quarantine_path, &skill_dir);
        return match rollback {
            Ok(()) => Err("Skill backup verification failed; the original Skill was restored.".to_string()),
            Err(error) => Err(format!(
                "Skill backup verification failed and rollback failed: {error}. Data remains at {}.",
                quarantine_path.display()
            )),
        };
    }

    Ok(inspect_codex_skill_status(skills_dir, skill_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    static TEST_SERIAL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn test_skills_dir(root: &Path) -> PathBuf {
        let path = root.join(".agents").join("skills");
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn test_template_manifests_validity() {
        for name in SKILL_NAMES {
            let m = get_template_manifest(name).expect("manifest should load");
            let expected_len = 5;
            assert_eq!(m.len(), expected_len);
            assert!(m.iter().any(|f| f.relative_path == "SKILL.md"));
            assert!(m.iter().any(|f| f.relative_path == "agents/openai.yaml"));
            assert!(m.iter().any(|f| f.relative_path == "scripts/codex-review-dispatcher.ps1"));
            assert!(m.iter().any(|f| f.relative_path == "scripts/codex_review_dispatcher.py"));
            assert!(m.iter().any(|f| f.relative_path == "scripts/plan_cas_helper.py"));
            for file in &m {
                assert!(!file.content.is_empty());
                assert_eq!(compute_sha256(file.content.as_bytes()), file.sha256);
            }
        }
    }

    #[test]
    fn test_full_cycle_template_contains_cycle_limits() {
        let m = get_template_manifest("pov-full-cycle").unwrap();
        let skill_md = m.iter().find(|f| f.relative_path == "SKILL.md").unwrap();
        assert!(skill_md.content.contains("最大3"));
        assert!(skill_md.content.contains("上限到達時"));
    }

    #[test]
    fn test_all_workflow_skills_use_file_based_plan_helper() {
        for skill_name in SKILL_NAMES {
            let manifest = get_template_manifest(skill_name).unwrap();
            let skill_md = manifest.iter().find(|f| f.relative_path == "SKILL.md").unwrap();
            let helper = manifest
                .iter()
                .find(|f| f.relative_path == "scripts/plan_cas_helper.py")
                .unwrap();
            assert!(skill_md.content.contains("plan_cas_helper.py"), "{skill_name}");
            assert_eq!(helper.content, POV_PLAN_ONLY_CAS_HELPER_PY);
            assert!(!skill_md.content.contains("apply_plan_candidate"), "{skill_name}");
            assert!(!skill_md.content.contains("verify_plan_resumption"), "{skill_name}");
        }
        for (skill_name, workflow) in [
            ("pov-build-review", "pov-build-review"),
            ("pov-full-cycle", "pov-full-cycle"),
        ] {
            let manifest = get_template_manifest(skill_name).unwrap();
            let skill_md = manifest.iter().find(|f| f.relative_path == "SKILL.md").unwrap();
            assert!(skill_md.content.contains(&format!("--workflow {workflow}")));
        }
    }

    #[test]
    fn test_skills_priority_reviewer_arbitration_contract() {
        for skill_name in SKILL_NAMES {
            let m = get_template_manifest(skill_name).unwrap();
            let skill_md = m.iter().find(|f| f.relative_path == "SKILL.md").unwrap();
            let content = &skill_md.content;

            // 1. In-session self-review without separate codex exec
            assert!(
                content.contains("codex exec"),
                "Skill {skill_name} must mention restriction against codex exec"
            );
            assert!(
                content.contains("追加の `codex exec` は起動しない") || content.contains("別プロセスの `codex exec` は起動しない"),
                "Skill {skill_name} must prohibit launching extra codex exec"
            );

            // 2. Priority-based arbitration in codex_plus_external (arbitrator on conflict, no sequence/skipping)
            assert!(
                content.contains("全Reviewer完了後に判定を統合・裁定する"),
                "Skill {skill_name} must specify all reviewers completion before arbitration"
            );
            assert!(
                content.contains("一方がREQUEST_CHANGESであっても他方を省略しない"),
                "Skill {skill_name} must prohibit skipping other reviewer on REQUEST_CHANGES"
            );
            assert!(
                content.contains("判定不一致の裁定"),
                "Skill {skill_name} must specify conflict arbitration rule"
            );
            assert!(
                content.contains("Blocking 指摘等のオーバーライド禁止"),
                "Skill {skill_name} must prohibit overriding blocking findings via priority"
            );

            // 3. Mode boundaries
            assert!(content.contains("codex_self_only"));
            assert!(content.contains("external_only"));
            assert!(content.contains("codex_plus_external"));
            assert!(content.contains("SKIPPED_BY_USER"));
        }
    }

    #[test]
    fn test_install_and_inspect_codex_skill() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());

        let initial_status = inspect_codex_skill_status(&skills_dir, "pov-plan-only");
        assert_eq!(initial_status.state, CodexSkillState::NotInstalled);
        assert!(!initial_status.discovery_verified);

        let installed = install_codex_skill_at(&skills_dir, "pov-plan-only").expect("install should succeed");
        assert_eq!(installed.state, CodexSkillState::Installed);
        assert!(!installed.discovery_verified);

        // Modify a file to simulate unknown user modification -> ProtectedConflict
        let skill_md = skills_dir.join("pov-plan-only").join("SKILL.md");
        std::fs::write(&skill_md, "modified content").unwrap();
        let updated_status = inspect_codex_skill_status(&skills_dir, "pov-plan-only");
        assert_eq!(updated_status.state, CodexSkillState::ProtectedConflict);

        // Add unknown file to simulate protected conflict
        let unknown = skills_dir.join("pov-plan-only").join("extra.txt");
        std::fs::write(&unknown, "extra").unwrap();
        let conflict_status = inspect_codex_skill_status(&skills_dir, "pov-plan-only");
        assert_eq!(conflict_status.state, CodexSkillState::ProtectedConflict);
        // Remove cannot proceed with unknown files
        let rem_err = remove_codex_skill_at(&skills_dir, "pov-plan-only");
        assert!(rem_err.is_err());

        // Remove unknown file and restore SKILL.md to standard, then remove skill via quarantine
        std::fs::remove_file(&unknown).unwrap();
        let m = get_template_manifest("pov-plan-only").unwrap();
        let skill_content = &m.iter().find(|f| f.relative_path == "SKILL.md").unwrap().content;
        std::fs::write(&skill_md, skill_content).unwrap();

        let rem_ok = remove_codex_skill_at(&skills_dir, "pov-plan-only");
        assert!(rem_ok.is_ok());
        assert_eq!(rem_ok.unwrap().state, CodexSkillState::NotInstalled);
        // Verify quarantine folder exists
        assert!(!skills_dir.join("pov-plan-only").exists());
        let quarantined_dir = get_quarantined_backups_dir(&skills_dir);
        assert!(quarantined_dir.starts_with(skills_dir.parent().unwrap().join("backups")));
        let entries: Vec<_> = std::fs::read_dir(&quarantined_dir).unwrap().flatten().collect();
        assert!(entries.iter().any(|e| e.file_name().to_string_lossy().contains("pov-plan-only.quarantined-")));
    }

    #[test]
    fn test_user_modified_skill_is_protected_from_overwrite() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());

        install_codex_skill_at(&skills_dir, "pov-plan-only").unwrap();

        // User modifies SKILL.md
        let skill_md = skills_dir.join("pov-plan-only").join("SKILL.md");
        std::fs::write(&skill_md, "# My Custom Modifications\nDo not overwrite!").unwrap();

        let status = inspect_codex_skill_status(&skills_dir, "pov-plan-only");
        assert_eq!(status.state, CodexSkillState::ProtectedConflict);
        assert!(status.detail_message.as_ref().unwrap().contains("Overwrite protected"));

        // Attempting to update must fail and preserve custom content
        let update_res = update_codex_skill_at(&skills_dir, "pov-plan-only");
        assert!(update_res.is_err());
        assert!(update_res.unwrap_err().contains("Overwrite protected"));

        let content_after = std::fs::read_to_string(&skill_md).unwrap();
        assert_eq!(content_after, "# My Custom Modifications\nDo not overwrite!");
    }

    #[test]
    fn test_conflicted_skill_requires_preview_hash_and_explicit_extra_deletion() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        install_codex_skill_at(&skills_dir, "pov-plan-only").unwrap();
        let skill_dir = skills_dir.join("pov-plan-only");
        let skill_md = skill_dir.join("SKILL.md");
        std::fs::write(&skill_md, "user text must be backed up").unwrap();
        let extra = skill_dir.join("notes.txt");
        std::fs::write(&extra, "unknown user file").unwrap();

        let before = inspect_codex_skill_status(&skills_dir, "pov-plan-only");
        assert_eq!(before.state, CodexSkillState::ProtectedConflict);
        assert!(update_codex_skill_at(&skills_dir, "pov-plan-only").is_err());

        let preview = preview_codex_skill_repair_at(&skills_dir, "pov-plan-only").unwrap();
        assert_eq!(preview.files.iter().find(|file| file.relative_path == "SKILL.md").unwrap().action, "replace");
        assert_eq!(preview.unmanaged_entries.len(), 1);
        assert_eq!(preview.unmanaged_entries[0].relative_path, "notes.txt");

        let stale_result = repair_codex_skill_at(&skills_dir, "pov-plan-only", "stale-preview", &preview.backup_path, &[]);
        assert!(stale_result.unwrap_err().contains("changed after preview"));
        assert_eq!(std::fs::read_to_string(&skill_md).unwrap(), "user text must be backed up");
        assert!(extra.exists());

        let blocked_delete = repair_codex_skill_at(&skills_dir, "pov-plan-only", &preview.plan_sha256, &preview.backup_path, &[]);
        assert!(blocked_delete.unwrap_err().contains("managed state"));
        assert!(extra.exists());

        let approved_preview = preview_codex_skill_repair_at(&skills_dir, "pov-plan-only").unwrap();
        let approved = repair_codex_skill_at(
            &skills_dir,
            "pov-plan-only",
            &approved_preview.plan_sha256,
            &approved_preview.backup_path,
            &["notes.txt".to_string()],
        ).unwrap();
        assert_eq!(approved.skill.state, CodexSkillState::Installed);
        assert_eq!(approved.removed_entries, vec!["notes.txt"]);
        assert!(!extra.exists());
        assert_eq!(
            std::fs::read_to_string(skill_dir.join("SKILL.md")).unwrap(),
            get_template_manifest("pov-plan-only").unwrap().iter().find(|file| file.relative_path == "SKILL.md").unwrap().content
        );
        assert_eq!(
            std::fs::read_to_string(Path::new(&approved.backup_path).join("skill-tree/SKILL.md")).unwrap(),
            "user text must be backed up"
        );
        assert!(get_journal_path(&skill_dir).exists() == false);

        // Once restored to the embedded template, ordinary status/update machinery no longer reports conflict.
        assert_eq!(inspect_codex_skill_status(&skills_dir, "pov-plan-only").state, CodexSkillState::Installed);
    }

    #[test]
    fn test_repair_respects_existing_skill_mutation_lock() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        install_codex_skill_at(&skills_dir, "pov-plan-only").unwrap();
        let skill_dir = skills_dir.join("pov-plan-only");
        let skill_md = skill_dir.join("SKILL.md");
        std::fs::write(&skill_md, "user edit").unwrap();
        let preview = preview_codex_skill_repair_at(&skills_dir, "pov-plan-only").unwrap();
        let lock_path = get_backups_dir(&skills_dir).join(".pov-plan-only.mutation.lock");
        let lock_file = std::fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(&lock_path).unwrap();
        lock_file.try_lock().unwrap();

        let result = repair_codex_skill_at(
            &skills_dir,
            "pov-plan-only",
            &preview.plan_sha256,
            &preview.backup_path,
            &[],
        );
        assert!(result.unwrap_err().contains("Another process is modifying"));
        assert_eq!(std::fs::read_to_string(skill_md).unwrap(), "user edit");
        assert_eq!(inspect_codex_skill_status(&skills_dir, "pov-plan-only").state, CodexSkillState::ProtectedConflict);
        drop(lock_file);
    }

    #[test]
    fn test_repair_rechecks_managed_file_hash_immediately_before_replace() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        install_codex_skill_at(&skills_dir, "pov-plan-only").unwrap();
        let skill_dir = skills_dir.join("pov-plan-only");
        let skill_md = skill_dir.join("SKILL.md");
        let approved_hash = compute_sha256(b"approved edit");
        std::fs::write(&skill_md, "approved edit").unwrap();
        let approved = CodexSkillRepairFile {
            relative_path: "SKILL.md".to_string(),
            action: "replace".to_string(),
            installed_sha256: Some(approved_hash),
            template_sha256: "template hash".to_string(),
        };

        std::fs::write(&skill_md, "late external edit").unwrap();
        let result = verify_approved_file_state(&skill_dir, &approved);
        assert!(result.unwrap_err().contains("changed after approval"));
        assert_eq!(std::fs::read_to_string(skill_md).unwrap(), "late external edit");
    }

    #[test]
    fn test_repair_rollback_restores_its_own_write_but_preserves_later_external_edit() {
        let dir = tempdir().unwrap();
        let skill_dir = dir.path().join("pov-plan-only");
        let backup_tree = dir.path().join("backup/skill-tree");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::create_dir_all(&backup_tree).unwrap();
        let target = skill_dir.join("SKILL.md");
        let backup = backup_tree.join("SKILL.md");
        std::fs::write(&backup, "pre-repair user edit").unwrap();
        std::fs::write(&target, "template content written by repair").unwrap();
        let mut expected = HashMap::new();
        expected.insert("SKILL.md".to_string(), Some(compute_sha256(b"template content written by repair")));
        let journal = SkillTransactionJournal {
            skill_name: "pov-plan-only".to_string(),
            backup_dir: dir.path().join("backup").to_string_lossy().to_string(),
            started_at: chrono::Utc::now().to_rfc3339(),
            files_replaced: vec!["SKILL.md".to_string()],
            rollback_expected_sha256: expected.clone(),
            completed: false,
        };
        rollback_skill_repair(&skill_dir, &backup_tree, &journal).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "pre-repair user edit");

        std::fs::write(&target, "late external edit").unwrap();
        let error = rollback_skill_repair(&skill_dir, &backup_tree, &journal).unwrap_err();
        assert!(error.contains("Preserved externally changed entry"));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "late external edit");
    }

    #[test]
    fn test_recovery_restore_preserves_external_edit_and_keeps_journal() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        let skill_dir = skills_dir.join("pov-plan-only");
        let backup_dir = get_backups_dir(&skills_dir).join("pov-plan-only-recovery-repair-backup");
        let backup_tree = backup_dir.join("skill-tree");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::create_dir_all(&backup_tree).unwrap();
        let target = skill_dir.join("SKILL.md");
        std::fs::write(backup_tree.join("SKILL.md"), "pre-repair").unwrap();
        std::fs::write(&target, "repair template").unwrap();
        let relative = "SKILL.md".to_string();
        let mut expected = HashMap::new();
        expected.insert(relative.clone(), Some(compute_sha256(b"repair template")));
        let journal = SkillTransactionJournal {
            skill_name: "pov-plan-only".to_string(),
            backup_dir: backup_dir.to_string_lossy().to_string(),
            started_at: chrono::Utc::now().to_rfc3339(),
            files_replaced: vec![relative],
            rollback_expected_sha256: expected,
            completed: false,
        };
        std::fs::write(get_journal_path(&skill_dir), serde_json::to_vec(&journal).unwrap()).unwrap();
        std::fs::write(&target, "external edit after interruption").unwrap();

        let error = restore_codex_skill_backup_at(&skills_dir, "pov-plan-only").unwrap_err();
        assert!(error.contains("Preserved externally changed entry"));
        assert!(get_journal_path(&skill_dir).exists());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "external edit after interruption");
    }

    #[test]
    fn test_known_python_bytecode_cache_is_ignored_but_unknown_script_is_protected() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        install_codex_skill_at(&skills_dir, "pov-build-review").unwrap();
        let skill_dir = skills_dir.join("pov-build-review");
        let cache = skill_dir.join("scripts/__pycache__/plan_cas_helper.cpython-312.pyc");
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, [0, 1, 2, 3]).unwrap();
        assert_eq!(inspect_codex_skill_status(&skills_dir, "pov-build-review").state, CodexSkillState::Installed);

        let unknown = skill_dir.join("scripts/custom.py");
        std::fs::write(&unknown, "print('not a cache')").unwrap();
        assert_eq!(inspect_codex_skill_status(&skills_dir, "pov-build-review").state, CodexSkillState::ProtectedConflict);
        let preview = preview_codex_skill_repair_at(&skills_dir, "pov-build-review").unwrap();
        assert!(preview.unmanaged_entries.iter().any(|entry| entry.relative_path == "scripts/custom.py"));
        assert!(!preview.unmanaged_entries.iter().any(|entry| entry.relative_path.starts_with("scripts/__pycache__")));
    }

    #[test]
    fn test_update_with_backup_and_recovery() {
        let _lock = TEST_SERIAL_LOCK.lock().unwrap();
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());

        // Register fake historical manifest with "old backup version"
        let old_hash = compute_sha256(b"old backup version");
        let yaml_manifest = get_template_manifest("pov-build-review").unwrap();
        let yaml_file = yaml_manifest.iter().find(|f| f.relative_path == "agents/openai.yaml").unwrap();
        let disp_file = yaml_manifest.iter().find(|f| f.relative_path == "scripts/codex-review-dispatcher.ps1").unwrap();
        let py_disp_file = yaml_manifest.iter().find(|f| f.relative_path == "scripts/codex_review_dispatcher.py").unwrap();
        let helper_hash = compute_sha256(b"old helper version");
        let mut mocks = HashMap::new();
        mocks.insert(
            "pov-build-review".to_string(),
            vec![vec![
                SkillFileManifest {
                    relative_path: "SKILL.md".to_string(),
                    content: "old backup version".to_string(),
                    sha256: old_hash,
                },
                yaml_file.clone(),
                disp_file.clone(),
                py_disp_file.clone(),
                SkillFileManifest {
                    relative_path: "scripts/plan_cas_helper.py".to_string(),
                    content: "old helper version".to_string(),
                    sha256: helper_hash,
                },
            ]],
        );
        set_test_historical_manifests(Some(mocks));

        install_codex_skill_at(&skills_dir, "pov-build-review").unwrap();

        // Write historical file to simulate outdated official version
        let skill_md = skills_dir.join("pov-build-review").join("SKILL.md");
        std::fs::write(&skill_md, "old backup version").unwrap();
        std::fs::write(skills_dir.join("pov-build-review/scripts/plan_cas_helper.py"), "old helper version").unwrap();
        let st_outdated = inspect_codex_skill_status(&skills_dir, "pov-build-review");
        assert_eq!(st_outdated.state, CodexSkillState::UpdateAvailable);

        // Update succeeds when matching historical manifest
        let updated = update_codex_skill_at(&skills_dir, "pov-build-review").unwrap();
        assert_eq!(updated.state, CodexSkillState::Installed);

        // Simulate interrupted journal with actual backup files
        let skill_dir = skills_dir.join("pov-build-review");
        let journal_path = get_journal_path(&skill_dir);
        let backups_dir = get_backups_dir(&skills_dir);
        assert!(!backups_dir.starts_with(&skills_dir));
        let fake_backup = backups_dir.join("fake-backup");
        std::fs::create_dir_all(&fake_backup).unwrap();
        std::fs::write(fake_backup.join("SKILL.md"), "old backup version").unwrap();
        std::fs::create_dir_all(fake_backup.join("scripts")).unwrap();
        std::fs::write(fake_backup.join("scripts/plan_cas_helper.py"), "old helper version").unwrap();
        let journal = SkillTransactionJournal {
            skill_name: "pov-build-review".to_string(),
            backup_dir: fake_backup.to_string_lossy().to_string(),
            started_at: chrono::Utc::now().to_rfc3339(),
            files_replaced: vec!["SKILL.md".to_string()],
            rollback_expected_sha256: HashMap::new(),
            completed: false,
        };
        std::fs::write(&journal_path, serde_json::to_vec(&journal).unwrap()).unwrap();

        let st = inspect_codex_skill_status(&skills_dir, "pov-build-review");
        assert_eq!(st.state, CodexSkillState::RecoveryRequired);

        // Restore backup restores historical content -> state becomes UpdateAvailable
        let restored = restore_codex_skill_backup_at(&skills_dir, "pov-build-review").unwrap();
        assert_eq!(restored.state, CodexSkillState::UpdateAvailable);

        // Legacy absolute journal paths inside skills/.poverello_backups remain restorable.
        let legacy_backup = skills_dir.join(".poverello_backups").join("legacy-backup");
        std::fs::create_dir_all(&legacy_backup).unwrap();
        std::fs::write(legacy_backup.join("SKILL.md"), "old backup version").unwrap();
        std::fs::create_dir_all(legacy_backup.join("scripts")).unwrap();
        std::fs::write(legacy_backup.join("scripts/plan_cas_helper.py"), "old helper version").unwrap();
        let legacy_journal = SkillTransactionJournal {
            skill_name: "pov-build-review".to_string(),
            backup_dir: legacy_backup.to_string_lossy().to_string(),
            started_at: chrono::Utc::now().to_rfc3339(),
            files_replaced: vec!["SKILL.md".to_string()],
            rollback_expected_sha256: HashMap::new(),
            completed: false,
        };
        std::fs::write(&journal_path, serde_json::to_vec(&legacy_journal).unwrap()).unwrap();
        let legacy_restored = restore_codex_skill_backup_at(&skills_dir, "pov-build-review").unwrap();
        assert_eq!(legacy_restored.state, CodexSkillState::UpdateAvailable);
        assert_eq!(std::fs::read_to_string(skill_md).unwrap(), "old backup version");

        set_test_historical_manifests(None);
    }

    #[test]
    fn test_legacy_quarantine_migration_moves_only_verified_managed_trees() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        install_codex_skill_at(&skills_dir, "pov-plan-only").unwrap();
        let verified_name = format!("pov-plan-only.quarantined-{}", Uuid::new_v4());
        let verified_dir = skills_dir.join(&verified_name);
        let modified_name = format!("pov-full-cycle.quarantined-{}", Uuid::new_v4());
        let modified_dir = skills_dir.join(&modified_name);

        for (name, destination, modify) in [
            ("pov-plan-only", &verified_dir, false),
            ("pov-full-cycle", &modified_dir, true),
        ] {
            for file in get_template_manifest(name).unwrap() {
                let path = destination.join(file.relative_path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, file.content).unwrap();
            }
            if modify {
                std::fs::write(destination.join("custom.txt"), "user data").unwrap();
            }
        }

        let candidates = inspect_legacy_skill_quarantines_at(&skills_dir).unwrap();
        assert_eq!(candidates.len(), 2);
        assert!(candidates.iter().any(|candidate| candidate.folder_name == verified_name && candidate.can_migrate));
        assert!(candidates.iter().any(|candidate| candidate.folder_name == modified_name && !candidate.can_migrate));

        let result = migrate_legacy_skill_quarantines_at(&skills_dir).unwrap();
        assert_eq!(result.moved, vec![verified_name.clone()]);
        assert_eq!(result.skipped, vec![modified_name.clone()]);
        assert!(result.failures.is_empty());
        assert!(!verified_dir.exists());
        assert!(modified_dir.join("custom.txt").is_file());
        let moved_dir = get_quarantined_backups_dir(&skills_dir).join(verified_name);
        assert!(skill_folder_matches_known_manifest(&moved_dir, "pov-plan-only").unwrap());
        let status = get_codex_skills_status_at(&skills_dir);
        assert_eq!(
            status.skills.iter().find(|skill| skill.name == "pov-plan-only").unwrap().state,
            CodexSkillState::Installed
        );
        assert_eq!(status.legacy_quarantines.len(), 1);
        assert_eq!(status.legacy_quarantines[0].folder_name, modified_name);
    }

    #[test]
    fn test_legacy_quarantine_migration_refuses_existing_destination() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        let folder_name = format!("pov-plan-only.quarantined-{}", Uuid::new_v4());
        let source = skills_dir.join(&folder_name);
        for file in get_template_manifest("pov-plan-only").unwrap() {
            let path = source.join(file.relative_path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file.content).unwrap();
        }
        let destination = get_quarantined_backups_dir(&skills_dir).join(&folder_name);
        std::fs::create_dir_all(&destination).unwrap();

        let result = migrate_legacy_skill_quarantines_at(&skills_dir).unwrap();
        assert!(result.moved.is_empty());
        assert_eq!(result.failures.len(), 1);
        assert!(source.join("SKILL.md").is_file());
        assert!(destination.is_dir());
    }

    #[test]
    fn test_legacy_quarantine_with_unmanaged_empty_directory_is_not_moved() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        let folder_name = format!("pov-plan-only.quarantined-{}", Uuid::new_v4());
        let source = skills_dir.join(&folder_name);
        for file in get_template_manifest("pov-plan-only").unwrap() {
            let path = source.join(file.relative_path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file.content).unwrap();
        }
        std::fs::create_dir(source.join("user-created-empty-directory")).unwrap();

        let candidates = inspect_legacy_skill_quarantines_at(&skills_dir).unwrap();
        assert_eq!(candidates.len(), 1);
        assert!(!candidates[0].can_migrate);

        let result = migrate_legacy_skill_quarantines_at(&skills_dir).unwrap();
        assert_eq!(result.skipped, vec![folder_name]);
        assert!(source.join("user-created-empty-directory").is_dir());
    }

    #[test]
    #[cfg(windows)]
    fn test_legacy_quarantine_junction_is_not_moved() {
        let dir = tempdir().unwrap();
        let skills_dir = test_skills_dir(dir.path());
        let target = dir.path().join("junction-target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("user-data.txt"), "preserve").unwrap();
        let folder_name = format!("pov-plan-only.quarantined-{}", Uuid::new_v4());
        let junction = skills_dir.join(&folder_name);
        let output = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&target)
            .output()
            .expect("cmd.exe should be available on Windows");
        assert!(
            output.status.success(),
            "Could not create temporary junction for safety test: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let candidates = inspect_legacy_skill_quarantines_at(&skills_dir).unwrap();
        assert_eq!(candidates.len(), 1);
        assert!(!candidates[0].can_migrate);
        let result = migrate_legacy_skill_quarantines_at(&skills_dir).unwrap();
        assert_eq!(result.skipped, vec![folder_name]);
        assert!(junction.exists());
        assert_eq!(std::fs::read_to_string(target.join("user-data.txt")).unwrap(), "preserve");
        std::fs::remove_dir(&junction).unwrap();
    }

    #[test]
    fn test_section_22_historical_manifests_recognition_and_safe_update() {
        let _lock = TEST_SERIAL_LOCK.lock().unwrap();
        // §22 R03 acceptance criteria:
        // 1. Installed files matching v0.26.2 §13 official historical release manifest
        //    must be accurately classified as UpdateAvailable (not ProtectedConflict).
        // 2. Modified files must remain ProtectedConflict with overwrite protection.
        // 3. Unknown extra files must remain ProtectedConflict.
        // 4. Update operation must successfully backup historical files and upgrade to Installed.
        for skill_name in SKILL_NAMES {
            let dir = tempdir().unwrap();
            let skills_dir = test_skills_dir(dir.path());
            let skill_dir = skills_dir.join(skill_name);
            std::fs::create_dir_all(skill_dir.join("agents")).unwrap();
            std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();

            // Find the §13 historical manifest (the 3rd manifest in get_known_historical_manifests)
            let hist_manifests = get_known_historical_manifests(skill_name);
            let s13_manifest = hist_manifests
                .iter()
                .find(|m| m.iter().any(|f| f.sha256 == "f087c8937b24daf2bac3c2ba1287b67565405eff3d73a491fbde3b596293dbef"))
                .expect("§13 historical manifest must be registered");

            // Write files with exact matching content (using synthetic strings having identical SHA-256 is not trivial,
            // so we write mock content and test through inspect with the registered hashes)
            // To test the exact hash comparison in inspect_codex_skill_status:
            // Write arbitrary content, compute hash, and verify matching logic
            // First verify that get_known_historical_manifests contains the expected hashes:
            assert_eq!(s13_manifest.len(), 3);
            let skill_md_hist = s13_manifest.iter().find(|f| f.relative_path == "SKILL.md").unwrap();
            let yaml_hist = s13_manifest.iter().find(|f| f.relative_path == "agents/openai.yaml").unwrap();
            let disp_hist = s13_manifest.iter().find(|f| f.relative_path == "scripts/codex-review-dispatcher.ps1").unwrap();

            assert_eq!(yaml_hist.sha256, "fc619bc1dad7e8b44d4d2da80c618b7876ba09841993d2b7fec405055ef372ed");
            assert_eq!(disp_hist.sha256, "f087c8937b24daf2bac3c2ba1287b67565405eff3d73a491fbde3b596293dbef");

            if skill_name == "pov-plan-only" {
                assert_eq!(skill_md_hist.sha256, "96fb144e5af78dcbb9ab43a88444c522c062b3579d3a2705e45caccaacda36c1");
            } else if skill_name == "pov-build-review" {
                assert_eq!(skill_md_hist.sha256, "1b8b62a5bd652edb60609578dcdb035fa287991e993d631321b8099cfc3f60e7");
            } else if skill_name == "pov-full-cycle" {
                assert_eq!(skill_md_hist.sha256, "227c50344394dcaf61e56c09881e71c5400778962296acbaf168fe32ebdcaa44");
            } else {
                panic!("Unexpected skill name: {}", skill_name);
            }

            // Now test with mock historical manifests using test helper
            let fake_historical_content = format!("historical-content-for-{}", skill_name);
            let fake_hash = compute_sha256(fake_historical_content.as_bytes());
            let template_m = get_template_manifest(skill_name).unwrap();
            let cur_yaml = template_m.iter().find(|f| f.relative_path == "agents/openai.yaml").unwrap();
            let cur_disp = template_m.iter().find(|f| f.relative_path == "scripts/codex-review-dispatcher.ps1").unwrap();

            let mut test_mocks = HashMap::new();
            test_mocks.insert(
                skill_name.to_string(),
                vec![vec![
                    SkillFileManifest {
                        relative_path: "SKILL.md".to_string(),
                        content: fake_historical_content.clone(),
                        sha256: fake_hash.clone(),
                    },
                    cur_yaml.clone(),
                    cur_disp.clone(),
                ]],
            );
            set_test_historical_manifests(Some(test_mocks));

            // Populate directory with fake historical version
            std::fs::write(skill_dir.join("SKILL.md"), &fake_historical_content).unwrap();
            std::fs::write(skill_dir.join("agents").join("openai.yaml"), &cur_yaml.content).unwrap();
            std::fs::write(skill_dir.join("scripts").join("codex-review-dispatcher.ps1"), &cur_disp.content).unwrap();

            // Status MUST be UpdateAvailable (acceptance criteria #2)
            let status = inspect_codex_skill_status(&skills_dir, skill_name);
            assert_eq!(
                status.state,
                CodexSkillState::UpdateAvailable,
                "Historical version must be recognized as UpdateAvailable"
            );

            // Adding unknown file causes ProtectedConflict (acceptance criteria #3)
            let unknown_file = skill_dir.join("custom.txt");
            std::fs::write(&unknown_file, "custom user file").unwrap();
            let conflict_status = inspect_codex_skill_status(&skills_dir, skill_name);
            assert_eq!(
                conflict_status.state,
                CodexSkillState::ProtectedConflict,
                "Unknown file must protect from overwrite"
            );
            std::fs::remove_file(&unknown_file).unwrap();

            // Modifying a file to non-historical hash causes ProtectedConflict
            std::fs::write(skill_dir.join("SKILL.md"), "tampered content").unwrap();
            let tampered_status = inspect_codex_skill_status(&skills_dir, skill_name);
            assert_eq!(
                tampered_status.state,
                CodexSkillState::ProtectedConflict,
                "Tampered content must protect from overwrite"
            );

            // Restore historical content and execute update (acceptance criteria #4)
            std::fs::write(skill_dir.join("SKILL.md"), &fake_historical_content).unwrap();
            let update_res = update_codex_skill_at(&skills_dir, skill_name).expect("Update should succeed");
            assert_eq!(update_res.state, CodexSkillState::Installed);

            // Verify backup was created
            let backups_dir = get_backups_dir(&skills_dir);
            let backup_entries: Vec<_> = std::fs::read_dir(&backups_dir).unwrap().flatten().collect();
            assert!(
                backup_entries.iter().any(|e| e.file_name().to_string_lossy().contains(skill_name)),
                "Backup must exist for updated skill"
            );

            set_test_historical_manifests(None);
        }
    }

    #[test]
    fn test_dispatcher_script_contract_and_job_object_mechanisms() {
        for name in SKILL_NAMES {
            let manifest = get_template_manifest(name).expect("manifest should load");
            let disp = manifest
                .iter()
                .find(|f| f.relative_path == "scripts/codex-review-dispatcher.ps1")
                .expect("dispatcher must be in manifest");

            // Verify Windows Job Object & confinement mechanisms
            assert!(disp.content.contains("CREATE_SUSPENDED"));
            assert!(disp.content.contains("JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE"));
            assert!(disp.content.contains("AssignProcessToJobObject"));
            assert!(disp.content.contains("ResumeThread"));
            assert!(disp.content.contains("TerminateJobObject"));
            assert!(disp.content.contains("PoverelloProcessJobRunner"));
            assert!(disp.content.contains("SetHandleInformation"));

            // Verify Gemini strict sandbox and UNAVAILABLE fail-closed contract
            assert!(disp.content.contains("--approval-mode=plan"));
            assert!(disp.content.contains("Gemini CLI read-only sandbox environment cannot be verified on this platform; reviewer is UNAVAILABLE"));

            // Verify snapshot reparse point / symlink recursive escape protection
            assert!(disp.content.contains("reparseChildren"));

            // Verify DeepSeek headless positional task argument and practical patch policy
            assert!(disp.content.contains("--profile"));
            assert!(disp.content.contains("headless"));
            assert!(disp.content.contains("Official headless dsh syntax: dsh --profile headless --patch <path> <prompt>"));
            assert!(disp.content.contains("disableStatefulTools: true"));
            assert!(disp.content.contains("disableShellExecution: true"));
            assert!(disp.content.contains("DeepSeek Harness CLI (dsh) is not found in PATH; reviewer is UNAVAILABLE"));

            // Verify SKILL.md parallel review contract updates
            let skill_md = manifest
                .iter()
                .find(|f| f.relative_path == "SKILL.md")
                .expect("SKILL.md must be in manifest");
            assert!(skill_md.content.contains("Windows Job Object"));
            assert!(skill_md.content.contains("CREATE_SUSPENDED"));
            assert!(skill_md.content.contains("UNAVAILABLE"));
            assert!(skill_md.content.contains("位置引数"));
            assert!(skill_md.content.contains("再帰検証"));
        }
    }

    #[test]
    #[cfg(windows)]
    fn test_dispatcher_offline_synthetic_enforcement() {
        let dir = tempdir().unwrap();
        let snapshot_dir = dir.path().join("snapshot");
        std::fs::create_dir_all(&snapshot_dir).unwrap();
        std::fs::write(snapshot_dir.join("test.txt"), "hello").unwrap();

        let script_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("codex-skills")
            .join("pov-plan-only")
            .join("scripts")
            .join("codex-review-dispatcher.ps1");

        assert!(script_path.is_file(), "dispatcher script must exist");

        let valid_settings_file = dir.path().join("valid-v4-settings.json");
        std::fs::write(
            &valid_settings_file,
            r#"{"schema_version": 4, "unconfirmed_migration": false, "review_mode": "external_only", "reviewers": {"gemini": true, "deepseek": true}, "priority_reviewer": "gemini"}"#,
        )
        .unwrap();

        // 1. Synthetic test: Gemini without verified sandbox must return UNAVAILABLE
        let output = std::process::Command::new("pwsh")
            .arg("-File")
            .arg(&script_path)
            .arg("-SnapshotDir")
            .arg(&snapshot_dir)
            .arg("-Reviewers")
            .arg("gemini")
            .arg("-SettingsFile")
            .arg(&valid_settings_file)
            .arg("-TimeoutSeconds")
            .arg("5")
            .output();

        if let Ok(out) = output {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("UNAVAILABLE"),
                "Gemini without sandbox must be UNAVAILABLE, got stdout: {stdout}"
            );
        }

        // 2. Synthetic test: 0 reviewers must return REVIEW_SKIPPED
        let output_skip = std::process::Command::new("pwsh")
            .arg("-Command")
            .arg(format!(
                "& '{}' -SnapshotDir '{}' -Reviewers @() -SettingsFile '{}' -TimeoutSeconds 5",
                script_path.display(),
                snapshot_dir.display(),
                valid_settings_file.display()
            ))
            .output();

        if let Ok(out) = output_skip {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("REVIEW_SKIPPED"),
                "0 reviewers must return REVIEW_SKIPPED, got: {stdout}"
            );
        }

        // 3. Synthetic test: 'codex' as external reviewer is rejected
        let output_codex = std::process::Command::new("pwsh")
            .arg("-File")
            .arg(&script_path)
            .arg("-SnapshotDir")
            .arg(&snapshot_dir)
            .arg("-Reviewers")
            .arg("codex")
            .arg("-SettingsFile")
            .arg(&valid_settings_file)
            .arg("-TimeoutSeconds")
            .arg("5")
            .output();

        if let Ok(out) = output_codex {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("Codex is the working agent and cannot be dispatched as an external reviewer"),
                "Codex as external reviewer must be rejected, got stdout: {stdout}"
            );
        }

        // 4. Synthetic test: unconfirmed_migration gate blocks external review
        let settings_file = dir.path().join("pov-review-settings.json");
        std::fs::write(&settings_file, r#"{"schema_version": 4, "unconfirmed_migration": true, "review_mode": "external_only", "reviewers": {"gemini": false, "deepseek": true}, "priority_reviewer": "deepseek"}"#).unwrap();

        let output_unconfirmed = std::process::Command::new("pwsh")
            .arg("-File")
            .arg(&script_path)
            .arg("-SnapshotDir")
            .arg(&snapshot_dir)
            .arg("-Reviewers")
            .arg("deepseek")
            .arg("-SettingsFile")
            .arg(&settings_file)
            .arg("-TimeoutSeconds")
            .arg("5")
            .output();

        if let Ok(out) = output_unconfirmed {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("External review cannot be launched: review settings were migrated from an older version and have unconfirmed changes"),
                "Unconfirmed migration must block dispatch, got stdout: {stdout}"
            );
        }

        // 5. Transmission & sandbox test: verify parameter definitions and safe argument handling
        let script_content = std::fs::read_to_string(&script_path).unwrap();
        assert!(script_content.contains("[string]$DeepSeekModel = \"deepseek-flash\""));
        assert!(script_content.contains("[string]$DeepSeekEffort = \"high\""));
        assert!(script_content.contains("[string]$GeminiModel = \"\""));
        assert!(script_content.contains("$dshArgs = @(\"--profile\", \"headless\", \"--patch\", $patchFile, $Prompt)"));
        assert!(script_content.contains("$geminiArgs += @(\"-m\", $GeminiModel)"));
        assert!(script_content.contains("disableStatefulTools: true"));
        assert!(script_content.contains("disableShellExecution: true"));
        assert!(script_content.contains("DeepSeek Harness CLI (dsh) is not found in PATH; reviewer is UNAVAILABLE"));

        // 6. Synthetic test: invalid DeepSeek model is rejected
        let output_bad_model = std::process::Command::new("pwsh")
            .arg("-File")
            .arg(&script_path)
            .arg("-SnapshotDir")
            .arg(&snapshot_dir)
            .arg("-Reviewers")
            .arg("deepseek")
            .arg("-SettingsFile")
            .arg(&valid_settings_file)
            .arg("-DeepSeekModel")
            .arg("deepseek-invalid-model")
            .arg("-TimeoutSeconds")
            .arg("5")
            .output();

        if let Ok(out) = output_bad_model {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("Unsupported DeepSeek model: 'deepseek-invalid-model'"),
                "Invalid DeepSeek model must be rejected, got: {stdout}"
            );
        }

        // 7. Synthetic test: invalid DeepSeek effort is rejected
        let output_bad_effort = std::process::Command::new("pwsh")
            .arg("-File")
            .arg(&script_path)
            .arg("-SnapshotDir")
            .arg(&snapshot_dir)
            .arg("-Reviewers")
            .arg("deepseek")
            .arg("-SettingsFile")
            .arg(&valid_settings_file)
            .arg("-DeepSeekEffort")
            .arg("extreme")
            .arg("-TimeoutSeconds")
            .arg("5")
            .output();

        if let Ok(out) = output_bad_effort {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("Unsupported DeepSeek reasoning effort: 'extreme'"),
                "Invalid DeepSeek effort must be rejected, got: {stdout}"
            );
        }

        // 8. Synthetic test: DeepSeek when dsh is not in PATH returns UNAVAILABLE
        let output_dsh_unavail = std::process::Command::new("pwsh")
            .arg("-Command")
            .arg(format!(
                "$env:PATH = ''; & '{}' -SnapshotDir '{}' -Reviewers deepseek -SettingsFile '{}' -TimeoutSeconds 5",
                script_path.display(),
                snapshot_dir.display(),
                valid_settings_file.display()
            ))
            .output();

        if let Ok(out) = output_dsh_unavail {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("DeepSeek Harness CLI (dsh) is not found in PATH; reviewer is UNAVAILABLE"),
                "DeepSeek without dsh in PATH must return UNAVAILABLE, got: {stdout}"
            );
        }
    }

    #[test]
    fn test_all_three_dispatchers_inherit_deepseek_api_key_without_secret_output() {
        for skill in ["pov-plan-only", "pov-build-review", "pov-full-cycle"] {
            let script_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("resources")
                .join("codex-skills")
                .join(skill)
                .join("scripts")
                .join("codex-review-dispatcher.ps1");
            let content = std::fs::read_to_string(&script_path)
                .unwrap_or_else(|e| panic!("Failed to read {skill} dispatcher: {e}"));
            assert!(
                content.contains("[System.Environment]::GetEnvironmentVariable(\"DEEPSEEK_API_KEY\", [System.EnvironmentVariableTarget]::User)"),
                "{skill} dispatcher must resolve DEEPSEEK_API_KEY from User env"
            );
            assert!(
                content.contains("[System.Environment]::GetEnvironmentVariable(\"DEEPSEEK_API_KEY\", [System.EnvironmentVariableTarget]::Machine)"),
                "{skill} dispatcher must fall back to Machine env for DEEPSEEK_API_KEY"
            );
            assert!(
                !content.contains("Write-Output $gatewayKey") && !content.contains("Write-Host $gatewayKey"),
                "{skill} dispatcher must never print DEEPSEEK_API_KEY"
            );
        }
    }

    #[test]
    fn test_legacy_pov_review_settings_preserves_gemini_fields_on_load_and_save() {
        use crate::codex_review_settings::{get_codex_review_settings_at, save_codex_review_settings_at};
        let temp_dir = tempfile::tempdir().unwrap();
        let settings_path = temp_dir.path().join("pov-review-settings.json");
        let legacy_json = serde_json::json!({
            "schema_version": 5,
            "review_mode": "external_only",
            "reviewers": {
                "codex": true,
                "gemini": true,
                "deepseek": false
            },
            "priority_reviewer": "gemini",
            "gemini_cli_enabled": true,
            "gemini": {
                "model": "gemini-2.5-pro"
            }
        });
        std::fs::write(&settings_path, serde_json::to_string_pretty(&legacy_json).unwrap()).unwrap();

        let mut loaded = get_codex_review_settings_at(temp_dir.path())
            .expect("Legacy Gemini settings must load without error");
        assert!(loaded.gemini_cli_enabled);
        assert!(loaded.reviewers.gemini);
        assert_eq!(loaded.priority_reviewer.as_deref(), Some("gemini"));

        save_codex_review_settings_at(temp_dir.path(), &mut loaded)
            .expect("Saving loaded settings must succeed");
        let reloaded = get_codex_review_settings_at(temp_dir.path())
            .expect("Reloading saved settings must preserve legacy Gemini fields");
        assert!(reloaded.gemini_cli_enabled);
        assert!(reloaded.reviewers.gemini);
        assert_eq!(reloaded.priority_reviewer.as_deref(), Some("gemini"));
    }
}
