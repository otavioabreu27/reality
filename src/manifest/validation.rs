use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::domain::{validate_reality_name, SourceDescriptor};
use crate::manifest::paths::{
    canonical_local_source, resolve_manifest_local_path, LocalSourceKind,
};
use crate::manifest::schema::{PortableManifest, PortableRule, PortableSkill, PortableSubagent};
use crate::provider::{validate_content_hash, validate_provider_id, validate_provider_locator};
use crate::source::normalize_descriptor;
use crate::store::{validate_skill_dir, validate_skill_name};
use crate::subagents::{parse_subagent, render_canonical_subagent, validate_subagent_name};

/// Portable manifest validated against schema, local paths, and Skill packages.
pub(crate) struct ValidatedManifest {
    pub name: String,
    pub description: Option<String>,
    pub sources: Vec<ValidatedSource>,
    pub skills: Vec<ValidatedSkill>,
    pub rules: Vec<ValidatedRule>,
    pub subagents: Vec<ValidatedSubagent>,
}

pub(crate) struct ValidatedSource {
    pub id: String,
    pub descriptor: SourceDescriptor,
}

pub(crate) struct ValidatedSkill {
    pub name: String,
    pub description: Option<String>,
    pub source: ValidatedSkillSource,
}

pub(crate) enum ValidatedSkillSource {
    Manual { source: PathBuf },
    Editable { source: PathBuf },
    Source { source_id: String },
}

pub(crate) struct ValidatedRule {
    pub slug: String,
    pub description: Option<String>,
    pub source: ValidatedRuleSource,
}

pub(crate) enum ValidatedRuleSource {
    Manual { content: String },
    Editable { source: PathBuf },
    Source { source_id: String },
}

pub(crate) struct ValidatedSubagent {
    pub name: String,
    pub description: Option<String>,
    pub source: ValidatedSubagentSource,
}

pub(crate) enum ValidatedSubagentSource {
    Manual { content: String },
    Editable { source: PathBuf },
    Source { source_id: String },
}

pub(crate) fn validate_portable_manifest(
    manifest: &PortableManifest,
    manifest_dir: &Path,
    manifest_path: &Path,
) -> Result<ValidatedManifest> {
    let display = manifest_path.display();
    validate_reality_name(&manifest.name)
        .with_context(|| format!("invalid manifest {display}: invalid Reality name"))?;

    let mut source_ids = BTreeSet::new();
    let mut sources = Vec::with_capacity(manifest.sources.len());
    for declaration in &manifest.sources {
        let id = declaration.id();
        if id.trim().is_empty() {
            bail!("invalid manifest {display}: source entry has an empty id");
        }
        if id.chars().any(|c| c.is_control() || c.is_whitespace()) {
            bail!(
                "invalid manifest {display}: source id '{id}' must not contain whitespace or control characters"
            );
        }
        if !source_ids.insert(id.to_string()) {
            bail!("invalid manifest {display}: duplicate source id '{id}'");
        }
        let mut descriptor = declaration.descriptor();
        if let SourceDescriptor::Plugin {
            path: Some(path), ..
        } = &mut descriptor
        {
            if Path::new(path.as_str()).is_relative() {
                let resolved = manifest_dir.join(path.as_str());
                *path = resolved.to_str().map(ToString::to_string).ok_or_else(|| {
                    anyhow::anyhow!(
                        "invalid manifest {display}: plugin source '{id}' path is not valid UTF-8"
                    )
                })?;
            }
        }
        validate_source_descriptor(&descriptor)
            .with_context(|| format!("invalid manifest {display}: source '{id}'"))?;
        sources.push(ValidatedSource {
            id: id.to_string(),
            descriptor,
        });
    }

    let mut seen_skills = BTreeSet::new();
    let mut skills = Vec::with_capacity(manifest.skills.len());
    for skill in &manifest.skills {
        let name = skill.name();
        if name.trim().is_empty() {
            bail!("invalid manifest {display}: skill entry has an empty name");
        }
        validate_skill_name(name)
            .with_context(|| format!("invalid manifest {display}: invalid skill entry '{name}'"))?;
        if !seen_skills.insert(name) {
            bail!("invalid manifest {display}: duplicate skill entry '{name}'");
        }
        skills.push(validate_skill(
            skill,
            manifest_dir,
            manifest_path,
            &source_ids,
        )?);
    }

    let mut seen_rules = BTreeSet::new();
    let mut rules = Vec::with_capacity(manifest.rules.len());
    for rule in &manifest.rules {
        let slug = rule.slug();
        if slug.trim().is_empty() {
            bail!("invalid manifest {display}: rule entry has an empty slug");
        }
        validate_rule_slug(slug)
            .with_context(|| format!("invalid manifest {display}: invalid rule entry '{slug}'"))?;
        if !seen_rules.insert(slug) {
            bail!("invalid manifest {display}: duplicate rule entry '{slug}'");
        }
        rules.push(validate_rule(
            rule,
            manifest_dir,
            manifest_path,
            &source_ids,
        )?);
    }

    let mut seen_subagents = BTreeSet::new();
    let mut subagents = Vec::with_capacity(manifest.subagents.len());
    for subagent in &manifest.subagents {
        let name = subagent.name();
        if name.trim().is_empty() {
            bail!("invalid manifest {display}: subagent entry has an empty name");
        }
        validate_subagent_name(name).with_context(|| {
            format!("invalid manifest {display}: invalid subagent entry '{name}'")
        })?;
        if !seen_subagents.insert(name) {
            bail!("invalid manifest {display}: duplicate subagent entry '{name}'");
        }
        subagents.push(validate_subagent(
            subagent,
            manifest_dir,
            manifest_path,
            &source_ids,
        )?);
    }

    Ok(ValidatedManifest {
        name: manifest.name.clone(),
        description: manifest.description.clone(),
        sources,
        skills,
        rules,
        subagents,
    })
}

