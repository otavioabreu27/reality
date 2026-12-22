use anyhow::{Context, Result};
use std::collections::BTreeMap;

use crate::config::XdgPaths;
use crate::domain::{
    RuleEntry, RuleSource, SkillEntry, SkillSource, SourceDeclaration, SubagentEntry,
    SubagentSource,
};
use crate::manifest::validation::{
    ValidatedManifest, ValidatedRuleSource, ValidatedSkillSource, ValidatedSubagentSource,
};
use crate::rules::sha256_content_hash;
use crate::source::{
    normalize_descriptor, resolve_source_snapshot, ResolvedSource, ResolverContext, SourceLock,
};
use crate::store::{store_skill_dir_txn, validate_skill_dir};
use crate::store_txn::StoreTxn;
use crate::ui::Ui;

pub(crate) struct PreparedReality {
    pub sources: Vec<SourceDeclaration>,
    pub skills: Vec<SkillEntry>,
    pub rules: Vec<RuleEntry>,
    pub subagents: Vec<SubagentEntry>,
    pub stored_rule_contents: Vec<(String, Vec<u8>)>,
    pub stored_subagent_contents: Vec<(String, Vec<u8>)>,
    pub warnings: Vec<String>,
}

/// Resolve every Source and prepare Reality contents before mutating installed state.
///
/// Source snapshots, store entries, and the shared registry are staged inside `txn` so a
/// later failure rolls back all newly created cache and store artifacts.
pub(crate) fn prepare_reality<U: Ui>(
    paths: &XdgPaths,
    manifest: &ValidatedManifest,
    target_name: &str,
    txn: &StoreTxn,
    ui: &U,
) -> Result<PreparedReality> {
    let config = paths.load_config()?;
    let base_url = config.effective_git_base_url();

    let _lock = SourceLock::acquire(paths)?;
    let mut ctx = ResolverContext::new();
    let mut resolved_by_identity: BTreeMap<String, ResolvedSource> = BTreeMap::new();
    let mut normalized_sources = Vec::with_capacity(manifest.sources.len());
    let mut warnings = Vec::new();

    for source in &manifest.sources {
        let descriptor = normalize_descriptor(&source.descriptor, &base_url)
            .with_context(|| format!("invalid source '{}'", source.id))?;
        let declaration = SourceDeclaration::from_descriptor(descriptor.clone());
        // Keep the manifest-provided id while storing normalized descriptor fields.
        let declaration = match &declaration {
            SourceDeclaration::Git {
                url,
                git_ref,
                subpath,
                components,
                ..
            } => SourceDeclaration::Git {
                id: source.id.clone(),
                url: url.clone(),
                git_ref: git_ref.clone(),
                subpath: subpath.clone(),
                components: components.clone(),
            },
            SourceDeclaration::Provider {
                provider, locator, ..
            } => SourceDeclaration::Provider {
                id: source.id.clone(),
                provider: provider.clone(),
                locator: locator.clone(),
            },
            SourceDeclaration::Plugin {
                url,
                path,
                git_ref,
                subpath,
                components,
                ..
            } => SourceDeclaration::Plugin {
                id: source.id.clone(),
                url: url.clone(),
                path: path.clone(),
                git_ref: git_ref.clone(),
                subpath: subpath.clone(),
                components: components.clone(),
            },
        };
        normalized_sources.push(declaration);
        let identity = descriptor.identity();
        if let std::collections::btree_map::Entry::Vacant(entry) =
            resolved_by_identity.entry(identity)
        {
            let resolved = resolve_source_snapshot(paths, &descriptor, &mut ctx, txn, ui)?;
            if let Some(warning) = &resolved.warning {
                warnings.push(warning.clone());
                ui.warn(warning);
            }
            entry.insert(resolved);
        }
    }

    let mut resolved_by_id: BTreeMap<String, &ResolvedSource> = BTreeMap::new();
    for source in &manifest.sources {
        let identity = normalize_descriptor(&source.descriptor, &base_url)?.identity();
        if let Some(resolved) = resolved_by_identity.get(&identity) {
            resolved_by_id.insert(source.id.clone(), resolved);
        }
    }

    let mut skills = Vec::with_capacity(manifest.skills.len());
    for skill in &manifest.skills {
        let entry = match &skill.source {
            ValidatedSkillSource::Manual { source } => {
                let metadata = validate_skill_dir(source)?;
                let stored = store_skill_dir_txn(paths, &skill.name, source, Some(txn))?;
                SkillEntry {
                    name: skill.name.clone(),
                    description: skill.description.clone().or(Some(metadata.description)),
                    source: SkillSource::Manual {
                        origin: source.clone(),
                        content_hash: Some(stored.content_hash),
                    },
                    resolved_path: Some(stored.store_path),
                }
            }
            ValidatedSkillSource::Editable { source } => {
                let metadata = validate_skill_dir(source)?;
                SkillEntry {
                    name: skill.name.clone(),
                    description: skill.description.clone().or(Some(metadata.description)),
                    source: SkillSource::Editable {
                        path: source.clone(),
                    },
                    resolved_path: Some(source.clone()),
                }
            }
            ValidatedSkillSource::Source { source_id } => {
                let resolved = resolved_by_id.get(source_id).ok_or_else(|| {
                    anyhow::anyhow!(
                        "skill '{}' references unresolved source '{}'",
                        skill.name,
                        source_id
                    )
                })?;
                let component = resolved
                    .snapshot
                    .skills
                    .iter()
                    .find(|component| component.name == skill.name)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "skill '{}' does not match any skill in source '{}' (available: {})",
                            skill.name,
                            source_id,
                            resolved
                                .snapshot
                                .skills
                                .iter()
                                .map(|component| component.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })?;
                SkillEntry {
                    name: skill.name.clone(),
                    description: skill
                        .description
                        .clone()
                        .or_else(|| Some(component.description.clone())),
                    source: SkillSource::Source {
                        source: source_id.clone(),
                        subpath: component.subpath.clone(),
                        revision: resolved.snapshot.revision.clone(),
                        content_hash: component.content_hash.clone(),
                    },
                    resolved_path: Some(component.store_path.clone()),
                }
            }
        };
        skills.push(entry);
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));

    let mut rules = Vec::with_capacity(manifest.rules.len());
    let mut stored_rule_contents = Vec::new();
    for rule in &manifest.rules {
        let entry = match &rule.source {
            ValidatedRuleSource::Manual { content } => {
                let bytes = content.as_bytes().to_vec();
                let stored_path = paths
                    .reality_rules_dir(target_name)
                    .join(format!("{}.md", rule.slug));
                let content_hash = sha256_content_hash(&bytes);
                stored_rule_contents.push((rule.slug.clone(), bytes));
                RuleEntry {
                    slug: rule.slug.clone(),
                    description: rule.description.clone(),
                    source: RuleSource::Manual {
                        origin: stored_path.clone(),
                        content_hash: Some(content_hash),
                    },
                    resolved_path: Some(stored_path),
                }
            }
            ValidatedRuleSource::Editable { source } => RuleEntry {
                slug: rule.slug.clone(),
                description: rule.description.clone(),
                source: RuleSource::Editable {
                    path: source.clone(),
                },
                resolved_path: Some(source.clone()),
            },
            ValidatedRuleSource::Source { source_id } => {
                let resolved = resolved_by_id.get(source_id).ok_or_else(|| {
                    anyhow::anyhow!(
                        "rule '{}' references unresolved source '{}'",
                        rule.slug,
                        source_id
                    )
                })?;
                let component = resolved
                    .snapshot
                    .rules
                    .iter()
                    .find(|component| component.slug == rule.slug)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "rule '{}' does not match any rule in source '{}' (available: {})",
                            rule.slug,
                            source_id,
                            resolved
                                .snapshot
                                .rules
                                .iter()
                                .map(|component| component.slug.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })?;
                RuleEntry {
                    slug: rule.slug.clone(),
                    description: rule
                        .description
                        .clone()
                        .or_else(|| component.description.clone()),
                    source: RuleSource::Source {
                        source: source_id.clone(),
                        subpath: component.subpath.clone(),
                        revision: resolved.snapshot.revision.clone(),
                        content_hash: component.content_hash.clone(),
                    },
                    resolved_path: Some(component.store_path.clone()),
                }
            }
        };
        rules.push(entry);
    }
    rules.sort_by(|a, b| a.slug.cmp(&b.slug));

    let mut subagents = Vec::with_capacity(manifest.subagents.len());
    let mut stored_subagent_contents = Vec::new();
    for subagent in &manifest.subagents {
        let entry = match &subagent.source {
            ValidatedSubagentSource::Manual { content } => {
                let bytes = content.as_bytes().to_vec();
                let stored_path = paths
                    .reality_subagents_dir(target_name)
                    .join(format!("{}.md", subagent.name));
                let content_hash = sha256_content_hash(&bytes);
                stored_subagent_contents.push((subagent.name.clone(), bytes));
                SubagentEntry {
                    name: subagent.name.clone(),
                    description: subagent.description.clone(),
                    source: SubagentSource::Manual {
                        origin: stored_path.clone(),
                        content_hash: Some(content_hash),
                    },
                    resolved_path: Some(stored_path),
                }
            }
            ValidatedSubagentSource::Editable { source } => SubagentEntry {
                name: subagent.name.clone(),
                description: subagent.description.clone(),
                source: SubagentSource::Editable {
                    path: source.clone(),
                },
                resolved_path: Some(source.clone()),
            },
            ValidatedSubagentSource::Source { source_id } => {
                let resolved = resolved_by_id.get(source_id).ok_or_else(|| {
                    anyhow::anyhow!(
                        "subagent '{}' references unresolved source '{}'",
                        subagent.name,
                        source_id
                    )
                })?;
                let component = resolved
                    .snapshot
                    .subagents
                    .iter()
                    .find(|component| component.name == subagent.name)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "subagent '{}' does not match any subagent in source '{}' (available: {})",
                            subagent.name,
                            source_id,
                            resolved
                                .snapshot
                                .subagents
                                .iter()
                                .map(|component| component.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })?;
                SubagentEntry {
                    name: subagent.name.clone(),
                    description: subagent
                        .description
                        .clone()
                        .or_else(|| Some(component.description.clone())),
                    source: SubagentSource::Source {
                        source: source_id.clone(),
                        subpath: component.subpath.clone(),
                        revision: resolved.snapshot.revision.clone(),
                        content_hash: component.content_hash.clone(),
                    },
                    resolved_path: Some(component.store_path.clone()),
                }
            }
        };
        subagents.push(entry);
    }
    subagents.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(PreparedReality {
        sources: normalized_sources,
        skills,
        rules,
        subagents,
        stored_rule_contents,
        stored_subagent_contents,
        warnings,
    })
}
