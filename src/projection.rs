use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::config::XdgPaths;
use crate::domain::{
    write_atomic, AgentTarget, BindingsState, ContentHash, RealityManifest, SkillEntry,
    WorkspaceBinding,
};
use crate::targets::{
    CanonicalSubagent, ProjectionScope, RenderContext, RenderedFile, RuleLayout, SubagentFormat,
    RENDERED_FILE_MARKER,
};

pub const GIT_EXCLUDE_START: &str = "# >>> rlt managed projection";
pub const GIT_EXCLUDE_END: &str = "# <<< rlt managed projection";

/// A single desired projected entry relative to a scope root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedEntry {
    /// Relative path inside the scope (e.g. `.agents/skills/my-skill`).
    pub rel_path: String,
    /// Target filesystem path for the symlink.
    pub source_path: PathBuf,
}

/// Collision recorded when a desired projection path is already owned by the repo or user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Collision {
    pub rel_path: String,
    pub reason: String,
}

/// Outcome of reconciling a workspace projection.
#[derive(Debug, Clone, Default)]
pub struct ReconcileReport {
    pub projected_paths: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub collisions: Vec<Collision>,
    pub git_excluded: bool,
}

/// Compute desired granular symlink projections for a Reality and target list.
///
/// Identical relative paths produced by multiple adapters (for example the shared
/// `.agents/skills/<name>` layout) are deduplicated while preserving first-seen order.
pub fn compute_desired_entries(
    paths: &XdgPaths,
    reality: &RealityManifest,
    targets: &[AgentTarget],
) -> Vec<ProjectedEntry> {
    let mut entries = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for target in targets {
        let adapter = target.adapter();

        for skill in &reality.skills {
            if let Some(src) = resolve_skill_source(paths, &reality.name, skill) {
                let rel_path = adapter.skill_rel_path(&skill.name);
                if seen.insert(rel_path.clone()) {
                    entries.push(ProjectedEntry {
                        rel_path,
                        source_path: src,
                    });
                }
            }
        }

        for rule in &reality.rules {
            let Some(rel_path) = adapter.rule_rel_path(&rule.slug) else {
                continue;
            };
            if seen.insert(rel_path.clone()) {
                let src = crate::rules::resolve_rule_path(paths, &reality.name, rule);
                entries.push(ProjectedEntry {
                    rel_path,
                    source_path: src,
                });
            }
        }

        // Markdown Subagents are projected as symlinks to their canonical definition.
        // Adapters whose native format cannot be symlinked (for example Codex TOML)
        // generate managed files through `rendered_files` instead.
        if adapter.subagent_layout().format == SubagentFormat::Markdown {
            for subagent in &reality.subagents {
                let rel_path = adapter.subagent_rel_path(&subagent.name);
                if seen.insert(rel_path.clone()) {
                    let src =
                        crate::subagents::resolve_subagent_path(paths, &reality.name, subagent);
                    entries.push(ProjectedEntry {
                        rel_path,
                        source_path: src,
                    });
                }
            }
        }
    }

    entries
}

/// Compute desired managed rendered files (for example Codex's `AGENTS.override.md`).
///
/// Adapters that share the same rendered path are deduplicated in first-seen order.
pub fn compute_desired_rendered_files(
    paths: &XdgPaths,
    reality: &RealityManifest,
    targets: &[AgentTarget],
    scope: ProjectionScope,
    scope_root: &Path,
) -> Result<Vec<RenderedFile>> {
    let mut files = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    let needs_rule_bodies = scope == ProjectionScope::Workspace
        && targets
            .iter()
            .any(|target| matches!(target.adapter().rule_layout(), RuleLayout::Rendered));
    let mut rule_bodies = BTreeMap::new();
    if needs_rule_bodies {
        for rule in &reality.rules {
            rule_bodies.insert(
                rule.slug.clone(),
                crate::rules::load_rule_body(paths, &reality.name, rule)?,
            );
        }
    }

    let needs_subagent_documents = targets
        .iter()
        .any(|target| target.adapter().subagent_layout().format == SubagentFormat::CodexToml);
    let mut subagent_documents = BTreeMap::new();
    if needs_subagent_documents {
        for subagent in &reality.subagents {
            let parsed = crate::subagents::canonical_subagent_for_projection(
                paths,
                &reality.name,
                subagent,
            )?;
            subagent_documents.insert(
                subagent.name.clone(),
                CanonicalSubagent {
                    name: subagent.name.clone(),
                    description: parsed.description,
                    instructions: parsed.instructions,
                },
            );
        }
    }

    let ctx = RenderContext {
        paths,
        reality,
        scope,
        scope_root,
        rule_bodies: &rule_bodies,
        subagent_documents: &subagent_documents,
    };

    for target in targets {
        for rendered in target.adapter().rendered_files(&ctx)? {
            if seen.insert(rendered.rel_path.clone()) {
                files.push(rendered);
            }
        }
    }

    Ok(files)
}

