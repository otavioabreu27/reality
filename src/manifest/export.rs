use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::config::XdgPaths;
use crate::domain::{RealityManifest, RuleSource, SkillSource, SubagentSource};
use crate::manifest::paths::{
    absolute_normalized, canonical_local_source, relative_path, LocalSourceKind,
};
use crate::manifest::schema::{PortableManifest, PortableRule, PortableSkill, PortableSubagent};
use crate::rules::resolve_rule_path;
use crate::subagents::{parse_subagent, render_canonical_subagent, resolve_subagent_path};

/// Build a portable Reality Manifest from internal runtime state.
///
/// Local/editable paths are emitted relative to `base_dir` (the output file's parent
/// directory, or the current working directory for stdout). Stored rules are inlined as
/// Markdown content. Missing local sources or unreadable stored rules fail clearly.
pub fn export_reality(
    paths: &XdgPaths,
    reality: &RealityManifest,
    base_dir: &Path,
) -> Result<PortableManifest> {
    let base = absolute_normalized(base_dir)?;
    let mut skills = Vec::with_capacity(reality.skills.len());
    for skill in &reality.skills {
        let portable = match &skill.source {
            SkillSource::Git {
                url,
                subpath,
                git_ref,
                commit,
                content_hash,
            } => {
                if url.trim().is_empty() {
                    bail!("cannot export skill '{}': git url is empty", skill.name);
                }
                if commit.trim().is_empty() {
                    bail!("cannot export skill '{}': git commit is empty", skill.name);
                }
                PortableSkill::Git {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    url: url.clone(),
                    subpath: subpath.clone(),
                    git_ref: git_ref.clone(),
                    commit: Some(commit.clone()),
                    content_hash: content_hash.clone(),
                }
            }
            SkillSource::LocalStore {
                origin,
                content_hash,
            } => {
                let label = format!("local-store skill '{}' source path", skill.name);
                let origin = canonical_local_source(origin, LocalSourceKind::Directory, &label)?;
                let relative = relative_path(&base, &origin)
                    .with_context(|| format!("cannot export skill '{}'", skill.name))?;
                PortableSkill::LocalStore {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    origin: relative,
                    content_hash: content_hash.clone(),
                }
            }
            SkillSource::Editable { path } => {
                let label = format!("editable skill '{}' source path", skill.name);
                let source = canonical_local_source(path, LocalSourceKind::Directory, &label)?;
                let relative = relative_path(&base, &source)
                    .with_context(|| format!("cannot export skill '{}'", skill.name))?;
                PortableSkill::Editable {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    path: relative,
                }
            }
            SkillSource::Provider(provenance) => {
                if provenance.provider.trim().is_empty() {
                    bail!(
                        "cannot export skill '{}': provider id cannot be empty",
                        skill.name
                    );
                }
                crate::provider::validate_provider_id(&provenance.provider).with_context(|| {
                    format!(
                        "cannot export skill '{}': invalid provider id '{}'",
                        skill.name, provenance.provider
                    )
                })?;
                if provenance.locator.trim().is_empty() {
                    bail!(
                        "cannot export skill '{}': provider locator cannot be empty",
                        skill.name
                    );
                }
                crate::provider::validate_provider_locator(&provenance.locator).with_context(
                    || {
                        format!(
                            "cannot export skill '{}': invalid provider locator for '{}'",
                            skill.name, provenance.provider
                        )
                    },
                )?;
                if provenance.content_hash.trim().is_empty() {
                    bail!(
                        "cannot export skill '{}': provider content_hash cannot be empty",
                        skill.name
                    );
                }
                crate::provider::validate_content_hash(&provenance.content_hash).with_context(
                    || {
                        format!(
                            "cannot export skill '{}': invalid provider content_hash",
                            skill.name
                        )
                    },
                )?;
                PortableSkill::Provider {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    provider: provenance.provider.clone(),
                    locator: provenance.locator.clone(),
                    content_hash: Some(provenance.content_hash.clone()),
                }
            }
        };
        skills.push(portable);
    }

    let mut rules = Vec::with_capacity(reality.rules.len());
    for rule in &reality.rules {
        let portable = match &rule.source {
            RuleSource::Store { content_hash, .. } => {
                let rule_path = resolve_rule_path(paths, &reality.name, rule);
                if !rule_path.is_file() {
                    bail!(
                        "cannot export stored rule '{}': content file does not exist: {}",
                        rule.slug,
                        rule_path.display()
                    );
                }
                let content = fs::read_to_string(&rule_path).with_context(|| {
                    format!(
                        "cannot export stored rule '{}': failed to read {}",
                        rule.slug,
                        rule_path.display()
                    )
                })?;
                PortableRule::Store {
                    slug: rule.slug.clone(),
                    description: rule.description.clone(),
                    content,
                    content_hash: content_hash.clone(),
                }
            }
            RuleSource::Editable { path } => {
                let label = format!("editable rule '{}' source path", rule.slug);
                let source = canonical_local_source(path, LocalSourceKind::File, &label)?;
                let relative = relative_path(&base, &source)
                    .with_context(|| format!("cannot export rule '{}'", rule.slug))?;
                PortableRule::Editable {
                    slug: rule.slug.clone(),
                    description: rule.description.clone(),
                    path: relative,
                }
            }
        };
        rules.push(portable);
    }

    let mut subagents = Vec::with_capacity(reality.subagents.len());
    for subagent in &reality.subagents {
        let portable = match &subagent.source {
            SubagentSource::Store { content_hash, .. } => {
                let source = resolve_subagent_path(paths, &reality.name, subagent);
                if !source.is_file() {
                    bail!(
                        "cannot export stored subagent '{}': content file does not exist: {}",
                        subagent.name,
                        source.display()
                    );
                }
                let raw = fs::read_to_string(&source).with_context(|| {
                    format!(
                        "cannot export stored subagent '{}': failed to read {}",
                        subagent.name,
                        source.display()
                    )
                })?;
                let parsed = parse_subagent(&raw).with_context(|| {
                    format!(
                        "cannot export stored subagent '{}': invalid canonical definition at {}",
                        subagent.name,
                        source.display()
                    )
                })?;
                if parsed.name != subagent.name {
                    bail!(
                        "cannot export stored subagent '{}': frontmatter name '{}' does not match entry",
                        subagent.name,
                        parsed.name
                    );
                }
                let content = render_canonical_subagent(
                    &subagent.name,
                    &parsed.description,
                    &parsed.instructions,
                );
                PortableSubagent::Store {
                    name: subagent.name.clone(),
                    description: Some(parsed.description),
                    content,
                    content_hash: content_hash.clone(),
                }
            }
            SubagentSource::Editable { path } => {
                let label = format!("editable subagent '{}' source path", subagent.name);
                let source = canonical_local_source(path, LocalSourceKind::File, &label)?;
                let raw = fs::read_to_string(&source).with_context(|| {
                    format!(
                        "cannot export editable subagent '{}': failed to read {}",
                        subagent.name,
                        source.display()
                    )
                })?;
                let parsed = parse_subagent(&raw).with_context(|| {
                    format!(
                        "cannot export editable subagent '{}': invalid definition at {}",
                        subagent.name,
                        source.display()
                    )
                })?;
                let relative = relative_path(&base, &source)
                    .with_context(|| format!("cannot export subagent '{}'", subagent.name))?;
                PortableSubagent::Editable {
                    name: subagent.name.clone(),
                    description: Some(parsed.description),
                    path: relative,
                }
            }
        };
        subagents.push(portable);
    }

    Ok(PortableManifest {
        name: reality.name.clone(),
        description: reality.description.clone(),
        skills,
        rules,
        subagents,
    })
}
