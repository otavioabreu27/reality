use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::config::XdgPaths;
use crate::domain::{
    utc_now_rfc3339, validate_reality_name, DomainError, RealityManifest, RuleSource, SkillSource,
    SubagentSource,
};
use crate::store_txn::StoreTxn;
use crate::ui::Ui;

/// Clone `source_name` into an independent Reality `new_name`.
///
/// External Source references and their shared immutable snapshots are preserved without
/// re-pinning or network access. Manual/editable content keeps its editable/shared source;
/// Reality-local stored artifacts are copied so mutations never affect the source Reality.
pub fn clone_reality<U: Ui>(
    paths: &XdgPaths,
    new_name: &str,
    source_name: &str,
    description_override: Option<String>,
    _ui: &U,
) -> Result<RealityManifest> {
    validate_reality_name(new_name)?;
    if paths.reality_manifest_file(new_name).exists() {
        return Err(DomainError::RealityAlreadyExists(new_name.to_string()).into());
    }
    let source = RealityManifest::load(paths, source_name)?;
    let txn = StoreTxn::new();
    paths.ensure_dirs()?;
    let source_reality_dir = paths.reality_dir(source_name);
    let new_reality_dir = paths.reality_dir(new_name);

    let mut skills = Vec::with_capacity(source.skills.len());
    for skill in &source.skills {
        let mut cloned = skill.clone();
        if let Some(resolved) = &skill.resolved_path {
            if let Ok(rel) = resolved.strip_prefix(&source_reality_dir) {
                let dst = new_reality_dir.join(rel);
                if resolved.exists() || is_symlink(resolved) {
                    txn.guard_path(&dst)?;
                    copy_entry_recursive(resolved, &dst)?;
                }
                cloned.resolved_path = Some(dst);
            }
        }
        if let SkillSource::Source { .. } = &skill.source {
            let Some(path) = &cloned.resolved_path else {
                bail!(
                    "cannot clone Reality '{source_name}': external skill '{}' has no resolved store path",
                    skill.name
                );
            };
            if !path.is_dir() {
                bail!(
                    "cannot clone Reality '{source_name}': shared snapshot content for skill '{}' is missing at {}",
                    skill.name,
                    path.display()
                );
            }
        }
        skills.push(cloned);
    }

    let mut rules = Vec::with_capacity(source.rules.len());
    for rule in &source.rules {
        let mut cloned = rule.clone();
        if let Some(resolved) = &rule.resolved_path {
            if let Ok(rel) = resolved.strip_prefix(&source_reality_dir) {
                let dst = new_reality_dir.join(rel);
                if resolved.exists() || is_symlink(resolved) {
                    txn.guard_path(&dst)?;
                    copy_entry_recursive(resolved, &dst)?;
                }
                cloned.resolved_path = Some(dst);
            } else if matches!(rule.source, RuleSource::Manual { .. }) {
                let src = paths
                    .reality_rules_dir(source_name)
                    .join(format!("{}.md", rule.slug));
                if src.exists() || is_symlink(&src) {
                    let dst = paths
                        .reality_rules_dir(new_name)
                        .join(format!("{}.md", rule.slug));
                    txn.guard_path(&dst)?;
                    copy_entry_recursive(&src, &dst)?;
                    cloned.resolved_path = Some(dst);
                }
            }
        } else if matches!(rule.source, RuleSource::Manual { .. }) {
            let src = paths
                .reality_rules_dir(source_name)
                .join(format!("{}.md", rule.slug));
            if src.exists() || is_symlink(&src) {
                let dst = paths
                    .reality_rules_dir(new_name)
                    .join(format!("{}.md", rule.slug));
                txn.guard_path(&dst)?;
                copy_entry_recursive(&src, &dst)?;
                cloned.resolved_path = Some(dst);
            }
        }
        if let RuleSource::Source { .. } = &rule.source {
            let Some(path) = &cloned.resolved_path else {
                bail!(
                    "cannot clone Reality '{source_name}': external rule '{}' has no resolved store path",
                    rule.slug
                );
            };
            if !path.is_file() {
                bail!(
                    "cannot clone Reality '{source_name}': shared snapshot content for rule '{}' is missing at {}",
                    rule.slug,
                    path.display()
                );
            }
        }
        rules.push(cloned);
    }

    let mut subagents = Vec::with_capacity(source.subagents.len());
    for subagent in &source.subagents {
        let mut cloned = subagent.clone();
        if let Some(resolved) = &subagent.resolved_path {
            if let Ok(rel) = resolved.strip_prefix(&source_reality_dir) {
                let dst = new_reality_dir.join(rel);
                if resolved.exists() || is_symlink(resolved) {
                    txn.guard_path(&dst)?;
                    copy_entry_recursive(resolved, &dst)?;
                }
                cloned.resolved_path = Some(dst);
            } else if matches!(subagent.source, SubagentSource::Manual { .. }) {
                let src = paths
                    .reality_subagents_dir(source_name)
                    .join(format!("{}.md", subagent.name));
                if src.exists() || is_symlink(&src) {
                    let dst = paths
                        .reality_subagents_dir(new_name)
                        .join(format!("{}.md", subagent.name));
                    txn.guard_path(&dst)?;
                    copy_entry_recursive(&src, &dst)?;
                    cloned.resolved_path = Some(dst);
                }
            }
        } else if matches!(subagent.source, SubagentSource::Manual { .. }) {
            let src = paths
                .reality_subagents_dir(source_name)
                .join(format!("{}.md", subagent.name));
            if src.exists() || is_symlink(&src) {
                let dst = paths
                    .reality_subagents_dir(new_name)
                    .join(format!("{}.md", subagent.name));
                txn.guard_path(&dst)?;
                copy_entry_recursive(&src, &dst)?;
                cloned.resolved_path = Some(dst);
            }
        }
        if let SubagentSource::Source { .. } = &subagent.source {
            let Some(path) = &cloned.resolved_path else {
                bail!(
                    "cannot clone Reality '{source_name}': external subagent '{}' has no resolved store path",
                    subagent.name
                );
            };
            if !path.is_file() {
                bail!(
                    "cannot clone Reality '{source_name}': shared snapshot content for subagent '{}' is missing at {}",
                    subagent.name,
                    path.display()
                );
            }
        }
        subagents.push(cloned);
    }

    let manifest = RealityManifest {
        name: new_name.to_string(),
        description: description_override.or_else(|| source.description.clone()),
        created_at: utc_now_rfc3339(),
        sources: source.sources.clone(),
        skills,
        rules,
        subagents,
    };
    let manifest_toml = manifest.to_toml_string()?;
    txn.guard_path(&paths.reality_dir(new_name))?;
    txn.write_atomic(
        &paths.reality_manifest_file(new_name),
        manifest_toml.as_bytes(),
    )?;
    txn.commit();
    Ok(manifest)
}

fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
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
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, dst).with_context(|| {
            format!(
                "failed to create symlink {} -> {}",
                dst.display(),
                target.display()
            )
        })?;
        #[cfg(not(unix))]
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(&target, dst)?;
        } else {
            std::os::windows::fs::symlink_file(&target, dst)?;
        }
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)
            .with_context(|| format!("failed to create directory {}", dst.display()))?;
        for entry in fs::read_dir(src)
            .with_context(|| format!("failed to read directory {}", src.display()))?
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