fn resolve_skill_source(
    paths: &XdgPaths,
    _reality_name: &str,
    skill: &SkillEntry,
) -> Option<PathBuf> {
    if let Some(resolved) = &skill.resolved_path {
        return Some(resolved.clone());
    }
    match &skill.source {
        crate::domain::SkillSource::Manual { origin, .. } => Some(origin.clone()),
        crate::domain::SkillSource::Editable { path } => Some(path.clone()),
        crate::domain::SkillSource::Source { content_hash, .. } => {
            Some(provider_store_path(paths, &skill.name, content_hash))
        }
    }
}

/// Resolve the immutable content-addressed Skill Store path for a snapshot/source Skill.
pub(crate) fn provider_store_path(
    paths: &XdgPaths,
    skill_name: &str,
    content_hash: &str,
) -> PathBuf {
    let hex = ContentHash::new(content_hash).path_component();
    paths.store_dir().join("skills").join(skill_name).join(hex)
}

/// Transactional projection reconciliation for a single workspace.
///
/// - Removes any previously managed projected paths no longer desired.
/// - Refuses to overwrite Git-tracked or unmanaged user files (recording a `Collision`).
/// - Creates/replaces managed symlinks atomically (temp symlink + rename).
/// - Writes managed rendered files atomically with the same collision policy.
/// - Maintains the delimited managed block in `.git/info/exclude` without touching `.gitignore`.
pub fn reconcile_workspace(
    paths: &XdgPaths,
    reality: &RealityManifest,
    workspace: &Path,
    targets: &[AgentTarget],
    previous_binding: Option<&WorkspaceBinding>,
) -> Result<ReconcileReport> {
    crate::subagents::sync_editable_subagent_renders(paths, reality)?;
    let desired = compute_desired_entries(paths, reality, targets);
    let rendered = compute_desired_rendered_files(
        paths,
        reality,
        targets,
        ProjectionScope::Workspace,
        workspace,
    )?;
    let mut desired_set: BTreeSet<String> = desired.iter().map(|e| e.rel_path.clone()).collect();
    for file in &rendered {
        desired_set.insert(file.rel_path.clone());
    }

    let mut report = ReconcileReport::default();

    // 1. Clean up stale managed projection paths from the prior binding.
    if let Some(prev) = previous_binding {
        for old_rel in &prev.projected_paths {
            if !desired_set.contains(old_rel.as_str()) {
                let abs = workspace.join(old_rel);
                if remove_projected_entry(&abs)? {
                    report.removed.push(old_rel.clone());
                }
                cleanup_empty_ancestors(&abs, workspace);
            }
        }
    }

    // 2. Materialize desired symlink entries atomically, respecting collisions.
    for entry in desired {
        let abs = workspace.join(&entry.rel_path);

        if is_git_tracked(workspace, &entry.rel_path) {
            report.collisions.push(Collision {
                rel_path: entry.rel_path,
                reason: "path is tracked in Git".to_string(),
            });
            continue;
        }

        if path_exists_or_symlink(&abs) && !is_symlink(&abs) {
            report.collisions.push(Collision {
                rel_path: entry.rel_path,
                reason: "unmanaged file or directory already exists".to_string(),
            });
            continue;
        }

        if is_symlink(&abs) {
            let was_managed = previous_binding
                .map(|p| p.projected_paths.iter().any(|r| r == &entry.rel_path))
                .unwrap_or(false);
            let same_target = fs::read_link(&abs)
                .map(|t| t == entry.source_path)
                .unwrap_or(false);
            if !was_managed && !same_target {
                report.collisions.push(Collision {
                    rel_path: entry.rel_path,
                    reason: "unmanaged symlink already exists".to_string(),
                });
                continue;
            }
            if same_target {
                report.projected_paths.push(entry.rel_path);
                continue;
            }
        }

        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create projection directory {}", parent.display())
            })?;
        }
        create_or_replace_symlink(&entry.source_path, &abs)?;
        report.added.push(entry.rel_path.clone());
        report.projected_paths.push(entry.rel_path);
    }

    // 3. Materialize desired managed rendered files with non-destructive collision handling.
    for rendered_file in &rendered {
        let was_managed = previous_binding
            .map(|p| {
                p.projected_paths
                    .iter()
                    .any(|r| r == &rendered_file.rel_path)
            })
            .unwrap_or(false);
        let tracked = is_git_tracked(workspace, &rendered_file.rel_path);
        match reconcile_rendered_file(workspace, rendered_file, was_managed, tracked)? {
            RenderedOutcome::Written => {
                if !was_managed {
                    report.added.push(rendered_file.rel_path.clone());
                }
                report.projected_paths.push(rendered_file.rel_path.clone());
            }
            RenderedOutcome::SkippedCollision(collision) => report.collisions.push(collision),
        }
    }

    // 4. Maintain the managed local `.git/info/exclude` block if inside a Git repo.
    if let Some(exclude_path) = find_git_info_exclude(workspace) {
        let exclude_entries = compute_exclude_entries(targets, &report.projected_paths);
        write_managed_exclude_block(&exclude_path, &exclude_entries)?;
        report.git_excluded = true;
    }

    Ok(report)
}

