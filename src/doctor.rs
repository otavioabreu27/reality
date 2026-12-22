use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use serde::Serialize;

use crate::config::XdgPaths;
use crate::domain::{
    BindingsState, ContentEntry, ContentSource, RealityManifest, RuleEntry, SkillEntry,
    SourceDeclaration, SubagentEntry, WorkspaceBinding,
};
use crate::projection::{
    compute_desired_entries, compute_desired_rendered_files, find_git_info_exclude, is_git_tracked,
    reconcile_workspace, GIT_EXCLUDE_END, GIT_EXCLUDE_START,
};
use crate::source::{load_latest_snapshot, load_registry};
use crate::targets::ProjectionScope;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ok,
    Warning,
    Error,
    Fixed,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticFinding {
    pub code: String,
    pub status: CheckStatus,
    pub scope: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DoctorSummary {
    pub ok: usize,
    pub warnings: usize,
    pub errors: usize,
    pub fixed: usize,
    pub unresolved: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub healthy: bool,
    pub fixed_mode: bool,
    pub findings: Vec<DiagnosticFinding>,
    pub summary: DoctorSummary,
}

impl DoctorReport {
    fn from_findings(fixed_mode: bool, findings: Vec<DiagnosticFinding>) -> Self {
        let mut summary = DoctorSummary::default();
        for f in &findings {
            match f.status {
                CheckStatus::Ok => summary.ok += 1,
                CheckStatus::Warning => summary.warnings += 1,
                CheckStatus::Error => summary.errors += 1,
                CheckStatus::Fixed => summary.fixed += 1,
            }
        }
        summary.unresolved = summary.errors;
        Self {
            healthy: summary.unresolved == 0,
            fixed_mode,
            findings,
            summary,
        }
    }
}

/// Inspect managed Realities, store/editable references, workspace bindings,
/// projected symlinks, and local `.git/info/exclude` blocks.
///
/// When `fix` is true:
/// - prunes stale bindings for non-existent workspace directories
/// - re-materializes missing or broken managed symlinks for valid bindings
/// - restores missing managed `.git/info/exclude` blocks without overwriting
///   repository-tracked or unmanaged files
pub fn run_doctor(paths: &XdgPaths, fix: bool) -> Result<DoctorReport> {
    let mut findings = Vec::new();

    // 1. Inspect managed Realities and their skill/rule source references.
    let realities_list = RealityManifest::load_all(paths)?;
    let mut realities_by_name = BTreeMap::new();

    if realities_list.is_empty() {
        findings.push(DiagnosticFinding {
            code: "no_realities".to_string(),
            status: CheckStatus::Ok,
            scope: "realities".to_string(),
            message: "No managed realities configured".to_string(),
            path: None,
            hint: None,
        });
    }

    for reality in realities_list {
        check_reality_sources(paths, &reality, &mut findings);
        realities_by_name.insert(reality.name.clone(), reality);
    }

    // 2. Inspect workspace bindings WITHOUT auto-pruning so missing workspaces are reported.
    let mut state = BindingsState::load(paths)?;
    let mut state_dirty = false;
    let snapshot: Vec<(PathBuf, WorkspaceBinding)> = state
        .workspaces
        .iter()
        .map(|(p, b)| (p.clone(), b.clone()))
        .collect();

    for (ws_path, binding) in snapshot {
        let scope = format!("workspace:{}", ws_path.display());

        if !ws_path.exists() {
            if fix {
                state.workspaces.remove(&ws_path);
                state_dirty = true;
                findings.push(DiagnosticFinding {
                    code: "missing_workspace".to_string(),
                    status: CheckStatus::Fixed,
                    scope,
                    message: "Pruned stale binding for missing workspace directory".to_string(),
                    path: Some(ws_path.display().to_string()),
                    hint: None,
                });
            } else {
                findings.push(DiagnosticFinding {
                    code: "missing_workspace".to_string(),
                    status: CheckStatus::Error,
                    scope,
                    message: "Bound workspace directory no longer exists on disk".to_string(),
                    path: Some(ws_path.display().to_string()),
                    hint: Some("Run `rlt doctor --fix` to prune the stale binding.".to_string()),
                });
            }
            continue;
        }

        let Some(reality) = realities_by_name.get(&binding.reality) else {
            findings.push(DiagnosticFinding {
                code: "missing_reality".to_string(),
                status: CheckStatus::Error,
                scope,
                message: format!(
                    "Workspace is bound to missing reality '{}'",
                    binding.reality
                ),
                path: Some(ws_path.display().to_string()),
                hint: Some("Run `rlt off` in the workspace or recreate the reality.".to_string()),
            });
            continue;
        };

        let mut needs_reconcile = false;
        let desired = compute_desired_entries(paths, reality, &binding.targets);

        for entry in &desired {
            let abs = ws_path.join(&entry.rel_path);
            let path_str = abs.display().to_string();

            if is_git_tracked(&ws_path, &entry.rel_path) {
                findings.push(DiagnosticFinding {
                    code: "git_tracked_collision".to_string(),
                    status: CheckStatus::Warning,
                    scope: scope.clone(),
                    message: format!(
                        "Projected path '{}' is tracked in Git and will not be overwritten",
                        entry.rel_path
                    ),
                    path: Some(path_str),
                    hint: None,
                });
                continue;
            }

            match abs.symlink_metadata() {
                Err(_) => {
                    if entry.source_path.exists() {
                        if fix {
                            needs_reconcile = true;
                            findings.push(DiagnosticFinding {
                                code: "missing_symlink".to_string(),
                                status: CheckStatus::Fixed,
                                scope: scope.clone(),
                                message: format!(
                                    "Re-materialized missing projected symlink '{}'",
                                    entry.rel_path
                                ),
                                path: Some(path_str),
                                hint: None,
                            });
                        } else {
                            findings.push(DiagnosticFinding {
                                code: "missing_symlink".to_string(),
                                status: CheckStatus::Error,
                                scope: scope.clone(),
                                message: format!(
                                    "Projected symlink '{}' is missing",
                                    entry.rel_path
                                ),
                                path: Some(path_str),
                                hint: Some(
                                    "Run `rlt doctor --fix` to re-materialize it.".to_string(),
                                ),
                            });
                        }
                    } else {
                        findings.push(DiagnosticFinding {
                            code: "missing_symlink".to_string(),
                            status: CheckStatus::Error,
                            scope: scope.clone(),
                            message: format!(
                                "Projected symlink '{}' is missing and its source path does not exist",
                                entry.rel_path
                            ),
                            path: Some(path_str),
                            hint: Some("Restore the missing source path or remove the package.".to_string()),
                        });
                    }
                }
                Ok(meta) if meta.file_type().is_symlink() => {
                    let link_target = fs::read_link(&abs).ok();
                    if !abs.exists() {
                        if entry.source_path.exists() && fix {
                            needs_reconcile = true;
                            findings.push(DiagnosticFinding {
                                code: "broken_symlink".to_string(),
                                status: CheckStatus::Fixed,
                                scope: scope.clone(),
                                message: format!(
                                    "Repaired broken projected symlink '{}'",
                                    entry.rel_path
                                ),
                                path: Some(path_str),
                                hint: None,
                            });
                        } else {
                            let hint = if entry.source_path.exists() {
                                "Run `rlt doctor --fix` to repair it."
                            } else {
                                "Restore the missing source path or remove the package."
                            };
                            findings.push(DiagnosticFinding {
                                code: "broken_symlink".to_string(),
                                status: CheckStatus::Error,
                                scope: scope.clone(),
                                message: format!(
                                    "Projected symlink '{}' is broken (target does not exist)",
                                    entry.rel_path
                                ),
                                path: Some(path_str),
                                hint: Some(hint.to_string()),
                            });
                        }
                    } else if link_target.as_deref() != Some(entry.source_path.as_path()) {
                        findings.push(DiagnosticFinding {
                            code: "replaced_symlink".to_string(),
                            status: CheckStatus::Error,
                            scope: scope.clone(),
                            message: format!(
                                "Projected symlink '{}' points to a different target than expected",
                                entry.rel_path
                            ),
                            path: Some(path_str),
                            hint: Some(
                                "Inspect the symlink and remove or fix it manually before re-running `rlt shift`."
                                    .to_string(),
                            ),
                        });
                    } else {
                        findings.push(DiagnosticFinding {
                            code: "symlink_ok".to_string(),
                            status: CheckStatus::Ok,
                            scope: scope.clone(),
                            message: format!("Projected symlink '{}' is healthy", entry.rel_path),
                            path: Some(path_str),
                            hint: None,
                        });
                    }
                }
                Ok(_) => {
                    findings.push(DiagnosticFinding {
                        code: "replaced_symlink".to_string(),
                        status: CheckStatus::Error,
                        scope: scope.clone(),
                        message: format!(
                            "Projected path '{}' was replaced by an unmanaged file or directory",
                            entry.rel_path
                        ),
                        path: Some(path_str),
                        hint: Some(
                            "Move or remove the unmanaged file so `rlt` can project safely."
                                .to_string(),
                        ),
                    });
                }
            }
        }

        // Check adapter-generated managed files (for example Codex's AGENTS.override.md).
        let rendered = match compute_desired_rendered_files(
            paths,
            reality,
            &binding.targets,
            ProjectionScope::Workspace,
            &ws_path,
        ) {
            Ok(rendered) => rendered,
            Err(err) => {
                findings.push(DiagnosticFinding {
                    code: "render_error".to_string(),
                    status: CheckStatus::Error,
                    scope: scope.clone(),
                    message: format!(
                        "Failed to render managed projections for Reality '{}': {err:#}",
                        binding.reality
                    ),
                    path: None,
                    hint: Some(
                        "Fix the invalid or missing content source and re-run `rlt doctor`."
                            .to_string(),
                    ),
                });
                Vec::new()
            }
        };
        for rendered_file in &rendered {
            let abs = ws_path.join(&rendered_file.rel_path);
            let path_str = abs.display().to_string();
            let rel = &rendered_file.rel_path;
            let key = rendered_file.diagnostic_key;

            if is_git_tracked(&ws_path, rel) {
                findings.push(DiagnosticFinding {
                    code: "git_tracked_collision".to_string(),
                    status: CheckStatus::Warning,
                    scope: scope.clone(),
                    message: format!(
                        "Projected path '{rel}' is tracked in Git and will not be overwritten"
                    ),
                    path: Some(path_str),
                    hint: None,
                });
                continue;
            }

            match abs.symlink_metadata() {
                Err(_) => {
                    if fix {
                        needs_reconcile = true;
                        findings.push(DiagnosticFinding {
                            code: format!("missing_{key}"),
                            status: CheckStatus::Fixed,
                            scope: scope.clone(),
                            message: format!("Re-synthesized missing '{rel}'"),
                            path: Some(path_str),
                            hint: None,
                        });
                    } else {
                        findings.push(DiagnosticFinding {
                            code: format!("missing_{key}"),
                            status: CheckStatus::Error,
                            scope: scope.clone(),
                            message: format!("Managed '{rel}' is missing"),
                            path: Some(path_str),
                            hint: Some("Run `rlt doctor --fix` to re-synthesize it.".to_string()),
                        });
                    }
                }
                Ok(meta) if meta.file_type().is_symlink() || meta.is_dir() => {
                    findings.push(DiagnosticFinding {
                        code: format!("unmanaged_{key}"),
                        status: CheckStatus::Error,
                        scope: scope.clone(),
                        message: format!("'{rel}' exists but is not managed by rlt"),
                        path: Some(path_str),
                        hint: Some(
                            "Move or remove the unmanaged file so `rlt` can synthesize it safely."
                                .to_string(),
                        ),
                    });
                }
                Ok(_) => {
                    let content = fs::read(&abs).unwrap_or_default();
                    if content.starts_with(rendered_file.managed_header.as_bytes()) {
                        findings.push(DiagnosticFinding {
                            code: format!("{key}_ok"),
                            status: CheckStatus::Ok,
                            scope: scope.clone(),
                            message: format!("Managed '{rel}' is healthy"),
                            path: Some(path_str),
                            hint: None,
                        });
                    } else {
                        findings.push(DiagnosticFinding {
                            code: format!("unmanaged_{key}"),
                            status: CheckStatus::Error,
                            scope: scope.clone(),
                            message: format!("'{rel}' exists but is not managed by rlt"),
                            path: Some(path_str),
                            hint: Some(
                                "Move or remove the unmanaged file so `rlt` can synthesize it safely."
                                    .to_string(),
                            ),
                        });
                    }
                }
            }
        }

        // Check `.git/info/exclude` managed block for Git workspaces.
        if let Some(exclude_path) = find_git_info_exclude(&ws_path) {
            let content = fs::read_to_string(&exclude_path).unwrap_or_default();
            let has_block =
                content.contains(GIT_EXCLUDE_START) && content.contains(GIT_EXCLUDE_END);
            if !has_block {
                if fix {
                    needs_reconcile = true;
                    findings.push(DiagnosticFinding {
                        code: "missing_git_exclude".to_string(),
                        status: CheckStatus::Fixed,
                        scope: scope.clone(),
                        message: "Restored missing managed block in .git/info/exclude".to_string(),
                        path: Some(exclude_path.display().to_string()),
                        hint: None,
                    });
                } else {
                    findings.push(DiagnosticFinding {
                        code: "missing_git_exclude".to_string(),
                        status: CheckStatus::Error,
                        scope: scope.clone(),
                        message: "Managed block is missing from .git/info/exclude".to_string(),
                        path: Some(exclude_path.display().to_string()),
                        hint: Some(
                            "Run `rlt doctor --fix` to restore the managed block.".to_string(),
                        ),
                    });
                }
            } else {
                findings.push(DiagnosticFinding {
                    code: "git_exclude_ok".to_string(),
                    status: CheckStatus::Ok,
                    scope: scope.clone(),
                    message: "Managed block present in .git/info/exclude".to_string(),
                    path: Some(exclude_path.display().to_string()),
                    hint: None,
                });
            }
        }

        if fix && needs_reconcile {
            let report =
                reconcile_workspace(paths, reality, &ws_path, &binding.targets, Some(&binding))?;
            state.workspaces.insert(
                ws_path.clone(),
                WorkspaceBinding {
                    reality: binding.reality,
                    targets: binding.targets,
                    projected_paths: report.projected_paths,
                    collisions: report
                        .collisions
                        .into_iter()
                        .map(|c| format!("{}: {}", c.rel_path, c.reason))
                        .collect(),
                },
            );
            state_dirty = true;
        }
    }

    if state_dirty {
        state.save(paths)?;
    }

    Ok(DoctorReport::from_findings(fix, findings))
}

trait DoctorContentEntry: ContentEntry {
    const NOUN: &'static str;
    const OK_CODE: &'static str;

    fn missing_code(source: &ContentSource) -> &'static str;
    fn missing_hint(source: &ContentSource) -> &'static str;
    fn source_path(
        &self,
        paths: &XdgPaths,
        reality: &RealityManifest,
        source: &ContentSource,
    ) -> PathBuf;
    fn validate_source(&self, source_path: Option<&PathBuf>) -> Result<()>;
}

impl DoctorContentEntry for SkillEntry {
    const NOUN: &'static str = "Skill";
    const OK_CODE: &'static str = "skill_source_ok";

    fn missing_code(source: &ContentSource) -> &'static str {
        match source {
            ContentSource::Editable { .. } => "missing_editable_skill",
            ContentSource::Manual { .. } => "missing_manual_skill",
            ContentSource::Source { .. } => "missing_source_skill",
        }
    }

    fn missing_hint(source: &ContentSource) -> &'static str {
        match source {
            ContentSource::Editable { .. } => {
                "Restore the editable skill directory or uninstall it from the reality."
            }
            ContentSource::Manual { .. } => {
                "Reinstall the skill into the reality to restore its stored copy."
            }
            ContentSource::Source { .. } => {
                "Run `rlt shift` or `rlt update` while online to restore the shared snapshot."
            }
        }
    }

    fn source_path(
        &self,
        paths: &XdgPaths,
        _reality: &RealityManifest,
        source: &ContentSource,
    ) -> PathBuf {
        let fallback = match source {
            ContentSource::Editable { path } => path.clone(),
            ContentSource::Manual { origin, .. } => origin.clone(),
            ContentSource::Source { .. } => paths.store_dir().join("skills").join(&self.name),
        };
        self.resolved_path.clone().unwrap_or(fallback)
    }

    fn validate_source(&self, _source_path: Option<&PathBuf>) -> Result<()> {
        Ok(())
    }
}

