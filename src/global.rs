use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::{Config, XdgPaths};
use crate::domain::{
    utc_now_rfc3339, validate_reality_name, write_atomic, AgentTarget, BindingsState,
    GlobalBinding, RealityManifest, RuleEntry, RuleSource, SkillEntry, SkillSource,
    GLOBAL_SCOPE_JSON_ID,
};
use crate::projection::{
    cleanup_empty_ancestors, compute_desired_entries, compute_desired_rendered_files,
    reconcile_all_bound_workspaces, reconcile_rendered_file, remove_projected_entry,
    RenderedOutcome,
};
use crate::rules::{add_rule, normalize_slug};
use crate::source::{guard_shift_global, manifest_source_statuses, SourceStatusJson};
use crate::store::{store_skill_dir, validate_skill_dir, SkillMetadata};
use crate::store_txn::StoreTxn;
use crate::subagents::{subagent_status_list, SubagentStatus};
use crate::targets::ProjectionScope;
use crate::ui::Prompter;

/// Default snapshot Reality name created automatically by `rlt init`.
pub const PRE_REALITY_GLOBAL_SNAPSHOT: &str = "pre-reality-global";

/// Sidecar metadata filename stored inside a snapshot Reality directory.
pub const GLOBAL_SNAPSHOT_FILE: &str = "global-snapshot.toml";

/// Default Reality name used by `rlt init --yes` when `--into` is omitted.
pub const DEFAULT_INIT_REALITY: &str = "default";

/// Explicit warning emitted whenever `rlt shift <reality> --global` projects a Reality globally.
pub const GLOBAL_LEAKAGE_WARNING: &str = "Global Scope is active: AI coding agents union global Skills, Rules, and Subagents with every Workspace's Current Reality. Use `rlt off --global` to return to strict per-Workspace isolation.";

/// A discovered unmanaged Skill entry inside a global Agent Target directory.
#[derive(Debug, Clone)]
pub struct DiscoveredSkill {
    pub name: String,
    pub target: AgentTarget,
    pub abs_path: PathBuf,
    /// Path relative to `HOME` (e.g. `.claude/skills/my-skill`).
    pub original_rel_path: String,
    pub is_symlink: bool,
    pub link_target: Option<PathBuf>,
    pub metadata: Option<SkillMetadata>,
}

/// A discovered unmanaged Rule entry inside a global Agent Target directory.
#[derive(Debug, Clone)]
pub struct DiscoveredRule {
    pub slug: String,
    pub original_filename: String,
    pub target: AgentTarget,
    pub abs_path: PathBuf,
    /// Path relative to `HOME` (e.g. `.claude/rules/Team Style.md`).
    pub original_rel_path: String,
    pub is_symlink: bool,
    pub link_target: Option<PathBuf>,
}

/// Outcome of scanning global Agent Target directories.
#[derive(Debug, Clone, Default)]
pub struct DiscoveryReport {
    pub skills: Vec<DiscoveredSkill>,
    pub rules: Vec<DiscoveredRule>,
    pub skipped_ignored: Vec<String>,
}

impl DiscoveryReport {
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty() && self.rules.is_empty()
    }

    pub fn total_items(&self) -> usize {
        self.skills.len() + self.rules.len()
    }
}