/// Outcome of reconciling a single managed rendered file.
pub(crate) enum RenderedOutcome {
    Written,
    SkippedCollision(Collision),
}

/// Write or refresh a managed rendered file inside `root`.
///
/// Refuses to overwrite Git-tracked paths or existing unmanaged files/symlinks. Existing
/// managed files (identified by their managed header) are refreshed atomically.
pub(crate) fn reconcile_rendered_file(
    root: &Path,
    rendered_file: &RenderedFile,
    was_managed: bool,
    git_tracked: bool,
) -> Result<RenderedOutcome> {
    if git_tracked {
        return Ok(RenderedOutcome::SkippedCollision(Collision {
            rel_path: rendered_file.rel_path.clone(),
            reason: "path is tracked in Git".to_string(),
        }));
    }

    let abs = root.join(&rendered_file.rel_path);
    match abs.symlink_metadata() {
        Ok(meta) if meta.file_type().is_symlink() => {
            if !was_managed {
                return Ok(RenderedOutcome::SkippedCollision(Collision {
                    rel_path: rendered_file.rel_path.clone(),
                    reason: "unmanaged symlink already exists".to_string(),
                }));
            }
        }
        Ok(meta) if meta.is_dir() => {
            return Ok(RenderedOutcome::SkippedCollision(Collision {
                rel_path: rendered_file.rel_path.clone(),
                reason: "unmanaged file or directory already exists".to_string(),
            }));
        }
        Ok(_) => {
            let existing = fs::read(&abs).unwrap_or_default();
            if !existing.starts_with(rendered_file.managed_header.as_bytes()) {
                return Ok(RenderedOutcome::SkippedCollision(Collision {
                    rel_path: rendered_file.rel_path.clone(),
                    reason: format!("unmanaged {} already exists", rendered_file.rel_path),
                }));
            }
        }
        Err(_) => {}
    }

    if let Some(parent) = abs.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    write_atomic(&abs, &rendered_file.content)?;
    Ok(RenderedOutcome::Written)
}

/// Remove all managed projected entries and the local Git exclude block for a workspace.
pub fn unproject_workspace(workspace: &Path, binding: &WorkspaceBinding) -> Result<Vec<String>> {
    let mut removed = Vec::new();

    for rel in &binding.projected_paths {
        let abs = workspace.join(rel);
        if remove_projected_entry(&abs)? {
            removed.push(rel.clone());
        }
        cleanup_empty_ancestors(&abs, workspace);
    }

    if let Some(exclude_path) = find_git_info_exclude(workspace) {
        remove_managed_exclude_block(&exclude_path)?;
    }

    Ok(removed)
}

/// Reconcile every living workspace currently bound to `reality_name` and persist updated bindings.
pub fn reconcile_all_bound_workspaces(
    paths: &XdgPaths,
    reality_name: &str,
) -> Result<Vec<(PathBuf, ReconcileReport)>> {
    let reality = RealityManifest::load(paths, reality_name)?;
    let mut state = BindingsState::load(paths)?;
    state.prune_orphans();
    let bound_roots = state.living_workspaces_for(reality_name);

    let mut results = Vec::new();
    for root in bound_roots {
        let prev = state.workspaces.get(&root).cloned();
        let targets = prev.as_ref().map(|b| b.targets.clone()).unwrap_or_default();
        let report = reconcile_workspace(paths, &reality, &root, &targets, prev.as_ref())?;
        state.workspaces.insert(
            root.clone(),
            WorkspaceBinding {
                reality: reality_name.to_string(),
                targets,
                projected_paths: report.projected_paths.clone(),
                collisions: report
                    .collisions
                    .iter()
                    .map(|c| format!("{}: {}", c.rel_path, c.reason))
                    .collect(),
            },
        );
        results.push((root, report));
    }

    state.save(paths)?;
    Ok(results)
}