impl DoctorContentEntry for RuleEntry {
    const NOUN: &'static str = "Rule";
    const OK_CODE: &'static str = "rule_source_ok";

    fn missing_code(source: &ContentSource) -> &'static str {
        match source {
            ContentSource::Editable { .. } => "missing_editable_rule",
            ContentSource::Manual { .. } => "missing_manual_rule",
            ContentSource::Source { .. } => "missing_source_rule",
        }
    }

    fn missing_hint(source: &ContentSource) -> &'static str {
        match source {
            ContentSource::Editable { .. } => {
                "Restore the editable rule file or remove it from the reality."
            }
            ContentSource::Manual { .. } => {
                "Re-add the rule to the reality to restore its stored copy."
            }
            ContentSource::Source { .. } => {
                "Run `rlt shift` or `rlt update` while online to restore the shared snapshot."
            }
        }
    }

    fn source_path(
        &self,
        paths: &XdgPaths,
        _reality: &RealityManifest,
        source: &ContentSource,
    ) -> PathBuf {
        let fallback = match source {
            ContentSource::Editable { path } => path.clone(),
            ContentSource::Manual { origin, .. } => origin.clone(),
            ContentSource::Source { .. } => paths.store_dir().join("rules").join(&self.slug),
        };
        self.resolved_path.clone().unwrap_or(fallback)
    }

    fn validate_source(&self, _source_path: Option<&PathBuf>) -> Result<()> {
        Ok(())
    }
}