/// Persistent snapshot sidecar recording exact original global locations for lossless restore.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalSnapshot {
    pub version: u32,
    pub created_at: String,
    #[serde(default)]
    pub skills: Vec<SnapshotSkillEntry>,
    #[serde(default)]
    pub rules: Vec<SnapshotRuleEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotSkillEntry {
    pub name: String,
    pub target: AgentTarget,
    pub original_rel_path: String,
    pub is_symlink: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_target: Option<PathBuf>,
    pub stored_path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotRuleEntry {
    pub slug: String,
    pub original_filename: String,
    pub target: AgentTarget,
    pub original_rel_path: String,
    pub is_symlink: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_target: Option<PathBuf>,
    pub stored_path: PathBuf,
}

/// Outcome of `rlt init`.
#[derive(Debug, Clone, Serialize)]
pub struct InitReport {
    pub already_clean: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_reality: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_reality: Option<String>,
    pub adopted_skills: Vec<String>,
    pub adopted_rules: Vec<String>,
    pub removed_global_paths: Vec<String>,
    pub skipped_ignored: Vec<String>,
    pub warnings: Vec<String>,
}

/// Outcome of `rlt adopt`.
#[derive(Debug, Clone, Serialize)]
pub struct AdoptReport {
    pub nothing_to_adopt: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_reality: Option<String>,
    pub adopted_skills: Vec<String>,
    pub adopted_rules: Vec<String>,
    pub removed_global_paths: Vec<String>,
    pub skipped_ignored: Vec<String>,
    pub reconciled_workspaces: usize,
    pub warnings: Vec<String>,
}

/// Outcome of `rlt shift <reality> --global`.
#[derive(Debug, Clone, Serialize)]
pub struct GlobalShiftReport {
    pub scope: String,
    pub reality: String,
    pub targets: Vec<String>,
    pub projected_paths: Vec<String>,
    pub collisions: Vec<String>,
    pub subagents: Vec<SubagentStatus>,
    pub sources: Vec<SourceStatusJson>,
    pub warnings: Vec<String>,
    pub warning: String,
}

/// Outcome of `rlt off --global`.
#[derive(Debug, Clone, Serialize)]
pub struct GlobalOffReport {
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_reality: Option<String>,
    pub removed_paths: Vec<String>,
}

/// Outcome of `rlt global restore [snapshot]`.
#[derive(Debug, Clone, Serialize)]
pub struct GlobalRestoreReport {
    pub snapshot: String,
    pub used_sidecar: bool,
    pub unprojected_paths: Vec<String>,
    pub restored_paths: Vec<String>,
}

/// Scan configured global Agent Target skill and rule folders for unmanaged entries,
/// skipping runtime-internal subtrees (such as `~/.claude/skills/synced/`) and any
/// currently managed `state.global` projected symlinks.
pub fn discover_global_unmanaged(
    paths: &XdgPaths,
    config: &Config,
    state: &BindingsState,
) -> Result<DiscoveryReport> {
    let managed_paths: BTreeSet<&str> = state
        .global
        .as_ref()
        .map(|g| g.projected_paths.iter().map(String::as_str).collect())
        .unwrap_or_default();

    let mut report = DiscoveryReport::default();
    let mut seen_paths: BTreeSet<String> = BTreeSet::new();

    for target in &config.default_targets {
        let adapter = target.adapter();

        // 1. Skills directory (adapter-declared layout, deduped across shared roots).
        let skills_dir = paths.home_dir.join(adapter.skill_layout().root);
        if skills_dir.is_dir() {
            let mut entries: Vec<_> = fs::read_dir(&skills_dir)
                .with_context(|| format!("failed to read {}", skills_dir.display()))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            entries.sort_by_key(|e| e.file_name());

            for entry in entries {
                let path = entry.path();
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if file_name.starts_with('.') {
                    continue;
                }
                let rel_path = adapter.skill_rel_path(file_name);
                if !seen_paths.insert(rel_path.clone()) {
                    continue;
                }

                if config.is_ignored_global_entry(&path) {
                    report.skipped_ignored.push(rel_path);
                    continue;
                }
                if managed_paths.contains(rel_path.as_str()) {
                    continue;
                }

                let meta = fs::symlink_metadata(&path)
                    .with_context(|| format!("failed to stat {}", path.display()))?;
                let is_link = meta.file_type().is_symlink();
                if !is_link && !meta.is_dir() {
                    continue;
                }

                let link_target = if is_link {
                    fs::read_link(&path).ok()
                } else {
                    None
                };

                let skill_meta = validate_skill_dir(&path).ok();
                let name = skill_meta
                    .as_ref()
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| file_name.to_string());

                report.skills.push(DiscoveredSkill {
                    name,
                    target: *target,
                    abs_path: path,
                    original_rel_path: rel_path,
                    is_symlink: is_link,
                    link_target,
                    metadata: skill_meta,
                });
            }
        }

        // 2. Rules directory (adapter-declared layout, deduped across shared roots).
        let Some(rules_root) = adapter.rule_layout().directory_root() else {
            continue;
        };
        let rules_dir = paths.home_dir.join(rules_root);
        if rules_dir.is_dir() {
            let mut entries: Vec<_> = fs::read_dir(&rules_dir)
                .with_context(|| format!("failed to read {}", rules_dir.display()))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            entries.sort_by_key(|e| e.file_name());

            for entry in entries {
                let path = entry.path();
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if file_name.starts_with('.') {
                    continue;
                }
                let rel_path = format!("{rules_root}/{file_name}");
                if !seen_paths.insert(rel_path.clone()) {
                    continue;
                }

                if config.is_ignored_global_entry(&path) {
                    report.skipped_ignored.push(rel_path);
                    continue;
                }
                if managed_paths.contains(rel_path.as_str()) {
                    continue;
                }

                let meta = fs::symlink_metadata(&path)
                    .with_context(|| format!("failed to stat {}", path.display()))?;
                let is_link = meta.file_type().is_symlink();
                if !is_link && !meta.is_file() {
                    continue;
                }

                let link_target = if is_link {
                    fs::read_link(&path).ok()
                } else {
                    None
                };

                let slug = normalize_slug(file_name).unwrap_or_else(|_| file_name.to_string());

                report.rules.push(DiscoveredRule {
                    slug,
                    original_filename: file_name.to_string(),
                    target: *target,
                    abs_path: path,
                    original_rel_path: rel_path,
                    is_symlink: is_link,
                    link_target,
                });
            }
        }
    }

    Ok(report)
}

