use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::config::XdgPaths;
use crate::domain::{
    utc_now_rfc3339, validate_reality_name, DomainError, RealityManifest, RuleSource, SkillEntry,
    SkillSource, SubagentSource,
};
use crate::provider::{
    display_provider_metadata, ensure_provider_consent, resolve_provider_package,
    store_provider_package, validate_provider_id, validate_provider_locator,
    ProviderConsentContext,
};
use crate::store_txn::StoreTxn;
use crate::ui::Ui;

/// Clone `source_name` into an independent Reality `new_name`.
///
/// Provider-sourced Skills are re-resolved through their Skill Provider adapter using the
/// source Reality's pinned `content_hash`, fully validated, consent-checked, and stored
/// immutably so a clone never points at missing or stale provider content. Non-provider
/// sources keep their existing copy/share behavior. All resolution and copying happen under
/// a store transaction so any failure rolls back staged store artifacts and target files.
pub fn clone_reality<U: Ui>(
    paths: &XdgPaths,
    new_name: &str,
    source_name: &str,
    description_override: Option<String>,
    allow_untrusted: bool,
    ui: &U,
) -> Result<RealityManifest> {
    validate_reality_name(new_name)?;
    if paths.reality_manifest_file(new_name).exists() {
        return Err(DomainError::RealityAlreadyExists(new_name.to_string()).into());
    }
    let source = RealityManifest::load(paths, source_name)?;
    let txn = StoreTxn::new();

    // Resolve every provider source before mutating the target Reality tree.
    let mut provider_entries: Vec<Option<SkillEntry>> = vec![None; source.skills.len()];
    for (index, skill) in source.skills.iter().enumerate() {
        let SkillSource::Provider(provenance) = &skill.source else {
            continue;
        };
        validate_provider_id(&provenance.provider).with_context(|| {
            format!(
                "invalid Skill Provider '{}' for skill '{}' in Reality '{}'",
                provenance.provider, skill.name, source_name
            )
        })?;
        let locator = validate_provider_locator(&provenance.locator).with_context(|| {
            format!(
                "invalid Skill Provider locator '{}' for skill '{}' in Reality '{}'",
                provenance.locator, skill.name, source_name
            )
        })?;
        ui.step(&format!(
            "Resolving Skill Provider package '{}:{}'",
            provenance.provider, locator
        ));
        let package = ui.with_spinner(
            &format!(
                "Fetching Skill Provider package '{}:{}'",
                provenance.provider, locator
            ),
            || {
                resolve_provider_package(
                    &provenance.provider,
                    &locator,
                    Some(&provenance.content_hash),
                )
            },
        )?;
        display_provider_metadata(ui, &package.provenance);
        if package.name != skill.name {
            bail!(
                "skill '{}' in Reality '{}' does not match SKILL.md name '{}' from Skill Provider '{}:{}'",
                skill.name,
                source_name,
                package.name,
                provenance.provider,
                locator
            );
        }
        ensure_provider_consent(
            &package.provenance,
            allow_untrusted,
            ProviderConsentContext::Clone {
                source_reality: source_name,
            },
        )?;
        let stored = store_provider_package(paths, &package, &txn)?;
        provider_entries[index] =
            Some(stored.into_entry(skill.name.clone(), skill.description.clone()));
    }

    paths.ensure_dirs()?;
    let source_reality_dir = paths.reality_dir(source_name);
    let new_reality_dir = paths.reality_dir(new_name);

    let mut skills = Vec::with_capacity(source.skills.len());
    for (index, skill) in source.skills.iter().enumerate() {
        if let Some(entry) = provider_entries[index].take() {
            skills.push(entry);
            continue;
        }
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
        } else if matches!(
            skill.source,
            SkillSource::LocalStore { .. } | SkillSource::Git { .. }
        ) {
            let src = paths.reality_skills_dir(source_name).join(&skill.name);
            if src.exists() || is_symlink(&src) {
                let dst = paths.reality_skills_dir(new_name).join(&skill.name);
                txn.guard_path(&dst)?;
                copy_entry_recursive(&src, &dst)?;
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
            }
        } else if matches!(rule.source, RuleSource::Store { .. }) {
            let src = paths
                .reality_rules_dir(source_name)
                .join(format!("{}.md", rule.slug));
            if src.exists() || is_symlink(&src) {
                let dst = paths
                    .reality_rules_dir(new_name)
                    .join(format!("{}.md", rule.slug));
                txn.guard_path(&dst)?;
                copy_entry_recursive(&src, &dst)?;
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
            }
        } else if matches!(subagent.source, SubagentSource::Store { .. }) {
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
        subagents.push(cloned);
    }

    let manifest = RealityManifest {
        name: new_name.to_string(),
        description: description_override.or_else(|| source.description.clone()),
        created_at: utc_now_rfc3339(),
        skills,
        rules,
        subagents,
    };
    let manifest_toml = manifest.to_toml_string()?;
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