impl DoctorContentEntry for SubagentEntry {
    const NOUN: &'static str = "Subagent";
    const OK_CODE: &'static str = "subagent_source_ok";

    fn missing_code(source: &ContentSource) -> &'static str {
        match source {
            ContentSource::Editable { .. } => "missing_editable_subagent",
            ContentSource::Manual { .. } => "missing_manual_subagent",
            ContentSource::Source { .. } => "missing_source_subagent",
        }
    }

    fn missing_hint(source: &ContentSource) -> &'static str {
        match source {
            ContentSource::Editable { .. } => {
                "Restore the editable subagent file or remove it from the reality."
            }
            ContentSource::Manual { .. } => {
                "Re-add the subagent to the reality to restore its stored copy."
            }
            ContentSource::Source { .. } => {
                "Run `rlt shift` or `rlt update` while online to restore the shared snapshot."
            }
        }
    }

    fn source_path(
        &self,
        paths: &XdgPaths,
        _reality: &RealityManifest,
        source: &ContentSource,
    ) -> PathBuf {
        if let ContentSource::Editable { path } = source {
            return path.clone();
        }
        let fallback = match source {
            ContentSource::Editable { path } => path.clone(),
            ContentSource::Manual { origin, .. } => origin.clone(),
            ContentSource::Source { .. } => paths.store_dir().join("subagents").join(&self.name),
        };
        self.resolved_path.clone().unwrap_or(fallback)
    }

    fn validate_source(&self, source_path: Option<&PathBuf>) -> Result<()> {
        let source_path = source_path.ok_or_else(|| anyhow::anyhow!("missing source path"))?;
        match &self.source {
            ContentSource::Editable { .. } => {
                crate::subagents::parse_editable_subagent(source_path, &self.name)?;
            }
            _ => {
                let raw = fs::read_to_string(source_path)?;
                let parsed = crate::subagents::parse_subagent(&raw)?;
                if parsed.name != self.name {
                    anyhow::bail!(
                        "subagent '{}' does not match frontmatter name '{}'",
                        self.name,
                        parsed.name
                    );
                }
            }
        }
        Ok(())
    }
}