/// Onboard this machine: snapshot all unmanaged global Skills and Rules into
/// `pre-reality-global`, import them into the target Reality, and empty global folders
/// (never touching `ignored_global_patterns` such as `synced/`).
pub fn init_global<P: Prompter>(
    paths: &XdgPaths,
    into: Option<&str>,
    yes: bool,
    interactive: bool,
    prompter: &P,
) -> Result<InitReport> {
    paths.ensure_dirs()?;
    let config = paths.load_config()?;
    let state = BindingsState::load(paths)?;
    let discovery = discover_global_unmanaged(paths, &config, &state)?;

    if discovery.is_empty() {
        return Ok(InitReport {
            already_clean: true,
            snapshot_reality: None,
            target_reality: into.map(str::to_string),
            adopted_skills: Vec::new(),
            adopted_rules: Vec::new(),
            removed_global_paths: Vec::new(),
            skipped_ignored: discovery.skipped_ignored,
            warnings: Vec::new(),
        });
    }

    // Determine target Reality name.
    let target_reality_name = if let Some(name) = into {
        validate_reality_name(name)?;
        name.to_string()
    } else if yes {
        DEFAULT_INIT_REALITY.to_string()
    } else if interactive {
        let proceed = prompter
            .confirm(
                &format!(
                    "Found {} unmanaged global item(s). Snapshot into '{}' and move into '{}'?",
                    discovery.total_items(),
                    PRE_REALITY_GLOBAL_SNAPSHOT,
                    DEFAULT_INIT_REALITY
                ),
                true,
            )
            .context("failed to read confirmation prompt")?;
        if !proceed {
            bail!("aborted by user; no global files were modified");
        }
        DEFAULT_INIT_REALITY.to_string()
    } else {
        bail!(
            "found {} unmanaged global item(s); pass --into <reality> or --yes in non-interactive mode",
            discovery.total_items()
        );
    };

    // Determine which discovered items to import into `target_reality_name`
    // (the `pre-reality-global` snapshot ALWAYS captures ALL discovered items before removal).
    let selected_indices: Vec<usize> = if interactive && into.is_none() && !yes {
        let labels = format_discovery_labels(&discovery);
        prompter
            .multi_select("Select items to adopt into the initial reality:", &labels)
            .context("failed to read multi-select prompt")?
    } else {
        (0..discovery.total_items()).collect()
    };

    let mut warnings = Vec::new();

    // 1. Create `pre-reality-global` snapshot BEFORE removing any global files.
    let snapshot_reality = if !paths
        .reality_manifest_file(PRE_REALITY_GLOBAL_SNAPSHOT)
        .exists()
    {
        create_global_snapshot(
            paths,
            PRE_REALITY_GLOBAL_SNAPSHOT,
            &discovery,
            &mut warnings,
        )?;
        Some(PRE_REALITY_GLOBAL_SNAPSHOT.to_string())
    } else {
        warnings.push(format!(
            "snapshot reality '{PRE_REALITY_GLOBAL_SNAPSHOT}' already exists; preserving original snapshot"
        ));
        None
    };

    // 2. Ensure target Reality exists and import selected items.
    ensure_reality_exists(paths, &target_reality_name, Some("Initial adopted reality"))?;
    let (adopted_skills, adopted_rules) = import_selected_items(
        paths,
        &target_reality_name,
        &discovery,
        &selected_indices,
        &mut warnings,
    )?;

    // 3. Remove unmanaged originals from global Agent Target folders.
    let removed_global_paths = remove_discovered_originals(&discovery, &selected_indices)?;

    // 4. Reconcile any workspaces already bound to the target Reality.
    let _ = reconcile_all_bound_workspaces(paths, &target_reality_name)?;

    Ok(InitReport {
        already_clean: false,
        snapshot_reality,
        target_reality: Some(target_reality_name),
        adopted_skills,
        adopted_rules,
        removed_global_paths,
        skipped_ignored: discovery.skipped_ignored,
        warnings,
    })
}

/// Sweep newly dropped unmanaged Skills and Rules from global Agent Target folders
/// into the chosen Reality, leaving `ignored_global_patterns` (e.g. `synced/`) untouched.
pub fn adopt_global<P: Prompter>(
    paths: &XdgPaths,
    into: Option<&str>,
    interactive: bool,
    prompter: &P,
) -> Result<AdoptReport> {
    paths.ensure_dirs()?;
    let config = paths.load_config()?;
    let state = BindingsState::load(paths)?;
    let discovery = discover_global_unmanaged(paths, &config, &state)?;

    if discovery.is_empty() {
        return Ok(AdoptReport {
            nothing_to_adopt: true,
            target_reality: into.map(str::to_string),
            adopted_skills: Vec::new(),
            adopted_rules: Vec::new(),
            removed_global_paths: Vec::new(),
            skipped_ignored: discovery.skipped_ignored,
            reconciled_workspaces: 0,
            warnings: Vec::new(),
        });
    }

    let target_reality_name = if let Some(name) = into {
        validate_reality_name(name)?;
        name.to_string()
    } else if interactive {
        let realities = RealityManifest::list_names(paths)?;
        let candidate = realities
            .iter()
            .find(|n| *n != PRE_REALITY_GLOBAL_SNAPSHOT)
            .cloned()
            .unwrap_or_else(|| DEFAULT_INIT_REALITY.to_string());
        let proceed = prompter
            .confirm(
                &format!(
                    "Adopt {} unmanaged global item(s) into '{candidate}' and remove global originals?",
                    discovery.total_items()
                ),
                true,
            )
            .context("failed to read confirmation prompt")?;
        if !proceed {
            bail!("aborted by user; no global files were modified");
        }
        candidate
    } else {
        bail!(
            "found {} unmanaged global item(s); pass --into <reality> in non-interactive mode",
            discovery.total_items()
        );
    };

    let selected_indices: Vec<usize> = if interactive && into.is_none() {
        let labels = format_discovery_labels(&discovery);
        prompter
            .multi_select("Select items to adopt:", &labels)
            .context("failed to read multi-select prompt")?
    } else {
        (0..discovery.total_items()).collect()
    };

    let mut warnings = Vec::new();
    ensure_reality_exists(paths, &target_reality_name, None)?;
    let (adopted_skills, adopted_rules) = import_selected_items(
        paths,
        &target_reality_name,
        &discovery,
        &selected_indices,
        &mut warnings,
    )?;

    let removed_global_paths = remove_discovered_originals(&discovery, &selected_indices)?;
    let reconciled = reconcile_all_bound_workspaces(paths, &target_reality_name)?;

    Ok(AdoptReport {
        nothing_to_adopt: false,
        target_reality: Some(target_reality_name),
        adopted_skills,
        adopted_rules,
        removed_global_paths,
        skipped_ignored: discovery.skipped_ignored,
        reconciled_workspaces: reconciled.len(),
        warnings,
    })
}