fn validate_source_descriptor(descriptor: &SourceDescriptor) -> Result<()> {
    match descriptor {
        SourceDescriptor::Git {
            url,
            git_ref,
            subpath,
            components,
        } => {
            if url.trim().is_empty() {
                bail!("git source url cannot be empty");
            }
            if let Some(git_ref) = git_ref {
                if git_ref.trim().is_empty() {
                    bail!("git source ref cannot be empty");
                }
            }
            if let Some(subpath) = subpath {
                if subpath.trim().is_empty() {
                    bail!("git source subpath cannot be empty");
                }
            }
            for component in components {
                if component.trim().is_empty() {
                    bail!("git source component filter cannot contain an empty name");
                }
                validate_skill_name(component.trim()).with_context(|| {
                    format!("invalid git source component filter name '{component}'")
                })?;
            }
            // Run the shared normalizer for path-safety checks on subpath/components.
            normalize_descriptor(descriptor, "https://github.com")?;
        }
        SourceDescriptor::Provider { provider, locator } => {
            if provider.trim().is_empty() {
                bail!("provider source provider cannot be empty");
            }
            validate_provider_id(provider.trim())
                .with_context(|| format!("invalid provider source '{}'", provider))?;
            if locator.trim().is_empty() {
                bail!("provider source locator cannot be empty");
            }
            validate_provider_locator(locator.trim())
                .with_context(|| format!("invalid provider source locator '{}'", locator))?;
        }
        SourceDescriptor::Plugin {
            url,
            path,
            git_ref,
            subpath,
            components,
        } => {
            match (url, path) {
                (Some(url), None) => {
                    if url.trim().is_empty() {
                        bail!("plugin source url cannot be empty");
                    }
                }
                (None, Some(path)) => {
                    if path.trim().is_empty() {
                        bail!("plugin source path cannot be empty");
                    }
                }
                (Some(_), Some(_)) => bail!("plugin source cannot specify both url and path"),
                (None, None) => bail!("plugin source requires a url or path"),
            }
            if let Some(git_ref) = git_ref {
                if git_ref.trim().is_empty() {
                    bail!("plugin source ref cannot be empty");
                }
            }
            if let Some(subpath) = subpath {
                if subpath.trim().is_empty() {
                    bail!("plugin source subpath cannot be empty");
                }
            }
            for component in components {
                if component.trim().is_empty() {
                    bail!("plugin source component filter cannot contain an empty name");
                }
                validate_skill_name(component.trim()).with_context(|| {
                    format!("invalid plugin source component filter name '{component}'")
                })?;
            }
            normalize_descriptor(descriptor, "https://github.com")?;
        }
    }
    Ok(())
}