fn check_content_entries<E: DoctorContentEntry>(
    entries: &[E],
    paths: &XdgPaths,
    reality: &RealityManifest,
    scope: &str,
    findings: &mut Vec<DiagnosticFinding>,
) {
    for entry in entries {
        let source = entry.content_source();
        if let ContentSource::Source { source, .. } = source {
            if !reality.sources.iter().any(|decl| decl.id() == source) {
                findings.push(DiagnosticFinding {
                    code: "unknown_source_reference".to_string(),
                    status: CheckStatus::Error,
                    scope: scope.to_string(),
                    message: format!(
                        "{} '{}' references unknown source '{}'",
                        E::NOUN,
                        entry.content_name(),
                        source
                    ),
                    path: None,
                    hint: Some(
                        "Re-import or recreate the Reality from a valid manifest.".to_string(),
                    ),
                });
            }
        }
        let source_path = entry.source_path(paths, reality, source);
        if source_path.exists() {
            match entry.validate_source(Some(&source_path)) {
                Ok(()) => findings.push(DiagnosticFinding {
                    code: E::OK_CODE.to_string(),
                    status: CheckStatus::Ok,
                    scope: scope.to_string(),
                    message: format!(
                        "{} '{}' source path is present",
                        E::NOUN,
                        entry.content_name()
                    ),
                    path: Some(source_path.display().to_string()),
                    hint: None,
                }),
                Err(err) => findings.push(DiagnosticFinding {
                    code: "invalid_subagent_source".to_string(),
                    status: CheckStatus::Error,
                    scope: scope.to_string(),
                    message: format!(
                        "{} '{}' definition is invalid: {err:#}",
                        E::NOUN,
                        entry.content_name()
                    ),
                    path: Some(source_path.display().to_string()),
                    hint: Some(
                        "Restore a valid canonical Subagent markdown definition with name, description, and body."
                            .to_string(),
                    ),
                }),
            }
        } else {
            findings.push(DiagnosticFinding {
                code: E::missing_code(source).to_string(),
                status: CheckStatus::Error,
                scope: scope.to_string(),
                message: format!(
                    "{} '{}' source path does not exist",
                    E::NOUN,
                    entry.content_name()
                ),
                path: Some(source_path.display().to_string()),
                hint: Some(E::missing_hint(source).to_string()),
            });
        }
    }
}