/// Outcome of re-projecting the Global Scope Projection after content mutations.
#[derive(Debug, Clone, Default)]
pub struct GlobalRefreshReport {
    pub refreshed: bool,
    pub collisions: Vec<String>,
}

/// Re-project the Global Scope Projection when its Current Reality is `reality_name`.
///
/// Returns a report with `refreshed = false` when the Global Scope is unset or bound
/// to a different Reality, leaving it untouched.
pub fn reconcile_global_projection(
    paths: &XdgPaths,
    reality_name: &str,
) -> Result<GlobalRefreshReport> {
    let mut state = BindingsState::load(paths)?;
    let Some(binding) = state.global.clone() else {
        return Ok(GlobalRefreshReport::default());
    };
    if binding.reality != reality_name {
        return Ok(GlobalRefreshReport::default());
    }

    let reality = RealityManifest::load(paths, reality_name)?;
    let config = paths.load_config()?;
    let (_projected_paths, collisions) =
        project_global_reality(paths, &config, &reality, &binding.targets, &mut state)?;
    state.save(paths)?;

    Ok(GlobalRefreshReport {
        refreshed: true,
        collisions,
    })
}

/// Explicitly shift the Global Scope to `<reality_name>`: project it into global
/// Agent Target directories, update `state.global`, and
/// return the leakage warning.
pub(crate) fn global_shift(
    paths: &XdgPaths,
    reality_name: &str,
    target_overrides: &[AgentTarget],
    txn: &StoreTxn,
) -> Result<GlobalShiftReport> {
    let reality = RealityManifest::load(paths, reality_name)?;
    let config = paths.load_config()?;
    let mut state = BindingsState::load(paths)?;

    let targets = resolve_global_targets(&config, target_overrides)?;
    guard_shift_global(paths, &reality, &targets, state.global.as_ref(), txn)?;
    let (projected_paths, collisions) =
        project_global_reality(paths, &config, &reality, &targets, &mut state)?;
    let subagents = subagent_status_list(Some(&reality), &targets);
    let sources = manifest_source_statuses(paths, &reality);
    state.save(paths)?;

    Ok(GlobalShiftReport {
        scope: GLOBAL_SCOPE_JSON_ID.to_string(),
        reality: reality.name,
        targets: targets.iter().map(|t| t.as_str().to_string()).collect(),
        projected_paths,
        collisions,
        subagents,
        sources,
        warnings: Vec::new(),
        warning: GLOBAL_LEAKAGE_WARNING.to_string(),
    })
}

fn project_global_reality(
    paths: &XdgPaths,
    config: &Config,
    reality: &RealityManifest,
    targets: &[AgentTarget],
    state: &mut BindingsState,
) -> Result<(Vec<String>, Vec<String>)> {
    crate::subagents::sync_editable_subagent_renders(paths, reality)?;
    let desired = compute_desired_entries(paths, reality, targets);
    let rendered = compute_desired_rendered_files(
        paths,
        reality,
        targets,
        ProjectionScope::Global,
        &paths.home_dir,
    )?;
    let mut desired_set: BTreeSet<String> = desired.iter().map(|e| e.rel_path.clone()).collect();
    for rendered_file in &rendered {
        desired_set.insert(rendered_file.rel_path.clone());
    }
    let prev_managed: BTreeSet<String> = state
        .global
        .as_ref()
        .map(|g| g.projected_paths.iter().cloned().collect())
        .unwrap_or_default();

    // 1. Remove stale managed global entries from a previous global binding.
    for old_rel in &prev_managed {
        if !desired_set.contains(old_rel.as_str()) {
            let abs = paths.home_dir.join(old_rel);
            let _ = remove_projected_entry(&abs)?;
            cleanup_empty_ancestors(&abs, &paths.home_dir);
        }
    }

    // 2. Materialize desired global symlinks without overwriting unmanaged files or `synced/`.
    let mut projected_paths = Vec::new();
    let mut collisions = Vec::new();
    for entry in desired {
        if config.is_ignored_global_entry(Path::new(&entry.rel_path)) {
            collisions.push(format!(
                "{}: matches ignored_global_patterns",
                entry.rel_path
            ));
            continue;
        }
        let abs = paths.home_dir.join(&entry.rel_path);
        let was_managed = prev_managed.contains(&entry.rel_path);

        if path_exists_or_symlink(&abs) && !is_symlink(&abs) {
            collisions.push(format!(
                "{}: unmanaged file or directory already exists",
                entry.rel_path
            ));
            continue;
        }
        if is_symlink(&abs) {
            let same_target = fs::read_link(&abs)
                .map(|t| t == entry.source_path)
                .unwrap_or(false);
            if !was_managed && !same_target {
                collisions.push(format!(
                    "{}: unmanaged symlink already exists",
                    entry.rel_path
                ));
                continue;
            }
            if same_target {
                projected_paths.push(entry.rel_path);
                continue;
            }
        }

        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
        create_or_replace_symlink(&entry.source_path, &abs)?;
        projected_paths.push(entry.rel_path);
    }

    // 3. Materialize any adapter-generated global managed files safely.
    for rendered_file in &rendered {
        let was_managed = prev_managed.contains(&rendered_file.rel_path);
        match reconcile_rendered_file(&paths.home_dir, rendered_file, was_managed, false)? {
            RenderedOutcome::Written => projected_paths.push(rendered_file.rel_path.clone()),
            RenderedOutcome::SkippedCollision(collision) => {
                collisions.push(format!("{}: {}", collision.rel_path, collision.reason))
            }
        }
    }

    state.global = Some(GlobalBinding {
        reality: reality.name.clone(),
        targets: targets.to_vec(),
        projected_paths: projected_paths.clone(),
        collisions: collisions.clone(),
    });

    Ok((projected_paths, collisions))
}