fn compute_exclude_entries(targets: &[AgentTarget], projected_paths: &[String]) -> Vec<String> {
    let mut lines: BTreeSet<String> = BTreeSet::new();
    for p in projected_paths {
        lines.insert(format!("/{p}"));
    }
    // When binding an empty Reality (or before skills/rules are added), keep a marker
    // comment for each active target inside the managed block so git exclude initialization
    // is visible and reversible on `rlt off`.
    if lines.is_empty() {
        let target_list = targets
            .iter()
            .map(AgentTarget::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        lines.insert(format!("# active targets: {target_list}"));
    }
    lines.into_iter().collect()
}

/// Locate `.git/info/exclude` for a workspace, supporting standard repos and git worktrees.
pub fn find_git_info_exclude(workspace: &Path) -> Option<PathBuf> {
    let dot_git = workspace.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git.join("info/exclude"));
    }
    if dot_git.is_file() {
        let contents = fs::read_to_string(&dot_git).ok()?;
        let gitdir_str = contents.trim().strip_prefix("gitdir:")?.trim();
        let gitdir = if Path::new(gitdir_str).is_absolute() {
            PathBuf::from(gitdir_str)
        } else {
            workspace.join(gitdir_str)
        };
        // Linked worktrees may share common info/exclude via `commondir`.
        let common_dir_file = gitdir.join("commondir");
        if common_dir_file.is_file() {
            if let Ok(common_rel) = fs::read_to_string(common_dir_file) {
                let common = gitdir.join(common_rel.trim());
                return Some(common.join("info/exclude"));
            }
        }
        return Some(gitdir.join("info/exclude"));
    }
    None
}

/// Check if `rel_path` is tracked by Git inside `workspace`.
pub fn is_git_tracked(workspace: &Path, rel_path: &str) -> bool {
    if find_git_info_exclude(workspace).is_none() {
        return false;
    }
    Command::new("git")
        .current_dir(workspace)
        .args(["ls-files", "--error-unmatch", "--", rel_path])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Replace or append the managed block in `.git/info/exclude`, preserving all user lines.
pub fn write_managed_exclude_block(exclude_path: &Path, entries: &[String]) -> Result<()> {
    let existing = if exclude_path.exists() {
        fs::read_to_string(exclude_path).unwrap_or_default()
    } else {
        String::new()
    };

    let stripped = strip_managed_block(&existing);
    let mut out = stripped;
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(GIT_EXCLUDE_START);
    out.push('\n');
    for entry in entries {
        out.push_str(entry);
        out.push('\n');
    }
    out.push_str(GIT_EXCLUDE_END);
    out.push('\n');

    write_atomic(exclude_path, out.as_bytes())
}

/// Remove the managed block from `.git/info/exclude`, preserving all user lines.
pub fn remove_managed_exclude_block(exclude_path: &Path) -> Result<()> {
    if !exclude_path.exists() {
        return Ok(());
    }
    let existing = fs::read_to_string(exclude_path)
        .with_context(|| format!("failed to read {}", exclude_path.display()))?;
    if !existing.contains(GIT_EXCLUDE_START) {
        return Ok(());
    }
    let stripped = strip_managed_block(&existing);
    write_atomic(exclude_path, stripped.as_bytes())
}

fn strip_managed_block(content: &str) -> String {
    let mut out = Vec::new();
    let mut in_block = false;
    for line in content.lines() {
        if line.trim() == GIT_EXCLUDE_START {
            in_block = true;
            continue;
        }
        if in_block && line.trim() == GIT_EXCLUDE_END {
            in_block = false;
            continue;
        }
        if !in_block {
            out.push(line);
        }
    }
    if out.is_empty() {
        String::new()
    } else {
        let mut s = out.join("\n");
        s.push('\n');
        s
    }
}

fn path_exists_or_symlink(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Whether a file's content carries the managed rendered-file marker on its first line.
fn is_managed_rendered_content(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .next()
        .map(|line| line.contains(RENDERED_FILE_MARKER))
        .unwrap_or(false)
}

/// Remove a managed projected entry (symlink or generated rendered file) non-destructively.
pub(crate) fn remove_projected_entry(path: &Path) -> Result<bool> {
    if is_symlink(path) {
        fs::remove_file(path)
            .with_context(|| format!("failed to remove managed entry {}", path.display()))?;
        return Ok(true);
    }
    if path.is_file() {
        let bytes = fs::read(path).unwrap_or_default();
        if is_managed_rendered_content(&bytes) {
            fs::remove_file(path)
                .with_context(|| format!("failed to remove managed entry {}", path.display()))?;
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn cleanup_empty_ancestors(path: &Path, stop_at: &Path) {
    let mut current = path.parent();
    while let Some(dir) = current {
        if dir == stop_at || !dir.starts_with(stop_at) {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            // Directory is non-empty or cannot be removed; stop walking up.
            break;
        }
        current = dir.parent();
    }
}

/// Create or atomically replace a symlink at `dst` pointing to `src`.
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