fn validate_skill(
    skill: &PortableSkill,
    manifest_dir: &Path,
    manifest_path: &Path,
    source_ids: &BTreeSet<String>,
) -> Result<ValidatedSkill> {
    let display = manifest_path.display();
    let name = skill.name().to_string();
    let description = skill.description().map(ToString::to_string);
    let source = match skill {
        PortableSkill::Manual {
            origin,
            content_hash,
            ..
        } => {
            if origin.trim().is_empty() {
                bail!("invalid manifest {display}: manual skill '{name}' origin cannot be empty");
            }
            if let Some(content_hash) = content_hash {
                if content_hash.trim().is_empty() {
                    bail!(
                        "invalid manifest {display}: manual skill '{name}' content_hash cannot be empty"
                    );
                }
            }
            let (source, _description) = validate_local_skill_package(
                manifest_dir,
                manifest_path,
                &name,
                description.clone(),
                origin,
                &format!("skill '{name}' manual source"),
            )?;
            ValidatedSkillSource::Manual { source }
        }
        PortableSkill::Editable { path, .. } => {
            if path.trim().is_empty() {
                bail!("invalid manifest {display}: editable skill '{name}' path cannot be empty");
            }
            let (source, _description) = validate_local_skill_package(
                manifest_dir,
                manifest_path,
                &name,
                description.clone(),
                path,
                &format!("skill '{name}' editable source"),
            )?;
            ValidatedSkillSource::Editable { source }
        }
        PortableSkill::Source { source, .. } => {
            if source.trim().is_empty() {
                bail!("invalid manifest {display}: source skill '{name}' source cannot be empty");
            }
            if !source_ids.contains(source) {
                bail!(
                    "invalid manifest {display}: source skill '{name}' references unknown source '{source}'"
                );
            }
            ValidatedSkillSource::Source {
                source_id: source.clone(),
            }
        }
    };
    let description = match skill {
        PortableSkill::Manual { .. } | PortableSkill::Editable { .. } => {
            description.or_else(|| {
                let path = match skill {
                    PortableSkill::Manual { origin, .. } => {
                        resolve_manifest_local_path(manifest_dir, origin)
                    }
                    PortableSkill::Editable { path, .. } => {
                        resolve_manifest_local_path(manifest_dir, path)
                    }
                    PortableSkill::Source { .. } => unreachable!(),
                };
                validate_skill_dir(&path).ok().map(|meta| meta.description)
            })
        }
        PortableSkill::Source { .. } => description,
    };
    Ok(ValidatedSkill {
        name,
        description,
        source,
    })
}

fn validate_local_skill_package(
    manifest_dir: &Path,
    manifest_path: &Path,
    name: &str,
    manifest_description: Option<String>,
    raw_path: &str,
    source_label: &str,
) -> Result<(PathBuf, Option<String>)> {
    let source = resolve_manifest_local_path(manifest_dir, raw_path);
    let label = format!(
        "invalid manifest {}: {source_label} path",
        manifest_path.display()
    );
    let canonical = canonical_local_source(&source, LocalSourceKind::Directory, &label)?;
    let metadata = validate_skill_package(&canonical, name, manifest_path)?;
    Ok((
        canonical,
        manifest_description.or(Some(metadata.description)),
    ))
}

/// Validate the package and enforce that the manifest entry name matches `SKILL.md`.
fn validate_skill_package(
    skill_dir: &Path,
    expected_name: &str,
    manifest_path: &Path,
) -> Result<crate::store::SkillMetadata> {
    let display = manifest_path.display();
    let metadata = validate_skill_dir(skill_dir).with_context(|| {
        format!(
            "invalid manifest {display}: skill '{expected_name}' has an invalid Skill package at {}",
            skill_dir.display()
        )
    })?;
    if metadata.name != expected_name {
        bail!(
            "invalid manifest {display}: skill '{expected_name}' does not match SKILL.md name '{}' at {}",
            metadata.name,
            skill_dir.display()
        );
    }
    Ok(metadata)
}

fn validate_rule(
    rule: &PortableRule,
    manifest_dir: &Path,
    manifest_path: &Path,
    source_ids: &BTreeSet<String>,
) -> Result<ValidatedRule> {
    let display = manifest_path.display();
    let slug = rule.slug().to_string();
    let description = rule.description().map(ToString::to_string);
    let source = match rule {
        PortableRule::Manual {
            content,
            content_hash,
            ..
        } => {
            if content.trim().is_empty() {
                bail!(
                    "invalid manifest {display}: invalid stored rule '{slug}': content cannot be empty"
                );
            }
            if let Some(content_hash) = content_hash {
                if content_hash.trim().is_empty() {
                    bail!(
                        "invalid manifest {display}: manual rule '{slug}' content_hash cannot be empty"
                    );
                }
                validate_content_hash(content_hash).with_context(|| {
                    format!(
                        "invalid manifest {display}: manual rule '{slug}' has malformed content_hash"
                    )
                })?;
            }
            ValidatedRuleSource::Manual {
                content: content.clone(),
            }
        }
        PortableRule::Editable { path, .. } => {
            if path.trim().is_empty() {
                bail!("invalid manifest {display}: editable rule '{slug}' path cannot be empty");
            }
            let source = resolve_manifest_local_path(manifest_dir, path);
            let label = format!("invalid manifest {display}: rule '{slug}' editable source path");
            let canonical = canonical_local_source(&source, LocalSourceKind::File, &label)?;
            ValidatedRuleSource::Editable { source: canonical }
        }
        PortableRule::Source { source, .. } => {
            if source.trim().is_empty() {
                bail!("invalid manifest {display}: source rule '{slug}' source cannot be empty");
            }
            if !source_ids.contains(source) {
                bail!(
                    "invalid manifest {display}: source rule '{slug}' references unknown source '{source}'"
                );
            }
            ValidatedRuleSource::Source {
                source_id: source.clone(),
            }
        }
    };
    Ok(ValidatedRule {
        slug,
        description,
        source,
    })
}