fn resolve_global_targets(
    config: &Config,
    target_overrides: &[AgentTarget],
) -> Result<Vec<AgentTarget>> {
    if target_overrides.is_empty() {
        return Ok(config
            .default_targets
            .iter()
            .copied()
            .filter(|target| target.adapter().supports_global())
            .collect());
    }

    for target in target_overrides {
        if !target.adapter().supports_global() {
            bail!(
                "agent target '{}' is Workspace-only and not supported by the Global Scope",
                target.as_str()
            );
        }
    }
    Ok(target_overrides.to_vec())
}

/// Remove managed Global Scope projection links and clear `state.global`.
///
/// Returns the previous Reality name and the removed projected paths when a Global
/// Scope Binding was present; leaves global folders to strict isolation (`synced/` untouched).
pub fn clear_global_scope_binding(
    paths: &XdgPaths,
    state: &mut BindingsState,
) -> Result<Option<(String, Vec<String>)>> {
    let Some(binding) = state.global.take() else {
        return Ok(None);
    };

    let mut removed_paths = Vec::new();
    for rel in &binding.projected_paths {
        let abs = paths.home_dir.join(rel);
        if remove_projected_entry(&abs)? {
            removed_paths.push(rel.clone());
        }
        cleanup_empty_ancestors(&abs, &paths.home_dir);
    }

    Ok(Some((binding.reality, removed_paths)))
}

/// Remove the managed global Projection and clear `state.global`, returning global folders
/// to empty strict-isolation mode (leaving `synced/` untouched).
pub fn global_off(paths: &XdgPaths) -> Result<GlobalOffReport> {
    let mut state = BindingsState::load(paths)?;
    let Some((previous_reality, removed_paths)) = clear_global_scope_binding(paths, &mut state)?
    else {
        return Ok(GlobalOffReport {
            scope: GLOBAL_SCOPE_JSON_ID.to_string(),
            previous_reality: None,
            removed_paths: Vec::new(),
        });
    };

    state.save(paths)?;

    Ok(GlobalOffReport {
        scope: GLOBAL_SCOPE_JSON_ID.to_string(),
        previous_reality: Some(previous_reality),
        removed_paths,
    })
}

/// Unproject any managed global links and restore real global Skill folders and Rule files
/// from `snapshot_name` (defaulting to `pre-reality-global`).
pub fn global_restore(
    paths: &XdgPaths,
    snapshot_name: Option<&str>,
) -> Result<GlobalRestoreReport> {
    let snapshot = snapshot_name.unwrap_or(PRE_REALITY_GLOBAL_SNAPSHOT);
    let sidecar_path = paths.reality_dir(snapshot).join(GLOBAL_SNAPSHOT_FILE);
    let has_sidecar = sidecar_path.is_file();
    let has_manifest = paths.reality_manifest_file(snapshot).is_file();

    if !has_sidecar && !has_manifest {
        bail!("snapshot reality '{snapshot}' does not exist");
    }

    // 1. Unproject any active managed global links first.
    let off_report = global_off(paths)?;
    let mut restored_paths = Vec::new();

    if has_sidecar {
        let raw = fs::read_to_string(&sidecar_path).with_context(|| {
            format!(
                "failed to read snapshot metadata {}",
                sidecar_path.display()
            )
        })?;
        let meta: GlobalSnapshot = toml::from_str(&raw).with_context(|| {
            format!(
                "failed to parse snapshot metadata {}",
                sidecar_path.display()
            )
        })?;

        for skill in meta.skills {
            let dst = paths.home_dir.join(&skill.original_rel_path);
            if path_exists_or_symlink(&dst) {
                remove_entry_recursive(&dst)?;
            }
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create directory {}", parent.display()))?;
            }
            if skill.is_symlink {
                if let Some(link_target) = &skill.link_target {
                    if link_target.exists() {
                        create_or_replace_symlink(link_target, &dst)?;
                        restored_paths.push(skill.original_rel_path);
                        continue;
                    }
                }
            }
            copy_entry_recursive(&skill.stored_path, &dst)?;
            restored_paths.push(skill.original_rel_path);
        }

        for rule in meta.rules {
            let dst = paths.home_dir.join(&rule.original_rel_path);
            if path_exists_or_symlink(&dst) {
                remove_entry_recursive(&dst)?;
            }
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create directory {}", parent.display()))?;
            }
            if rule.is_symlink {
                if let Some(link_target) = &rule.link_target {
                    if link_target.exists() {
                        create_or_replace_symlink(link_target, &dst)?;
                        restored_paths.push(rule.original_rel_path);
                        continue;
                    }
                }
            }
            copy_entry_recursive(&rule.stored_path, &dst)?;
            restored_paths.push(rule.original_rel_path);
        }

        return Ok(GlobalRestoreReport {
            snapshot: snapshot.to_string(),
            used_sidecar: true,
            unprojected_paths: off_report.removed_paths,
            restored_paths,
        });
    }

    // Fallback: restore real copies from a regular RealityManifest (no sidecar).
    let config = paths.load_config()?;
    let reality = RealityManifest::load(paths, snapshot)?;
    let mut restored_seen: BTreeSet<String> = BTreeSet::new();
    for target in &config.default_targets {
        let adapter = target.adapter();
        for skill in &reality.skills {
            let src = skill
                .resolved_path
                .clone()
                .unwrap_or_else(|| paths.reality_skills_dir(&reality.name).join(&skill.name));
            if !src.exists() {
                continue;
            }
            let rel = adapter.skill_rel_path(&skill.name);
            if !restored_seen.insert(rel.clone()) {
                continue;
            }
            let dst = paths.home_dir.join(&rel);
            if path_exists_or_symlink(&dst) {
                remove_entry_recursive(&dst)?;
            }
            copy_entry_recursive(&src, &dst)?;
            restored_paths.push(rel);
        }
        for rule in &reality.rules {
            let Some(rel) = adapter.rule_rel_path(&rule.slug) else {
                continue;
            };
            if !restored_seen.insert(rel.clone()) {
                continue;
            }
            let src = rule.resolved_path.clone().unwrap_or_else(|| {
                paths
                    .reality_rules_dir(&reality.name)
                    .join(format!("{}.md", rule.slug))
            });
            if !src.exists() {
                continue;
            }
            let dst = paths.home_dir.join(&rel);
            if path_exists_or_symlink(&dst) {
                remove_entry_recursive(&dst)?;
            }
            copy_entry_recursive(&src, &dst)?;
            restored_paths.push(rel);
        }
    }

    Ok(GlobalRestoreReport {
        snapshot: snapshot.to_string(),
        used_sidecar: false,
        unprojected_paths: off_report.removed_paths,
        restored_paths,
    })
}

