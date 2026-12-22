use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::domain::validate_reality_name;
use crate::manifest::paths::{
    canonical_local_source, resolve_manifest_local_path, LocalSourceKind,
};
use crate::manifest::schema::{PortableManifest, PortableRule, PortableSkill, PortableSubagent};
use crate::provider::{
    validate_content_hash, validate_provider_id, validate_provider_locator, ProviderLocator,
};
use crate::store::{validate_skill_dir, validate_skill_name};
use crate::subagents::{parse_subagent, render_canonical_subagent, validate_subagent_name};

/// Portable manifest validated against schema, local paths, and Skill packages.
pub(crate) struct ValidatedManifest {
    pub name: String,
    pub description: Option<String>,
    pub skills: Vec<ValidatedSkill>,
    pub rules: Vec<ValidatedRule>,
    pub subagents: Vec<ValidatedSubagent>,
}

pub(crate) struct ValidatedSkill {
    pub name: String,
    pub description: Option<String>,
    pub source: ValidatedSkillSource,
}

pub(crate) enum ValidatedSkillSource {
    Git {
        url: String,
        subpath: Option<String>,
        git_ref: Option<String>,
        commit: Option<String>,
    },
    LocalStore {
        source: PathBuf,
    },
    Editable {
        source: PathBuf,
    },
    Provider {
        provider: String,
        locator: ProviderLocator,
        content_hash: Option<String>,
    },
}

pub(crate) struct ValidatedRule {
    pub slug: String,
    pub description: Option<String>,
    pub source: ValidatedRuleSource,
}

pub(crate) enum ValidatedRuleSource {
    Store { content: String },
    Editable { source: PathBuf },
}

pub(crate) struct ValidatedSubagent {
    pub name: String,
    pub description: Option<String>,
    pub source: ValidatedSubagentSource,
}

pub(crate) enum ValidatedSubagentSource {
    Store { content: String },
    Editable { source: PathBuf },
}

pub(crate) fn validate_portable_manifest(
    manifest: &PortableManifest,
    manifest_dir: &Path,
    manifest_path: &Path,
) -> Result<ValidatedManifest> {
    let display = manifest_path.display();
    validate_reality_name(&manifest.name)
        .with_context(|| format!("invalid manifest {display}: invalid Reality name"))?;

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
        skills.push(validate_skill(skill, manifest_dir, manifest_path)?);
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
        rules.push(validate_rule(rule, manifest_dir, manifest_path)?);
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
        subagents.push(validate_subagent(subagent, manifest_dir, manifest_path)?);
    }

    Ok(ValidatedManifest {
        name: manifest.name.clone(),
        description: manifest.description.clone(),
        skills,
        rules,
        subagents,
    })
}

fn validate_skill(
    skill: &PortableSkill,
    manifest_dir: &Path,
    manifest_path: &Path,
) -> Result<ValidatedSkill> {
    let display = manifest_path.display();
    let name = skill.name().to_string();
    let description = skill.description().map(ToString::to_string);
    let source = match skill {
        PortableSkill::Git {
            url,
            subpath,
            git_ref,
            commit,
            content_hash,
            ..
        } => {
            if url.trim().is_empty() {
                bail!(
                    "invalid manifest {display}: skill '{name}' has incomplete git source: url is required"
                );
            }
            for (field, value) in [
                ("subpath", subpath),
                ("git_ref", git_ref),
                ("commit", commit),
                ("content_hash", content_hash),
            ] {
                if let Some(value) = value {
                    if value.trim().is_empty() {
                        bail!(
                            "invalid manifest {display}: skill '{name}' has incomplete git source: {field} cannot be empty"
                        );
                    }
                }
            }
            ValidatedSkillSource::Git {
                url: url.clone(),
                subpath: subpath.clone(),
                git_ref: git_ref.clone(),
                commit: commit.clone(),
            }
        }
        PortableSkill::LocalStore {
            origin,
            content_hash,
            ..
        } => {
            if origin.trim().is_empty() {
                bail!(
                    "invalid manifest {display}: local-store skill '{name}' origin cannot be empty"
                );
            }
            if let Some(content_hash) = content_hash {
                if content_hash.trim().is_empty() {
                    bail!(
                        "invalid manifest {display}: local-store skill '{name}' content_hash cannot be empty"
                    );
                }
            }
            let (source, description) = validate_local_skill_package(
                manifest_dir,
                manifest_path,
                &name,
                description,
                origin,
                &format!("skill '{name}' local-store source"),
            )?;
            return Ok(ValidatedSkill {
                name,
                description,
                source: ValidatedSkillSource::LocalStore { source },
            });
        }
        PortableSkill::Editable { path, .. } => {
            if path.trim().is_empty() {
                bail!("invalid manifest {display}: editable skill '{name}' path cannot be empty");
            }
            let (source, description) = validate_local_skill_package(
                manifest_dir,
                manifest_path,
                &name,
                description,
                path,
                &format!("skill '{name}' editable source"),
            )?;
            return Ok(ValidatedSkill {
                name,
                description,
                source: ValidatedSkillSource::Editable { source },
            });
        }
        PortableSkill::Provider {
            provider,
            locator,
            content_hash,
            ..
        } => {
            if provider.trim().is_empty() {
                bail!(
                    "invalid manifest {display}: provider skill '{name}' provider cannot be empty"
                );
            }
            validate_provider_id(provider).with_context(|| {
                format!("invalid manifest {display}: provider skill '{name}' has invalid provider")
            })?;
            if locator.trim().is_empty() {
                bail!(
                    "invalid manifest {display}: provider skill '{name}' locator cannot be empty"
                );
            }
            let validated_locator = validate_provider_locator(locator).with_context(|| {
                format!("invalid manifest {display}: provider skill '{name}' has invalid locator")
            })?;
            if let Some(value) = content_hash {
                if value.trim().is_empty() {
                    bail!(
                        "invalid manifest {display}: provider skill '{name}' content_hash cannot be empty"
                    );
                }
                validate_content_hash(value).with_context(|| {
                    format!(
                        "invalid manifest {display}: provider skill '{name}' has malformed content_hash"
                    )
                })?;
            }
            ValidatedSkillSource::Provider {
                provider: provider.clone(),
                locator: validated_locator,
                content_hash: content_hash.clone(),
            }
        }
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
) -> Result<ValidatedRule> {
    let display = manifest_path.display();
    let slug = rule.slug().to_string();
    let description = rule.description().map(ToString::to_string);
    let source = match rule {
        PortableRule::Store {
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
                        "invalid manifest {display}: stored rule '{slug}' content_hash cannot be empty"
                    );
                }
            }
            ValidatedRuleSource::Store {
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
) -> Result<ValidatedSubagent> {
    let display = manifest_path.display();
    let name = subagent.name().to_string();
    let manifest_description = subagent.description().map(ToString::to_string);
    match subagent {
        PortableSubagent::Store {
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
                        "invalid manifest {display}: stored subagent '{name}' content_hash cannot be empty"
                    );
                }
                validate_content_hash(content_hash).with_context(|| {
                    format!(
                        "invalid manifest {display}: stored subagent '{name}' has malformed content_hash"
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
                source: ValidatedSubagentSource::Store { content: canonical },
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