fn check_reality_sources(
    paths: &XdgPaths,
    reality: &RealityManifest,
    findings: &mut Vec<DiagnosticFinding>,
) {
    let scope = format!("reality:{}", reality.name);
    let registry = load_registry(paths).ok();

    for declaration in &reality.sources {
        check_source_declaration(paths, &scope, declaration, registry.as_ref(), findings);
    }

    check_content_entries(&reality.skills, paths, reality, &scope, findings);
    check_content_entries(&reality.rules, paths, reality, &scope, findings);
    check_content_entries(&reality.subagents, paths, reality, &scope, findings);
}

fn check_source_declaration(
    paths: &XdgPaths,
    scope: &str,
    declaration: &SourceDeclaration,
    registry: Option<&crate::source::SourceRegistry>,
    findings: &mut Vec<DiagnosticFinding>,
) {
    let descriptor = declaration.descriptor();
    let identity = descriptor.identity();
    let entry = registry.and_then(|reg| reg.find(&descriptor));
    let Some(entry) = entry else {
        findings.push(DiagnosticFinding {
            code: "missing_source_snapshot".to_string(),
            status: CheckStatus::Error,
            scope: scope.to_string(),
            message: format!(
                "Source '{}' has no cached snapshot; run `rlt shift` or `rlt update` while online",
                identity
            ),
            path: None,
            hint: Some(
                "Fetch the Source while upstream is reachable to populate the shared cache."
                    .to_string(),
            ),
        });
        return;
    };

    match load_latest_snapshot(paths, &descriptor) {
        Ok(Some(snapshot)) => {
            let message = format!(
                "Source '{}' snapshot is cached at revision {} ({})",
                identity,
                crate::domain::short_hash(&snapshot.revision),
                snapshot.snapshot_hash
            );
            if entry.latest.status == crate::source::RefreshStatus::OfflineFallback {
                findings.push(DiagnosticFinding {
                    code: "source_offline_cache".to_string(),
                    status: CheckStatus::Warning,
                    scope: scope.to_string(),
                    message: format!(
                        "{}; last refresh used cached snapshot: {}",
                        message,
                        entry
                            .latest
                            .warning
                            .as_deref()
                            .unwrap_or("upstream unavailable")
                    ),
                    path: None,
                    hint: Some(
                        "Run `rlt shift` or `rlt update` when upstream is reachable to refresh."
                            .to_string(),
                    ),
                });
            } else {
                findings.push(DiagnosticFinding {
                    code: "source_snapshot_ok".to_string(),
                    status: CheckStatus::Ok,
                    scope: scope.to_string(),
                    message,
                    path: None,
                    hint: None,
                });
            }
        }
        Ok(None) => findings.push(DiagnosticFinding {
            code: "missing_source_snapshot".to_string(),
            status: CheckStatus::Error,
            scope: scope.to_string(),
            message: format!(
                "Source '{}' has no cached snapshot; run `rlt shift` or `rlt update` while online",
                identity
            ),
            path: None,
            hint: Some("Fetch the Source while upstream is reachable.".to_string()),
        }),
        Err(err) => findings.push(DiagnosticFinding {
            code: "invalid_source_snapshot".to_string(),
            status: CheckStatus::Error,
            scope: scope.to_string(),
            message: format!(
                "Source '{}' cached snapshot failed integrity validation: {err:#}",
                identity
            ),
            path: None,
            hint: Some(
                "Run `rlt shift` or `rlt update` while online to fetch a fresh snapshot."
                    .to_string(),
            ),
        }),
    }
}
