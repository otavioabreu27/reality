use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::config::XdgPaths;
use crate::domain::{
    RealityManifest, RuleSource, SkillSource, SourceDeclaration, SourceDescriptor, SubagentSource,
};
use crate::manifest::paths::{
    absolute_normalized, canonical_local_source, relative_path, LocalSourceKind,
};
use crate::manifest::schema::{
    PortableManifest, PortableRule, PortableSkill, PortableSubagent, MANIFEST_SCHEMA_VERSION,
};
use crate::rules::resolve_rule_path;
use crate::subagents::{parse_subagent, render_canonical_subagent, resolve_subagent_path};

/// Build a portable Reality Manifest from internal runtime state.
///
/// Manual/editable paths are emitted relative to `base_dir` (the output file's parent
/// directory, or the current working directory for stdout). External Sources are
/// exported as declarations without resolved revisions or content hashes (latest-always).
pub fn export_reality(
    paths: &XdgPaths,
    reality: &RealityManifest,
    base_dir: &Path,
) -> Result<PortableManifest> {
    let base = absolute_normalized(base_dir)?;

    let mut sources = Vec::with_capacity(reality.sources.len());
    for declaration in &reality.sources {
        validate_export_source(declaration)?;
        let exported = match declaration {
            SourceDeclaration::Plugin {
                id,
                path: Some(path),
                ..
            } => {
                let absolute = absolute_normalized(Path::new(path)).with_context(|| {
                    format!("cannot export plugin source '{id}': failed to resolve path '{path}'")
                })?;
                let relative = relative_path(&base, &absolute)
                    .with_context(|| format!("cannot export plugin source '{id}'"))?;
                let mut cloned = declaration.clone();
                if let SourceDeclaration::Plugin { path, .. } = &mut cloned {
                    *path = Some(relative);
                }
                cloned
            }
            _ => declaration.clone(),
        };
        sources.push(exported);
    }
    sources.sort_by(|a, b| a.id().cmp(b.id()));

    let mut skills = Vec::with_capacity(reality.skills.len());
    for skill in &reality.skills {
        let portable = match &skill.source {
            SkillSource::Manual {
                origin,
                content_hash,
            } => {
                let label = format!("manual skill '{}' source path", skill.name);
                let origin = canonical_local_source(origin, LocalSourceKind::Directory, &label)?;
                let relative = relative_path(&base, &origin)
                    .with_context(|| format!("cannot export skill '{}'", skill.name))?;
                PortableSkill::Manual {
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
            SkillSource::Source { source, .. } => {
                ensure_declared_source(reality, source, &format!("skill '{}'", skill.name))?;
                PortableSkill::Source {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    source: source.clone(),
                }
            }
        };
        skills.push(portable);
    }

    let mut rules = Vec::with_capacity(reality.rules.len());
    for rule in &reality.rules {
        let portable = match &rule.source {
            RuleSource::Manual { content_hash, .. } => {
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
                PortableRule::Manual {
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
            RuleSource::Source { source, .. } => {
                ensure_declared_source(reality, source, &format!("rule '{}'", rule.slug))?;
                PortableRule::Source {
                    slug: rule.slug.clone(),
                    description: rule.description.clone(),
                    source: source.clone(),
                }
            }
        };
        rules.push(portable);
    }

    let mut subagents = Vec::with_capacity(reality.subagents.len());
    for subagent in &reality.subagents {
        let portable = match &subagent.source {
            SubagentSource::Manual { content_hash, .. } => {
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
                PortableSubagent::Manual {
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
            SubagentSource::Source { source, .. } => {
                ensure_declared_source(reality, source, &format!("subagent '{}'", subagent.name))?;
                PortableSubagent::Source {
                    name: subagent.name.clone(),
                    description: subagent.description.clone(),
                    source: source.clone(),
                }
            }
        };
        subagents.push(portable);
    }

    Ok(PortableManifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        name: reality.name.clone(),
        description: reality.description.clone(),
        sources,
        skills,
        rules,
        subagents,
    })
}

fn ensure_declared_source(reality: &RealityManifest, source_id: &str, label: &str) -> Result<()> {
    if source_id.trim().is_empty() {
        bail!("cannot export {label}: source reference cannot be empty");
    }
    if !reality.sources.iter().any(|decl| decl.id() == source_id) {
        bail!("cannot export {label}: references unknown source '{source_id}'");
    }
    Ok(())
}

fn validate_export_source(declaration: &SourceDeclaration) -> Result<()> {
    let id = declaration.id();
    if id.trim().is_empty() {
        bail!("cannot export source: id cannot be empty");
    }
    match declaration {
        SourceDeclaration::Git { url, git_ref, .. } => {
            if url.trim().is_empty() {
                bail!("cannot export source '{id}': git url is empty");
            }
            if let Some(git_ref) = git_ref {
                if git_ref.trim().is_empty() {
                    bail!("cannot export source '{id}': git_ref cannot be empty");
                }
            }
        }
        SourceDeclaration::Provider {
            provider, locator, ..
        } => {
            if provider.trim().is_empty() {
                bail!("cannot export source '{id}': provider id cannot be empty");
            }
            crate::provider::validate_provider_id(provider).with_context(|| {
                format!("cannot export source '{id}': invalid provider id '{provider}'")
            })?;
            if locator.trim().is_empty() {
                bail!("cannot export source '{id}': provider locator cannot be empty");
            }
            crate::provider::validate_provider_locator(locator).with_context(|| {
                format!("cannot export source '{id}': invalid provider locator")
            })?;
        }
        SourceDeclaration::Plugin {
            url, path, git_ref, ..
        } => {
            match (url, path) {
                (Some(url), None) => {
                    if url.trim().is_empty() {
                        bail!("cannot export source '{id}': plugin url is empty");
                    }
                }
                (None, Some(path)) => {
                    if path.trim().is_empty() {
                        bail!("cannot export source '{id}': plugin path is empty");
                    }
                }
                (Some(_), Some(_)) => {
                    bail!("cannot export source '{id}': plugin source has both url and path")
                }
                (None, None) => {
                    bail!("cannot export source '{id}': plugin source requires a url or path")
                }
            }
            if git_ref
                .as_deref()
                .is_some_and(|value| value.trim().is_empty())
            {
                bail!("cannot export source '{id}': plugin git_ref cannot be empty");
            }
        }
    }
    let _ = SourceDescriptor::Provider {
        provider: String::new(),
        locator: String::new(),
    };
    Ok(())
}