fn create_global_snapshot(
    paths: &XdgPaths,
    snapshot_name: &str,
    discovery: &DiscoveryReport,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let mut manifest = RealityManifest::create_empty(
        paths,
        snapshot_name,
        Some("Automatic snapshot of global skills and rules captured before rlt init".to_string()),
    )?;

    let raw_root = paths.reality_dir(snapshot_name).join("snapshot-raw");
    let mut snap_skills = Vec::new();
    let mut snap_rules = Vec::new();

    for skill in &discovery.skills {
        let raw_path = raw_root.join(&skill.original_rel_path);
        copy_entry_deref(&skill.abs_path, &raw_path)?;

        let stored_path = if let Some(meta) = &skill.metadata {
            match store_skill_dir(paths, &meta.name, &raw_path) {
                Ok(stored) => {
                    let entry = SkillEntry {
                        name: meta.name.clone(),
                        description: Some(meta.description.clone()),
                        source: SkillSource::Manual {
                            origin: paths.home_dir.join(&skill.original_rel_path),
                            content_hash: Some(stored.content_hash),
                        },
                        resolved_path: Some(stored.store_path.clone()),
                    };
                    if !manifest.skills.iter().any(|s| s.name == entry.name) {
                        manifest.skills.push(entry);
                    }
                    stored.store_path
                }
                Err(err) => {
                    warnings.push(format!(
                        "could not cache skill '{}' in store ({err}); preserved in snapshot raw copy",
                        skill.original_rel_path
                    ));
                    raw_path
                }
            }
        } else {
            warnings.push(format!(
                "skill '{}' lacks valid SKILL.md; preserved in snapshot raw copy only",
                skill.original_rel_path
            ));
            raw_path
        };

        snap_skills.push(SnapshotSkillEntry {
            name: skill.name.clone(),
            target: skill.target,
            original_rel_path: skill.original_rel_path.clone(),
            is_symlink: skill.is_symlink,
            link_target: skill.link_target.clone(),
            stored_path,
        });
    }

    for rule in &discovery.rules {
        let raw_path = raw_root.join(&rule.original_rel_path);
        copy_entry_deref(&rule.abs_path, &raw_path)?;

        // Also register in manifest.rules for standard `rlt rule list --reality pre-reality-global`.
        if let Ok(raw_bytes) = fs::read(&raw_path) {
            let reality_rule_path = paths
                .reality_rules_dir(snapshot_name)
                .join(format!("{}.md", rule.slug));
            if !reality_rule_path.exists() {
                let _ = write_atomic(&reality_rule_path, &raw_bytes);
            }
            if !manifest.rules.iter().any(|r| r.slug == rule.slug) {
                manifest.rules.push(RuleEntry {
                    slug: rule.slug.clone(),
                    description: None,
                    source: RuleSource::Manual {
                        origin: paths.home_dir.join(&rule.original_rel_path),
                        content_hash: None,
                    },
                    resolved_path: Some(reality_rule_path),
                });
            }
        }

        snap_rules.push(SnapshotRuleEntry {
            slug: rule.slug.clone(),
            original_filename: rule.original_filename.clone(),
            target: rule.target,
            original_rel_path: rule.original_rel_path.clone(),
            is_symlink: rule.is_symlink,
            link_target: rule.link_target.clone(),
            stored_path: raw_path,
        });
    }

    manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));
    manifest.rules.sort_by(|a, b| a.slug.cmp(&b.slug));
    manifest.save(paths)?;

    let snapshot = GlobalSnapshot {
        version: 1,
        created_at: utc_now_rfc3339(),
        skills: snap_skills,
        rules: snap_rules,
    };
    let raw = toml::to_string_pretty(&snapshot).context("failed to serialize global snapshot")?;
    let sidecar_path = paths.reality_dir(snapshot_name).join(GLOBAL_SNAPSHOT_FILE);
    write_atomic(&sidecar_path, raw.as_bytes())?;

    Ok(())
}

fn ensure_reality_exists(paths: &XdgPaths, name: &str, description: Option<&str>) -> Result<()> {
    if !paths.reality_manifest_file(name).exists() {
        RealityManifest::create_empty(paths, name, description.map(str::to_string))?;
    }
    Ok(())
}