fn validate_subagent(
    subagent: &PortableSubagent,
    manifest_dir: &Path,
    manifest_path: &Path,
    source_ids: &BTreeSet<String>,
) -> Result<ValidatedSubagent> {
    let display = manifest_path.display();
    let name = subagent.name().to_string();
    let manifest_description = subagent.description().map(ToString::to_string);
    match subagent {
        PortableSubagent::Manual {
            content,
            content_hash,
            ..
        } => {
            if content.trim().is_empty() {
                bail!(
                    "invalid manifest {display}: stored subagent '{name}' content cannot be empty"
                );
            }
            if let Some(content_hash) = content_hash {
                if content_hash.trim().is_empty() {
                    bail!(
                        "invalid manifest {display}: manual subagent '{name}' content_hash cannot be empty"
                    );
                }
                validate_content_hash(content_hash).with_context(|| {
                    format!(
                        "invalid manifest {display}: manual subagent '{name}' has malformed content_hash"
                    )
                })?;
            }
            let parsed = parse_subagent(content).with_context(|| {
                format!(
                    "invalid manifest {display}: stored subagent '{name}' has an invalid canonical definition"
                )
            })?;
            if parsed.name != name {
                bail!(
                    "invalid manifest {display}: subagent '{name}' does not match frontmatter name '{}'",
                    parsed.name
                );
            }
            if let Some(description) = manifest_description.as_deref() {
                if description.trim().is_empty() {
                    bail!(
                        "invalid manifest {display}: stored subagent '{name}' description cannot be empty"
                    );
                }
                if description.trim() != parsed.description {
                    bail!(
                        "invalid manifest {display}: subagent '{name}' description does not match frontmatter description '{}'",
                        parsed.description
                    );
                }
            }
            let canonical =
                render_canonical_subagent(&name, &parsed.description, &parsed.instructions);
            Ok(ValidatedSubagent {
                name,
                description: Some(parsed.description),
                source: ValidatedSubagentSource::Manual { content: canonical },
            })
        }
        PortableSubagent::Editable { path, .. } => {
            if path.trim().is_empty() {
                bail!(
                    "invalid manifest {display}: editable subagent '{name}' path cannot be empty"
                );
            }
            let source = resolve_manifest_local_path(manifest_dir, path);
            let label =
                format!("invalid manifest {display}: subagent '{name}' editable source path");
            let canonical = canonical_local_source(&source, LocalSourceKind::File, &label)?;
            let raw = std::fs::read_to_string(&canonical).with_context(|| {
                format!(
                    "invalid manifest {display}: failed to read editable subagent '{name}' at {}",
                    canonical.display()
                )
            })?;
            let parsed = parse_subagent(&raw).with_context(|| {
                format!(
                    "invalid manifest {display}: editable subagent '{name}' has an invalid definition at {}",
                    canonical.display()
                )
            })?;
            if let Some(description) = manifest_description.as_deref() {
                if description.trim().is_empty() {
                    bail!(
                        "invalid manifest {display}: editable subagent '{name}' description cannot be empty"
                    );
                }
                if description.trim() != parsed.description {
                    bail!(
                        "invalid manifest {display}: subagent '{name}' description does not match frontmatter description '{}'",
                        parsed.description
                    );
                }
            }
            Ok(ValidatedSubagent {
                name,
                description: Some(parsed.description),
                source: ValidatedSubagentSource::Editable { source: canonical },
            })
        }
        PortableSubagent::Source { source, .. } => {
            if source.trim().is_empty() {
                bail!(
                    "invalid manifest {display}: source subagent '{name}' source cannot be empty"
                );
            }
            if !source_ids.contains(source) {
                bail!(
                    "invalid manifest {display}: source subagent '{name}' references unknown source '{source}'"
                );
            }
            Ok(ValidatedSubagent {
                name,
                description: manifest_description,
                source: ValidatedSubagentSource::Source {
                    source_id: source.clone(),
                },
            })
        }
    }
}

fn validate_rule_slug(slug: &str) -> Result<()> {
    if slug.is_empty() {
        bail!("rule slug cannot be empty");
    }
    if slug.len() > 64 {
        bail!("invalid rule slug '{slug}': must be 64 characters or fewer");
    }
    let mut chars = slug.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_alphanumeric() {
        bail!("invalid rule slug '{slug}': must start with an ASCII letter or digit");
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("invalid rule slug '{slug}': only ASCII letters, digits, '-', and '_' are allowed");
    }
    Ok(())
}
