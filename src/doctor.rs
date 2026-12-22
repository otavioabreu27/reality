use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use serde::Serialize;

use crate::config::XdgPaths;
use crate::domain::{
    BindingsState, RealityManifest, RuleSource, SkillSource, SourceDeclaration, SubagentSource,
    WorkspaceBinding,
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

    for skill in &reality.skills {
        let (code_missing, source_path, hint) = match &skill.source {
            SkillSource::Editable { path } => (
                "missing_editable_skill",
                skill.resolved_path.clone().unwrap_or_else(|| path.clone()),
                "Restore the editable skill directory or uninstall it from the reality.",
            ),
            SkillSource::Manual { origin, .. } => (
                "missing_manual_skill",
                skill
                    .resolved_path
                    .clone()
                    .unwrap_or_else(|| origin.clone()),
                "Reinstall the skill into the reality to restore its stored copy.",
            ),
            SkillSource::Source { source, .. } => {
                if !reality.sources.iter().any(|decl| decl.id() == source) {
                    findings.push(DiagnosticFinding {
                        code: "unknown_source_reference".to_string(),
                        status: CheckStatus::Error,
                        scope: scope.clone(),
                        message: format!(
                            "Skill '{}' references unknown source '{}'",
                            skill.name, source
                        ),
                        path: None,
                        hint: Some(
                            "Re-import or recreate the Reality from a valid manifest.".to_string(),
                        ),
                    });
                }
                (
                    "missing_source_skill",
                    skill
                        .resolved_path
                        .clone()
                        .unwrap_or_else(|| paths.store_dir().join("skills").join(&skill.name)),
                    "Run `rlt shift` or `rlt update` while online to restore the shared snapshot.",
                )
            }
        };

        if source_path.exists() {
            findings.push(DiagnosticFinding {
                code: "skill_source_ok".to_string(),
                status: CheckStatus::Ok,
                scope: scope.clone(),
                message: format!("Skill '{}' source path is present", skill.name),
                path: Some(source_path.display().to_string()),
                hint: None,
            });
        } else {
            findings.push(DiagnosticFinding {
                code: code_missing.to_string(),
                status: CheckStatus::Error,
                scope: scope.clone(),
                message: format!("Skill '{}' source path does not exist", skill.name),
                path: Some(source_path.display().to_string()),
                hint: Some(hint.to_string()),
            });
        }
    }

    for rule in &reality.rules {
        let (code_missing, source_path, hint) = match &rule.source {
            RuleSource::Editable { path } => (
                "missing_editable_rule",
                rule.resolved_path.clone().unwrap_or_else(|| path.clone()),
                "Restore the editable rule file or remove it from the reality.",
            ),
            RuleSource::Manual { origin, .. } => (
                "missing_manual_rule",
                rule.resolved_path.clone().unwrap_or_else(|| origin.clone()),
                "Re-add the rule to the reality to restore its stored copy.",
            ),
            RuleSource::Source { source, .. } => {
                if !reality.sources.iter().any(|decl| decl.id() == source) {
                    findings.push(DiagnosticFinding {
                        code: "unknown_source_reference".to_string(),
                        status: CheckStatus::Error,
                        scope: scope.clone(),
                        message: format!(
                            "Rule '{}' references unknown source '{}'",
                            rule.slug, source
                        ),
                        path: None,
                        hint: Some(
                            "Re-import or recreate the Reality from a valid manifest.".to_string(),
                        ),
                    });
                }
                (
                    "missing_source_rule",
                    rule.resolved_path
                        .clone()
                        .unwrap_or_else(|| paths.store_dir().join("rules").join(&rule.slug)),
                    "Run `rlt shift` or `rlt update` while online to restore the shared snapshot.",
                )
            }
        };

        if source_path.exists() {
            findings.push(DiagnosticFinding {
                code: "rule_source_ok".to_string(),
                status: CheckStatus::Ok,
                scope: scope.clone(),
                message: format!("Rule '{}' source path is present", rule.slug),
                path: Some(source_path.display().to_string()),
                hint: None,
            });
        } else {
            findings.push(DiagnosticFinding {
                code: code_missing.to_string(),
                status: CheckStatus::Error,
                scope: scope.clone(),
                message: format!("Rule '{}' source path does not exist", rule.slug),
                path: Some(source_path.display().to_string()),
                hint: Some(hint.to_string()),
            });
        }
    }

    for subagent in &reality.subagents {
        let (code_missing, source_path, hint) = match &subagent.source {
            SubagentSource::Editable { path } => (
                "missing_editable_subagent",
                subagent
                    .resolved_path
                    .clone()
                    .unwrap_or_else(|| path.clone()),
                "Restore the editable subagent file or remove it from the reality.",
            ),
            SubagentSource::Manual { origin, .. } => (
                "missing_manual_subagent",
                subagent
                    .resolved_path
                    .clone()
                    .unwrap_or_else(|| origin.clone()),
                "Re-add the subagent to the reality to restore its stored copy.",
            ),
            SubagentSource::Source { source, .. } => {
                if !reality.sources.iter().any(|decl| decl.id() == source) {
                    findings.push(DiagnosticFinding {
                        code: "unknown_source_reference".to_string(),
                        status: CheckStatus::Error,
                        scope: scope.clone(),
                        message: format!(
                            "Subagent '{}' references unknown source '{}'",
                            subagent.name, source
                        ),
                        path: None,
                        hint: Some(
                            "Re-import or recreate the Reality from a valid manifest.".to_string(),
                        ),
                    });
                }
                (
                    "missing_source_subagent",
                    subagent.resolved_path.clone().unwrap_or_else(|| {
                        paths.store_dir().join("subagents").join(&subagent.name)
                    }),
                    "Run `rlt shift` or `rlt update` while online to restore the shared snapshot.",
                )
            }
        };

        if source_path.exists() {
            let parsed = fs::read_to_string(&source_path)
                .map_err(anyhow::Error::from)
                .and_then(|raw| crate::subagents::parse_subagent(&raw));
            match parsed {
                Ok(_) => findings.push(DiagnosticFinding {
                    code: "subagent_source_ok".to_string(),
                    status: CheckStatus::Ok,
                    scope: scope.clone(),
                    message: format!("Subagent '{}' source path is present", subagent.name),
                    path: Some(source_path.display().to_string()),
                    hint: None,
                }),
                Err(err) => findings.push(DiagnosticFinding {
                    code: "invalid_subagent_source".to_string(),
                    status: CheckStatus::Error,
                    scope: scope.clone(),
                    message: format!(
                        "Subagent '{}' definition is invalid: {err:#}",
                        subagent.name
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
                code: code_missing.to_string(),
                status: CheckStatus::Error,
                scope: scope.clone(),
                message: format!("Subagent '{}' source path does not exist", subagent.name),
                path: Some(source_path.display().to_string()),
                hint: Some(hint.to_string()),
            });
        }
    }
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