fn import_selected_items(
    paths: &XdgPaths,
    target_reality: &str,
    discovery: &DiscoveryReport,
    selected_indices: &[usize],
    warnings: &mut Vec<String>,
) -> Result<(Vec<String>, Vec<String>)> {
    let selected: BTreeSet<usize> = selected_indices.iter().copied().collect();
    let mut manifest = RealityManifest::load(paths, target_reality)?;
    let mut adopted_skills = Vec::new();
    let mut adopted_rules = Vec::new();

    for (idx, skill) in discovery.skills.iter().enumerate() {
        if !selected.contains(&idx) {
            continue;
        }
        let Some(meta) = &skill.metadata else {
            warnings.push(format!(
                "skipped importing '{}' into '{target_reality}' (missing or invalid SKILL.md)",
                skill.original_rel_path
            ));
            continue;
        };

        let stored = store_skill_dir(paths, &meta.name, &skill.abs_path)?;
        let entry = SkillEntry {
            name: meta.name.clone(),
            description: Some(meta.description.clone()),
            source: SkillSource::Manual {
                origin: skill.abs_path.clone(),
                content_hash: Some(stored.content_hash),
            },
            resolved_path: Some(stored.store_path),
        };
        if let Some(existing) = manifest.skills.iter_mut().find(|s| s.name == meta.name) {
            *existing = entry;
        } else {
            manifest.skills.push(entry);
        }
        if !adopted_skills.contains(&meta.name) {
            adopted_skills.push(meta.name.clone());
        }
    }

    manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));
    manifest.save(paths)?;

    let skill_count = discovery.skills.len();
    for (offset, rule) in discovery.rules.iter().enumerate() {
        if !selected.contains(&(skill_count + offset)) {
            continue;
        }
        match add_rule(
            paths,
            target_reality,
            &rule.abs_path,
            Some(&rule.slug),
            false,
        ) {
            Ok(res) => {
                if !adopted_rules.contains(&res.entry.slug) {
                    adopted_rules.push(res.entry.slug);
                }
            }
            Err(err) => {
                warnings.push(format!(
                    "skipped importing rule '{}' into '{target_reality}': {err}",
                    rule.original_rel_path
                ));
            }
        }
    }

    adopted_skills.sort();
    adopted_rules.sort();
    Ok((adopted_skills, adopted_rules))
}

fn remove_discovered_originals(
    discovery: &DiscoveryReport,
    selected_indices: &[usize],
) -> Result<Vec<String>> {
    let selected: BTreeSet<usize> = selected_indices.iter().copied().collect();
    let mut removed = Vec::new();
    for (idx, skill) in discovery.skills.iter().enumerate() {
        if !selected.contains(&idx) {
            continue;
        }
        if path_exists_or_symlink(&skill.abs_path) {
            remove_entry_recursive(&skill.abs_path)?;
            removed.push(skill.original_rel_path.clone());
        }
    }
    let skill_count = discovery.skills.len();
    for (offset, rule) in discovery.rules.iter().enumerate() {
        if !selected.contains(&(skill_count + offset)) {
            continue;
        }
        if path_exists_or_symlink(&rule.abs_path) {
            remove_entry_recursive(&rule.abs_path)?;
            removed.push(rule.original_rel_path.clone());
        }
    }
    Ok(removed)
}

fn format_discovery_labels(discovery: &DiscoveryReport) -> Vec<String> {
    let mut labels = Vec::with_capacity(discovery.total_items());
    for s in &discovery.skills {
        labels.push(format!("skill: {} ({})", s.name, s.original_rel_path));
    }
    for r in &discovery.rules {
        labels.push(format!("rule:  {} ({})", r.slug, r.original_rel_path));
    }
    labels
}

fn path_exists_or_symlink(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

fn remove_entry_recursive(path: &Path) -> Result<()> {
    let meta =
        fs::symlink_metadata(path).with_context(|| format!("failed to stat {}", path.display()))?;
    if meta.file_type().is_symlink() || meta.is_file() {
        fs::remove_file(path).with_context(|| format!("failed to remove {}", path.display()))?;
    } else if meta.is_dir() {
        fs::remove_dir_all(path)
            .with_context(|| format!("failed to remove directory {}", path.display()))?;
    }
    Ok(())
}

/// Copy `src` to `dst`, dereferencing top-level symlinks so snapshot raw copies always hold real data.
fn copy_entry_deref(src: &Path, dst: &Path) -> Result<()> {
    let meta = fs::metadata(src).with_context(|| format!("failed to stat {}", src.display()))?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)
            .with_context(|| format!("failed to create directory {}", dst.display()))?;
        for entry in
            fs::read_dir(src).with_context(|| format!("failed to read {}", src.display()))?
        {
            let entry = entry?;
            copy_entry_deref(&entry.path(), &dst.join(entry.file_name()))?;
        }
        return Ok(());
    }
    fs::copy(src, dst)
        .with_context(|| format!("failed to copy {} to {}", src.display(), dst.display()))?;
    Ok(())
}

fn copy_entry_recursive(src: &Path, dst: &Path) -> Result<()> {
    let meta =
        fs::symlink_metadata(src).with_context(|| format!("failed to stat {}", src.display()))?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src)
            .with_context(|| format!("failed to read symlink {}", src.display()))?;
        create_or_replace_symlink(&target, dst)?;
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)
            .with_context(|| format!("failed to create directory {}", dst.display()))?;
        for entry in
            fs::read_dir(src).with_context(|| format!("failed to read {}", src.display()))?
        {
            let entry = entry?;
            copy_entry_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
        return Ok(());
    }
    fs::copy(src, dst)
        .with_context(|| format!("failed to copy {} to {}", src.display(), dst.display()))?;
    Ok(())
}

#[cfg(unix)]
fn create_or_replace_symlink(src: &Path, dst: &Path) -> Result<()> {
    let parent = dst
        .parent()
        .with_context(|| format!("destination has no parent: {}", dst.display()))?;
    let file_name = dst.file_name().and_then(|n| n.to_str()).unwrap_or("link");
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let tmp_link = parent.join(format!(".{file_name}.rlt-tmp.{pid}.{nanos}"));

    std::os::unix::fs::symlink(src, &tmp_link).with_context(|| {
        format!(
            "failed to create temp symlink {} -> {}",
            tmp_link.display(),
            src.display()
        )
    })?;

    fs::rename(&tmp_link, dst).with_context(|| {
        let _ = fs::remove_file(&tmp_link);
        format!("failed to replace symlink {}", dst.display())
    })
}

#[cfg(not(unix))]
fn create_or_replace_symlink(src: &Path, dst: &Path) -> Result<()> {
    if is_symlink(dst) {
        fs::remove_file(dst)?;
    }
    if src.is_dir() {
        std::os::windows::fs::symlink_dir(src, dst)?;
    } else {
        std::os::windows::fs::symlink_file(src, dst)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    struct MockPrompter {
        confirm_answer: bool,
        select_indices: Vec<usize>,
    }

    impl Prompter for MockPrompter {
        fn confirm(&self, _message: &str, _default: bool) -> std::io::Result<bool> {
            Ok(self.confirm_answer)
        }

        fn multi_select(&self, _message: &str, _items: &[String]) -> std::io::Result<Vec<usize>> {
            Ok(self.select_indices.clone())
        }
    }

    fn setup_paths() -> (TempDir, XdgPaths) {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let cfg = tmp.path().join("config");
        let data = tmp.path().join("data");
        fs::create_dir_all(&home).unwrap();
        let paths = XdgPaths::from_roots(home, cfg, data);
        (tmp, paths)
    }

    #[test]
    fn interactive_init_snapshots_all_even_when_user_selects_subset() {
        let (_tmp, paths) = setup_paths();
        let s1 = paths.home_dir.join(".agents/skills/one");
        let s2 = paths.home_dir.join(".claude/skills/two");
        fs::create_dir_all(&s1).unwrap();
        fs::create_dir_all(&s2).unwrap();
        fs::write(
            s1.join("SKILL.md"),
            "---\nname: one\ndescription: First\n---\n\nOne\n",
        )
        .unwrap();
        fs::write(
            s2.join("SKILL.md"),
            "---\nname: two\ndescription: Second\n---\n\nTwo\n",
        )
        .unwrap();

        let prompter = MockPrompter {
            confirm_answer: true,
            select_indices: vec![0],
        };

        let report = init_global(&paths, None, false, true, &prompter).unwrap();
        assert_eq!(
            report.snapshot_reality.as_deref(),
            Some(PRE_REALITY_GLOBAL_SNAPSHOT)
        );
        assert_eq!(report.adopted_skills, vec!["one"]);

        // Snapshot MUST contain both skills even though only index 0 was selected for `default`.
        let snap = RealityManifest::load(&paths, PRE_REALITY_GLOBAL_SNAPSHOT).unwrap();
        assert_eq!(snap.skills.len(), 2);

        // Only the selected original is removed; unselected items MUST remain on disk.
        assert!(!s1.exists());
        assert!(s2.join("SKILL.md").is_file());

        // Restore brings BOTH back to exact original locations.
        let restore = global_restore(&paths, None).unwrap();
        assert_eq!(restore.restored_paths.len(), 2);
        assert!(s1.join("SKILL.md").is_file());
        assert!(s2.join("SKILL.md").is_file());
    }

    #[test]
    fn interactive_adopt_only_removes_selected_originals() {
        let (_tmp, paths) = setup_paths();
        let s1 = paths.home_dir.join(".agents/skills/pick");
        let s2 = paths.home_dir.join(".claude/skills/leave");
        fs::create_dir_all(&s1).unwrap();
        fs::create_dir_all(&s2).unwrap();
        fs::write(
            s1.join("SKILL.md"),
            "---\nname: pick\ndescription: Pick\n---\n",
        )
        .unwrap();
        fs::write(
            s2.join("SKILL.md"),
            "---\nname: leave\ndescription: Leave\n---\n",
        )
        .unwrap();

        let prompter = MockPrompter {
            confirm_answer: true,
            select_indices: vec![0],
        };

        let report = adopt_global(&paths, None, true, &prompter).unwrap();
        assert_eq!(report.adopted_skills, vec!["pick"]);
        assert_eq!(report.removed_global_paths, vec![".agents/skills/pick"]);
        assert!(!s1.exists());
        assert!(s2.join("SKILL.md").is_file());
    }

    #[test]
    fn interactive_init_abort_leaves_global_files_untouched() {
        let (_tmp, paths) = setup_paths();
        let s1 = paths.home_dir.join(".agents/skills/keep");
        fs::create_dir_all(&s1).unwrap();
        fs::write(
            s1.join("SKILL.md"),
            "---\nname: keep\ndescription: Keep\n---\n",
        )
        .unwrap();

        let prompter = MockPrompter {
            confirm_answer: false,
            select_indices: vec![],
        };

        assert!(init_global(&paths, None, false, true, &prompter).is_err());
        assert!(s1.join("SKILL.md").is_file());
    }
}
